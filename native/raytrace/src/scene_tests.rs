use super::*;

use std::collections::{BTreeMap, BTreeSet};

#[test]
fn ui_glass_topology_pose_edges_and_validation() {
    use crate::glass_surface::GlassSurface;
    let surface = GlassSurface { x: 100.0, y: 200.0, width: 80.0, height: 40.0,
        viewport_width: 800.0, viewport_height: 500.0, corner_radius: 20.0 };
    let mut scene = Scene::reference(true);
    let materials = scene.materials.len();
    assert_eq!(scene.set_ui_glass(Some(surface), GLASS_EDGE_WIDTH_DEFAULT), Ok(true));
    assert_eq!(scene.set_ui_glass(Some(surface), GLASS_EDGE_WIDTH_DEFAULT), Ok(false));
    let index = scene.primitives.iter().position(|p| p.data[3] == 3001).unwrap();
    let button = scene.primitives[index];
    let main = scene.primitives.iter().find(|p| p.data[3] == 3000).unwrap();
    let (center, half, corner) = surface.world_geometry().unwrap();
    assert_eq!([button.a[0], button.a[1]], center);
    assert_eq!([button.b[0], button.b[1]], half);
    assert_eq!(button.a[3], corner);
    assert_eq!(button.data[0], ELLIPSE_GLASS);
    let diagonal = [half[0] * std::f32::consts::FRAC_1_SQRT_2, half[1] * std::f32::consts::FRAC_1_SQRT_2];
    let (distance, z) = glass_shape::ellipse_projected(diagonal, [half[0], half[1], button.b[2]], button.b[3]);
    assert!(distance < 1.0e-7);
    assert!((z - (button.b[2] - button.b[3])).abs() < 2.0e-4, "diagonal follows the true ellipse perimeter");
    assert!(glass_shape::ellipse_projected([half[0], half[1]], [half[0], half[1], button.b[2]], button.b[3]).0 > 0.0);
    assert_ne!(button.data[1], main.data[1]);
    assert_eq!(scene.materials.len(), materials);
    assert!((button.a[2] - button.b[2] - 0.325).abs() < 1e-6);
    assert!((button.a[2] + button.b[2] - 0.475).abs() < 1e-6);
    assert!(scene.validate().is_ok());
    assert!(scene.set_pose(0.0, &BTreeMap::from([(3000, [0.1, 0.0]), (3001, [0.2, 0.0])])));
    assert_eq!(scene.primitives[index].a, button.a);
    assert!(!scene.last_pose_affects_background() && !scene.last_pose_affects_fog());
    assert!(scene.set_glass_edge_width(0.07));
    assert_eq!(scene.primitives[index].b[3], corner);
    assert_eq!(scene.primitives[index].b, scene.rest_primitives[index].b);
    assert_eq!(scene.primitives[index].b, scene.baseline_primitives[index].b);
    assert!(scene.set_glass_reflectance(0.2));
    assert!(scene.set_glass_roughness(0.2));
    assert_eq!(scene.materials[button.data[1] as usize].optical[3], 0.2);
    assert!(scene.validate().is_ok());
    scene.rest_primitives[index].a[0] += 1.0;
    assert!(scene.validate().is_err());
    scene.rest_primitives[index] = scene.primitives[index];
    scene.primitives[index].a[2] = GLASS_FRONT_Z;
    assert!(scene.validate().is_err());
    scene.primitives[index] = scene.rest_primitives[index];
    let background = scene.primitives.iter().position(|p| p.data[0] == SPHERE).unwrap();
    let original = scene.primitives[background];
    scene.primitives[background].a[2] = GLASS_FRONT_Z;
    assert_eq!(scene.validate().unwrap_err(), "hybrid background must be behind glass");
    scene.primitives[background] = original;
    assert_eq!(scene.set_ui_glass(None, GLASS_EDGE_WIDTH_DEFAULT), Ok(true));
    assert_eq!(scene.set_ui_glass(None, GLASS_EDGE_WIDTH_DEFAULT), Ok(false));
    assert!(scene.validate().is_ok());
    assert!(scene.set_parameters(SceneParameters { particle_size: 2.0, ..SceneParameters::default() }));
    assert!(scene.set_pose(4.0, &BTreeMap::new()));
    assert!(scene.validate().is_ok());
    let mut disabled = Scene::reference(false);
    assert!(disabled.set_ui_glass(Some(surface), GLASS_EDGE_WIDTH_DEFAULT).is_err());
    assert_eq!(disabled.set_ui_glass(None, GLASS_EDGE_WIDTH_DEFAULT), Ok(false));
}

#[test]
fn topbar_glass_preserves_other_panels_and_pose() {
    let mut scene=Scene::reference(true);
    let bar=crate::glass_surface::GlassSurface {x:120.0,y:12.0,width:600.0,height:52.0,viewport_width:800.0,viewport_height:600.0,corner_radius:12.0};
    assert!(scene.set_topbar_glass(Some(bar),GLASS_EDGE_WIDTH_DEFAULT).unwrap());
    scene.validate().unwrap();
    let before=*scene.primitives.iter().find(|p|p.data[3]==3003).unwrap();
    assert!(!scene.set_topbar_glass(Some(bar),GLASS_EDGE_WIDTH_DEFAULT).unwrap());
    scene.set_pose(3.0,&std::collections::BTreeMap::new());
    let after=scene.primitives.iter().find(|p|p.data[3]==3003).unwrap();
    assert_eq!(before.a,after.a); assert_eq!(before.b,after.b);
    assert!(scene.set_topbar_glass(None,GLASS_EDGE_WIDTH_DEFAULT).unwrap());
    assert!(scene.primitives.iter().any(|p|p.data[3]==3000));
    scene.validate().unwrap();
}

#[test]
fn square_panel_bevel_and_small_surface_limits() {
    use crate::glass_surface::GlassSurface;
    let panel = GlassSurface { x: 0.0, y: 0.0, width: 120.0, height: 500.0,
        viewport_width: 800.0, viewport_height: 500.0, corner_radius: 0.0 };
    let mut scene = Scene::reference(true);
    scene.set_sidebar_glass(Some(panel), GLASS_EDGE_WIDTH_DEFAULT).unwrap();
    scene.set_topbar_glass(Some(GlassSurface { width: 800.0, height: 52.0, ..panel }), GLASS_EDGE_WIDTH_DEFAULT).unwrap();
    for id in [3002, 3003] {
        let p = *scene.primitives.iter().find(|p| p.data[3] == id).unwrap();
        assert_eq!(p.a[3], 0.0);
        assert_eq!(p.b[3], GLASS_EDGE_WIDTH_DEFAULT);
        assert_eq!(p.b[2] * 2.0, GLASS_FULL_THICKNESS);
        let half = [p.b[0], p.b[1], p.b[2]];
        let center = glass_shape::projected([0.0, 0.0], half, 0.0, p.b[3]).1;
        let near = glass_shape::projected([half[0] - p.b[3] * 0.5, 0.0], half, 0.0, p.b[3]).1;
        let side = glass_shape::projected([half[0], 0.0], half, 0.0, p.b[3]).1;
        assert!(center > near && near > side);
        assert!(glass_shape::distance([half[0] - p.b[3] * 0.5, 0.0, near], half, 0.0, p.b[3]).abs() < 2e-6);
    }
    scene.validate().unwrap();
    let tiny = GlassSurface { width: 2.0, height: 4.0, ..panel };
    scene.set_glass_surface(tiny, 0.07).unwrap();
    scene.set_sidebar_glass(Some(tiny), 0.07).unwrap();
    for id in [3000, 3002] {
        let p = scene.primitives.iter().find(|p| p.data[3] == id).unwrap();
        assert_eq!(p.b[3], p.b[0].min(p.b[1]));
    }
    scene.set_glass_edge_width(0.05);
    scene.set_ui_appearance(3002, 0.03, 0.1, 0.4).unwrap();
    scene.validate().unwrap();
    let i = scene.primitives.iter().position(|p| p.data[3] == 3000).unwrap();
    assert_eq!(scene.primitives[i].b[3], scene.primitives[i].b[0]);
    scene.primitives[i].b[3] = scene.primitives[i].b[0] + 0.001;
    assert_eq!(scene.validate().unwrap_err(), "invalid shape");
}

#[test]
fn square_bevel_distance_is_bounded_and_projection_matches_surface() {
    let half = [0.16, 0.12, 0.075];
    let edge = 0.025;
    let d = |p| glass_shape::distance(p, half, 0.0, edge);
    for xy in [[0.0, 0.0], [0.15, 0.0], [0.15, 0.11], [0.16, 0.12]] {
        let (outline, z) = glass_shape::projected(xy, half, 0.0, edge);
        assert_eq!(outline, 0.0);
        assert!(d([xy[0], xy[1], z]).abs() < 2e-6);
    }
    for p in [[0.15, 0.11, 0.06], [0.16, 0.12, 0.05], [0.0, 0.0, 0.0]] {
        for delta in [[0.001, 0.0, 0.0], [0.0, -0.002, 0.0], [0.001, 0.001, 0.001]] {
            let q = std::array::from_fn(|i| p[i] + delta[i]);
            let length = delta.iter().map(|v| v * v).sum::<f32>().sqrt();
            assert!((d(p) - d(q)).abs() <= length + 1e-6);
        }
    }
}

