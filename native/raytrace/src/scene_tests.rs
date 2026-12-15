use super::*;
use crate::glass_surface::GlassSurface;
use pion_ui::ScalarRamp;
use std::collections::BTreeMap;

fn surface() -> GlassSurface {
    GlassSurface { x: 100.0, y: 200.0, width: 80.0, height: 40.0,
        viewport_width: 800.0, viewport_height: 500.0, corner_radius: 20.0 }
}

fn primitive(scene: &Scene, id: u32) -> &GpuPrimitive {
    scene.primitives.iter().find(|p| p.data[3] == id).unwrap()
}

#[test]
fn glass_only_reference_keeps_material_slots_even_when_disabled() {
    let scene = Scene::reference(true);
    let off = Scene::reference(false);
    assert_eq!(scene.primitives.len(), 1);
    assert_eq!(scene.nodes.len(), 1);
    assert_eq!(scene.materials.len(), 4);
    let main = *primitive(&scene, 3000);
    assert_eq!(main.data, [ROUNDED_BOX, 0, 0, 3000]);
    assert_eq!(main.a, [0.30, 0.02, GLASS_FRONT_Z - GLASS_FULL_THICKNESS * 0.5, 0.070]);
    assert_eq!(main.b, [0.16, 0.12, GLASS_FULL_THICKNESS * 0.5, GLASS_EDGE_WIDTH_DEFAULT]);
    let glass = scene.materials[0];
    assert_eq!(glass.base, [0.94, 0.98, 1.0, GLASS_ROUGHNESS_DEFAULT]);
    assert_eq!(glass.optical, [0.0, 1.0, 1.5, GLASS_REFLECTANCE_DEFAULT]);
    assert_eq!(glass.absorption, [0.24, 0.09, 0.04, 0.0]);
    assert_eq!(glass.emission, [0.0; 4]);
    assert!(off.primitives.is_empty() && off.nodes.is_empty());
    assert_eq!(off.pick([0.30, 0.02], 0.0), None);
    assert_eq!(bytemuck::cast_slice::<_, u8>(&off.materials), bytemuck::cast_slice::<_, u8>(&scene.materials));
    scene.validate().unwrap();
    off.validate().unwrap();
}

#[test]
fn attachment_layout_and_pose_remain_independent() {
    let mut scene = Scene::reference(true);
    let s = surface();
    assert_eq!(scene.set_ui_glass(Some(s), GLASS_EDGE_WIDTH_DEFAULT), Ok(true));
    assert_eq!(scene.set_ui_glass(Some(s), GLASS_EDGE_WIDTH_DEFAULT), Ok(false));
    let button = *primitive(&scene, 3001);
    let (center, half, corner) = s.world_geometry().unwrap();
    assert_eq!(button.data, [ELLIPSE_GLASS, 1, 0, 3001]);
    assert_eq!(button.a[..2], center);
    assert_eq!(button.b[..2], half);
    assert_eq!(button.a[3], corner);
    assert!((button.a[2] - button.b[2] - 0.325).abs() < 1e-6);
    assert!((button.a[2] + button.b[2] - 0.475).abs() < 1e-6);
    let diag = half.map(|v| v * std::f32::consts::FRAC_1_SQRT_2);
    let extent = [half[0], half[1], button.b[2]];
    let (distance, z) = glass_shape::ellipse_projected(diag, extent, button.b[3]);
    assert!(distance < 1e-7);
    assert!((z - (button.b[2] - button.b[3])).abs() < 2e-4);
    assert!(glass_shape::ellipse_projected(half, extent, button.b[3]).0 > 0.0);
    assert!(scene.set_pose(0.0, &BTreeMap::from([(3000, [0.1, 0.0]), (3001, [0.2, 0.0])])));
    assert_eq!(primitive(&scene, 3001).a, button.a);
    assert!(scene.set_glass_edge_width(0.07));
    assert_eq!(primitive(&scene, 3001).b[3], corner);
    assert!(scene.set_glass_reflectance(0.2));
    assert!(scene.set_glass_roughness(0.2));
    assert_eq!(scene.materials[1].optical[3], 0.2);
    scene.validate().unwrap();
    assert_eq!(scene.set_ui_glass(None, GLASS_EDGE_WIDTH_DEFAULT), Ok(true));
    assert_eq!(scene.set_ui_glass(None, GLASS_EDGE_WIDTH_DEFAULT), Ok(false));
    scene.validate().unwrap();
    assert!(Scene::reference(false).set_ui_glass(Some(s), GLASS_EDGE_WIDTH_DEFAULT).is_err());
}

