//! One pixel per column. The live text envelope bends the same line that scans while waiting.
use super::*;
use crate::controls::ember::Pixel;
#[cfg(test)]
use crate::controls::content_glass;
use std::f32::consts::TAU;

pub(super) const FULL_HEADER: f32 = 68.;

pub(super) fn height(header: f32) -> f32 {
    (header - 36.).clamp(9., 28.)
}

#[derive(Default)]
pub(super) struct Meter {
    selection: Option<u64>,
    started: f64,
    voice: ScalarTransition,
}

impl Meter {
    pub(super) fn sample(&mut self, activity: Option<(u64, Option<Instant>)>, now: f64, immediate: bool, height: f32) -> Indicator {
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

#[derive(Clone, Copy)]
pub(super) struct Indicator {
    pub busy: bool,
    pub height: f32,
    seconds: f64,
    voice: f32,
}

// One cell after another, including the decaying trail from the previous
// direction at each turn. Use cell units so integer steps land exactly on grid.
fn scan(phase: f32, col: i32, half: i32) -> f32 {
    if half == 0 { return 1.; }
    let span = (2 * half) as f32;
    let step = phase * span;
    let pos = (col + half) as f32;
    let head = span - (step - span).abs();
    let core = (1. - (pos - head).abs()).max(0.);
    let age = (step - pos).rem_euclid(2. * span).min((step + pos).rem_euclid(2. * span));
    let tail = (1. - age / 10.).max(0.).powi(2);
    tail.max(core)
}

// Fixed nodes: temporal envelopes change the height of each lobe, never its x.
const SCAN_POWER: f32 = 4.8;
const VOICE_POWER: f32 = 2.2;

fn speech(x: f32, t: f32) -> f32 {
    let beat = TAU * 2.55 * t + 0.72 * (TAU * 0.65 * t).sin();
    let stress = 0.66 + 0.34 * beat.cos();
    let phrase = 0.80 + 0.20 * (TAU * 0.45 * t).cos();
    let accent = (TAU * 1.35 * t + 2. * (x * 7.).cos()).sin();
    // Narrow the shoulders without moving the nodes or changing the beat.
    let lobe = (TAU * 2. * x).sin();
    lobe.powi(3) * (0.75 + 0.25 * accent) * stress * phrase * (1. - x.powi(4))
}

impl Indicator {
    fn line(self, bounds: Bounds<Pixels>, forced: bool) -> impl Iterator<Item = (gpui::Point<Pixels>, f32, f32)> {
        let center = bounds.center();
        let pitch = 3.;
        let half = ((bounds.size.width.as_f32() / pitch - 1.) * 0.5).floor() as i32;
        let depth = ((bounds.size.height.as_f32() - pitch) * 0.5).max(0.);
        let phase = (self.seconds / 2.1).rem_euclid(2.) as f32;
        let t = self.seconds.rem_euclid(20.) as f32;
        (-half..=half).map(move |col| {
            let u = col as f32 / half.max(1) as f32;
            let y = if forced || self.voice == 0. { 0. } else { speech(u, t) * self.voice * depth };
            let pos = point(center.x + px(col as f32 * pitch), center.y + px(y));
            let light = if self.busy && !forced {
                (1. - self.voice) * scan(phase, col, half) * SCAN_POWER + self.voice * VOICE_POWER
            } else { 0. };
            (pos, u, light)
        })
    }

    pub(super) fn paint(self, gain: f32, forced: bool) -> impl IntoElement {
        canvas(move |bounds, window, _| {
            self.line(bounds, forced).map(|(center, u, light)| {
                let side = if forced && !self.busy { 1. } else { 2. };
                let base = (0.26 + 0.16 * gain) * (1. - 0.55 * u.powi(8));
                let lit = (light / VOICE_POWER).min(1.);
                let color = if forced { rgb(0xffffff) } else {
                    let core = rgb(crate::theme::SIGNAL_ORANGE).blend(rgb(0xffdf9c).alpha((light - VOICE_POWER).max(0.) / (SCAN_POWER - VOICE_POWER)));
                    rgb(0xf5f5f5).blend(core.alpha(lit)).opacity(base + (0.72 - base) * lit)
                };
                Pixel::measure(window, center, side, color, light)
            }).collect::<Vec<_>>()
        }, |_, pixels, window, _| {
            for pixel in pixels { pixel.paint(window); }
        }).size_full()
    }
}

#[test]
fn speech_keeps_one_pixel_per_column_and_stays_inside_the_grip() {
    assert!(speech(0.0625, 0.) < 0.5 * speech(0.125, 0.));
    for header in [FULL_HEADER, HEADER_HEIGHT, COMPACT_HEADER_HEIGHT] {
        let height = height(header);
        let bounds = Bounds::new(point(px(0.), px(0.)), gpui::size(px(320.), px(height)));
        for i in 0..100 {
            let indicator = Indicator { busy: true, height, seconds: i as f64 / 25., voice: 1. };
            let line: Vec<_> = indicator.line(bounds, false).map(|(p, u, power)| {
                assert_eq!(power, VOICE_POWER);
                assert!(speech(u, 0.) * speech(u, indicator.seconds as f32) >= 0.);
                p
            }).collect();
            assert_eq!(line.len(), 105);
            assert!(line.windows(2).all(|p| p[1].x - p[0].x == px(3.)));
            assert!(line.iter().all(|p| p.y >= px(1.) && p.y <= px(height - 1.)));
            assert!(line.iter().any(|p| p.y < bounds.center().y));
            assert!(line.iter().any(|p| p.y > bounds.center().y));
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
    assert!(scan(0.5, -8, 40) > 0.);
    assert_eq!(scan(0.5, -10, 40), 0.);
    assert!(scan(0.5, -2, 40) > scan(0.5, 2, 40));
    assert!(scan(1.5, -2, 40) < scan(1.5, 2, 40));
    for i in 0..=640 {
        let phase = i as f32 / 320.;
        let count = (-40..=40).filter(|x| scan(phase, *x, 40) > 0.).count();
        assert!((1..=11).contains(&count));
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
                    assert!(lights.iter().all(|lamp| lamp.power == VOICE_POWER));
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
