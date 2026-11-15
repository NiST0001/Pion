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
    let aa_center = aa_center(image, size, x, y, enabled, strength, threshold, span, center, neighbors);
    sharpen(aa_center, center, neighbors, amount)
}
fn aa_center(image: &[f32], size: usize, x: f32, y: f32, enabled: bool, strength: f32, threshold: f32, span: f32, center: f32, neighbors: [f32; 4]) -> f32 {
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
    let filtered = (sample(image, size, x - offset.0, y - offset.1) + sample(image, size, x + offset.0, y + offset.1)) * 0.5;
    (center + (filtered - center) * strength).clamp(0.0, 1.0)
}
fn coat(mapped: f32, reflected: f32, tint: f32, opacity: f32, mask: f32) -> f32 {
    let alpha = opacity.clamp(0.0, 1.0).powi(2) * mask;
    let protected = reflected.min(mapped);
    ((mapped - protected) * (1.0 - alpha) + tint.clamp(0.0, 1.0) * 0.08 * alpha + protected).clamp(0.0, 1.0)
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
    let filtered = aa_center(&image, size, 4.0, 4.0, true, 1.0, 0.0625, 1.0, raw, neighbors);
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
fn shader_keeps_post_process_order_and_bounded_taps() {
    let source = include_str!("shaders/resolve.wgsl");
    assert!(source.contains("@binding(3) var guide"));
    assert!(source.contains("@binding(4) var reflection"));
    assert!(source.contains("opacity*opacity*glass_mask(uv)"));
    assert!(source.contains("let tint = clamp(u.glass.rgb"));
    assert!(source.contains("light*0.2"));
    assert!(source.contains("let aa_center = antialias(in.uv,center,n,s,e,w)"));
    assert!(source.contains("mapped = sharpened(aa_center,center,n,s,e,w)"));
    assert!(source.contains("mapped = coat(mapped,in.uv)"));
    let aa_source = source.split("fn antialias(").nth(1).unwrap().split("fn mask_load(").next().unwrap();
    assert_eq!(aa_source.matches("sharpened(").count(), 0);
    assert_eq!(aa_source.matches("display_color(").count(), 2);
    let fragment = source.split("@fragment fn fs_main").nth(1).unwrap();
    assert_eq!(fragment.matches("display_color(").count(), 5);
    assert_eq!(source.matches("display_color(").count(), 8); // definition + seven maximum calls
    assert!(aa_source.contains("strength*0.125"));
    assert!(!aa_source.contains("loop"));
    let coat_source = source.split("fn coat(").nth(1).unwrap().split("@fragment").next().unwrap();
    assert!(!coat_source.contains("bloom"));
    assert!(!coat_source.contains("u.look.x"));
    assert!(coat_source.contains("tone(max(textureLoad(reflection"));
}
