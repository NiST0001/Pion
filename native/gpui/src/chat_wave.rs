//! Two finite status rails on one stationary guide. Layout, paint and lamps
//! share the same measured, piecewise-linear geometry.

use std::{cell::Cell, f64::consts::TAU, rc::Rc};

use gpui::{
    BorderStyle, Bounds, ContentMask, IntoElement, PathBuilder, Pixels, Rgba, Window, canvas,
    fill, point, prelude::*, px, quad, rgb, rgba, size,
};
use pion_raytrace_lab::ui_material::{UI_BLUE, UI_BLUE_SRGB, UI_GOLD, UI_GOLD_SRGB, UiLight};
use pion_ui::color::linear_to_srgb;

use super::{ChatFrameState, edges};

const MAX_STAGES: usize = 4;
const GUIDE_STEPS: usize = 8;
type Guide = [[f32; 2]; GUIDE_STEPS + 1];
const FIXED_STROKE: f32 = 0.85;
const LAMP_STROKE: f32 = 2.65;
const CELL_INSET: f32 = 2.5;
// One logical pixel beyond the thickest capsule at the label and lane edges.
const VERTICAL_CLEARANCE: f32 = LAMP_STROKE * 0.5 + 1.;
const BASE_TRAVEL_LIMIT: f32 = 6.8;
const TRAVEL_GAIN: f32 = 2.;
const WAVE_REACH: f32 = 164.;
const HOVER_REACH: f32 = 130.;
const RETRACT: f64 = 0.135;
const GROW: f64 = 0.25;
const FILM_BASE: u64 = 9300;
const FILM_POWER: f32 = 0.065;
const DEEP_TEAL: u32 = 0x254859;
const PENDING: u32 = 0x77909f;

#[derive(Default)]
pub(super) struct WaveMotion {
    stage: Option<(usize, usize)>,
    elapsed: f64,
    glide: Option<Glide>,
    envelope: Option<Envelope>,
    time: f64,
}

#[derive(Clone, Copy)]
struct Glide {
    from: f64,
    to: f64,
    velocity: f64,
    duration: f64,
}

impl Glide {
    fn sample(self, elapsed: f64) -> (f64, f64) {
        let t = (elapsed / self.duration).clamp(0., 1.);
        let d = self.to - self.from;
        let v = self.velocity * self.duration;
        // A Hermite with zero arrival velocity and 0 <= v <= 3d is monotone.
        let position = self.from + d * smooth(t) + v * t * (1. - t).powi(2);
        let velocity = (1. - t) * (6. * d * t + v * (1. - 3. * t)) / self.duration;
        (position.min(self.to), velocity.max(0.))
    }
}

#[derive(Clone, Copy)]
enum Envelope {
    Retract { from: f64, position: f64, glide: Option<Glide>, offset: f64 },
    Grow { start: f64 },
}

impl WaveMotion {
    pub(super) fn aim(&mut self, active: usize, count: usize, immediate: bool) {
        let previous = self.stage.replace((active, count));
        let Some((old, _)) = previous.filter(|&(_, n)| n == count && !immediate) else {
            self.elapsed = 0.;
            self.glide = None;
            self.envelope = None;
            return;
        };
        if old == active || matches!(self.envelope, Some(Envelope::Retract { .. })) { return; }
        let (position, velocity) = self.position(old);
        if active < old && (active as f64) < position {
            // Retire in place (or gently brake the in-flight edge) before
            // reappearing at the rewind target. No bright sweep through pending.
            self.envelope = Some(Envelope::Retract {
                from: self.strength(), position, glide: self.glide.take(), offset: self.elapsed,
            });
            self.elapsed = 0.;
        } else {
            let target = active as f64;
            let distance = target - position;
            if distance <= 0. {
                self.glide = None;
                return;
            }
            let duration = (0.33 + 0.05 * distance).min(0.48).min(if velocity > 0. {
                3. * distance / velocity
            } else { f64::INFINITY });
            // Keep the envelope clock while replacing the position curve.
            if let Some(Envelope::Grow { start }) = &mut self.envelope { *start -= self.elapsed; }
            self.elapsed = 0.;
            self.glide = Some(Glide { from: position, to: target, velocity, duration });
        }
    }

    pub(super) fn advance(&mut self, dt: f64) {
        if !dt.is_finite() || dt <= 0. { return; }
        self.time += dt;
        if self.glide.is_none() && self.envelope.is_none() { return; }
        self.elapsed += dt;
        if self.glide.is_some_and(|g| self.elapsed >= g.duration) { self.glide = None; }
        match self.envelope {
            Some(Envelope::Retract { .. }) if self.elapsed >= RETRACT => {
                self.elapsed -= RETRACT;
                self.envelope = (self.elapsed < GROW).then_some(Envelope::Grow { start: 0. });
            }
            Some(Envelope::Grow { start }) if self.elapsed - start >= GROW => self.envelope = None,
            _ => {}
        }
    }

