// CPU receiver witnesses for lens_lamp_filtered_facet. Uniform positive
// finite emitters, not a GPU render. Hold the source quadrature fixed while
// varying ONLY the receiver. In particular don't normalize each filtered
// lobe to its own peak (that would create energy as the lobe widens).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Band { alpha_m: f64, q: f64 }

impl Band {
    fn new(rough: f64, delta_coord: f64) -> Self {
        let base = rough*rough;
        let alpha_m = base.hypot(0.45*delta_coord);
        let q = if alpha_m == 0.0 { 1.0 } else if base == 0.0 { 4.0 } else { (alpha_m/base).min(4.0) };
        Self { alpha_m, q }
    }

    // Absolute half-vector density. Relative to isotropic D(alpha_m),
    // the factor is q * (den_iso/den)^2; q is the area Jacobian.
    fn d(self, nh: f64, hb: f64) -> f64 {
        debug_assert!(self.alpha_m > 0.0); // unfiltered mirror delta has no point density
        let a2 = self.alpha_m.powi(2);
        let den_iso = 1.0 - nh*nh + a2*nh*nh;
        let den = den_iso + (self.q*self.q-1.0)*hb*hb;
        self.q * a2 / (std::f64::consts::PI * den*den)
    }
}

#[test]
fn directional_ggx_moves_unit_flux_between_finite_patches() {
    // WGSL stores b/a = 1/q. Contract the source footprint, carry the
    // same determinant through the pointwise D correction (no gain knob).
    let band_body = body("lens_lamp_band_radiance");
    let gain = body("lens_lamp_visible_gain");
    assert!(band_body.contains("lobe.width *= cross_ratio") && band_body.contains("lobe.stretch *= cross_ratio"));
    assert!(gain.contains("dot(s.xy,lens_light_perp(lobe.axis))") &&
        gain.contains("r2*actual + (1.0-r2)*sb*sb") && gain.contains("stretch0 /= lobe.cross_ratio"));
    let rough = 0.18_f64;
    let base = rough*rough;
    assert_eq!(Band::new(0.0,0.0), Band { alpha_m: 0.0, q: 1.0 });
    assert_eq!(Band::new(0.0,0.01).q, 4.0);
    for scale in [1.0_f64, 2.6, 5.0] { // flat, widened, ratio cap active
        let band = Band::new(rough, base*(scale*scale-1.0).sqrt()/0.45);
        // In slopes normalized by the two expected widths, D cos(theta) dΩ
        // = du dv / (π(1+u²+v²)²). Its plane integral is one. The boundary
        // primitive for [0,u] x [-v,v] follows from div((u,v)/(1+u²+v²)).
        for (w,h) in [(0.125_f64,1.0_f64),(1.0,0.125),(128.0,128.0)] {
            let (u,v) = (w/scale, h*scale.min(4.0)/scale);
            let edge_flux = |a: f64,b: f64| a/a.hypot(1.0)*(b/a.hypot(1.0)).atan();
            let exact = (edge_flux(u,v)+edge_flux(v,u))/std::f64::consts::PI;
            // Independent XY midpoint cells. Grid and patch boundaries are
            // FIXED in slopes, even when the kernel changes its aspect ratio.
            let (du,dv) = (w.atan()/96.0,2.0*h.atan()/96.0);
            for side in [-1.0,1.0] {
                let mut mass = 0.0;
                for i in 0..96 {
                    let x = side*((f64::from(i)+0.5)*du).tan();
                    for j in 0..96 {
                        let y = ((f64::from(j)+0.5)*dv-h.atan()).tan();
                        let nh = (1.0+base*base*(x*x+y*y)).sqrt().recip();
                        let dxy = base*base*(1.0+x*x)*(1.0+y*y)*du*dv;
                        mass += band.d(nh,base*y*nh)*nh.powi(4)*dxy;
                    }
                }
                assert!((mass-exact).abs() < 0.0002, "scale={scale} side={side} w={w} h={h}: {mass} vs {exact}");
                if w == 128.0 { assert!((mass-0.5).abs() < 0.0005); }
            }
        }
    }
}