#[test]
fn legacy_preferences_leave_optics_and_pose_unchanged() {
    let mut scene = Scene::reference(true);
    let offsets = BTreeMap::from([(3000, [0.08, -0.04])]);
    assert!(scene.set_pose(0.0, &offsets));
    let before = *primitive(&scene, 3000);
    let material = scene.materials[0];
    let node = scene.nodes[0];
    let params = SceneParameters { curve_width: 1.6, particle_size: 2.0, ..SceneParameters::default() };
    let ramps = SceneRamps { curve_brightness: ScalarRamp::flat(0.75), ..SceneRamps::default() };
    assert!(scene.set_parameters(params));
    assert!(scene.set_ramps(ramps));
    assert_eq!(scene.parameters, params);
    assert_eq!(scene.ramps, ramps);
    assert_eq!(bytemuck::bytes_of(primitive(&scene, 3000)), bytemuck::bytes_of(&before));
    assert_eq!(bytemuck::bytes_of(&scene.materials[0]), bytemuck::bytes_of(&material));
    assert_eq!(bytemuck::bytes_of(&scene.nodes[0]), bytemuck::bytes_of(&node));
    assert!(!scene.set_pose(123.0, &offsets));
    assert!(!scene.set_pose(f64::NAN, &BTreeMap::new()));
    assert!(scene.set_pose(123.0, &BTreeMap::from([(3000, [9.0, f32::NAN])])));
    let rest = scene.rest_primitives[0].a;
    assert_eq!(scene.primitives[0].a, [rest[0] + 4.0, rest[1], rest[2], rest[3]]);
    assert!(scene.set_pose(123.0, &BTreeMap::new()));
    assert_eq!(primitive(&scene, 3000).a, rest);
    assert!(!scene.set_pose(123.0, &BTreeMap::from([(1, [4.0; 2]), (1000, [4.0; 2])])));
    scene.validate().unwrap();
}

#[test]
fn independent_ui_appearances_preserve_current_and_rest_geometry() {
    let mut scene = Scene::reference(true);
    let s = surface();
    scene.set_ui_glass(Some(s), GLASS_EDGE_WIDTH_DEFAULT).unwrap();
    scene.set_sidebar_glass(Some(s), GLASS_EDGE_WIDTH_DEFAULT).unwrap();
    scene.set_topbar_glass(Some(s), GLASS_EDGE_WIDTH_DEFAULT).unwrap();
    let offsets = BTreeMap::from([(3000, [0.08, -0.04]), (3002, [0.2, 0.0]), (3003, [0.2, 0.0])]);
    assert!(scene.set_pose(0.0, &offsets));
    let before = [primitive(&scene, 3000).a, scene.rest_primitives[0].a];
    assert_ne!(before[0], before[1]);
    assert_eq!(scene.set_ui_appearance(3000, 0.02, 0.2, GLASS_REFLECTANCE_DEFAULT), Ok((true, true)));
    assert_eq!(scene.set_ui_appearance(3002, 0.07, 0.3, 3.0), Ok((true, true)));
    assert_eq!(scene.set_ui_appearance(3002, 0.07, 0.3, 3.0), Ok((false, false)));
    assert_eq!([primitive(&scene, 3000).a, scene.rest_primitives[0].a], before);
    assert_eq!(primitive(&scene, 3000).b[3], 0.02);
    assert_eq!(scene.primitives[0].b, scene.rest_primitives[0].b);
    assert_eq!(scene.materials[2].optical[3], 3.0);
    for i in [0, 1, 3] { assert_eq!(scene.materials[i].optical[3], GLASS_REFLECTANCE_DEFAULT); }
    for (id, edge, roughness) in [(3004, 0.01, 0.1), (3000, f32::NAN, 0.1), (3000, 0.01, -0.01)] {
        assert!(scene.set_ui_appearance(id, edge, roughness, 0.4).is_err());
    }
    assert!(!scene.set_pose(0.0, &offsets));
    assert!(scene.set_ui_appearance(3002, 0.08, 0.5, 6.0).is_ok());
    scene.validate().unwrap();
    scene.rest_primitives[0].data[1] = 3;
    assert!(scene.set_ui_appearance(3000, 0.03, 0.3, 0.4).is_err());
    assert_eq!(scene.primitives[0].b[3], 0.02);
    assert!(scene.validate().is_err());
}