#[test]
fn sidebar_glass_lifecycle_and_validation() {
    use crate::glass_surface::GlassSurface;
    let surface = GlassSurface { x: 10.0, y: 20.0, width: 120.0, height: 400.0,
        viewport_width: 800.0, viewport_height: 500.0, corner_radius: 12.0 };
    let mut scene = Scene::reference(true);
    assert_eq!(scene.set_sidebar_glass(Some(surface), GLASS_EDGE_WIDTH_DEFAULT), Ok(true));
    assert_eq!(scene.set_sidebar_glass(Some(surface), GLASS_EDGE_WIDTH_DEFAULT), Ok(false));
    let index = scene.primitives.iter().position(|p| p.data[3] == 3002).unwrap();
    let sidebar = scene.primitives[index];
    let main = scene.primitives.iter().find(|p| p.data[3] == 3000).unwrap();
    assert_eq!(sidebar.data[0], ROUNDED_BOX);
    assert_ne!(sidebar.data[1], main.data[1]);
    assert_eq!(sidebar.a[2], GLASS_FRONT_Z - GLASS_FULL_THICKNESS * 0.5);
    assert!(scene.validate().is_ok());
    scene.set_pose(1.0, &BTreeMap::from([(3002, [0.2, 0.0])]));
    assert_eq!(scene.primitives[index].a, sidebar.a);
    scene.rest_primitives[index].a[0] += 1.0;
    assert!(scene.validate().is_err());
    scene.rest_primitives[index] = sidebar;
    assert_eq!(scene.set_sidebar_glass(None, GLASS_EDGE_WIDTH_DEFAULT), Ok(true));
    assert_eq!(scene.set_sidebar_glass(None, GLASS_EDGE_WIDTH_DEFAULT), Ok(false));
    assert!(!scene.rest_primitives.iter().any(|p| p.data[3] == 3002));
    assert!(!scene.baseline_primitives.iter().any(|p| p.data[3] == 3002));
    assert!(scene.validate().is_ok());
}

#[test]
fn ui_appearance_preserves_posed_and_rest_geometry() {
    let mut scene = Scene::reference(true);
    let index = scene.primitives.iter().position(|p| p.data[3] == 3000).unwrap();
    let offsets = BTreeMap::from([(3000, [0.08, -0.04])]);
    assert!(scene.set_pose(0.0, &offsets));
    let before = [scene.primitives[index], scene.rest_primitives[index], scene.baseline_primitives[index]];
    assert_ne!(before[0].a[..2], before[1].a[..2]);
    assert_eq!(scene.set_ui_appearance(3000, 0.02, 0.2, 0.4), Ok((true, true)));
    let after = [scene.primitives[index], scene.rest_primitives[index], scene.baseline_primitives[index]];
    for (old, new) in before.iter().zip(&after) {
        assert_eq!(old.a, new.a);
        assert_eq!(old.data, new.data);
        assert_eq!(old.b[..3], new.b[..3]);
        assert_eq!(new.b[3], 0.02);
    }
    assert!(!scene.set_pose(0.0, &offsets));
    assert!(scene.validate().is_ok());

    scene.rest_primitives[index].data[1] += 1;
    assert!(scene.set_ui_appearance(3000, 0.03, 0.3, 0.4).is_err());
    assert_eq!(scene.primitives[index].b[3], 0.02);
    assert_eq!(scene.materials[scene.ui_materials[0]].base[3], 0.2);
}

#[test]
fn independent_ui_appearance_slots_and_validation() {
    let surface = crate::glass_surface::GlassSurface { x: 10.0, y: 20.0, width: 80.0, height: 40.0,
        viewport_width: 800.0, viewport_height: 500.0, corner_radius: 10.0 };
    let mut scene = Scene::reference(true);
    let count = scene.materials.len();
    scene.set_ui_glass(Some(surface), GLASS_EDGE_WIDTH_DEFAULT).unwrap();
    scene.set_sidebar_glass(Some(surface), GLASS_EDGE_WIDTH_DEFAULT).unwrap();
    scene.set_topbar_glass(Some(surface), GLASS_EDGE_WIDTH_DEFAULT).unwrap();
    let slots: Vec<_> = (3000..=3003).map(|id| scene.primitives.iter().find(|p| p.data[3] == id).unwrap().data[1] as usize).collect();
    assert_eq!(slots.iter().copied().collect::<BTreeSet<_>>().len(), 4);
    assert_eq!(scene.set_ui_appearance(3002, 0.07, 0.3, 3.0), Ok((true, true)));
    let index = scene.primitives.iter().position(|p| p.data[3] == 3002).unwrap();
    assert_eq!(scene.primitives[index].b[3], scene.primitives[index].b[0].min(scene.primitives[index].b[1]).min(scene.primitives[index].b[2]));
    assert_eq!(scene.primitives[index].b, scene.rest_primitives[index].b);
    assert_eq!(scene.primitives[index].b, scene.baseline_primitives[index].b);
    assert_eq!(scene.materials[slots[2]].optical[3], 3.0);
    for &slot in &[slots[0], slots[1], slots[3]] { assert_eq!(scene.materials[slot].optical[3], GLASS_REFLECTANCE_DEFAULT); }
    assert_eq!(scene.set_ui_appearance(3002, 0.07, 0.3, 3.0), Ok((false, false)));
    assert!(scene.set_ui_appearance(3004, 0.01, 0.1, 0.4).is_err());
    assert!(scene.set_ui_appearance(3000, f32::NAN, 0.1, 0.4).is_err());
    assert!(scene.set_ui_appearance(3000, 0.01, 0.36, 0.4).is_err());
    assert!(scene.validate().is_ok());
    scene.materials[slots[1]].base[3] = 0.36;
    assert!(scene.validate().is_err());
    scene.materials[slots[1]].base[3] = GLASS_ROUGHNESS_DEFAULT;
    let background = scene.primitives.iter().find(|p| p.data[0] == SPHERE).unwrap().data[1] as usize;
    scene.materials[background].optical[3] = 1.1;
    assert!(scene.validate().is_err());
    scene.materials[background].optical[3] = 0.0;
    scene.set_sidebar_glass(None, GLASS_EDGE_WIDTH_DEFAULT).unwrap();
    scene.set_sidebar_glass(Some(surface), GLASS_EDGE_WIDTH_DEFAULT).unwrap();
    assert_eq!(scene.primitives.iter().find(|p| p.data[3] == 3002).unwrap().data[1] as usize, slots[2]);
    assert_eq!(scene.materials.len(), count);
    assert!(scene.validate().is_ok());
}

#[test]
fn hybrid_background_depth_survives_controls_and_pose() {
    let mut scene = Scene::reference(true);
    assert!(scene.validate().is_ok());
    let mut ramps = SceneRamps::default();
    ramps.curve_width = ScalarRamp::flat(1.0);
    ramps.particle_size = ScalarRamp::flat(1.0);
    scene.set_ramps(ramps);
    for (size, brightness, saturation, speed) in [(0.25, 0.0, 0.0, 0.0), (4.0, 4.0, 2.0, 3.0)] {
        let parameters = SceneParameters { curve_width: size, particle_size: size,
            curve_brightness: brightness, particle_brightness: if brightness == 0.0 { 0.0 } else { 6.0 },
            curve_saturation: saturation, particle_saturation: saturation, motion_speed: speed };
        scene.set_parameters(parameters);
        scene.set_pose(123.0, &BTreeMap::from([(3000, [0.5, -0.4]), (1, [-0.2, 0.3])]));
        assert!(scene.validate().is_ok());
        let back = scene.primitives.iter().find(|p| p.data[0] == ROUNDED_BOX && p.data[3] == 3000)
            .map(|p| p.a[2] - p.b[2]).unwrap();
        assert!(scene.primitives.iter().filter(|p| !(p.data[0] == ROUNDED_BOX && p.data[3] == 3000))
            .all(|p| bounds(p).1[2] < back));
        assert!(scene.required_bvh_stack() <= BVH_STACK as u32);
        if size == 4.0 {
            let particle_upper = scene.primitives.iter().filter(|p| p.data[0] == SPHERE && is_particle_object(p.data[3]))
                .map(|p| bounds(p).1[2]).fold(f32::NEG_INFINITY, f32::max);
            assert!((particle_upper - 0.026951177).abs() < 0.0000001);
        }
    }
    assert!(Scene::reference(false).validate().is_ok());
}

#[test]
fn hybrid_rejects_background_intersection_and_front_but_allows_glass_off() {
    for kind in [SPHERE, CAPSULE] {
        for front in [false, true] {
            let mut scene = Scene::reference(true);
            let back = scene.primitives.iter().find(|p| p.data[0] == ROUNDED_BOX && p.data[3] == 3000)
                .map(|p| p.a[2] - p.b[2]).unwrap();
            let index = scene.primitives.iter().position(|p| p.data[0] == kind).unwrap();
            let id = scene.primitives[index].data[3];
            if kind == CAPSULE {
                for p in scene.primitives.iter_mut().filter(|p| p.data[0] == CAPSULE && p.data[3] == id) {
                    p.a[2] = back + if front { 0.1 } else { 0.0 };
                    p.b[2] = p.a[2];
                }
            } else {
                scene.primitives[index].a[2] = back + if front { 0.1 } else { 0.0 };
                for light in scene.lights.iter_mut().filter(|l| l.meta[0] as usize == index) {
                    light.position_radius = scene.primitives[index].a;
                }
            }
            scene.refit_bvh();
            assert_eq!(scene.validate().unwrap_err(), "hybrid background must be behind glass");
            // Remove glass, rebuild topology and verify all other validation remains satisfied.
            scene.primitives.retain(|p| !(p.data[0] == ROUNDED_BOX && p.data[3] == 3000));
            scene.nodes = build_bvh(&mut scene.primitives);
            scene.lights = scene.primitives.iter().enumerate().filter(|(_, p)| p.data[2] == 1).map(|(index, p)| GpuLight {
                position_radius: p.a, emission: scene.materials[p.data[1] as usize].emission, meta: [index as u32, 0, 0, 0],
            }).collect();
            assert!(scene.validate().is_ok());
        }
    }
}

