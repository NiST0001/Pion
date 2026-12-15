//! The measured rail drives the optical inlay, finite emitters and foreground ink.
use super::*;
use crate::controls::{content_glass, ember::Pixel};
use gpui::{BoxShadow, PathBuilder, fill, linear_color_stop, linear_gradient, point, size};
use pion_raytrace_lab::ui_material::{UI_GOLD, UI_GOLD_SRGB};
use pion_ui::effects::motion::{Cycle, bump};
use std::f32::consts::TAU;

const IVORY: u32 = 0xfff4d9;

#[derive(Clone, Copy)]
struct Star {
    f: Filament,
    center: Point<Pixels>,
    radius: f32,
}

impl Ruler {
    fn pitch(self, bounds: Bounds<Pixels>) -> f32 {
        bounds.size.width.as_f32() / self.0.saturating_sub(1).max(1) as f32
    }

    pub(super) fn rail<E: Styled + ParentElement>(self, element: E, palette: NativePalette,
        cursor: Option<Filament>, now: f64, bursts: Vec<Burst>,
    ) -> E {
        let contrast = palette == NativePalette::Contrast;
        element.relative().w_full().child(canvas(move |bounds, window, cx| {
            let mut pixels = Vec::new();
            let star = cursor.map(|f| {
                let star = Star::new(f, bounds, self.pitch(bounds));
                if !contrast {
                    let diameter = px(2. * star.radius);
                    content_glass::star(Bounds::centered_at(star.center, size(diameter, diameter)), window);
                    star.light(bounds, self.0 > 1, window);
                    if self.0 > 1 && f.x > 0. && f.power() > 0. && !cx.reduce_motion()
                        && window.content_mask().bounds.intersect(&bounds) == bounds {
                        star.sparks(bounds, now, &mut pixels, window);
                        window.request_animation_frame();
                    }
                }
                star
            });
            if !bursts.is_empty() && window.content_mask().bounds.intersect(&bounds) == bounds {
                for burst in bursts { burst.measure(bounds, now, &mut pixels, window); }
                window.request_animation_frame();
            }
            let stops = self.stops(bounds, star, contrast, window);
            (star, stops, pixels)
        }, move |bounds, (star, stops, pixels), window, _| {
            if self.0 > 1 { paint_axis(bounds, star, contrast, window); }
            for stop in stops { stop.paint(window); }
            if let Some(star) = star { star.paint(contrast, window); }
            for (pixel, center, gain) in pixels {
                if gain > 0. { glow(window, Bounds::centered_at(center, size(px(2.), px(2.))), 1.5, 0.48 * gain); }
                pixel.paint(window);
            }
        }).absolute().inset_0().size_full())
    }

    fn stops(self, bounds: Bounds<Pixels>, star: Option<Star>, contrast: bool, window: &Window) -> Vec<Stop> {
        let side = px((self.pitch(bounds) * 0.30).clamp(4., 10.));
        (0..self.0).filter_map(|i| {
            let t = self.fraction(i);
            let center = point(bounds.left() + bounds.size.width * t, bounds.center().y);
            // Retract the square under the approaching star. Its light follows
            // the displayed position, including a reversal between two stops.
            let opacity = star.map_or(1., |s| {
                let gap = (center.x - s.center.x).abs().as_f32() - 0.42 * s.radius;
                1. - bump(gap.max(0.), 0.5 * s.radius)
            });
            if opacity == 0. { return None; }
            let covered = star.filter(|s| t < s.f.x);
            let heat = covered.map_or(0., |s| s.f.heat());
            let frame = if contrast { rgb(0xffffff) } else {
                rgb(0xbcb7ae).opacity(0.72).blend(rgb(UI_GOLD_SRGB).alpha(heat))
            };
            let core = if contrast { rgb(0xffffff) } else { rgb(0xd7d3cb).blend(rgb(IVORY).alpha(heat)) };
            let power = covered.map_or(0., |s| 1.65 * s.f.power() * opacity);
            let pixel = Pixel::measure(window, center, (side * 0.56).as_f32(), core.opacity(opacity), power);
            Some(Stop { bounds: Bounds::centered_at(center, size(side, side)), frame: frame.opacity(opacity), pixel, glow: power })
        }).collect()
    }
}

