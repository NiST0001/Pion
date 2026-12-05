//! Finite-source mass/work and linear reflected radiance at synthetic fixed receivers.
use std::f64::consts::PI;

const AREA: &str = include_str!("shaders/lens_area.wgsl");
const LIGHTS: &str = include_str!("shaders/lens_lights.wgsl");
type Tap = (f64, f64);

fn taps(name: &str) -> Vec<Tap> {
    let table = AREA.split_once(name).unwrap().1.split_once(';').unwrap().0;
    table.split("vec2f(").skip(1).map(|pair| {
        let (x, w) = pair.split_once(')').unwrap().0.split_once(',').unwrap();
        (x.parse().unwrap(), w.parse().unwrap())
    }).collect()
}

fn full_ellipse_taps() -> Vec<Tap> {
    (0..12).map(|i| {
        let theta = PI * (f64::from(i)+0.5)/12.0;
        (0.5-0.5*theta.cos(), PI/48.0*theta.sin())
    }).collect()
}

// Horizontal chord of the 45-degree card corner from (0,0) to (end,end).
// Its diagonal side and circular cap meet at y = endpoint ± r/sqrt(2).
fn corner_row(y: f64, end: f64, r: f64) -> (f64, f64) {
    let side = r * std::f64::consts::FRAC_1_SQRT_2;
    let boundary = |sign: f64| {
        let along = y+sign*side;
        if (0.0..=end).contains(&along) { return y+sign*2.0*side; }
        let center = along.clamp(0.0,end);
        center+sign*(r*r-(y-center).powi(2)).max(0.0).sqrt()
    };
    (boundary(-1.0), boundary(1.0))
}

// In these fixtures the contracted axis is Y. X retains an analytic GGX chord.
struct BandLobe { x: f64, y: f64, a: f64, sy: f64, h: f64 }

impl BandLobe {
    fn flux(&self, lo: f64, hi: f64, rule: &[Tap], mut row: impl FnMut(f64) -> (f64, f64, f64)) -> f64 {
        let Self { x, y, a, sy, h } = *self;
        let t0 = (lo-y).atan2(h);
        let dt = (hi-y).atan2(h)-t0;
        rule.iter().map(|&(u,w)| {
            let dy = h*(t0+u*dt).tan();
            let scan_y = y+dy;
            assert!(scan_y >= lo && scan_y <= hi);
            let (left, right, emission) = row(scan_y);
            if left >= right { return 0.0; }
            let row_h = a.hypot(sy*dy);
            let primitive = |edge: f64| {
                let t = (edge-x)/row_h;
                t.atan()+t/(1.0+t*t)
            };
            let chord = (primitive(right)-primitive(left))/PI;
            w*dt*(sy*a*a/h)*(h*h+dy*dy)/row_h.powi(3)*chord*emission
        }).sum()
    }
}

#[test]
fn finite_lamp_band_budgets_and_flux_on_moving_corners_and_clipped_status() {
    // Read actual WGSL weights; both clip paths enter the same graded worker.
    assert!(LIGHTS.contains("source_slot,quality)") && LIGHTS.contains("src,quality)"));
    assert!(LIGHTS.contains("select(LENS_REFLECTION_QUALITY,LENS_QUALITY_MINIMAL,LENS_REFLECTION_QUALITY == LENS_QUALITY_COARSE)"));
    for (count, table) in [("select(select(12u,6u,reduced),2u,performance)", "LENS_AREA_GL6[i]"),
                           ("select(select(6u,3u,reduced),2u,performance)", "LENS_AREA_GL3[i]")] {
        let worker = AREA.split_once(count).unwrap().1.split_once("\n}").unwrap().0;
        assert!(worker.contains("let tap_count = select(regular_count,1u,minimal)"));
        assert!(worker.contains("i < tap_count") && worker.contains(table));
        assert!(worker.contains("if (minimal) { tap = LENS_AREA_GL1; }"));
        assert!(worker.contains("if (performance) { tap = LENS_AREA_GL2[i]; }"));
    }
    let gl1 = taps("const LENS_AREA_GL1");
    let gl2 = taps("const LENS_AREA_GL2");
    let gl3 = taps("const LENS_AREA_GL3");
    let gl6 = taps("const LENS_AREA_GL6");
    assert_eq!([gl1.len(), gl2.len(), gl3.len(), gl6.len()], [1, 2, 3, 6]);
    for rule in [&gl1, &gl2, &gl3, &gl6] {
        assert!(rule.iter().all(|&(x,w)| x > 0.0 && x < 1.0 && w > 0.0));
        for degree in 0..2 * rule.len() as i32 {
            let sum: f64 = rule.iter().map(|&(x, w)| w*x.powi(degree)).sum();
            assert!((sum - 0.5/f64::from(degree+1)).abs() < 1e-8);
        }
    }
    let full6 = taps("const LENS_GRADED_TAPS");
    let full12 = full_ellipse_taps();
    let dense: Vec<_> = (0..512).map(|i| ((f64::from(i)+0.5)/512.0, 0.5/512.0)).collect();

    // Native pixels: axial slices of the 1.8 px stroke at both chamfer
    // lengths, a diagonal card with just 1/64 px removed, and a dyed rail.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Source { Composer, CapSliver, Card45, Graded }
    use Source::*;
    let r = 0.9;
    for (source, span, lo, hi, bands) in [
        (Composer, 20.0*2f64.sqrt(), -r, 20.0*2f64.sqrt()+r, 66),
        (CapSliver, 9.0*2f64.sqrt(), -r, -r+1.0/64.0, 18),
        (Card45, 9.0, -r+1.0/64.0, 9.0+r, 134),
        (Graded, 16.0, 4.0, 11.5, 30),
    ] {
        let (full, balanced) = if source == Graded { (&full6, &gl3) } else { (&full12, &gl6) };
        let (a, sy) = (1.1_f64, 0.63);
        let mut work = [0_usize; 4];
        let mut worst_minimal = 0.0_f64;
        for k in 0..=16 {
            let spot = lo-0.7 + (hi-lo+1.4)*f64::from(k)/16.0;
            let contact = spot.clamp(lo,hi);
            let h = a.hypot(sy*(contact-spot))/sy;
            let mut cuts = vec![lo, hi, contact, 0.0_f64.clamp(lo,hi), span.clamp(lo,hi)];
            let spot_x = if source == Card45 {
                let side = r * std::f64::consts::FRAC_1_SQRT_2;
                cuts.extend([-side, side, span-side, span+side]);
                spot.clamp(0.0,span)
            } else { 0.0 };
            cuts.sort_by(f64::total_cmp);
            let lobe = BandLobe { x: spot_x, y: spot, a, sy, h };
            let row = |y: f64| {
                let (left, right) = if source == Card45 { corner_row(y,span,r) } else {
                    let cap = y-y.clamp(0.0,span);
                    let width = ((r-cap)*(r+cap)).sqrt();
                    (-width,width)
                };
                let t = (1.0-y/span).clamp(0.0,1.0);
                let emission = if source == Graded { 0.15+0.85*t*t*(3.0-2.0*t) } else { 1.0 };
                (left, right, emission)
            };
            let mut value = [0.0; 5];
            for band in cuts.windows(2).filter(|b| b[0] < b[1]) {
                for (j, rule) in [full, balanced, &gl2, &gl1, &dense].into_iter().enumerate() {
                    value[j] += lobe.flux(band[0],band[1],rule,|y| {
                        if j < work.len() { work[j] += 1; }
                        row(y)
                    });
                }
            }
            for (flux, tolerance) in value[..4].iter().zip([0.04, 0.04, 0.08, 0.16]) {
                assert!(*flux > 0.0 && *flux <= 1.0 && (flux/value[4]-1.0).abs() < tolerance,
                        "{source:?} @ {spot}: {value:?}");
            }
            worst_minimal = worst_minimal.max((value[3]/value[4]-1.0).abs());
        }
        assert_eq!(work, [full.len()*bands, balanced.len()*bands, 2*bands, bands], "{source:?}");
        eprintln!("{source:?}: {work:?} Full/Balanced/Performance/Minimal nodes across 17 receivers; max Minimal relative error {worst_minimal:.4}");
    }
}