#[test]
fn bvh_required_stack_matches_balanced_trees_and_survives_refits() {
    let mut scene = Scene::reference(true);
    assert!(scene.validate().is_ok());
    let depth = scene.required_bvh_stack();
    assert!(depth > 1 && depth <= BVH_STACK as u32);
    assert!(depth.next_power_of_two() >= depth);
    let topology: Vec<_> = scene.nodes.iter().map(|node| node.meta).collect();
    let mut parameters = SceneParameters::default();
    parameters.curve_width = 2.0;
    assert!(scene.set_parameters(parameters));
    assert!(scene.set_pose(12.0, &BTreeMap::from([(3000, [0.1, -0.05])])));
    assert!(scene.validate().is_ok());
    assert_eq!(scene.required_bvh_stack(), depth);
    assert_eq!(topology, scene.nodes.iter().map(|node| node.meta).collect::<Vec<_>>());
    assert!(scene.nodes.iter().all(|node| node.min[3] == 0.0 && node.max[3] == 0.0));

    for (count, expected_depth) in [(1, 1), (4, 1), (5, 2), (8, 2), (9, 3), (16, 3), (17, 4)] {
        let mut primitives = scene.primitives[..count].to_vec();
        scene.nodes = build_bvh(&mut primitives);
        assert_eq!(scene.required_bvh_stack(), expected_depth);
        assert!(scene.required_bvh_stack().next_power_of_two() >= expected_depth);
    }
    scene.nodes.clear();
    assert_eq!(scene.required_bvh_stack(), 0);
    assert!(scene.validate().is_err());
}

#[test]
fn fog_pose_dirty_follows_actual_emissive_geometry() {
    let mut scene = Scene::reference(true);
    let mut offsets = BTreeMap::from([(3000, [0.02, 0.0])]);
    assert!(scene.set_pose(0.0, &offsets));
    assert!(!scene.last_pose_affects_fog());
    assert!(!scene.last_pose_affects_background());
    offsets.insert(1, [0.01, -0.01]);
    assert!(scene.set_pose(0.0, &offsets));
    assert!(scene.last_pose_affects_fog());
    assert!(scene.last_pose_affects_background());
    assert!(!scene.set_pose(0.0, &offsets));
    assert!(!scene.last_pose_affects_fog());
    assert!(!scene.last_pose_affects_background());
    let mut parameters = scene.parameters;
    parameters.curve_brightness = 0.0;
    parameters.particle_brightness = 0.0;
    assert!(scene.set_parameters(parameters));
    assert!(scene.set_pose(1.0, &offsets));
    assert!(!scene.last_pose_affects_fog());
    assert!(scene.last_pose_affects_background());
    assert!(!scene.set_pose(f64::NAN, &offsets));
    assert!(!scene.last_pose_affects_background());
    assert!(scene.validate().is_ok());
}

#[test]
fn scene_parameters_preserve_baselines_pose_and_lights() {
    let mut scene = Scene::reference(true);
    let primitives = scene.primitives.clone();
    let materials = scene.materials.clone();
    let topology: Vec<_> = scene.nodes.iter().map(|n| n.meta).collect();
    assert!(!scene.set_parameters(SceneParameters::default()));
    assert!(scene.set_glass_reflectance(0.2));
    assert!(scene.set_glass_roughness(0.2));
    assert!(scene.set_glass_edge_width(0.02));
    let mut offsets = BTreeMap::new(); offsets.insert(1000, [0.1, -0.05]);
    scene.set_pose(12.0, &offsets);
    let before_pose = scene.primitives.clone();
    let glass_index = primitives.iter().position(|p| p.data[3] == 3000).unwrap();
    let glass = scene.primitives[glass_index];
    let glass_material = scene.materials[glass.data[1] as usize];
    let mut p = SceneParameters::default();
    p.curve_width = 3.0; p.particle_size = 2.0; p.particle_brightness = 0.0;
    p.curve_saturation = 2.0;
    assert!(scene.set_parameters(p));
    assert!(scene.lights.is_empty());
    assert!(scene.validate().is_ok());
    assert_eq!(scene.primitives[glass_index].a, glass.a);
    assert_eq!(scene.primitives[glass_index].b, glass.b);
    assert_eq!(scene.materials[glass.data[1] as usize].optical, glass_material.optical);
    assert_eq!(scene.materials[glass.data[1] as usize].base, glass_material.base);
    for (i, primitive) in scene.primitives.iter().enumerate() {
        if (1..=999).contains(&primitive.data[3]) || is_particle_object(primitive.data[3]) {
            let factor = if primitive.data[3] < 1000 { 3.0 } else { 2.0 };
            assert_eq!(primitive.a[3], primitives[i].a[3] * factor);
            assert_eq!(primitive.a[..3], before_pose[i].a[..3]);
            assert!(scene.materials[primitive.data[1] as usize].base[..3].iter().all(|x| (0.0..=1.0).contains(x)));
        }
    }
    assert_eq!(topology, scene.nodes.iter().map(|n| n.meta).collect::<Vec<_>>());
    assert!(!scene.set_pose(12.0, &offsets));
    let particle = scene.primitives.iter().find(|v| v.data[3] == 1000).unwrap();
    assert!(scene.pick([particle.a[0], particle.a[1]], 0.0).is_some());
    assert!(scene.set_parameters(SceneParameters::default()));
    assert!(scene.validate().is_ok());
    assert_eq!(scene.primitives[glass_index].b, glass.b);
    for (i, primitive) in scene.primitives.iter().enumerate() {
        if (1..=999).contains(&primitive.data[3]) || is_particle_object(primitive.data[3]) {
            assert_eq!(primitive.a[3], primitives[i].a[3]);
            let index = primitive.data[1] as usize;
            assert_eq!(scene.materials[index].base, materials[index].base);
            assert_eq!(scene.materials[index].emission, materials[index].emission);
        }
    }
    let mut invalid = SceneParameters::default(); invalid.curve_width = f32::NAN;
    invalid.particle_brightness = 0.0;
    assert!(!scene.set_parameters(invalid));
    assert_eq!(scene.parameters, SceneParameters::default());
    assert!(scene.validate().is_ok());
}

#[test]
fn scene_ramps_are_id_stable_and_restore_pose_lights_and_glass() {
    use pion_ui::ScalarRamp;
    let mut scene = Scene::reference(true);
    let baseline_materials = scene.materials.clone();
    let topology: Vec<_> = scene.nodes.iter().map(|n| n.meta).collect();
    assert!(!scene.set_ramps(SceneRamps::default()));
    assert!(scene.set_glass_edge_width(0.02));
    assert!(scene.set_glass_reflectance(0.2));
    assert!(scene.set_glass_roughness(0.2));
    let mut offsets = BTreeMap::new(); offsets.insert(1000, [0.1, -0.05]);
    scene.set_pose(12.0, &offsets);
    let posed = scene.primitives.clone();
    let glass = *posed.iter().find(|p| p.data[3] == 3000).unwrap();
    let glass_material = scene.materials[glass.data[1] as usize];
    let mut ramps = SceneRamps::default();
    ramps.curve_width = ScalarRamp::flat(0.5);
    ramps.curve_brightness = ScalarRamp::linear();
    ramps.particle_size = ScalarRamp::flat(1.0);
    ramps.particle_brightness = ScalarRamp::flat(0.0);
    assert!(scene.set_ramps(ramps));
    assert!(scene.lights.is_empty());
    assert!(scene.validate().is_ok());
    let mut segments = BTreeMap::new();
    for (i, primitive) in scene.primitives.iter().enumerate() {
        let id = primitive.data[3];
        if (1..=999).contains(&id) {
            let width = scene.radius_ranges[0][0] + (scene.radius_ranges[0][1] - scene.radius_ranges[0][0]) * 0.5;
            let brightness = RampTarget::CurveBrightness.sample(&ramps.curve_brightness, id);
            assert_eq!(primitive.a[3], width);
            for c in 0..3 {
                assert_eq!(scene.materials[primitive.data[1] as usize].emission[c], baseline_materials[primitive.data[1] as usize].emission[c] * brightness);
            }
            if let Some(previous) = segments.insert(id, (width, brightness)) { assert_eq!(previous, (width, brightness)); }
        } else if is_particle_object(id) {
            assert_eq!(primitive.a[3], scene.radius_ranges[1][1]);
            assert_eq!(primitive.data[2], 0);
        }
        assert_eq!(primitive.a[..3], posed[i].a[..3]);
    }
    assert!(segments.len() < scene.primitives.iter().filter(|p| (1..=999).contains(&p.data[3])).count());
    assert_eq!(topology, scene.nodes.iter().map(|n| n.meta).collect::<Vec<_>>());
    let mut params = SceneParameters::default(); params.particle_size = 2.0;
    assert!(scene.set_parameters(params));
    for p in scene.primitives.iter().filter(|p| is_particle_object(p.data[3])) {
        assert_eq!(p.a[3], scene.radius_ranges[1][1] * 2.0);
    }
    assert!(scene.set_parameters(SceneParameters::default()));
    assert!(!scene.set_ramps(ramps));
    assert!(scene.set_ramps(SceneRamps::default()));
    assert!(scene.validate().is_ok());
    for (i, p) in scene.primitives.iter().enumerate() {
        if (1..=999).contains(&p.data[3]) || is_particle_object(p.data[3]) {
            assert_eq!(p.a, posed[i].a);
            assert_eq!(p.data, posed[i].data);
            assert_eq!(scene.materials[p.data[1] as usize].emission, baseline_materials[p.data[1] as usize].emission);
        }
    }
    let restored_glass = scene.primitives.iter().find(|p| p.data[3] == 3000).unwrap();
    assert_eq!(restored_glass.a, glass.a);
    assert_eq!(restored_glass.b, glass.b);
    assert_eq!(scene.materials[glass.data[1] as usize].base, glass_material.base);
    assert_eq!(scene.materials[glass.data[1] as usize].optical, glass_material.optical);
    assert!(!scene.lights.is_empty());
    assert!(!scene.set_pose(12.0, &offsets));
    let mut invalid = SceneParameters::default(); invalid.particle_size = f32::NAN;
    assert!(!scene.set_parameters(invalid));
    let mut invalid_ramp = ScalarRamp::linear();
    assert!(!invalid_ramp.set_stop(0, 0.0, f32::NAN));
    assert!(invalid_ramp.validate());
}

