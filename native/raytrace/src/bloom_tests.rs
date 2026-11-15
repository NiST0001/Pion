// SPDX-License-Identifier: MIT

// CPU reference for the shader's f32 recurrence; this does not execute WGSL.
fn kernel(sigma: f32) -> Vec<f32> {
    let radius = (3.0 * sigma).ceil() as usize;
    let inv_variance = 1.0 / (sigma * sigma);
    let ratio_base = (-inv_variance).exp();
    let mut ratio = (-0.5 * inv_variance).exp();
    let mut w = 1.0_f32;
    let mut weights = vec![1.0];
    for _ in 1..=radius {
        w *= ratio;
        ratio *= ratio_base;
        weights.push(w);
    }
    let total = 1.0 + 2.0 * weights[1..].iter().sum::<f32>();
    let mut result = Vec::with_capacity(2 * radius + 1);
    result.extend(weights[1..].iter().rev().map(|w| w / total));
    result.extend(weights.iter().map(|w| w / total));
    result
}

#[test]
fn gaussian_kernel_is_dense_symmetric_and_close_to_direct_exp() {
    for sigma in [0.5_f32, 1.0, 3.5, 7.0, 32.0, 128.0] {
        let radius = (3.0 * sigma).ceil() as usize;
        let actual = kernel(sigma);
        let direct: Vec<f64> = (0..=radius)
            .map(|i| (-0.5 * (i as f64 / sigma as f64).powi(2)).exp())
            .collect();
        let total = 1.0 + 2.0 * direct[1..].iter().sum::<f64>();
        assert!((actual.iter().sum::<f32>() - 1.0).abs() < 1.0e-5);
        for i in 0..=radius {
            let left = actual[radius - i];
            let right = actual[radius + i];
            assert!(left > 0.0 && left.is_finite());
            assert_eq!(left, right);
            let expected = direct[i] / total;
            // Recurrence rounding compounds with radius, especially at sigma 128.
            assert!(((left as f64 - expected) / expected).abs() < 0.002);
        }
    }
}

#[test]
fn separated_impulse_has_no_holes_through_radius() {
    for sigma in [0.5_f32, 1.0, 3.5, 7.0, 32.0, 128.0] {
        let weights = kernel(sigma);
        let radius = (3.0 * sigma).ceil() as usize;
        for y in 0..=radius {
            for x in 0..=radius {
                let value = weights[radius + x] * weights[radius + y];
                assert!(value > 0.0 && value.is_finite());
                if x > 0 {
                    assert!(value <= weights[radius + x - 1] * weights[radius + y]);
                }
            }
        }
    }
}

fn extract(c: [f32; 3], threshold: f32) -> [f32; 3] {
    let brightness = c[0].max(c[1]).max(c[2]);
    let excess = (brightness - threshold.max(0.0)).max(0.0);
    let drive = excess / (1.0 + excess / 12.0);
    let amount = drive / brightness.max(1.0e-6);
    c.map(|channel| (channel * amount).clamp(0.0, 65504.0))
}

#[test]
fn shoulder_is_monotonic_bounded_and_preserves_rgb_ratios() {
    assert_eq!(extract([0.0; 3], 1.0), [0.0; 3]);
    assert_eq!(extract([1.0, 0.5, 0.25], 1.0), [0.0; 3]);
    assert_eq!(extract([0.5, 0.25, 0.125], 1.0), [0.0; 3]);
    let mut previous = 0.0;
    for brightness in [1.0_f32, 1.001, 2.0, 12.0, 100.0, 65504.0] {
        let result = extract([brightness, brightness * 0.5, brightness * 0.25], 1.0);
        assert!(result[0] >= previous && result[0] < 12.0);
        assert!(result.iter().all(|v| v.is_finite() && *v <= 65504.0));
        assert_eq!(result[1], result[0] * 0.5);
        assert_eq!(result[2], result[0] * 0.25);
        previous = result[0];
    }
}

#[test]
fn shader_uses_the_reference_recurrence_and_shoulder() {
    let source = include_str!("shaders/bloom.wgsl");
    for fragment in [
        "@group(0) @binding(3) var<storage, read> glow_profile: array<f32, 257>;",
        "if (sigma < 0.001) { return load_clamped(p); }",
        "var sum = load_clamped(p);",
        "sum += (load_clamped(p-offset)+load_clamped(p+offset))*w;",
        "let luminance = dot(max(c,vec3f(0.0)),vec3f(0.2126,0.7152,0.0722));",
        "let coordinate = 1.0/(1.0+max(luminance,0.0));",
        "let gain = ramp_weight(coordinate);",
        "clamp((c*amount)*gain,vec3f(0.0),vec3f(65504.0))",
        "let radius = i32(ceil(3.0*sigma));",
        "let ratio_base = exp(-inv_variance);",
        "var ratio = exp(-0.5*inv_variance);",
        "w *= ratio;",
        "ratio *= ratio_base;",
        "load_clamped(p-offset)+load_clamped(p+offset)",
        "return sum/weight;",
        "let drive = excess/(1.0+excess/12.0);",
        "let amount = drive/max(brightness,1.0e-6);",
    ] {
        assert!(source.contains(fragment), "missing shader fragment: {fragment}");
    }
    assert!(!source.contains("fn bilinear"));
    let extract_source = source.split("fn extract(").nth(1).unwrap().split("fn blur(").next().unwrap();
    assert!(extract_source.contains("ramp_weight(coordinate)"));
    assert!(!extract_source.contains("u.post"));
    let blur_source = source.split("fn blur(").nth(1).unwrap().split("@compute").next().unwrap();
    for forbidden in ["profile", "ramp", "sqrt", "gain"] {
        assert!(!blur_source.contains(forbidden), "unexpected blur dependency: {forbidden}");
    }
}