// One positive marginal times the conditional mass of one retained chord.
// Use f32 for the new slab rule; the comparison below uses independent dense
// angular integration on the actual geometry. Metric axis Y in these fixtures.
fn coarse_row(lobe: &BandLobe, limits: [f64; 2], distance: f64, area: f64,
              mut row: impl FnMut(f64) -> (f64, f64, f64)) -> f64 {
    let [lo, hi] = limits.map(|v| v as f32);
    if lo >= hi { return 0.0; }
    let (x, y, a, sy) = (lobe.x as f32, lobe.y as f32, lobe.a as f32, lobe.sy as f32);
    let [z0, z1] = [lo, hi].map(|v| sy*(v-y));
    let (h0, h1) = (a.hypot(z0), a.hypot(z1));
    let slab = 0.25*(sy*(hi-lo)/(h0+h1))*((a/h0+a/h1).powi(2)+(z1/h1-z0/h0).powi(2));
    let scan = lo+(hi-lo)*(h0/(h0+h1));
    let (left, right, emission) = row(f64::from(scan));
    if left >= right { return 0.0; }
    let rh = a.hypot(sy*(scan-y));
    let primitive = |edge: f64| {
        let t = (edge-f64::from(x))/f64::from(rh);
        t.atan()+t/(1.0+t*t)
    };
    let inv = 1.0/(a*a+(sy*distance as f32).powi(2));
    let bound = (sy*area as f32*inv)*(a*a*inv)/std::f32::consts::PI;
    (f64::from(slab)*(primitive(right)-primitive(left))/PI).clamp(0.0,f64::from(bound.min(1.0)))*emission
}