    fn position(&self, active: usize) -> (f64, f64) {
        self.glide.map_or((active as f64, 0.), |g| g.sample(self.elapsed))
    }

    fn strength(&self) -> f64 {
        match self.envelope {
            Some(Envelope::Retract { from, .. }) => from * (1. - smooth(self.elapsed / RETRACT)),
            Some(Envelope::Grow { start }) => smooth((self.elapsed - start) / GROW),
            None => 1.,
        }
    }

    pub(super) fn moving(&self) -> bool { self.glide.is_some() || self.envelope.is_some() }

    pub(super) fn frame(&self, active: usize, count: usize) -> WaveFrame {
        let (position, strength, retiring) = if self.stage != Some((active, count)) {
            (active as f64, 1., false)
        } else if let Some(Envelope::Retract { position, glide, offset, .. }) = self.envelope {
            let t = (self.elapsed / RETRACT).clamp(0., 1.);
            let brake = RETRACT * t * (1. - t * 0.5);
            (glide.map_or(position, |g| g.sample(offset + brake).0), self.strength(), true)
        } else {
            (self.position(active).0, self.strength(), false)
        };
        WaveFrame { time: self.time, position, strength: strength as f32, retiring, marker_only: false }
    }
}

#[derive(Clone, Copy)]
pub(super) struct WaveFrame {
    time: f64,
    position: f64,
    strength: f32,
    retiring: bool,
    marker_only: bool,
}

impl WaveFrame {
    /// Static receipt: retain the measured marker without guide, rails or film.
    pub(super) fn marker_only(mut self) -> Self {
        self.marker_only = true;
        self
    }
}

#[derive(Clone, Default)]
pub(super) struct StageCenters(Rc<Cell<[Option<f32>; MAX_STAGES]>>);

impl StageCenters {
    pub(super) fn measure(&self, index: usize) -> impl IntoElement + use<> {
        let centers = self.clone();
        canvas(move |bounds, _, _| {
            let mut all = centers.0.get();
            all[index] = Some(bounds.center().x.as_f32());
            centers.0.set(all);
        }, |_, _, _, _| {}).w(px(12.)).h_full().flex_none()
    }

    pub(super) fn wave(&self, active: usize, count: usize, frame: WaveFrame, forced: bool,
        height: f32, label_center: f32, lamps: Option<ChatFrameState>,
        hover: super::status_hover::Hover, pointer: Option<super::status_hover::PointerListener>) -> impl IntoElement + use<>
    {
        let centers = self.clone();
        let physical = lamps.is_some();
        let hover_enabled = pointer.is_some();
        // Follows the marker children in the main layout. Sample the clipped
        // hover lane, geometry and lamps in the same prepaint, with no second layout.
        canvas(move |bounds, window, cx| {
            let (hover, hitbox) = hover.prepaint(bounds, hover_enabled, window, cx);
            let measured = (|| {
                let all = centers.0.get();
                let viewport = window.viewport_size();
                let viewport = [viewport.width.into(), viewport.height.into()];
                let lane = edges(bounds);
                let mask = intersect(edges(window.content_mask().bounds), [0., 0., viewport[0], viewport[1]])?;
                let clip = intersect(lane, mask)?;
                let track = Track::new(lane, clip, all.get(..count)?, active, frame, label_center, forced, hover)?;
                if let Some(lamps) = &lamps {
                    let mut snapshot = lamps.borrow_mut();
                    track.collect_lamps(clip, viewport, &mut snapshot.status_lights);
                }
                Some((track, all, clip))
            })();
            (measured, hitbox)
        }, move |bounds, (measured, hitbox), window, _| {
            if let Some((track, all, clip)) = measured {
                paint_track(window, bounds, &track, &all[..count], active, frame, forced, physical,
                    hover_enabled, label_center, clip);
            }
            super::status_hover::paint_pointer(hitbox, pointer, window);
        }).absolute().bottom_0().left_0().right_0().h(px(height))
    }
}

fn intersect(a: [f32; 4], b: [f32; 4]) -> Option<[f32; 4]> {
    if !a.into_iter().chain(b).all(f32::is_finite) { return None; }
    let clip = [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])];
    (clip[0] < clip[2] && clip[1] < clip[3]).then_some(clip)
}

fn guide(start: f32, end: f32, base: f32, sag: f32) -> Guide {
    std::array::from_fn(|i| {
        let t = i as f32 / GUIDE_STEPS as f32;
        [lerp(start, end, t), base + sag * (4. * t * (1. - t))]
    })
}

fn lerp(a: f32, b: f32, t: f32) -> f32 { a + (b - a) * t }
fn smooth(t: f64) -> f64 { let t = t.clamp(0., 1.); t * t * (3. - 2. * t) }
fn taper(t: f32) -> f32 { smooth(f64::from(t)) as f32 }

fn line_y(points: &[[f32; 2]], x: f32) -> f32 {
    let i = points.partition_point(|p| p[0] <= x).saturating_sub(1).min(points.len() - 2);
    let ([ax, ay], [bx, by]) = (points[i], points[i + 1]);
    if x <= ax { ay } else if x >= bx { by } else { lerp(ay, by, (x - ax) / (bx - ax)) }
}

