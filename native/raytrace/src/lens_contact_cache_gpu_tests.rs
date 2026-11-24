// Included by renderer::tests::lens_preview; share its Vulkan fixture and readback.
#[test]
#[ignore = "explicit headless readback on a hardware Vulkan GPU"]
fn rail_contact_live_edits_invalidate_only_lens() {
    use Control::*;
    const WIDTH: u32 = 1714;
    const HEIGHT: u32 = 1382;
    const LENS: [bool; 3] = [false, false, true];
    const RESOLVE: [bool; 3] = [false; 3];
    let viewport = [WIDTH as f32, HEIGHT as f32];
    let (_, mut r, errors) = lens_hardware_fixture(FORMAT);
    r.resize(WIDTH, HEIGHT).unwrap();
    let target = |r: &mut Renderer, id| edit(r, Target,
        crate::appearance::UI_TARGETS.iter().position(|&(key, _)| key == id).unwrap() as f32);
    let surface = |x, y, width, height, corner_radius| GlassSurface {
        x, y, width, height, viewport_width: viewport[0], viewport_height: viewport[1], corner_radius,
    };
    let seam = 117.0 + 1.0 / 3.0;
    let rail = surface(0.0, 0.0, seam, viewport[1], 0.0);
    let bar = surface(seam, 0.0, viewport[0] - seam, 91.0, 0.0);
    r.set_glass_panels(Some(rail), Some(bar)).unwrap();
    r.set_glass_surface(surface(seam + 24.0, 1256.0, viewport[0] - seam - 48.0, 102.0, 51.0)).unwrap();
    for (key, value) in [(ReflectionStrength, 0.0), (GlassBlue, 0.0), (AntiAlias, 0.0), (Sharpen, 0.0)] {
        edit(&mut r, key, value);
    }
    target(&mut r, 3002);
    edit(&mut r, ReflectionStrength, 1.0);
    r.set_ui_lights(&[UiLight { id: 100, center: [350.5, 1300.5], viewport,
        color: [0.0, 0.0, 1.0], power: 0.25, shape: UiLightShape::Disc { radius: 4.0 },
    }]).unwrap();
    // One upload for the whole test; a new revision would hide a stale lens cache.
    assert!(r.update_media_background(1, 1, WIDTH, HEIGHT, &media_at(WIDTH, HEIGHT, |x, _| {
        if x < 110 { [0, 255, 0, 255] } else if x < 450 { [255, 0, 0, 255] }
        else { [0, 0, 255, 255] }
    })).unwrap());
    let probe = Probe::new(&r);
    let check = |r: &Renderer, label: &str, passes| {
        assert_eq!(r.last_optical_passes, passes, "{label}");
        assert_eq!(r.media_revision, Some((1, 1)));
        assert!(!r.needs_frame(false), "{label} left work pending");
    };
    let draw = |r: &mut Renderer, label, passes| {
        assert!(r.needs_frame(false), "{label} did not schedule a draw");
        let f = probe.draw(r, label);
        check(r, label, passes);
        let ix = |x, y| (y * WIDTH + x) as usize;
        let upper = ix(116, 30);
        let lower = ix(117, 1307);
        assert_eq!(f.guide[upper][3], 3002.0);
        let t = |i: usize| std::array::from_fn::<_, 3, _>(|c| f.hdr[i][c] - f.reflected[i][c]);
        let core = linear_pixel(&f, WIDTH, 350, 1300)[2];
        (f.reflected[upper], f.reflected[lower], t(upper), t(lower), f.hdr[ix(350, 1300)], core)
    };
    let clear = draw(&mut r, "joined clear setup", [false, true, true]);
    assert!(clear.0[2] > 0.1 && clear.1[1] > 0.1, "missing colored contact returns: {clear:?}");
    assert!(clear.4[0] > 0.7 && (clear.5 - 0.25).abs() < 0.004, "missing flat T or front core");
    let clear_settings = r.settings_snapshot(false);
    target(&mut r, 3003);
    edit(&mut r, Opacity, 1.0);
    let bar_opaque = draw(&mut r, "local bar opacity", LENS);
    assert_eq!(bar_opaque.0[..3], [0.0; 3]);
    assert_eq!(bar_opaque.1, clear.1, "bar opacity touched distant composer return");
    edit(&mut r, GlassRed, 0.25);
    assert_eq!(draw(&mut r, "bar tint only", RESOLVE), bar_opaque);
    edit(&mut r, Defaults, 0.0);
    assert_eq!(draw(&mut r, "bar Defaults", LENS), clear);

    target(&mut r, 0);
    edit(&mut r, Opacity, 1.0);
    let opaque = draw(&mut r, "global opacity", LENS);
    assert_eq!(opaque.0, bar_opaque.0);
    assert!(opaque.1[1] < 0.003, "opaque composer retained green return: {opaque:?}");
    close_rgb(opaque.2, clear.2, 0.002, "upper T");
    close_rgb(opaque.3, clear.3, 0.002, "lower T");
    assert_eq!((opaque.4, opaque.5), (clear.4, clear.5), "flat T or front core changed");
    let opaque_settings = r.settings_snapshot(false);
    target(&mut r, 3000);
    edit(&mut r, Opacity, 0.0);
    assert_eq!(draw(&mut r, "composer override", LENS).1, clear.1);
    r.apply_panel_edit(PanelEdit::inherit(Opacity)).unwrap();
    assert_eq!(draw(&mut r, "composer inherit", LENS), opaque);

    let render = |r: &mut Renderer, label: &str, passes| {
        r.render_into(false, &PanelDraw::default(), 1.0, false, &probe.target, &probe.view).unwrap();
        check(r, label, passes);
    };
    r.set_composer_visible(false);
    render(&mut r, "fully hidden composer", LENS);
    edit(&mut r, Opacity, 0.0);
    render(&mut r, "hidden composer opacity", RESOLVE);
    r.set_composer_visible(true);
    assert_eq!(draw(&mut r, "revealed composer uses current opacity", LENS).1, clear.1);
    target(&mut r, 3003);
    edit(&mut r, Glass, 0.0);
    render(&mut r, "disabled bar", LENS);
    edit(&mut r, Opacity, 0.0);
    render(&mut r, "disabled bar opacity", RESOLVE);
    edit(&mut r, Glass, 1.0);
    assert_eq!(draw(&mut r, "re-enabled bar uses current opacity", LENS), clear);
    r.set_glass_panels(Some(rail), Some(GlassSurface { x: seam + 1.0, ..bar })).unwrap();
    render(&mut r, "separate bar", LENS);
    edit(&mut r, Opacity, 1.0);
    render(&mut r, "separate bar opacity", RESOLVE);
    r.set_glass_panels(Some(rail), Some(GlassSurface { x: seam - 1.0, ..bar })).unwrap();
    let flying = draw(&mut r, "overlapping during flight", LENS);
    edit(&mut r, Opacity, 0.5);
    assert_eq!(draw(&mut r, "overlap without a measured join", RESOLVE).1, flying.1);
    r.set_glass_panels(Some(rail), Some(bar)).unwrap();
    render(&mut r, "joined bar restored", LENS);
    target(&mut r, 3002);
    edit(&mut r, ReflectionStrength, 0.0);
    render(&mut r, "zero rail strength", LENS);
    target(&mut r, 3000);
    edit(&mut r, Opacity, 1.0);
    render(&mut r, "opacity with zero rail strength", RESOLVE);

    r.restore_settings(&opaque_settings).unwrap();
    assert_eq!(draw(&mut r, "opaque settings restored", LENS), opaque);
    r.restore_settings(&clear_settings).unwrap();
    assert_eq!(draw(&mut r, "clear settings restored", LENS), clear);
    target(&mut r, 0);
    edit(&mut r, Opacity, 1.0);
    assert_eq!(draw(&mut r, "global opacity before Defaults", LENS), opaque);
    edit(&mut r, Defaults, 0.0);
    assert_eq!(draw(&mut r, "global Defaults keeps rail override", LENS).0, clear.0);

    // Probe the returned R itself. The composer center contact above returns
    // first-interface Fresnel; near the rounded ends there are transmitted
    // chords too. Only the rail has positive reflection strength here.
    r.restore_settings(&clear_settings).unwrap();
    let read_returns = |r: &mut Renderer, label, passes| {
        let f = probe.draw(r, label);
        check(r, label, passes);
        let sample = |y| f.reflected[(y * WIDTH + 117) as usize];
        ([4, 15, 30, 45].map(sample), [1256, 1259, 1354, 1355, 1356, 1357].map(sample))
    };
    let base = read_returns(&mut r, "clear returns before T-only edits", LENS);
    let delta = |a: &[[f32; 4]], b: &[[f32; 4]]| -> f32 {
        a.iter().zip(b).flat_map(|(a, b)| (0..3).map(|c| (a[c] - b[c]).abs())).sum()
    };
    for (id, control, value) in [(3000, BackgroundBlur, 1.0), (3000, GlassBrightness, 0.0),
                                 (3003, BackgroundBlur, 1.0), (3003, GlassBrightness, 0.0)] {
        target(&mut r, id);
        edit(&mut r, control, value);
        assert!(r.needs_frame(false));
        let next = read_returns(&mut r, "only struck glass T changed", LENS);
        let upper = delta(&next.0, &base.0);
        let lower = delta(&next.1, &base.1);
        eprintln!("CONTACT cache target={id} {control:?}={value}: rail R L1 upper={upper:.6} lower={lower:.6}");
        if id == 3003 {
            assert!(upper > 0.01);
            assert_eq!(lower, 0.0);
        } else {
            assert!(lower > 0.005);
            assert_eq!(upper, 0.0);
        }
        if control == BackgroundBlur {
            r.apply_panel_edit(PanelEdit::inherit(control)).unwrap();
        } else {
            edit(&mut r, Defaults, 0.0);
        }
        assert!(read_returns(&mut r, "inherit/defaults restores sharp unit gain", LENS) == base);
    }

    // Pin local reflectivity and mask these global T edits at the composer,
    // so the inherited bar field alone changes the sampled rail returns.
    for id in [3000, 3003] {
        target(&mut r, id);
        edit(&mut r, ReflectionStrength, 0.0);
    }
    target(&mut r, 3000);
    edit(&mut r, BackgroundBlur, 0.0);
    edit(&mut r, GlassBrightness, 1.0);
    for (control, value) in [(BackgroundBlur, 1.0), (GlassBrightness, 0.0)] {
        target(&mut r, 0);
        edit(&mut r, control, value);
        let inherited = read_returns(&mut r, "bar inherits global T edit", LENS);
        assert!(delta(&inherited.0, &base.0) > 0.01 && inherited.1 == base.1);
        edit(&mut r, Defaults, 0.0);
        assert_eq!(read_returns(&mut r, "global Defaults refreshes inherited return", LENS), base);
        assert_ne!(r.element_values(3000).override_mask & (1 << control as u32), 0);
    }
    r.restore_settings(&clear_settings).unwrap();
    assert_eq!(read_returns(&mut r, "saved clear settings restore both contacts", LENS), base);

    // Editing the rail bevel changes the seated bar's depth even on its flat
    // interior. A separate bar keeps its authored depth and sparse appearance.
    target(&mut r, 3003);
    edit(&mut r, EdgeWidth, 0.013);
    edit(&mut r, GlassBrightness, 0.75);
    let bar_overrides = |r: &Renderer| r.settings_snapshot(false).instances.into_iter()
        .find(|(id, _)| *id == 3003).unwrap().1;
    let saved_bar = bar_overrides(&r);
    let depth = |r: &mut Renderer, label| {
        let f = probe.draw(r, label);
        check(r, label, LENS);
        let guide = f.guide[(45 * WIDTH + 350) as usize];
        assert_eq!(guide[3], 3003.0);
        assert_eq!(guide[..2], [0.0; 2]);
        guide[2]
    };
    let before = depth(&mut r, "joined before rail edge edit");
    target(&mut r, 3002);
    let old_edge = r.element_values(3002).glass_edge_width;
    edit(&mut r, EdgeWidth, 0.02);
    let seated = depth(&mut r, "joined after rail edge edit");
    r.set_glass_panels(Some(rail), Some(GlassSurface { x: seam + 1.0, ..bar })).unwrap();
    let separate = depth(&mut r, "authored depth with measured gap");
    r.set_glass_panels(Some(rail), Some(bar)).unwrap();
    assert_eq!(depth(&mut r, "joined again"), seated);
    eprintln!("CONTACT cache guide depth before={before:.6} seated={seated:.6} separate={separate:.6}");
    assert!((seated - before - (0.02 - old_edge)).abs() < 1e-6);
    assert!((seated - separate - 0.02).abs() < 1e-6);
    assert!(bar_overrides(&r) == saved_bar);

    for (rail_control, off) in [(ReflectionStrength, 0.0), (Glass, 0.0)] {
        r.restore_settings(&clear_settings).unwrap();
        target(&mut r, 3002);
        edit(&mut r, rail_control, off);
        let no_returns = read_returns(&mut r, "non-reflecting rail", LENS);
        assert_eq!(no_returns.0.map(|p| [p[0], p[1], p[2]]), [[0.0; 3]; 4]);
        assert_eq!(no_returns.1.map(|p| [p[0], p[1], p[2]]), [[0.0; 3]; 6]);
        target(&mut r, 3003);
        for (control, value, passes) in [(Opacity, 0.5, RESOLVE), (GlassRed, 0.25, RESOLVE),
            (BackgroundBlur, 1.0, LENS), (GlassBrightness, 0.0, LENS)] {
            edit(&mut r, control, value);
            assert_eq!(read_returns(&mut r, "bar edit without rail R", passes), no_returns);
        }
    }
    finish_hardware_fixture(&r, &errors);
}