fn facet_angle(d: f64, edge: f64) -> f64 {
    let q = (1.0 - d / edge).clamp(0.0, 1.0);
    q.powi(3).atan2(((1.0-q)*(1.0+q)*(1.0+q*q)).powf(0.75))
}

// Independent diagonal-square specialization: the depth density is a tent.
// Integrate each side's area and first depth moment analytically. Symmetry
// puts the tangent centroid exactly at 0 for EVERY (also clipped) strip.
fn filtered_diagonal(edge: f64, rough: f64, pixel: f64, s: f64, merge: bool) -> Vec<(Tap, Band)> {
    let deep = s*FRAC_1_SQRT_2;
    let w = pixel*FRAC_1_SQRT_2;
    let shallow = deep - 2.0*w;
    let mid = deep - w;
    let end = shallow.max(0.0);
    let density = |d: f64| (d-shallow).min(deep-d).max(0.0)/(w*w);
    let cone = std::f64::consts::FRAC_PI_4;
    let tail = 0.012_f64.max(rough*rough);
    let coord = |a: f64| {
        let over = (a-cone).max(0.0);
        a.min(cone) + over/(1.0+over/tail)
    };
    let t = ((rough-0.10)/0.08).clamp(0.0,1.0);
    let pitch = 0.012_f64.max(rough*rough*(1.2 + (5.4-1.2)*t*t*(3.0-2.0*t)));
    let mut flat_end = edge.max(end);
    if merge && deep > edge {
        let roll = (edge-end).max(0.0);
        let room = ((deep-edge)/4.0).min(edge*0.6*rough*t*t*(3.0-2.0*t));
        if roll <= room {
            assert!(shallow > 0.0 && mid >= edge);
            return vec![(Tap { depth: mid, tangent: 0.0, mass: 1.0 }, Band::new(rough,0.0))];
        }
        flat_end = edge-(2.0*room-roll).max(0.0);
    }
    let mut b = deep;
    let mut c = coord(facet_angle(deep,edge));
    let last = coord(facet_angle(end,edge));
    let mut nodes = Vec::new();
    for _ in 0..68 {
        if b <= end { break; }
        let next = if b > edge { c } else { (c+pitch).min(last) };
        let a = if b > edge { flat_end } else if next == last { end } else {
            let over = (next-cone).max(0.0);
            let angle = next.min(cone) + over/(1.0-over/tail);
            let x = (1.0 + (1.0/angle.tan()).powf(4.0/3.0)).powf(-0.25);
            (edge*(1.0-x)).clamp(end,b)
        };
        let mut mass = 0.0;
        let mut moment = 0.0;
        for (l,h) in [(a,b.min(mid)), (a.max(mid),b)] {
            if h <= l { continue; }
            let (f,g) = (density(l),density(h));
            let m = 0.5*(f+g)*(h-l);
            moment += m*l + (h-l).powi(2)*(f+2.0*g)/6.0;
            mass += m;
        }
        if mass > 0.0 {
            if b > edge { assert!(moment/mass >= edge-1e-12); }
            nodes.push((Tap { depth: moment/mass, tangent: 0.0, mass }, Band::new(rough, next-c)));
        }
        b = a;
        c = next;
    }
    assert!(b <= end);
    nodes
}