#[derive(Clone, Copy, Debug)]
struct StageCell {
    left: f32,
    marker: f32,
    right: f32,
}

fn measured(centers: &[Option<f32>], start: f32, end: f32) -> Option<[f32; MAX_STAGES]> {
    let mut xs = [0.; MAX_STAGES];
    let mut previous = start;
    for (slot, &center) in xs.iter_mut().zip(centers) {
        let x = center?;
        if !(previous < x && x < end) { return None; }
        *slot = x;
        previous = x;
    }
    Some(xs)
}

fn cell(xs: &[f32], i: usize, start: f32, end: f32) -> StageCell {
    let x = xs[i];
    let left = i.checked_sub(1).map_or(start, |j| lerp(xs[j], x, 0.5));
    let right = xs.get(i + 1).map_or(end, |&r| lerp(x, r, 0.5));
    StageCell { left, marker: x, right }
}

// Monotone interpolation across uneven, measured spacing. A shared tangent
// at every interior marker keeps screen-space velocity continuous on skipped steps.
fn transport(xs: &[f32], position: f64, start: f32, end: f32) -> StageCell {
    let i = position as usize;
    let a = cell(xs, i, start, end);
    if i + 1 == xs.len() { return a; }
    let t = (position - i as f64) as f32;
    if t == 0. { return a; }
    let b = cell(xs, i + 1, start, end);
    let d = b.marker - a.marker;
    let tangent = |p, q| 2. * p * q / (p + q);
    let m0 = i.checked_sub(1).map_or(d, |j| tangent(a.marker - xs[j], d));
    let m1 = xs.get(i + 2).map_or(d, |&x| tangent(d, x - b.marker));
    let marker = (a.marker + t * (d * t * (3. - 2. * t) + (1. - t) * (m0 * (1. - t) - m1 * t)))
        .clamp(a.marker, b.marker);
    // Translate each boundary continuously with the node instead of changing
    // cells abruptly. The right edge stays in or behind the destination cell.
    let u = (marker - a.marker) / d;
    StageCell { left: lerp(a.left, b.left, u), marker, right: lerp(a.right, b.right, u) }
}

#[derive(Clone, Copy)]
enum Field { Gold, Blue }

impl Field {
    fn lamp(self) -> (u64, [f32; 3], f32) {
        // Authored linear radiance, before the SDR resolve clamps the bright core.
        match self {
            Self::Gold => (9100, UI_GOLD, 2.56),
            Self::Blue => (9200, UI_BLUE, 2.32),
        }
    }

    fn peaks(self, time: f64) -> [f32; 3] {
        let (seed, phase, gain) = match self {
            Self::Gold => (0x297b05u64, 0., 1.),
            Self::Blue => (0x96ab31u64, 2.55, 0.92),
        };
        std::array::from_fn(|i| {
            // Bounded, independently seeded smooth value noise modulates phase
            // and amplitude. Distinct base rates keep shoulders out of lockstep.
            let key = seed + i as u64 * 31;
            let angle = TAU * [0.32, 0.26, 0.41][i] * time + phase + [0., 2.79, 3.45][i]
                + 0.75 * smooth(time / 0.9) * value_noise(time * [0.54, 0.77, 0.61][i], key);
            let amplitude = [0.86, 0.54, 0.62][i] + 0.12 * value_noise(time * 0.68, key + 177);
            (angle.cos() * amplitude * gain) as f32
        })
    }
}

fn value_noise(t: f64, seed: u64) -> f64 {
    let i = t.floor();
    let value = |n: u64| {
        let mut x = n.wrapping_add(seed).wrapping_mul(0x9e3779b97f4a7c15);
        x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
        ((x ^ (x >> 31)) >> 40) as f64 / 8_388_608. - 1.
    };
    let a = value(i as u64);
    a + (value((i as u64).wrapping_add(1)) - a) * smooth(t - i)
}

const STATIONS: [f32; 5] = [0., 0.12, 0.38, 0.68, 1.];
const SHOULDER: f32 = STATIONS[2];
const HALF_POINTS: usize = STATIONS.len() + 1;
const RAIL_POINTS: usize = 2 * HALF_POINTS - 1;
const FILM_KNOTS: usize = 2 * RAIL_POINTS;
// Per knot interval: at most one contour crossing, then at most two internal
// horizontal cuts per visible convex band (the other two cuts shorten its X range).
const MAX_FILM_BANDS: usize = (FILM_KNOTS - 1) * 2 * 3;

fn profile(t: f32, center: f32, wing: f32) -> f32 {
    if t <= SHOULDER {
        // Steep one-sided center slopes, soft landing at the wide shoulder.
        let u = t / SHOULDER;
        lerp(wing, center, (1. - u).powi(2))
    } else {
        wing * (1. - taper((t - SHOULDER) / (1. - SHOULDER)))
    }
}