#[test]
fn square_panel_bevel_matches_projection_and_tiny_bounds() {
    let mut scene = Scene::reference(true);
    let s = GlassSurface { x: 0.0, y: 0.0, width: 120.0, height: 500.0, corner_radius: 0.0, ..surface() };
    scene.set_sidebar_glass(Some(s), GLASS_EDGE_WIDTH_DEFAULT).unwrap();
    scene.set_topbar_glass(Some(GlassSurface { width: 800.0, height: 52.0, ..s }), GLASS_EDGE_WIDTH_DEFAULT).unwrap();
    for id in [3002, 3003] {
        let p = primitive(&scene, id);
        let half = [p.b[0], p.b[1], p.b[2]];
        assert_eq!(p.a[3], 0.0);
        assert_eq!(p.b[3], GLASS_EDGE_WIDTH_DEFAULT);
        let project = |x| glass_shape::projected([x, 0.0], half, 0.0, p.b[3]).1;
        let x = half[0] - p.b[3] * 0.5;
        assert!(project(0.0) > project(x) && project(x) > project(half[0]));
        assert!(glass_shape::distance([x, 0.0, project(x)], half, 0.0, p.b[3]).abs() < 2e-6);
    }
    let tiny = GlassSurface { width: 2.0, height: 4.0, ..s };
    scene.set_glass_surface(tiny, 0.07).unwrap();
    scene.set_sidebar_glass(Some(tiny), 0.07).unwrap();
    for id in [3000, 3002] {
        let p = primitive(&scene, id);
        assert_eq!(p.b[3], p.b[0].min(p.b[1]));
    }
    scene.validate().unwrap();
}

#[test]
fn rounded_glass_projection_matches_surface_at_default_and_maximum_bevel() {
    let half = [0.16, 0.12, GLASS_FULL_THICKNESS * 0.5];
    let corner = glass_shape::GLASS_CORNER_RADIUS;
    let diagonal = corner * std::f32::consts::FRAC_1_SQRT_2;
    let contour = [half[0] - corner + diagonal, half[1] - corner + diagonal];
    for edge in [GLASS_EDGE_WIDTH_DEFAULT, GLASS_EDGE_WIDTH_MAX] {
        let distance = |p| glass_shape::distance(p, half, corner, edge);
        assert!(distance([0.0, 0.0, 0.0]) < 0.0);
        assert!(distance([half[0], half[1], 0.0]) > 0.0);
        for [x, y] in [[0.0, 0.0], [half[0] - edge * 0.5, 0.0], contour] {
            let (outline, z) = glass_shape::projected([x, y], half, corner, edge);
            assert!(outline < 1e-6 && z.is_finite());
            assert!(distance([x, y, z]).abs() < 2e-6);
            let gradient = std::array::from_fn::<_, 3, _>(|axis| {
                let mut a = [x, y, z]; let mut b = a;
                a[axis] += 1e-5; b[axis] -= 1e-5;
                (distance(a) - distance(b)) / 2e-5
            });
            let length = gradient.iter().map(|d| d * d).sum::<f32>().sqrt();
            assert!(length.is_finite() && length > 0.01);
        }
    }
}

