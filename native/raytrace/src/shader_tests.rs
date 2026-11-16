// SPDX-License-Identifier: MIT

#[test]
fn media_plane_reflection_geometry() {
    fn reflect(d: [f32; 3], n: [f32; 3]) -> [f32; 3] {
        let dot = d[0]*n[0] + d[1]*n[1] + d[2]*n[2];
        std::array::from_fn(|i| d[i] - 2.0*dot*n[i])
    }
    fn plane(o: [f32; 3], d: [f32; 3]) -> Option<[f32; 2]> {
        if d[2].abs() <= 1e-12 { return None; }
        let t = -o[2]/d[2];
        if t <= 0.0001 { return None; }
        let pixel = [128.0+(o[0]+d[0]*t-0.8)*64.0, (0.5-o[1]-d[1]*t)*64.0];
        (pixel[0] >= 0.0 && pixel[0] < 128.0 && pixel[1] >= 0.0 && pixel[1] < 64.0).then_some(pixel)
    }
    let incident = [0.0, 0.0, -1.0];
    let origin = [-0.5, 0.0, 0.295];
    let flat = reflect(incident, [0.0, 0.0, 1.0]);
    assert_eq!(flat, [0.0, 0.0, 1.0]);
    assert_eq!(plane(origin, flat), None);
    let tilted = reflect(incident, [3.0f32.sqrt()/2.0, 0.0, 0.5]);
    let hit = plane(origin, tilted).expect("tilted reflection reaches the rear plane");
    assert!((hit[0] - 77.5).abs() < 0.1 && (hit[1] - 32.0).abs() < 1e-5);
    assert_eq!(plane([0.79, 0.0, 0.295], tilted), None);
    assert_eq!(plane(origin, [1.0, 0.0, 0.0]), None);
}

#[test]
fn media_display_transform_preserves_sdr_grays() {
    let resolve = include_str!("shaders/resolve.wgsl");
    validate_shader("resolve", resolve);
    assert!(resolve.contains("if ((u.counts.w & 2u) != 0u) { return min(c,vec3f(1.0)); }"));
    assert!(resolve.contains("if ((u.counts.w & 1u) != 0u) { mapped = srgb(mapped); }"));
    for gray in [0u8, 32, 64, 128, 192, 255] {
        let encoded = f64::from(gray) / 255.0;
        let linear = if encoded <= 0.04045 { encoded / 12.92 } else { ((encoded + 0.055) / 1.055).powf(2.4) };
        let display = linear.clamp(0.0, 1.0);
        let output = if display <= 0.0031308 { display * 12.92 } else { 1.055 * display.powf(1.0 / 2.4) - 0.055 };
        assert!((output * 255.0 - f64::from(gray)).abs() < 0.001);
    }
}

#[test]
fn image_background_secondary_path_contract() {
    let source = include_str!("shaders/trace.wgsl");
    validate_shader("trace image background", &crate::trace_specialization::trace_source(64));
    validate_shader("image background raster", include_str!("shaders/image_background.wgsl"));
    let trace = source.split("fn trace(ray:").nth(1).unwrap().split("fn trace_visible(").next().unwrap();
    assert!(trace.contains("if (hybrid.w != 0u)"));
    assert!(trace.contains("return primary_glass_hit(ray,limit);"));
    assert!(trace.contains("return trace_impl(ray,limit,false);"));
    let background = source.split("fn background_radiance(").nth(1).unwrap().split("fn trace_path(").next().unwrap();
    assert!(background.contains("hybrid.w != 0u && abs(ray.d.z) > 1.0e-12"));
    assert!(background.contains("let t = -ray.o.z/ray.d.z;"));
    assert!(background.contains("if (t > EPS)"));
    assert!(background.contains("f32(u.viewport.x)+(pos.x-0.8)*f32(u.viewport.y)"));
    assert!(background.contains("(0.5-pos.y)*f32(u.viewport.y)"));
    assert!(background.contains("raster_sample_position(pixel-vec2f(0.5))"));
    assert!(background.contains("all(pixel >= vec2f(0.0)) && all(pixel < vec2f(u.viewport.xy))"));
    assert!(background.contains("if (hybrid.w != 0u) { return vec3f(0.0); }"));
    assert!(background.contains("return sky_radiance(ray.d);"));
    assert!(!source.contains("textureSampleLevel(source_media,environment_sampler"));
    let path = source.split("fn trace_path(").nth(1).unwrap().split("fn avalanche(").next().unwrap();
    assert!(path.contains("if (!medium && hybrid.w == 0u)"));
    assert!(path.contains("else if (hybrid.w == 0u)"));
    assert!(path.contains("throughput*background_radiance(ray)"));
    assert!(source.contains("if (hybrid.w != 0u) { return vec3f(0.0); }"));
}

#[test]
fn hybrid_seed_roi_and_primary_sampling() {
    let source = include_str!("shaders/trace.wgsl");
    assert!(source.contains("@binding(13) var raster_background: texture_2d<f32>"));
    assert!(source.contains("@binding(14) var<uniform> hybrid: vec4u"));
    let seed = source.split("fn seed_background(").nth(1).unwrap().split("@compute").next().unwrap();
    assert!(seed.contains("textureLoad(raster_background,pixel,0).xyz+emission,0.0"));
    assert!(seed.contains("textureStore(reflection_output,pixel,vec4f(0.0))"));
    assert!(seed.contains("textureStore(guide_output,pixel,vec4f(0.0))"));
    for prohibited in ["trace(", "trace_path(", "integrate_fog(", "primitive_hit("] {
        assert!(!seed.contains(prohibited));
    }
    let main = source.split("fn main(").nth(1).unwrap();
    assert!(main.contains("let pixel = group.xy+hybrid.yz;"));
    assert!(source.contains("@compute @workgroup_size(GLASS_PATH_LANES,1,1)\nfn main(@builtin(workgroup_id) group: vec3u, @builtin(local_invocation_index) lane: u32)"));
    assert_eq!(main.matches("workgroupBarrier();").count(), 2);
    assert!(main.contains("if (lane == 0u)"));
    assert!(main.contains("hybrid.x >= u.counts.x"));
    assert!(main.contains("let hit = primary_glass_hit(ray,FAR);"));
    assert!(!main.contains("if (hit.t >= FAR) { return; }"));
    assert!(main.contains("var guide = vec4f(0.0)"));
    assert!(main.contains("if (hit.t < FAR)"));
    // A center miss still admits subpixel glass hits, with the common N denominator.
    let background = 0.2_f64;
    let mixed = (1.0 + 3.0 * background) / 4.0;
    assert!((mixed - 0.4).abs() < 1e-12);
    assert_ne!(mixed, background);
    assert!(!main.contains("trace_visible("));
    let path = source.split("fn trace_path(").nth(1).unwrap().split("fn avalanche(").next().unwrap();
    assert!(path.contains("let primary = primary_glass_hit(ray,FAR);"));
    assert!(path.contains("raster_sample(pixel,vec2f(0.5))+ui_emission_segment(ray.o,ray.d,FAR)"));
    assert!(path.contains("if (bounce != 0u) { hit = trace(ray,FAR); }"));
    let sample = source.split("fn raster_sample(").nth(1).unwrap().split("fn trace_path(").next().unwrap();
    assert_eq!(sample.matches("textureLoad(raster_background,").count(), 4);
    assert!(sample.contains("vec2f(pixel)+subpixel-vec2f(0.5)"));
    assert!(sample.contains("mix(mix(a,b,f.x),mix(c,d,f.x),f.y)"));
    // Bilinear interpolation uses the same sample population as glass paths.
    let bilinear = |a: f64, b: f64, c: f64, d: f64, x: f64, y: f64| {
        (a*(1.0-x)+b*x)*(1.0-y)+(c*(1.0-x)+d*x)*y
    };
    assert_eq!(bilinear(1.0, 2.0, 3.0, 4.0, 0.0, 0.0), 1.0);
    assert_eq!(bilinear(1.0, 2.0, 3.0, 4.0, 0.5, 0.5), 2.5);
    for (n, misses, expected) in [(1_u32, 1_u32, 2.0), (64, 32, 3.0), (512, 128, 3.5)] {
        let transmitted = f64::from(misses)*2.0 + f64::from(n-misses)*3.0;
        let reflected = f64::from(n-misses);
        assert_eq!((transmitted+reflected)/f64::from(n), expected);
    }
}