// Offsets for the notch, shoulder ridge and outer knee are capped in pixels
// so a wide measured cell still has distinct corners before its long tail.
fn activity_profile(reach: f32, center: f32, wing: f32) -> [[f32; 2]; STATIONS.len()] {
    [
        [0., center],
        [(0.18 * reach).min(10.), 0.13 * center],
        [(0.43 * reach).min(24.), wing],
        [(0.72 * reach).min(42.), 0.18 * wing],
        [reach, 0.],
    ]
}

struct Rail {
    field: Field,
    points: [[f32; 2]; RAIL_POINTS],
    powers: [f32; RAIL_POINTS],
    len: usize,
    stroke: f32,
    split: usize,
}

impl Rail {
    fn new(guide: &Guide, cell: StageCell, field: Field, time: f64, amplitude: f32, strength: f32,
        single_station: bool, label_bottom: f32) -> Option<Self>
    {
        let StageCell { left, marker, right } = cell;
        let step = (guide[GUIDE_STEPS][0] - guide[0][0]) / GUIDE_STEPS as f32;
        // A half wave contains at most one interior guide knot. Leave a small
        // margin for floating point spacing when the layout is very narrow.
        let limit = match field { Field::Gold => WAVE_REACH, Field::Blue => HOVER_REACH }.min(step * 0.999);
        let left = (marker - left).min(limit);
        let right = (right - marker).min(limit);
        if amplitude <= 0. || strength <= 0. || left <= 0. || right <= 0. { return None; }
        let scale = taper((left + right) / 86.);
        let stroke = LAMP_STROKE * (0.59 + 0.41 * scale) * (0.5 + 0.5 * strength);
        let mut amp = amplitude * strength * (0.67 + 0.33 * scale);
        // Keep the label and the full capsule clear, including at either end
        // of each chord. Use this rail's measured stroke, not the nominal one.
        let ceiling = (label_bottom + 1. + stroke * 0.5).next_up();
        let [center, left_peak, right_peak] = field.peaks(time);
        // Translate signed motion into positive lift without folding its phase.
        // The node still moves through a pointed trough and a pointed crest.
        let center = 0.52 + 0.48 * center;
        let (_, _, power) = field.lamp();
        let power = power * strength * (0.51 + 0.49 * scale);
        let mut points = [[0.; 2]; RAIL_POINTS];
        let mut lifts = [0.; RAIL_POINTS];
        let mut powers = [0.; RAIL_POINTS];
        let mut len = 0;
        let mut half = |sign: f32, reach: f32, wing: f32| {
            let tip = marker + sign * reach;
            if tip == marker { return; }
            let angular = single_station.then(|| activity_profile(reach, center, 0.54 + 0.43 * wing));
            let wing = 0.33 + 0.40 * wing;
            let mut xs = [0.; HALF_POINTS];
            for (i, (x, t)) in xs.iter_mut().zip(STATIONS).enumerate() {
                let offset = angular.as_ref().map_or(reach * t, |knots| knots[i][0]);
                *x = marker + sign * offset;
            }
            let lo = marker.min(tip);
            let hi = marker.max(tip);
            let next = guide.partition_point(|p| p[0] <= lo);
            let mut count = STATIONS.len();
            if let Some(&[x, _]) = guide.get(next).filter(|p| p[0] < hi) {
                xs[count] = x;
                count += 1;
            }
            xs[..count].sort_unstable_by(f32::total_cmp);
            for &x in &xs[..count] {
                if (sign > 0. && x == marker) || (len > 0 && x == points[len - 1][0]) { continue; }
                let t = if x == tip { 1. } else { ((x - marker).abs() / reach).min(1.) };
                // Inserting the guide knot makes both edges linear on each
                // chord; positive lift at each vertex then holds between them.
                let base = line_y(guide, x);
                let lift = if x == tip { 0. } else { angular.as_ref().map_or_else(||
                    profile(t, center, wing), |knots| line_y(knots, (x - marker).abs())) };
                if lift > 0. { amp = amp.min((base - ceiling) / lift); }
                points[len] = [x, base];
                lifts[len] = lift;
                powers[len] = (1. - taper(t)).powf(1.18) * power;
                len += 1;
            }
        };
        half(-1., left, left_peak);
        half(1., right, right_peak);
        if amp <= 0. { return None; }
        // Use 2× when the entire profile fits. In a tight lane, scale each
        // rail as a whole so the crest and shoulder ridges retain their shape.
        let split = points[..len].partition_point(|p| p[0] < marker);
        if split == 0 || split + 1 >= len { return None; }
        for ([_, y], &lift) in points[1..len - 1].iter_mut().zip(&lifts[1..len - 1]) {
            *y = (*y - lift * amp).min(y.next_down());
        }
        Some(Self { field, points, powers, len, stroke, split })
    }

    fn points(&self) -> &[[f32; 2]] { &self.points[..self.len] }

