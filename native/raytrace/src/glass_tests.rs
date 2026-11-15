// SPDX-License-Identifier: MIT
// CPU specification checks; shader compilation and device validation are separate.
fn composite(background: [f32; 3], reflection: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|i| (background[i] + reflection[i].max(0.0)).clamp(0.0, 65504.0))
}

fn gaussian_weights(sigma: f32) -> Vec<f32> {
    if sigma < 0.001 { return vec![1.0]; }
    let radius = (3.0 * sigma).ceil() as usize;
    let mut weights: Vec<f32> = (0..=radius)
        .map(|i| (-0.5 * (i as f32 / sigma).powi(2)).exp())
        .collect();
    let total = weights[0] + 2.0 * weights[1..].iter().sum::<f32>();
    for w in &mut weights { *w /= total; }
    weights
}

#[test]
fn background_and_reflection_add_without_gain() {
    let background = [0.1, 0.2, 0.3];
    let reflection = [2.0, 1.0, 0.5];
    assert_eq!(composite(background, [0.0; 3]), background);
    let result = composite(background, reflection);
    for i in 0..3 { assert!((result[i] - (background[i] + reflection[i])).abs() < 1.0e-6); }
}

#[test]
fn original_fresnel_mix_keeps_transmission_weight() {
    let f = 0.04_f32;
    let transmitted = [(1.0-f)*0.7; 3];
    let reflected = [f*1.3; 3];
    let expected = [(1.0-f)*0.7+f*1.3; 3];
    assert_eq!(composite(transmitted, reflected), expected);
}

#[test]
fn gaussian_preserves_constant_and_zero_is_identity() {
    assert_eq!(gaussian_weights(0.0), vec![1.0]);
    for sigma in [0.25, 1.0, 16.0] {
        let w = gaussian_weights(sigma);
        let total = w[0] + 2.0 * w[1..].iter().sum::<f32>();
        assert!((total - 1.0).abs() < 1.0e-5);
        assert!((total * 7.0 - 7.0).abs() < 1.0e-4);
    }
}

#[test]
fn half_size_sampling_centers_are_inverse_for_odd_dimensions() {
    for full in [1_u32, 3, 5, 64, 65, 1281] {
        let half = full.div_ceil(2);
        for i in 0..half {
            let center = (i as f64+0.5)*full as f64/half as f64-0.5;
            let reconstructed = (center+0.5)*half as f64/full as f64-0.5;
            assert!((reconstructed-i as f64).abs() < 1e-10);
        }
    }
}

#[test]
fn shader_contract_keeps_display_and_history_separate() {
    let shader = include_str!("shaders/glass.wgsl");
    let denoise = include_str!("shaders/denoise.wgsl");
    let entries = ["fn background_downsample(", "fn background_blur_h(", "fn background_blur_v(", "fn composite("];
    let positions: Vec<_> = entries.iter().map(|entry| shader.find(entry).unwrap()).collect();
    assert!(positions.windows(2).all(|p| p[0] < p[1]));
    assert!(shader.contains("texture_storage_2d<rgba16float, write>"));
    assert!(shader.contains("glass: vec4f, post: vec4f"));
    assert!(!shader.contains("u.glass."));
    assert!(shader.contains("let reflected = max(textureLoad(reflection,p,0).xyz,vec3f(0.0));"));
    assert!(shader.contains("var color = base+reflected;"));
    assert!(shader.contains("color = background+reflected;"));
    assert_eq!(shader.matches("reflected").count(), 3);
    assert!(shader.contains("clamp(u.post.x*u.post.x,0.0,1.0)"));
    assert!(denoise.contains("texture_storage_2d<rgba16float, write>"));
    assert!(denoise.contains("glass: vec4f, post: vec4f"));
    assert!(!denoise.contains("center.w"));
}