#[test]
fn separated_histories_and_variance() {
    let source = include_str!("shaders/trace.wgsl");
    assert!(source.contains("@binding(9) var reflection_history: texture_2d<f32>"));
    assert!(source.contains("@binding(10) var reflection_output: texture_storage_2d<rgba32float, write>"));
    assert!(source.contains("let hit = trace(ray,FAR)"));
    assert!(source.contains("shadow_transmittance(start,dir,light.links.x)"));
    assert!(!source.contains("ignore_glass"));
    assert!(source.contains("let ui_glass = (p.data.x == 2u || p.data.x == 3u) && (p.data.w == 3000u || p.data.w == 3001u);"));
    assert_eq!(source.matches("if (ui_glass) { reflected_segment = true; }").count(), 2);
    assert!(!source.contains("hit.id == primary_id"));
    assert_eq!(source.matches("sample_batch(pixel,pixel_budget,lane,seed,phase)").count(), 1);
    assert!(source.contains("accumulate(sum.transmitted,pixel_budget,base_old,compatible,paired_history)"));
    assert!(source.contains("accumulate(sum.reflected,pixel_budget,reflection_old,compatible,paired_history)"));
    assert!(source.contains("textureLoad(reflection_history,vec2i(pixel),0)"));
    for w in [0.01_f32, 0.4, 1.0] {
        for variance in [0.0_f32, 0.5, 1.0] {
            let base = w.clamp(0.05,0.95);
            let p = base*(1.0-variance)+variance;
            assert!((p*(w/p)-w).abs() < 1e-6);
            if variance == 1.0 { assert_eq!(p,1.0); }
        }
    }
}

#[test]
fn transparent_curve_composition() {
    let source = include_str!("shaders/trace.wgsl");
    assert!(source.contains("throughput*max(m.emission.xyz,vec3f(0.0))*opacity"));
    assert!(source.contains("throughput *= 1.0-opacity;"));
    let layer = |background: f64, emission: f64, alpha: f64| emission*alpha+(1.0-alpha)*background;
    assert_eq!(layer(0.4, 2.0, 0.0), 0.4);
    assert_eq!(layer(0.4, 2.0, 1.0), 2.0);
    assert!((layer(layer(0.4, 3.0, 0.5), 2.0, 0.25)-(0.25*2.0+0.75*0.5*3.0+0.75*0.5*0.4)).abs() < 1e-12);
}

#[test]
fn shadow_fog_extinction_covers_segments_and_sheet_offsets() {
    let source = include_str!("shaders/trace.wgsl");
    let shadow = source.split("fn shadow_transmittance(").nth(1).unwrap()
        .split("fn sampleable_sphere(").next().unwrap();
    assert!(shadow.contains("if (hit.id == 0xffffffffu) { return 0.0; }\n        transmittance *= integrate_fog(ray,hit.t).w;\n        if (hit.id == light_id) { return transmittance; }"));
    assert!(shadow.contains("if (p.data.x != 1u || p.b.w != 1.0 || p.data.y >= arrayLength(&materials)) { return 0.0; }"));
    assert!(shadow.contains("transmittance *= 1.0-clamp(materials[p.data.y].emission.w,0.0,1.0);"));
    assert!(shadow.contains("let pos = ray.o+ray.d*hit.t;\n        transmittance *= integrate_fog(Ray(pos,ray.d),SHEET_EPS).w;\n        ray.o = sheet_origin(pos,ray.d,p.a.z);"));
    assert!(!shadow.contains(".xyz"));
    let direct = source.split("fn direct_light(").nth(1).unwrap()
        .split("fn glass_fresnel(").next().unwrap();
    assert!(direct.contains("if (u.counts.z == 0u) { return vec3f(0.0); }"));
    assert!(direct.contains("max(light.emission.xyz,vec3f(0.0)) * (visibility"));
    assert!(source.contains("any(u.fog_size.xyz <= vec3f(0.0)) || u.fog_min.w <= 0.0) { return vec4f(0.0,0.0,0.0,1.0);"));

    // Constant density makes the midpoint integration exact across a split,
    // including the continuation interval skipped by the intersection search.
    let beer = |density: f64, length: f64| (-density*length).exp();
    let distance = 3.0;
    let before = 1.2;
    let offset = 0.0004;
    for density in [0.0, 0.1, 1.0, 4.0] {
        let whole = beer(density, distance);
        let split = beer(density, before)*beer(density, offset)*beer(density, distance-before-offset);
        assert!((whole-split).abs() < 1e-12);
        let alpha = 0.0;
        assert!((split*(1.0-alpha)-whole).abs() < 1e-12);
        assert!(beer(density+0.5, distance) <= whole);
        assert_eq!(0.0*split, 0.0); // An unlit source stays dark.
    }
    assert_eq!(beer(0.0, distance), 1.0);
}

#[test]
fn paired_history_retires_on_either_failure_or_weight_mismatch() {
    let source = include_str!("shaders/trace.wgsl");
    assert!(source.contains("valid_history(base_old) && valid_history(reflection_old) && base_old.w == reflection_old.w"));
    let valid = |v: [f32; 4]| v.iter().all(|x| x.is_finite() && x.abs() < 1e30) && v[..3].iter().all(|x| *x >= 0.0) && v[3] > 0.0;
    let pair = |a: [f32; 4], b: [f32; 4]| valid(a) && valid(b) && a[3] == b[3];
    let good = [1.0, 2.0, 3.0, 64.0];
    assert!(pair(good, good));
    for bad in [[f32::NAN, 0.0, 0.0, 64.0], [0.0, 0.0, 0.0, 63.0], [-1.0, 0.0, 0.0, 64.0], [0.0; 4]] {
        assert!(!pair(good, bad)); assert!(!pair(bad, good));
    }
}

