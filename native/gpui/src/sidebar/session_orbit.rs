//! Finite session marks in logical pixels, driven by the host's time sample.
use super::bots::{BLUE, GOLD};
use pion_raytrace_lab::ui_material::{UiLight, UiLightShape};
use pion_ui::effects::motion::Cycle;
use std::f32::consts::TAU;

pub(super) const MARK_BOX: f32 = 20.0;
pub(super) const HOVER_RING_IDS: [u64; 2] = [12_100, 12_150];
pub(super) const HOVER_RING_RADIUS: f32 = 7.75;
pub(super) const HOVER_RING_STROKE: f32 = 1.5;
pub(super) const ORBIT_STROKE: f32 = 1.5;
pub(super) const SELECTED_GLASS_RADIUS: f32 = 18.0;

const HOVER_RING_POWER: f32 = 1.35;
const ORBIT_FIRST_ID: u64 = 12_101;
const SEGMENTS: usize = 28;
// The gold centerline follows the disc shoulder. Leave room for the
// full outward wavelet and capsule cap inside the authored silhouette.
// The 36px disc also leaves a whole shared diameter at quadrants where
// adjacent masks switch axes, even at the doubled ripple's steepest turn.
const ORBIT_RADIUS: f32 = SELECTED_GLASS_RADIUS - 3.05;
const CAP_RADIUS: f32 = ORBIT_STROKE * 0.5;
const WAVE_SCALE: f32 = 2.0;
const FIRST_AMPLITUDE: f32 = 0.68;
const FIRST_BREATH: f32 = 0.20;
const MAX_DISPLACEMENT: f32 = WAVE_SCALE * (FIRST_AMPLITUDE + FIRST_BREATH);
// The two packets are disjoint. Include both chord sagitta (cos(pi/28) > .9937)
// and finite caps, with outward rounding for phase-independent scheduling.
const ORBIT_INNER: f32 = (ORBIT_RADIUS - MAX_DISPLACEMENT) * 0.9937 - CAP_RADIUS;
const ORBIT_EXTENT: f32 = ORBIT_RADIUS + MAX_DISPLACEMENT + CAP_RADIUS + 0.001;
const POWER_CYCLE: Cycle = Cycle {
    period: 3.6,
    phase: 0.0,
};
const WAVE_CYCLE: Cycle = Cycle {
    period: 2.0 * POWER_CYCLE.period,
    phase: 0.0,
};

#[derive(Clone, Copy)]
struct Wavelet {
    center: f32,
    half_width: f32,
    amplitude: f32,
    frequency: f32,
    phase: f32,
}

impl Wavelet {
    fn offset(self, theta: f32) -> f32 {
        let distance = theta - self.center;
        let local = distance - TAU * (distance / TAU).round();
        let u = local / self.half_width;
        if u.abs() >= 1.0 {
            return 0.0;
        }
        // The envelope and its first two derivatives vanish at the packet
        // edges, well before the wrapped distance jumps at the antipode.
        // The noninteger carrier only sees this local, signed angle.
        self.amplitude * (1.0 - u * u).powi(3) * (self.frequency * local + self.phase).cos()
    }
}

