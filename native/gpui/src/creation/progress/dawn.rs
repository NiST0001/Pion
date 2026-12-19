//! A miniature of the dawn sea and the sanctuary's travelling rim light.
use crate::{controls::ember, theme::SIGNAL_ORANGE};
use gpui::{BorderStyle, Bounds, Pixels, Point, Rgba, Window, fill, outline, point, px, rgb, size};
use pion_ui::effects::motion::bump;
use std::f32::consts::TAU;

pub(super) const WIDTH: f32 = 560.;
pub(super) const HEIGHT: f32 = 252.;
pub(super) const SKY: u32 = 0x0d0e11;
const IVORY: u32 = 0xfffade;
const GOLD: u32 = 0xffb046;
const SILVER: u32 = 0xa5bed8;
const RADIUS: f32 = 56.;
const SUN_Y: f32 = -34.;
const HORIZON: f32 = 34.;

pub(super) fn paint(rect: Bounds<Pixels>, phase: f32, contrast: bool, window: &mut Window) {
    let scale = (rect.size.width.as_f32() / WIDTH).min(rect.size.height.as_f32() / HEIGHT);
    let mut scene = Dawn { window, center: rect.center(), scale };
    if contrast {
        let white = rgb(0xffffff);
        scene.ring(0., 3., white);
        scene.tile(0., 0., 50., 3., white);
        scene.tile(0., 0., 3., 50., white);
        return;
    }
    let angle = phase - 0.59;
    let (sin, cos) = angle.sin_cos();
    let (x, y) = (RADIUS * cos, RADIUS * sin);
    scene.sky(phase);
    scene.orbit(angle);
    scene.star(x, SUN_Y + y, 10.);
    scene.star(-x, SUN_Y - y, 6.);
    scene.star(0., SUN_Y, 14.5 + 1.5 * (2. * phase).cos());
    scene.sea(phase, x);
}

struct Dawn<'a> {
    window: &'a mut Window,
    center: Point<Pixels>,
    scale: f32,
}