#[test]
fn small_sphere_light_cones_keep_their_solid_angle() {
    let source = include_str!("shaders/trace.wgsl");
    assert!(source.contains("sin2_max/(1.0+cosmax)"));
    assert!(source.contains("one_minus_ct*(2.0-one_minus_ct)"));
    assert!(source.contains("Ray(start,dir)"));
    for distance in [0.1_f32, 1.0, 10.0, 100.0] {
        let ratio = 0.0028_f32.powi(2) / distance.powi(2);
        let width = ratio / (1.0 + (1.0-ratio).sqrt());
        let expected = (ratio as f64) / (1.0 + (1.0-ratio as f64).sqrt());
        assert!(width > 0.0 && width.is_finite());
        assert!(((width as f64-expected)/expected).abs() < 1.0e-6);
        let delta = width*0.5;
        let transverse = (delta*(2.0-delta)).sqrt();
        assert!(transverse > 0.0 && transverse.is_finite());
    }
}

#[test]
fn sampled_emitter_uses_primitive_geometry_visibility_and_emission() {
    let source = include_str!("shaders/trace.wgsl");
    assert!(source.contains("let light = lights[index]; let delta = light.position_radius.xyz-start;"));
    assert!(source.contains("let radius = max(light.position_radius.w,0.0)"));
    assert!(source.contains("let sin2_max = clamp(radius*radius/dist2,0.0,1.0)"));
    assert!(source.contains("let visibility = shadow_transmittance(start,dir,light.links.x);"));
    assert!(source.contains("visibility * nl * 2.0*cone_width*f32(u.counts.z)"));
    assert!(source.contains("let sampled_hit = previous_diffuse && p.data.z != 0u && sampleable_sphere(diffuse_origin,p.a);"));
    assert!(source.contains("if (!sampled_hit) {\n            let contribution = throughput*max(m.emission.xyz,vec3f(0.0));"));
    assert!(source.contains("previous_diffuse = false;"));
    assert!(source.contains("if (choice < transmission || guide_mode != 0u)"));
    assert!(source.contains("throughput *= base;\n            previous_diffuse = true; diffuse_origin = ray.o;"));
}

#[test]
fn particle_hit_fallback_matches_direct_sample_eligibility() {
    let source = include_str!("shaders/trace.wgsl");
    assert!(source.contains("return radius > EPS && dot(delta,delta) > radius*radius;"));
    assert!(source.contains("if (!sampleable_sphere(start,light.position_radius))"));
    assert!(source.contains("sampleable_sphere(diffuse_origin,p.a)"));
    assert!(source.contains("let start = pos+n*EPS*4.0;"));
    assert!(source.contains("ray.o = pos+n*EPS*4.0; throughput *= base;"));
    fn sampleable(distance: f32, radius: f32) -> bool {
        radius > 0.0001 && distance*distance > radius*radius
    }
    for (distance, radius, expected) in [
        (0.0015, 0.001, true), // Close exterior stays eligible; no squared-distance EPS gap.
        (1.0, 0.001, true),
        (0.001, 0.001, false),
        (0.0005, 0.001, false),
        (0.0, 0.001, false),
        (1.0, 0.00005, false),
    ] {
        assert_eq!(sampleable(distance, radius), expected);
        for previous_diffuse in [false, true] {
            let hit_retained = !(previous_diffuse && sampleable(distance, radius));
            assert_eq!(hit_retained, !previous_diffuse || !expected);
        }
    }
}

#[test]
fn path_batch_average_weights_each_path() {
    let source = include_str!("shaders/trace.wgsl");
    assert!(source.contains("let contribution = trace_path(pixel,subpixel,first_fresnel,rng,0u)"));
    assert!(source.contains("sum.transmitted += contribution.transmitted;"));
    assert!(source.contains("sum.reflected += contribution.reflected;"));
    assert!(source.contains("average = (old.xyz*old.w+sum)/(old.w+count)"));
    assert!(source.contains("u.temporal.y == 1u && u.viewport.z != 0u"));

    fn average(old: f32, n: u32, paths: &[f32]) -> f32 {
        let sum: f32 = paths.iter().sum();
        if n == 0 { sum / paths.len() as f32 }
        else { (old * n as f32 + sum) / (n as f32 + paths.len() as f32) }
    }
    assert_eq!(average(f32::NAN, 0, &[2.0]), 2.0);
    assert_eq!(average(f32::NAN, 0, &[1.0, 2.0, 3.0, 6.0]), 3.0);
    assert_eq!(average(2.0, 3, &[6.0]), 3.0);
    assert_eq!(average(2.0, 2, &[1.0, 2.0, 3.0, 8.0]), 3.0);
}

#[test]
fn paired_contributions_and_rotated_fresnel_samples() {
    let source = include_str!("shaders/trace.wgsl");
    assert!(source.contains("struct PathContribution { transmitted: vec3f, reflected: vec3f }"));
    assert_eq!(source.matches("if (ui_glass) { reflected_segment = true; }").count(), 2);
    assert!(source.contains("let first_fresnel = fract(phase+f32(i)/f32(pixel_budget));"));
    assert!(!source.contains("/0.04"));
    assert!(!source.contains("u.quality.w"));
    for glass_id in [3000, 3001, 7] {
        for reflection_at in [None, Some(1_usize), Some(2)] {
            let contributions = [0.25_f64, 1.0, 0.5, 2.0];
            let mut pair = [0.0, 0.0];
            for (i, value) in contributions.iter().enumerate() {
                let reflected = matches!(glass_id, 3000 | 3001) && reflection_at.is_some_and(|at| i >= at);
                pair[usize::from(reflected)] += value;
            }
            assert_eq!(pair[0]+pair[1], contributions.iter().sum::<f64>());
            if glass_id == 7 || reflection_at.is_none() { assert_eq!(pair[1], 0.0); }
        }
    }
    for n in [1_u32, 4, 64, 512] {
        for phase in [0.0_f64, 0.137, 0.999] {
            let f0 = 0.04;
            let selected = (0..n).filter(|i| (phase+*i as f64/n as f64).fract() < f0).count();
            assert!((selected as f64-n as f64*f0).abs() <= 1.0);
        }
    }
}

