//! The same measured resize grip hosts animated type or the original pixel strip.
pub(super) mod caption;
use super::*;
use crate::{backend_chat::RunPhase, backend_interactions::InteractionKind, chat_view::SessionControls};
use crate::controls::ember::Pixel;
#[cfg(test)]
use crate::controls::content_glass;
use pion_ui::effects::motion::{Cycle, bump};

pub(super) const FULL_HEADER: f32 = 68.;

pub(super) fn height(header: f32) -> f32 {
    (header - 36.).clamp(9., 28.)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum RunStyle { #[default] Text, Pixels }

impl RunStyle {
    pub(super) fn height(self, header: f32) -> f32 {
        match self {
            Self::Text => (header - 26.).min(28.),
            Self::Pixels => height(header),
        }
    }
}

#[derive(Default)]
pub(super) struct Meter {
    pub(super) style: RunStyle,
    captions: caption::Captions,
    selection: Option<u64>,
    started: f64,
    voice: ScalarTransition,
}

impl Meter {
    pub(super) fn frame(&mut self, activity: Option<&SessionControls>, request: Option<InteractionKind>,
        now: f64, immediate: bool, height: f32) -> Frame {
        let phase = activity.filter(|_| self.style == RunStyle::Text).map(|controls| match request {
            Some(InteractionKind::Permissions) => &RunPhase::Permission,
            Some(InteractionKind::Questions) => &RunPhase::Question,
            None => &controls.phase,
        });
        if self.selection != activity.map(|c| c.revision) { self.captions = Default::default(); }
        let text = self.captions.sample(phase, now, immediate);
        let pixels = self.sample(activity.map(|c| (c.revision, c.last_reply_at)), now, immediate, height);
        Frame { pixels, text, immediate }
    }

    fn sample(&mut self, activity: Option<(u64, Option<Instant>)>, now: f64, immediate: bool, height: f32) -> Indicator {
        let selection = activity.map(|(revision, _)| revision);
        if selection != self.selection || immediate {
            self.selection = selection;
            self.started = now;
            self.voice = ScalarTransition::default();
        }
        // Bridge short pauses between chunks without restarting the attack per token.
        let speaking = !immediate && activity.and_then(|(_, at)| at).is_some_and(|at| at.elapsed().as_secs_f64() < 0.18);
        self.voice.retarget(now, if speaking { 1. } else { 0. }, if speaking { 0.12 } else { 0.30 });
        Indicator { busy: selection.is_some(), seconds: now - self.started, voice: self.voice.sample(now), height }
    }
}

pub(super) struct Frame {
    pixels: Indicator,
    text: Option<gpui::SharedString>,
    immediate: bool,
}

impl Frame {
    pub(super) fn height(&self) -> f32 { self.pixels.height }

    pub(super) fn label(&self) -> &str {
        self.text.as_deref().unwrap_or(if self.pixels.busy { "会话运行中" } else { "会话空闲" })
    }

    pub(super) fn paint(self, gain: f32, forced: bool) -> AnyElement {
        if let Some(text) = self.text {
            caption::render(text, self.pixels.height, self.pixels.seconds, gain, self.immediate, forced).into_any_element()
        } else {
            self.pixels.paint(gain, forced).into_any_element()
        }
    }
}

#[derive(Clone, Copy)]
struct Indicator {
    busy: bool,
    height: f32,
    seconds: f64,
    voice: f32,
}

// One lobe in the direction of travel. Fold the tail into the head before
// reversing so there is never a second, outgoing trail on the other side.
fn scan(phase: f32, col: i32, half: i32) -> f32 {
    let span = (2 * half) as f32;
    let (travel, cell) = if phase < 1. { (phase * span, half + col) }
        else { ((phase - 1.) * span, half - col) };
    let lag = travel - cell as f32;
    let radius = if lag < 0. { 1. } else { (1. + span - travel).min(10.) };
    bump(lag, radius)
}

const SCAN_POWER: f32 = 0.60;
const VOICE_POWER: f32 = 2.2;

// A broad voice moves through two smaller, outward travelling ripples. The
// envelopes trade space, so the sum stays in the grip without clipping peaks.
fn speech(seconds: f64, density: f32) -> impl Fn(f32) -> (f32, f32) {
    let phase = |period| Cycle { period, phase: 0. }.angle(seconds);
    let center = 0.18 * phase(3.7).sin() + 0.06 * phase(1.43).sin();
    let width = 0.57 + 0.09 * phase(1.91).sin();
    let strength = 0.82 + 0.13 * phase(0.51).sin() + 0.05 * phase(0.31).cos();
    let balance = 0.18 * phase(1.21).cos();
    let pitch = 14.5 + 1.5 * phase(2.21).sin();
    let beat = phase(0.70) + 0.55 * phase(0.94).sin();
    let echo = phase(0.46);
    move |u| {
        let x = u * density;
        let main = strength * bump(u - center, width);
        let (gain, ripple) = if u < 0. {
            (0.43 + balance, (24. * x + echo).sin())
        } else {
            (0.43 - balance, (26. * x - echo).cos())
        };
        let wing = (1. - main) * gain * bump(u.abs() - 0.5, 0.5);
        let y = main * ((pitch + 2. * u) * x - beat).sin() + wing * ripple;
        // Keep a faint orange thread through the zero crossings. Only the
        // strongest crests and troughs reach the warm, bright core.
        (y, 0.08 + 0.52 * (main + wing) + 0.40 * y.abs())
    }
}

impl Indicator {
    fn line(self, bounds: Bounds<Pixels>, forced: bool) -> impl Iterator<Item = (gpui::Point<Pixels>, f32, f32, f32)> {
        let center = bounds.center();
        let pitch = 3.;
        let width = bounds.size.width.as_f32();
        let half = ((width / pitch - 1.) * 0.5).floor() as i32;
        let depth = ((bounds.size.height.as_f32() - pitch) * 0.5).max(0.).min(width / 16.);
        let phase = (self.seconds / 2.1).rem_euclid(2.) as f32;
        // Fewer oscillations on a short grip keep adjacent dots together.
        let wave = (!forced && self.voice > 0.).then(|| speech(self.seconds, (width / 288.).clamp(0.55, 1.)));
        (-half..=half).map(move |col| {
            let u = col as f32 / half.max(1) as f32;
            let (sample, heat) = wave.as_ref().map_or((0., 0.), |wave| wave(u));
            let y = sample * self.voice * depth;
            let pos = point(center.x + px(col as f32 * pitch), center.y + px(y));
            let waiting = if self.busy && !forced { (1. - self.voice) * scan(phase, col, half) } else { 0. };
            let speaking = self.voice * heat;
            // Ink and radiance share the envelope, not the lamp power scale.
            (pos, u, waiting + speaking, waiting * SCAN_POWER + speaking * VOICE_POWER)
        })
    }

    fn paint(self, gain: f32, forced: bool) -> impl IntoElement {
        canvas(move |bounds, window, _| {
            self.line(bounds, forced).map(|(center, u, charge, light)| {
                let side = if forced && !self.busy { 1. } else { 2. };
                let base = (0.26 + 0.16 * gain) * (1. - 0.55 * u.powi(8));
                let color = if forced { rgb(0xffffff) } else {
                    let lit = self.voice.max(charge);
                    let highlight = (0.4 + 0.6 * self.voice) * charge.powi(3);
                    let core = rgb(crate::theme::SIGNAL_ORANGE).blend(rgb(0xffdf9c).alpha(highlight));
                    let opacity = 0.72 + self.voice * (0.60 * charge - 0.36);
                    rgb(0xf5f5f5).blend(core.alpha(lit)).opacity(base + (opacity - base) * lit)
                };
                Pixel::measure(window, center, side, color, light)
            }).collect::<Vec<_>>()
        }, |_, pixels, window, _| {
            for pixel in pixels { pixel.paint(window); }
        }).size_full()
    }
}

#[test]
fn speech_gathers_into_moving_accents_with_soft_edges() {
    let mut loudest = 0_f32;
    let mut quietest = 1_f32;
    let mut crossings = std::collections::BTreeSet::new();
    for frame in 0..=240 {
        let t = frame as f64 / 60.;
        let wave = speech(t, 1.);
        let next = speech(t + 0.001, 1.);
        let mut previous = 0_f32;
        let mut peak = 0_f32;
        let mut count = 0;
        for i in -52..=52 {
            let x = i as f32 / 52.;
            let (y, heat) = wave(x);
            let (later, glow) = next(x);
            assert!(y.abs() <= 1. && (0.08..=1.).contains(&heat));
            assert!((later - y).abs() < 0.025 && (glow - heat).abs() < 0.025);
            if x.abs() == 1. { assert_eq!((y, heat), (0., 0.08)); }
            if y * previous < 0. { count += 1; }
            peak = peak.max(y.abs());
            previous = y;
        }
        crossings.insert(count);
        loudest = loudest.max(peak);
        quietest = quietest.min(peak);
    }
    assert!(loudest > 0.9 && quietest < 0.7 && crossings.len() > 2);
}

#[test]
fn speech_keeps_one_pixel_per_column_and_stays_inside_the_grip() {
    for (width, header) in [(320., FULL_HEADER), (160., FULL_HEADER), (320., HEADER_HEIGHT), (96., COMPACT_HEADER_HEIGHT)] {
        let height = height(header);
        let bounds = Bounds::new(point(px(0.), px(0.)), gpui::size(px(width), px(height)));
        for i in 0..100 {
            let indicator = Indicator { busy: true, height, seconds: i as f64 / 25., voice: 1. };
            let line: Vec<_> = indicator.line(bounds, false).map(|(p, _, _, power)| {
                assert!(power > 0. && power <= VOICE_POWER);
                p
            }).collect();
            if width == 320. { assert_eq!(line.len(), 105); }
            assert!(line.windows(2).all(|p| p[1].x - p[0].x == px(3.) && (p[1].y - p[0].y).abs() < px(5.)));
            assert!(line.iter().all(|p| p.y >= px(1.) && p.y <= px(height - 1.)));
            assert!(indicator.line(bounds, true).all(|(p, _, _, power)| p.y == bounds.center().y && power == 0.));
        }
    }
}

#[test]
fn scan_lights_each_cell_in_both_directions_and_keeps_the_trail() {
    for i in 0..=80 {
        let x = i as f32 / 80.;
        for phase in [x, (2. - x) % 2.] {
            assert!(scan(phase, i - 40, 40) > 0.999);
        }
    }
    for phase in [0., 1., 2.] {
        assert_eq!((-40..=40).filter(|x| scan(phase, *x, 40) > 0.).count(), 1);
    }
    assert!(scan(0.5, -8, 40) > 0.);
    assert_eq!(scan(0.5, -10, 40), 0.);
    assert!(scan(0.5, -2, 40) > scan(0.5, 2, 40));
    assert!(scan(1.5, -2, 40) < scan(1.5, 2, 40));
    for i in 0..=640 {
        let phase = i as f32 / 320.;
        let values: Vec<_> = (-40..=40).map(|x| scan(phase, x, 40)).collect();
        let (peak, _) = values.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).unwrap();
        assert!(values[..=peak].windows(2).all(|s| s[0] <= s[1]));
        assert!(values[peak..].windows(2).all(|s| s[0] >= s[1]));
        assert!((1..=11).contains(&values.iter().filter(|&&x| x > 0.).count()));
    }
}

#[test]
fn run_pixels_register_local_lights_only_when_enabled() {
    struct Probe(content_glass::Frame, f32);
    impl gpui::Render for Probe {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let run = Indicator { busy: true, height: 28., seconds: 1.05, voice: self.1 };
            content_glass::collect(div().w(px(320.)).h(px(run.height)).child(run.paint(0., false)), self.0.clone(), true)
        }
    }
    gpui_platform::headless().run(|cx| {
        let frame = content_glass::Frame::default();
        let bounds = Bounds::new(point(px(0.), px(0.)), gpui::size(px(320.), px(100.)));
        let options = gpui::WindowOptions { window_bounds: Some(gpui::WindowBounds::Windowed(bounds)), ..Default::default() };
        let win = cx.open_window(options, |_, cx| cx.new(|_| Probe(frame.clone(), 0.))).unwrap();
        gpui::AnyWindowHandle::from(win).update(cx, |view, window, cx| {
            let view = view.downcast::<Probe>().ok().unwrap();
            for (enabled, voice) in [(false, 0.), (true, 0.), (true, 1.), (false, 1.)] {
                view.update(cx, |probe, _| probe.1 = voice);
                frame.borrow_mut().lighting = enabled;
                window.refresh();
                window.draw(cx).clear(cx);
                let lights = &frame.borrow().lights;
                if enabled && voice == 1. {
                    assert_eq!(lights.len(), 105);
                    assert!(lights.iter().all(|lamp| lamp.power > 0. && lamp.power <= VOICE_POWER));
                    assert!(lights[0].power < VOICE_POWER * 0.1);
                    assert!(lights.iter().any(|lamp| lamp.power > 10. * lights[0].power));
                } else if enabled {
                    assert!((1..=11).contains(&lights.len()), "{lights:?}");
                    assert!(lights.iter().all(|lamp| (lamp.center[0] - 160.).abs() <= 30. && lamp.power > 0.));
                    assert!(lights.iter().any(|lamp| lamp.power == SCAN_POWER));
                } else { assert!(lights.is_empty()); }
            }
        }).unwrap();
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}

#[test]
fn run_indicator_switches_between_activity_and_pixels_without_moving_the_grip() {
    let mut meter = Meter::default();
    let height = meter.style.height(FULL_HEADER);
    let activity = SessionControls { revision: 7, phase: RunPhase::Thinking, ..Default::default() };
    assert_eq!(meter.frame(Some(&activity), None, 0., false, height).label(), "思考中");
    assert!(meter.frame(Some(&activity), Some(InteractionKind::Permissions), 1., false, height).label().contains("权限"));
    assert!(meter.frame(None, None, 2., false, height).text.is_none());
    meter.style = RunStyle::Pixels;
    assert_eq!(meter.style.height(FULL_HEADER), height);
    let frame = meter.frame(Some(&activity), None, 3., false, height);
    assert!(frame.pixels.busy && frame.text.is_none());
}

#[test]
fn speech_opens_and_releases_without_restarting_on_every_delta() {
    let mut meter = Meter::default();
    let mut sample = |t, at| meter.sample(Some((1, at)), t, false, 28.).voice;
    assert_eq!(sample(0., None), 0.);
    assert_eq!(sample(0.1, Some(Instant::now())), 0.);
    assert!(sample(0.14, Some(Instant::now())) > 0.);
    assert_eq!(sample(0.24, Some(Instant::now())), 1.);
    let paused = Some(Instant::now() - std::time::Duration::from_secs(1));
    assert_eq!(sample(0.4, paused), 1.);
    let mid = sample(0.5, paused);
    assert!(mid > 0. && mid < 1.);
    assert_eq!(sample(0.5, Some(Instant::now())), mid);
    assert_eq!(meter.sample(Some((2, None)), 0.6, false, 28.).voice, 0.);
    assert!(!meter.sample(None, 0.7, false, 28.).busy);
    assert_eq!(meter.sample(Some((2, Some(Instant::now()))), 0.8, true, 28.).voice, 0.);
}