struct Stop { bounds: Bounds<Pixels>, frame: Rgba, pixel: Pixel, glow: f32 }

impl Stop {
    fn paint(self, window: &mut Window) {
        if self.glow > 0. { glow(window, self.bounds, 3., 0.21 * self.glow); }
        window.paint_quad(fill(self.bounds, gpui::rgba(0)).border_widths(px(1.)).border_color(self.frame));
        self.pixel.paint(window);
    }
}

fn glow(window: &mut Window, bounds: Bounds<Pixels>, blur: f32, strength: f32) {
    window.paint_drop_shadows(bounds, (bounds.size.height * 0.5).into(), &[BoxShadow {
        color: rgb(crate::theme::SIGNAL_ORANGE).opacity(strength).into(),
        offset: Default::default(), blur_radius: px(blur * 0.5), spread_radius: px(0.), inset: false,
    }]);
}

fn paint_axis(bounds: Bounds<Pixels>, star: Option<Star>, contrast: bool, window: &mut Window) {
    let line = |width, height| Bounds::new(point(bounds.left(), bounds.center().y - px(height * 0.5)), size(width, px(height)));
    let bed = if contrast { rgb(0xffffff) } else { rgb(0xc9c3b9).opacity(0.52) };
    window.paint_quad(fill(line(bounds.size.width, 1.), bed));
    let Some(star) = star else { return; };
    let span = star.center.x - bounds.left();
    if span <= px(0.) { return; }
    if contrast {
        window.paint_quad(fill(line(span, 3.), bed));
        return;
    }
    let f = star.f;
    if f.power() > 0. { glow(window, line(span, 1.5), 2.5, 0.48 * f.power()); }
    window.paint_quad(fill(line(span, 1.5), f.ink().opacity(0.48)));
    window.paint_quad(fill(line(span, 1.), linear_gradient(90.,
        linear_color_stop(rgb(UI_GOLD_SRGB).opacity(0.76 * f.heat()), 0.),
        linear_color_stop(rgb(IVORY).opacity(0.86 * f.heat()), 1.))));

    // Draw the filament out into a fine, tapered flare as it meets the star.
    let c = star.center;
    let tail = point(c.x - span.min(px(star.radius * 1.85)), c.y);
    let shoulder = point(c.x - span.min(px(star.radius * 0.36)), c.y);
    let mut flare = PathBuilder::fill();
    flare.move_to(tail);
    flare.curve_to(point(c.x, c.y - px(star.radius * 0.075)), shoulder);
    flare.line_to(point(c.x, c.y + px(star.radius * 0.075)));
    flare.curve_to(tail, shoulder);
    flare.close();
    if let Ok(path) = flare.build() { window.paint_path(path, rgb(IVORY).opacity(0.37 * f.heat())); }
}

impl Star {
    fn new(f: Filament, bounds: Bounds<Pixels>, pitch: f32) -> Self {
        // Half a label cell plus the inner margin is available even at the end stops.
        let radius = (bounds.size.height.as_f32() * 0.5 - 3.).min(pitch * 0.5 + 6.).min(pitch * 0.74)
            * (0.69 + 0.06 * f.level + 0.025 * f.hover);
        Self { f, center: f.center(bounds), radius }
    }

    fn light(self, bounds: Bounds<Pixels>, has_axis: bool, window: &Window) {
        let power = self.f.power();
        if power <= 0. { return; }
        let c = self.center;
        let span = (c.x - bounds.left()).as_f32();
        if has_axis && span > 0. {
            // Inset the capsule ends by their radius. Even its rounded caps
            // stay on the covered side of the current (possibly moving) stop.
            let stroke = 1.75_f32.min(span);
            let inset = px(stroke * 0.5);
            let start = point(bounds.left() + inset, c.y);
            let end = point(c.x - inset, c.y);
            // At the first fraction of a stop the two caps form a single disc.
            content_glass::light(window, start, (end.x > start.x).then_some(end), stroke, 1.55 * power, UI_GOLD);
        }
        let half = px((self.f.height() * 0.5).min(self.radius * 0.52));
        content_glass::light(window, point(c.x, c.y - half), Some(point(c.x, c.y + half)), 3., 1.9 * power, UI_GOLD);
    }