#[test]
fn filtered_facet_cost_against_frozen_864_45deg_phases() {
    let filter = body("lens_lamp_filtered_facet");
    assert!(body("lens_lamp_angle_coord").contains("min(theta,LENS_LAMP_HALF_CONE) + d*tail/(tail+d)"));
    let clearance = "if (!lens_lamp_facet_clear(slot, indices, z0-LENS_Z_EPS)) { return vec4f(0.0); }";
    assert!(filter.find(clearance).unwrap() < filter.find("for (var i = 0u; i < 68u").unwrap());
    for required in ["LENS_REFLECTION_QUALITY != LENS_QUALITY_COARSE", "max(0.012, rough*rough*mix(1.2,5.4,broad))",
        "let broad = smoothstep(0.10,0.18,rough)", "min(0.25*(deep-edge), edge*0.6*rough*broad)",
        "edge-max(0.0,2.0*room-roll)),outer,roll <= room)", "if (flat) { top = flat_end; }",
        "if (flat_end > outer)", "if (!flat || top > outer)",
        "any(shape.scale != vec2f(1.0))", "lens_lamp_single_side(xy-center, vec2f(half_px)+guard_xy, shape)",
        "lens_lamp_strip(deep-bottom, end, projected)", "clamp(m.xy/m.z,vec2f(0.0),vec2f(1.0))",
        "let spread = 0.45*max(0.0,next_coord-coord)", "select(deep-top,span,top == outer && deep >= span)",
        "var cross_ratio = 1.0", "alpha_m = length(vec2f(rough*rough,spread))", "material.y = sqrt(alpha_m)",
        "clamp(rough*rough/alpha_m,0.25,1.0)",
        "(m.z*extent.x*extent.y)*lens_lamp_band_radiance(vec3f(at,z),normal,material,slot,cross_ratio,true)"] {
        assert!(filter.contains(required), "missing facet filter: {required}");
    }
    // 0/0 is the flat mirror; a curved mirror strip has nonzero alpha_m
    // and reaches the 4:1 cap continuously from positive material roughness.
    assert!(!filter.contains("if (rough > 0.0 && spread > 0.0)"), "curved mirror strip loses its transverse cap");
    // A narrow cut at the pixel corner: its triangle first appears with
    // area s²/2 and mean depth s/(3√2), not a whole-pixel tap or an empty one.
    let s = 1.0/1024.0;
    let sliver = filtered_diagonal(4.32,0.18,1.0,s,true);
    assert_eq!(sliver,filtered_diagonal(4.32,0.18,1.0,s,false));
    let mass = sliver.iter().map(|(p,_)| p.mass).sum::<f64>();
    assert!((mass-0.5*s*s).abs() < 1e-18);
    let mean = sliver.iter().map(|(p,_)| p.mass*p.depth).sum::<f64>()/mass;
    assert!((mean-s*FRAC_1_SQRT_2/3.0).abs() < 1e-14);
    let mut calls = [0,0];
    let (mut phases,mut covered) = (0,0);
    let cuts = shell_cuts();
    for (height,dpi) in [(720.0,1.0),(864.0,1.25),(1440.0,1.0)] {
        let (edge,pixel,rough) = (0.005*height,1.0/dpi,0.18);
        let last = ((2.0+SQRT_2*edge/pixel)*8.0).ceil() as i32;
        for sign in [1.0,-1.0] {
            let mut peaks = [[0.0_f64;2];2];
            let mut errors = [[0.0_f64;2];2];
            let mut current_curves: [Vec<[f64;2]>;2] = Default::default();
            for i in 0..=last {
                let phase = f64::from(if sign > 0.0 { i } else { last-i })/8.0;
                let s = phase*pixel;
                let old = diagonal_taps(&cuts,edge,pixel,s,sign,coarse_pitch(edge,rough,pixel));
                let current = filtered_diagonal(edge,rough,pixel,s,false);
                let new = filtered_diagonal(edge,rough,pixel,s,true);
                let area = if phase < 1.0 { 0.5*phase*phase } else { 1.0-0.5*(2.0-phase).max(0.0).powi(2) };
                assert!((old.iter().map(|p| p.mass).sum::<f64>()-area).abs() < 1e-12);
                assert!((new.iter().map(|(p,_)| p.mass).sum::<f64>()-area).abs() < 1e-12);
                let frozen = Band::new(rough, 0.0);
                assert!(new.iter().all(|(p,b)| p.mass > 0.0 && p.depth >= 0.0 &&
                    (p.depth < edge || *b == frozen)));
                phases += 1;
                if area > 0.0 { covered += 1; assert!(!new.is_empty()); }
                calls[0] += current.len();
                calls[1] += new.len();
                // Keep both finite patches from the frozen fixture: mounted
                // corner and narrow off-axis patch on the regular plane.
                for (j,(out,plane)) in [(0.0,(0.1*height).min(120.0)),(200.0,0.2*height)].into_iter().enumerate() {
                    let c = out*FRAC_1_SQRT_2-0.5;
                    let lamp = Patch { left: c, bottom: c };
                    let eval = |p,b| lamp.on_face(p,b,[edge,plane],false,|x,y| ((x-y)*FRAC_1_SQRT_2,(x+y)*FRAC_1_SQRT_2));
                    let prior: f64 = old.iter().map(|&p| eval(p,frozen)).sum();
                    let now: f64 = new.iter().map(|&(p,b)| eval(p,b)).sum();
                    current_curves[j].push([current.iter().map(|&(p,b)| eval(p,b)).sum(),now]);
                    peaks[j][0] = peaks[j][0].max(prior);
                    peaks[j][1] = peaks[j][1].max(now);
                    errors[j][0] = errors[j][0].min(now-prior);
                    errors[j][1] = errors[j][1].max(now-prior);
                }
            }
            for (j,[prior,now]) in peaks.into_iter().enumerate() {
                let (energy,peak,step) = relative_motion(&current_curves[j]);
                assert!((energy-1.0).abs() < 0.0002 && (peak-1.0).abs() < 1e-10 && step < 0.001);
                let ratio = now/prior;
                let [lo,hi] = errors[j].map(|e| e/prior);
                eprintln!("45deg H={height} dpi={dpi} sign={sign} patch={j} peak/frozen={ratio:.3} signed error/frozen peak=[{lo:.3},{hi:.3}]");
                assert!(prior/frozen_peak(rough) > 0.01 && ratio > [0.92,0.85][j] && ratio < [1.02,1.15][j]);
                assert!(lo > [-0.20,-0.41][j] && hi < [0.075,0.51][j]);
            }
        }
    }
    eprintln!("45deg Coarse {phases} phases, lower bound {covered}, frozen/current: {calls:?}");
    assert_eq!((phases,covered,calls),(472,466,[864,844]));
}

