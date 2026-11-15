// SPDX-License-Identifier: MIT

fn luma(c: [f32; 3]) -> f32 { c[0]*0.2126 + c[1]*0.7152 + c[2]*0.0722 }
// Mirrors the display-space shader; neighbors are raw tone-mapped samples.
fn sharpen(center: [f32; 3], original: [f32; 3], neighbors: [[f32; 3]; 4], amount: f32) -> [f32; 3] {
    let amount = amount.clamp(0.0, 10.0);
    if !(amount > 0.0) { return center; }
    let light = luma(center);
    if !(light > 1.0e-7) { return center; }
    let source = luma(original);
    let values = neighbors.map(luma);
    let detail = source - values.iter().sum::<f32>() * 0.25;
    let low = values.iter().copied().fold(source, f32::min);
    let high = values.iter().copied().fold(source, f32::max);
    let peak = center[0].max(center[1]).max(center[2]);
    let room = if detail > 0.0 { (light * (1.0 - peak).max(0.0) / peak.max(1.0e-7)).min(0.5 * (high - low)) } else { light * 0.2 };
    if !(room > 0.0) || !(detail.abs() > 0.0) { return center; }
    let magnitude = amount * detail.abs();
    let change = detail.signum() * room * magnitude / (room + magnitude);
    center.map(|v| (v * (1.0 + change / light)).clamp(0.0, 1.0))
}

#[test]
fn peaks_valleys_and_skin_hue_are_continuous_bounded() {
    for (center, neighbors) in [([0.5; 3], [[0.2; 3]; 4]), ([0.1; 3], [[0.8; 3]; 4]),
        ([0.7, 0.45, 0.3], [[0.3, 0.2, 0.1]; 4]), ([0.02, 0.01, 0.005], [[0.9; 3]; 4])] {
        let mut previous = center;
        for amount in [0.0, 0.1, 1.0, 2.0, 5.0, 10.0] {
            let result = sharpen(center, center, neighbors, amount);
            for i in 0..3 {
                assert!(result[i].is_finite() && result[i] >= center[i]*0.8 - 1e-7 && result[i] <= 1.0);
                assert!((result[i]-center[i]).abs()+1e-7 >= (previous[i]-center[i]).abs());
                assert!(result[i] > 0.0);
                assert!((result[i]/center[i] - result[0]/center[0]).abs() < 1e-5);
            }
            previous = result;
        }
        let two = sharpen(center, center, neighbors, 2.0);
        let ten = sharpen(center, center, neighbors, 10.0);
        assert!((two[0]-center[0]).abs() > 1e-4);
        assert!((ten[0]-center[0]).abs() > (two[0]-center[0]).abs());
    }
}

#[test]
fn exact_bypass_flat_and_clipped_white() {
    let c = [0.125, 0.5, 0.875];
    assert_eq!(sharpen(c, c, [[0.8; 3]; 4], 0.0).map(f32::to_bits), c.map(f32::to_bits));
    assert_eq!(sharpen(c, c, [c; 4], 10.0), c);
    assert_eq!(sharpen([1.0; 3], [1.0; 3], [[0.1; 3]; 4], 10.0), [1.0; 3]);
    assert_eq!(sharpen([0.0; 3], [0.6; 3], [[0.1; 3]; 4], 10.0), [0.0; 3]);
    assert_eq!(sharpen(c, c, [[0.8; 3]; 4], f32::NAN), c);
    assert_eq!(sharpen(c, [f32::NAN; 3], [[0.8; 3]; 4], 2.0), c);
    // A saturated AA channel exhausts same-scale RGB brightening headroom.
    let saturated = [1.0, 0.4, 0.2];
    assert_eq!(sharpen(saturated, [0.8; 3], [[0.1; 3]; 4], 10.0), saturated);
}

#[test]
fn shader_keeps_display_sharpen_outside_history_and_before_encoding() {
    let shader = include_str!("shaders/resolve.wgsl");
    let sharp = shader.split("fn sharpened(").nth(1).unwrap().split("\nfn ").next().unwrap();
    assert!(sharp.contains("let amount = clamp(u.quality.z,0.0,10.0)"));
    assert!(sharp.contains("if (!(amount > 0.0)) { return center; }"));
    assert!(sharp.contains("let detail = source_light-(ln+ls+le+lw)*0.25"));
    assert!(sharp.contains("0.5*local_range"));
    assert!(sharp.contains("room*magnitude/(room+magnitude)"));
    assert!(sharp.contains("light*0.2"));
    let fragment = shader.split("@fragment fn fs_main").nth(1).unwrap();
    assert!(fragment.find("antialias(").unwrap() < fragment.find("sharpened(").unwrap());
    assert!(fragment.find("sharpened(").unwrap() < fragment.find("coat(").unwrap());
    assert!(fragment.find("coat(").unwrap() < fragment.find("srgb(mapped)").unwrap());
    let renderer = include_str!("renderer.rs").split("#[cfg(test)]").next().unwrap();
    let control = renderer.split("Control::Sharpen =>").nth(1).unwrap().split("Control::ReflectionStrength =>").next().unwrap();
    assert!(!control.contains("reset_samples"));
    assert!(renderer.contains("self.quality.active_roulette_start() as f32, self.sharpen, aa[0]"));
    let resolve = renderer.split("label: Some(\"raytrace-resolve\")").nth(1).unwrap();
    assert!(resolve.find("pass.set_pipeline(&self.pipelines.resolve)").unwrap() < resolve.find("gpu.paint(&mut pass)").unwrap());
    for source in [include_str!("shaders/trace.wgsl"), include_str!("shaders/denoise.wgsl")] {
        assert!(!source.contains("u.quality.z"));
    }
}