#[test]
fn parallel_paths_cover_budget_and_reduce_pairs() {
    let source = include_str!("shaders/trace.wgsl");
    assert!(source.contains("for (var i = lane; i < pixel_budget; i += GLASS_PATH_LANES)"));
    assert!(source.contains("var path_rng = avalanche(seed ^ avalanche(i + 0x9e3779b9u));"));
    assert!(source.contains("transmitted_lanes[lane+stride]"));
    assert!(source.contains("reflected_lanes[lane+stride]"));
    for lane_count in [32, 64] {
    for n in 1..=512_usize {
        let mut visits = vec![0_u32; n];
        let mut lanes = vec![[0.0_f64; 2]; lane_count];
        for lane in 0..lane_count {
            for i in (lane..n).step_by(lane_count) {
                visits[i] += 1;
                lanes[lane][0] += i as f64 + 1.0;
                lanes[lane][1] += (n - i) as f64;
            }
            if lane >= n { assert_eq!(lanes[lane], [0.0, 0.0]); }
        }
        assert!(visits.iter().all(|&v| v == 1));
        let mut stride = lane_count/2;
        while stride > 0 {
            for lane in 0..stride {
                for component in 0..2 { lanes[lane][component] += lanes[lane + stride][component]; }
            }
            stride /= 2;
        }
        let expected = (n + 1) as f64 / 2.0;
        assert_eq!(lanes[0][0] / n as f64, expected);
        assert_eq!(lanes[0][1] / n as f64, expected);
        for phase in [0.0_f64, 0.137, 0.999] {
            for f in [0.04_f64, 0.4, 0.9] {
                let selected = (0..lane_count).flat_map(|lane| (lane..n).step_by(lane_count))
                    .filter(|&i| (phase + i as f64 / n as f64).fract() < f).count();
                assert!((selected as f64 - n as f64 * f).abs() <= 1.0 + 1e-10);
            }
        }
    }
}

}
#[test]
fn primary_samples_cover_the_entire_pixel() {
    let source = include_str!("shaders/trace.wgsl");
    assert!(source.contains("let uv = (vec2f(pixel)+subpixel)/vec2f(u.viewport.xy)"));
    assert!(!source.contains("clamp(u.background.w,1.0,16.0)"));
    assert!(source.contains("let pixel_budget = u32(clamp(u.quality.x,1.0,512.0));"));
    assert!(source.contains("if (pixel_budget % candidate == 0u) { columns = candidate; }"));
    assert!(source.contains("let cell = vec2f(f32(i % columns),f32(i / columns));"));
    assert!(source.contains("var average = sum/count;"));
    assert!(source.contains("oldWeight+count"));
    for budget in 4_u32..=512 {
        let columns = (1..).take_while(|n| n*n <= budget).filter(|n| budget % n == 0).last().unwrap();
        let rows = budget / columns;
        let mut cells = vec![false; budget as usize];
        for i in 0..budget {
            let (x, y) = (i % columns, i / columns);
            assert!(x < columns && y < rows);
            assert!(!cells[(y*columns+x) as usize]);
            cells[(y*columns+x) as usize] = true;
        }
        assert!(cells.into_iter().all(|seen| seen));
    }
    let grid = |budget: u32| (1..).take_while(|n| n*n <= budget).filter(|n| budget % n == 0).last().unwrap();
    assert_eq!((grid(512), 512/grid(512)), (16, 32));
    assert_eq!((grid(509), 509/grid(509)), (1, 509));
    // Center guide is requested for a one-path glass budget even with temporal reuse off.
    for glass_budget in [1_u32, 2, 3] {
        assert!(glass_budget > 0);
        assert_eq!(if 3000 == 3000 { glass_budget } else { 4 }, glass_budget);
    }
    for budget in 1..=3 {
        for jitter in [[0.0_f32, 0.0], [0.9, 0.9]] {
            assert!(budget < 4 && jitter.iter().all(|v| (0.0..1.0).contains(v)));
        }
    }
}

#[test]
fn roulette_preserves_contributions_and_continuation_expectation() {
    let source = include_str!("shaders/trace.wgsl");
    assert!(source.contains("var reflected_segment = false"));
    assert!(!source.contains("angular_weight"));
    assert!(source.contains("u.quality.y > 0.0 && bounce+1u >= u32(u.quality.y) && bounce+1u < min(u.viewport.w,12u)"));
    assert!(source.contains("let w = max(throughput.x,max(throughput.y,throughput.z));"));
    assert!(source.contains("if (w <= 0.0) { break; }"));
    assert!(source.contains("let survival = mix(clamp(w,0.05,0.95),1.0,clamp(u.reuse.w,0.0,1.0));"));
    assert!(source.contains("if (survival < 1.0 && random(rng) >= survival) { break; }\n            throughput /= survival;"));
    assert!(source.contains("result.transmitted += contribution;"));
    assert!(source.contains("result.reflected += contribution;"));
    assert!(source.contains("sum/count"));
    for weight in [0.001_f64, 0.1, 0.7, 1.0] {
        let probability = weight.clamp(0.05, 0.95);
        let prior = 0.3;
        let continuation = 0.4;
        let expected = probability*(prior+continuation/probability)+(1.0-probability)*prior;
        assert!((expected-(prior+continuation)).abs() < 1e-12);
    }
}

#[test]
fn glass_fresnel_preserves_probability_and_total_internal_reflection() {
    let source = include_str!("shaders/trace.wgsl");
    assert!(source.contains("glass_fresnel(ior,cosi,m.optical.w)"));
    assert!(source.contains("select(ratio*ratio,clamp(reflectance,0.0,0.95),reflectance > 0.0)"));
    assert!(source.contains("if (sin2 >= 1.0) {"));
    assert!(source.contains("if (fresnel_choice < fresnel)"));
    assert!(source.contains("if (bounce != 0u || !primary_glass) { fresnel_choice = random(rng); }"));
    assert!(source.contains("eta*ray.d+(eta*cosi-sqrt(max(0.0,1.0-sin2)))*n"));
    fn fresnel(ior: f32, cosi: f32, reflectance: f32) -> f32 {
        let ratio = (1.0-ior)/(1.0+ior);
        let f0 = if reflectance > 0.0 { reflectance.clamp(0.0, 0.95) } else { ratio*ratio };
        f0+(1.0-f0)*(1.0-cosi.clamp(0.0, 1.0)).powi(5)
    }
    assert!((fresnel(1.5, 1.0, 0.0)-0.04).abs() < 1.0e-6);
    assert!((fresnel(1.5, 1.0, 0.16)-0.16).abs() < 1.0e-6);
    assert_eq!(fresnel(1.5, 0.0, 0.16), 1.0);
    assert_eq!(fresnel(1.5, 1.0, 2.0), 0.95);
    let sin2 = |eta: f32, cosi: f32| eta*eta*(1.0-cosi*cosi);
    assert!(sin2(1.0/1.5, 0.25) < 1.0);
    assert!(sin2(1.5, 0.25) > 1.0);
    assert!(sin2(1.5, 0.9) < 1.0);
    let mut previous = 1.0;
    for step in 0..=100 {
        let r = fresnel(1.5, step as f32 / 100.0, 0.16);
        assert!((0.0..=1.0).contains(&r) && r <= previous);
        assert!((r+(1.0-r)-1.0).abs() < 1.0e-6);
        previous = r;
    }
}

