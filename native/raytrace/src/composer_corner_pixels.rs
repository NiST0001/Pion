#[test]
#[ignore = "requires separate authorization on the original hardware Vulkan runner"]
fn composer_corner_reflects_off_core_on_face_cut_and_exposed_bubble() {
    use crate::glass_surface::ChatGlassSurface;

    // The runner owns the original device gate. A blanket --ignored alone must not touch Vulkan.
    assert_eq!(std::env::var("PION_TEST_COMPOSER_CORNER_GPU").as_deref(), Ok("1"),
        "explicit authorization on the original hardware runner required");
    // Same native strip as the mounted-session Probe: the shared-plane gap is 276.4 logical px.
    const WIDTH: u32 = 192;
    const HEIGHT: u32 = 1382;
    let viewport = [WIDTH as f32, HEIGHT as f32];
    let (adapter, mut r, errors) = lens_hardware_fixture(FORMAT);
    r.resize(WIDTH, HEIGHT).unwrap();
    assert_eq!(r.frame.size, (WIDTH, HEIGHT));
    eprintln!("composer corner, native {WIDTH}x{HEIGHT}: {:?}", adapter.get_info());
    let probe = Probe::new(&r);
    r.set_glass_panels(None, None).unwrap();
    r.set_ui_materials(Default::default()).unwrap();
    r.set_oneiron_ui(true).unwrap();
    let pane = |x, y, width, height, corner_radius| GlassSurface { x, y, width, height,
        corner_radius, viewport_width: viewport[0], viewport_height: viewport[1] };
    let shell = pane(24., 640., 144., 140., 20.);
    r.set_glass_surface(shell).unwrap();
    r.set_oneiron_layout_glass(&[ChatGlassSurface { surface: pane(4., 610., 120., 84., 12.),
        clip: [0., 0., viewport[0], viewport[1]] }], &[], &[]).unwrap();
    // Black wall removes W; leave the Oneiron and bubble reflection materials at their defaults.
    r.update_media_background(1, 1, 1, 1, &[0, 0, 0, 255]).unwrap();
    edit(&mut r, Control::AntiAlias, 0.);
    edit(&mut r, Control::Sharpen, 0.);
    let end = [shell.x + shell.corner_radius, shell.y];
    let stroke = 1.8;
    let segment = UiLight { id: 12_640, center: [shell.x, shell.y + shell.corner_radius], viewport,
        color: [1., 0.23, 0.025], power: 1.65, shape: UiLightShape::Segment { end, stroke } };
    let corner = UiLight { shape: UiLightShape::ComposerCorner { end, stroke, clip: None }, ..segment };
    let clip = [shell.x, shell.y, shell.x + shell.width, shell.y + shell.height];
    r.set_ui_lights(&[]).unwrap();
    let off = probe.draw(&mut r, "no lamp");
    r.set_ui_lights(&[segment.clipped_to(clip).unwrap()]).unwrap();
    let old = probe.draw(&mut r, "shared-plane Segment");
    r.set_ui_lights(&[corner.clipped_to(clip).unwrap()]).unwrap();
    let new = probe.draw(&mut r, "mounted ComposerCorner");
    edit(&mut r, Control::ReflectionStrength, 0.); // bubble inherits global
    edit(&mut r, Control::Target, 1.);
    assert_eq!(r.selected_target(), 3000);
    edit(&mut r, Control::ReflectionStrength, 0.); // composer has its own preset
    let zero = probe.draw(&mut r, "same mounted lamp, zero material response");
    finish_hardware_fixture(&r, &errors);

    for (label, margin, owner, bevel) in [
        ("flat 3000", 15, 3000., false), ("cut 3000", 13, 3000., true), ("bubble 3100", 8, 3100., false),
    ] {
        let (x, y) = (shell.x as u32 + margin, shell.y as u32 + margin);
        let i = (y * WIDTH + x) as usize;
        // Signed center distance to the cut. Exclude the entire pixel square from the direct capsule.
        let d = (2. * margin as f32 + 1. - shell.corner_radius) * std::f32::consts::FRAC_1_SQRT_2;
        assert!(d.abs() > stroke * 0.5 + std::f32::consts::FRAC_1_SQRT_2);
        let g = new.guide[i];
        assert_eq!(g[3], owner, "{label} at ({x},{y}): {g:?}");
        assert!(if bevel { g[0] < 0. && g[1] > 0. } else { g[..2] == [0., 0.] }, "{label}: {g:?}");
        for f in [&off, &old, &zero] { assert_eq!(f.guide[i], g, "{label}: ownership or normal moved"); }
        let warm = |f: &Frame| f.reflected[i][0] - f.reflected[i][2];
        let code = |f: &Frame| i32::from(f.rgba[4*i]);
        let (delta, mount, display) = (warm(&new) - warm(&off), warm(&new) - warm(&old), code(&new) - code(&old));
        eprintln!("{label} ({x},{y}) guide={g:?} warm ΔR vs off={delta}, vs Segment={mount}, Δred8 vs Segment={display}");
        assert_eq!(off.reflected[i][..3], [0.; 3], "{label}: black-wall control");
        assert_eq!(zero.reflected[i][..3], [0.; 3], "{label}: material zero");
        assert_eq!(zero.rgba[4*i..4*i+4], off.rgba[4*i..4*i+4], "{label}: direct core at probe");
        assert!(delta > 0.001 && code(&new) >= code(&off) + 2, "{label}: missing visible warm reflection");
        assert!(warm(&old) > warm(&off), "{label}: legacy Segment control was dark");
        assert!(mount.abs() > 0.0005 && mount * display as f32 > 0., "{label}: no matching R/display separation");
        if bevel { assert!(mount > 0., "{label}: shared plane won on the cut"); }
    }
}