#[test]
fn geometry_ramps_remap_baseline_ranges_and_remain_stable_across_pose() {
    use pion_ui::ScalarRamp;
    let mut scene = Scene::reference(true);
    let baseline = scene.primitives.clone();
    let mut ramps = SceneRamps::default();
    for y in [0.0, 0.5, 1.0] {
        ramps.curve_width = ScalarRamp::flat(y);
        ramps.particle_size = ScalarRamp::flat(y);
        assert!(scene.set_ramps(ramps));
        for (i, p) in scene.primitives.iter().enumerate() {
            let group = match (p.data[0], p.data[3]) {
                (CAPSULE, 1..=999) => 0,
                (SPHERE, id) if is_particle_object(id) => 1,
                _ => { assert_eq!(p.a[3], baseline[i].a[3]); continue; }
            };
            let [lo, hi] = scene.radius_ranges[group];
            assert_eq!(p.a[3], (lo + (hi - lo) * y).clamp(lo, hi));
            assert!(p.a[3] >= lo && p.a[3] <= hi);
            assert_eq!(scene.rest_primitives[i].a[3], p.a[3]);
        }
        assert!(scene.validate().is_ok());
    }
    let radii: Vec<_> = scene.primitives.iter().map(|p| p.a[3]).collect();
    assert!(scene.set_pose(17.0, &BTreeMap::new()));
    assert_eq!(radii, scene.primitives.iter().map(|p| p.a[3]).collect::<Vec<_>>());
    assert!(scene.set_ramps(SceneRamps::default()));
    for (p, base) in scene.primitives.iter().zip(&baseline) { assert_eq!(p.a[3], base.a[3]); }
    assert!(scene.validate().is_ok());
}

#[test]
fn extended_particle_ids_keep_controls_motion_and_light_capacity() {
    let mut scene = Scene::reference(true);
    let initial_lights = scene.lights.len();
    assert_eq!(scene.primitives.iter().filter(|p| is_particle_object(p.data[3])).count(), 3600);
    assert_eq!(scene.object_label(10000), "Particle 1001");
    assert_eq!(scene.object_label(12599), "Particle 3600");
    assert!(!is_particle_object(3000));
    let index = scene.primitives.iter().position(|p| p.data[3] == 12599).unwrap();
    let original = scene.primitives[index];
    let mut offsets = BTreeMap::new(); offsets.insert(12599, [0.1, -0.05]);
    assert!(scene.set_pose(0.0, &offsets));
    assert!((scene.primitives[index].a[0] - original.a[0] - 0.1).abs() < 1e-6);
    let mut params = SceneParameters::default();
    params.particle_size = 2.0; params.particle_brightness = 0.0;
    assert!(scene.set_parameters(params));
    assert_eq!(scene.primitives[index].a[3], original.a[3] * 2.0);
    assert!(scene.lights.is_empty());
    let mut ramps = SceneRamps::default();
    ramps.particle_size = ScalarRamp::flat(1.0);
    ramps.particle_saturation = ScalarRamp::flat(0.0);
    assert!(scene.set_ramps(ramps));
    assert_eq!(scene.primitives[index].a[3], scene.radius_ranges[1][1] * 2.0);
    let base = scene.materials[original.data[1] as usize].base;
    assert_eq!(base[0], base[1]); assert_eq!(base[1], base[2]);
    for _ in 0..2 {
        assert!(scene.set_parameters(SceneParameters::default()));
        assert_eq!(scene.lights.len(), initial_lights);
        assert!(scene.validate().is_ok());
        assert!(scene.set_parameters(params));
        assert!(scene.lights.is_empty());
    }
    assert!(scene.set_ramps(SceneRamps::default()));
    assert!(scene.set_parameters(SceneParameters::default()));
    assert_eq!(scene.lights.len(), initial_lights);
    assert!(scene.validate().is_ok());
}

#[test]
fn equal_baseline_radii_use_centered_fallback_interval() {
    use pion_ui::ScalarRamp;
    let mut primitive = sphere([0.0; 3], 0.002, 0, false);
    primitive.data[3] = 1000;
    let range = baseline_radius_ranges(&[primitive])[1];
    assert_eq!(range, [0.25 * primitive.a[3], 1.75 * primitive.a[3]]);
    assert!((remap_radius(primitive.a[3], range, &ScalarRamp::flat(0.5)) - primitive.a[3]).abs() < 1e-9);
    assert_eq!(remap_radius(primitive.a[3], range, &ScalarRamp::linear()), primitive.a[3]);
}

#[test]
fn edge_width_preserves_pose_topology_and_lights() {
    let mut scene = Scene::reference(true);
    let index = scene.primitives.iter().position(|p| p.data[3] == 3000).unwrap();
    let initial = scene.primitives[index];
    let topology: Vec<_> = scene.nodes.iter().map(|n| n.meta).collect();
    let mut offsets = BTreeMap::new(); offsets.insert(3000, [0.08, -0.04]);
    assert!(scene.set_pose(13.0, &offsets));
    let posed = scene.primitives[index];
    let lights = scene.lights.clone();
    assert!(!scene.set_glass_edge_width(GLASS_EDGE_WIDTH_DEFAULT));
    assert!(!scene.set_glass_edge_width(f32::NAN));
    assert!(!scene.set_glass_edge_width(f32::INFINITY));
    for (input, width) in [(-1.0, GLASS_EDGE_WIDTH_MIN), (2.0, GLASS_EDGE_WIDTH_MAX), (0.025, 0.025), (GLASS_EDGE_WIDTH_DEFAULT, GLASS_EDGE_WIDTH_DEFAULT)] {
        assert!(scene.set_glass_edge_width(input));
        let glass = scene.primitives[index];
        assert_eq!(glass.a, posed.a);
        assert_eq!(glass.b[..3], initial.b[..3]);
        assert_eq!(glass.b[3], width);
        assert_eq!(scene.rest_primitives[index].b[3], width);
        assert_eq!(scene.rest_primitives[index].a, initial.a);
        assert!(scene.validate().is_ok());
        assert_eq!(topology, scene.nodes.iter().map(|n| n.meta).collect::<Vec<_>>());
        assert_eq!(bytemuck::cast_slice::<_, u8>(&lights), bytemuck::cast_slice::<_, u8>(&scene.lights));
        assert!(!scene.set_pose(13.0, &offsets));
        assert!(!scene.set_glass_edge_width(input));
    }
    assert!(scene.set_glass_edge_width(GLASS_EDGE_WIDTH_MAX));
    assert!(scene.set_pose(0.0, &BTreeMap::new()));
    assert_eq!(scene.primitives[index].a, initial.a);
    assert_eq!(scene.primitives[index].b[3], GLASS_EDGE_WIDTH_MAX);
    assert!(scene.validate().is_ok());
    assert!(!Scene::reference(false).set_glass_edge_width(0.01));
}

#[test]
fn edge_width_changes_picked_front_surface() {
    let mut scene = Scene::reference(true);
    assert!(scene.set_glass_edge_width(GLASS_EDGE_WIDTH_MIN));
    let glass = *scene.primitives.iter().find(|p| p.data[3] == 3000).unwrap();
    let xy = [glass.a[0] + glass.b[0] - 0.01, glass.a[1]];
    let mut competitor = sphere([xy[0], xy[1], glass.a[2] + glass.b[2] - 0.002], 0.0005, 0, false);
    competitor.data[3] = 1000;
    // Keep the sorted glass at its original index until the geometry update is done.
    assert_eq!(scene.pick(xy, 0.0), Some(3000));
    assert!(scene.set_glass_edge_width(GLASS_EDGE_WIDTH_MAX));
    scene.primitives = vec![scene.primitives.iter().find(|p| p.data[3] == 3000).copied().unwrap(), competitor];
    assert_eq!(scene.pick(xy, 0.0), Some(1000));
}