#[test]
fn coarse_chord_budget_and_flux_on_rectangularly_scrolled_oneiron_corners() {
    let proxy = LIGHTS.split_once("fn lens_coarse_mass(").unwrap().1.split_once("\n}").unwrap().0;
    assert!(AREA.contains("const LENS_QUALITY_COARSE: u32 = 4u;"));
    assert!(LIGHTS.contains("if (lens_coarse_capsule(light)) { return lens_coarse_capsule_mass("));
    assert!(LIGHTS.contains("else if (!coarse) {") && proxy.contains("lens_coarse_slab(lo,hi,d.y,a,sy)"));
    assert!(LIGHTS.contains("0.25*(sy*(hi-lo)/(h.x+h.y))*dot(v,v)"));
    assert_eq!(proxy.matches("lens_coarse_chord(").count(), 1);
    assert!(!proxy.contains("for (") && !proxy.contains("lens_capsule_cuts"));
    let gl1 = taps("const LENS_AREA_GL1");
    let dense: Vec<_> = (0..128).map(|i| ((f64::from(i)+0.5)/128.0,0.5/128.0)).collect();
    let r = 0.9;
    for end in [9.0, 20.0] { // Diagonal XY components, *not* axial lengths.
        let top = end+r;
        for (case, x0, y0, y1, bands) in [
            ("uncut", -r, -r, top, 8), ("scrolled", -r, 0.61*end, top, 5),
            ("tiny trim", -r, -r+1.0/128.0, top, 8),
            ("two faces", 0.58*end, 0.4*end, end+0.25, 6),
            ("only cap", -r, top-1.0/64.0, top, 2),
        ] {
            // The 45° shape is symmetric under XY exchange. At the original
            // AABB faces the vertical chords degenerate to the tangent points.
            let face = if x0 == -r { (0.0,0.0) } else { corner_row(x0,end,r) };
            let lo = if x0 > 0.0 { y0.max(face.0) } else { y0 };
            let area = (PI*r*r+2.0*r*end*2f64.sqrt()).min((top-x0)*(y1-y0));
            let row = |y| {
                let (left,right) = corner_row(y,end,r);
                (left.max(x0),right.min(top),1.0)
            };
            let s = r*std::f64::consts::FRAC_1_SQRT_2;
            let mut counts = [0_usize; 2];
            let mut previous: Option<(f64,f64)> = None;
            for k in -4..=4 {
                let y = lo+0.49*(y1-lo)+f64::from(k)*(y1-lo).min(1.0)/128.0;
                let (left,right,_) = row(y);
                let x = 0.5*(left+right); // Real retained contact, including on the tiny cap.
                let lobe = BandLobe { x, y, a: 1.1, sy: 0.75, h: 1.1/0.75 };
                let mut cuts = [y0,y1,-s,s,end-s,end+s,face.0,face.1,end,y];
                cuts.sort_by(f64::total_cmp);
                let (mut minimal, mut reference) = (0.0,0.0);
                for b in cuts.windows(2).filter(|b| y0 <= b[0] && b[0] < b[1] && b[1] <= y1) {
                    minimal += lobe.flux(b[0],b[1],&gl1,|v| { counts[0] += 1; row(v) });
                    reference += lobe.flux(b[0],b[1],&dense,row);
                }
                let coarse = coarse_row(&lobe,[lo,y1],0.0,area,|v| { counts[1] += 1; row(v) });
                assert!(minimal > 0.0 && coarse > 0.0 && coarse <= 1.0);
                assert!((0.5..2.0).contains(&(coarse/reference)), "{end} {case}: {coarse} vs {reference}");
                if let Some((last,truth)) = previous {
                    assert!(((coarse-last)-(reference-truth)).abs() < 0.02);
                }
                previous = Some((coarse,reference));
            }
            assert_eq!(counts,[9*bands,9],"{end} {case}");
            eprintln!("{end}px chamfer {case}: {counts:?} Minimal/Coarse rows at 9 moving receivers");
        }
    }
}

#[test]
fn coarse_chord_narrow_core_cropped_power_and_high_radiance_tail() {
    let (end,r) = (9.0,0.9);
    let hi = end+r;
    let row = |y| { let (lo,hi) = corner_row(y,end,r); (lo,hi,1.0) };
    let mut lobe = BandLobe { x: 4.5, y: 4.5, a: 1e-5, sy: 0.7, h: 0.0 };
    let area = PI*r*r+2.0*r*end*2f64.sqrt();
    assert!(coarse_row(&lobe,[-r,hi],0.0,area,row) > 0.99);
    lobe.x = end;
    lobe.y = hi;
    lobe.a = 0.8;
    let mut previous = 1.0;
    for n in 1..=10 { // Sweep the crop through the cap down to < 1/1000 px.
        let height = r/2f64.powi(n);
        let mass = coarse_row(&lobe,[hi-height,hi],0.0,area.min(height*(end+2.0*r)),row);
        assert!(0.0 < mass && mass < previous);
        previous = mass;
    }
    lobe.y += 80.0;
    let tail = 1e4*coarse_row(&lobe,[-r,hi],80.0,area,row);
    assert!(tail > 0.0 && tail < 0.01, "high-radiance tail: {tail}");
}

#[test]
fn r_visibility_checks_share_only_the_receiver_local_upward_proof() {
    let body = |name: &str| LIGHTS.split_once(&format!("fn {name}(")).unwrap().1.split_once('\n').unwrap().1.split_once("\n}").unwrap().0;
    let blocked: String = body("lens_lamp_blocked").lines().filter(|l| !l.trim_start().starts_with("//"))
        .flat_map(str::split_whitespace).collect();
    assert_eq!(blocked, "if(LENS_REFLECTION_QUALITY==LENS_QUALITY_COARSE&&clear_up&&end.z>origin.z){returnfalse;}returnlens_blocked(origin,end,slot);");
    for name in ["lens_lamp_gain", "lens_light_clipped", "lens_light_film"] {
        let ray = body(name);
        assert!(ray.contains("let end = vec3f(point,lobe.plane_z);") &&
            ray.contains("lens_lamp_blocked(origin,end,slot,lobe.clear_up)"));
    }
    assert_eq!(LIGHTS.matches("lobe.clear_up =").count(), 1);
    assert!(body("lens_lamp_band_radiance").contains("lobe.clear_up = clear_up;"));
    let sum = body("lens_light_sum");
    assert!(sum.contains("var lobe = shared_lobe;") && sum.contains("lobe.plane_z = plane_z;") &&
        sum.contains("if (!(gap > 0.0)) { continue; }"));
    assert_eq!(LIGHTS.matches("lens_blocked(origin,end,slot)").count(), 1);
}