    fn y(&self, x: f32, base: f32) -> f32 {
        let points = self.points();
        if x <= points[0][0] || x >= points.last().unwrap()[0] { base }
        else { line_y(points, x) }
    }

    fn collect_lamps(&self, clip: [f32; 4], viewport: [f32; 2], out: &mut Vec<UiLight>) {
        let (base, color, _) = self.field.lamp();
        for (i, chord) in self.points().windows(2).enumerate() {
            let [a, b] = [chord[0], chord[1]];
            // The two clipped half-caps retain positive area on either side
            // of the join, with no overlapping source area. The shared plane
            // itself remains inclusive in the renderer's core center test.
            let Some(clip) = intersect(clip, [a[0], clip[1], b[0], clip[3]]) else { continue; };
            let slot = if i < self.split { 5 - self.split + i } else { 5 + i - self.split };
            out.extend(UiLight::graded_segment(base + slot as u64, a, b, viewport, color,
                self.stroke, [self.powers[i], self.powers[i + 1]]).and_then(|lamp| lamp.clipped_to(clip)));
        }
    }

    fn paint_fallback(&self, window: &mut Window) {
        // For hosts without physical sources. The material path already draws
        // the luminous cores; a foreground duplicate would wash out their hue.
        let (_, _, peak) = self.field.lamp();
        let width = |i: usize| self.stroke * (self.powers[i] / peak).sqrt() * 0.5;
        let mut body = PathBuilder::fill();
        trace_edge(&mut body, self.points().iter().enumerate().map(|(i, &[x, y])| [x, y - width(i)]));
        for i in (1..self.len - 1).rev() {
            let [x, y] = self.points[i];
            body.line_to(point(px(x), px(y + width(i))));
        }
        body.close();
        if let Ok(path) = body.build() {
            let color = match self.field { Field::Gold => UI_GOLD_SRGB, Field::Blue => UI_BLUE_SRGB };
            window.paint_path(path, with_alpha(color, 0.89));
        }
    }
}

// Vertical cross-section, in the same logical coordinates as the two rails.
type Span = [f32; 3]; // x, upper (moving edge), lower (guide)

fn crossing(a: f32, b: f32) -> Option<f32> {
    ((a < 0. && b > 0.) || (a > 0. && b < 0.)).then(|| a / (a - b))
}

fn clip_band(a: Span, b: Span, clip: [f32; 4], mut emit: impl FnMut(Span, Span)) {
    let [left, top, right, bottom] = clip;
    let [ax, au, al] = a;
    let [bx, bu, bl] = b;
    let mut start = ax.max(left);
    let mut end = bx.min(right);
    // First restrict X to where the band can have positive height in the mask.
    for (da, db) in [(bottom - au, bottom - bu), (al - top, bl - top)] {
        if da <= 0. && db <= 0. { return; }
        if let Some(t) = crossing(da, db) {
            let x = lerp(ax, bx, t);
            if da < 0. { start = start.max(x); } else { end = end.min(x); }
        }
    }
    if start >= end { return; }
    let at = |x| {
        let [upper, lower] = if x == ax { [au, al] } else if x == bx { [bu, bl] } else {
            let t = (x - ax) / (bx - ax);
            [lerp(au, bu, t), lerp(al, bl, t)]
        };
        let upper = upper.clamp(top, bottom);
        [x, upper, lower.clamp(upper, bottom)]
    };
    // An upper edge entering through the top or a lower edge through the
    // bottom becomes horizontal there. Split at those exact X coordinates
    // before clamping Y so the clipped polygons share the same cross-section.
    let mut cuts = [end; 3];
    let mut count = 1;
    for (da, db) in [(au - top, bu - top), (al - bottom, bl - bottom)] {
        if let Some(x) = crossing(da, db).map(|t| lerp(ax, bx, t)).filter(|&x| start < x && x < end) {
            cuts[count] = x;
            count += 1;
        }
    }
    cuts[..count].sort_unstable_by(f32::total_cmp);
    let mut a = at(start);
    for &x in &cuts[..count] {
        if x <= a[0] { continue; }
        let b = at(x);
        if a[1] < a[2] || b[1] < b[2] { emit(a, b); }
        a = b;
    }
}

