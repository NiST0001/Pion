use super::*;
use pion_raytrace_lab::ui_material::UiLightShape;

const BOUNDS: [f32; 4] = [12., 7., 1452., 49.];
const MARKERS: [Option<f32>; 4] = [Some(180.), Some(405.), Some(900.), Some(1270.)];

fn model(motion: &WaveMotion, active: usize, hover: Option<([f32; 2], f32)>) -> Track {
    Track::new(BOUNDS, BOUNDS, &MARKERS, active, motion.frame(active, 4), 10., false, hover).unwrap()
}

fn rail(track: &Track, i: usize) -> &Rail { track.rails[i].as_ref().unwrap() }
fn crest(rail: &Rail) -> [f32; 2] { rail.points[rail.split] }
fn center_x(motion: &WaveMotion, active: usize) -> f32 { crest(rail(&model(motion, active, None), 0))[0] }

#[test]
fn foreground_guide_yields_to_both_clipped_rails_and_restores_when_clear() {
    let mut motion = WaveMotion::default();
    motion.advance(2.5);
    let track = model(&motion, 2, Some(([1080., 30.], 1.)));
    let runs = |track: &Track, clip, scale| {
        let mut out = Vec::new();
        visit_guide(&track.fixed, &track.rails, clip, scale, |a, b| out.push([a, b]));
        out
    };
    let visible = |runs: &[[f32; 2]], x| runs.iter().any(|&[a, b]| a <= x && x <= b);
    let full = runs(&track, BOUNDS, 1.25);
    for i in 0..2 {
        let r = rail(&track, i);
        let left = r.points()[0][0];
        let right = r.points().last().unwrap()[0];
        for x in [left - 1., left, right, right + 1.] {
            assert!(!visible(&full, x), "rail {i} tail at {x}");
        }
        assert!(visible(&full, crest(r)[0]), "rail {i} lifted crest");
    }
    let blue_tip = rail(&track, 1).points().last().unwrap()[0];
    assert!(!visible(&full, blue_tip + 1.35));
    assert!(visible(&runs(&track, BOUNDS, 2.), blue_tip + 1.35));
    assert!(visible(&runs(&model(&motion, 2, None), BOUNDS, 1.25), blue_tip));

    let static_run = vec![[track.fixed[0][0], track.fixed[GUIDE_STEPS][0]]];
    // The same measured rail geometry, fully clipped in Y or X.
    assert_eq!(runs(&track, [12., 48.1, 1452., 49.], 1.25), static_run);
    assert_eq!(runs(&track, [12., 7., 700., 49.], 1.25), static_run);
    let mut rest = motion.frame(2, 4);
    rest.strength = 0.;
    let no_rails = Track::new(BOUNDS, BOUNDS, &MARKERS, 2, rest, 10., false, None).unwrap();
    assert_eq!(runs(&no_rails, BOUNDS, 1.25), static_run);
}

#[test]
fn measured_transport_has_no_teleport_or_overshoot_under_retarget() {
    let mut m = WaveMotion::default();
    m.aim(0, 4, false);
    assert_eq!(center_x(&m, 0), MARKERS[0].unwrap());
    m.aim(2, 4, false);
    assert_eq!(center_x(&m, 2), MARKERS[0].unwrap());
    m.advance(0.1199);
    let before = center_x(&m, 2);
    m.advance(0.0001);
    let outgoing = model(&m, 2, None);
    let join = crest(rail(&outgoing, 0))[0];
    let state = m.position(2);
    m.aim(3, 4, false);
    assert_eq!(m.position(3).0, state.0);
    assert!((m.position(3).1 - state.1).abs() < 1e-12);
    let incoming = model(&m, 3, None);
    assert_eq!(rail(&incoming, 0).points, rail(&outgoing, 0).points);
    assert_eq!(rail(&incoming, 0).powers, rail(&outgoing, 0).powers);
    m.advance(0.0001);
    let after = center_x(&m, 3);
    assert!(((join - before) - (after - join)).abs() < 0.004);
    let mut prev = after;
    for _ in 0..60 {
        m.advance(0.01);
        let x = center_x(&m, 3);
        assert!(prev <= x && x <= MARKERS[3].unwrap());
        prev = x;
    }
    assert!(!m.moving());
    assert_eq!(prev, MARKERS[3].unwrap());
    // The measured map itself has one velocity at uneven interior markers.
    let xs = MARKERS.map(Option::unwrap);
    let get = |q| transport(&xs, q, 15., 1449.).marker;
    assert!(((get(1.) - get(0.9999)) - (get(1.0001) - get(1.))).abs() < 0.0002);
}

