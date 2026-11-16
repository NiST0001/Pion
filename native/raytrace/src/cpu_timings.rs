//! Opt-in CPU call accounting. No GPU timing or background scheduling.
use std::time::{Duration, Instant};

const PHASES: usize = 6;
const LABELS: [&str; PHASES] = ["acquire", "scene_pose_fog_upload", "encode", "submit_call", "present_call", "scope_pop_poll"];

pub(crate) struct FrameTiming {
    start: Instant,
    last: Instant,
    phases: [Duration; PHASES],
}
impl FrameTiming {
    pub(crate) fn start() -> Self {
        let now = Instant::now();
        Self { start: now, last: now, phases: [Duration::ZERO; PHASES] }
    }
    pub(crate) fn mark(&mut self, phase: usize) {
        let now = Instant::now();
        self.phases[phase] += now.duration_since(self.last);
        self.last = now;
    }
}

#[derive(Default)]
pub(crate) struct CpuTimings {
    since: Option<Instant>,
    frames: u64,
    sample_frames: u64,
    moving_frames: u64,
    sums: [Duration; PHASES + 1],
    maxima: [Duration; PHASES + 1],
    budget_min: u32,
    budget_max: u32,
    viewport: (u32, u32),
    mixed_viewport: bool,
}
impl CpuTimings {
    pub(crate) fn record(&mut self, frame: FrameTiming, sample: bool, moving: bool, viewport: (u32, u32), budget: u32) {
        let end = Instant::now();
        let mut durations = [Duration::ZERO; PHASES + 1];
        durations[..PHASES].copy_from_slice(&frame.phases);
        durations[PHASES] = end.duration_since(frame.start);
        self.add(frame.start, end, durations, sample, moving, viewport, budget);
    }
    fn add(&mut self, start: Instant, end: Instant, durations: [Duration; PHASES + 1], sample: bool, moving: bool, viewport: (u32, u32), budget: u32) {
        let since = *self.since.get_or_insert(start);
        if self.frames == 0 {
            self.viewport = viewport;
            self.budget_min = budget;
            self.budget_max = budget;
        } else {
            self.mixed_viewport |= self.viewport != viewport;
            self.viewport = viewport;
            self.budget_min = self.budget_min.min(budget);
            self.budget_max = self.budget_max.max(budget);
        }
        self.frames += 1;
        self.sample_frames += u64::from(sample);
        self.moving_frames += u64::from(moving);
        for (i, duration) in durations.into_iter().enumerate() {
            self.sums[i] += duration;
            self.maxima[i] = self.maxima[i].max(duration);
        }
        if end.duration_since(since) >= Duration::from_secs(5) { self.flush_idle(); }
    }
    /// Report only samples already recorded when a static sampling cycle ends.
    pub(crate) fn flush_idle(&mut self) {
        if self.frames == 0 { return; }
        let mut phases = String::new();
        for (i, label) in LABELS.into_iter().chain(["total"]).enumerate() {
            use std::fmt::Write;
            let _ = write!(phases, " {label}_ms_mean/max={:.3}/{:.3}", self.sums[i].as_secs_f64() * 1000.0 / self.frames as f64, self.maxima[i].as_secs_f64() * 1000.0);
        }
        eprintln!("[pion-raytrace] cpu ordinary_success_only capture_and_forced_excluded frames={} sampleFrames={} movingFrames={} viewport={}x{}{} actualBudget_min/max={}/{}{}", self.frames, self.sample_frames, self.moving_frames, self.viewport.0, self.viewport.1, if self.mixed_viewport { "(mixed)" } else { "" }, self.budget_min, self.budget_max, phases);
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn aggregates_means_maxima_and_resets_after_interval() {
        let start = Instant::now();
        let mut stats = CpuTimings::default();
        stats.add(start, start + Duration::from_secs(1), [Duration::from_millis(2); PHASES + 1], true, true, (10, 20), 4);
        stats.add(start, start + Duration::from_secs(2), [Duration::from_millis(4); PHASES + 1], false, false, (10, 20), 0);
        assert_eq!(stats.frames, 2);
        assert_eq!(stats.sums[0] / stats.frames as u32, Duration::from_millis(3));
        assert_eq!(stats.maxima[0], Duration::from_millis(4));
        assert_eq!((stats.sample_frames, stats.moving_frames, stats.budget_min, stats.budget_max), (1, 1, 0, 4));
        stats.add(start, start + Duration::from_secs(5), [Duration::ZERO; PHASES + 1], false, false, (10, 20), 0);
        assert_eq!(stats.frames, 0);
        assert!(stats.since.is_none());
    }
}