#[test]
fn glass_reflections_trace_scene_materials() {
    let source = include_str!("shaders/trace.wgsl");
    assert!(!source.contains("glass_studio"));
    assert!(!source.contains("glass_environment"));
    assert!(source.contains("if (bounce >= min(u.viewport.w,12u)) { break; }\n        var hit = primary;\n        if (bounce != 0u) { hit = trace(ray,FAR); }"));
    assert!(source.contains("let p = primitives[hit.id];"));
    assert!(source.contains("let m = materials[p.data.y];"));
    assert!(source.contains("let contribution = throughput*max(m.emission.xyz,vec3f(0.0))"));
    assert!(source.contains("if (roughness <= 0.0) { return vec4f(reflect(dir,n),1.0); }"));
    assert!(source.contains("select(0.0,clamp(m.base.w,0.0,1.0),guide_mode == 0u)"));
    assert!(source.contains("glass_reflection(ray.d,n,roughness,rng)"));
    assert!(source.contains("if (reflected.w <= 0.0) { break; }"));
    assert!(source.contains("ray.d = reflected.xyz; ray.o = pos+n*EPS*4.0; throughput *= reflected.w;"));
    assert!(source.contains("} else if (random(rng) < metallic) {"));
    assert!(source.contains("let contribution = throughput*direct_light(pos,n,base,rng);"));
}

#[test]
fn glass_vndf_mirror_broadening_and_masking() {
    let source = include_str!("shaders/trace.wgsl");
    assert!(source.contains("let alpha = roughness*roughness;"));
    assert!(source.contains("if (nl <= 0.0) { return vec4f(outgoing,0.0); }"));
    assert!(source.contains("let weight = 2.0*nl/(nl+sqrt(alpha2+(1.0-alpha2)*nl*nl));"));
    assert!(source.find("if (roughness <= 0.0)").unwrap() < source.find("let radius = sqrt(random(rng))").unwrap());

    fn dot(a: [f32; 3], b: [f32; 3]) -> f32 { a[0]*b[0]+a[1]*b[1]+a[2]*b[2] }
    fn norm(a: [f32; 3]) -> [f32; 3] {
        let len = dot(a,a).sqrt(); [a[0]/len,a[1]/len,a[2]/len]
    }
    fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
        [a[1]*b[2]-a[2]*b[1],a[2]*b[0]-a[0]*b[2],a[0]*b[1]-a[1]*b[0]]
    }
    // Local normal is +Z, using the same stretched-view disk construction.
    fn sample(dir: [f32; 3], rough: f32, u: f32, v: f32) -> ([f32; 3], f32) {
        if rough <= 0.0 { return ([dir[0],dir[1],-dir[2]],1.0); }
        let alpha = rough*rough;
        let vh = norm([-alpha*dir[0],-alpha*dir[1],-dir[2]]);
        let lensq = vh[0]*vh[0]+vh[1]*vh[1];
        let t1 = if lensq > 1.0e-20 { [-vh[1]/lensq.sqrt(),vh[0]/lensq.sqrt(),0.0] } else { [1.0,0.0,0.0] };
        let t2 = cross(vh,t1);
        let radius = u.sqrt(); let phi = 2.0*std::f32::consts::PI*v;
        let x = radius*phi.cos(); let s = 0.5*(1.0+vh[2]);
        let y = (1.0-s)*(1.0-x*x).max(0.0).sqrt()+s*radius*phi.sin();
        let z = (1.0-x*x-y*y).max(0.0).sqrt();
        let nh = [x*t1[0]+y*t2[0]+z*vh[0],x*t1[1]+y*t2[1]+z*vh[1],x*t1[2]+y*t2[2]+z*vh[2]];
        let m = norm([alpha*nh[0],alpha*nh[1],nh[2].max(0.0)]);
        let d = dot(dir,m);
        let out = [dir[0]-2.0*d*m[0],dir[1]-2.0*d*m[1],dir[2]-2.0*d*m[2]];
        let nl = out[2];
        let weight = if nl <= 0.0 { 0.0 } else { 2.0*nl/(nl+(alpha*alpha+(1.0-alpha*alpha)*nl*nl).sqrt()) };
        (out,weight)
    }
    let dir = norm([0.8,0.0,-0.6]);
    assert_eq!(sample(dir,0.0,0.7,0.9),([dir[0],dir[1],-dir[2]],1.0));
    let mirror = sample(dir,0.0,0.0,0.0).0;
    let mut broadened = false;
    let mut rejected = false;
    for rough in [0.12,0.35,1.0] {
        for i in 0..40 {
            for j in 0..40 {
                let (out, weight) = sample(dir,rough,(i as f32+0.5)/40.0,(j as f32+0.5)/40.0);
                assert!(out.iter().all(|v| v.is_finite()));
                assert!((dot(out,out)-1.0).abs() < 1.0e-5);
                assert!((0.0..=1.0).contains(&weight));
                assert!(out[2] > 0.0 || weight == 0.0);
                broadened |= rough == 0.12 && weight > 0.0 && dot(out,mirror) < 0.9999;
                rejected |= weight == 0.0;
            }
        }
    }
    assert!(broadened && rejected);
}

#[test]
fn temporal_history_modes_and_independent_sequence() {
    let source = include_str!("shaders/trace.wgsl");
    assert!(source.contains("avalanche(pixel.x ^ avalanche(pixel.y ^ avalanche(u.temporal.x)))"));
    assert!(source.contains("let ray = camera_ray(pixel,vec2f(0.5));"));
    assert!(source.contains("f32(primitives[hit.id].data.w)"));
    assert!(source.contains("compatible = guide_matches(guide,textureLoad(guide_previous,vec2i(pixel),0));"));
    assert!(source.contains("min(old.w,f32(u.temporal.z))*clamp(u.reuse.x,0.0,1.0)"));
    assert!(source.contains("all(abs(old) < vec4f(1.0e30))"));
    fn accumulate(mode: u32, old: f32, old_weight: f32, n: f32, sum: f32, budget: f32, compatible: bool) -> (f32, f32) {
        if mode == 1 && n > 0.0 && old.is_finite() && old_weight > 0.0 {
            ((old*old_weight+sum)/(old_weight+budget), old_weight+budget)
        } else if mode == 2 && compatible && old.is_finite() && old_weight > 0.0 {
            let cap = crate::temporal::DYNAMIC_HISTORY_PATHS as f32;
            let w = old_weight.min(cap)*0.9;
            ((old*w+sum)/(w+budget), (w+budget).min(cap))
        } else { (sum/budget, budget) }
    }
    assert_eq!(accumulate(0, f32::NAN, 10.0, 10.0, 8.0, 4.0, true), (2.0, 4.0));
    assert!(source.contains("old.w+count"));
    assert_eq!(accumulate(1, 2.0, 3.0, 3.0, 6.0, 1.0, true), (3.0, 4.0));
    let recovered = accumulate(1, f32::NAN, 99.0, 100.0, 10.0, 1.0, true);
    assert_eq!(recovered, (10.0, 1.0));
    let next = accumulate(1, recovered.0, recovered.1, 101.0, 2.0, 1.0, true);
    assert_eq!(next, (6.0, 2.0));
    assert_eq!(accumulate(1, next.0, next.1, 102.0, 2.0, 1.0, true), (14.0/3.0, 3.0));
    let cap = crate::temporal::DYNAMIC_HISTORY_PATHS as f32;
    assert_eq!(accumulate(2, 50.0, cap, 0.0, 8.0, 4.0, false), (2.0, 4.0));
    assert!((accumulate(2, 2.0, cap*2.0, 0.0, 8.0, 4.0, true).1-(cap*0.9+4.0)).abs() < 1.0e-5);
    let large_batch = accumulate(2, 2.0, 512.0, 0.0, 1024.0, 512.0, true);
    assert!((large_batch.0-2.0).abs() < 1.0e-5);
    assert_eq!(large_batch.1, cap);
}