fn structural_below(floor: f32, z: f32, half_z: f32) -> bool {
    floor > z+half_z && floor-z > half_z
}

fn needs_lamp_query(coarse: bool, proof: bool, origin_z: f32, end_z: f32) -> bool {
    !(coarse && proof && end_z > origin_z)
}

#[test]
fn bright_filtered_facet_elides_only_per_ray_shadow_queries() {
    // At a logical height of 900px and DPI 1.25, the regular Z=.495
    // plane is 18 logical px above the flat Z=.475 (physical pixel 0.8px).
    let (edge, plane) = (4.32, 18.0);
    let nodes = filtered_diagonal(edge,0.16,0.8,3.0,true);
    assert_eq!(nodes.len(), 4);
    let (structure, foreground) = ([0.22_f32,0.075], [0.38_f32,0.05]);
    let floor = 0.475_f32-edge as f32/900.0-1e-6;
    let mut height_walks = 0;
    let mut height_check = || {
        height_walks += 1;
        structural_below(floor,structure[0],structure[1]) && floor > foreground[0]+foreground[1]
    };
    let mut shade = |reuse| {
        let clear = height_check(); // one complete scene height walk in BOTH versions
        assert!(clear);
        let (mut queries, mut flux) = (0,0.0);
        for &(p,b) in &nodes {
            let h = edge*((1.0-(1.0-p.depth/edge).powi(4)).powf(0.25)-1.0);
            let origin = 0.475+(h/900.0) as f32;
            assert!(origin > floor && origin < 0.495);
            let dz = plane-h;
            let (ny,nz) = facet_angle(p.depth,edge).sin_cos();
            let alpha2 = b.alpha_m*b.alpha_m;
            let k = (nz*nz+alpha2*ny*ny).sqrt();
            let slope = (1.0-alpha2)*ny*nz/(k*k);
            assert!(slope < 256.0/(dz.hypot(256.0)+dz)); // reachable lobe peak
            let qa = 2.0*dz*slope/(1.0-slope*slope);
            let spot = qa-p.depth;
            let r = 32.0_f64;
            let w = b.alpha_m*(dz.hypot(qa)+dz)/(k*b.q);
            assert!(w*b.q > 0.56418958*0.8); // full GGX above the aperture crossfade
            let stretch_min = k*dz/(dz.hypot(qa)*b.q);
            for (center,power) in [(14.0,1.0),(18.0,1.5),(22.0,2.0)] {
                // One actual finite uniform disk per lamp. Its projected peak
                // and a whole unit square are inside; support and tail are full.
                assert!((spot-center).abs()+1.0 < r && (center+p.depth).abs() < 224.0);
                assert!(stretch_min*r*r*power/(w*w) > 4e-6 && ny*qa+nz*dz > 0.0);
                let patch = Patch { left: -0.5, bottom: spot-0.5 };
                let positive_flux = power*patch.on_face(p,b,[edge,plane],false,|x,y| (x,y));
                assert!(positive_flux.is_finite() && positive_flux > 0.0);
                if needs_lamp_query(true,reuse && clear,origin,0.495) {
                    queries += 1;
                    // Baseline misses by its local structure Z slab and the
                    // foreground's absolute-Z test, independent of contact XY.
                    if origin-structure[0] <= structure[1] || origin <= foreground[0]+foreground[1] { continue; }
                }
                flux += positive_flux;
            }
        }
        (queries,flux)
    };
    let (old, old_flux) = shade(false);
    let (new, new_flux) = shade(true);
    assert_eq!((old,new,height_walks),(12,0,2));
    assert!(old_flux > 0.0 && old_flux == new_flux);
    eprintln!("bright Coarse facet: 4 receivers × 3 finite lamps; per-ray lens_blocked {old} -> {new}; scene height walks 1 -> 1 (2 records per walk). Not a total sampling or frame metric.");
}

