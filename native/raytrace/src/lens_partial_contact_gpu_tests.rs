// Included by lens_preview_gpu_tests.rs; uses the production optics readback.
#[test]
#[ignore = "explicit headless readback on a hardware Vulkan GPU"]
fn straight_rear_partial_contact() {
    const W: u32 = 384;
    const H: u32 = 400;
    let (adapter, mut r, errors) = lens_hardware_fixture(FORMAT);
    r.resize(W, H).unwrap();
    r.set_ui_lights(&[]).unwrap();
    r.set_ui_materials(Default::default()).unwrap();
    let target = |id| crate::appearance::UI_TARGETS.iter().position(|&(key, _)| key == id).unwrap() as f32;
    for (id, strength) in [(3000, 0.0), (3002, 1.0)] {
        edit(&mut r, Control::Target, target(id));
        for (key, value) in [(Control::Glass, 1.0), (Control::EdgeWidth, 6.91 / H as f32),
            (Control::ReflectionStrength, strength), (Control::ReflectionRoughness, 0.1),
            (Control::Opacity, if id == 3000 { 1.0 } else { 0.0 })] {
            edit(&mut r, key, value);
        }
    }
    edit(&mut r, Control::Target, 0.0);
    for key in [Control::AntiAlias, Control::Sharpen, Control::Exposure] {
        edit(&mut r, key, 0.0);
    }
    let rail = GlassSurface { x: 0.0, y: 0.0, width: 48.0 + 1.0 / 3.0, height: H as f32,
        viewport_width: W as f32, viewport_height: H as f32, corner_radius: 0.0 };
    let blocker = GlassSurface { x: rail.width + 7.0, y: 340.0, width: 300.0, height: 30.0,
        corner_radius: 15.0, ..rail };
    r.set_image_background(1, 1, &[255; 4]).unwrap();
    r.set_glass_panels(Some(rail), None).unwrap();
    r.set_composer_visible(false);
    let probe = Probe::new(&r);
    let bare = probe.draw(&mut r, "white plane with unblocked rail");
    r.set_composer_visible(true);
    r.set_glass_surface(blocker).unwrap();
    let aligned = probe.draw(&mut r, "finite capsule over the straight rear bundle");
    r.set_glass_surface(GlassSurface { y: blocker.y + 0.375, ..blocker }).unwrap();
    let fractional = probe.draw(&mut r, "capsule at fractional Y");
    let i = |x: usize, y: usize| y * W as usize + x;
    let full = bare.reflected[i(47, 340)][0];
    let partial = fractional.reflected[i(47, 340)][0];
    assert!(full > 1.0 && (partial / full - 0.375).abs() < 0.003, "partial {partial}, full {full}");
    assert_eq!(aligned.reflected[i(47, 339)], bare.reflected[i(47, 339)]);
    for y in 340..370 {
        assert_eq!(aligned.reflected[i(47, y)][..3], [0.0; 3]);
        assert_eq!(aligned.guide[i(47, y)], bare.guide[i(47, y)]);
    }
    for y in 341..370 {
        assert_eq!(fractional.reflected[i(47, y)][..3], [0.0; 3]);
    }
    // Independent f64 dense depth scan, with tangent coverage from the
    // maximum finite capsule chord over Z. These rows cross old cell flips.
    let rows = [(340, 2.47879), (343, 1.75306), (347, 1.28048), (348, 1.20237), (354, 0.98015)];
    let measured = rows.map(|(y, _)| aligned.reflected[i(48, y)][0]);
    for ((y, expected), actual) in rows.into_iter().zip(measured) {
        assert!((actual - expected).abs() < 0.026, "x48 y{y}: {actual} vs {expected}");
    }
    eprintln!("partial contact adapter={} full={full:.6} partial={partial:.6} cap={measured:?}", adapter.get_info().name);
    finish_hardware_fixture(&r, &errors);
}
