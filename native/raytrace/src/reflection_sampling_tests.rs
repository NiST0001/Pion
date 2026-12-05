//! CPU work/error proxies for rear-wall quadrature and mip reconstruction.
//! No renderer, recorded frames, timing assumptions or external data.

const FULL: u32 = 0;
const BALANCED: u32 = 1;
const PERFORMANCE: u32 = 2;
const MINIMAL: u32 = 3;
const COARSE: u32 = 4;

fn mip_weight(w: f64, quality: u32) -> f64 {
    match quality {
        BALANCED => ((w - 0.25) * 2.0).clamp(0.0, 1.0),
        PERFORMANCE => ((w - 0.375) * 4.0).clamp(0.0, 1.0),
        MINIMAL | COARSE => ((w - 0.4375) * 8.0).clamp(0.0, 1.0),
        _ => w,
    }
}

fn level_count(w: f64, quality: u32) -> u32 {
    let blend = mip_weight(w, quality);
    1 + u32::from(blend < 1.0 && (quality == FULL || blend > 0.0))
}

// One axis of lens_frost_step, including the odd-size seed and collapsed axes.
fn step(size: u32, src: u32, dst: u32) -> f64 {
    if src == dst { return 0.0; }
    let phase = if dst % 2 == 0 { 1.0 / 12.0 } else { -1.0 / 6.0 };
    let v = if src % 2 == 0 { 0.75 } else { 2.0 / 3.0 + phase / f64::from(dst).powi(2) };
    v * (f64::from(size) / f64::from(src)).powi(2)
}

#[test]
fn chat_wall_chord_shortcut_preserves_terminal_level_on_odd_and_collapsed_axes() {
    for size in [[1920u32, 1080], [1919, 1079], [33, 2560], [3001, 1], [3, 5], [1, 1]] {
        let seed = size.map(|x| x.div_ceil(2));
        let count = (1 + seed[0].max(seed[1]).ilog2()).min(6);
        let dims = |l: u32| seed.map(|x| (x >> l).max(1u32));
        let bound = if count < 2 { 1.0 } else {
            let src = dims(count - 2);
            let spacing = |i: usize| f64::from(size[i]) / f64::from(src[i].max(2));
            1.0 + spacing(0).max(spacing(1)).powi(2)
        };
        let walk = |variance: f64, jump: bool| {
            let bracket = ((4.0*variance).max(1.0) as u32).ilog2() / 2;
            let first = if jump { bracket.min((size[0] | size[1]).trailing_zeros()).min(count) } else { 0 };
            let mut src = size.map(|x| x >> first);
            let mut acc = [0.25 * f64::from((1u32 << (2*first)) - 1); 2];
            for i in first..count {
                let dst = dims(i);
                let lo = acc[0].max(acc[1]);
                for j in 0..2 { acc[j] += step(size[j], src[j], dst[j]); }
                let hi = acc[0].max(acc[1]);
                if variance < hi { return ((i, (variance - lo) / (hi - lo)), i + 1 - first, [lo, hi]); }
                src = dst;
            }
            ((count - 1, 1.0), count - first, [0.0; 2])
        };
        let next_visible = |v, (level, [lo, hi]): (u32, [f64; 2])| {
            if v > 0.0 && v >= lo && v < hi { ((level, (v - lo) / (hi - lo)), 0) }
            else { let (lod, steps, _) = walk(v, true); (lod, steps) }
        };
        let mut long_pair = [0; 2];
        let long_chord = 400.0f64.powi(2) / 48.0;
        // Sweep a clipped wall footprint on both sides of the shortcut,
        // with independent roughness contributions at the two visible nodes.
        for residual in [0.01, 1.0, 9.0, bound * 0.999, bound, bound * 1.001, long_chord] {
            for rough in [0.0, 3.5] {
                let reference = walk(residual + rough * rough, false);
                let balanced = if residual >= bound { ((count - 1, 1.0), 0, [0.0; 2]) } else { walk(residual + rough * rough, true) };
                assert_eq!(reference.0, balanced.0, "{size:?}, residual={residual}");
                if residual < bound {
                    let ((level, _), _, span) = walk(residual, true);
                    let second = next_visible(residual + rough * rough, (level, span));
                    assert_eq!(second.0, reference.0);
                    if span[1] > 0.0 {
                        // Reuse stops exactly at the next mip, including odd grids.
                        assert_eq!(next_visible(span[1], (level, span)).0, walk(span[1], false).0);
                    }
                }
                if residual == long_chord { long_pair[0] += reference.1; long_pair[1] += balanced.1; }
            }
        }
        assert_eq!(long_pair, [2 * count, 0]);
        if size == [1920, 1080] { // two nonterminal transient rays
            for v in [31.75, 50.0, 62.25] {
                assert_eq!(walk(v, false).0, walk(v, true).0);
                assert_eq!([walk(v, false).1, walk(v, true).1], [4, 1]);
            }
            // Two independent visible hits inside the fourth bracket share
            // only the bracket walk. The hit's phase sets its lookup count.
            let ((level, _), steps, span) = walk(31.75, true);
            assert_eq!(steps + next_visible(50.0, (level, span)).1, 1);
            for (v, expected) in [(31.75, [2, 1, 1]), (35.0, [2, 2, 1]), (40.0, [2, 2, 2]),
                (50.0, [2, 1, 1]), (62.25, [1, 1, 1])] {
                let (_, w) = walk(v, true).0;
                assert_eq!([BALANCED, PERFORMANCE, MINIMAL].map(|q| level_count(w, q)), expected);
            }
        }
        if size[0].max(size[1]) >= 400 {
            eprintln!("{size:?}, 400px wall chord: variance steps {long_pair:?}; both receivers retained");
        }
    }
}