// Find the part of one guide chord that could share a pixel with a rail
// chord. Bound the finite capsule by its tangent strip and endpoint box,
// then apply the same X slab and content clip as the physical lamp.
fn guide_block([a, b]: [[f32; 2]; 2], stroke: f32, [g, h]: [[f32; 2]; 2],
    clip: [f32; 4], pad: f32) -> Option<[f32; 2]>
{
    let r = stroke * 0.5;
    let [left, top, right, bottom] = intersect(clip, [a[0], a[1].min(b[1]) - r, b[0], a[1].max(b[1]) + r])?;
    let left = left.max(g[0] - pad);
    let right = right.min(h[0] + pad);
    if left >= right { return None; }
    let slope = (h[1] - g[1]) / (h[0] - g[0]);
    let guide_y = |x| g[1] + (x - g[0]) * slope;
    let gap = pad * (1. + slope.abs());
    let radius = r * 1_f32.hypot((b[1] - a[1]) / (b[0] - a[0]));
    let mut blocked = [f32::INFINITY, f32::NEG_INFINITY];
    clip_band([a[0], a[1] - radius, a[1] + radius], [b[0], b[1] - radius, b[1] + radius],
        [left, top, right, bottom], |a, b| {
            let relative = |[x, upper, lower]: Span| [x, upper - guide_y(x), lower - guide_y(x)];
            clip_band(relative(a), relative(b), [left, -gap, right, gap], |a, b| {
                blocked[0] = blocked[0].min(a[0] - pad);
                blocked[1] = blocked[1].max(b[0] + pad);
            });
        });
    let [from, to] = [blocked[0].max(g[0]), blocked[1].min(h[0])];
    (from < to).then_some([from, to])
}

fn visit_guide(guide: &Guide, rails: &[Option<Rail>; 2], clip: [f32; 4], scale: f32,
    mut emit: impl FnMut(f32, f32))
{
    // Reserve stroke/cap coverage, a small logical margin, and one whole
    // physical pixel in both axes for the two raster footprints.
    let pad = FIXED_STROKE * 0.5 + 0.25 + 1. / scale;
    let mut cursor = guide[0][0];
    for chord in guide.windows(2) {
        let g = [chord[0], chord[1]];
        let cuts = |i: usize| rails[i].iter().flat_map(move |r| {
            r.points().windows(2).enumerate().filter_map(move |(i, chord)| {
                if r.powers[i] <= 0. && r.powers[i + 1] <= 0. { return None; }
                guide_block([chord[0], chord[1]], r.stroke, g, clip, pad)
            })
        });
        // Each rail's cuts are ordered by its own chord X slabs. Merge the
        // two streams and keep unbroken strokes through the guide's own knots.
        let (mut gold, mut blue) = (cuts(0).peekable(), cuts(1).peekable());
        loop {
            let cut = match (gold.peek(), blue.peek()) {
                (Some(a), Some(b)) if a[0] <= b[0] => gold.next(),
                (_, Some(_)) => blue.next(),
                (Some(_), None) => gold.next(),
                (None, None) => break,
            };
            let [from, to] = cut.unwrap();
            if cursor < from { emit(cursor, from); }
            cursor = cursor.max(to);
        }
    }
    let end = guide[GUIDE_STEPS][0];
    if cursor < end { emit(cursor, end); }
}

fn visit_film(guide: &Guide, rails: &[Option<Rail>; 2], clip: [f32; 4], mut emit: impl FnMut(Span, Span, f32)) {
    let mut xs = [0.; FILM_KNOTS];
    let mut count = 0;
    for p in rails.iter().flatten().flat_map(|r| r.points()) {
        xs[count] = p[0];
        count += 1;
    }
    xs[..count].sort_unstable_by(f32::total_cmp);
    let at = |x| {
        let base = line_y(guide, x);
        [base, rails[0].as_ref().map_or(base, |r| r.y(x, base)), rails[1].as_ref().map_or(base, |r| r.y(x, base))]
    };
    let mut interval = |a, [ga, wa, ca]: [f32; 3], b, [gb, wb, cb]: [f32; 3]| {
        let upper_a = wa.min(ca);
        let upper_b = wb.min(cb);
        if upper_a >= ga && upper_b >= gb { return; }
        // Tint a single film by the two fields' relative displacement. A weak
        // leaving field smoothly gives way to the other without a stacked face.
        let gold = (ga - wa).max(0.) + (gb - wb).max(0.);
        let blue = (ga - ca).max(0.) + (gb - cb).max(0.);
        let mix = blue / (gold + blue);
        clip_band([a, upper_a, ga], [b, upper_b, gb], clip, |l, r| emit(l, r, mix));
    };
    if count == 0 { return; }
    let mut a = xs[0];
    let mut ya = at(a);
    for &b in &xs[1..count] {
        if b <= a { continue; }
        let yb = at(b);
        if a < clip[2] && b > clip[0] {
            // Every guide knot under an active rail is already in the sweep.
            // Only the crossing of the two upper edges can change the hull.
            if let Some(t) = crossing(ya[1] - ya[2], yb[1] - yb[2]) {
                let x = lerp(a, b, t);
                if a < x && x < b {
                    let y = lerp(ya[1], yb[1], t);
                    let mid = [lerp(ya[0], yb[0], t), y, y];
                    interval(a, ya, x, mid);
                    interval(x, mid, b, yb);
                } else { interval(a, ya, b, yb); }
            } else { interval(a, ya, b, yb); }
        }
        a = b;
        ya = yb;
    }
}

fn film_color(mix: f32) -> [f32; 3] {
    std::array::from_fn(|i| lerp(UI_GOLD[i], UI_BLUE[i], mix))
}

struct Track {
    bounds: [f32; 4],
    fixed: Guide,
    cell: Option<StageCell>,
    rails: [Option<Rail>; 2],
}