#[test]
fn registered_ui_panels_pick_independently_and_clear_on_removal() {
    let sidebar = GlassSurface { x: 0.0, y: 4.0, width: 16.0, height: 56.0,
        viewport_width: 128.0, viewport_height: 64.0, corner_radius: 3.0 };
    let topbar = GlassSurface { x: 24.0, y: 0.0, width: 100.0, height: 10.0, ..sidebar };
    let attachment = GlassSurface { x: 72.0, y: 24.0, width: 32.0, height: 32.0,
        corner_radius: 8.0, ..sidebar };
    let mut scene = Scene::reference(true);
    let edge = GLASS_EDGE_WIDTH_DEFAULT;
    assert!(scene.set_sidebar_glass(Some(sidebar), edge).unwrap());
    assert!(scene.set_topbar_glass(Some(topbar), edge).unwrap());
    assert!(scene.set_ui_glass(Some(attachment), edge).unwrap());
    let world = |x: f32, y: f32| [0.8 + (x - 128.0) / 64.0, 0.5 - y / 64.0];
    let probes = [(world(8.0, 40.0), 3002), (world(80.0, 5.0), 3003), (world(88.0, 40.0), 3001)];
    for (at, id) in probes { assert_eq!(scene.pick(at, 0.0), Some(id)); }
    assert!(!scene.set_sidebar_glass(Some(sidebar), edge).unwrap());
    assert!(!scene.set_topbar_glass(Some(topbar), edge).unwrap());
    assert!(scene.set_sidebar_glass(None, edge).unwrap());
    assert!(scene.set_topbar_glass(None, edge).unwrap());
    assert!(scene.set_ui_glass(None, edge).unwrap());
    for (at, id) in probes { assert_ne!(scene.pick(at, 0.0), Some(id)); }
    scene.validate().unwrap();
}

#[test]
fn front_selection_prefers_actual_hit_then_depth_and_respects_visibility() {
    let mut scene = Scene::reference(true);
    let mut back = *primitive(&scene, 3000);
    back.a[0] = 0.0;
    back.a[1] = 0.0;
    let mut front = back;
    front.data[3] = 3002;
    front.a[2] += 0.1;
    front.a[0] = back.b[0] + 0.01;
    scene.primitives = vec![front, back];
    assert_eq!(scene.pick([0.0, 0.0], 0.02), Some(3000));
    scene.primitives[0].a[0] = 0.0;
    assert_eq!(scene.pick([0.0, 0.0], 0.02), Some(3002));
    assert_eq!(scene.pick_ui_filtered([0.0, 0.0], 0.02, [true, true, false, true]), Some(3000));
    assert_eq!(scene.pick_ui_filtered([0.0, 0.0], 0.02, [false; 4]), None);
}