#[test]
fn glass_surface_profile_and_projection() {
    let h = [0.16, 0.12, 0.075];
    let c = glass_shape::GLASS_CORNER_RADIUS;
    let e = glass_shape::GLASS_EDGE_WIDTH;
    let d = |p| glass_shape::distance(p, h, c, e);
    assert!(d([0.0, 0.0, 0.0]) < 0.0);
    assert!(d([0.0, 0.0, h[2] + 0.001]) > 0.0);
    assert!(d([h[0] - e, 0.0, h[2]]).abs() < 1e-6);
    assert!(d([h[0] - e * 1.1, 0.0, h[2]]).abs() < 1e-6);
    let diagonal = c / 2.0_f32.sqrt();
    let corner = [h[0] - c + diagonal, h[1] - c + diagonal];
    assert!(d([corner[0], corner[1], 0.0]).abs() < 1e-6);
    assert!(d([h[0], h[1], 0.0]) > 0.0);
    assert!(glass_shape::distance([h[0] - 0.01, h[1] - 0.01, 0.0], h, c, e)
        > glass_shape::distance([h[0] - 0.01, h[1] - 0.01, 0.0], h, 0.03, e));
    for xy in [[0.0, 0.0], [h[0] - e * 0.5, 0.0], corner] {
        let (outline, front) = glass_shape::projected(xy, h, c, e);
        assert!(outline < 1e-6);
        assert!(d([xy[0], xy[1], front]).abs() < 2e-6);
    }
    assert!((glass_shape::projected([0.0, 0.0], h, c, e).1 - h[2]).abs() < 1e-7);
    assert_eq!(glass_shape::projected([h[0] + 0.001, 0.0], h, c, e).1, h[2] - e);
    let (_, z) = glass_shape::projected([h[0], 0.0], h, c, 0.0);
    assert_eq!(z, h[2]);
    assert!(glass_shape::distance([h[0], 0.0, h[2]], h, c, 0.0).abs() < 1e-6);
    // The fourth-power profile joins the planar face with vanishing slope and curvature.
    let x = h[0] - e;
    let step = e * 0.05;
    let f0 = d([x, 0.0, h[2]]);
    let f1 = d([x + step, 0.0, h[2]]);
    let f2 = d([x + 2.0 * step, 0.0, h[2]]);
    assert!((f1 - f0).abs() < 1e-5);
    assert!((f2 - 2.0 * f1 + f0).abs() < 1e-5);
}

#[test]
fn maximum_edge_width_has_finite_surface_and_normals() {
    let mut scene = Scene::reference(true);
    assert_eq!(GLASS_EDGE_WIDTH_MAX, glass_shape::GLASS_CORNER_RADIUS);
    assert!(scene.set_glass_edge_width(GLASS_EDGE_WIDTH_MAX));
    assert!(scene.validate().is_ok());
    let h = [0.16, 0.12, GLASS_FULL_THICKNESS * 0.5];
    let c = glass_shape::GLASS_CORNER_RADIUS;
    let e = GLASS_EDGE_WIDTH_MAX;
    let d = |p| glass_shape::distance(p, h, c, e);
    for xy in [[0.0, 0.0], [0.12, 0.0], [0.11, 0.07], [0.16, 0.0]] {
        let (outline, z) = glass_shape::projected(xy, h, c, e);
        assert!(outline.is_finite() && z.is_finite());
        let p = [xy[0], xy[1], z];
        assert!(d(p).is_finite() && d(p).abs() < 2e-6);
        let step = 0.00001;
        let gradient = std::array::from_fn::<_, 3, _>(|axis| {
            let mut a = p; let mut b = p;
            a[axis] += step; b[axis] -= step;
            (d(a) - d(b)) / (2.0 * step)
        });
        let length = gradient.iter().map(|v| v * v).sum::<f32>().sqrt();
        assert!(length.is_finite() && length > 0.01);
        assert!(gradient.iter().all(|v| (v / length).is_finite()));
    }
}

#[test]
fn glass_parameters_validate_independently_and_pick_real_front() {
    let mut scene = Scene::reference(true);
    let index = scene.primitives.iter().position(|p| p.data[3] == 3000).unwrap();
    let original = scene.primitives[index];
    assert_eq!(original.a, [0.30, 0.02, GLASS_FRONT_Z - GLASS_FULL_THICKNESS * 0.5, 0.070]);
    assert_eq!(original.b, [0.16, 0.12, GLASS_FULL_THICKNESS * 0.5, GLASS_EDGE_WIDTH_DEFAULT]);
    scene.primitives[index].a[3] = 0.09; // Corner radius can exceed half-depth.
    assert!(scene.validate().is_ok());
    scene.primitives[index].b[3] = 0.101;
    assert!(scene.validate().is_err());
    scene.primitives[index].a[3] = 0.01;
    scene.primitives[index].b[3] = 0.011;
    assert!(scene.validate().is_ok());
    scene.primitives[index] = original;
    scene.primitives = vec![original];
    let outside = [original.a[0] + original.b[0], original.a[1] + original.b[1]];
    assert_eq!(scene.pick(outside, 0.0), None);
    assert_eq!(scene.pick(outside, 0.04), Some(3000));
    let xy = [original.a[0] + original.b[0] - 0.006, original.a[1]];
    let (_, front) = glass_shape::projected([original.b[0] - 0.006, 0.0],
        [original.b[0], original.b[1], original.b[2]], original.a[3], original.b[3]);
    let mut competitor = sphere([xy[0], xy[1], original.a[2] + front - 0.002], 0.001, 0, false);
    competitor.data[3] = 1000;
    scene.primitives.push(competitor);
    assert_eq!(scene.pick(xy, 0.0), Some(3000));
    scene.primitives[1].a[2] += 0.004;
    assert_eq!(scene.pick(xy, 0.0), Some(1000));
}

#[test]
fn glass_pose_and_reference_toggle_preserve_shape() {
    let mut on = Scene::reference(true);
    let off = Scene::reference(false);
    let again = Scene::reference(true);
    let glass = *on.primitives.iter().find(|p| p.data[3] == 3000).unwrap();
    let restored = again.primitives.iter().find(|p| p.data[3] == 3000).unwrap();
    assert!(!off.contains_object(3000));
    assert_eq!(glass.a, restored.a);
    assert_eq!(glass.b, restored.b);
    let mut offsets = BTreeMap::new();
    offsets.insert(3000, [0.08, -0.04]);
    assert!(on.set_pose(13.0, &offsets));
    let moved = on.primitives.iter().find(|p| p.data[3] == 3000).unwrap();
    assert!((moved.a[0] - glass.a[0] - 0.08).abs() < 1e-6);
    assert!((moved.a[1] - glass.a[1] + 0.04).abs() < 1e-6);
    assert_eq!(moved.a[3], glass.a[3]);
    assert_eq!(moved.b, glass.b);
    assert!(on.validate().is_ok());
}

#[test]
fn glass_tolerance_yields_to_real_sphere_and_misses_empty_corner() {
    let mut scene = Scene::reference(true);
    let glass = *scene.primitives.iter().find(|p| p.data[3] == 3000).unwrap();
    let particle = *scene.primitives.iter().find(|p| p.data[0] == SPHERE).unwrap();
    let xy = [particle.a[0], particle.a[1]];
    let mut offsets = BTreeMap::new();
    offsets.insert(3000, [xy[0] - glass.a[0] - glass.b[0] - 0.002, xy[1] - glass.a[1]]);
    assert!(scene.set_pose(0.0, &offsets));
    assert!(scene.validate().is_ok());
    scene.primitives.retain(|p| p.data[3] == 3000 || p.data[3] == particle.data[3]);
    assert_eq!(scene.pick(xy, 0.0), Some(particle.data[3]));
    assert_eq!(scene.pick(xy, 0.004), Some(particle.data[3]));
    let moved = *scene.primitives.iter().find(|p| p.data[3] == 3000).unwrap();
    scene.primitives.retain(|p| p.data[3] == 3000);
    let corner = [moved.a[0] + moved.b[0], moved.a[1] + moved.b[1]];
    assert_eq!(scene.pick(corner, 0.02), None);
    assert_eq!(scene.pick(corner, 0.04), Some(3000));
}

#[test]
fn cached_pose_matches_per_primitive_formula() {
    let mut scene = Scene::reference(true);
    let (&particle, &curve) = scene.particle_curves.iter().next().unwrap();
    let mut params = SceneParameters::default();
    params.curve_width = 1.3;
    params.particle_size = 0.7;
    assert!(scene.set_parameters(params));
    let mut offsets = BTreeMap::new();
    offsets.insert(curve, [8.0, -8.0]);
    offsets.insert(particle, [f32::NAN, 0.25]);
    offsets.insert(3000, [0.4, f32::INFINITY]);
    for (seconds, active_offsets) in [(13.0, &offsets), (13.0, &offsets),
        (-19.25, &offsets), (0.0, &BTreeMap::new()), (f64::NAN, &offsets)] {
        let mut expected = scene.primitives.clone();
        let mut displacement = 0.0_f32;
        let mut changed = false;
        if seconds.is_finite() {
            for (p, rest) in expected.iter_mut().zip(&scene.rest_primitives) {
                let id = rest.data[3];
                let owner = scene.particle_curves.get(&id).copied().unwrap_or(id);
                let phase = (owner as f64 * 0.61803398875) % std::f64::consts::TAU;
                let period = 20.0 + (owner % 61) as f64;
                let angle = (seconds % period) * std::f64::consts::TAU / period;
                let motion = if id == 3000 { [0.0, 0.0] } else {
                    [(0.018 * ((angle + phase).sin() - phase.sin())) as f32,
                     (0.012 * ((angle + phase + 1.1).sin() - (phase + 1.1).sin())) as f32]
                };
                let own = active_offsets.get(&id).copied().unwrap_or([0.0; 2]);
                let parent = scene.particle_curves.get(&id).and_then(|id| active_offsets.get(id)).copied().unwrap_or([0.0; 2]);
                let mut next = *rest;
                for axis in 0..2 {
                    let clean = |v: f32| if v.is_finite() { v.clamp(-4.0, 4.0) } else { 0.0 };
                    let delta = motion[axis] + clean(own[axis]) + clean(parent[axis]);
                    next.a[axis] = rest.a[axis] + delta;
                    if rest.data[0] == CAPSULE { next.b[axis] = rest.b[axis] + delta; }
                }
                if p.a != next.a || p.b != next.b {
                    changed = true;
                    displacement = displacement.max((p.a[0] - next.a[0]).hypot(p.a[1] - next.a[1]));
                }
                *p = next;
            }
        }
        assert_eq!(scene.set_pose(seconds, active_offsets), changed);
        assert_eq!(scene.last_pose_displacement().to_bits(), displacement.to_bits());
        assert_eq!(bytemuck::cast_slice::<_, u8>(&scene.primitives), bytemuck::cast_slice::<_, u8>(&expected));
        for light in &scene.lights {
            assert_eq!(light.position_radius, scene.primitives[light.meta[0] as usize].a);
        }
    }
}