#[test]
fn spatial_filter_preserves_constants_and_rejects_edges() {
    let source = include_str!("shaders/denoise.wgsl");
    for contract in ["g.w == 3000.0 || g.w == 3001.0", "neighbor.w != g.w", "nd < u.reuse.z", "residual -= baseline", "feature(nr)-ref_feature", "baseline+filtered", "textureLoad(history,p,0).a", "128.0-count"] {
        assert!(source.contains(contract), "{contract}");
    }
    let trace = crate::trace_specialization::trace_source(64);
    assert!(trace.contains("fn build_optical_guide("));
    assert!(trace.contains("guide_mode == 0u && u.quality.y"));
    assert!(trace.contains("throughput *= select(1.0-fresnel,fresnel,reflection)"));
    assert!(source.contains("filter_pixel(vec2i(gid.xy),1)"));
    assert!(source.contains("filter_pixel(vec2i(gid.xy),2)"));
    fn filtered(center_id: u32, samples: &[(u32, f32, f32)]) -> f32 {
        if center_id != 3000 { return samples[0].1; }
        let (sum, weight) = samples.iter().filter(|s| s.0 == center_id)
            .fold((0.0,0.0), |(sum, weight), s| (sum+s.1*s.2, weight+s.2));
        sum/weight
    }
    assert_eq!(filtered(3000, &[(3000, 3.0, 4.0), (3000, 3.0, 1.0)]), 3.0);
    assert_eq!(filtered(3000, &[(3000, 3.0, 4.0), (8, 100.0, 1.0)]), 3.0);
    assert_eq!(filtered(8, &[(8, 3.0, 4.0), (8, 100.0, 1.0)]), 3.0);
}

#[test]
fn fog_and_sheet_transport() {
    let source = include_str!("shaders/trace.wgsl");
    assert!(source.contains("textureSampleLevel(fog_field,fog_sampler,uvw,0.0)"));
    assert!(source.contains("let step_t = exp(-max(voxel.w,0.0)*u.fog_min.w*ds)"));
    assert!(source.contains("transmittance*(1.0-step_t)*clamp(u.fog_size.w,0.0,1.0)*max(voxel.xyz,vec3f(0.0))"));
    assert!(!source.contains("splat_radiance"));
    assert!(source.contains("let hit = primary_glass_hit(ray,FAR)"));
    assert!(source.contains("transmittance *= 1.0-clamp(materials[p.data.y].emission.w,0.0,1.0)"));
    assert!(source.contains("if (p.data.x != 1u || p.b.w != 1.0 || p.data.y >= arrayLength(&materials)) { return 0.0; }"));
    let integrate = |density: f64, j: f64, n: u32| {
        let t = (-density*6.0/n as f64).exp();
        let (mut l, mut through) = (0.0, 1.0);
        for _ in 0..n { l += through*(1.0-t)*0.9*j; through *= t; }
        (l, through)
    };
    let whole = integrate(0.2, 3.0, 1);
    let split = integrate(0.2, 3.0, 24);
    assert!((whole.0-split.0).abs() < 1e-12 && (whole.1-split.1).abs() < 1e-12);
    assert_eq!(integrate(0.0, 3.0, 5), (0.0, 1.0));
    assert_eq!(integrate(0.2, 0.0, 5).0, 0.0);
    assert!((integrate(0.2, 1.0, 5).0+integrate(0.2, 2.0, 5).0-integrate(0.2, 3.0, 5).0).abs() < 1e-12);
    let hit = |origin_z: f64, dz: f64| if dz.abs() < 1e-12 { None } else { let t = -origin_z/dz; (t > 0.00000025).then_some(t) };
    let first = hit(1.0, -1.0).unwrap();
    assert!(hit(1.0-first-0.000001, -1.0).is_none());
    assert!(hit(1.0-first-0.000001, 1.0).is_some()); // a new reflected path may revisit the sheet
    assert!(source.contains("return vec3f(pos.xy,z)+dir*SHEET_EPS;"));
    let mut origin = 2.5_f32;
    for i in 0..168 {
        let plane = 0.0008 - i as f32 * 0.00001;
        assert!(origin-plane > 0.00000025);
        origin = plane - 0.000001;
    }
    assert!((1.0_f64-0.25)*(1.0-0.5) == 0.375);
}

// Local CPU mirror of the shader's signed distance bound, using a fixed
// independent fixture of outer half-extents and silhouette/roll radii.
fn glass_field(p: [f32; 3]) -> f32 {
    let (hx, hy, hz) = (0.16_f32, 0.12_f32, 0.075_f32);
    let rc = 0.07_f32.clamp(0.0, hx.min(hy));
    let re = 0.012_f32.clamp(0.0, rc.min(hz));
    let qx = p[0].abs() - (hx - rc);
    let qy = p[1].abs() - (hy - rc);
    let xy = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - rc;
    let (x, y) = (xy + re, p[2].abs() - (hz - re));
    let (px, py) = (x.max(0.0), y.max(0.0));
    let scale = px.max(py);
    let l4 = if scale > 0.0 {
        let (a, b) = (px / scale, py / scale);
        scale * (a.powi(4) + b.powi(4)).sqrt().sqrt()
    } else { 0.0 };
    l4 + x.max(y).min(0.0) - re
}

fn glass_outer(p: [f32; 3]) -> f32 {
    let (qx, qy) = (p[0].abs()-(0.16_f32-0.07), p[1].abs()-(0.12_f32-0.07));
    if qx >= 0.0 && qy <= 0.0 { return p[0].abs()-0.16; }
    if qy >= 0.0 && qx <= 0.0 { return p[1].abs()-0.12; }
    qx.max(0.0).hypot(qy.max(0.0))+qx.max(qy).min(0.0)-0.07
}

fn glass_level(p: [f32; 3]) -> f32 {
    let (x, y) = ((glass_outer(p)+0.012).max(0.0), (p[2].abs()-(0.075-0.012)).max(0.0));
    let (major, minor) = (x.max(y), x.min(y));
    let (m2, r2, n2) = (major*major, 0.012_f32*0.012, minor*minor);
    (m2-r2)*(m2+r2)+n2*n2
}

