// SPDX-License-Identifier: MIT

#[test]
fn rounded_projection_agrees_with_the_swept_field() {
    use crate::scene::glass_shape::{distance, projected};

    let half = [0.16, 0.12, 0.075];
    let (corner, edge) = (0.07, 0.012);
    for (xy, expected_front) in [([0.0, 0.0], 0.075), ([0.147, 0.0], 0.075), ([0.16, 0.0], 0.063)] {
        let (side, front) = projected(xy, half, corner, edge);
        assert!(side <= 0.0 && (front - expected_front).abs() < 3e-6, "{xy:?}");
        for z in [front, -front] {
            assert!(distance([xy[0], xy[1], z], half, corner, edge).abs() < 1e-6);
        }
    }
    let (_, rolled) = projected([0.157, 0.0], half, corner, edge);
    assert!(rolled > 0.063 && rolled < 0.075);
    assert!(projected([0.16 + 1e-5, 0.0], half, corner, edge).0 > 0.0);
    assert!(projected([0.155, 0.115], half, corner, edge).0 > 0.0);
    // Projection returns distance *outside* the silhouette. The signed field
    // distinguishes a genuine interior point from one on the outline.
    assert_eq!(projected([0.10, 0.08], half, corner, edge).0, 0.0);
    assert!(distance([0.10, 0.08, 0.0], half, corner, edge) < 0.0);
}

#[test]
fn lens_uses_distinct_registered_surfaces_and_protects_reflection_and_core() {
    let optics = include_str!("shaders/lens_optics.wgsl");
    let resolve = include_str!("shaders/resolve.wgsl");
    assert!(optics.contains("vec4u(lens_input.x, ui_material.indices.x, ui_style.indices.xy)"));
    assert!(include_str!("shaders/lens_geometry.wgsl").contains("p.data.w == 3000u + slot"));
    assert!(optics.contains("if (!lens_registered(p, slot)) { continue; }"));
    assert!(optics.contains("if (z > nearest_z)"));
    assert!(optics.contains("guide = vec4f(front.normal.xy, LENS_CAMERA_Z - z, f32(id))"));
    assert!(optics.contains("transmitted + reflected"));
    assert!(optics.contains("var reflection = lens_hdr(reflected)"));
    assert!(optics.contains("textureStore(out_reflection, pixel, reflection)"));
    assert!(resolve.contains("reflected*max(u.look.x,0.0)+front.exposed"));
}

#[test]
fn lens_samples_original_media_and_adds_the_finite_light_core_separately() {
    let optics = include_str!("shaders/lens_optics.wgsl");
    let (optical_module, display_module) = crate::renderer::material_shader_sources();
    let media = include_str!("shaders/media_sample.wgsl");
    assert!(optics.contains("if (lens_input.w != 0u) { return media_sample_position(p); }"));
    assert!(media.contains("max(view.x / source.x, view.y / source.y)"));
    assert_eq!(media.matches("textureLoad(raster_background,").count(), 4);
    assert!(media.contains("return color.rgb * color.a;"));
    assert!(optical_module.contains("lens_regular_coverage("));
    assert!(!optical_module.contains("fn lens_core("));
    assert!(display_module.contains("fn lens_core("));
    assert!(!display_module.contains("fn lens_direct("));
}