#[test]
fn coarse_flat_lobe_matches_general_projection_and_mounted_plane() {
    let body = LIGHTS.split_once("fn lens_lamp_lobe(").unwrap().1.split_once("\n}").unwrap().0;
    let (mirror, rough) = body.split_once("if (LENS_REFLECTION_QUALITY == LENS_QUALITY_COARSE && alpha > 0.0 && dz > 0.0 && all(n == vec3f(0.0,0.0,1.0)))").unwrap();
    assert!(mirror.contains("LensLampLobe(pos.xy,0.0,0.0,vec2f(1.0,0.0),1.0,alpha,1.0,1.0,plane_z,1.0,false)"));
    assert!(mirror.contains("if (alpha == 0.0)") && mirror.contains("let r = reflect(-LENS_VIEW,n)"));
    assert!(mirror.contains("if (r.z <= 0.0)") && mirror.contains("lobe.spot += (dz/r.z)*r.xy;\n        return lobe;"));
    let (flat, general) = rough.split_once("} else {").unwrap();
    assert!(!flat.contains("u.viewport") && !flat.contains("length("));
    assert!(flat.contains("let jb = 1.0/(dz+dz);") && flat.contains("lobe.jacobian = jb*jb;") && flat.contains("lobe.width = alpha/jb;"));
    assert!(general.contains("let tilt = length(n.xy);") && general.contains("length(vec2f(u.viewport.xy))"));
    let blend = "lobe.rough_mix = smoothstep(0.25*aperture,aperture,lobe.width);";
    assert!(general.ends_with(&format!("{blend}\n    return lobe;")));
    assert!(LIGHTS.contains("lobe.width *= ratio;\n            lobe.jacobian /= ratio*ratio;\n            lobe.rough_mix = smoothstep(0.25*aperture,aperture,lobe.width/lobe.cross_ratio);"));

    let len = |a: f32, b: f32| (a*a+b*b).sqrt();
    let smooth = |lo: f32, hi: f32, x: f32| {
        let t = ((x-lo)/(hi-lo)).clamp(0.0,1.0);
        t*t*(3.0-2.0*t)
    };
    // A YZ slice of the original affine projection, evaluated in f32 before
    // substituting a normal: [+Y spot displacement, width, jacobian, k, stretch].
    let reference = |dz: f32, ny: f32, alpha: f32, [vx,vy]: [f32; 2]| {
        let nz = (1.0-ny*ny).sqrt();
        if alpha == 0.0 {
            let rz = 2.0*nz*nz-1.0;
            let shift = if rz > 0.0 { (dz/rz)*(2.0*nz*ny) } else { 1.0e30 };
            return [shift,0.0,1.0,1.0,1.0];
        }
        let tilt = len(0.0,ny);
        let k = len(nz,alpha*tilt);
        let m = (1.0-alpha*alpha)*tilt*nz/k;
        let pixel = 1.0/vy.max(1.0);
        let reach = len(vx,vy)*pixel+256.0*pixel;
        let s = (m/k).min(reach/(len(reach,dz)+dz));
        let qa = (2.0*dz*s)/(1.0-s*s);
        let distance = len(qa,dz);
        let jb = 1.0/(distance+dz);
        let ja = (dz/distance)*jb;
        let stretch = k*ja/jb;
        let t = smooth(0.96,0.99,stretch);
        [(qa+(m-k*s)/(k*ja))*ny.signum(),alpha/(k*jb),jb*jb,k,stretch*(1.0-t)+t]
    };
    for viewport in [[1920.0,1080.0], [375.0,812.0], [3440.0,1440.0]] {
        let aperture = 0.56418958_f32*(1.0/viewport[1]);
        let mix = |width| smooth(0.25*aperture,aperture,width);
        for (z, mount) in [(0.08,0.395), (0.295,0.395), (0.475,0.485)] {
            let shared = 0.495_f32-z;
            let shared_jb = 1.0/(shared+shared);
            for gap in [shared,mount-z] {
                let jb = 1.0/(gap+gap);
                assert_eq!(reference(gap,0.0,0.0,viewport), [0.0,0.0,1.0,1.0,1.0]);
                // Sample both sides of both smoothstep knees as well as regular materials.
                for alpha in [0.1_f32.powi(2), 0.35_f32.powi(2), 0.249*aperture*jb, 0.25*aperture*jb,
                              0.251*aperture*jb, 0.625*aperture*jb, 0.999*aperture*jb, aperture*jb, 1.001*aperture*jb] {
                    let width = alpha/jb;
                    let jac = jb*jb;
                    let direct = reference(gap,0.0,alpha,viewport);
                    assert_eq!(direct, [0.0,width,jac,1.0,1.0]);
                    // Actual mount uses a scaled shared lobe. Compare with an independent
                    // projection directly onto that plane, allowing the extra f32 rounding.
                    let ratio = gap/shared;
                    let w = (alpha/shared_jb)*ratio;
                    let j = (shared_jb*shared_jb)/(ratio*ratio);
                    let [_,ref_w,ref_j,..] = direct;
                    assert!((w-ref_w).abs() <= 4.0*f32::EPSILON*ref_w);
                    assert!((j-ref_j).abs() <= 4.0*f32::EPSILON*ref_j);
                    assert!((mix(w)-mix(ref_w)).abs() <= 4.0*f32::EPSILON);
                }
                // This normal's Z still rounds to exactly one; testing Z alone loses its offset.
                let ny = -1.0_f32/8192.0;
                assert_eq!((1.0-ny*ny).sqrt(),1.0);
                assert!(reference(gap,ny,0.01,viewport)[0] < 0.0);
                assert_eq!(reference(gap,ny,0.0,viewport)[0],gap*(2.0*ny));
            }
        }
    }
}