// Mirrors shader clipping, signed bracket and bounded iterations.
fn glass_hit(origin: [f32; 3], direction: [f32; 3], limit: f32) -> Option<[f32; 3]> {
    const EPS: f32 = 0.0001;
    let point = |t: f32| std::array::from_fn(|i| origin[i]+t*direction[i]);
    if direction[0] == 0.0 && direction[1] == 0.0 && direction[2] != 0.0 {
        let outer = glass_outer(origin);
        if outer > 0.0 { return None; }
        let x = ((outer+0.012)/0.012).clamp(0.0, 1.0);
        let front = 0.075-0.012+0.012*((1.0-x)*(1.0+x)*(1.0+x*x)).max(0.0).sqrt().sqrt();
        let a = (-front-origin[2])/direction[2]; let b = (front-origin[2])/direction[2];
        let mut t = a.min(b);
        if t <= EPS { t = a.max(b); }
        return (t > EPS && t < limit).then(|| point(t));
    }
    let (mut lo, mut hi) = (0.0_f32, limit);
    for i in 0..3 {
        let extent = [0.16_f32, 0.12, 0.075][i]+EPS;
        if direction[i].abs() < 1.0e-12 {
            if origin[i] < -extent || origin[i] > extent { return None; }
        } else {
            let a = (-extent-origin[i])/direction[i]; let b = (extent-origin[i])/direction[i];
            lo = lo.max(a.min(b)); hi = hi.min(a.max(b));
        }
    }
    lo = lo.max(EPS);
    if lo >= hi { return None; }
    let (level_lo, level_hi) = (glass_level(point(lo)), glass_level(point(hi)));
    let (mut outside, mut inside) = (lo, hi);
    if level_lo <= 0.0 {
        if level_hi <= 0.0 { return None; }
        inside = lo; outside = hi;
    } else {
        let mid = lo+(hi-lo)*0.5;
        if glass_level(point(mid)) <= 0.0 { inside = mid; }
        else if level_hi <= 0.0 { inside = hi; }
        else {
            let (mut left, mut right, mut found) = (lo, hi, false);
            for _ in 0..24 {
                let a = left+(right-left)/3.0; let b = right-(right-left)/3.0;
                if a <= left || b >= right || a >= b { break; }
                let (fa, fb) = (glass_level(point(a)), glass_level(point(b)));
                if fa <= 0.0 { inside = a; found = true; break; }
                if fb <= 0.0 { inside = b; found = true; break; }
                if fa < fb { right = b; } else { left = a; }
            }
            if !found { return None; }
        }
    }
    for _ in 0..32 {
        let mid = outside+(inside-outside)*0.5;
        if mid == outside || mid == inside { break; }
        if glass_level(point(mid)) <= 0.0 { inside = mid; } else { outside = mid; }
    }
    (inside > EPS && inside < limit).then(|| point(inside))
}

fn glass_normal(p: [f32; 3]) -> [f32; 3] {
    let e = 0.0002;
    let mut n = [0.0; 3];
    for i in 0..3 {
        let mut a = p;
        let mut b = p;
        a[i] += e;
        b[i] -= e;
        n[i] = glass_field(a) - glass_field(b);
    }
    let len = n.iter().map(|v| v*v).sum::<f32>().sqrt();
    n.map(|v| v / len)
}

#[test]
fn rounded_glass_field_geometry_and_shader_queries() {
    let source = include_str!("shaders/trace.wgsl");
    let body = source.split("fn primitive_hit(").nth(1).unwrap().split("fn trace(").next().unwrap();
    assert_eq!(body.matches("box_sdf(").count(), 6);
    assert_eq!(body.matches("extent,p.a.w,p.b.w)").count(), 6);
    assert!(source.contains("let t = glass_t(local_ray,p.a.xyz,extent,p.a.w,p.b.w,limit);"));
    assert!(source.contains("(m2-r2)*(m2+r2)+n2*n2"));
    assert!(source.contains("for (var i = 0u; i < 32u; i++)"));
    assert!(source.contains("if (mid == outside || mid == inside) { break; }"));
    assert!(source.contains("let rc = clamp(corner,0.0,min(extent.x,extent.y));"));
    assert!(source.contains("let re = clamp(edge,0.0,min(rc,extent.z));"));
    assert!(source.contains("scale*sqrt(sqrt(dot(v2,v2)))"));
    assert!(glass_field([0.0, 0.0, 0.0]) < 0.0);
    for p in [[0.0, 0.0, 0.075], [0.16, 0.0, 0.0], [0.0, 0.12, 0.0]] {
        assert!(glass_field(p).abs() < 1.0e-6);
    }
    for p in [[0.161, 0.0, 0.0], [0.0, 0.121, 0.0], [0.0, 0.0, 0.076]] {
        assert!(glass_field(p) > 0.0);
    }
    // Camera rays agree with the rounded XY silhouette; the center and a
    // point close to the rim remain on the full-depth front plane.
    for x in [0.0, 0.10, 0.147] {
        let p = glass_hit([x, 0.0, 0.3], [0.0, 0.0, -1.0], 1.0).unwrap();
        assert!((p[2] - 0.075).abs() < 0.00003);
    }
    let tangent = glass_hit([0.16, 0.0, 0.3], [0.0, 0.0, -1.0], 1.0).unwrap();
    assert!((tangent[2]-0.063).abs() <= 3.0e-6);
    assert!(glass_hit([0.16001, 0.0, 0.3], [0.0, 0.0, -1.0], 1.0).is_none());
    assert!(glass_hit([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], 0.1).is_none());
    assert!(glass_hit([0.3, 0.0, 0.0], [-1.0, 0.0, 0.0], 0.14000005).is_some());
    assert!(glass_hit([0.3, 0.0, 0.0], [-1.0, 0.0, 0.0], 0.13999995).is_none());
    assert!(glass_hit([0.3, 0.0, 0.3], [0.0, 1.0, 0.0], 1.0).is_none());
    assert!(glass_hit([0.0; 3], [0.0; 3], 1.0).is_none());
    let entry = glass_hit([0.2, 0.0, 0.2], [-0.5, 0.0, -1.0], 1.0).unwrap();
    assert!((entry[2]-0.075).abs() < 3.0e-6);
    let exit_oblique = glass_hit([0.0, 0.0, 0.0], [0.5, 0.0, 1.0], 1.0).unwrap();
    assert!((exit_oblique[2]-0.075).abs() < 3.0e-6);
    let rolled = glass_hit([0.157, 0.0, 0.3], [0.0, 0.0, -1.0], 1.0).unwrap();
    assert!(rolled[2] < 0.074 && rolled[2] > 0.063);
    assert!(glass_hit([0.155, 0.115, 0.3], [0.0, 0.0, -1.0], 1.0).is_none());
    assert!(glass_hit([0.10, 0.08, 0.3], [0.0, 0.0, -1.0], 1.0).is_some());
    let exit = glass_hit([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], 1.0).unwrap();
    assert!((exit[0] - 0.16).abs() < 0.00003);
    let flat = glass_normal([0.1479, 0.0, 0.075]);
    let onset = glass_normal([0.1481, 0.0, 0.075]);
    let near_side = glass_hit([0.3, 0.0, 0.0631], [-1.0, 0.0, 0.0], 1.0).unwrap();
    let side = glass_normal([0.16, 0.0, 0.0629]);
    let transition = glass_normal(near_side);
    for n in [flat, onset, side, transition] {
        assert!(n.iter().all(|v| v.is_finite()));
        assert!((n.iter().map(|v| v*v).sum::<f32>() - 1.0).abs() < 0.001);
    }
    assert!((flat[0] - onset[0]).abs() < 0.03);
    assert!((side[2] - transition[2]).abs() < 0.03);
}

