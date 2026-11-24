// Included by lens_preview_gpu_tests.rs; shares the active renderer fixture.
#[test]
#[ignore = "explicit headless readback on a hardware Vulkan GPU"]
fn free_tail_fades_in_front_and_in_the_mirror() {
    let (_, mut r, errors) = lens_hardware_fixture(FORMAT);
    let probe = Probe::new(&r);
    r.set_glass_surface(GlassSurface {
        x: 12.0, y: 12.0, width: 104.0, height: 40.0,
        viewport_width: W as f32, viewport_height: H as f32, corner_radius: 0.0,
    }).unwrap();
    assert!(r.update_media_background(1, 1, W, H, &media(|_, _| [0, 0, 0, 255])).unwrap());
    for (control, value) in [
        (Control::Glass, 1.0), (Control::Opacity, 0.0), (Control::BackgroundBlur, 0.0),
        (Control::ReflectionStrength, 0.0), (Control::ReflectionRoughness, 0.0),
        (Control::AntiAlias, 0.0), (Control::Sharpen, 0.0), (Control::Exposure, 0.0),
    ] { edit(&mut r, control, value); }

    // All taps are in the flat face and on the capsule centerline, including
    // the last one inside the round end. The two shapes differ only by profile.
    let end = [88.5, 32.5];
    let uniform = UiLight { id: 250, center: [28.5, 32.5], viewport: [W as f32, H as f32],
        color: [1.0, 0.0, 0.0], power: 0.5, shape: UiLightShape::Segment { end, stroke: 3.2 } };
    let faded = UiLight { shape: UiLightShape::FadedSegment { end, stroke: 3.2 }, ..uniform };
    let taps = [35, 58, 68, 78, 89];
    let check_profile = |base: [f32; 5], fade: [f32; 5]| {
        assert!(base.iter().all(|&p| p > 0.02 && (p / base[0] - 1.0).abs() < 0.1),
            "uniform capsule lost coverage: {base:?}");
        let ratio = std::array::from_fn::<_, 5, _>(|i| fade[i] / base[i]);
        assert!((ratio[0] - 1.0).abs() < 0.03, "attached end should stay full: {ratio:?}");
        assert!(ratio.windows(2).all(|p| p[0] > p[1] + 0.02), "tail did not fade monotonically: {ratio:?}");
        assert!(ratio[4] < 0.01, "round tip still emits: {ratio:?}");
    };
    let core = |f: &Frame| taps.map(|x| linear_pixel(f, W, x, 32)[0]);
    r.set_ui_lights(&[uniform]).unwrap();
    let core_uniform = core(&probe.draw(&mut r, "uniform capsule front"));
    r.set_ui_lights(&[faded]).unwrap();
    let core_faded = core(&probe.draw(&mut r, "faded capsule front"));
    check_profile(core_uniform, core_faded);

    edit(&mut r, Control::ReflectionStrength, 0.15);
    let mirror = |f: &Frame| taps.map(|x| {
        assert_eq!(f.guide[idx(x, 32)][3], 3000.0);
        f.reflected[idx(x, 32)][0]
    });
    r.set_ui_lights(&[uniform]).unwrap();
    let mirror_uniform = mirror(&probe.draw(&mut r, "uniform capsule mirror"));
    r.set_ui_lights(&[faded]).unwrap();
    let mirror_faded = mirror(&probe.draw(&mut r, "faded capsule mirror"));
    check_profile(mirror_uniform, mirror_faded);
    finish_hardware_fixture(&r, &errors);
}

include!("lens_clipped_rail_gpu_tests.rs");