#[test]
fn rear_mip_blend_keeps_constants_and_peak_position_with_bounded_stripe_error() {
    // Two successive symmetric low-pass levels sampled at the same wall
    // point. Move a smooth field, narrow peak, and high-frequency stripes
    // through the whole footprint. Count level evaluations, not texels.
    let qualities = [FULL, BALANCED, PERFORMANCE, MINIMAL];
    let mut counts = [0; 4];
    let mut worst = [[0.0f64; 4]; 3];
    for k in 0..=64 {
        let w = f64::from(k) / 64.0;
        let weights = qualities.map(|q| mip_weight(w, q));
        for (i, q) in qualities.into_iter().enumerate() {
            counts[i] += level_count(w, q);
            assert!((0.0..=1.0).contains(&weights[i]));
        }
        let mut peak = [(0, -1.0); 4];
        for i in -64..=64 {
            let x = f64::from(i) / 64.0;
            let fine = [1.0, 0.5 + 0.2*x, (-0.5*(x/0.028).powi(2)).exp(), 0.5 + 0.45*(39.0*x).cos()];
            let coarse = [1.0, fine[1], 0.5*(-0.5*(x/0.056).powi(2)).exp(), 0.5 + 0.09*(39.0*x).cos()];
            for field in 0..fine.len() {
                let v = weights.map(|t| (1.0-t)*fine[field] + t*coarse[field]);
                for j in 0..3 {
                    let error = (v[j+1] - v[j]).abs();
                    assert!(error <= (fine[field]-coarse[field]).abs()/4.0 + 1e-14);
                    worst[j][field] = worst[j][field].max(error);
                }
                if field == 2 {
                    for j in 0..4 { if v[j] > peak[j].1 { peak[j] = (i, v[j]); } }
                }
            }
        }
        assert_eq!(peak.map(|p| p.0), [0; 4]);
    }
    for [dc, ramp, spot, stripe] in worst {
        assert!(dc < 1e-14 && ramp < 1e-14 && spot <= 0.125 + 1e-14 && stripe <= 0.09 + 1e-14);
    }
    assert_eq!(counts, [129, 96, 80, 72]);
    eprintln!("65 mip phases: Full/Balanced/Performance/Minimal levels {counts:?}, successive max errors {worst:?}");
}

// Wall coordinates in render pixels along the facet normal and tangent.
#[derive(Debug, PartialEq)]
struct WallLobe { r: f64, t: f64, variance: f64, mass: f64 }

fn chord_split(resolution: f64) -> (u32, f64) {
    let n = if resolution > 2.0 { 4 } else if resolution > 1.0 { 2 } else { 1 };
    (n, (f64::from(n) - resolution) / f64::from(n*n))
}

fn chord_position(j: u32, n: u32, shift: f64) -> f64 {
    (f64::from(j) + 0.5) / f64::from(n) + if j % 2 == 0 { shift } else { -shift }
}