#[test]
fn rewind_retires_before_reappearing_and_immediate_anchors() {
    let mut m = WaveMotion::default();
    m.aim(3, 4, false);
    let old = model(&m, 3, None);
    m.aim(0, 4, false);
    assert_eq!(rail(&old, 0).points, rail(&model(&m, 0, None), 0).points);
    m.advance(RETRACT * 0.75);
    assert_eq!(center_x(&m, 0), MARKERS[3].unwrap());
    assert!(m.frame(0, 4).strength < 0.17);
    m.advance(RETRACT - m.elapsed);
    assert!(m.frame(0, 4).strength < 1e-6);
    m.advance(GROW * 0.25);
    assert_eq!(center_x(&m, 0), MARKERS[0].unwrap());
    assert!(m.frame(0, 4).strength < 0.17);
    m.aim(1, 4, true);
    assert!(!m.moving());
    assert_eq!(center_x(&m, 1), MARKERS[1].unwrap());
    assert_eq!(m.frame(1, 4).strength, 1.);
}

#[test]
fn settled_wave_has_fixed_pointed_node_and_independent_vertical_motion() {
    let mut m = WaveMotion::default();
    let track = model(&m, 2, None);
    let gold = rail(&track, 0);
    assert_eq!(crest(gold)[0], MARKERS[2].unwrap());
    let gap = |x| line_y(&track.fixed, x) - gold.y(x, line_y(&track.fixed, x));
    assert!(gap(900.) > 5.);
    assert!(gap(900. - WAVE_REACH * SHOULDER) > 0.35);
    assert!(gap(900. + WAVE_REACH * SHOULDER) > 0.35);
    let inner = gap(900.) - gap(900. + WAVE_REACH * 0.12);
    let outer = (gap(900. + WAVE_REACH * 0.68) - gap(900. + WAVE_REACH * SHOULDER)).abs();
    assert!(inner / 0.12 > 3. * outer / 0.30);
    assert_eq!(gold.points, rail(&model(&m, 2, None), 0).points);
    let mut sign_independent = false;
    let mut trough = false;
    let mut before = Field::Gold.peaks(0.);
    for tick in 1..=480 {
        m.advance(1. / 60.);
        let p = Field::Gold.peaks(m.frame(2, 4).time);
        let track = model(&m, 2, None);
        let r = rail(&track, 0);
        assert_eq!(crest(r)[0], 900.);
        let gap = |x| line_y(&track.fixed, x) - r.y(x, line_y(&track.fixed, x));
        trough |= gap(900.) + 0.2 < gap(900. - WAVE_REACH * 0.12).min(gap(900. + WAVE_REACH * 0.12));
        assert!(p.into_iter().zip(before).all(|(p, b)| (p - b).abs() < 0.10));
        sign_independent |= p[1] * p[2] < -0.05;
        before = p;
        assert!(p.into_iter().zip(Field::Gold.peaks(tick as f64 / 60.))
            .all(|(a, b)| (a - b).abs() < 1e-6));
    }
    assert!(sign_independent && trough);
}