impl Track {
    fn new(bounds: [f32; 4], clip: [f32; 4], centers: &[Option<f32>], active: usize, frame: WaveFrame,
        label_center: f32, forced: bool, hover: Option<([f32; 2], f32)>) -> Option<Self>
    {
        let [left, top, right, bottom] = bounds;
        let width = right - left;
        if !bounds.into_iter().chain([label_center]).all(f32::is_finite) || width < 2.
            || bottom - top < 14. || centers.len() > MAX_STAGES || active >= centers.len() { return None; }
        let inset = 3_f32.min(width / 16.);
        let (start, end) = (left + inset, right - inset);
        let available = bottom - top - 2. * label_center;
        // Reserve space for the thickest core at both edges. Put the guide
        // low so the compact lane still has room for visible upward travel.
        let sag = if forced { 0. } else { taper((available - 6.) / 16.) * taper(width / 64.) };
        let baseline = if forced {
            bottom - (3.9 * ((available - 1.5) / 14.5).clamp(0., 1.45)).max(1.5)
        } else { bottom - VERTICAL_CLEARANCE - 0.2 - sag };
        let label_bottom = top + 2. * label_center;
        let amplitude = TRAVEL_GAIN * (baseline - label_bottom - VERTICAL_CLEARANCE).clamp(0., BASE_TRAVEL_LIMIT);
        let fixed = guide(start, end, baseline, sag);
        let xs = measured(centers, start, end);
        let cell = xs.as_ref().map(|xs| cell(&xs[..centers.len()], active, start, end));
        let single_station = centers.len() == 1;
        let rails = if let Some(xs) = xs.filter(|_| !forced && !frame.marker_only) {
            let StageCell { left, marker, right } = transport(&xs[..centers.len()], frame.position, start, end);
            let shrink = 0.45 + 0.55 * frame.strength;
            let inset = |edge: f32| CELL_INSET.min((edge - marker).abs() * 0.52);
            let gold_cell = StageCell { left: lerp(marker, left + inset(left), shrink), marker,
                right: lerp(marker, right - inset(right), shrink) };
            let gold = Rail::new(&fixed, gold_cell, Field::Gold, frame.time, amplitude, frame.strength,
                single_station, label_bottom);
            // The owner validates the hover target; the measured rail and its
            // content mask still own geometry. Pending cells can take blue;
            // adjacent actions/count/caret outside this measured row cannot.
            let blue = hover.and_then(|([x, y], strength)| {
                if !strength.is_finite() || !(clip[0] <= x && x < clip[2] && clip[1] <= y && y < clip[3])
                    || !(start < x && x < end) { return None; }
                let fade = taper((x - start).min(end - x) / 6.);
                Rail::new(&fixed, StageCell { left: start, marker: x, right: end }, Field::Blue,
                    frame.time, amplitude, strength.clamp(0., 1.) * fade, single_station, label_bottom)
            });
            [gold, blue]
        } else { [None, None] };
        Some(Self { bounds, fixed, cell, rails })
    }

    fn collect_lamps(&self, clip: [f32; 4], viewport: [f32; 2], out: &mut Vec<UiLight>) {
        for rail in self.rails.iter().flatten() { rail.collect_lamps(clip, viewport, out); }
        let mut id = FILM_BASE;
        visit_film(&self.fixed, &self.rails, clip, |left, right, mix| {
            debug_assert!(id < FILM_BASE + MAX_FILM_BANDS as u64);
            out.extend(UiLight::film_band(id, left, right, viewport, film_color(mix), FILM_POWER));
            id += 1;
        });
    }

    fn paint_fallback_sheet(&self, window: &mut Window, clip: [f32; 4]) {
        fn trace_lobe(path: &mut PathBuilder, spans: &[Span]) {
            trace_edge(path, spans.iter().map(|s| [s[0], s[1]]));
            for &[x, upper, lower] in spans.iter().rev() {
                if upper < lower { path.line_to(point(px(x), px(lower))); }
            }
            path.close();
        }
        if self.rails.iter().all(Option::is_none) { return; }
        let mut path = PathBuilder::fill();
        let mut lobe = [[0.; 3]; MAX_FILM_BANDS + 1];
        let mut len = 0;
        let (mut area, mut blue_area) = (0., 0.);
        visit_film(&self.fixed, &self.rails, clip, |a, b, mix| {
            if len == 0 || lobe[len - 1] != a || a[1] == a[2] {
                if len > 0 { trace_lobe(&mut path, &lobe[..len]); }
                lobe[0] = a;
                len = 1;
            }
            lobe[len] = b;
            len += 1;
            let band_area = (b[0] - a[0]) * (a[2] - a[1] + b[2] - b[1]) * 0.5;
            area += band_area;
            blue_area += mix * band_area;
        });
        if len == 0 { return; }
        trace_lobe(&mut path, &lobe[..len]);
        if let Ok(path) = path.build() {
            let [r, g, b] = film_color(blue_area / area).map(|c| (255. * linear_to_srgb(c)).round() as u32);
            window.paint_path(path, with_alpha(r << 16 | g << 8 | b, 0.12));
        }
    }
}