// Variance bracket ends in the fixture's actual six-level pyramid.
fn wall_mips() -> [f64; 6] {
    let size = [3440u32, 1440];
    let mut src = size;
    let mut v = [0.0f64; 2];
    std::array::from_fn(|_| {
        for i in 0..2 {
            let dst = (src[i] / 2).max(1);
            v[i] += step(size[i], src[i], dst);
            src[i] = dst;
        }
        v[0].max(v[1])
    })
}

// One rail/topbar strip, or one fixed tangent node of a split shadow band.
fn wall_strip(wall: f64, rough: f64, shadow_shift: Option<f64>, quality: u32) -> Vec<WallLobe> {
    wall_strip_grid(wall, rough, shadow_shift, quality, &receiver_grid(10, 0.0))
}

fn receiver_grid(reference: u32, collapse: f64) -> Vec<f64> {
    let n = if collapse == 1.0 { 3 } else { reference };
    (0..=n).map(|i| {
        let t = f64::from(i) / f64::from(n);
        let t = if i == n { 1.0 } else if collapse == 1.0 { 0.25 * f64::from(i) }
            else { t + collapse * (0.25 * f64::from((4 * i / n).min(2)) - t) };
        t*t*(3.0 - 2.0*t)
    }).collect()
}

fn wall_strip_grid(wall: f64, rough: f64, shadow_shift: Option<f64>, quality: u32, grid: &[f64]) -> Vec<WallLobe> {
    let shadowed = shadow_shift.is_some();
    let balanced = quality >= BALANCED;
    let terminal = wall_mips()[5];
    let mut out = Vec::new();
    let edge = 0.005 * 1440.0;
    let point = |d: f64| {
        // Match lens_rear_point at the tiny positive boundaries of a
        // collapsing cell, where 1 - (1 - d/edge)^4 can round to zero.
        let dx = d / edge;
        let x = 1.0 - dx;
        let y = (dx * (1.0 + x) * (1.0 + x*x)).sqrt().sqrt();
        let (h, v) = (x.powi(3), y.powi(3));
        let down = (h*h - v*v) / (h*h + v*v);
        let across = 2.0*h*v / (h*h + v*v);
        let z = 0.295 * 1440.0 - edge * (1.0 - y);
        let hit = if down > 0.0 { z * across / down - d } else { f64::INFINITY };
        let fresnel = 0.04 + 0.96 * (1.0 - v / h.hypot(v)).powi(5);
        (hit, 0.43 * 2.0 * rough.powi(2) * z / down, fresnel)
    };
    let mut hi = 1.0_f64.min(edge * (1.0 - 2.0_f64.powf(-0.25)));
    if point(hi).0 > wall {
        let mut lo = 0.0;
        for _ in 0..12 {
            let mid = 0.5 * (lo + hi);
            if point(mid).0 <= wall { lo = mid; } else { hi = mid; }
        }
        hi = lo;
    }
    let smooth = |s: f64| s*s*(3.0 - 2.0*s);
    let density = smooth((rough / 0.1).min(1.0));
    let (cap, final_spacing) = if balanced { (3.0 + (5.0*density).floor(), 1.35) } else { (4.0 + (12.0*density).floor(), 0.9) };
    let spacing = 2.0 + (final_spacing - 2.0)*density;
    let mut cuts: Vec<_> = grid.iter().map(|&t| hi*t).collect();
    let shadows = [0.30, 0.43, 0.431, 0.54].map(|s| hi * (s + shadow_shift.unwrap_or(0.0)));
    if shadowed { cuts.extend(shadows); cuts.sort_by(f64::total_cmp); }
    for cell in cuts.windows(2) {
        let (a, b) = (cell[0], cell[1]);
        if b <= a { continue; }
        if shadowed && ((a >= shadows[0] && a < shadows[1]) || (a >= shadows[2] && a < shadows[3])) { continue; }
        let d = 0.5 * (a + b);
        let dd = (b - a) * 0.5 / 3.0_f64.sqrt();
        let mass = (b - a) * 0.5 * (point(d-dd).2 + point(d+dd).2);
        let (mid, core, _) = point(d);
        let (left, right) = (point(a).0, point(b).0);
        let desired = (right-left) / (spacing * core).max(1.0);
        let mut resolution = desired.ceil().clamp(1.0, cap);
        let mut n = resolution as u32;
        let mut shift = 0.0;
        let mix_in = smooth(((core-0.8)/0.8).clamp(0.0, 1.0));
        if quality >= PERFORMANCE {
            let cap = 2.0 + 2.0 * smooth(((density - 0.2) / 0.8).clamp(0.0, 1.0));
            resolution = (0.5 * desired).clamp(1.0, cap);
            if quality >= MINIMAL { resolution = resolution.min(2.0 - mix_in); }
            (n, shift) = chord_split(resolution);
        }
        let step = (right-left) / resolution;
        let residual = step*step/12.0 * smooth((step-1.0).clamp(0.0, 1.0));
        for j in 0..n {
            let t = chord_position(j, n, shift);
            let u = 2.0*t - 1.0;
            let r = mid + u.min(0.0)*(mid-left) + u.max(0.0)*(right-mid);
            assert!(r >= 0.0 && r <= wall && mass > 0.0);
            let tangents: &[f64] = if quality >= MINIMAL || balanced && (shadowed || 0.35*core >= 1.5) { &[0.0] }
                else if shadowed { &[0.0, 0.0] } else { &[-0.288675135, 0.288675135] };
            let peak = 1.0 - 0.8775*mix_in;
            let w = 0.30*mix_in;
            let narrow = residual + peak*core*core;
            let gap = (0.8775/0.30)*core*core;
            let populations = if quality >= PERFORMANCE {
                [(1.0, narrow / (1.0 - w*gap/(narrow + gap).max(1e-20))), (0.0, 0.0)]
            } else if balanced && narrow >= terminal {
                [(1.0, terminal), (0.0, 0.0)]
            } else { [(1.0-w, narrow), (w, narrow + gap)] };
            for &t in tangents {
                for (gain, variance) in populations {
                    if gain > 0.0 {
                        out.push(WallLobe { r, t, variance: variance.min(terminal),
                            mass: mass*gain/(f64::from(n)*tangents.len() as f64) });
                    }
                }
            }
        }
    }
    if shadowed {
        let [a, b, c, d] = shadows.map(|s| point(s).0);
        assert!(out.iter().all(|l| !(a..b).contains(&l.r) && !(c..d).contains(&l.r)));
        assert!(out.iter().any(|l| (b..c).contains(&l.r) && l.mass > 0.0));
    }
    out
}

