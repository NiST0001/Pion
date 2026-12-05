//! Structural R receiver regressions on the straight top and 45° cut of a chamfered
//! 3000. Logical pixel coordinates, no renderer or measured frame data.

use std::f64::consts::{FRAC_1_SQRT_2, SQRT_2};

const FULL: &str = include_str!(concat!(env!("OUT_DIR"), "/lens_full_uncached.wgsl"));
const EDGE: f64 = 8.0;

fn body(name: &str) -> &'static str {
    FULL.split_once(&format!("fn {name}(")).unwrap().1.split_once('{').unwrap().1.split_once("\n}").unwrap().0
}

// Cut only the common shading leaf. Naga's *transitive* global uses then tell us
// whether any lamp record/mask can affect which receiver is visited, including
// through a helper. A pixel-wide all-dark reject outside the footprint is fine.
fn assert_geometry_only_footprint() {
    assert!(FULL.contains("reflected = lens_lamp_footprint(xy, 1.0 / size.y, overlap, indices)"));
    assert!(body("lens_lamp_receiver").contains("lens_lamp_radiance(vec3f(xy,z),front.normal,ctx.optical,ctx.slot)*mass"));
    let wrapper: String = body("lens_lamp_radiance").split_whitespace().collect();
    assert_eq!(wrapper, "returnlens_lamp_band_radiance(pos,n,optical,slot,1.0,false);");
    // Preserve the band signature and both call sites, including clear_up;
    // only stub its shading body when measuring receiver dependencies.
    let leaf = format!("{{{}\n}}", body("lens_lamp_band_radiance"));
    let probe = FULL.replacen(leaf.as_str(), "{\n    return vec3f(pos.xy, 1.0);\n}", 1);
    assert_ne!(probe, FULL);
    let module = naga::front::wgsl::parse_str(&probe).unwrap();
    let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
        .validate(&module).unwrap();
    let (footprint, _) = module.functions.iter().find(|(_, f)| f.name.as_deref() == Some("lens_lamp_footprint")).unwrap();
    for (handle, global) in module.global_variables.iter() {
        if !info[footprint][handle].is_empty() {
            assert!(matches!(global.name.as_deref(), Some("primitives" | "materials" | "ui_style" | "joined" | "u")),
                "structural receiver grid depends on {:?}", global.name);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Tap { depth: f64, tangent: f64, mass: f64 }

fn shell_cuts() -> Vec<f64> {
    let table = FULL.split_once("const LENS_LAMP_CUTS = ").unwrap().1.split_once('(').unwrap().1.split_once(')').unwrap().0;
    let cuts: Vec<f64> = table.split(',').map(|s| s.trim().parse().unwrap()).collect();
    assert_eq!(cuts, [0.0, 0.025, 0.065, 0.13, 0.24, 0.45, 1.0]);
    cuts
}

fn reference_pitch(edge: f64, rough: f64, pixel: f64) -> f64 {
    (edge * (0.75*rough*rough).max(0.004)).max(pixel/24.0)
}

fn coarse_pitch(edge: f64, rough: f64, pixel: f64) -> f64 {
    let t = ((rough-0.10)/(0.18-0.10)).clamp(0.0, 1.0);
    reference_pitch(edge, rough, pixel) * (1.0 + 1.125*t*t*(3.0-2.0*t))
}

fn visit_cells(lo: f64, hi: f64, pitch: f64, mut visit: impl FnMut(f64, f64)) {
    let mut left = lo;
    for i in 1..=24 {
        let offset = f64::from(i)*pitch;
        let right = if i < 24 && offset < hi-lo { hi.min(lo+offset) } else { hi };
        if right > left { visit(0.5*(left+right), right-left); }
        if right == hi { break; }
        left = right;
    }
}

// lo..lo+pixel is inward depth; pixel=1/dpi. Start cells at the LOW shader Y
// (deep end of each clipped shell). Each Gauss row covers half a physical pixel.
fn taps(slot: u32, rough: f64, pixel: f64, lo: f64) -> Vec<Tap> {
    let cuts = shell_cuts();
    let mut nodes = Vec::new();
    for sign in [-1.0, 1.0] {
        let tangent = sign * pixel / 12.0_f64.sqrt();
        for (&a, b) in cuts.iter().zip(cuts.iter().copied().skip(1).chain([f64::INFINITY])) {
            let left = -(lo + pixel).min(EDGE*b);
            let end = -lo.max(EDGE*a);
            if left >= end { continue; }
            let pitch = if slot == 0 && b.is_finite() {
                coarse_pitch(EDGE, rough, pixel)
            } else { end-left };
            visit_cells(left, end, pitch, |mid, width| {
                nodes.push(Tap { depth: -mid, tangent, mass: 0.5*width/pixel });
            });
        }
    }
    nodes
}

// A unit square cut wholly out of a uniform disc (A) or capsule (B).
// Thus clip distance is the exact distance to this finite emitting patch.
// Four equal-area subrectangles integrate absolute GGX D. Unit incident
// intensity, no re-normalization of dark area or widened peaks.
#[derive(Clone, Copy)]
struct Patch { left: f64, bottom: f64 }

impl Patch {
    fn distance(self, tap: Tap) -> f64 {
        let dx = (self.left-tap.tangent).max(tap.tangent-self.left-1.0).max(0.0);
        let dy = (self.bottom+tap.depth).max(-tap.depth-self.bottom-1.0).max(0.0);
        dx.hypot(dy)
    }

    fn ggx(self, tap: Tap, rough: f64, strip: bool) -> f64 {
        // Only the two legacy (fixed roughness) shadow/support witnesses
        // report in units of their original isotropic peak.
        std::f64::consts::PI * rough.powi(4) *
            self.on_face(tap, Band::new(rough, 0.0), [EDGE, 40.0], strip, |x, y| (x, y))
    }

    fn on_face(self, tap: Tap, band: Band, [edge, plane]: [f64; 2], strip: bool,
        to_face: impl Fn(f64, f64) -> (f64, f64)) -> f64 {
        let q = (1.0-tap.depth/edge).clamp(0.0, 1.0);
        let v = (1.0-q.powi(4)).powf(0.25);
        let z = edge*(v-1.0); // L4 front height relative to its flat top
        let (ny, nz) = q.powi(3).atan2(v.powi(3)).sin_cos();
        let dz = plane-z;
        let mut sum = 0.0;
        for x in [self.left+0.25, self.left+0.75] {
            for y in [self.bottom+0.25, self.bottom+0.75] {
                let (along, outward) = to_face(x, y);
                let (dx, dy) = (along-tap.tangent, outward+tap.depth);
                // Finite segment hits the thin off-pixel strip on Z=1.
                let t = (1.0-z)/dz;
                if strip {
                    let blocked = (-0.34..-0.10).contains(&(tap.tangent+t*dx)) &&
                        (1.0..55.0).contains(&(-tap.depth+t*dy));
                    assert_eq!(blocked, tap.tangent < 0.0);
                    if blocked { continue; }
                }
                let hz = dz + dx.hypot(dy).hypot(dz);
                let len = dx.hypot(dy).hypot(hz);
                // Face-local X is along the cut, i.e. perp(radial) in XY.
                sum += 0.25 * band.d((ny*dy+nz*hz)/len, dx/len);
            }
        }
        tap.mass*sum
    }
}

fn support(distance: f64) -> f64 {
    let t = ((distance-224.0)/32.0).clamp(0.0, 1.0);
    (1.0-t).powi(2)*(1.0+2.0*t)
}

#[test]
fn dark_rail_box_crossing_preserves_receivers_and_persistent_lamp_ggx() {
    assert_geometry_only_footprint();
    let rough = 0.35;
    let a = Patch { left: -0.5, bottom: 199.5 };
    // Fallback branch: an additional registered pane sits well off pixel,
    // behind the source in XY but above the roll in Z. No ray here hits it;
    // the geometry certificate must still decline. Isolated facets (and the
    // same inert B on their filtered grid) are exercised in the bright sweep.
    let clearance = body("lens_lamp_facet_clear");
    assert!(!clearance.contains(".xy") && clearance.contains("floor_z > p.a.z + p.b.z"));
    let rule = taps(0, rough, 1.0, 0.0);
    let observe = |nodes: &[Tap], lamps: &[Patch]| {
        nodes.iter().map(|&p| {
            let sum: f64 = lamps.iter().map(|light| support(light.distance(p))*light.ggx(p, rough, false)).sum();
            (p, sum)
        }).collect::<Vec<_>>()
    };
    assert!(rule.iter().all(|&p| support(a.distance(p)) == 1.0));
    // Pixel center (0,-.5); B's AABB minimum relative to it is
    // (200,256.5±eps). Panel extends past x=201: B qualified as an overhead
    // rail whenever its box passed. Even the nearest pixel corner is >256 away.
    let mut previous: Option<(Vec<(Tap, f64)>, f64)> = None;
    for (i, side) in [1.0, -1.0, 1.0, -1.0].into_iter().enumerate() {
        let b = Patch { left: 200.0, bottom: 256.0+side/256.0 };
        let candidate = b.left <= 256.5 && b.bottom+0.5 <= 256.5;
        assert_eq!(candidate, side < 0.0);
        assert!(199.5_f64.hypot(b.bottom) > 256.0);
        assert!(rule.iter().all(|&p| support(b.distance(p)) == 0.0));
        let table = [a, b];
        let candidates = &table[..1+usize::from(candidate)];
        let current = observe(&rule, candidates);
        let sum: f64 = current.iter().map(|(_, value)| value).sum();
        assert!(sum > 0.006 && sum < 0.008);

        // Negative control: isolated Coarse, unit scale. Outside: first=3
        // merges all three clipped shells. Inside: first=1, non-rail A keeps
        // their midpoints (even when rail-only strata are added for B).
        let compact = [-1.0, 1.0].map(|s| Tap { depth: 0.5, tangent: s/12.0_f64.sqrt(), mass: 0.5 });
        let legacy: f64 = observe(if candidate { &rule } else { &compact }, candidates).iter().map(|(_, v)| v).sum();
        if let Some((prev, old)) = previous {
            assert_eq!(current, prev); // all positions, weights and A's contributions, both directions
            assert!((legacy-old).abs() > 0.002);
            if i == 1 {
                eprintln!("two-lamp CPU witness, normalized receiver sum: old {old:.8} -> {legacy:.8}; fixed {sum:.8} on both sides");
            }
        }
        previous = Some((current, legacy));
    }
}

#[test]
fn clipped_shell_lamp_fades_through_support_and_keeps_thin_shadow() {
    // The off-pixel strip on Z=1 is above even the flat top (Z=0).
    // This entire fixture must use the unchanged receiver + visibility rule.
    let gate = body("lens_lamp_facet_clear");
    for required in ["let count = min(u.counts.x, arrayLength(&primitives));", "other < 4u",
        "other == slot || indices[other] >= count", "let p = lens_panel(indices[other], other);",
        "floor_z > p.a.z + p.b.z && floor_z - p.a.z > p.b.z", "!below && lens_registered(p, other)",
        "var i = chat_foreground_start(); i < min(u.viewport.z, CHAT_CAPACITY)",
        "if (!(floor_z > pane.center.z + pane.half.z))"] {
        assert!(gate.contains(required), "missing clearance term: {required}");
    }
    assert!(!gate.contains("overlap") && !gate.contains(".xy"));
    let main = body("lens_main");
    assert!(main.contains("let lens_input = lens_source.base;") &&
        main.contains("let indices = vec4u(lens_input.x, ui_material.indices.x, ui_style.indices.xy);"));
    assert!(body("lens_blocked").contains("let indices = vec4u(lens_source.base.x, ui_material.indices.x, ui_style.indices.xy);"));
    assert!(body("lens_panel").contains("joined.engaged && slot == 3u") && body("lens_panel").contains("p.a.z = joined.bar_seat;"));
    assert!(body("chat_segment_hits").contains("min(a.z, b.z) > pane.center.z + pane.half.z"));
    let dispatch = body("lens_lamp_shape_pixel");
    assert!(dispatch.find("if (r.w != 0.0)").unwrap() < dispatch.find("return lens_lamp_clipped_pixel").unwrap());
    let cells = body("lens_lamp_interval");
    for term in ["for (var i = 1u; i < 8u; i++)", "edge * LENS_LAMP_CUTS[i]",
        "max(edge * max(0.004, 0.75 * ctx.optical.y * ctx.optical.y), (ctx.inv_height / scale.x) / 24.0)",
        "select(width, roll_pitch, ctx.slot == 0u && i < 7u)", "f32(cell) * pitch",
        "cell <= 24u && left < hi", "select(hi, min(hi, lo + offset), cell < 24u && offset < width)",
        "0.5 * (left + right)", "(right - left) * tangent_mass"] {
        assert!(cells.contains(term), "missing receiver rule: {term}");
    }
    let compact: String = cells.lines().filter_map(|l| l.split("//").next()).flat_map(str::split_whitespace).collect();
    assert!(compact.contains("if(LENS_REFLECTION_QUALITY==LENS_QUALITY_COARSE){roll_pitch*=1.0+1.125*smoothstep(0.10,0.18,ctx.optical.y);}"));
    let octagon = body("lens_lamp_clipped_pixel");
    assert!(octagon.contains("node < 2u") && octagon.contains("sign * (hi - lo) * 0.28867513") &&
        octagon.contains("0.5 * (hi - lo) * unit") && octagon.contains("lens_lamp_interval(ctx, axis, t, span, weight)"));
    let sum = body("lens_light_sum");
    assert!(body("lens_lamp_band_radiance").contains("lens_light_sum(") && sum.contains("ui_regular_support(light,origin.xy)") &&
        sum.contains("support*lens_lamp_gain(origin,n,point,slot,lobe,coverage)"));
    assert!(body("lens_lamp_gain").contains("lens_lamp_blocked(origin,end,slot,lobe.clear_up)"));
    assert!(body("ui_regular_support").contains("ui_support_window(max(clip_distance,ui_light_distance(light,receiver_xy)),light.shape.w)"));
    let window = body("ui_support_window");
    assert!(window.contains("224.0*inv_height") && window.contains("256.0*inv_height") && window.contains("1.0-smoothstep(inner,outer,distance)"));

    for dpi in [1.0, 1.25] {
        let pixel = 1.0/dpi;
        let rough = 0.1;
        let lo = -0.25*pixel; // 1/4 of the pixel lies outside the glass
        let nodes = taps(0, rough, pixel, lo);
        let mass = |ns: &[Tap]| ns.iter().map(|p| p.mass).sum::<f64>();
        assert!((mass(&nodes)-0.75).abs() < 1e-14);
        assert!(nodes.iter().all(|p| p.mass > 0.0 && p.depth > 0.0 && p.depth < lo+pixel));
        // First 0.2px shell: .06+.06+.06+.02 measured from its deep side.
        let first: Vec<_> = nodes.iter().filter(|p| p.tangent < 0.0 && p.depth < 0.2).collect();
        assert_eq!(first.len(), 4);
        for (p, width) in first.iter().zip([0.06, 0.06, 0.06, 0.02]) {
            assert!((2.0*pixel*p.mass-width).abs() < 1e-14);
        }
        for slot in 1..4 {
            let other = taps(slot, rough, pixel, lo);
            assert_eq!(other.len(), 6); // three clipped shells per tangent, no pitch subdivision
            assert!((mass(&other)-0.75).abs() < 1e-14);
        }
        // At zero roughness the physical pixel/24 floor wins at both DPIs.
        // The flat interior beyond the final bevel contour still gets one midpoint per row.
        let flats = taps(0, 0.0, pixel, EDGE-0.25*pixel);
        assert!((2.0*flats[0].mass-1.0/24.0).abs() < 1e-14);
        let flat: Vec<_> = flats.iter().filter(|p| p.depth > EDGE).collect();
        assert_eq!(flat.len(), 2);
        assert!(flat.iter().all(|p| (p.mass-0.375).abs() < 1e-14));
        let nearest = nodes.iter().map(|p| p.depth).fold(f64::INFINITY, f64::min);
        let response = |distance, strip, windowed| {
            let a = Patch { left: -0.5, bottom: distance-nearest };
            nodes.iter().map(|&p| a.ggx(p, rough, strip) * if windowed { support(a.distance(p)) } else { 1.0 }).sum::<f64>()
        };
        let mut prev = response(223.0, false, true);
        for i in 0..=136 {
            let d = 223.0+f64::from(i)/4.0;
            let clear = response(d, false, true);
            let plateau = response(d, false, false); // same directions, unit support
            assert!(plateau > 0.0 && (clear-prev).abs() < 0.02*plateau);
            assert!((response(d, true, true)-0.5*clear).abs() < 1e-14*plateau);
            if d == 223.0 { assert_eq!(clear, plateau); }
            if d == 240.0 { assert!((0.46..=0.5).contains(&(clear/plateau))); }
            if d >= 256.0 { assert_eq!(clear, 0.0); } else { assert!(clear > 0.0); }
            prev = clear;
        }
        // Only the outermost pair remains inside support. Halving its residual
        // distance quarters its return (zero slope at the cutoff).
        let tail = |gap| response(256.0-gap, true, true);
        assert!((0.24..0.26).contains(&(tail(1.0/256.0)/tail(1.0/128.0))));
    }
}

// At the midpoint of the 20px cut the controlling contour is exactly x+y=s:
// d=(s-x-y)/sqrt(2), with the pixel [0,pixel]² still in SCREEN axes. Each
// inset line crosses the two pixel sides at known Y; between events its chord
// width is affine. Mirroring the corner reverses the shader's low-X anchor.
fn diagonal_taps(cuts: &[f64], edge: f64, pixel: f64, s: f64, sign: f64, pitch: f64) -> Vec<Tap> {
    let lines: Vec<_> = cuts.iter().map(|cut| s-SQRT_2*edge*cut).collect();
    let mut events = vec![0.0, pixel];
    for &line in &lines {
        events.extend([line, line-pixel].into_iter().filter(|&y| 0.0 < y && y < pixel));
    }
    events.sort_by(f64::total_cmp);
    events.dedup();
    let mut nodes = Vec::new();
    for band in events.windows(2) {
        let dy = band[1]-band[0];
        for row in [-1.0, 1.0] {
            let y = 0.5*(band[0]+band[1]) + row*dy/12.0_f64.sqrt();
            for (i, &outer) in lines.iter().enumerate() {
                let inner = lines.get(i+1);
                let lo = inner.map_or(0.0, |c| (c-y).max(0.0));
                let hi = pixel.min(outer-y);
                if hi <= lo { continue; }
                let step = if inner.is_some() { pitch } else { hi-lo };
                let (a, b) = if sign > 0.0 { (lo, hi) } else { (-hi, -lo) };
                visit_cells(a, b, step, |mid, width| {
                    let x = sign*mid;
                    nodes.push(Tap { depth: (s-x-y)*FRAC_1_SQRT_2, tangent: (x-y)*FRAC_1_SQRT_2,
                        mass: 0.5*width*dy/(pixel*pixel) });
                });
            }
        }
    }
    nodes
}

include!("filtered_facet_tests.rs");