#[test]
fn pose_is_rest_based_and_refits_existing_topology() {
    let mut scene = Scene::reference(true);
    assert_eq!(scene.last_pose_displacement(), 0.0);
    let original = scene.primitives.clone();
    let topology: Vec<_> = scene.nodes.iter().map(|n| n.meta).collect();
    let indices: Vec<_> = scene.lights.iter().map(|l| l.meta[0]).collect();
    let id = original.iter().find(|p| p.data[0] == CAPSULE).unwrap().data[3];
    let mut offsets = BTreeMap::new(); offsets.insert(id, [0.1, -0.2]);
    assert!(scene.set_pose(13.0, &offsets));
    let expected = scene.primitives.iter().zip(&original).map(|(p, old)|
        (p.a[0] - old.a[0]).hypot(p.a[1] - old.a[1])).fold(0.0_f32, f32::max);
    assert!((scene.last_pose_displacement() - expected).abs() < 1e-7);
    assert!(scene.validate().is_ok());
    assert!(!scene.set_pose(13.0, &offsets));
    assert_eq!(scene.last_pose_displacement(), 0.0);
    assert_eq!(topology, scene.nodes.iter().map(|n| n.meta).collect::<Vec<_>>());
    assert_eq!(indices, scene.lights.iter().map(|l| l.meta[0]).collect::<Vec<_>>());
    let p = scene.primitives.iter().find(|p| p.data[3] == id).unwrap();
    let rest = original.iter().find(|p| p.data[3] == id).unwrap();
    assert!((p.a[0]-rest.a[0]-0.1).abs() < 0.04);
    assert!(((p.a[0]-rest.a[0])-(p.b[0]-rest.b[0])).abs() < 1e-6);
    assert!(!scene.set_pose(f64::NAN, &offsets));
    assert_eq!(scene.last_pose_displacement(), 0.0);
    assert!(scene.set_pose(0.0, &BTreeMap::new()));
    assert_eq!(bytemuck::cast_slice::<_, u8>(&scene.primitives), bytemuck::cast_slice::<_, u8>(&original));
    assert!(scene.validate().is_ok());
}

#[test]
fn pose_displacement_tracks_one_object_offset_at_fixed_time() {
    let mut scene = Scene::reference(true);
    assert!(scene.set_pose(13.0, &BTreeMap::new()));
    let id = scene.primitives.iter().find(|p| p.data[0] == CAPSULE).unwrap().data[3];
    let mut offsets = BTreeMap::new();
    offsets.insert(id, [0.03, -0.04]);
    assert!(scene.set_pose(13.0, &offsets));
    assert!((scene.last_pose_displacement() - 0.05).abs() < 1e-6);
    assert!(scene.validate().is_ok());
    assert!(!scene.set_pose(13.0, &offsets));
    assert_eq!(scene.last_pose_displacement(), 0.0);
}

#[test]
fn stable_ids_and_projection_picking() {
    let mut on = Scene::reference(true);
    let off = Scene::reference(false);
    let ids = |s: &Scene| s.primitives.iter().map(|p| p.data[3]).filter(|id| *id != 3000).collect::<BTreeSet<_>>();
    assert_eq!(ids(&on), ids(&off));
    assert_eq!(on.pick([0.30, 0.02], 0.0), Some(3000));
    assert!(on.contains_object(3000));
    assert!(!off.contains_object(3000));
    assert_eq!(on.object_label(3000), "Glass");
    let line = *off.primitives.iter().find(|p| p.data[0] == CAPSULE && off.materials[p.data[1] as usize].emission[3] > 0.0).unwrap();
    // Restrict the fixture to one real segment to isolate tolerance selection.
    on.primitives = vec![line];
    let mid = [(line.a[0]+line.b[0])*0.5, (line.a[1]+line.b[1])*0.5];
    assert_eq!(on.pick(mid, 0.0), Some(line.data[3]));
    assert_eq!(on.pick([mid[0], mid[1] + 0.003], 0.01), Some(line.data[3]));
    assert_eq!(on.pick(mid, f32::NAN), None);
}

#[test]
fn registered_ui_panels_pick_independently_and_clear_on_removal() {
    use crate::glass_surface::GlassSurface;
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
    for (at, id) in probes {
        assert_eq!(scene.pick(at, 0.0), Some(id));
    }
    assert!(!scene.set_sidebar_glass(Some(sidebar), edge).unwrap());
    assert!(!scene.set_topbar_glass(Some(topbar), edge).unwrap());
    assert!(scene.set_sidebar_glass(None, edge).unwrap());
    assert!(scene.set_topbar_glass(None, edge).unwrap());
    assert!(scene.set_ui_glass(None, edge).unwrap());
    for (at, id) in probes {
        assert_ne!(scene.pick(at, 0.0), Some(id));
    }
    scene.validate().unwrap();
}

#[test]
fn measured_seam_has_a_square_cut_and_independent_depth() {
    use crate::glass_surface::GlassSurface;
    let mut scene = Scene::reference(true);
    for (w, h, width, edge) in [(1920., 1382., 117.33_f32, 0.054), (1920., 1382., 416., 0.054), (1280., 800., 117.33, 0.005)] {
        let world = |x: f32, y: f32| [0.8 + (x - w) / h, 0.5 - y / h];
        let rail = GlassSurface { x: 0.0, y: 0.0, width, height: h,
            viewport_width: w, viewport_height: h, corner_radius: 0.0 };
        let bar = GlassSurface { x: width, width: w - width, height: 91.0, corner_radius: 0.0, ..rail };
        scene.set_sidebar_glass(Some(rail), edge).unwrap();
        scene.set_topbar_glass(Some(bar), edge).unwrap();
        let [r, b] = scene.joined_panels().unwrap();
        assert_eq!(r.a, scene.primitives.iter().find(|p| p.data[3] == 3002).unwrap().a);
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
            assert!(scene.joined_panels().is_none(), "a measured gap or flight overlap is not the butt joint");
        }
        scene.set_topbar_glass(Some(bar), edge).unwrap();
        assert!(scene.joined_panels().is_some());
        scene.set_sidebar_glass(None, edge).unwrap();
        assert!(scene.joined_panels().is_none());
        scene.validate().unwrap();
    }
}

#[test]
fn disabled_ui_glass_does_not_block_objects_behind_it() {
    let mut scene = Scene::reference(true);
    let main = *scene.primitives.iter().find(|p| p.data[3] == 3000).unwrap();
    let xy = [main.a[0], main.a[1]];
    let mut background = sphere([xy[0], xy[1], main.a[2] - 0.2], 0.01, 0, false);
    background.data[3] = 1000;
    for id in 3000..=3003 {
        let mut front = main;
        front.data[3] = id;
        scene.primitives = vec![front, background];
        assert_eq!(scene.pick(xy, 0.0), Some(id));
        let mut enabled = [true; 4];
        enabled[(id - 3000) as usize] = false;
        assert_eq!(scene.pick_ui_filtered(xy, 0.0, enabled), Some(1000));
        assert_eq!(scene.pick_ui_filtered(xy, 0.0, [true; 4]), Some(id));
    }
}

#[test]
fn actual_hit_precedes_front_tolerance_and_actual_overlap_uses_depth() {
    let mut scene = Scene::reference(true);
    let mut back = sphere([0.0, 0.0, 0.0], 0.01, 0, false);
    back.data[3] = 1000;
    let mut front = sphere([0.02, 0.0, 0.1], 0.005, 0, false);
    front.data[3] = 1001;
    scene.primitives = vec![front, back];
    assert_eq!(scene.pick([0.0, 0.0], 0.02), Some(1000));
    scene.primitives[0].a[0] = 0.0;
    assert_eq!(scene.pick([0.0, 0.0], 0.02), Some(1001));
}

#[test]
fn reference_is_deterministic_and_valid() {
    let a = Scene::reference(true);
    let b = Scene::reference(true);
    assert!(a.validate().is_ok());
    assert_eq!(bytemuck::cast_slice::<_, u8>(&a.primitives), bytemuck::cast_slice::<_, u8>(&b.primitives));
    assert_eq!(bytemuck::cast_slice::<_, u8>(&a.nodes), bytemuck::cast_slice::<_, u8>(&b.nodes));
    assert_eq!(bytemuck::cast_slice::<_, u8>(&a.materials), bytemuck::cast_slice::<_, u8>(&b.materials));
    assert_eq!(bytemuck::cast_slice::<_, u8>(&a.lights), bytemuck::cast_slice::<_, u8>(&b.lights));
    assert_eq!(a.background, b.background);
}