#[test]
fn flat_moving_corner_shares_projection_through_the_support_fade() {
    let gate = "LENS_REFLECTION_QUALITY == LENS_QUALITY_COARSE && light.shape.x == 2.0 && all(spot == origin.xy)";
    let flat = LIGHTS.split_once(gate).unwrap().1.split_once("} else {").unwrap().0;
    assert!(flat.contains("shape = lens_regular_area(light,spot)"));
    assert!(flat.contains("max(light.params.xy-origin.xy,origin.xy-light.params.zw)"));
    assert!(flat.contains("ui_support_window(max(clip_distance,shape.r-shape.outer),light.shape.w)"));

    // Nine translations, one fixed 8x8 receiver tile inside the 224..256 px fade.
    // Each receiver is beyond the moving 45° segment's end. Thus the true
    // capsule distance here is also known independently of the axis projection.
    let mut winners = [0; 2];
    for frame in -4..=4 {
        let dy = frame as f32 * 0.25;
        let end_y = -161.0 + dy;
        let r = 0.9_f32;
        let top = (end_y+r).min(-161.0+r); // first trim at frame zero
        for j in 0..8 {
            for i in 0..8 {
                let (x,y) = (i as f32+0.5,j as f32+0.5);
                let (qx,qy) = (x+170.0,y-(-170.0+dy));
                let along = ((qx+qy)*0.5).clamp(0.0,9.0); // ui_segment_offset axis=(1,1)
                let radial = (qx-along).hypot(qy-along);
                let gap = (x-(-161.0+r)).hypot(y-top);
                let distance = gap.max(radial-r);
                assert_eq!(distance,gap.max((x+161.0).hypot(y-end_y)-r));
                assert!(distance > 224.0 && distance < 256.0);
                winners[usize::from(gap > radial-r)] += 1;
            }
        }
    }
    assert!(winners.iter().all(|&n| n > 0)); // both the crop box and the physical cap matter
}

#[test]
fn moving_clipped_annulus_preserves_corner_sliver_and_dark_hole() {
    // Neither the projected peak nor its contact splits the interior: the
    // essential cut is the inner circle crossing the right crop face.
    assert!(AREA.contains("lens_clip_chord(vec2f(0.0),r,bounds[2u*side])"));
    assert!(AREA.contains("row = lens_clip_intervals(edge,radii,y,bounds.xz);"));
    assert!(LIGHTS.contains("return LENS_REFLECTION_QUALITY == LENS_QUALITY_COARSE && light.shape.x == 2.0 && light.shape.y != 1.0;"));
    let cut = 7.0_f64.sqrt();
    let hi = cut+1.0/64.0;
    let right = 3.0_f64;
    let row = |y: f64| ((16.0-y*y).sqrt(), right.min((25.0-y*y).sqrt()), 1.0);
    let gl1 = taps("const LENS_AREA_GL1");
    let gl2 = taps("const LENS_AREA_GL2");
    let (a, sy) = (0.2_f64, 0.65);
    let mut prev: Option<[f64; 3]> = None;
    for i in 0..=16 {
        let dx = f64::from(i)/64.0;
        let dy = 1.0/64.0;
        let h = a.hypot(sy*dx.hypot(dy))/sy; // contact is (right,hi)
        let lobe = BandLobe { x: right+dx, y: hi+dy, a, sy, h };
        // Without the crossing the single node misses all emitting rows.
        assert_eq!(lobe.flux(0.0,hi,&gl1,row), 0.0);
        let [minimal, performance] = [&gl1, &gl2].map(|rule| {
            assert_eq!(lobe.flux(0.0,cut,rule,row), 0.0);
            1e4*lobe.flux(cut,hi,rule,row) // maximum linear source radiance
        });
        // Independent area reference: integrate density in XY, without an
        // angular map, chord primitive or marginal normalization.
        let step_y = (hi-cut)/32.0;
        let mut reference = 0.0;
        for j in 0..32 {
            let y = cut+(f64::from(j)+0.5)*step_y;
            let (left,right,_) = row(y);
            let step_x = (right-left)/32.0;
            for k in 0..32 {
                let x = left+(f64::from(k)+0.5)*step_x;
                let den = a*a+(x-lobe.x).powi(2)+(sy*(y-lobe.y)).powi(2);
                reference += 1e4*sy*a*a*step_x*step_y/(PI*den*den);
            }
        }
        let flux = [minimal, performance, reference];
        assert!(flux.iter().all(|&v| v.is_finite() && v > 0.0));
        assert!((minimal/reference-1.0).abs() < 0.02 && (performance/reference-1.0).abs() < 0.001,
                "dx={dx}, flux={flux:?}");
        if let Some(last) = prev {
            // Track the *change* as the receiver recedes, not only static power.
            for j in 0..2 {
                let delta = flux[j]-last[j];
                assert!(delta < 0.0 && (delta-(reference-last[2])).abs() < 0.01*last[2]);
            }
        }
        prev = Some(flux);
    }
}