#[test]
fn hover_excites_pending_and_coexists_at_the_gold_node_then_fades() {
    let m = WaveMotion::default();
    let base = model(&m, 1, None);
    for x in [405., 1010.] {
        let full = model(&m, 1, Some(([x, 30.], 1.)));
        let leaving = model(&m, 1, Some(([x, 30.], 0.18)));
        let gone = model(&m, 1, Some(([x, 30.], 0.)));
        assert_eq!(full.cell.unwrap().marker, 405.);
        assert_eq!(full.fixed, base.fixed);
        assert_eq!(rail(&full, 0).points, rail(&base, 0).points);
        assert_eq!(rail(&leaving, 0).powers, rail(&base, 0).powers);
        let blue = rail(&full, 1);
        assert_eq!(crest(blue)[0], x);
        assert!(line_y(&base.fixed, x) - crest(blue)[1] > 1.);
        if x == 405. { assert!(crest(blue)[1] - crest(rail(&full, 0))[1] > 3.); }
        let departing = rail(&leaving, 1);
        assert_eq!(crest(departing)[0], x);
        assert!(departing.powers[departing.split] < 0.2 * blue.powers[blue.split]);
        assert!(gone.rails[1].is_none());
        let mut lamps = vec![];
        for r in full.rails.iter().flatten() { r.collect_lamps(BOUNDS, [1600., 100.], &mut lamps); }
        assert!(lamps.iter().any(|l| (9100..9110).contains(&l.id) && l.color[0] > l.color[2]));
        assert!(lamps.iter().any(|l| (9200..9210).contains(&l.id) && l.color[2] > l.color[0]));
    }
    assert!(model(&m, 1, Some(([1455., 30.], 1.))).rails[1].is_none());
    assert_eq!(crest(rail(&model(&m, 1, Some(([405., 23.], 1.))), 1))[0], 405.); // above curve, on label
    assert!(model(&m, 1, Some(([405., BOUNDS[1] - 1.], 1.))).rails[1].is_none());
    let clipped = Track::new(BOUNDS, [600., 10., 1100., 45.], &MARKERS, 1,
        m.frame(1, 4), 10., false, Some(([405., 30.], 1.))).unwrap();
    assert!(clipped.rails[1].is_none());
}

#[test]
fn shared_palette_and_peak_power_reach_both_shoulders() {
    // Snapshot of the current preferences: exposure EV ~0, white UI gains,
    // UI brightness 1, R strength 1. Compare the authored lamp and model
    // SDR clipping from direct light up to an equal amount of local return.
    let m = WaveMotion::default();
    let t = model(&m, 2, Some(([900., 30.], 1.)));
    for (role, dominant, opposite) in [(0, 0, 2), (1, 2, 0)] {
        let r = rail(&t, role);
        let mut lamps = vec![];
        r.collect_lamps(BOUNDS, [1600., 100.], &mut lamps);
        let [marker, _] = crest(r);
        let tips = [r.points()[0][0], r.points().last().unwrap()[0]];
        let (power, color) = if role == 0 { (2.56, UI_GOLD) } else { (2.32, UI_BLUE) };
        assert_eq!(r.powers[r.split], power);
        assert_eq!(lamps.iter().map(|l| l.power).fold(0., f32::max), power);
        assert!(lamps.iter().all(|l| l.color == color));
        // Samples cover a contiguous central 76% of each rail, rather than
        // just the (possibly clipped) hottest pixel. Use uploaded lamp data.
        for tip in tips {
            for i in 0..=38 {
                let x = lerp(marker, tip, i as f32 / 100.);
                let light = lamps.iter().find_map(|light| {
                    let UiLightShape::ClippedGradedSegment { clip, end, end_ratio, .. } = light.shape else { return None; };
                    (clip[0] <= x && x <= clip[2]).then_some((light, end, end_ratio))
                }).unwrap();
                let (light, end, low) = light;
                // Orthogonal chord coordinate at the actual rail centerline.
                let t = ((x - light.center[0]) / (end[0] - light.center[0])).clamp(0., 1.);
                let power = light.power * lerp(1., low, taper(t));
                for reflection in [0., 0.5, 1.] {
                    let display = light.color.map(|c| linear_to_srgb(0.08 + (1. + reflection) * c * power));
                    // The shared cyan-blue palette can clip to white at the
                    // hottest high-return core; direct light keeps blue/cyan hue.
                    assert!(display[dominant] > 0.9 && display[dominant] >= display[1]);
                    assert!(display[1] >= display[opposite], "{display:?}");
                    if reflection == 0. { assert!(display[dominant] > display[opposite] + 0.08, "{display:?}"); }
                }
            }
        }
    }
}