// Mirrors shader interpolation. Linear
// interpolation spreads a Constant step across at most one 1/256 LUT cell.
fn lookup(profile: &[f32; crate::glow_ramp::GLOW_RAMP_SAMPLES], x: f32) -> f32 {
    let position = x.clamp(0.0, 1.0) * 256.0;
    let lower = position.floor() as usize;
    let upper = (lower + 1).min(256);
    let t = position - lower as f32;
    (profile[lower] * (1.0 - t) + profile[upper] * t).clamp(0.0, 1.0)
}

fn coordinate(c: [f32; 3]) -> f32 {
    let luminance = c[0].max(0.0) * 0.2126
        + c[1].max(0.0) * 0.7152
        + c[2].max(0.0) * 0.0722;
    1.0 / (1.0 + luminance.max(0.0))
}

fn profiled_extract(c: [f32; 3], threshold: f32, profile: &[f32; crate::glow_ramp::GLOW_RAMP_SAMPLES]) -> [f32; 3] {
    let brightness = c[0].max(c[1]).max(c[2]);
    let excess = (brightness - threshold.max(0.0)).max(0.0);
    let drive = excess / (1.0 + excess / 12.0);
    let amount = drive / brightness.max(1.0e-6);
    let gain = lookup(profile, coordinate(c));
    c.map(|channel| ((channel * amount) * gain).clamp(0.0, 65504.0))
}

#[test]
fn glow_coordinate_maps_linear_hdr_bright_left_and_black_right() {
    assert_eq!(coordinate([0.0; 3]), 1.0);
    assert_eq!(coordinate([-1.0; 3]), 1.0);
    let dark = coordinate([0.1; 3]);
    let low = coordinate([1.0; 3]);
    let bright = coordinate([100.0; 3]);
    assert!(0.0 < bright && bright < low && low < dark && dark < 1.0);
    // The input is linear scene RGB: display exposure is absent from this mapping.
    assert_eq!(coordinate([4.0, 2.0, 1.0]), 1.0 / (1.0 + (4.0 * 0.2126 + 2.0 * 0.7152 + 0.0722)));
}

#[test]
fn glow_flat_profiles_apply_one_gain_after_the_shoulder() {
    for c in [[0.0; 3], [0.5, 0.25, 0.125], [1.0, 0.5, 0.25], [4.0, 2.0, 1.0], [65504.0, 32752.0, 16376.0]] {
        let original = extract(c, 1.0);
        for gain in [0.0_f32, 0.25, 0.5, 1.0] {
            let profile = crate::glow_ramp::samples(&pion_ui::ScalarRamp::flat(gain));
            let actual = profiled_extract(c, 1.0, &profile);
            for (value, expected) in actual.iter().zip(original.map(|v| v * gain)) {
                assert!((*value - expected).abs() < 1.0e-5);
            }
            if gain == 1.0 { assert_eq!(actual, original); }
            assert_eq!(actual[1], actual[0] * 0.5);
            assert_eq!(actual[2], actual[0] * 0.25);
        }
    }
}

#[test]
fn glow_profile_changes_only_corresponding_brightness_ranges() {
    let mut profile = [1.0; crate::glow_ramp::GLOW_RAMP_SAMPLES];
    // For neutral HDR, L=3 maps to 0.25; L=1 maps to 0.5.
    profile[64] = 0.25;
    let bright = [3.0, 3.0, 3.0];
    let dim = [1.0, 1.0, 1.0];
    let bright_result = profiled_extract(bright, 0.5, &profile);
    let dim_result = profiled_extract(dim, 0.5, &profile);
    for (value, expected) in bright_result.iter().zip(extract(bright, 0.5).map(|v| v * 0.25)) {
        assert!((*value - expected).abs() < 1.0e-5);
    }
    assert_eq!(dim_result, extract(dim, 0.5));
    profile[64] = 0.0;
    assert!(profiled_extract(bright, 0.5, &profile).iter().all(|v| *v < 1.0e-5));
    assert_eq!(profiled_extract(dim, 0.5, &profile), dim_result);
}

#[test]
fn glow_lookup_uses_bright_dark_endpoints_and_interpolates() {
    let mut profile = [0.0; crate::glow_ramp::GLOW_RAMP_SAMPLES];
    profile[0] = 1.0;
    profile[256] = 0.25;
    assert_eq!(lookup(&profile, -1.0), 1.0);
    assert_eq!(lookup(&profile, 2.0), 0.25);
    assert_eq!(lookup(&profile, 0.5 / 256.0), 0.5);
    assert_eq!(lookup(&profile, 255.5 / 256.0), 0.125);
    assert_eq!(lookup(&profile, 0.0), 1.0);
    assert_eq!(lookup(&profile, 1.0), 0.25);
}

#[test]
fn shoulder_precedes_profile_and_zero_profile_cannot_add_light() {
    let zero = crate::glow_ramp::samples(&pion_ui::ScalarRamp::flat(0.0));
    let one = crate::glow_ramp::samples(&pion_ui::ScalarRamp::flat(1.0));
    for c in [[0.0; 3], [0.5, 0.25, 0.125], [1.0, 0.5, 0.25]] {
        assert_eq!(profiled_extract(c, 1.0, &one), [0.0; 3]);
    }
    assert_eq!(profiled_extract([4.0, 2.0, 1.0], 1.0, &zero), [0.0; 3]);
}