#[test]
fn legacy_fading_tip_retains_lit_shoulder_with_and_without_crop() {
    // ID250: emission is exactly zero at and beyond the axial endpoint.
    assert!(AREA.contains("return 1.0-smoothstep(0.4,1.0,t);"));
    // ID250 takes the ellipse-source record and its 12-node fading row
    // rule on a crop. Only the circular whole/first-trim anchor uses eight.
    assert!(LIGHTS.contains("&& light.shape.x == 2.0 && light.shape.y != 1.0;"));
    assert!(LIGHTS.contains("else if (!coarse) {\n                lens_lamp_sources[i] = lens_ellipse_source("));
    assert!(LIGHTS.contains("if (fading && mass > 0.0 && lobe.stretch == 1.0) { mass *= lens_lamp_segment_profile("));
    assert!(LIGHTS.contains("whole *= lens_lamp_segment_profile(light,shape,a,point);"));
    let emission = |t: f32| {
        let u = ((t-0.4)/0.6).clamp(0.0,1.0);
        1.0-u*u*(3.0-2.0*u)
    };
    let profile = LIGHTS.split_once("fn lens_lamp_segment_profile(").unwrap().1.split_once("\n}").unwrap().0;
    assert!(profile.contains("let taps = 8u;") && profile.contains("i < taps;"));
    let axial = |taps: u32| {
        let a = 1.0_f32;
        let r = 8.0*a;
        let span = 4.0*r;
        let along = span+0.5*r;
        let lo = (-r-along).atan2(a);
        let hi = (span+r-along).atan2(a);
        let (mut weighted, mut mass) = (0.0, 0.0);
        for i in 0..taps {
            let theta = lo+(hi-lo)*(i as f32+0.5)/taps as f32;
            let x = (along+a*theta.tan()).clamp(-r,span+r);
            let cap = (x-x.clamp(0.0,span))/r;
            let w = theta.cos().powi(2)*(1.0-cap*cap).sqrt();
            weighted += w*emission(x/span);
            mass += w;
        }
        weighted/mass
    };
    assert_eq!(axial(4), 0.0);
    assert!(axial(8) > 0.0);

    // Oblique edge (4,4), r=1. The crop [3.75,4.25] x [lo,hi] is
    // inside the end disk; no strip join or crop crossing splits it.
    // Spot/contact (4,hi), metric axis +Y, a=1: the row's nearest X
    // stays 4 and t=(4+y)/8 crosses 1 inside the band. All row masses
    // are strictly positive, so any lit node gives positive total flux.
    assert!(AREA.contains("let fading = segment && light.shape.y == 1.0;"));
    assert!(AREA.contains("let reduced = quality >= LENS_QUALITY_BALANCED && !fading;"));
    assert!(AREA.contains("let performance = quality == LENS_QUALITY_PERFORMANCE && !fading;"));
    assert!(AREA.contains("let minimal = quality == LENS_QUALITY_MINIMAL && !fading;"));
    let lo = 4.0_f64-1.0/64.0;
    let hi = lo+0.5;
    let h = 1.0/0.75;
    let theta0 = (lo-hi).atan2(h);
    let lit_row = |rule: &[Tap]| rule.iter().any(|&(u,_)| {
        let y = hi+h*((1.0-u)*theta0).tan();
        emission(((4.0+y)/8.0) as f32) > 0.0
    });
    assert!(!lit_row(&taps("const LENS_AREA_GL1")));
    assert!(!lit_row(&taps("const LENS_AREA_GL2")));
    assert!(!lit_row(&taps("const LENS_AREA_GL6")));
    assert!(lit_row(&full_ellipse_taps()));
}

#[test]
fn graded_zero_floor_exact_axis_and_retained_dark_cap() {
    let r = 2.0;
    let span = 4.0;
    let area = PI*r*r+2.0*r*span;
    let lobe = BandLobe { x:0.0, y:4.5, a:1.28, sy:1.0, h:1.28 };
    let row = |y: f64| {
        let cap = y-y.clamp(0.0,span);
        let w = ((r-cap)*(r+cap)).max(0.0).sqrt();
        let t = ((span-y)/span).clamp(0.0,1.0);
        (-w,w,t*t*(3.0-2.0*t))
    };
    let excess = coarse_row(&lobe,[-r,span],0.0,area,row);
    let old_low = coarse_row(&lobe,[-r,span+r],0.0,area,|y| {
        let (l,h,e) = row(y);
        (l,h,1e-7+(1.0-1e-7)*e)
    });
    assert!(old_low < 1e-6 && excess > 0.04); // 0+ vs exactly black, same geometry.
    assert!(LIGHTS.contains("return mix(graded,uniform_mass,floor_ratio);"));
    for dx in [-1e-7_f64,0.0,1e-7] {
        // Rotate a single emitter around its attached endpoint; the glass and
        // its mirror spot stay fixed. Integrate on the actual new lamp axis.
        let dy = (1.0-dx*dx).sqrt();
        let rotated = BandLobe { x:lobe.y*dx, y:lobe.y*dy, ..lobe };
        let black = coarse_row(&rotated,[-r,span],0.0,area,row);
        assert!((black-excess).abs() < 1e-6);
        assert!(coarse_row(&rotated,[span+0.25,span],0.0,area,row) == 0.0);
        // Independent of the approximation to uniform mass (it is in [0,1]).
        for uniform in [0.0,0.5,1.0] {
            let tiny = black+1e-7*(uniform-black);
            assert!((tiny-black).abs() < 1e-7);
        }
    }
}