fn wavelets(time: f64) -> [Wavelet; 2] {
    let p = WAVE_CYCLE.angle(time);
    // Travel once per cycle with eased speed and independently breathing
    // carriers. Separation stays above 2.46 - 0.50 - 0.32 = 1.64 rad,
    // so the two supports (0.90 + 0.66 rad) never touch.
    [
        Wavelet {
            center: p + 0.50 * (p + 0.17).sin(),
            half_width: 0.90,
            amplitude: FIRST_AMPLITUDE + FIRST_BREATH * (p - 0.70).cos(),
            frequency: 7.7 + 1.3 * (p - 1.50).sin(),
            phase: 0.85 * (p + 0.40).sin(),
        },
        Wavelet {
            center: p + 2.46 + 0.32 * (p - 0.90).sin(),
            half_width: 0.66,
            amplitude: 0.53 + 0.19 * (p + 1.10).cos(),
            frequency: 7.4 + 1.1 * (p - 0.80).cos(),
            phase: -0.92 * (p - 0.62).sin(),
        },
    ]
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Knot {
    point: [f32; 2],
    power: f32,
}

fn orbit_knots(time: f64, [cx, cy]: [f32; 2]) -> [Knot; SEGMENTS + 1] {
    let phase = POWER_CYCLE.angle(time);
    let [first, second] = wavelets(time);
    let sample = |i: usize| {
        let theta = TAU * i as f32 / SEGMENTS as f32;
        let (y, x) = theta.sin_cos();
        let radius = ORBIT_RADIUS + WAVE_SCALE * (first.offset(theta) + second.offset(theta));
        Knot {
            point: [cx + radius * x, cy + radius * y],
            // Sum of the modulation amplitudes is 0.28; even the trough is lit.
            power: 0.99 + 0.15 * (theta + phase).cos() + 0.13 * (3.0 * theta - 2.0 * phase).sin(),
        }
    };
    // Reuse the first sample verbatim at the wrap, including its power.
    let mut knots = [sample(0); SEGMENTS + 1];
    for (i, knot) in knots[..SEGMENTS].iter_mut().enumerate().skip(1) {
        *knot = sample(i);
    }
    knots
}

/// Closed centerline for the forced-color path (pass a fixed time to freeze it).
/// Each pair of powers is ordered from start to end, including the closing edge.
pub(super) fn visit_orbit(
    time: f64,
    center: [f32; 2],
    mut visit: impl FnMut([f32; 2], [f32; 2], [f32; 2]),
) {
    for pair in orbit_knots(time, center).windows(2) {
        visit(pair[0].point, pair[1].point, [pair[0].power, pair[1].power]);
    }
}

/// Test a finite annulus (or a disc with zero inner radius) against a measured clip.
pub(super) fn radial_support_visible(
    center: [f32; 2], clip: [f32; 4], inner: f32, outer: f32,
) -> bool {
    let [x, y] = center;
    let [l, t, r, b] = clip;
    if !center.into_iter().chain(clip).all(f32::is_finite) || l >= r || t >= b {
        return false;
    }
    let nearest = (x - x.clamp(l, r)).hypot(y - y.clamp(t, b));
    let farthest = (x - l)
        .abs()
        .max((x - r).abs())
        .hypot((y - t).abs().max((y - b).abs()));
    nearest < outer && farthest > inner
}

/// Phase-independent scheduling bound, even if the current phase emits no lights.
pub(super) fn orbit_may_be_visible(center: [f32; 2], clip: [f32; 4]) -> bool {
    radial_support_visible(center, clip, ORBIT_INNER, ORBIT_EXTENT)
}

#[derive(Clone, Copy)]
struct Seam {
    axis: usize,
    increasing: bool,
    at: f32,
}

impl Seam {
    fn at_knot(i: usize, knot: Knot) -> Self {
        // Pick the dominant axis of the circular tangent on the fixed ray.
        // Both incident chords advance along that axis throughout the cycle;
        // keeping it fixed avoids a visible clip change as the waveform moves.
        let quadrant = ((4 * i + SEGMENTS / 2) / SEGMENTS) % 4;
        let axis = 1 - quadrant % 2;
        Self {
            axis,
            increasing: quadrant == 0 || quadrant == 3,
            at: knot.point[axis],
        }
    }

    fn restrict(self, clip: &mut [f32; 4], forward: bool) {
        if forward == self.increasing {
            clip[self.axis] = clip[self.axis].max(self.at);
        } else {
            clip[self.axis + 2] = clip[self.axis + 2].min(self.at);
        }
    }
}

/// `clip` already includes the viewport, scroller, and real row aperture.
pub(super) fn hover_ring_light(
    id: u64, center: [f32; 2], viewport: [f32; 2], clip: [f32; 4], gain: f32,
) -> Option<UiLight> {
    if !gain.is_finite() || gain <= 0.0 {
        return None;
    }
    UiLight {
        id,
        center,
        viewport,
        color: BLUE,
        power: HOVER_RING_POWER * gain.min(1.0),
        shape: UiLightShape::Ring { radius: HOVER_RING_RADIUS, stroke: HOVER_RING_STROKE },
    }.clipped_to(clip)
}

/// Emit the selected circle's gold rim, independently of the blue hover fade.
pub(super) fn visit_orbit_lights(
    center: [f32; 2],
    viewport: [f32; 2],
    clip: [f32; 4],
    time: f64,
    mut push: impl FnMut(UiLight),
) {
    if !orbit_may_be_visible(center, clip) {
        return;
    }

    let knots = orbit_knots(time, center);
    // Split adjacent caps at their shared center. Equal cap radii preserve a
    // full shared diameter and complementary masks give it single ownership,
    // including at the wrap. Non-neighbor capsules are angularly disjoint.
    let mut start_seam = Seam::at_knot(0, knots[0]);
    for (i, pair) in knots.windows(2).enumerate() {
        let end_seam = Seam::at_knot(i + 1, pair[1]);
        let mut bounds = clip;
        start_seam.restrict(&mut bounds, true);
        end_seam.restrict(&mut bounds, false);
        start_seam = end_seam;
        let light = UiLight::graded_segment(
            ORBIT_FIRST_ID + i as u64,
            pair[0].point,
            pair[1].point,
            viewport,
            GOLD,
            2.0 * CAP_RADIUS,
            [pair[0].power, pair[1].power],
        );
        if let Some(light) = light.and_then(|light| light.clipped_to(bounds)) {
            push(light);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CENTER: [f32; 2] = [48.0, 48.0];
    const VIEWPORT: [f32; 2] = [96.0, 96.0];
    const CLIP: [f32; 4] = [0.0, 0.0, 96.0, 96.0];

    fn lights(
        center: [f32; 2],
        clip: [f32; 4],
        time: f64,
        gain: f32,
        selected: bool,
    ) -> Vec<UiLight> {
        let clip = [clip[0].max(0.0), clip[1].max(0.0), clip[2].min(VIEWPORT[0]), clip[3].min(VIEWPORT[1])];
        let mut out = Vec::from_iter(hover_ring_light(HOVER_RING_IDS[0], center, VIEWPORT, clip, gain));
        if selected {
            visit_orbit_lights(center, VIEWPORT, clip, time, |light| out.push(light));
        }
        out
    }

    fn capsule(light: UiLight) -> ([f32; 2], f32, f32, [f32; 4]) {
        match light.shape {
            UiLightShape::ClippedGradedSegment {
                end,
                stroke,
                end_ratio,
                clip,
            } => (end, stroke * 0.5, end_ratio, clip),
            UiLightShape::ClippedSegment {
                end,
                stroke,
                faded: false,
                clip,
            } => (end, stroke * 0.5, 1.0, clip),
            _ => panic!("expected a partitioned capsule"),
        }
    }

    fn seam_interval(knot: [f32; 2], other: [f32; 2], radius: f32, axis: usize) -> [f32; 2] {
        let normal = other[axis] - knot[axis];
        let along = other[1 - axis] - knot[1 - axis];
        // The shared cap provides a diameter. On the side toward the other
        // endpoint, the slice can leave through the tube or the far cap.
        let tube = radius * normal.hypot(along) / normal.abs();
        let wide = if tube * along.abs() <= normal * normal + along * along {
            tube
        } else {
            along.abs() + (radius * radius - normal * normal).max(0.0).sqrt()
        };
        let offsets = if along > 0.0 {
            [-radius, wide]
        } else {
            [-wide, radius]
        };
        offsets.map(|offset| knot[1 - axis] + offset)
    }

    #[test]
    fn hover_gain_scales_only_the_ring_with_exact_zero_omission() {
        assert!(lights(CENTER, CLIP, 0.0, 0.0, false).is_empty());
        let ring = lights(CENTER, CLIP, 0.0, 1.0, false);
        assert_eq!(ring.len(), 1);
        assert_eq!(
            (ring[0].id, ring[0].color, ring[0].power),
            (12_100, BLUE, HOVER_RING_POWER)
        );
        assert!(matches!(ring[0].shape, UiLightShape::Ring { .. }));
        let curve = lights(CENTER, CLIP, 0.0, 0.0, true);
        for gain in [0.125, 0.5, 0.875, 1.0] {
            let both = lights(CENTER, CLIP, 0.0, gain, true);
            assert_eq!(
                both[0],
                UiLight {
                    power: HOVER_RING_POWER * gain,
                    ..ring[0]
                }
            );
            assert_eq!(&both[1..], curve.as_slice());
        }
    }

    #[test]
    fn orbit_is_round_with_local_rapid_curvature_that_travels() {
        let period = f64::from(WAVE_CYCLE.period);
        let base_turn = TAU / SEGMENTS as f32;
        let mut visited = [false; SEGMENTS];
        let mut has_peak_and_trough = false;
        for step in 0..256 {
            let time = f64::from(step) * period / 256.0;
            let knots = orbit_knots(time, [0.0; 2]);
            let (mut baseline, mut near_base, mut bent) = (0, 0, 0);
            let (mut min_turn, mut max_turn) = (base_turn, base_turn);
            let mut peak: f32 = 0.0;
            for (i, visited) in visited.iter_mut().enumerate() {
                let [x, y] = knots[i].point;
                let [a, b] = knots[(i + SEGMENTS - 1) % SEGMENTS].point;
                let [c, d] = knots[i + 1].point;
                let offset = (x.hypot(y) - ORBIT_RADIUS).abs();
                peak = peak.max(offset);
                baseline += usize::from(offset < 1e-5);
                near_base += usize::from(offset < 0.16);

                let (dx, dy, ex, ey) = (x - a, y - b, c - x, d - y);
                let turn = (dx * ey - dy * ex).atan2(dx * ex + dy * ey);
                if (turn - base_turn).abs() > 7.0_f32.to_radians() {
                    bent += 1;
                    *visited = true;
                }
                min_turn = min_turn.min(turn);
                max_turn = max_turn.max(turn);
            }
            assert!(baseline >= 13 && near_base >= 17);
            assert!((0.70..=MAX_DISPLACEMENT + 1e-5).contains(&peak));
            assert!((3..=15).contains(&bent));
            has_peak_and_trough |= min_turn < 0.0 && max_turn > base_turn * 2.0;
        }
        assert!(has_peak_and_trough && visited.into_iter().all(|v| v));
    }

    #[test]
    fn wavelet_parameters_and_samples_ease_across_wraps() {
        const H: f32 = 0.001;
        let dt = f64::from(H);
        let parameters = |w: Wavelet| [w.center, w.amplitude, w.frequency, w.phase];
        let [before, at, after] = [-dt, 0.0, dt].map(wavelets);
        for i in 0..at.len() {
            let mut left = parameters(before[i]);
            left[0] -= TAU;
            let mid = parameters(at[i]);
            let right = parameters(after[i]);
            for j in 0..mid.len() {
                let (dl, dr) = (mid[j] - left[j], right[j] - mid[j]);
                assert!(dl.abs().max(dr.abs()) < 2.0 * H);
                assert!((dl - dr).abs() < 0.01 * H);
            }

            let period = f64::from(WAVE_CYCLE.period);
            let pose = |turn| parameters(wavelets(turn * period)[i]);
            let q1 = pose(0.25);
            let q2 = pose(0.5);
            let q3 = pose(0.75);
            // Quarter turns traverse different angular distances; each carrier
            // parameter also changes independently of the packet translation.
            assert!(((q1[0] - mid[0]) - (q3[0] - q2[0])).abs() > 0.15);
            for j in 1..mid.len() {
                assert!((mid[j] - q2[j]).abs().max((q1[j] - q3[j]).abs()) > 0.2);
            }
        }

        for time in [0.0, 1.1, 3.6, 5.7] {
            for w in wavelets(time) {
                for angle in [
                    0.0,
                    w.center - w.half_width,
                    w.center + w.half_width,
                    w.center + TAU * 0.5,
                ] {
                    let at = w.offset(angle);
                    let left = w.offset(angle + TAU - H);
                    let right = w.offset(angle + H);
                    assert!((at - w.offset(angle + TAU)).abs() < 1e-5);
                    assert!((left - at).abs().max((right - at).abs()) < 0.01);
                    assert!((left + right - 2.0 * at).abs() < 0.12 * H);
                }
            }
        }
        for time in [0.0, f64::from(POWER_CYCLE.period)] {
            let [left, mid, right] = [time - dt, time, time + dt].map(|t| orbit_knots(t, [0.0; 2]));
            for ((a, b), c) in left.into_iter().zip(mid).zip(right) {
                for (x, y, z) in [
                    (a.point[0], b.point[0], c.point[0]),
                    (a.point[1], b.point[1], c.point[1]),
                    (a.power, b.power, c.power),
                ] {
                    assert!((y - x).abs().max((z - y).abs()) < 0.016);
                    assert!((x + z - 2.0 * y).abs() < 0.24 * H);
                }
            }
        }
    }

    #[test]
    fn orbit_motion_is_bounded_at_display_steps_and_extreme_times() {
        let period = f64::from(WAVE_CYCLE.period);
        for step in 0..512 {
            let time = f64::from(step) * period / 512.0;
            let current = orbit_knots(time, CENTER);
            for (hz, limit) in [(30.0, 0.50), (60.0, 0.26), (120.0, 0.13)] {
                let next = orbit_knots(time + 1.0 / hz, CENTER);
                for (a, b) in current.into_iter().zip(next) {
                    assert!((a.point[0] - b.point[0]).hypot(a.point[1] - b.point[1]) < limit);
                }
            }
        }
        for time in [-f64::MAX, f64::MAX, f64::INFINITY, f64::NAN] {
            for knot in orbit_knots(time, [0.0; 2]) {
                assert!((knot.point[0].hypot(knot.point[1]) - ORBIT_RADIUS).abs() <= MAX_DISPLACEMENT + 1e-5);
                assert!((0.70..=1.28).contains(&knot.power));
            }
        }
    }

    #[test]
    fn orbit_closes_with_shared_positive_geometry_and_power() {
        let period = f64::from(WAVE_CYCLE.period);
        for step in 0..=4096 {
            let time = f64::from(step) * period / 4096.0;
            let shift = step as f32 / 32.0;
            let center = [
                CENTER[0] + shift * 0.12,
                CENTER[1] - shift * 0.18,
            ];
            let curve = lights(center, CLIP, time, 0.0, true);
            let knots = orbit_knots(time, center);
            assert_eq!(knots[0], knots[SEGMENTS]);
            assert_eq!(curve.len(), SEGMENTS);
            let mut index = 0;
            visit_orbit(time, center, |start, end, powers| {
                let i = index;
                index += 1;
                assert_eq!((start, powers[0]), (knots[i].point, knots[i].power));
                assert_eq!((end, powers[1]), (knots[i + 1].point, knots[i + 1].power));

                let light = curve[i];
                assert_eq!((light.id, light.color), (12_101 + i as u64, GOLD));
                let (low_end, radius, ratio, bounds) = capsule(light);
                let endpoints = if powers[1] > powers[0] {
                    [end, start]
                } else {
                    [start, end]
                };
                assert_eq!([light.center, low_end], endpoints);
                assert_eq!(light.power, powers[0].max(powers[1]));
                assert!((ratio * light.power - powers[0].min(powers[1])).abs() < 1e-6);
                assert!(ratio * light.power >= 0.60);

                let [x, y] = [start[0] - center[0], start[1] - center[1]];
                let [u, v] = [end[0] - center[0], end[1] - center[1]];
                let angle = (x * v - y * u).atan2(x * u + y * v);
                assert!((angle - TAU / SEGMENTS as f32).abs() < 1e-5);
                let r = x.hypot(y);
                let [dx, dy] = [u - x, v - y];
                let closest = (-(x * dx + y * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
                let inner = (x + closest * dx).hypot(y + closest * dy);
                assert!(inner - radius > ORBIT_INNER);
                assert!(inner - radius > HOVER_RING_RADIUS + (HOVER_RING_STROKE + 1.0) * 0.5);
                let outer = r.max(u.hypot(v)) + radius;
                assert!(outer <= ORBIT_EXTENT);
                assert!(SELECTED_GLASS_RADIUS - outer >= 0.5);
                // Non-adjacent capsules remain disjoint across the wrap too.
                assert!(2.0 * (radius / inner).asin() < TAU / SEGMENTS as f32);

                let n = (i + 1) % SEGMENTS;
                let (_, next_radius, _, next_bounds) = capsule(curve[n]);
                let seam = Seam::at_knot(n, knots[n]);
                let axis = seam.axis;
                let across = 1 - axis;
                let direction = if seam.increasing { 1.0 } else { -1.0 };
                assert!((end[axis] - start[axis]) * direction > 0.0);
                assert!((knots[n + 1].point[axis] - end[axis]) * direction > 0.0);
                let ix = if seam.increasing { axis + 2 } else { axis };
                assert_eq!(bounds[ix], end[axis]);
                assert_eq!(next_bounds[(ix + 2) % 4], end[axis]);
                let a = seam_interval(end, start, radius, axis);
                let b = seam_interval(end, knots[n + 1].point, next_radius, axis);
                // Intersect both real cross-sections with their mask on the
                // other axis. It may trim a tube's extra width, but the full
                // positive-power cap diameter must survive on both sides.
                let lo = a[0].max(b[0]).max(bounds[across]).max(next_bounds[across]);
                let hi = a[1].min(b[1]).min(bounds[across + 2]).min(next_bounds[across + 2]);
                assert!(lo <= end[across] - CAP_RADIUS + 1e-5 && hi >= end[across] + CAP_RADIUS - 1e-5,
                    "phase {step}, seam {n}, shared section {lo}..{hi}");
            });
            assert_eq!(index, SEGMENTS);
        }
    }

    #[test]
    fn corner_crops_stay_bounded_and_scheduling_survives_a_temporarily_empty_clip() {
        let full = lights(CENTER, CLIP, 0.0, 0.0, true);
        let mut count = 0;
        for clip in [
            [-12.0, -6.0, 48.0, 48.0],
            [48.0, -6.0, 99.0, 48.0],
            [-12.0, 48.0, 48.0, 99.0],
            [48.0, 48.0, 99.0, 99.0],
        ] {
            let cropped = lights(CENTER, clip, 0.0, 0.5, true);
            let clip = [
                clip[0].max(0.0),
                clip[1].max(0.0),
                clip[2].min(96.0),
                clip[3].min(96.0),
            ];
            assert!(
                matches!(cropped[0].shape, UiLightShape::ClippedRing { clip: c, .. } if c == clip)
            );
            assert_eq!(cropped[0].power, HOVER_RING_POWER * 0.5);
            assert!(cropped.windows(2).all(|pair| pair[0].id < pair[1].id));
            for &light in &cropped[1..] {
                let (_, _, _, bounds) = capsule(light);
                let orig = full.iter().find(|orig| orig.id == light.id).unwrap();
                let (_, _, _, seam_clip) = capsule(*orig);
                assert_eq!(
                    bounds,
                    [
                        clip[0].max(seam_clip[0]),
                        clip[1].max(seam_clip[1]),
                        clip[2].min(seam_clip[2]),
                        clip[3].min(seam_clip[3])
                    ]
                );
                assert!(bounds[0] < bounds[2] && bounds[1] < bounds[3]);
                count += 1;
            }
        }
        assert!(count >= SEGMENTS);
        // Beyond the previous 15.4 px culling extent.
        let edge = [63.8, 47.9, 64.0, 48.1];
        assert!(orbit_may_be_visible(CENTER, edge));
        assert!(!lights(CENTER, edge, 0.0, 0.0, true).is_empty());
        assert!(lights(CENTER, edge, f64::from(WAVE_CYCLE.period) * 0.5, 0.0, true).is_empty());
        assert!(!orbit_may_be_visible(CENTER, [48.0, 0.0, 48.0, 96.0]));
        assert!(!orbit_may_be_visible(CENTER, [62.0, 62.0, 66.0, 66.0]));
        assert!(!orbit_may_be_visible(CENTER, [47.0, 47.0, 49.0, 49.0]));
        assert!(!orbit_may_be_visible(
            CENTER,
            [0.0, 0.0, f32::INFINITY, 96.0]
        ));
        assert!(lights([48.0, -24.0], [-99.0, -99.0, 99.0, 99.0], 0.0, 1.0, true).is_empty());
    }
}