    fn at(self, angle: f32, radius: f32) -> Point<Pixels> {
        let (sin, cos) = angle.sin_cos();
        point(self.center.x + px(cos * radius), self.center.y + px(sin * radius))
    }

    fn sparks(self, bounds: Bounds<Pixels>, seconds: f64,
        pixels: &mut Vec<(Pixel, Point<Pixels>, f32)>, window: &Window) {
        let power = self.f.power();
        for (x, y, side, gain) in dust((self.center.x - bounds.left()).as_f32(), seconds) {
            let center = point(bounds.left() + px(x), self.center.y + px(y));
            let ink = rgb(UI_GOLD_SRGB).blend(rgb(IVORY).alpha(gain));
            let pixel = Pixel::measure(window, center, side, ink.opacity(gain * self.f.heat()), 1.7 * gain * power);
            pixels.push((pixel, center, gain * power));
        }
    }

    fn paint(self, contrast: bool, window: &mut Window) {
        let white = rgb(0xffffff);
        let r = self.radius;
        if contrast {
            self.star(window, 0.75, PathBuilder::fill(), white);
            self.star(window, 0.36, PathBuilder::fill(), rgb(0));
            return;
        }
        let power = self.f.power();
        let gold = self.f.ink().blend(rgb(IVORY).opacity(0.34));
        if power > 0. {
            glow(window, Bounds::centered_at(self.center, size(px(r * 0.42), px(r * 0.42))), 4.5, 0.48 * power);
        }
        // Two opposed slivers pick out the bevel without filling in the glass.
        let mut facets = PathBuilder::fill();
        let cut = px(r * 0.90_f32.hypot(0.15));
        for angle in [0., TAU * 0.5] {
            let tip = self.at(angle, r * 0.75);
            facets.move_to(tip);
            facets.arc_to(point(cut, cut), px(0.), false, false, self.at(angle + TAU * 0.25, r * 0.75));
            facets.curve_to(tip, self.center);
            facets.close();
        }
        if let Ok(path) = facets.build() { window.paint_path(path, rgb(IVORY).opacity(0.31)); }
        self.star(window, 0.75, PathBuilder::stroke(px(0.9)), linear_gradient(126.,
            linear_color_stop(white.opacity(0.84), 0.), linear_color_stop(gold.opacity(0.54), 1.)));
        self.star(window, 0.54, PathBuilder::fill(), self.f.ink().opacity(0.26 + 0.13 * power));
        self.star(window, 0.52, PathBuilder::stroke(px(1.)), gold.opacity(0.93));
        self.star(window, 0.31, PathBuilder::fill(), rgb(IVORY).blend(white.opacity(self.f.heat())));
    }

    fn star(self, window: &mut Window, scale: f32, mut path: PathBuilder, ink: impl Into<gpui::Background>) {
        // Match the four circular cuts of the inlay (0.90R centre, 0.75R tip).
        let tip = self.radius * scale;
        let radius = px(tip * 1.2_f32.hypot(0.2));
        path.move_to(self.at(0., tip));
        for i in 1..=4 {
            path.arc_to(point(radius, radius), px(0.), false, false, self.at(i as f32 * TAU / 4., tip));
        }
        path.close();
        if let Ok(path) = path.build() { window.paint_path(path, ink); }
    }
}