impl Dawn<'_> {
    fn rect(&self, x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
        let center = self.center + point(px(x * self.scale), px(y * self.scale));
        let snap = |v| self.window.pixel_snap(px(v * self.scale)).max(px(1.));
        Bounds::centered_at(center, size(snap(w), snap(h)))
    }

    fn tile(&mut self, x: f32, y: f32, w: f32, h: f32, ink: Rgba) {
        self.window.paint_quad(fill(self.rect(x, y, w, h), ink));
    }

    fn glow(&mut self, x: f32, y: f32, w: f32, h: f32, blur: f32, power: f32) {
        let bounds = self.rect(x, y, w, h);
        ember::glow(self.window, bounds, 2. * blur * self.scale, power);
    }

    fn star(&mut self, x: f32, y: f32, r: f32) {
        self.glow(x, y, 4. * r, 4. * r, 1.5 * r, 0.39);
        self.glow(x, y, 1.7 * r, 1.7 * r, 0.64 * r, 0.91);
        self.glow(x, y, r, 0.75 * r, 0.26 * r, 0.97);
        for (reach, alpha) in [(1., 0.21), (0.6, 0.46), (0.32, 0.9)] {
            let ink = rgb(IVORY).opacity(alpha);
            self.tile(x, y, 6. * r * reach, 1., ink);
            self.tile(x, y, 1., 4.5 * r * reach, ink);
        }
        for i in 1..=5 {
            let step = i as f32;
            self.tile(x, y, 0.05 * r * step.powi(2), 0.044 * r * (6. - step).powi(2), rgb(IVORY));
        }
    }

    fn sky(&mut self, phase: f32) {
        self.glow(0., SUN_Y, 170., 156., 40., 0.3);
        // Keep each sky pixel fixed as the panel resizes. Only its luminance changes.
        for i in 0..(112. * self.scale).round() as usize {
            let n = i as f32;
            let x = ((n * 0.618034).fract() - 0.5) * 540.;
            let y = ((n * 0.27943).fract() - 0.5) * 143. - 46.;
            if x * x + (y - SUN_Y).powi(2) < (RADIUS + 4.).powi(2) { continue; }
            let gain = (0.42 + 0.36 * (2. * phase + 5. * n).sin()) * (1. - (x / 270.).powi(2));
            let side = if i % 6 == 0 { 2. } else { 1. };
            self.tile(x, y, side, side, rgb(if i % 3 == 0 { SILVER } else { GOLD }).opacity(gain));
            if i % 23 == 3 && x.abs() > 82. {
                self.glow(x, y, 10., 10., 4., gain * 0.7);
                self.tile(x, y, 1., 10., rgb(IVORY).opacity(gain));
                self.tile(x, y, 10., 1., rgb(IVORY).opacity(gain));
            }
        }
    }

    fn ring(&mut self, y: f32, width: f32, ink: Rgba) {
        let d = 2. * RADIUS + width;
        let bounds = self.rect(0., y, d, d);
        self.window.paint_quad(outline(bounds, ink, BorderStyle::Solid)
            .corner_radii(bounds.size.width * 0.5).border_widths(px(width * self.scale)));
    }

    fn orbit(&mut self, angle: f32) {
        // Mask the broad glow with a dark disc, then build the fine inner and outer rim.
        let d = 2. * RADIUS;
        self.glow(0., SUN_Y, d, d, 13., 0.86);
        self.glow(0., SUN_Y, d, d, 4., 1.);
        let disc = self.rect(0., SUN_Y, d, d);
        self.window.paint_quad(fill(disc, rgb(SKY)).corner_radii(disc.size.width * 0.5));
        for (width, gain) in [(26., 0.067), (15., 0.12), (9., 0.2), (5., 0.27)] {
            self.ring(SUN_Y, width, rgb(SIGNAL_ORANGE).opacity(gain));
        }
        self.ring(SUN_Y, 2., rgb(GOLD).opacity(0.91));
        self.ring(SUN_Y, 1., rgb(IVORY).opacity(0.87));
        let count = (112. * self.scale).round() as usize;
        for i in 0..count {
            let a = TAU * i as f32 / count as f32;
            let gain = (0.5 + 0.5 * (2. * (a - angle)).cos()).powi(5);
            let (sin, cos) = a.sin_cos();
            let side = 1. + 2. * gain;
            self.tile(RADIUS * cos, SUN_Y + RADIUS * sin, side, side, rgb(IVORY).opacity(0.35 + 0.65 * gain));
            self.tile(65. * cos, SUN_Y + 65. * sin, 1., 1., rgb(IVORY).opacity(0.18 + 0.73 * gain));
        }
    }

    fn sea(&mut self, phase: f32, light_x: f32) {
        self.glow(0., HORIZON, 358., 24., 24., 0.24);
        self.glow(0., HORIZON, 196., 12., 9., 0.78);
        self.glow(0., HORIZON, 108., 4., 2., 1.);
        self.glow(light_x * 0.46, 58., 78., 37., 15., 0.31);
        for i in -36..=36 {
            let x = i as f32 * 7.;
            let gain = falloff(x, 110.);
            self.tile(x, HORIZON, 6., 1., warm(gain).opacity(gain * bump(x, 360.)));
        }
        // The wave travels through fixed, staggered facets. Nearer rows spread apart.
        let rows = (5. + 8. * self.scale).round() as i32;
        let half = (10. + 15. * self.scale).round() as i32;
        for row in 0..rows {
            let z = row as f32 / rows as f32;
            let y = HORIZON + 4. + 42.5 * z * (1. + z);
            let pitch = (225. + 75. * z) / half as f32;
            for col in -half..=half {
                let x = (col as f32 + (row as f32 * 0.618034).fract() - 0.5) * pitch;
                let ink = reflection(x, z, phase, light_x);
                if ink.a < 0.01 { continue; }
                let w = 0.55 + 0.32 * (col as f32 * 0.273 + row as f32 * 0.643).rem_euclid(1.);
                self.tile(x, y, w * pitch, 1. + z * 2.75, ink);
            }
        }
    }
}

fn falloff(x: f32, width: f32) -> f32 { 1. / (1. + (x / width).powi(2)) }
fn warm(gain: f32) -> Rgba { rgb(SIGNAL_ORANGE).blend(rgb(IVORY).opacity(gain)) }

fn reflection(x: f32, z: f32, phase: f32, light_x: f32) -> Rgba {
    let shift = (4. + 12. * z) * (3. * phase + 23.4 * z).sin();
    let core = falloff(x + shift, 16. + 18. * z);
    let rim = falloff(x + shift - light_x, 13. + 13. * z);
    let swell = 0.5 + 0.5 * (0.047 * x + 18.7 * z - 2. * phase).sin();
    let ripple = 0.5 + 0.5 * (0.09 * x - 31.2 * z + 3. * phase).cos();
    let fire = (1.6 * core + 1.14 * rim) * (0.35 + 0.85 * swell) * (0.35 + 0.83 * ripple);
    let gain = (fire + (0.06 + 0.53 * swell) * ripple) * bump(x, 280.) * bump(z, 1.21);
    rgb(SILVER).blend(warm(gain).opacity(1.55 * core + 1.1 * rim)).opacity(gain)
}

#[test]
fn wake_follows_the_rim_light_and_loops_without_a_cut() {
    assert!(reflection(56., 0., 0., 56.).a > reflection(56., 0., 0., -56.).a);
    for x in [-56., 0., 56.] {
        for z in [0., 0.4, 0.8] {
            let start = reflection(x, z, 0., 56.);
            let end = reflection(x, z, TAU, 56.);
            assert!((start.a - end.a).abs() < 0.00001 && (start.g - end.g).abs() < 0.00001);
        }
    }
}