#[test]
fn glass_switch_and_reordered_light_indices() {
    let on = Scene::reference(true);
    let off = Scene::reference(false);
    assert!(off.validate().is_ok());
    assert_eq!(on.primitives.iter().filter(|p| p.data[0] == ROUNDED_BOX).count(), 1);
    assert_eq!(off.primitives.iter().filter(|p| p.data[0] == ROUNDED_BOX).count(), 0);
    let particles: Vec<_> = on.primitives.iter().filter(|p| p.data[0] == SPHERE).collect();
    assert_eq!(particles.len(), 3600);
    assert!(particles.iter().all(|p| is_particle_object(p.data[3])));
    let particle_ids: BTreeSet<_> = particles.iter().map(|p| p.data[3]).collect();
    assert_eq!(particle_ids.len(), 3600);
    assert_eq!(particle_ids, (1000..2000).chain(10000..12600).collect());
    let source = TidalPreset::default().build();
    let curve_counts: Vec<_> = source.layers.iter().filter_map(|layer| match &layer.content {
        LayerContent::Curves(curves) => Some(&curves.curves), _ => None,
    }).flatten().map(|curve| curve.samples(37.0).count() - 1).collect();
    let curves: BTreeSet<_> = on.primitives.iter().filter(|p| p.data[0] == CAPSULE).map(|p| p.data[3]).collect();
    assert_eq!(curves, (1..=curve_counts.len() as u32).collect());
    assert_eq!(curve_counts.len(), 168);
    assert!(curve_counts.iter().all(|&count| count == 128));
    assert_eq!(on.primitives.len(), 168 * 128 + 3600 + 1);
    assert_eq!(off.primitives.len() + 1, on.primitives.len());
    assert_eq!(on.materials.len(), on.primitives.len() + 3);
    assert!(!on.primitives.iter().any(|p| (2000..3000).contains(&p.data[3])));
    let emitting = particles.iter().filter(|p| on.materials[p.data[1] as usize].emission[..3].iter().any(|v| *v > 0.0)).count();
    assert!(emitting > 0);
    assert_eq!(on.lights.len(), emitting);
    let records: BTreeMap<_, _> = on.lights.iter().map(|light| (on.primitives[light.meta[0] as usize].data[3], light)).collect();
    assert_eq!(records.len(), on.lights.len());
    for p in particles {
        let emission = on.materials[p.data[1] as usize].emission;
        let light = records.get(&p.data[3]);
        assert_eq!(light.is_some(), emission[..3].iter().any(|v| *v > 0.0));
        if let Some(light) = light {
            assert_eq!(p.data[2], 1);
            assert_eq!(p.a, light.position_radius);
            assert_eq!(emission, light.emission);
        } else { assert_eq!(p.data[2], 0); }
    }
}

#[test]
fn fog_density_and_curve_sheets_follow_source_independently() {
    let source = TidalPreset::default().build();
    let mut scene = Scene::reference(true);
    let mut fog_index = 0;
    let segments: BTreeMap<_, _> = scene.primitives.iter().filter(|p| p.data[0] == CAPSULE)
        .map(|p| ((p.data[3], p.a[0].to_bits(), p.a[1].to_bits(), p.b[0].to_bits(), p.b[1].to_bits()), p)).collect();
    let mut segment_count = 0;
    let mut zero_samples = 0;
    for layer in &source.layers {
        match &layer.content {
            LayerContent::Fog(fog) => for patch in &fog.patches {
                let (center, density) = patch.sample(37.0);
                let actual = scene.fog[fog_index];
                assert_eq!(actual.center, point(center.x, center.y, 0.02));
                assert_eq!(actual.radius, [patch.radius / 1000.0, patch.radius / 1000.0, 0.030]);
                assert_eq!(actual.density, density);
                fog_index += 1;
            },
            LayerContent::Curves(curves) => for (index, curve) in curves.curves.iter().enumerate() {
                let samples: Vec<_> = curve.samples(37.0).collect();
                zero_samples += samples.iter().filter(|s| s.opacity == 0.0).count();
                let z = -0.0008 + index as f32 * 0.00001;
                for pair in samples.windows(2) {
                    let a = point(pair[0].position.x, pair[0].position.y, z);
                    let b = point(pair[1].position.x, pair[1].position.y, z);
                    let p = segments[&(index as u32 + 1, a[0].to_bits(), a[1].to_bits(), b[0].to_bits(), b[1].to_bits())];
                    let m = scene.materials[p.data[1] as usize];
                    let mut expected = material(rgb(source.appearances()[curve.appearance.index()].color),
                        (pair[0].energy + pair[1].energy) * 0.5 * curve.intensity * CURVE_RADIANCE);
                    expected.emission[3] = (pair[0].opacity + pair[1].opacity) * 0.5;
                    assert_eq!(m.emission, expected.emission);
                    assert_eq!(p.a[3], (curve.width / 2000.0).max(0.00025));
                    assert_eq!((p.a[2], p.b[2], p.b[3], p.data[2]), (z, z, 1.0, 0));
                    assert!(bounds(p).1[2] < GLASS_FRONT_Z - GLASS_FULL_THICKNESS);
                    segment_count += 1;
                }
            },
            _ => {},
        }
    }
    assert_eq!(fog_index, scene.fog.len());
    assert_eq!(segment_count, 168 * 128);
    assert_eq!(segments.len(), segment_count);
    assert!(zero_samples > 0);
    assert_eq!(scene.lights.len(), 3600);
    assert!(scene.primitives.iter().all(|p| matches!(p.data[0], SPHERE | CAPSULE | ROUNDED_BOX)));
    let density: Vec<_> = scene.fog.iter().map(|f| (f.center, f.radius, f.density)).collect();
    let alphas: Vec<_> = scene.primitives.iter().filter(|p| p.data[0] == CAPSULE)
        .map(|p| scene.materials[p.data[1] as usize].emission[3]).collect();
    assert!(scene.set_pose(12.0, &BTreeMap::new()));
    let mut params = SceneParameters::default(); params.curve_brightness = 0.0; params.particle_brightness = 0.0;
    assert!(scene.set_parameters(params));
    let mut ramps = SceneRamps::default(); ramps.curve_width = ScalarRamp::flat(0.5);
    assert!(scene.set_ramps(ramps));
    assert_eq!(density, scene.fog.iter().map(|f| (f.center, f.radius, f.density)).collect::<Vec<_>>());
    assert_eq!(alphas, scene.primitives.iter().filter(|p| p.data[0] == CAPSULE)
        .map(|p| scene.materials[p.data[1] as usize].emission[3]).collect::<Vec<_>>());
    assert!(scene.lights.is_empty());
    assert!(scene.validate().is_ok());
}

#[test]
fn sheet_picking_and_validation_use_opacity_and_actual_depth() {
    let mut scene = Scene::reference(false);
    let p = *scene.primitives.iter().find(|p| p.data[0] == CAPSULE).unwrap();
    let index = scene.primitives.iter().position(|q| q.data[1] == p.data[1]).unwrap();
    scene.primitives[index].b[3] = 0.5;
    assert!(scene.validate().is_err());
    scene.primitives[index] = p;
    scene.primitives[index].b[2] += 0.001;
    assert!(scene.validate().is_err());
    scene.primitives[index] = p;
    scene.materials[p.data[1] as usize].emission[3] = 1.01;
    assert!(scene.validate().is_err());
    scene.materials[p.data[1] as usize].emission[3] = 0.0;
    let mid = [(p.a[0] + p.b[0]) * 0.5, (p.a[1] + p.b[1]) * 0.5];
    scene.primitives = vec![p];
    assert_eq!(scene.pick(mid, 0.0), None);
    scene.materials[p.data[1] as usize].emission[3] = 1.0;
    let mut competitor = sphere([mid[0], mid[1], p.a[2] + 0.00001], 0.00001, 0, false);
    competitor.data[3] = 1000;
    scene.primitives.push(competitor);
    assert_eq!(scene.pick(mid, 0.0), Some(1000));
    let mut scene = Scene::reference(false);
    scene.fog[0].density = f32::NAN;
    assert!(scene.validate().is_err());
    scene.fog[0].density = 1.0;
    scene.fog[0].radius[2] = 0.0;
    assert!(scene.validate().is_err());
}

#[test]
fn particle_baseline_and_drag_share_emitter_geometry() {
    let source = TidalPreset::default().build();
    let mut scene = Scene::reference(true);
    let by_id: BTreeMap<_, _> = scene.primitives.iter().filter(|p| is_particle_object(p.data[3])).map(|p| (p.data[3], p)).collect();
    for layer in &source.layers {
        if let LayerContent::Particles(particles) = &layer.content {
            for (ordinal, particle) in particles.particles.iter().enumerate() {
                let sample = particle.sample(37.0);
                let id = if ordinal < 1000 { 1000 + ordinal as u32 } else { 10000 + (ordinal - 1000) as u32 };
                let p = by_id[&id];
                let position = point(sample.position.x, sample.position.y, 0.015);
                assert_eq!(p.a, [position[0], position[1], position[2], (sample.radius/1000.0).max(0.00012)]);
                let radiance = match particle.kind {
                    ParticleKind::Dust => 16.0,
                    ParticleKind::Sparkle => 140.0,
                    ParticleKind::Defocused => 8.0,
                };
                let expected = material(rgb(source.appearances()[particle.appearance.index()].color), radiance*sample.opacity);
                let actual = &scene.materials[p.data[1] as usize];
                assert_eq!(actual.base, expected.base);
                assert_eq!(actual.emission, expected.emission);
            }
        }
    }
    let id = scene.primitives.iter().find(|p| p.data[0] == SPHERE).unwrap().data[3];
    let mut baseline = Scene::reference(true);
    assert!(baseline.set_pose(13.0, &BTreeMap::new()));
    let mut offsets = BTreeMap::new(); offsets.insert(id, [0.1, -0.2]);
    assert!(scene.set_pose(13.0, &offsets));
    assert!(scene.validate().is_ok());
    for (p, rest_pose) in scene.primitives.iter().zip(&baseline.primitives).filter(|(p, _)| p.data[0] == SPHERE) {
        assert_eq!(p.data, rest_pose.data);
        if p.data[3] == id {
            assert!((p.a[0] - rest_pose.a[0] - 0.1).abs() < 1e-6);
            assert!((p.a[1] - rest_pose.a[1] + 0.2).abs() < 1e-6);
        } else { assert_eq!(p.a, rest_pose.a); }
    }
    for light in &scene.lights {
        let p = &scene.primitives[light.meta[0] as usize];
        assert_eq!(light.position_radius, p.a);
        assert_eq!(light.emission, scene.materials[p.data[1] as usize].emission);
    }
}

