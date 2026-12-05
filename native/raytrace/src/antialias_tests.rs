// SPDX-License-Identifier: MIT
// Small scalar mirrors of the display-domain operations; GPU validation is separate.
fn sample(image: &[f32], size: usize, x: f32, y: f32) -> f32 {
    let x0 = x.floor() as isize;
    let y0 = y.floor() as isize;
    let get = |x: isize, y: isize| image[y.clamp(0, size as isize - 1) as usize * size + x.clamp(0, size as isize - 1) as usize];
    let fx = x - x.floor();
    let fy = y - y.floor();
    let top = get(x0, y0) * (1.0 - fx) + get(x0 + 1, y0) * fx;
    let bottom = get(x0, y0 + 1) * (1.0 - fx) + get(x0 + 1, y0 + 1) * fx;
    top * (1.0 - fy) + bottom * fy
}
fn cardinal(image: &[f32], size: usize, x: f32, y: f32) -> [f32; 4] {
    [sample(image, size, x, y - 1.0), sample(image, size, x, y + 1.0),
     sample(image, size, x + 1.0, y), sample(image, size, x - 1.0, y)]
}
fn sharpen(center: f32, original: f32, neighbors: [f32; 4], amount: f32) -> f32 {
    let amount = amount.clamp(0.0, 10.0);
    if !(amount > 0.0) || !(center > 1.0e-7) { return center; }
    let detail = original - neighbors.iter().sum::<f32>() * 0.25;
    let low = neighbors.iter().copied().fold(original, f32::min);
    let high = neighbors.iter().copied().fold(original, f32::max);
    let room = if detail > 0.0 { (1.0 - center).min(0.5 * (high - low)) } else { center * 0.2 };
    if !(room > 0.0) || !(detail.abs() > 0.0) { return center; }
    let magnitude = amount * detail.abs();
    (center + detail.signum() * room * magnitude / (room + magnitude)).clamp(0.0, 1.0)
}
fn aa(image: &[f32], size: usize, x: f32, y: f32, enabled: bool, strength: f32, threshold: f32, span: f32, amount: f32) -> f32 {
    let center = sample(image, size, x, y);
    let neighbors = cardinal(image, size, x, y);
    let tap = |x, y| sample(image, size, x, y);
    let aa_center = aa_center(tap, x, y, enabled, strength, threshold, span, center, neighbors);
    sharpen(aa_center, center, neighbors, amount)
}
fn aa_center(tap: impl Fn(f32, f32) -> f32, x: f32, y: f32, enabled: bool, strength: f32, threshold: f32, span: f32, center: f32, neighbors: [f32; 4]) -> f32 {
    let strength = strength.clamp(0.0, 1.0);
    if !enabled || strength <= 0.0 { return center; }
    let low = neighbors.iter().copied().fold(center, f32::min);
    let high = neighbors.iter().copied().fold(center, f32::max);
    if high - low < threshold.clamp(0.01, 0.25) { return center; }
    let normal = (neighbors[2] - neighbors[3], neighbors[1] - neighbors[0]);
    let magnitude = normal.0.hypot(normal.1);
    if magnitude < 1.0e-5 {
        let average = neighbors.iter().sum::<f32>() * 0.25;
        return (center + (average - center) * strength * 0.125).clamp(0.0, 1.0);
    }
    let scale = span.clamp(0.5, 2.0) * 0.5 / magnitude;
    let offset = (-normal.1 * scale, normal.0 * scale);
    let filtered = (tap(x - offset.0, y - offset.1) + tap(x + offset.0, y + offset.1)) * 0.5;
    (center + (filtered - center) * strength).clamp(0.0, 1.0)
}
fn footprint_key(keys: &[u8], size: usize, x: f32, y: f32) -> u8 {
    let x = x.clamp(0.0, (size - 1) as f32);
    let y = y.clamp(0.0, (size - 1) as f32);
    let get = |x: f32, y: f32| keys[y as usize * size + x as usize];
    let key = get(x.floor(), y.floor());
    if [get(x.floor(), y.ceil()), get(x.ceil(), y.floor()), get(x.ceil(), y.ceil())]
        .into_iter().all(|donor| donor == key) { key } else { 0 }
}
fn geometry_aa(image: &[f32], keys: &[u8], size: usize, x: f32, y: f32, strength: f32, amount: f32) -> f32 {
    let center = sample(image, size, x, y);
    let key = footprint_key(keys, size, x, y);
    if key == 0 { return center; }
    let tap = |x, y| if footprint_key(keys, size, x, y) == key { sample(image, size, x, y) } else { center };
    let neighbors = [tap(x, y - 1.0), tap(x, y + 1.0), tap(x + 1.0, y), tap(x - 1.0, y)];
    let filtered = aa_center(tap, x, y, true, strength, 0.0625, 2.0, center, neighbors);
    sharpen(filtered, center, neighbors, amount)
}
fn coat(mapped: f32, reflected: f32, tint: f32, opacity: f32, mask: f32) -> f32 {
    let alpha = opacity.clamp(0.0, 1.0).powi(2) * mask;
    let coated = reflected + tint.clamp(0.0, 1.0) * 0.08;
    (mapped * (1.0 - alpha) + coated * alpha).clamp(0.0, 1.0)
}
#[test]
fn aa_bypass_flat_and_patterns() {
    let size = 9;
    let flat = vec![0.4; size * size];
    for enabled in [false, true] {
        assert!((aa(&flat, size, 4.0, 4.0, enabled, 1.0, 0.0625, 1.0, 2.0) - 0.4).abs() < 1e-6);
    }
    let checker: Vec<f32> = (0..size * size).map(|i| ((i / size + i % size) % 2) as f32).collect();
    let diagonal: Vec<f32> = (0..size * size).map(|i| if i % size >= i / size { 1.0 } else { 0.0 }).collect();
    let mut isolated = vec![0.0; size * size];
    isolated[4 * size + 4] = 1.0;
    let mut thin = vec![0.0; size * size];
    for y in 0..size { thin[y * size + 4] = 1.0; }
    for image in [&checker, &diagonal, &isolated, &thin] {
        for y in 1..size - 1 {
            for x in 1..size - 1 {
                let raw = sample(image, size, x as f32, y as f32);
                let center = sharpen(raw, raw, cardinal(image, size, x as f32, y as f32), 2.0);
                assert_eq!(aa(image, size, x as f32, y as f32, false, 1.0, 0.0625, 1.0, 2.0), center);
                assert_eq!(aa(image, size, x as f32, y as f32, true, 0.0, 0.0625, 1.0, 2.0), center);
                let result = aa(image, size, x as f32, y as f32, true, 1.0, 0.0625, 1.0, 2.0);
                assert!(result.is_finite() && (0.0..=1.0).contains(&result));
            }
        }
    }
    // The symmetric fallback softens thin emitters only slightly.
    for image in [&isolated, &thin] {
        let result = aa(image, size, 4.0, 4.0, true, 1.0, 0.0625, 1.0, 0.0);
        assert!(result >= 0.875 && result < 1.0);
    }
}
#[test]
fn image_fixtures_keep_sharpen_effect_after_full_aa() {
    let size = 9;
    let mut impulse = vec![0.2; size * size];
    impulse[4 * size + 4] = 0.6;
    let line: Vec<f32> = (0..size * size).map(|i| if i % size == 4 { 0.6 } else { 0.2 }).collect();
    let diagonal: Vec<f32> = (0..size * size).map(|i| if i % size >= i / size { 0.7 } else { 0.2 }).collect();
    let step: Vec<f32> = (0..size * size).map(|i| if i % size >= 4 { 0.7 } else { 0.2 }).collect();
    let gradient: Vec<f32> = (0..size * size).map(|i| 0.1 + (i % size) as f32 * 0.08).collect();
    let flat = vec![0.4; size * size];
    for image in [&impulse, &line, &diagonal, &step, &gradient, &flat] {
        for enabled in [false, true] {
            for y in 0..size { for x in 0..size {
                let run = |amount| aa(image, size, x as f32, y as f32, enabled, 1.0, 0.0625, 1.0, amount);
                let base = run(0.0); let mid = run(2.0); let high = run(10.0);
                assert!(high.is_finite() && high >= base * 0.8 - 1e-6 && high <= 1.0);
                assert!((high-base).abs()+1e-6 >= (mid-base).abs());
                if base > 0.0 { assert!(high > 0.0); }
            }}
        }
    }
    for image in [&impulse, &line, &step] {
        let x = 4.0; let y = 4.0;
        let run = |amount| aa(image, size, x, y, true, 1.0, 0.0625, 1.0, amount);
        assert!(run(2.0) > run(0.0) + 0.001);
        assert!(run(10.0) > run(2.0));
    }
    assert!((aa(&gradient, size, 4.0, 4.0, false, 0.0, 0.0625, 1.0, 10.0) - gradient[4*size+4]).abs() < 1e-6);
}
#[test]
fn source_detail_survives_aa_center_matching_raw_neighbor_mean() {
    let size = 9;
    let mut image = vec![0.2; size * size];
    image[4 * size + 4] = 0.6;
    image[4 * size + 5] = 1.0;
    let raw = sample(&image, size, 4.0, 4.0);
    let neighbors = cardinal(&image, size, 4.0, 4.0);
    let filtered = aa_center(|x,y| sample(&image, size, x, y), 4.0, 4.0, true, 1.0, 0.0625, 1.0, raw, neighbors);
    assert!((filtered - 0.4).abs() < 1e-6);
    assert!((neighbors.iter().sum::<f32>() * 0.25 - filtered).abs() < 1e-6);
    let mut previous = filtered;
    for amount in [0.1, 1.0, 2.0, 5.0, 10.0] {
        let result = aa(&image, size, 4.0, 4.0, true, 1.0, 0.0625, 1.0, amount);
        assert!(result > previous && result < filtered + 0.4);
        previous = result;
    }
}
#[test]
fn coating_is_quadratic_display_referred_and_retains_reflection() {
    assert_eq!(coat(0.7, 0.2, 1.0, 0.0, 1.0), 0.7);
    let half = coat(0.7, 0.2, 1.0, 0.5, 1.0);
    let full = coat(0.7, 0.2, 1.0, 1.0, 1.0);
    assert!((half - (0.7 + (full - 0.7) * 0.25)).abs() < 1e-6);
    assert!((full - 0.28).abs() < 1e-6);
    assert!(coat(0.2, 0.2, 0.0, 1.0, 1.0) >= 0.2);
    assert!((coat(0.0, 0.0, 1.0, 1.0, 1.0) - 0.08).abs() < 1e-6);
}
#[test]
fn integer_hdr_taps_match_bilinear_at_pixel_centers() {
    let size = 3;
    let image = [-2.0, 0.25, 4.0, 1.0, -0.5, 7.0, 3.0, 0.0, 2.0];
    let load = |x: isize, y: isize| image[y.clamp(0, 2) as usize * size + x.clamp(0, 2) as usize];
    for y in 0..size { for x in 0..size {
        for (dx, dy) in [(0, 0), (0, -1), (0, 1), (1, 0), (-1, 0)] {
            assert_eq!(load(x as isize + dx, y as isize + dy),
                sample(&image, size, x as f32 + dx as f32, y as f32 + dy as f32));
        }
    }}
    assert_ne!(sample(&image, size, 0.625, 0.625), load(1, 1));
}
#[test]
fn reflection_toggle_is_local_to_the_raw_rim_even_with_aa_and_sharpen() {
    let size = 5;
    let keys: Vec<_> = (0..size * size).map(|i| [2, 2, 0, 1, 1][i % size]).collect();
    let off: Vec<_> = (0..size * size).map(|i| 0.2 + 0.1 * (i / size) as f32).collect();
    let on: Vec<_> = off.iter().zip(&keys).map(|(&c, &k)| if k == 0 { c + 0.35 } else { c }).collect();
    for (strength, amount) in [(1.0, 0.0), (0.0, 10.0), (1.0, 10.0)] {
        let run = |image: &[f32], x, y| geometry_aa(image, &keys, size, x, y, strength, amount);
        for x in [1.0, 3.0, 3.25] {
            assert_eq!(run(&on, x, 2.375), run(&off, x, 2.375));
        }
        for x in [1.75, 2.0, 2.25] {
            assert_eq!(run(&on, x, 2.375), sample(&on, size, x, 2.375));
        }
    }
    // Coarse base RGB and R share bilinear reconstruction even in a mixed footprint.
    let reflected: Vec<_> = on.iter().zip(&off).map(|(&a,&b)| a - b).collect();
    let raw = sample(&on, size, 2.25, 2.0);
    let r = sample(&reflected, size, 2.25, 2.0);
    assert!((r - 0.2625).abs() < 1e-6);
    assert!((coat(raw, r, 0.0, 0.5, 1.0) - (0.4 * 0.75 + r)).abs() < 1e-6);
}
#[test]
fn tangent_requires_diagonal_donors_and_ignores_zero_weight_and_clamped_outside_donors() {
    let size = 3;
    let mut keys = [2; 9];
    let mut image = [0.3, 0.3, 0.3, 0.3, 0.3, 0.7, 0.3, 0.7, 0.9];
    // All cardinals match, but the AA normal points down-right: the lower-left
    // tangent sample includes index 6, which a nearest/guide test could miss.
    let uniform = aa(&image, size, 1.0, 1.0, true, 1.0, 0.0625, 2.0, 0.0);
    assert!(uniform > image[4]);
    assert_eq!(geometry_aa(&image, &keys, size, 1.0, 1.0, 1.0, 0.0), uniform);
    assert!(geometry_aa(&image, &keys, size, 1.0, 1.0, 0.0, 10.0) < image[4]);
    for foreign in [0, 1, 3] {
        keys[6] = foreign;
        let run = |image: &[f32]| geometry_aa(image, &keys, size, 1.0, 1.0, 1.0, 0.0);
        let before = run(&image);
        image[6] = 1.0 - image[6];
        assert_eq!(run(&image), before);
        assert_eq!(footprint_key(&keys, size, -0.25, 1.0), 2);
        assert_eq!(footprint_key(&keys, size, -0.25, 1.125), 0);
    }
}
#[test]
fn shader_keeps_post_process_order_and_bounded_taps() {
    let (_, source) = crate::renderer::material_shader_sources();
    assert!(source.contains("@binding(2) var guide"));
    assert!(source.contains("@binding(3) var reflection"));
    assert!(source.contains("@binding(18) var<uniform> ui_style"));
    assert!(source.contains("alpha = opacity*opacity*mask"));
    assert!(source.contains("tint = clamp(appearance.coating.rgb"));
    assert!(source.contains("light*0.2"));
    assert!(source.contains("let aa_center = antialias(p,last,base,raw,reuse,center,n,s,e,w)"));
    assert!(source.contains("mapped = sharpened(aa_center,center,n,s,e,w)"));
    let aa_source = source.split("fn antialias(").nth(1).unwrap().split("fn mask_load(").next().unwrap();
    assert_eq!(aa_source.matches("sharpened(").count(), 0);
    assert_eq!(aa_source.matches("display_color(").count(), 2);
    assert_eq!(aa_source.matches("native_tangent_color(").count(), 2);
    let fragment = source.split("@fragment fn fs_main").nth(1).unwrap();
    assert!(fragment.find("let aa_center").unwrap() < fragment.find("mapped = sharpened").unwrap());
    assert!(fragment.find("mapped = sharpened").unwrap() < fragment.find("mapped = coat").unwrap());
    assert!(fragment.contains("let native_pixel = all(target_extent == hdr_extent)"));
    assert!(fragment.contains("if (native_pixel) { base = textureLoad(hdr,pixel,0); }"));
    assert!(fragment.contains("if (!hard_pixels && key > 0.0 &&"));
    assert_eq!(fragment.matches("hdr_sample(p,last)").count(), 1);
    assert_eq!(fragment.matches("hdr_load(pixel+").count(), 4);
    assert_eq!(fragment.matches("display_color(").count(), 4);
    assert!(aa_source.contains("strength*0.125"));
    assert!(!aa_source.contains("loop"));
    let coat_source = source.split("fn coat(").nth(1).unwrap().split("@fragment").next().unwrap();
    assert!(!coat_source.contains("bloom"));
    assert!(coat_source.contains("reflected_color(p,last,native_pixel)"));
    // The coating uses one exposure of R for either bounded display endpoint.
    let compose = source.split("fn compose_coating(").nth(1).unwrap().split("fn coat(").next().unwrap();
    assert_eq!(compose.matches("u.look.x").count(), 1);
    assert!(compose.contains("tone_exposed(incident+front.tab)"));
    assert!(compose.contains("mix(dark,lit,front.coverage)"));
    let front = fragment.find("lens_core(").unwrap();
    assert!(fragment.find("mapped = sharpened").unwrap() < front);
    assert!(front < fragment.find("mapped = coat").unwrap());
}