fn wall_level_queries(lobes: &[WallLobe], quality: u32) -> u32 {
    let mips = wall_mips();
    lobes.iter().map(|l| {
        let i = mips.partition_point(|&hi| hi <= l.variance);
        if l.variance <= 0.0 || i == mips.len() { return 1; }
        let lo = if i == 0 { 0.0 } else { mips[i-1] };
        level_count((l.variance - lo) / (mips[i] - lo), quality)
    }).sum()
}

fn wall_spot(lobes: &[WallLobe], sigma: f64, x: f64, y: f64) -> f64 {
    lobes.iter().map(|l| {
        let var = sigma*sigma + l.variance;
        let dist2 = (l.r-x).powi(2) + (l.t-y).powi(2);
        l.mass * sigma*sigma/var * (-0.5*dist2/var).exp()
    }).sum()
}

#[test]
fn non_composer_wall_strips_reduce_lookups_and_track_moving_contrast() {
    // Link the CPU rules to the active call sites: a compact rule conditional
    // on the slot, appearance or an empty layout must fail this regression.
    let shader = include_str!("shaders/lens_optics.wgsl");
    let cells = shader.split_once("fn lens_rear_cells(").unwrap().1.split_once("fn lens_rear_arc(").unwrap().0;
    assert!(cells.contains("3.0 + floor(5.0 * density), balanced)"));
    assert!(cells.contains("if (LENS_REFLECTION_QUALITY >= LENS_QUALITY_PERFORMANCE)"));
    assert!(cells.contains("resolution = clamp(0.5 * desired, 1.0, cap)"));
    assert!(cells.contains("let minimal = LENS_REFLECTION_QUALITY >= LENS_QUALITY_MINIMAL;"));
    assert!(cells.contains("if (minimal) { resolution = min(resolution, 2.0 - smoothstep(0.8, 1.6, core)); }"));
    assert!(cells.contains("let merge_width = minimal ||"));
    assert!(shader.contains("select(smoothstep(0.0, 0.09, rough), 0.0, LENS_REFLECTION_QUALITY >= LENS_QUALITY_MINIMAL)"));
    assert!(!cells.contains("ctx.slot ==") && !cells.contains("ctx.overlap ==") && !cells.contains("ui_style.appearances"));
    let chat = include_str!("shaders/chat_glass.wgsl").split_once("fn chat_rear(").unwrap().1;
    let (receivers, visible) = chat.split_once("if (!lens_rear_donor(ctx, node.receiver, sample, node.z)) { continue; }").unwrap();
    assert!(receivers.contains("for (var i = 0u; i < 2u; i++)") && receivers.contains("chat_sample_hit(at, candidates)"));
    assert!(visible.contains("v >= bracket.span.x && v < bracket.span.y"));
    assert!(visible.contains("lens_fresnel(node.nz) * lens_rear_prefilter(sample, size, lod)"));
    assert!(shader.contains("lens_rear_visible(ctx, pos, true) && !lens_blocked(pos, end, ctx.slot)"));
    assert!(shader.contains("return LensRearLobes(lod, lod, 0.0)"));
    let prefilter = shader.split_once("fn lens_rear_prefilter(").unwrap().1.split_once("\n}").unwrap().0;
    assert!(prefilter.contains("select(0.25, 0.375, compact)") && prefilter.contains("select(2.0, 4.0, compact)"));
    assert!(prefilter.contains("LENS_QUALITY_MINIMAL) { w = clamp(2.0 * w - 0.5, 0.0, 1.0); }"));
    assert!(prefilter.contains("lens_background(sharp_position)") && prefilter.contains("textureSampleLevel(frost_scene,"));
    for split in [1.0, 2.0] {
        let (parents, old_shift) = chord_split(split);
        let (children, shift) = chord_split(split + 1e-8);
        assert_eq!(children, 2*parents);
        for j in 0..children {
            let displacement = chord_position(j, children, shift) - chord_position(j/2, parents, old_shift);
            assert!(displacement.abs() < 1e-8);
        }
    }
    for (rough, reach, shadow, expected) in [(0.0, 480.0_f64, None, [40, 20]),
        (0.07, 960.0, Some(0.0), [37, 10]), (0.18, 1274.0, Some(0.0), [29, 10])] {
        let rules = [FULL, BALANCED, PERFORMANCE, MINIMAL].map(|q| wall_strip(reach, rough, shadow, q));
        // Count center/core/shoulder source lookups; exclude optional lateral donors.
        let work = rules.each_ref().map(Vec::len);
        let dc = rules.each_ref().map(|v| v.iter().map(|l| l.mass).sum::<f64>());
        eprintln!("rough={rough}: Full/Balanced/Performance/Minimal W lobe lookups {work:?}, white-wall responses {dc:?}");
        assert_eq!([work[2], work[3]], expected);
        // A lobe lookup may straddle two mip levels. Count those separately.
        let levels = [PERFORMANCE, MINIMAL].map(|q| wall_level_queries(&rules[q as usize], q));
        eprintln!("rough={rough}: Performance/Minimal W level evaluations {levels:?}");
        assert!(levels[1] < levels[0]);
        assert!(work[1]*100 <= work[0]*85 && work[2]*100 <= work[1]*75);
        assert!(dc.iter().all(|mass| (mass / dc[0] - 1.0).abs() < 1e-12));
        // Dawn fine_pitch = round(6*min(w/1600,h/900)). Move a dim broad
        // crest and a bright sub-tile spot along the chord in 1 px steps.
        // Analytic Gaussian wall/filter convolution approximates the mips;
        // divide all four by old white-wall response (no per-rule normalization).
        let pitch = (6.0 * (3440.0/1600.0_f64).min(1440.0/900.0)).round();
        for (gain, sigma) in [(0.12, 3.0*pitch), (1.0, pitch/3.0)] {
            let mut peak = [0.0_f64; 4];
            let mut worst = [0.0_f64; 3];
            let mut previous = [0.0; 3];
            let mut motion = [0.0_f64; 3];
            for frame in 0..=reach.floor() as u32 {
                let x = f64::from(frame);
                let y = 0.25*pitch*(x/pitch).sin();
                let value = rules.each_ref().map(|v| gain * wall_spot(v, sigma, x, y) / dc[0]);
                for i in 0..4 { peak[i] = peak[i].max(value[i]); }
                for i in 0..3 {
                    let delta = value[i+1] - value[i];
                    worst[i] = worst[i].max(delta.abs());
                    if frame > 0 { motion[i] = motion[i].max((delta-previous[i]).abs()); }
                    previous[i] = delta;
                }
            }
            eprintln!("rough={rough}: gain {gain}, sigma {sigma}px, peaks {peak:?}, successive max errors {worst:?}, 1px motion errors {motion:?}");
            assert!(peak[0] > 0.0 && peak[1] >= 0.70*peak[0] && peak[2] >= 0.50*peak[1]);
            assert!(worst[0] < 0.04 && motion[0] < 0.012);
            assert!(worst[1] < 0.06 && motion[1] < 0.02);
            assert!(peak[3] >= 0.35*peak[2] && worst[2] < 0.08 && motion[2] < 0.02);
        }
    }
    // Translate both masks across the grid. Each surviving slit gets its
    // own hit, but none of the blocked Fresnel mass returns to the wall.
    let mass = |v: &[WallLobe]| v.iter().map(|l| l.mass).sum::<f64>();
    let clear = mass(&wall_strip(960.0, 0.07, None, MINIMAL));
    for frame in -16..=16 {
        let shift = Some(f64::from(frame) / 128.0);
        let reference = wall_strip(960.0, 0.07, shift, PERFORMANCE);
        let minimal = wall_strip(960.0, 0.07, shift, MINIMAL);
        assert!(mass(&minimal) < clear && (mass(&minimal) - mass(&reference)).abs() < 1e-12);
        assert!(minimal.len() < reference.len());
        // The two physical shadow bands force the original grid and events,
        // including the 0.001-wide moving slit, even in Coarse.
        let collapse = bundle_clearance([3440.0, 1440.0], [1.0, 0.0], 0.005,
            [0.12, 0.0, 0.14], [0.01, 0.03, 0.01]);
        assert_eq!(collapse, 0.0);
        assert_eq!(wall_strip_grid(960.0, 0.07, shift, COARSE, &receiver_grid(10, collapse)), minimal);
    }
}