#[test]
fn particle_curve_ownership_and_pose_follow_source_tracks() {
    assert_eq!(CURVE_RADIANCE, 64.0);
    let source = TidalPreset::default().build();
    let curves: Vec<_> = source.layers.iter().filter_map(|layer| match &layer.content {
        LayerContent::Curves(curves) => Some(curves.curves.iter().enumerate()),
        _ => None,
    }).flatten().collect();
    let mut scene = Scene::reference(true);
    let mut expected = BTreeMap::new();
    for layer in &source.layers {
        if let LayerContent::Particles(particles) = &layer.content {
            for (ordinal, particle) in particles.particles.iter().enumerate() {
                if let ParticleMotion::AlongCurve { track, .. } = &particle.motion {
                    if let Some((index, _)) = curves.iter().find(|(_, curve)| std::sync::Arc::ptr_eq(&curve.track, track)) {
                        let id = if ordinal < 1000 { 1000 + ordinal as u32 } else { 10000 + (ordinal - 1000) as u32 };
                        expected.insert(id, *index as u32 + 1);
                    }
                }
            }
        }
    }
    assert!(!expected.is_empty());
    assert_eq!(scene.particle_curves, expected);
    let (&particle_id, &curve_id) = expected.iter().next().unwrap();
    let original = scene.primitives.clone();
    assert!(scene.set_pose(13.0, &BTreeMap::new()));
    let curve = scene.primitives.iter().position(|p| p.data[0] == CAPSULE && p.data[3] == curve_id).unwrap();
    let particle = scene.primitives.iter().position(|p| p.data[0] == SPHERE && p.data[3] == particle_id).unwrap();
    for axis in 0..2 {
        let curve_delta = scene.primitives[curve].a[axis] - original[curve].a[axis];
        let particle_delta = scene.primitives[particle].a[axis] - original[particle].a[axis];
        assert!((curve_delta - particle_delta).abs() < 1e-6);
    }
    let posed = scene.primitives.clone();
    let mut offsets = BTreeMap::new();
    offsets.insert(curve_id, [0.1, -0.2]);
    offsets.insert(particle_id, [0.03, 0.04]);
    assert!(scene.set_pose(13.0, &offsets));
    for (index, p) in scene.primitives.iter().enumerate() {
        let parent = expected.get(&p.data[3]).copied();
        let delta = if p.data[3] == particle_id { [0.13, -0.16] }
            else if p.data[3] == curve_id || parent == Some(curve_id) { [0.1, -0.2] }
            else { [0.0, 0.0] };
        for axis in 0..2 { assert!((p.a[axis] - posed[index].a[axis] - delta[axis]).abs() < 1e-6); }
    }
    assert!(scene.validate().is_ok());
    for light in &scene.lights {
        let p = &scene.primitives[light.meta[0] as usize];
        assert_eq!(light.position_radius, p.a);
        assert_eq!(light.emission, scene.materials[p.data[1] as usize].emission);
    }
    scene.particle_curves.insert(9999, curve_id);
    assert!(scene.validate().is_err());
    scene.particle_curves.remove(&9999);
    scene.particle_curves.insert(particle_id, 999);
    assert!(scene.validate().is_err());
}

#[test]
fn glass_defaults_match_material() {
    let scene = Scene::reference(true);
    let primitive = scene.primitives.iter().find(|p| p.data[3] == 3000).unwrap();
    let glass = scene.materials[primitive.data[1] as usize];
    assert_eq!(GLASS_EDGE_WIDTH_DEFAULT, 0.005);
    assert_eq!(primitive.b[3], GLASS_EDGE_WIDTH_DEFAULT);
    assert_eq!(GLASS_ROUGHNESS_DEFAULT, 0.1);
    assert_eq!(glass.base, [0.94, 0.98, 1.0, GLASS_ROUGHNESS_DEFAULT]);
    assert_eq!(glass.optical, [0.0, 1.0, 1.5, GLASS_REFLECTANCE_DEFAULT]);
    assert_eq!(glass.absorption, [0.24, 0.09, 0.04, 0.0]);
    assert_eq!(glass.emission, [0.0; 4]);
    assert_eq!(primitive.data[2], 0);
    assert!(scene.validate().is_ok());
}

#[test]
fn glass_reflectance_clamps_and_preserves_other_lanes() {
    let mut scene = Scene::reference(true);
    let mut expected = scene.materials.clone();
    assert_eq!((GLASS_REFLECTANCE_DEFAULT, GLASS_REFLECTANCE_MIN, GLASS_REFLECTANCE_MAX), (0.4, 0.0, 4.0));
    assert!(!scene.set_glass_reflectance(f32::NAN));
    assert!(!scene.set_glass_reflectance(f32::INFINITY));
    assert!(scene.set_glass_reflectance(-1.0));
    assert!(scene.set_glass_reflectance(0.20));
    assert!(!scene.set_glass_reflectance(0.20));
    assert!(scene.set_glass_reflectance(5.0));
    assert!(!scene.set_glass_reflectance(5.0));
    for &slot in &scene.ui_materials { expected[slot].optical[3] = GLASS_REFLECTANCE_MAX; }
    assert_eq!(bytemuck::cast_slice::<_, u8>(&scene.materials), bytemuck::cast_slice::<_, u8>(&expected));
    assert!(scene.validate().is_ok());
    assert!(scene.set_glass_reflectance(-1.0));
    for &slot in &scene.ui_materials { expected[slot].optical[3] = GLASS_REFLECTANCE_MIN; }
    assert_eq!(bytemuck::cast_slice::<_, u8>(&scene.materials), bytemuck::cast_slice::<_, u8>(&expected));
    let mut off = Scene::reference(false);
    assert!(!off.set_glass_reflectance(GLASS_REFLECTANCE_MAX));
}

#[test]
fn glass_roughness_is_clamped_and_only_updates_its_material() {
    let mut scene = Scene::reference(true);
    let glass_index = scene.primitives.iter().find(|p| p.data[3] == 3000).unwrap().data[1] as usize;
    let mut expected = scene.materials.clone();
    let primitives = scene.primitives.clone();
    let rest = scene.rest_primitives.clone();
    let nodes = scene.nodes.clone();
    let lights = scene.lights.clone();
    let background = scene.background;

    assert_eq!(GLASS_ROUGHNESS_MIN, 0.0);
    assert_eq!(GLASS_ROUGHNESS_MAX, 0.35);
    assert!(!scene.set_glass_roughness(GLASS_ROUGHNESS_DEFAULT));
    assert!(scene.set_glass_roughness(-1.0));
    assert_eq!(scene.materials[glass_index].base[3], GLASS_ROUGHNESS_MIN);
    assert!(!scene.set_glass_roughness(f32::NAN));
    assert!(!scene.set_glass_roughness(f32::INFINITY));
    assert_eq!(scene.materials[glass_index].base[3], GLASS_ROUGHNESS_MIN);
    assert!(scene.set_glass_roughness(0.20));
    assert_eq!(scene.materials[glass_index].base[3], 0.20);
    assert!(!scene.set_glass_roughness(0.20));
    assert!(scene.set_glass_roughness(1.0));
    assert_eq!(scene.materials[glass_index].base[3], GLASS_ROUGHNESS_MAX);
    assert!(!scene.set_glass_roughness(1.0));
    for &slot in &scene.ui_materials { expected[slot].base[3] = GLASS_ROUGHNESS_MAX; }
    assert_eq!(bytemuck::cast_slice::<_, u8>(&scene.materials), bytemuck::cast_slice::<_, u8>(&expected));
    assert_eq!(bytemuck::cast_slice::<_, u8>(&scene.primitives), bytemuck::cast_slice::<_, u8>(&primitives));
    assert_eq!(bytemuck::cast_slice::<_, u8>(&scene.rest_primitives), bytemuck::cast_slice::<_, u8>(&rest));
    assert_eq!(bytemuck::cast_slice::<_, u8>(&scene.nodes), bytemuck::cast_slice::<_, u8>(&nodes));
    assert_eq!(bytemuck::cast_slice::<_, u8>(&scene.lights), bytemuck::cast_slice::<_, u8>(&lights));
    assert_eq!(scene.background, background);

    let mut off = Scene::reference(false);
    let materials = off.materials.clone();
    assert!(!off.set_glass_roughness(GLASS_ROUGHNESS_MAX));
    assert_eq!(bytemuck::cast_slice::<_, u8>(&off.materials), bytemuck::cast_slice::<_, u8>(&materials));
}

#[test]
fn validation_rejects_bad_bounds_graph_coverage_and_indices() {
    let mut scene = Scene::reference(true);
    scene.nodes[0].min[0] = scene.nodes[0].max[0];
    assert!(scene.validate().is_err());
    let mut scene = Scene::reference(true);
    scene.nodes[0].meta[0] = 0;
    assert!(scene.validate().is_err());
    let mut scene = Scene::reference(true);
    let leaf = scene.nodes.iter_mut().find(|node| node.meta[3] > 0).unwrap();
    leaf.meta[2] = u32::MAX;
    assert!(scene.validate().is_err());
    let mut scene = Scene::reference(true);
    scene.lights[0].meta[0] = u32::MAX;
    assert!(scene.validate().is_err());
    let mut scene = Scene::reference(true);
    scene.primitives[0].data[1] = u32::MAX;
    assert!(scene.validate().is_err());
}