#[test]
fn thin_off_pixel_and_rounded_depth_boundaries_keep_visibility_queries() {
    let (from, to, z, x) = (0.25_f32,0.495_f32,0.375_f32,0.125_f32);
    let (hx,hz) = (1.0/4096.0,1.0/16384.0);
    let floor = from-1e-6;
    let cx = x*((z-from)/(to-from));
    assert!(cx-hx > 0.5/900.0); // outside the entire receiving pixel
    // Check an off-pixel registered structure, mounted disc, and explicit
    // CHAT_FOREGROUND rectangle. On their centerline the spans coincide;
    // no self exclusion applies to this receiver, and both clips retain it.
    for (kind, proof) in [("structure",structural_below(floor,z,hz)),
        ("mounted disc",floor > z+hz), ("CHAT_FOREGROUND",floor > z+hz)] {
        assert!(needs_lamp_query(true,proof,from,to), "{kind}");
        for (end_x, expected) in [(x,true),(x+1.0/64.0,false)] {
            let [lo,hi] = [z-hz,z+hz].map(|p| (p-from)/(to-from));
            assert!(lo > 1e-6/(to-from) && hi < 1.0);
            // Through the center at mid-height for the hit; for the miss,
            // the whole ray interval at the slab Z is outside its X extent.
            let mid = end_x*((z-from)/(to-from));
            let hits = (mid-cx).abs() < hx;
            assert!(hits || end_x*lo > cx+hx);
            assert_eq!(hits,expected,"{kind}");
        }
    }
    let equal_center = floor-hz;
    assert_eq!(equal_center+hz,floor);
    assert!(needs_lamp_query(true,structural_below(floor,equal_center,hz),from,to));
    assert!(needs_lamp_query(true,floor > equal_center+hz,from,to));
    let rounded_floor = 1.0_f32/268_435_456.0;
    assert!(rounded_floor > -0.25+0.25);
    assert_eq!(rounded_floor-(-0.25),0.25); // world gap collapses in the baseline slab subtraction
    assert!(needs_lamp_query(true,structural_below(rounded_floor,-0.25,0.25),rounded_floor,to));
    for (coarse,proof,end) in [(true,false,to),(false,true,to),(true,true,from),(true,true,from-0.01)] {
        assert!(needs_lamp_query(coarse,proof,from,end));
    }
}