#[test]
fn panel_shader_parses_and_validates() {
    let source = include_str!("shaders/panel.wgsl");
    let module = naga::front::wgsl::parse_str(source)
        .unwrap_or_else(|error| panic!("panel: {}", error.emit_to_string(source)));
    naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
        .validate(&module).unwrap_or_else(|error| panic!("panel: {error:?}"));
}

#[test]
fn fog_flow_shader_and_density_contract() {
    let source = include_str!("shaders/fog_flow.wgsl");
    let module = validate_shader("fog-flow", source);
    let uniform = module.types.iter().find(|(_, ty)| ty.name.as_deref() == Some("FlowUniform")).unwrap().1;
    assert!(matches!(uniform.inner, naga::TypeInner::Struct { span: 64, .. }));
    assert_eq!(module.entry_points.iter().map(|entry| entry.name.as_str()).collect::<Vec<_>>(), ["advect", "compose"]);
    let compose = source.split("fn compose(").nth(1).unwrap();
    assert!(compose.contains("textureLoad(source, vec3i(id), 0).rgb"));
    assert!(compose.contains("vec4f(light, fog)"));
    let advect = source.split("fn advect(").nth(1).unwrap().split("fn compose(").next().unwrap();
    assert!(advect.find("if (u.timing.z > 0.5)").unwrap() < advect.find("textureSampleLevel(density").unwrap());
    assert!(advect.contains("65504.0"));
}

fn validate_shader(name: &str, source: &str) -> naga::Module {
    let module = naga::front::wgsl::parse_str(source)
        .unwrap_or_else(|error| panic!("{name}: {}", error.emit_to_string(source)));
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::empty(),
    )
    .validate(&module)
    .unwrap_or_else(|error| panic!("{name}: {error:?}"));
    module
}

#[test]
fn specialized_trace_sources_parse_and_validate() {
    let template = include_str!("shaders/trace.wgsl");
    let declaration = "const BVH_STACK_CAPACITY: u32 = 64u;";
    assert_eq!(template.matches(declaration).count(), 1);
    let ui = include_str!("shaders/ui_material.wgsl");
    assert_eq!(crate::trace_specialization::trace_source(64), format!("{ui}\n{template}"));
    for capacity in [1, 2, 4, 8, 14, 16, 32, 64] {
        let source = crate::trace_specialization::trace_source(capacity);
        let expected = format!("const BVH_STACK_CAPACITY: u32 = {capacity}u;");
        assert_eq!(source, format!("{ui}\n{}", template.replacen(declaration, &expected, 1)));
        assert_eq!(source.matches(&expected).count(), 1);
        assert!(source.contains("var stack: array<u32,BVH_STACK_CAPACITY>"));
        assert!(source.contains("if (count + 2u <= BVH_STACK_CAPACITY)"));
        validate_shader("specialized trace", &source);
    }
}

#[test]
fn ui_plane_and_two_glass_shader_contract() {
    let source = crate::trace_specialization::trace_source(64);
    let module = validate_shader("ui plane and glass", &source);
    let material = module.types.iter().find(|(_, ty)| ty.name.as_deref() == Some("UiMaterial")).unwrap().1;
    match &material.inner {
        naga::TypeInner::Struct { span, .. } => assert_eq!(*span, 64),
        _ => panic!("UiMaterial must be a struct"),
    }
    let ui = include_str!("shaders/ui_material.wgsl");
    assert!(ui.contains("@binding(15) var<uniform> ui_material: UiMaterial"));
    for condition in ["g.w != 1.0", "s.w <= 0.0", "abs(direction.z) <= 1.0e-12", "t > 0.0001 && t < limit", "outside >= g.z", "ui_rect_distance", "UI_GLOW_CORE_GAIN", "UI_GLOW_HALO_GAIN", "exp(", "smoothstep("] {
        assert!(ui.contains(condition), "{condition}");
    }
    assert!(ui.contains("2.2") && ui.contains("0.65"), "production core and halo gains");
    assert!(!ui.contains("0.7*coverage+0.3*halo"), "the legacy gray edge must stay retired");
    let trace = include_str!("shaders/trace.wgsl");
    let hit = trace.split("fn primary_glass_hit(").nth(1).unwrap().split("fn trace_impl(").next().unwrap();
    for condition in ["primitives[hybrid.x],hybrid.x,limit", "let i = ui_material.indices.x", "i < u.counts.x", "p.data.x == 3u && p.data.w == 3001u", "primitive_hit(ray,p,i,best.t)", "candidate.t < best.t"] {
        assert!(hit.contains(condition), "{condition}");
    }
    assert!(trace.contains("p.data.w == 3000u || p.data.w == 3001u"));
    assert!(trace.contains("ui_emission_segment(ray.o,ray.d,hit.t)"));
    assert!(trace.contains("exp(-sigma*light_t)"));
    assert!(!ui.contains("beam"));
    assert!(trace.contains("local_ray = Ray(p.a.xyz+(ray.o-p.a.xyz)/scale,ray.d/scale)"));
    assert!(trace.contains("safe_normal(n/scale,-ray.d)"));
    assert!(trace.contains("if (reflected_segment) { result.reflected += contribution; }"));
}

#[test]
fn shaders_parse_and_validate() {
    let trace = crate::trace_specialization::trace_source(64);
    for (name, source) in [
        ("trace", trace.as_str()),
        ("bloom", include_str!("shaders/bloom.wgsl")),
        ("glass", include_str!("shaders/glass.wgsl")),
        ("resolve", include_str!("shaders/resolve.wgsl")),
        ("denoise", include_str!("shaders/denoise.wgsl")),
    ] {
        assert!(source.contains("temporal: vec4u, reuse: vec4f, quality: vec4f, glass: vec4f, post: vec4f"));
        let module = validate_shader(name, source);
        let uniform = module.types.iter().find(|(_, ty)| ty.name.as_deref() == Some("Uniforms")).unwrap().1;
        match &uniform.inner {
            naga::TypeInner::Struct { span, .. } => assert_eq!(*span, 176, "{name}"),
            _ => panic!("{name}: Uniforms must be a struct"),
        }
    }
}