fn trace_edge(path: &mut PathBuilder, mut edge: impl Iterator<Item = [f32; 2]>) {
    let Some([mut last_x, y]) = edge.next() else { return; };
    path.move_to(point(px(last_x), px(y)));
    for [x, y] in edge {
        if x > last_x {
            path.line_to(point(px(x), px(y)));
            last_x = x;
        }
    }
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
    Bounds { origin: point(px(x), px(y)), size: size(px(w), px(h)) }
}

fn with_alpha(color: u32, alpha: f32) -> Rgba {
    rgba((color << 8) | (alpha * 255.).round() as u32)
}

pub(super) fn circle(window: &mut Window, x: f32, y: f32, radius: f32, body: Rgba, border: Option<Rgba>) {
    window.paint_quad(quad(rect(x - radius, y - radius, 2. * radius, 2. * radius),
        px(radius), body, px(if border.is_some() { 1. } else { 0. }),
        border.unwrap_or(body), BorderStyle::Solid));
}

fn paint_track(window: &mut Window, bounds: Bounds<Pixels>, track: &Track, centers: &[Option<f32>], active: usize,
    frame: WaveFrame, forced: bool, physical: bool, effects: bool, label_center: f32, clip: [f32; 4])
{
    let [left, top, right, _] = track.bounds;
    let width = right - left;
    let dot_y = top + label_center;
    let [start, baseline] = track.fixed[0];
    let end = track.fixed[GUIDE_STEPS][0];
    let progress = centers.len() > 1;
    let cyan = if forced { 0xffffff } else { UI_BLUE_SRGB };
    let muted = if forced { 0xbbbbbb } else { PENDING };
    window.with_content_mask(Some(ContentMask { bounds }), |window| {
        if !frame.marker_only && (progress || track.rails.iter().any(Option::is_some)) {
            if forced {
                let y = baseline - FIXED_STROKE * 0.5;
                window.paint_quad(fill(rect(start, y, end - start, FIXED_STROKE), rgb(0x999999)));
                if let Some(cell) = track.cell {
                    let done = cell.marker.min(cell.right - CELL_INSET) - start;
                    if done > 0. { window.paint_quad(fill(rect(start, y, done, FIXED_STROKE), rgb(cyan))); }
                }
            } else {
                if !physical && effects { track.paint_fallback_sheet(window, clip); }
                let scale = window.scale_factor();
                let mut paint_guide = |from: f32, to: f32, color: Rgba| {
                    if from >= to { return; }
                    let mut line = PathBuilder::stroke(px(FIXED_STROKE));
                    trace_edge(&mut line, std::iter::once([from, line_y(&track.fixed, from)])
                        .chain(track.fixed.into_iter().filter(|p| from < p[0] && p[0] < to))
                        .chain(std::iter::once([to, line_y(&track.fixed, to)])));
                    if let Ok(path) = line.build() { window.paint_path(path, color); }
                };
                let done = track.cell.map_or(start, |cell| cell.left);
                let mut paint_visible = |from: f32, to: f32| {
                    paint_guide(from, to.min(done), with_alpha(PENDING, 0.50));
                    paint_guide(from.max(done), to, with_alpha(DEEP_TEAL, 0.74));
                };
                if physical { visit_guide(&track.fixed, &track.rails, clip, scale, paint_visible); }
                else { paint_visible(start, end); }
                if !physical {
                    for rail in track.rails.iter().flatten() { rail.paint_fallback(window); }
                }
            }
        }
        let dot_radius = 4.4_f32.min(width / centers.len() as f32 * 0.32);
        for (i, &x) in centers.iter().enumerate() {
            let Some(x) = x.filter(|x| x.is_finite()) else { continue; };
            let completed = i < active;
            if i == active || !progress {
                let color = if forced { 0xffffff } else { UI_GOLD_SRGB };
                let strength = if !progress || forced { 1. } else if frame.retiring { 0.76 } else { 0.76 + 0.24 * frame.strength };
                circle(window, x, dot_y, dot_radius, with_alpha(color, strength), None);
            } else {
                let rim = rgb(if completed { cyan } else { muted });
                circle(window, x, dot_y, dot_radius, rgba(0), Some(rim));
                if completed && dot_radius >= 2. {
                    let mut check = PathBuilder::stroke(px(1.));
                    for (j, (dx, dy)) in [(-0.50, -0.02), (-0.14, 0.34), (0.51, -0.39)].into_iter().enumerate() {
                        let p = point(px(x + dx * dot_radius), px(dot_y + dy * dot_radius));
                        if j == 0 { check.move_to(p); } else { check.line_to(p); }
                    }
                    if let Ok(path) = check.build() { window.paint_path(path, rim); }
                }
            }
        }
    });
}

#[cfg(test)]
#[path = "chat_wave/tests.rs"]
mod tests;