// Compare the same finite patch at the same poses. Subtract the actual
// motion increment before normalizing to the frozen curve's peak.
fn relative_motion(curve: &[[f64;2]]) -> (f64,f64,f64) {
    let peak = |i: usize| curve.iter().map(|v| v[i]).fold(0.0,f64::max);
    let energy = |i: usize| curve.iter().map(|v| v[i]).sum::<f64>();
    let step = curve.windows(2).map(|w| ((w[1][1]-w[0][1])-(w[1][0]-w[0][0])).abs()).fold(0.0,f64::max);
    (energy(1)/energy(0),peak(1)/peak(0),step/peak(0))
}

#[test]
fn moving_finite_patch_over_the_flat_join() {
    let (edge,pixel) = (4.32,0.8);
    for j in 1..16 {
        let depth = edge + (f64::from(j)/8.0-1.0)*pixel*FRAC_1_SQRT_2;
        let s = depth*SQRT_2+pixel;
        let nodes = [false,true].map(|merge| filtered_diagonal(edge,0.18,pixel,s,merge));
        for cross in [false,true] {
            let curve: Vec<_> = (-130..=130).map(|i| {
                let off = f64::from(i)/30.0;
                let lamp = if cross { Patch { left: off-0.5,bottom: -depth-0.5 } }
                    else { Patch { left: -0.5,bottom: off-depth-0.5 } };
                nodes.each_ref().map(|v| v.iter().map(|&(p,b)|
                    lamp.on_face(p,b,[edge,12.0],false,|x,y| (x,y))).sum())
            }).collect();
            let (energy,peak,step) = relative_motion(&curve);
            assert!((energy-1.0).abs() < 0.03 && (peak-1.0).abs() < 0.035 && step < 0.004);
        }
    }
}

fn frozen_peak(rough: f64) -> f64 { 1.0/(std::f64::consts::PI * rough.powi(4)) }

#[test]
fn fixed_glass_moving_finite_patch_bounds_steps_and_retains_highlight() {
    let edge = 4.32;
    // The additional pixel's central normal is at 0.06 rad. Sweep the same
    // finite bright patch both along and across that small half-angle peak.
    let small = edge*(1.0-(1.0+0.06_f64.tan().recip().powf(4.0/3.0)).powf(-0.25));
    for (depth, cross) in [(1.52,false),(small,false),(small,true)] {
        check_finite_patch_sweep(edge,depth,cross,depth == small);
    }
}