#[test]
fn uploaded_film_covers_the_clipped_union_once() {
    assert_eq!(film_color(0.), UI_GOLD);
    for (actual, expected) in film_color(1.).into_iter().zip(UI_BLUE) {
        assert!((actual - expected).abs() < 1e-6);
    }
    let viewport = [1100., 48.];
    let mut m = WaveMotion::default();
    for tick in 0..36 {
        m.advance(0.11);
        let hover = if tick % 2 == 0 { 455. } else { 850. };
        let t = model(&m, 1, Some(([hover, 30.], 0.85)));
        for mask in [BOUNDS, [307., 40.1, 946., 46.1], [391., 43.2, 491., 47.], [395., 7., 1000., 30.]] {
            let clip = intersect(mask, [0., 0., viewport[0], viewport[1]]).unwrap();
            let mut lights = vec![];
            t.collect_lamps(clip, viewport, &mut lights);
            let mut ids = std::collections::BTreeSet::new();
            assert!(lights.iter().all(|l| ids.insert(l.id)));
            let film: Vec<_> = lights.iter().filter_map(|l| {
                let UiLightShape::FilmBand { left, right } = l.shape else {
                    assert!((9100..9110).contains(&l.id) || (9200..9210).contains(&l.id));
                    return None;
                };
                assert!((FILM_BASE..FILM_BASE + MAX_FILM_BANDS as u64).contains(&l.id));
                assert_eq!(l.power, FILM_POWER);
                assert_eq!(l.viewport, viewport);
                assert!(left[0] < right[0] && (left[1] < left[2] || right[1] < right[2]));
                for [x, upper, lower] in [left, right] {
                    assert!(clip[0] <= x && x <= clip[2] && clip[1] <= upper && upper <= lower && lower <= clip[3]);
                }
                Some((left, right, l.color))
            }).collect();
            assert!(film.windows(2).all(|p| p[0].1[0] <= p[1].0[0]));
            let check = |x: f32| {
                let base = line_y(&t.fixed, x);
                let gold = rail(&t, 0).y(x, base);
                let blue = rail(&t, 1).y(x, base);
                let lo = gold.min(blue).max(clip[1]);
                let hi = base.min(clip[3]);
                let mut found = None;
                for &(a, b, color) in &film {
                    if a[0] <= x && x < b[0] {
                        assert!(found.is_none());
                        let u = (x - a[0]) / (b[0] - a[0]);
                        found = Some((lerp(a[1], b[1], u), lerp(a[2], b[2], u)));
                        if gold < base && blue < base { assert_ne!(color, film_color(0.)); assert_ne!(color, film_color(1.)); }
                    }
                }
                if clip[0] <= x && x < clip[2] && hi - lo > 0.0001 {
                    let (upper, lower) = found.unwrap_or_else(|| panic!("no film at {x}: [{lo}, {hi}]"));
                    assert!((upper - lo).abs() < 0.0001 && (lower - hi).abs() < 0.0001);
                } else if let Some((upper, lower)) = found { assert!(lower - upper <= 0.0001); }
            };
            for i in 0..=500 { check(BOUNDS[0] + i as f32 * 2.17); }
            for &(a, b, _) in &film { for u in [0.12, 0.5, 0.88] { check(lerp(a[0], b[0], u)); } }
        }
    }
}