#[test]
fn mirror_delta_crop_crosses_aperture_center_continuously() {
    assert!(LIGHTS.contains("if (whole == 1.0) { return box_mass; }"));
    assert!(LIGHTS.contains("lens_coarse_delta(light.shape.x,shape,bounds,aperture)"));
    assert!(AREA.contains("if (any(shape.clip < vec4f(0.0))) { return 0.0; }")); // direct core
    // Uniform horizontal rail whose filled interior covers the whole disk.
    // Sweep the lower crop through its center. Integrate the retained disk
    // segment both by its circular sector and by independent XY strips.
    let ap = 1.0/PI.sqrt();
    let eps = 1.0/1024.0;
    let frames = [-eps,0.0,eps].map(|t| {
        let u: f64 = t/ap;
        let area = 0.5-(u.asin()+u*(1.0-u*u).sqrt())/PI;
        let dy = (ap-t)/2048.0;
        let xy: f64 = (0..2048).map(|i| {
            let y = t+(f64::from(i)+0.5)*dy;
            2.0*((ap-y)*(ap+y)).sqrt()*dy/(PI*ap*ap)
        }).sum();
        assert!((area-xy).abs() < 2e-6);
        [if t <= 0.0 { 1.0 } else { 0.0 },area,xy]
    });
    assert_eq!(frames[2][0]-frames[1][0],-1.0);
    assert!(((frames[2][1]-frames[1][1])+0.001102).abs() < 1e-6);
}

// Exact circular GGX integral for this 45-degree capsule, via the signed
// boundary flux. The independent reference below instead integrates the
// 3D BRDF × projected solid angle over physical emitter area in XY.
fn corner_whole(x: f64, y: f64, end: f64, r: f64, a: f64) -> f64 {
    let s = r/2f64.sqrt();
    let len = end*2f64.sqrt();
    let side = |x: f64, y: f64, sign: f64| {
        let u = sign*(x+y)/2f64.sqrt();
        let b = sign*(y-x)/2f64.sqrt();
        let h = a.hypot(b);
        -b/h*(h*len).atan2(h*h+u*(u+len))
    };
    let cap = |x: f64, y: f64, sign: f64| {
        let d = x.hypot(y);
        let u = (r-d)*(r+d)-a*a;
        let q = u.hypot(2.0*a*r);
        let tilt = (2.0*sign*s*(x+y)).atan2(q);
        tilt+(1.0+u/q)*(PI/2.0-tilt)
    };
    (side(s-x,-s-y,1.0)+side(end-s-x,end+s-y,-1.0)+cap(end-x,end-y,1.0)+cap(-x,-y,-1.0))/(2.0*PI)
}

