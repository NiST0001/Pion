// Included by lens_preview_gpu_tests.rs; exercise the production geometry and optics.
#[test]
#[ignore = "explicit headless readback on a hardware Vulkan GPU"]
fn pressed_panel_seam_readback() {
    const WIDTH: u32 = 544;
    const HEIGHT: u32 = 128;
    const BOTTOM: f32 = 64.58;
    let viewport = [WIDTH as f32, HEIGHT as f32];
    let i = |x, y| (y * WIDTH + x) as usize;
    let (adapter, mut r, errors) = lens_hardware_fixture(FORMAT);
    r.resize(WIDTH, HEIGHT).unwrap();
    r.set_composer_visible(false);
    for (k, v) in [(Control::Glass, 1.0), (Control::EdgeWidth, 0.004),
        (Control::ReflectionStrength, 1.0), (Control::ReflectionRoughness, 0.1),
        (Control::Opacity, 0.0), (Control::AntiAlias, 0.0), (Control::Sharpen, 0.0)] {
        edit(&mut r, k, v);
    }
    // This fixture asserts complete shadow behind the cut. Test clear glass
    // separately with the same physical join in lens_contact_gpu_tests.rs.
    let target = |id| crate::appearance::UI_TARGETS.iter().position(|&(key, _)| key == id).unwrap() as f32;
    edit(&mut r, Control::Target, target(3003));
    edit(&mut r, Control::Opacity, 1.0);
    edit(&mut r, Control::Target, 0.0);
    let probe = Probe::new(&r);
    r.update_media_background(1, 1, WIDTH, HEIGHT,
        &media_at(WIDTH, HEIGHT, |_, _| [160, 160, 160, 255])).unwrap();
    let mut last: Option<(u32, f32)> = None;
    eprintln!("LENS seam adapter={}", adapter.get_info().name);
    for (col, phase) in [(117, 0.49), (117, 0.51), (416, 0.49), (416, 0.51)] {
        let seam = col as f32 + phase;
        let rail = GlassSurface { x: 0.0, y: 0.0, width: seam, height: viewport[1],
            viewport_width: viewport[0], viewport_height: viewport[1], corner_radius: 0.0 };
        let bar = GlassSurface { x: seam, width: viewport[0] - seam, height: BOTTOM, ..rail };
        let layout = |r: &mut Renderer| r.set_glass_panels(Some(rail), Some(bar)).unwrap();
        r.set_glass_panels(None, Some(bar)).unwrap();
        let standalone = probe.draw(&mut r, "standalone authored left and bottom rolls");
        layout(&mut r);
        let joined = probe.draw(&mut r, "clipped topbar under the rail");
        let edge = i(col, 25);
        let rail_sample = i(col - 1, 25);
        let flat = i(col + 4, 25);
        let bottom = i(col + 1, 64);
        assert_eq!(joined.guide[rail_sample][3], 3002.0);
        assert!(joined.guide[rail_sample][2] < joined.guide[flat][2]);
        assert_eq!(joined.guide[edge][3], if phase < 0.5 { 3003.0 } else { 3002.0 });
        if phase < 0.5 { assert_eq!(joined.guide[edge][..2], [0.0; 2]); }
        assert_eq!(joined.guide[bottom][3], 3003.0);
        assert_eq!(joined.guide[bottom][0], 0.0);
        assert!(joined.guide[bottom][1] < -0.2);
        assert!(standalone.reflected[edge][0] > 0.002);
        assert_eq!(joined.reflected[edge][0], 0.0, "second vertical highlight or rear R through adjacent bar");
        assert!(joined.reflected[i(col, 80)][0] > 0.002, "rail lost its visible return below the topbar");
        // The rail stays at its authored Z. Equal authored slab fronts mean
        // seating the bar at the rail lip lowers it by the rail's bevel depth.
        // Its existing bottom roll must translate rigidly, with no XY change.
        let rail_edge = r.scene.primitives.iter().find(|p| p.data[3] == 3002).unwrap().b[3];
        assert_eq!(joined.guide[bottom][..2], standalone.guide[bottom][..2]);
        assert!((joined.guide[bottom][2] - standalone.guide[bottom][2] - rail_edge).abs() < 1.0e-6);
        assert!((joined.reflected[bottom][0] - standalone.reflected[bottom][0]).abs() < 0.002);
        assert!(joined.reflected[bottom][0] > 0.002, "bottom rear R lost");
        assert_eq!(joined.hdr[i(col + 1, 25)][0], joined.hdr[flat][0], "extra shoulder on the bar side");
        let seam_t = joined.hdr[edge][0];
        assert!(seam_t > 0.60 * joined.hdr[flat][0] && seam_t <= joined.hdr[flat][0]);
        if let Some((previous_col, t)) = last {
            if previous_col == col { assert!((seam_t - t).abs() < 0.005, "T jumped at a center-ID flip"); }
        }
        last = Some((col, seam_t));

        let tab = UiLight::topbar_tab(seam + 54.0, [0.0, BOTTOM], viewport, 84.0).unwrap();
        r.set_ui_lights(&[tab]).unwrap();
        let lit = probe.draw(&mut r, "first measured tab lights the bar next to the join");
        let receiver = i(col + 54, tab.center[1] as u32);
        let glint = lit.reflected[receiver][2] - joined.reflected[receiver][2];
        eprintln!("LENS seam x={seam:.2} standalone_left_R={:.6} joined_left_R={:.6} bottom_R={:.6} bottom_lamp={glint:.6} T_edge={seam_t:.6} T_flat={:.6}",
            standalone.reflected[edge][0], joined.reflected[edge][0], joined.reflected[bottom][0], joined.hdr[flat][0]);
        assert!(glint > 0.001, "missing finite lamp on the bar beside seam");
        r.set_ui_lights(&[]).unwrap();
        if col == 416 && phase > 0.5 {
            edit(&mut r, Control::Target, target(3002));
            edit(&mut r, Control::Glass, 0.0);
            let disabled = probe.draw(&mut r, "registered but disabled rail");
            assert!(disabled.bytes == standalone.bytes, "disabled rail must match absent rail");
            edit(&mut r, Control::Glass, 1.0);
            edit(&mut r, Control::Target, target(3003));
            edit(&mut r, Control::Glass, 0.0);
            let disabled = probe.draw(&mut r, "registered but disabled bar");
            r.set_glass_panels(Some(rail), None).unwrap();
            let standalone = probe.draw(&mut r, "standalone rail");
            assert!(disabled.bytes == standalone.bytes, "disabled bar must match absent bar");
        }
    }
    finish_hardware_fixture(&r, &errors);
}

include!("lens_contact_gpu_tests.rs");
include!("lens_wide_join_gpu_tests.rs");