#[test]
fn finite_lamps_join_cleanly_and_fit_compact_and_normal_lanes() {
    for width in [72., 1440.] {
        for (label, lane) in [(15., 11.), (19., 21.)] {
            let bounds = [12., 7., 12. + width, 7. + label + lane];
            let xs = [0.14, 0.38, 0.63, 0.86].map(|t| Some(12. + width * t));
            let mut m = WaveMotion::default();
            m.aim(0, 4, false);
            m.aim(2, 4, false);
            for _ in 0..30 {
                let t = Track::new(bounds, bounds, &xs, 2, m.frame(2, 4), label * 0.5, false,
                    Some(([12. + width * 0.84, 8. + label], 1.))).unwrap();
                let pending = t.cell.unwrap().right;
                assert!(rail(&t, 0).points().last().unwrap()[0] < pending);
                assert!(crest(rail(&t, 1))[0] > pending);
                for r in t.rails.iter().flatten() {
                    let mut lamps = vec![];
                    r.collect_lamps(bounds, [1600., 100.], &mut lamps);
                    assert_eq!(lamps.len(), r.len - 1);
                    assert!((8..=10).contains(&lamps.len()));
                    assert_eq!(r.powers[0], 0.);
                    assert_eq!(r.powers[r.len - 1], 0.);
                    assert!(r.powers[..=r.split].windows(2).all(|p| p[0] <= p[1]));
                    assert!(r.powers[r.split..r.len].windows(2).all(|p| p[0] >= p[1]));
                    if width == 1440. {
                        assert!(r.points().last().unwrap()[0] - r.points[0][0] > 190.);
                        assert!(r.stroke > 2.5);
                    }
                    for (i, light) in lamps.iter().enumerate() {
                        let (end, stroke, clip, ratio) = match light.shape {
                            UiLightShape::ClippedGradedSegment { end, stroke, clip, end_ratio } => (end, stroke, clip, end_ratio),
                            UiLightShape::ClippedSegment { end, stroke, clip, .. } => (end, stroke, clip, 1.),
                            _ => panic!("expected clipped finite source"),
                        };
                        let (a, b) = (r.points[i], r.points[i + 1]);
                        let (lo, hi) = if light.center[0] < end[0] {
                            assert_eq!((light.center, end), (a, b));
                            (light.power, light.power * ratio)
                        } else {
                            assert_eq!((end, light.center), (a, b));
                            (light.power * ratio, light.power)
                        };
                        assert_eq!((clip[0], clip[2]), (a[0], b[0]));
                        if i > 0 {
                            // Each chord retains at least its side of the join disk.
                            // Check an interior rectangle of that half-disk, even
                            // for short chords and the steepest compact stations.
                            let w = (b[0] - a[0]).min(stroke * 0.25);
                            for dy in [-stroke * 0.25, stroke * 0.25] {
                                let p = [a[0] + w * 0.5, a[1] + dy];
                                assert!(clip[0] < p[0] && p[0] < clip[2] && clip[1] < p[1] && p[1] < clip[3]);
                                assert!((p[0] - a[0]).hypot(p[1] - a[1]) < stroke * 0.5);
                            }
                        }
                        assert!((lo - r.powers[i]).abs() < 1e-5 && (hi - r.powers[i + 1]).abs() < 1e-5);
                        for u in [0.15, 0.5, 0.85] {
                            let x = lerp(a[0], b[0], u);
                            assert!(lerp(a[1], b[1], u) < line_y(&t.fixed, x));
                        }
                        let g = |p: [f32; 2]| line_y(&t.fixed, p[0]);
                        if i == 0 { assert_eq!(a[1], g(a)); } else { assert!(a[1] < g(a)); }
                        if i == r.len - 2 { assert_eq!(b[1], g(b)); } else { assert!(b[1] < g(b)); }
                        assert!(a[1].min(b[1]) - stroke * 0.5 > bounds[1] + label + 1.);
                        assert!(a[1].max(b[1]) + stroke * 0.5 < bounds[3] - 1.);
                    }
                }
                m.advance(0.016);
            }
        }
    }
}