#[test]
fn fixed_glass_bright_corner_crossing_first_crop_matches_physical_motion() {
    let capsule = LIGHTS.split_once("fn lens_coarse_capsule_mass(").unwrap().1.split_once("\n}").unwrap().0;
    assert!(capsule.contains("if (lobe.stretch == 1.0 && !clipped)"));
    assert!(capsule.contains("uniform_mass = min(bound,lens_coarse_mass(shape,bounds,lobe));\n        uniform_mass = lens_coarse_trim_mass(light,shape,bounds,lobe,uniform_mass);"));
    let trim = LIGHTS.split_once("fn lens_coarse_trim_mass(").unwrap().1.split_once("\n}").unwrap().0;
    assert!(trim.contains("if (lobe.stretch <= 0.94) { return raw; }"));
    assert!(trim.contains("if (depth >= shape.outer) { return raw; }"));
    assert!(trim.contains("let anchored = clamp(raw,max(0.0,whole-loss),whole);"));
    assert!(trim.contains("let circular = mix(anchored,raw,smoothstep(0.0,shape.outer,depth));"));
    assert!(trim.contains("return mix(raw,circular,smoothstep(0.94,1.0,lobe.stretch));"));
    let (r,end,dz,alpha) = (0.9_f64,9.0_f64,64.0_f64,0.01_f64);
    let eps = 1.0/1024.0;
    let smooth = |t: f64| { let t = t.clamp(0.0,1.0); t*t*(3.0-2.0*t) };
    let sweep = |ny: f64, max_power_error: f64| {
        let nz = (1.0-ny*ny).sqrt();
        let k = nz.hypot(alpha*ny);
        let s = (1.0-alpha*alpha)*ny*nz/(k*k);
        let spot = 2.0*dz*s/(1.0-s*s);
        let dist = dz.hypot(spot);
        let a = alpha*(dz+dist)/k;
        let stretch = k*dz/dist;
        let sy = stretch+(1.0-stretch)*smooth((stretch-0.96)/0.03);
        let smith = |c: f64| 2.0*c/(c+(alpha*alpha+(1.0-alpha*alpha)*c*c).sqrt());
        let density = |x: f64, y: f64| {
            let dist = x.hypot(y).hypot(dz);
            let hz = dist+dz;
            let h = x.hypot(y).hypot(hz);
            let nh = (ny*y+nz*hz)/h;
            let ni = (ny*y+nz*dz)/dist;
            let den = ((ny*hz-nz*y).powi(2)+x*x)/(h*h)+(alpha*nh).powi(2);
            let fresnel = 0.04+0.96*(1.0-hz/h).powi(5);
            fresnel/0.04*(alpha/den).powi(2)/PI*smith(ni)*smith(nz)/(4.0*nz)*dz/dist.powi(3)
        };
        // White Le=1, strength=1, unit support/visibility. The fixed peak is
        // inside the moving stroke. There approx/actual=1, so visible_gain's
        // Jacobian correction is stretch/sy. Keep density for the XY oracle only.
        let half_z = dist+dz;
        let fresnel = 0.04+0.96*(1.0-half_z/spot.hypot(half_z)).powi(5);
        let gain = fresnel/0.04*(2.0*k/(nz+k))*smith((ny*spot+nz*dz)/dist)*stretch/sy;
        let frame = |t: f64| {
            // The lamp scrolls past one fixed lower mask face. All frames,
            // including tangency, keep the same lit lamp and glass receiver.
            let (x,y) = (2.75,2.5+t);
            let depth = t.max(0.0);
            let lo = -r+depth;
            let hi = end+r;
            let row = |v| { let (l,h) = corner_row(v,end,r); (l,h,1.0) };
            let lobe = BandLobe { x,y,a,sy,h:a/sy };
            let raw = coarse_row(&lobe,[lo,hi],0.0,PI*r*r+2.0*r*end*2f64.sqrt(),row);
            let whole = corner_whole(x,y,end,r,a);
            let uncut_circle = depth == 0.0 && sy == 1.0;
            let old = if uncut_circle { whole } else { raw };
            let new = if uncut_circle { whole } else if sy <= 0.94 || depth >= r { raw } else {
                // Only the lower Y strip can be lost; the spot stays above it.
                // At zero depth the clamp returns whole even for an ellipse.
                let loss = 0.5*depth*a*a/a.hypot(y-lo).powi(3);
                let anchored = raw.clamp((whole-loss).max(0.0),whole);
                let circular = anchored+(raw-anchored)*smooth(depth/r);
                raw+(circular-raw)*smooth((sy-0.94)/(1.0-0.94))
            };
            let dy = (hi-lo)/512.0;
            let mut physical = 0.0;
            for j in 0..512 {
                let v = lo+(f64::from(j)+0.5)*dy;
                let (l,h) = corner_row(v,end,r);
                let dx = (h-l)/128.0;
                for i in 0..128 {
                    physical += density(l+(f64::from(i)+0.5)*dx-x,spot+v-y)*dx*dy;
                }
            }
            let power = [gain*old,gain*new,physical];
            assert!(power.iter().all(|v| (0.45..0.85).contains(v)));
            assert!((power[1]-physical).abs() < max_power_error, "ny={ny} t={t}: {power:?}");
            power
        };
        let contact = frame(0.0);
        // Compare both one-sided limits to the *same* contact. Static Coarse
        // bias may be substantial; the error in motion must shrink with t.
        for step in [eps,eps/16.0,eps/256.0] {
            for t in [-step,step] {
                let side = frame(t);
                let [old,new,truth] = std::array::from_fn(|i| side[i]-contact[i]);
                let motion_tol = if sy == 1.0 { 2e-6*step/eps } else { 0.03*step+2e-7 }; // f32 slab
                assert!(truth*t > 0.0 && truth.abs() < 0.065*step);
                assert!((new-truth).abs() < motion_tol, "ny={ny} t={t}: {contact:?} -> {side:?}");
                if sy == 1.0 && t > 0.0 { assert!((old-truth).abs() > 0.2); }
                if step == eps {
                    eprintln!("ny={ny} sy={sy} t={t} [old,new,physical]: {contact:?} -> {side:?}; Δ [{old}, {new}, {truth}]");
                }
            }
        }
        (sy,contact)
    };
    assert_eq!(sweep(0.0,1e-4).0,1.0);
    assert_eq!(sweep(0.05,0.003).0,1.0);
    assert!(sweep(0.24,0.24).0 < 0.94);
    let (sy,[old,new,_]) = sweep(0.135,0.195);
    // With 15% circular weight even the *uncut* value moves off the raw row.
    assert!((0.954..0.955).contains(&sy) && (0.030..0.035).contains(&(old-new)));

    // Straddle the circular fast-path knee at the same lamp-local contact.
    let (circle,left) = sweep(0.063,0.004);
    let (ellipse,right) = sweep(0.064,0.004);
    assert_eq!(circle,1.0);
    assert!(ellipse > 0.99999 && ellipse < 1.0);
    let [old,new,truth] = std::array::from_fn(|i| right[i]-left[i]);
    assert!(truth.abs() < 2e-4 && (new-truth).abs() < 2e-4 && (old-truth).abs() > 0.2);
}

#[test]
fn circular_cap_flux_matches_dense_boundary_across_join_and_tail() {
    assert!(LIGHTS.contains("lens_ggx_semicircle(edge-d,axis_r,r,a)+lens_ggx_semicircle(-d,-axis_r,r,a)"));
    // Unit radius, outward normal +X. Validate signed flux BEFORE combining
    // with the sides, including the negative contribution of a distant arc.
    for (x,y,a) in [(0.0_f64,0.0_f64,0.3_f64), (-1.0,0.0,0.03), (-0.01,1.0,0.02),
                     (0.01,1.0,0.02), (0.9,-0.4,2.0), (-9.0,0.3,0.2)] {
        let flux = {
            let (x, y, a) = (x as f32, y as f32, a as f32);
            let d = x.hypot(y);
            let u = (1.0-d)*(1.0+d)-a*a;
            let q = u.hypot(2.0*a);
            let c = u/q;
            let gain = if c < 0.0 { (2.0*a/q).powi(2)/(1.0-c) } else { 1.0+c };
            let tilt = (2.0*x).atan2(q);
            f64::from(tilt+gain*(std::f32::consts::FRAC_PI_2-tilt))
        };
        let dense: f64 = (0..4096).map(|i| {
            let (s,n) = (PI*((f64::from(i)+0.5)/4096.0-0.5)).sin_cos();
            PI/4096.0*(1.0+x*n+y*s)/((x+n).powi(2)+(y+s).powi(2)+a*a)
        }).sum();
        assert!((flux-dense).abs() < 2e-5, "{x} {y} {a}: {flux} vs {dense}");
    }
}