/// Fixed world-space lanes. Changing the lit length only moves the fade edge.
pub(super) fn dust(span: f32, seconds: f64) -> impl Iterator<Item = (f32, f32, f32, f32)> {
    const STEP: f32 = 48.;
    (0..(span / STEP).ceil() as usize).filter_map(move |i| {
        let n = i as f32;
        let seed = ((n + 1.) * 0.618034).fract();
        let cycle = Cycle { period: 2.6 + 1.8 * (n * 0.37).fract(), phase: 0. };
        let u = (cycle.progress(seconds) + seed).fract();
        let x = STEP * (n + u);
        let edge = x.min(span - x);
        if edge < 1. { return None; }
        let side = if i % 2 == 0 { 1. } else { -1. };
        let y = side * (4. + 9. * seed + 2. * (TAU * (u + seed)).sin()) * (1. - u * u);
        let gain = (1. - bump(u.min(1. - u), 0.16)) * (1. - bump(edge, 12.));
        Some((x, y, if i % 3 == 1 { 1. } else { 2. }, gain * (0.52 + 0.45 * seed)))
    })
}

/// A receipt owns its stop, independent of the gliding thumb or any later gesture.
#[derive(Clone, Copy)]
pub(super) struct Burst {
    start: f64,
    x: f32,
    strength: f32,
    phase: f32,
}

impl Burst {
    const SECONDS: f64 = 0.54;

    pub(super) fn new(start: f64, pos: usize, scale: &ThinkingScale, ticket: u64) -> Self {
        let x = Ruler::new(scale).fraction(pos);
        let levels = crate::p4_models::THINKING_LEVELS;
        let strength = levels.iter().position(|&label| label == scale.levels[pos].1)
            .map_or(x, |i| i as f32 / (levels.len() - 1) as f32);
        Self { start, x, strength, phase: (ticket % 997) as f32 * 2.4 }
    }

    pub(super) fn alive(self, now: f64) -> bool { now - self.start < Self::SECONDS }

    fn radius(self, height: f32) -> f32 {
        (height * 0.5 + 3.) * (0.42 + 0.58 * self.strength)
    }

    fn measure(self, bounds: Bounds<Pixels>, now: f64, pixels: &mut Vec<(Pixel, Point<Pixels>, f32)>, window: &Window) {
        let age = ((now - self.start) / Self::SECONDS) as f32;
        let c = point(bounds.left() + bounds.size.width * self.x, bounds.center().y);
        let r = self.radius(bounds.size.height.as_f32());
        let warm = rgb(UI_GOLD_SRGB);
        // Sample a thin expanding front on a square lattice, mirroring each
        // column at the diagonals. Only the flying embers need finite lights.
        let t = (age * 1.45).min(1.);
        if t < 1. {
            let grid = window.pixel_snap(px(2.5));
            let radius = (r * (1. - 0.88 * (1. - t).powi(3)) / grid.as_f32()).max(1.);
            let gain = (1. - t * t) * 0.84;
            let ink = rgb(IVORY).blend(warm.alpha(t)).opacity(gain);
            for x in 0..=radius as i32 {
                let y = (radius * radius - (x * x) as f32).sqrt().round() as i32;
                if y < x { break; }
                for (a, b) in [(x,y), (y,-x), (-x,-y), (-y,x)] {
                    let mut cell = |a: i32, b: i32| {
                        let center = point(c.x + grid * a as f32, c.y + grid * b as f32);
                        pixels.push((Pixel::measure(window, center, grid.as_f32(), ink, 0.), center, 0.));
                    };
                    cell(a, b);
                    if x != 0 && x != y { cell(b, a); }
                }
            }
        }
        for i in 0..(9 + (self.strength * 18.) as usize) {
            let n = i as f32;
            let seed = (n * 0.754878 + 0.27).fract();
            let u = (age / (0.62 + 0.38 * seed)).min(1.);
            if u >= 1. { continue; }
            let angle = self.phase + n * 2.39996 + 0.35 * (n * 7.8).sin();
            let (sin, cos) = angle.sin_cos();
            let distance = r * (0.5 + 0.6 * seed) * (1. - (1. - u).powi(3));
            let center = point(c.x + px(cos * distance), c.y + px(sin * distance + 5. * u * u));
            let gain = 1. - u * u;
            let ink = warm.blend(rgb(IVORY).alpha(gain * seed)).opacity(gain);
            let side = if i % 4 == 0 { 3. } else { 2. };
            let light = gain * GLOW_GAIN;
            pixels.push((Pixel::measure(window, center, side, ink, 0.85 * light), center, light));
        }
    }
}