#[test]
fn both_status_profiles_double_measured_lift_until_the_compact_lane_caps_it() {
    use super::super::{CAP_CLEARANCE, COMPACT_HEADER_HEIGHT, HEADER_HEIGHT};

    let station = [Some(900.)];
    let bot = [Some(180.), Some(405.), Some(900.)];
    for centers in [&station[..], &bot[..]] {
        for (header, label) in [(HEADER_HEIGHT, 19.), (COMPACT_HEADER_HEIGHT, 15.)] {
            let [left, top, right, _] = BOUNDS;
            let bounds = [left, top, right, top + header - 2. * CAP_CLEARANCE];
            let label_bottom = top + label;
            let active = centers.len() - 1;
            let mut hit_cap = [false; 2];
            let mut reached_double = [false; 2];
            let mut old_peak = [0_f32; 2];
            let mut new_peak = [0_f32; 2];
            for tick in 0..96 {
                let frame = WaveFrame { time: f64::from(tick) / 12., ..WaveMotion::default().frame(active, centers.len()) };
                let track = Track::new(bounds, bounds, centers, active, frame, label * 0.5, false,
                    Some(([920., label_bottom + 1.], 1.))).unwrap();
                let start = track.fixed[0];
                let end = track.fixed[GUIDE_STEPS];
                // Previous one-way travel, with the original fixed guide and no
                // extra cap. The measured cells here allow each full X reach.
                let old_amplitude = (start[1] - label_bottom - VERTICAL_CLEARANCE).clamp(0., 6.8);
                for (i, (marker, field)) in [(900., Field::Gold), (920., Field::Blue)].into_iter().enumerate() {
                    let current = rail(&track, i);
                    let old = Rail::new(&track.fixed, StageCell { left: start[0], marker, right: end[0] },
                        field, frame.time, old_amplitude, 1., active == 0, f32::NEG_INFINITY).unwrap();
                    assert_eq!(current.len, old.len);
                    let ceiling = label_bottom + 1. + current.stroke * 0.5;
                    let mut gain = 2_f32;
                    for &[x, y] in old.points() {
                        let base = line_y(&track.fixed, x);
                        let lift = base - y;
                        if lift > 0. { gain = gain.min((base - ceiling) / lift); }
                    }
                    for (&[x, y], &[old_x, old_y]) in current.points().iter().zip(old.points()) {
                        assert_eq!(x, old_x);
                        let base = line_y(&track.fixed, x);
                        assert!((base - y - gain * (base - old_y)).abs() < 0.0001);
                        assert!(y >= ceiling && y + current.stroke * 0.5 < bounds[3] - 1.);
                        old_peak[i] = old_peak[i].max(base - old_y);
                        new_peak[i] = new_peak[i].max(base - y);
                    }
                    hit_cap[i] |= gain < 1.999;
                    reached_double[i] |= gain == 2.;
                }
            }
            assert_eq!(reached_double, [true; 2]);
            assert_eq!(hit_cap, [header == COMPACT_HEADER_HEIGHT; 2]);
            for (new, old) in new_peak.into_iter().zip(old_peak) {
                assert!(new > old);
                if header == HEADER_HEIGHT { assert!((new - 2. * old).abs() < 0.0001); }
            }
        }
    }
}

#[test]
fn compact_lane_crest_travels_in_place_with_full_cap_clearance() {
    use super::super::{CAP_CLEARANCE, COMPACT_HEADER_HEIGHT};

    let label = 15.;
    let height = COMPACT_HEADER_HEIGHT - 2. * CAP_CLEARANCE;
    assert_eq!(height, 26.);
    for width in [72., 1440.] {
        let bounds = [12., 7., 12. + width, 7. + height];
        let xs = [0.14, 0.38, 0.63, 0.86].map(|t| Some(12. + width * t));
        let x = 12. + width * 0.84; // Hover over pending.
        let mut m = WaveMotion::default();
        let mut extrema = [[f32::INFINITY, f32::NEG_INFINITY]; 2];
        for _ in 0..480 {
            let t = Track::new(bounds, bounds, &xs, 1, m.frame(1, 4), label * 0.5, false,
                Some(([x, bounds[3] - 2.], 1.))).unwrap();
            for (i, marker) in [xs[1].unwrap(), x].into_iter().enumerate() {
                let r = rail(&t, i);
                let [cx, cy] = crest(r);
                assert_eq!(cx, marker);
                extrema[i][0] = extrema[i][0].min(cy);
                extrema[i][1] = extrema[i][1].max(cy);
                for &[_x, y] in r.points() {
                    assert!(y - r.stroke * 0.5 > bounds[1] + label + 1.);
                    assert!(y + r.stroke * 0.5 < bounds[3] - 1.);
                }
            }
            m.advance(1. / 60.);
        }
        for (role, [lo, hi]) in extrema.into_iter().enumerate() {
            eprintln!("compact width {width}, role {role}: {:.2}px peak-to-peak", hi - lo);
            assert!(hi - lo > if width == 72. { 2.8 } else { 3.5 }, "width {width}: crest {lo}..{hi}");
        }
    }
}