// World-space box at c relative to a receiver pixel centered on XY=0.
// Keep the camera column independent of the descending wall-ray strip.
fn bundle_clearance([w, h]: [f64; 2], n: [f64; 2], edge: f64, c: [f64; 3], r: [f64; 3]) -> f64 {
    let half = [r[0] + 0.5/h, r[1] + 0.5/h];
    let project = |v: [f64; 2]| c[0]*v[0] + c[1]*v[1];
    let support = |v: [f64; 2]| half[0]*v[0].abs() + half[1]*v[1].abs();
    let t = [-n[1], n[0]];
    let strip = (project(t).abs() - support(t)).max(-project(n) - support(n));
    let owner = (c[0].abs()-half[0]).max(c[1].abs()-half[1]).max(0.295-edge-c[2]-r[2]);
    let path = strip.max(c[2]-r[2]-0.295).max(-c[2]-r[2]);
    let pad = 1e-5*(2.0+w/h+c.map(f64::abs).iter().sum::<f64>()+r.iter().sum::<f64>());
    let u = ((owner.min(path)-pad)*h/4.0).clamp(0.0, 1.0);
    u*u*(3.0-2.0*u)
}

#[test]
fn coarse_bundle_refuses_off_pixel_single_ray_shadows_and_overhead_owners() {
    let optics = include_str!("shaders/lens_optics.wgsl");
    let gap = optics.split_once("fn lens_rear_bundle_gap(").unwrap().1.split_once("\n}").unwrap().0;
    assert!(gap.contains("abs(dot(r, t)) - dot(h, abs(t))") && gap.contains("return min(owner, path) - pad"));
    let proof = optics.split_once("fn lens_rear_bundle_clearance(").unwrap().1.split_once("\n}").unwrap().0;
    assert!(proof.contains("lens_panel(ctx.indices[slot], slot)") && proof.contains("lens_registered(p, slot)"));
    assert!(proof.contains("chat_foreground_start(); id < min(u.viewport.z, CHAT_CAPACITY)") && !proof.contains("overlap"));
    let chat = include_str!("shaders/chat_glass.wgsl");
    let (proof, nodes) = chat.split_once("let clear_bundle =").unwrap().1.split_once("for (var i = 0u; i < 2u; i++)").unwrap();
    assert!(proof.contains("LENS_QUALITY_COARSE && lens_rear_bundle_clearance"));
    assert!(nodes.contains("if (behind_composer)") && nodes.contains("chat_sample_hit(at, candidates)") &&
        nodes.contains("!lens_rear_in_domain(sample, size)") && nodes.contains("else if (!lens_rear_donor("));

    for (size, dpi) in [([1919.0, 1079.0], 1.25), ([1081.0, 1921.0], 2.0), ([3440.0, 1440.0], 1.0)] {
        let h = size[1];
        let edge = 2.0*dpi/h;
        for n in [[1.0_f64, 0.0], [0.0, -1.0], [-0.6, 0.8]] {
            let r = [1.5*dpi/h, 1.5*dpi/h, 0.1/h];
            let reach = |s: f64, plane: f64| {
                // End the scroller-clipped roll at 5% of its bevel. Both
                // probes and their enclosing chord stay on the finite wall.
                let d = 0.05*s;
                let x = 1.0-d;
                let y = (1.0-x.powi(4)).sqrt().sqrt();
                let v = (y/x).powi(3);
                (0.295-edge*(1.0-y)-plane)*(2.0*v/(1.0-v*v))-edge*d
            };
            let gauss = [0.211324865, 0.788675135];
            let z = 0.145;
            let far = reach(gauss[1], z);
            let wall = reach(1.0, 0.0);
            assert!(wall*n[0].abs() < 0.5*size[0]/h && wall*n[1].abs() < 0.5);
            // Independent finite ray/box oracle: clip at the top/bottom
            // of the slab and intersect with both of its XY spans.
            let blocked = |s, c: [f64; 3]| {
                let mut lo = reach(s, c[2]+r[2]);
                let mut hi = reach(s, c[2]-r[2]);
                for k in 0..2 {
                    if n[k] == 0.0 {
                        if c[k].abs() > r[k] { return false; }
                    } else {
                        let a = (c[k]-r[k])/n[k];
                        let b = (c[k]+r[k])/n[k];
                        lo = lo.max(a.min(b));
                        hi = hi.min(a.max(b));
                    }
                }
                lo <= hi
            };
            // A box on Minimal's fifth structural midpoint is missed by all
            // three clear-cell centroids. This layout MUST retain the fine grid.
            let at = reach(0.5*(0.352+0.5), z);
            let c = [at*n[0], at*n[1], z];
            let dark = |cuts: &[f64]| cuts.windows(2).filter(|p| blocked(0.5*(p[0]+p[1]), c)).count();
            assert!(dark(&receiver_grid(10, 0.0)) > 0);
            assert_eq!(dark(&receiver_grid(10, 1.0)), 0);
            assert_eq!(bundle_clearance(size, n, edge, c, r), 0.0);

            for frame in -16i32..=16 {
                let shift = f64::from(frame)*dpi/h;
                let c = [far*n[0]-shift*n[1], far*n[1]+shift*n[0], z];
                let hits = gauss.map(|s| blocked(s, c));
                let collapse = bundle_clearance(size, n, edge, c, r);
                if collapse > 0.0 { assert_eq!(hits, [false; 2]); }
                if frame == 0 { assert_eq!((collapse, hits), (0.0, [false, true])); }
                if frame.abs() == 16 { assert_eq!(collapse, 1.0); }
            }
            assert_eq!(bundle_clearance(size, n, edge, [0.0, 0.0, 0.45], r), 0.0);
            assert_eq!(bundle_clearance(size, n, edge, [far*n[0], far*n[1], 0.45], r), 1.0);
        }
    }
}

