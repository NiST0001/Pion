//! Opt-in CPU timing for an owned Wayland glass surface. No compositor or GPU clock.
use crate::frame_underlay::{UnderlayProfile, UnderlayWork};
use std::{
    ffi::OsStr,
    io::{self, Write},
    time::{Duration, Instant},
};

const SIZE: (u32, u32) = (1714, 1382);
const SAMPLES: usize = 120;
const DEADLINE: Duration = Duration::from_secs(60);
const SLOW_NS: u64 = 16_666_667; // first integer nanosecond above 1/60 s

pub(super) struct Frame {
    draw: Instant,
    pub(super) acquire: Instant,
    pub(super) acquired: Instant,
    pub(super) underlay: Instant,
    pub(super) underlay_done: Instant,
    pub(super) gpui: Instant,
    pub(super) submit: Instant,
    pub(super) submitted: Instant,
    pub(super) present: Instant,
    pub(super) underlay_profile: UnderlayProfile,
}

impl Frame {
    fn new(draw: Instant) -> Self {
        Self {
            draw,
            acquire: draw,
            acquired: draw,
            underlay: draw,
            underlay_done: draw,
            gpui: draw,
            submit: draw,
            submitted: draw,
            present: draw,
            underlay_profile: UnderlayProfile::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct SurfaceSettings {
    pub(super) backend: wgpu::Backend,
    pub(super) mode: wgpu::PresentMode,
    pub(super) desired_latency: u32,
}

// One buffer per renderer. Columns can be sorted in place once recording ends.
const METRICS: [&str; 10] = [
    "present_return_interval",
    "present_return_to_next_renderer_draw",
    "draw_to_present_return",
    "acquire_call",
    "acquired_to_gpui",
    "underlay_callback",
    "gpui_prepare_encode_finish",
    "gpui_submit_call",
    "gpui_submit_return_to_present",
    "present_call",
];

#[derive(Debug, Default, PartialEq, Eq)]
struct Causes {
    optics: usize,
    resolve: usize,
    cached: usize,
    work_unknown: usize,
    lamps_changed: usize,
    lamps_unchanged: usize,
    lamps_unknown: usize,
    status_sampled: usize,
    status_lamps_changed: usize,
    status_lamps_unchanged: usize,
    // Intersection, not attribution: a sampled status frame may carry other edits.
    status_changed_optics: usize,
}

impl Causes {
    fn record(&mut self, receipt: UnderlayProfile) {
        match receipt.work {
            Some(UnderlayWork::OpticsDispatched) => self.optics += 1,
            Some(UnderlayWork::ResolveOnly) => self.resolve += 1,
            Some(UnderlayWork::CachedCopy) => self.cached += 1,
            None => self.work_unknown += 1,
        }
        if let Some(lamps) = receipt.lamps {
            if lamps.ordered_records_changed { self.lamps_changed += 1; }
            else { self.lamps_unchanged += 1; }
            if lamps.continuous_status {
                self.status_sampled += 1;
                if lamps.ordered_records_changed {
                    self.status_lamps_changed += 1;
                    if receipt.work == Some(UnderlayWork::OpticsDispatched) {
                        self.status_changed_optics += 1;
                    }
                } else { self.status_lamps_unchanged += 1; }
            }
        } else { self.lamps_unknown += 1; }
    }
}

pub(super) struct Profile {
    settings: Option<SurfaceSettings>,
    start: Option<Instant>,
    previous: Option<Instant>,
    next_draw: Option<Instant>,
    attempts: u64,
    samples: usize,
    slow: usize,
    causes: Causes,
    ns: [[u64; SAMPLES]; METRICS.len()],
    reason: &'static str,
    stop: Option<Instant>,
}

impl Profile {
    pub(super) fn for_window(window: raw_window_handle::RawWindowHandle) -> Option<Box<Self>> {
        if !matches!(window, raw_window_handle::RawWindowHandle::Wayland(_))
            || !enabled(std::env::var_os("PION_FRAME_PROFILE").as_deref())
        {
            return None;
        }
        Some(Box::new(Self::new()))
    }

    fn new() -> Self {
        Self {
            settings: None,
            start: None,
            previous: None,
            next_draw: None,
            attempts: 0,
            samples: 0,
            slow: 0,
            causes: Causes::default(),
            ns: [[0; SAMPLES]; METRICS.len()],
            reason: "surface_retired",
            stop: None,
        }
    }

    pub(super) fn begin(slot: &mut Option<Box<Self>>) -> Option<Frame> {
        let profile = slot.as_mut()?;
        let now = Instant::now();
        if profile.begin_at(now) {
            Some(Frame::new(now))
        } else {
            *slot = None;
            None
        }
    }

    fn begin_at(&mut self, now: Instant) -> bool {
        if self.expired(now) {
            return false;
        }
        if self.start.is_some() {
            self.attempts += 1;
            self.next_draw.get_or_insert(now);
        }
        true
    }

    fn expired(&mut self, now: Instant) -> bool {
        if let Some(start) = self.start.filter(|start| now.duration_since(*start) >= DEADLINE) {
            self.reason = "deadline";
            self.stop = Some(start + DEADLINE);
            return true;
        }
        false
    }

    pub(super) fn finish(
        slot: &mut Option<Box<Self>>,
        timing: Frame,
        size: (u32, u32),
        glass: bool,
        settings: SurfaceSettings,
    ) {
        let now = Instant::now();
        if let Some(profile) = slot.as_mut() {
            if !profile.finish_at(timing, size, glass, settings, now) {
                *slot = None;
            }
        }
    }

    fn finish_at(
        &mut self,
        t: Frame,
        size: (u32, u32),
        glass: bool,
        settings: SurfaceSettings,
        now: Instant,
    ) -> bool {
        if self.expired(now) {
            return false;
        }
        if size != SIZE || !glass || self.settings.is_some_and(|selected| selected != settings) {
            if self.start.is_some() {
                self.reason = "target_changed";
                self.stop = Some(t.draw);
                return false;
            }
            return true;
        }
        let Some(previous) = self.previous.replace(now) else {
            // The first matching return anchors the series. Shader setup and
            // pre-target frames spend none of the active collection budget.
            self.start = Some(now);
            self.settings = Some(settings);
            return true;
        };
        let gap = now.duration_since(previous);
        self.slow += usize::from(gap.as_nanos() >= u128::from(SLOW_NS));
        for (column, value) in self.ns.iter_mut().zip([
            gap,
            self.next_draw.take().unwrap_or(t.draw).duration_since(previous),
            now.duration_since(t.draw),
            t.acquired.duration_since(t.acquire),
            t.gpui.duration_since(t.acquired),
            t.underlay_done.duration_since(t.underlay),
            t.submit.duration_since(t.gpui),
            t.submitted.duration_since(t.submit),
            t.present.duration_since(t.submitted),
            now.duration_since(t.present),
        ]) {
            column[self.samples] = value.as_nanos() as u64;
        }
        // Attribute each closed interval to its ending return. The anchor,
        // discarded draw attempts, and the unclosed tail contribute no cause.
        self.causes.record(t.underlay_profile);
        self.samples += 1;
        if self.samples == SAMPLES {
            self.reason = "sample_limit";
            self.stop = Some(now);
            return false;
        }
        true
    }

    fn elapsed(&self) -> Duration {
        match (self.start, self.previous) {
            (Some(start), Some(end)) => end.duration_since(start),
            _ => Duration::ZERO,
        }
    }
}

impl Drop for Profile {
    fn drop(&mut self) {
        // Emit only for surfaces that actually matched the opted-in glass target.
        let (Some(settings), Some(start), Some(end)) = (self.settings, self.start, self.previous) else {
            return;
        };
        // Without a timer, a parked surface reports on its next draw or retirement.
        // Keep a trailing gap separate: only closed intervals enter percentiles.
        let stop = self.stop.unwrap_or_else(Instant::now);
        let tail = stop.min(start + DEADLINE).duration_since(end);
        let elapsed = self.elapsed();
        let rate = |count: usize| if elapsed.is_zero() {
            0.0
        } else {
            count as f64 / elapsed.as_secs_f64()
        };
        let per_second = rate(self.samples);
        let Causes { optics, resolve, cached, work_unknown, lamps_changed, lamps_unchanged,
            lamps_unknown, status_sampled, status_lamps_changed, status_lamps_unchanged,
            status_changed_optics } = self.causes;
        let SurfaceSettings { backend, mode, desired_latency } = settings;
        let mut stderr = io::stderr().lock();
        let _ = writeln!(
            stderr,
            "[oneiron-frame-profile] clock=monotonic_cpu boundary=wgpu_queue_present_return feedback=none size={}x{} backend={backend:?} configured_mode={mode:?} desired_latency={desired_latency:?} stop={} target_returns={} intervals={}/{} elapsed_ms={:.3} returns_per_s={per_second:.2} slow_threshold_ns={SLOW_NS} slow_intervals={} draws_without_recorded_return={} deadline_s={} unclosed_tail_ms={:.3} cause_scope=interval_end optics_dispatched={optics} resolve_only={resolve} cached_copy={cached} underlay_unknown={work_unknown} layout_lamps_changed={lamps_changed} layout_lamps_unchanged={lamps_unchanged} layout_lamps_unknown={lamps_unknown} continuous_status_sampled={status_sampled} continuous_status_layout_lamps_changed={status_lamps_changed} continuous_status_layout_lamps_unchanged={status_lamps_unchanged} continuous_status_changed_optics={status_changed_optics} continuous_status_changed_optics_per_s={:.2}",
            SIZE.0,
            SIZE.1,
            self.reason,
            self.samples + 1,
            self.samples,
            SAMPLES,
            elapsed.as_secs_f64() * 1000.0,
            self.slow,
            self.attempts - self.samples as u64,
            DEADLINE.as_secs(),
            tail.as_secs_f64() * 1000.0,
            rate(status_changed_optics),
        );
        if self.samples > 0 {
            for (name, column) in METRICS.into_iter().zip(self.ns.iter_mut()) {
                let (p50, p95, max) = stats(&mut column[..self.samples]);
                let _ = writeln!(
                    stderr,
                    "[oneiron-frame-profile] {name}_ms p50={p50:.3} p95={p95:.3} max={max:.3}"
                );
            }
        }
    }
}

fn enabled(value: Option<&OsStr>) -> bool {
    // GPU diagnostics can be compared with this same, separately reported CPU clock.
    value == Some(OsStr::new("1")) || crate::wgpu_context::is_gpu_frame_profile(value)
}

fn stats(ns: &mut [u64]) -> (f64, f64, f64) {
    ns.sort_unstable();
    let ms = |i: usize| ns[i] as f64 / 1e6;
    (
        ms((ns.len() * 50).div_ceil(100) - 1),
        ms((ns.len() * 95).div_ceil(100) - 1),
        ms(ns.len() - 1),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const SETTINGS: SurfaceSettings = SurfaceSettings {
        backend: wgpu::Backend::Vulkan,
        mode: wgpu::PresentMode::Mailbox,
        desired_latency: 2,
    };

    #[test]
    fn exact_opt_in() {
        assert!(!enabled(None));
        for off in ["0", "true", "", "startup-once", "GPU", "gpu "] {
            assert!(!enabled(Some(OsStr::new(off))));
        }
        for on in ["1", "gpu"] {
            let value = Some(OsStr::new(on));
            assert!(enabled(value));
            assert_eq!(crate::wgpu_context::is_gpu_frame_profile(value), on == "gpu");
        }
    }

    #[test]
    fn startup_and_nonmatching_returns_leave_full_active_deadline() {
        let mut p = Profile::new();
        let before_startup = Instant::now();
        assert!(p.begin_at(before_startup));
        let nonmatching = before_startup + DEADLINE * 2;
        assert!(p.finish_at(Frame::new(before_startup), (3840, 2160), true, SETTINGS, nonmatching));
        assert!(p.begin_at(nonmatching));
        let first = nonmatching + DEADLINE;
        assert!(p.finish_at(Frame::new(nonmatching), SIZE, true, SETTINGS, first));
        assert_eq!(p.start, Some(first));
        assert_eq!(p.attempts, 0);
        let second = first + Duration::from_millis(16);
        assert!(p.begin_at(second));
        assert!(p.finish_at(Frame::new(second), SIZE, true, SETTINGS, second));
        assert_eq!(p.samples, 1);
        assert_eq!(p.ns[0][0], 16_000_000);
        let last_start = first + DEADLINE - Duration::from_millis(1);
        assert!(p.begin_at(last_start));
        assert!(!p.finish_at(Frame::new(last_start), SIZE, true, SETTINGS, first + DEADLINE));
        assert_eq!(p.samples, 1);
        assert_eq!(p.reason, "deadline");
        assert_eq!(p.stop, Some(first + DEADLINE));
    }

    #[test]
    fn target_change_does_not_enter_the_interval_distribution() {
        let mut p = Profile::new();
        let start = Instant::now();
        assert!(p.begin_at(start));
        assert!(p.finish_at(Frame::new(start), SIZE, true, SETTINGS, start));
        let next = start + Duration::from_millis(50);
        assert!(p.begin_at(next));
        assert!(!p.finish_at(Frame::new(next), (SIZE.0 + 1, SIZE.1), true, SETTINGS, next));
        assert_eq!(p.reason, "target_changed");
        assert_eq!(p.previous, Some(start));
        assert_eq!(p.samples, 0);
    }

    #[test]
    fn causes_count_only_interval_endpoints_and_preserve_unknown() {
        let mut p = Profile::new();
        let mut now = Instant::now();
        assert!(p.begin_at(now));
        let mut anchor = Frame::new(now);
        anchor.underlay_profile.rendered(Some(true));
        assert!(p.finish_at(anchor, SIZE, true, SETTINGS, now));
        assert_eq!(p.causes, Causes::default());

        {
            assert!(p.begin_at(now));
            let mut failed = Frame::new(now);
            failed.underlay_profile.rendered(Some(true));
            failed.underlay_profile.sampled_lamps(true, true);
            // Attempt abandoned before present: no finish, even with a receipt.
        }
        for (work, lamps) in [
            (1, Some((true, true))),
            (2, Some((false, true))),
            (3, Some((false, true))),
            (1, Some((true, false))),
            (0, None),
        ] {
            now += Duration::from_millis(20);
            assert!(p.begin_at(now));
            let mut t = Frame::new(now);
            match work {
                1 => t.underlay_profile.rendered(Some(true)),
                2 => t.underlay_profile.rendered(Some(false)),
                3 => t.underlay_profile.copied_cached(),
                _ => {},
            }
            if let Some((changed, continuous)) = lamps {
                t.underlay_profile.sampled_lamps(changed, continuous);
            }
            assert!(p.finish_at(t, SIZE, true, SETTINGS, now));
        }
        assert_eq!(p.samples, 5);
        assert_eq!(p.attempts, 6);
        assert_eq!(p.causes, Causes {
            optics: 2, resolve: 1, cached: 1, work_unknown: 1,
            lamps_changed: 2, lamps_unchanged: 2, lamps_unknown: 1,
            status_sampled: 3, status_lamps_changed: 1, status_lamps_unchanged: 2,
            status_changed_optics: 1,
        });
    }

    #[test]
    fn contiguous_series_keeps_gaps_and_failed_attempts() {
        let start = Instant::now();
        let mut p = Profile::new();
        let mut now = start;
        for i in 0..=SAMPLES {
            if i != 0 {
                now += Duration::from_millis(if i == 1 { 500 } else { 10 });
            }
            if i == 2 {
                assert!(p.begin_at(now - Duration::from_millis(5))); // failed draw
            }
            assert!(p.begin_at(now));
            assert_eq!(p.finish_at(Frame::new(now), SIZE, true, SETTINGS, now), i < SAMPLES);
        }
        assert_eq!(p.reason, "sample_limit");
        assert_eq!(p.elapsed(), Duration::from_millis(1690));
        assert_eq!(p.attempts - p.samples as u64, 1);
        assert_eq!(p.slow, 1);
        assert_eq!(p.ns[1][1], 5_000_000);
        assert_eq!(stats(&mut p.ns[0]), (10.0, 10.0, 500.0));
    }
}