#[test]
fn single_station_rails_have_linear_ridges_and_one_film_in_narrow_and_full_lanes() {
    for width in [72., 1440.] {
        let bounds = [12., 7., 12. + width, 33.];
        let marker = 12. + width * 0.42;
        let hover = marker + 3.;
        let mut motion = WaveMotion::default();
        let track = |motion: &WaveMotion, hover| Track::new(bounds, bounds, &[Some(marker)], 0,
            motion.frame(0, 1), 7.5, false, hover).unwrap();
        let resting = track(&motion, None);
        let pointer = Some(([hover, 23.], 1.));
        let t = track(&motion, pointer);
        assert!(resting.rails[1].is_none());
        assert_eq!(rail(&resting, 0).points(), rail(&t, 0).points());
        motion.advance(0.001);
        let next = track(&motion, pointer);
        motion.advance(1.6);
        let later = track(&motion, pointer);
        for (role, x, limit) in [(0, marker, WAVE_REACH), (1, hover, HOVER_REACH)] {
            let r = rail(&t, role);
            assert_eq!(crest(r)[0], x);
            let cell = t.cell.unwrap();
            let gap = |x| line_y(&t.fixed, x) - r.y(x, line_y(&t.fixed, x));
            for tip in [r.points()[0][0], r.points().last().unwrap()[0]] {
                let reach = (tip - x).abs();
                let sign = (tip - x).signum();
                assert!(cell.left <= tip && tip <= cell.right && reach <= limit + 0.0001);
                let notch = x + sign * (0.18 * reach).min(10.);
                let ridge = x + sign * (0.43 * reach).min(24.);
                let knee = x + sign * (0.72 * reach).min(42.);
                assert!(gap(x) > gap(notch) + 0.5);
                assert!(gap(ridge) > gap(notch) + 0.35 && gap(ridge) > gap(knee) + 0.5);
                for (a, b) in [(x, notch), (notch, ridge), (ridge, knee), (knee, tip)] {
                    assert!((gap(a.midpoint(b)) - gap(a).midpoint(gap(b))).abs() < 0.0001);
                }
            }
            for (&[x, y], &[nx, ny]) in r.points().iter().zip(rail(&next, role).points()) {
                assert_eq!(x, nx);
                assert!((y - ny).abs() < 0.02);
                assert!((0. ..=TRAVEL_GAIN * BASE_TRAVEL_LIMIT).contains(&gap(x)));
                assert!(y - r.stroke * 0.5 > bounds[1] + 16. && y + r.stroke * 0.5 < bounds[3] - 1.);
            }
            assert!((crest(r)[1] - crest(rail(&later, role))[1]).abs() > 0.5);
        }
        let mut lights = vec![];
        t.collect_lamps(bounds, [1600., 100.], &mut lights);
        for (base, power) in [(9100, 2.56), (9200, 2.32)] {
            let lamps: Vec<_> = lights.iter().filter(|l| (base..base + 10).contains(&l.id)).collect();
            assert!((8..=10).contains(&lamps.len()) && lamps.iter().all(|l| l.power <= power));
        }
        let bands: Vec<_> = lights.iter().filter_map(|l| {
            let UiLightShape::FilmBand { left, right } = l.shape else { return None; };
            assert_eq!(l.power, FILM_POWER);
            Some((left, right, l.color))
        }).collect();
        assert!(bands.iter().any(|b| b.2 != film_color(0.) && b.2 != film_color(1.)));
        assert!(bands.windows(2).all(|p| p[0].1[0] <= p[1].0[0]));
    }
}

#[test]
fn forced_color_receipt_and_incomplete_measurement_leave_no_fields() {
    let motion = WaveMotion::default();
    let single = motion.frame(0, 1);
    let multi = motion.frame(0, 4);
    for (centers, frame, forced, label) in [(&MARKERS[..], multi, true, 10.),
        (&MARKERS[..1], single, true, 10.), (&MARKERS[..1], single.marker_only(), false, 10.),
        (&[None; 4][..], multi, false, 10.), (&MARKERS[..], multi, false, 21.)] {
        let m = Track::new(BOUNDS, BOUNDS, centers, 0, frame, label, forced, Some(([181., 30.], 1.))).unwrap();
        if centers.len() == 1 { assert_eq!(m.cell.unwrap().marker, MARKERS[0].unwrap()); }
        assert!(m.rails.iter().all(Option::is_none));
        let mut lights = vec![];
        m.collect_lamps(BOUNDS, [1600., 100.], &mut lights);
        assert!(lights.is_empty());
    }
}
