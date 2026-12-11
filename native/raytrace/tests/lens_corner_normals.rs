// SPDX-License-Identifier: MIT
// Standalone numerical regression for the finite shading-only octagon blend.
// Also runnable with `rustc --test tests/lens_corner_normals.rs`.
const SHADER: &str = include_str!("../src/shaders/lens_geometry.wgsl");

fn gradient(q: [f64; 2], corner: f64, edge: f64) -> [f64; 2] {
    let diagonal = (q[0] + q[1] + corner) * std::f64::consts::FRAC_1_SQRT_2;
    let nearest = q[0].max(q[1]).max(diagonal);
    let width = (edge * 0.75).min(corner * 0.25);
    let weights = [q[0], q[1], diagonal].map(|side| {
        let t = (1.0 + (side - nearest) / width).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    });
    let g = [
        weights[0] + weights[2] * std::f64::consts::FRAC_1_SQRT_2,
        weights[1] + weights[2] * std::f64::consts::FRAC_1_SQRT_2,
    ];
    let length = g[0].hypot(g[1]);
    [g[0] / length, g[1] / length]
}

#[test]
fn normal_junction_is_continuous_and_plane_interiors_stay_exact() {
    let corner = 0.08;
    let edge = 0.02;
    // X side and diagonal tie halfway through the original L4 bevel.
    let x = -edge * 0.5;
    let junction_y = (std::f64::consts::SQRT_2 - 1.0) * x - corner;
    let before = gradient([x, junction_y - 1.0e-8], corner, edge);
    let after = gradient([x, junction_y + 1.0e-8], corner, edge);
    assert!((before[0] - after[0]).hypot(before[1] - after[1]) < 1.0e-5);
    assert_eq!(gradient([x, -0.2], corner, edge), [1.0, 0.0]);
    let diagonal = gradient([-0.04, -0.04], corner, edge);
    assert!((diagonal[0] - std::f64::consts::FRAC_1_SQRT_2).abs() < 1.0e-12);
    assert_eq!(gradient([-0.2, x], corner, edge), [0.0, 1.0]);
}

#[test]
fn junction_normals_are_finite_unit_and_axis_symmetric() {
    for corner in [0.001, 0.01, 0.08] {
        for edge in [0.001, 0.02, 0.07] {
            for i in 0..101 {
                for j in 0..101 {
                    let q = [-0.002 * f64::from(i), -0.002 * f64::from(j)];
                    let g = gradient(q, corner, edge);
                    let swapped = gradient([q[1], q[0]], corner, edge);
                    assert!((g[0].hypot(g[1]) - 1.0).abs() < 1.0e-12);
                    assert!((g[0] - swapped[1]).abs() < 1.0e-12);
                    assert!((g[1] - swapped[0]).abs() < 1.0e-12);
                }
            }
        }
    }
}

#[test]
fn shader_keeps_blend_in_gradient_and_original_face_height() {
    let gradient = SHADER.split("fn lens_side_gradient").nth(1).unwrap()
        .split("fn lens_signed_gradient").next().unwrap();
    assert!(gradient.contains("min(shape.edge * 0.75, shape.corner * 0.25)"));
    assert!(gradient.contains("let weight = smoothstep"));
    let face = SHADER.split("fn lens_face").nth(1).unwrap()
        .split("fn lens_coverage_span").next().unwrap();
    assert!(face.contains("d <= -shape.edge"));
    assert!(face.contains("let d = lens_side(abs(p), shape)"));
    assert!(face.contains("return LensFace(z - shape.edge + shape.edge * y, n, true)"));
}