#[test]
fn coarse_clear_wall_groups_cut_receiver_work_and_follow_moving_radiance() {
    let shader = include_str!("shaders/lens_optics.wgsl");
    assert!(shader.contains("collapse = min(min(facet, monotone), lens_rear_bundle_clearance(ctx, section))"));
    assert!(shader.contains("let cells = select(reference_cells, 3u, collapse == 1.0)"));
    assert!(shader.contains("select(0.25 * f32(i), 1.0, i == cells)"));
    assert!(shader.contains("0.25 * f32(min(2u, (4u * i) / cells))"));
    assert!(shader.contains("half_width, 0.0, straight, t, masks, 0.0)"));
    // Polished straight/fixed diagonal and rough arc angular nodes all use
    // the same depth rule. The shrinking cells tend to zero *mass* before
    // the loop switches to the three surviving receiver intervals.
    for n in 10..=14 {
        let old = receiver_grid(n, 0.0);
        let new = receiver_grid(n, 1.0);
        let near = receiver_grid(n, 1.0-1e-7);
        assert_eq!(old.len()-1, n as usize);
        assert_eq!(new.as_slice(), &[0.0, 0.15625, 0.5, 1.0]);
        assert!(near.windows(2).all(|p| p[0] < p[1]));
        for (i, t) in near.iter().enumerate() {
            let group = if i == n as usize { 3 } else { (4*i/n as usize).min(2) };
            assert!((t-new[group]).abs() < 2e-7);
        }
    }
    let collapse = bundle_clearance([3440.0, 1440.0], [1.0, 0.0], 0.005, [0.1, -0.2, 0.15], [0.04; 3]);
    assert_eq!(collapse, 1.0);
    // Freeze the previous Coarse grid independently. Each surviving chord
    // emits its actual taps; each mip blend pays for BOTH source levels.
    let four = [0.0, 0.15625, 0.5, 0.84375, 1.0];
    for (wall, rough, counts, levels) in [(480.0, 0.0, [20, 8, 6], [10, 8]),
        (960.0, 0.07, [10, 4, 3], [4, 3]), (960.0, 0.18, [10, 4, 3], [4, 3])] {
        let coarse = |grid: &[f64]| wall_strip_grid(wall, rough, None, COARSE, grid);
        let rules = [wall_strip(wall, rough, None, MINIMAL), coarse(&four), coarse(&receiver_grid(10, collapse))];
        let merging = coarse(&receiver_grid(10, 1.0-1e-7));
        assert_eq!(rules.each_ref().map(Vec::len), counts);
        assert_eq!([1, 2].map(|i| wall_level_queries(&rules[i], COARSE)), levels);
        let mass = rules.each_ref().map(|v| v.iter().map(|l| l.mass).sum::<f64>());
        assert!(rules.iter().flatten().all(|l| l.mass > 0.0));
        assert!((mass[2]/mass[0]-1.0).abs() < 0.01 && (mass[2]/mass[1]-1.0).abs() < 0.001);
        eprintln!("rough={rough}: Minimal/old/new Coarse taps {counts:?}, old/new levels {levels:?}, positive mass {mass:?}");
        // Same 1px/frame sweep and white-wall normalization. Keep both
        // original gates vs Minimal; also exercise the sub-tile moving spot.
        for (sigma, vs_minimal, vs_four, motion_limit) in [(wall/5.0, 0.08, 0.04, 0.0004),
            (18.0, 0.20, 0.05, 0.0016), (10.0/3.0, 0.018, 0.0025, 0.00017)] {
            let mut peak = [0.0_f64; 3];
            let mut peak_frame = [0i32; 3];
            let (mut worst, mut motion, mut previous) = (0.0_f64, 0.0_f64, 0.0);
            for frame in -(wall as i32)..=wall as i32 {
                let x = f64::from(frame);
                let y = if sigma < 18.0 { 2.5*(x/10.0).sin() } else { 0.0 };
                let response = rules.each_ref().map(|v| wall_spot(v, sigma, x, y) / mass[0]);
                assert!((response[2]-response[0]).abs() < vs_minimal);
                assert!((wall_spot(&merging, sigma, x, y)/mass[0]-response[2]).abs() < 1e-5);
                let delta = response[2]-response[1];
                worst = worst.max(delta.abs());
                if frame == -(wall as i32) { assert!(response[2] < 0.001); }
                else { motion = motion.max((delta-previous).abs()); }
                previous = delta;
                for i in 0..3 {
                    if response[i] > peak[i] { peak[i] = response[i]; peak_frame[i] = frame; }
                }
            }
            eprintln!("sigma={sigma}: peaks {peak:?} at {peak_frame:?}; vs four: max {worst}, 1px motion {motion}");
            assert!(worst < vs_four && motion < motion_limit);
            assert!(peak[2] > 0.2*peak[0] && (peak[2]/peak[1]-1.0).abs() < 0.03);
            if sigma >= 18.0 { assert!(peak[2] > 0.01); }
            if sigma < 18.0 { assert!(peak_frame[2].abs_diff(peak_frame[1]) <= 1); }
        }
    }
}