#[test]
fn measured_seam_has_a_square_cut_and_independent_depth() {
    let mut scene = Scene::reference(true);
    for (w, h, width, edge) in [(1920., 1382., 117.33_f32, 0.054), (1920., 1382., 416., 0.054), (1280., 800., 117.33, 0.005)] {
        let world = |x: f32, y: f32| [0.8 + (x - w) / h, 0.5 - y / h];
        let rail = GlassSurface { x: 0.0, y: 0.0, width, height: h,
            viewport_width: w, viewport_height: h, corner_radius: 0.0 };
        let bar = GlassSurface { x: width, width: w - width, height: 91.0, corner_radius: 0.0, ..rail };
        scene.set_sidebar_glass(Some(rail), edge).unwrap();
        scene.set_topbar_glass(Some(bar), edge).unwrap();
        let [r, b] = scene.joined_panels().unwrap();
        assert_eq!(r.a, primitive(&scene, 3002).a);
        let lip = r.a[2] + (r.b[2] - r.b[3]);
        assert!((lip - (b.a[2] + b.b[2])).abs() < 3.0e-7);
        assert!(b.a[2] - b.b[2] > 0.0);
        let cut = (r.a[0] + r.b[0]) - b.a[0];
        let project_bar = |x, y| {
            let at = world(x, y);
            glass_shape::projected_cut([at[0] - b.a[0], at[1] - b.a[1]],
                [b.b[0], b.b[1], b.b[2]], b.a[3], b.b[3], Some(cut))
        };
        for y in [0.1, 12.0, 45.5, 79.0, 90.9] {
            assert!(project_bar(width - 0.1, y).0 > 0.0);
            assert_eq!(project_bar(width + 0.1, y), project_bar(width + 10.0, y));
            assert_eq!(scene.pick(world(width - 0.1, y), 0.0), Some(3002));
            assert_eq!(scene.pick(world(width + 0.1, y), 0.0), Some(3003));
            assert_ne!(scene.pick_ui_filtered(world(width - 0.1, y), 0.0, [true, true, false, true]), Some(3003));
        }
        assert!(project_bar(width + 0.1, 90.9).1 < b.b[2]);
        scene.validate().unwrap();
        for dx in [0.02, -0.02, -60.0] {
            scene.set_topbar_glass(Some(GlassSurface { x: width + dx, ..bar }), edge).unwrap();
            assert!(scene.joined_panels().is_none());
        }
        scene.set_topbar_glass(Some(bar), edge).unwrap();
        assert!(scene.joined_panels().is_some());
        scene.set_sidebar_glass(None, edge).unwrap();
        assert!(scene.joined_panels().is_none());
        scene.validate().unwrap();
    }
}

#[test]
fn glass_material_clamps_without_changing_geometry_or_other_lanes() {
    let mut scene = Scene::reference(true);
    let mut expected = scene.materials.clone();
    let before = scene.primitives[0];
    assert!(!scene.set_glass_reflectance(f32::NAN));
    assert!(!scene.set_glass_roughness(f32::INFINITY));
    assert!(scene.set_glass_reflectance(1.0));
    assert!(scene.set_glass_reflectance(5.0));
    assert!(scene.set_glass_roughness(-1.0));
    assert!(!scene.set_glass_reflectance(5.0));
    assert!(!scene.set_glass_roughness(-1.0));
    for m in &mut expected { m.optical[3] = GLASS_REFLECTANCE_MAX; m.base[3] = GLASS_ROUGHNESS_MIN; }
    assert_eq!(bytemuck::cast_slice::<_, u8>(&scene.materials), bytemuck::cast_slice::<_, u8>(&expected));
    assert_eq!(bytemuck::bytes_of(&scene.primitives[0]), bytemuck::bytes_of(&before));
    scene.validate().unwrap();
}

#[test]
fn bvh_builder_keeps_median_partitions_and_validator_rejects_bad_leaves() {
    let p = Scene::reference(true).primitives[0];
    let mut distributed: Vec<_> = (0..9).rev().map(|i| {
        let mut p = p;
        p.a[0] = i as f32;
        p
    }).collect();
    let nodes = build_bvh(&mut distributed);
    assert_eq!(nodes[0].meta[3], 0);
    assert!(nodes.iter().all(|node| node.meta[3] <= 4));
    let split = distributed[..4].iter().map(|p| p.a[0]).reduce(f32::max).unwrap();
    assert!(distributed[4..].iter().all(|p| p.a[0] > split));

    let mut scene = Scene::reference(true);
    assert_eq!(scene.required_bvh_stack(), 1);
    scene.nodes[0].min[0] = scene.nodes[0].max[0];
    assert!(scene.validate().is_err());
    let mut scene = Scene::reference(true);
    scene.nodes[0].meta[0] = 1;
    assert!(scene.validate().is_err());
    let mut scene = Scene::reference(true);
    scene.nodes[0].meta[2] = u32::MAX;
    assert!(scene.validate().is_err());
    let mut scene = Scene::reference(true);
    scene.primitives[0].data[1] = u32::MAX;
    assert!(scene.validate().is_err());
}