fn check_finite_patch_sweep(edge: f64, depth: f64, cross: bool, small_angle: bool) {
    let (pixel,plane) = (1.0/1.25,60.0);
    let cuts = shell_cuts();
    let s = depth*SQRT_2 + pixel;
    let q = (1.0-depth/edge).clamp(0.0,1.0);
    let z = edge*((1.0-q.powi(4)).powf(0.25)-1.0);
    let reflected = (plane-z)*(2.0*facet_angle(depth,edge)).tan()-depth;
    for rough in [0.18_f64,0.10] {
        let frozen = Band::new(rough, 0.0);
        let old: Vec<_> = diagonal_taps(&cuts,edge,pixel,s,1.0,coarse_pitch(edge,rough,pixel))
            .into_iter().map(|p| (p,frozen)).collect();
        let filtered = filtered_diagonal(edge,rough,pixel,s,true);
        assert_eq!(filtered,filtered_diagonal(edge,rough,pixel,s,false));
        // Dense depth midpoint integration with two Gaussian tangent positions
        // per chord. The finite patch goes right across the mirror direction.
        let mut dense = Vec::new();
        let w = pixel*FRAC_1_SQRT_2;
        for i in 0..512 {
            let offset = -w + (f64::from(i)+0.5)*w/256.0;
            let half_chord = w-offset.abs();
            for sign in [1.0,-1.0] {
                dense.push((Tap { depth: depth+offset, tangent: sign*half_chord/3.0_f64.sqrt(),
                    mass: half_chord/(512.0*w) }, frozen));
            }
        }
        let sum = |nodes: &[(Tap,Band)], light: Patch| nodes.iter().map(|&(p,b)| {
            let support = support(light.distance(p));
            if support == 0.0 { 0.0 } else {
                support * light.on_face(p,b,[edge,plane],false,|x,y| (x,y))
            }
        }).sum::<f64>();
        let mut outbound = Vec::new();
        for reverse in [false,true] {
            let mut curves = [Vec::new(), Vec::new(), Vec::new()];
            for step in 0..=260 {
                let i = if reverse { 220-step } else { step-40 };
                let a = if cross {
                    Patch { left: f64::from(i-90)/3.0-0.5, bottom: reflected-0.5 }
                } else { Patch { left: -0.5, bottom: f64::from(i)-0.5 } };
                for (curve,rule) in curves.iter_mut().zip([&old,&filtered,&dense]) { curve.push(sum(rule,a)); }
                // B straddles the center's expanded AABB but stays entirely
                // outside finite support. A's bright curve survives the toggle.
                let margin = 256.0+w; // diagonal square's projected half-width
                let inside = (i%2 != 0) ^ reverse; // opposite B state at the identical return pose
                let b = Patch { left: 200.0, bottom: margin-depth + if inside { -0.125 } else { 0.125 } };
                let candidate = b.left <= margin && b.bottom+depth <= margin;
                assert_eq!(candidate, inside);
                let dark = if candidate { sum(&filtered,b) } else { 0.0 };
                assert_eq!(dark, 0.0);
                let observed = curves[1].last().unwrap() + dark;
                if reverse { assert_eq!(observed,outbound[(i+40) as usize]); } else { outbound.push(observed); }
            }
            let peak = |v: &[f64]| v.iter().copied().fold(0.0,f64::max);
            let truth = &curves[2];
            let true_peak = peak(truth);
            assert!(true_peak/frozen_peak(rough) > 0.05);
            let jump = |v: &[f64]| v.windows(2).map(|w| (w[1]-w[0]).abs()).fold(0.0,f64::max)/true_peak;
            let v = &curves[1];
            let (lo,hi) = v.iter().zip(truth).map(|(a,b)| (a-b)/true_peak)
                .fold((f64::INFINITY,f64::NEG_INFINITY), |(l,h),e| (l.min(e),h.max(e)));
            // Real lamp motion changes the dense response too. Compare signed
            // increments at the SAME poses to isolate the numerical step error.
            let step_error = v.windows(2).zip(truth.windows(2)).map(|(a,b)|
                ((a[1]-a[0])-(b[1]-b[0])).abs()/true_peak).fold(0.0,f64::max);
            let energy = v.iter().sum::<f64>()/truth.iter().sum::<f64>();
            let ratio = peak(v)/true_peak;
            eprintln!("bright sweep depth={depth:.3} cross={cross} r={rough} reverse={reverse} jump/true peak dense={:.3} frozen={:.3} filtered={:.3} step error={step_error:.3}; error [{lo:.3},{hi:.3}] energy={energy:.3} peak={ratio:.3}", jump(truth),jump(&curves[0]),jump(v));
            let (min_energy,min_peak,max_jump,max_loss,max_excess) = match (small_angle,rough > 0.1,cross) {
                (true,true,true)   => (0.77,0.87,0.085,0.14,0.02),
                (true,true,false)  => (0.98,0.86,0.12,0.17,0.11),
                (true,false,true)  => (0.98,0.97,0.25,0.04,0.11),
                (true,false,false) => (0.98,0.97,0.29,0.02,0.09),
                (false,true,_)     => (0.98,0.97,0.093,0.35,0.20),
                (false,false,_)    => (0.98,0.97,0.11,0.02,0.11),
            };
            assert!(energy > min_energy && energy < 1.055 && ratio > min_peak && ratio < 1.11);
            assert!(lo > -max_loss && hi < max_excess && jump(v) < max_jump);
            assert!(step_error < if cross && rough > 0.1 { 0.012 } else { 0.075 });
            if !small_angle { assert!(jump(v) < 0.92*jump(&curves[0])); }
        }
    }
}
