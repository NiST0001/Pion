#[test]
#[ignore = "explicit headless readback on a hardware Vulkan GPU"]
fn real_gpu_chat_glass_measured_clipped_and_retired() {
    use crate::glass_surface::ChatGlassSurface;
    let (_adapter, mut r, errors) = lens_hardware_fixture(FORMAT);
    r.set_composer_visible(false);
    edit(&mut r, Control::Sharpen, 0.0);
    edit(&mut r, Control::EdgeWidth, 0.070);
    edit(&mut r, Control::ReflectionStrength, 1.0);
    edit(&mut r, Control::ReflectionRoughness, 0.08);
    edit(&mut r, Control::Opacity, 0.0);
    let a = media(|x, y| [if x < 12 { 235 } else { 100 }, (70 + 65 * ((x + y) % 2)) as u8, 21, 255]);
    let b = media(|x, y| [26, if x < 12 { 205 } else { 89 }, (63 + 90 * ((x + y) % 2)) as u8, 255]);
    r.update_media_background(342, 1, W, H, &a).unwrap();
    let probe = Probe::new(&r);
    let bare_a = probe.draw(&mut r, "before chat registration");
    let viewport = [0.0, 0.0, W as f32, H as f32];
    let bubble = ChatGlassSurface {
        surface: GlassSurface { x: 12.35, y: 8.0, width: 42.0, height: 39.0,
            viewport_width: W as f32, viewport_height: H as f32, corner_radius: 9.0 },
        clip: viewport,
    };
    let status = ChatGlassSurface {
        surface: GlassSurface { x: 58.0, y: 43.0, width: 62.0, height: 12.0,
            corner_radius: 4.0, ..bubble.surface }, clip: viewport,
    };
    assert_eq!(r.set_chat_glass(&[bubble, status]), Ok(true));
    assert!(r.needs_frame(false));
    let full_a = probe.draw(&mut r, "measured bubble and status");
    assert_eq!(r.last_optical_passes, [false, false, true]);
    assert_eq!(r.set_chat_glass(&[bubble, status]), Ok(false));
    assert!(!r.needs_frame(false));
    let facet = idx(12, 28);
    let flat = idx(29, 26);
    let cut = idx(29, 23);
    let bar = idx(85, 48);
    assert_eq!(full_a.guide[bar][3], 3101.0);
    assert_eq!(full_a.guide[idx(13, 9)][3], 0.0, "a rounded corner is not a rectangle");
    assert!(full_a.guide[facet][0] < -0.4, "true edge should keep its optical normal: {:?}", full_a.guide[facet]);
    assert_eq!(&full_a.guide[flat][..2], &[0.0; 2]);
    assert_eq!(&full_a.reflected[flat][..3], &[0.0; 3]);
    assert_ne!(full_a.hdr[flat][..3], bare_a.hdr[flat][..3], "flat transmission participates in the shared HDR pass");
    assert!(full_a.reflected[facet][0] > 0.003, "expected a signed red rear return: {:?}", full_a.reflected[facet]);

    let clipped = ChatGlassSurface { clip: [0.0, 23.2, W as f32, H as f32], ..bubble };
    assert_eq!(r.set_chat_glass(&[clipped, status]), Ok(true));
    let clipped_a = probe.draw(&mut r, "scrolled bubble cut through flat interior");
    assert_eq!(clipped_a.guide[cut], full_a.guide[cut]);
    // The scroll clip exposes 20% of this flat pixel. Integrate each
    // linear media interval about its own centroid (checker alternates in Y).
    for c in 0..3 {
        let outside = 0.6 * bare_a.hdr[cut][c] + 0.4 * bare_a.hdr[idx(29,22)][c];
        let inside = 0.9 * full_a.hdr[cut][c] + 0.1 * full_a.hdr[idx(29,24)][c];
        assert!((clipped_a.hdr[cut][c] - (0.2 * outside + 0.8 * inside)).abs() < 0.0003);
    }
    assert_eq!(clipped_a.reflected[cut], full_a.reflected[cut]);
    assert_eq!(clipped_a.guide[idx(29,22)], bare_a.guide[idx(29,22)]);
    assert_eq!(clipped_a.hdr[idx(29,22)], bare_a.hdr[idx(29,22)]);
    assert_eq!(clipped_a.reflected[facet], full_a.reflected[facet]);

    r.update_media_background(342, 2, W, H, &b).unwrap();
    let clipped_b = probe.draw(&mut r, "same shape over replacement colored media");
    assert_eq!(clipped_b.guide, clipped_a.guide);
    assert!(clipped_b.reflected[facet][1] > clipped_b.reflected[facet][0] * 3.0);
    assert!(clipped_a.reflected[facet][0] > clipped_b.reflected[facet][0] * 3.0);
    assert_ne!(clipped_a.hdr[bar], clipped_b.hdr[bar]);
    assert_ne!(clipped_a.hdr[flat], clipped_b.hdr[flat]);

    edit(&mut r, Control::BackgroundBlur, 0.5);
    let frost = probe.draw(&mut r, "inherited global frost");
    assert_ne!(frost.hdr[flat], clipped_b.hdr[flat]);
    assert_eq!(frost.reflected[facet], clipped_b.reflected[facet], "transmission-only frost");
    edit(&mut r, Control::Opacity, 0.6);
    let coat = probe.draw(&mut r, "inherited display-only global coat");
    assert_eq!(r.last_optical_passes, [false; 3]);
    assert_eq!(coat.hdr, frost.hdr);
    assert_ne!(coat.rgba, frost.rgba);
    edit(&mut r, Control::Opacity, 0.0);
    assert_eq!(probe.draw(&mut r, "coat restored").bytes, frost.bytes);
    edit(&mut r, Control::BackgroundBlur, 0.0);
    assert_eq!(probe.draw(&mut r, "optics restored").bytes, clipped_b.bytes);

    let bad = ChatGlassSurface { clip: [f32::NAN, 0.0, 0.0, 0.0], ..bubble };
    assert!(r.set_chat_glass(&[status, bad]).is_err());
    assert!(!r.needs_frame(false));
    let moved = ChatGlassSurface { surface: GlassSurface { x: 69.0, ..bubble.surface }, ..clipped };
    assert_eq!(r.set_chat_glass(&[moved]), Ok(true));
    let moved_b = probe.draw(&mut r, "moved bubble, status hidden");
    assert_eq!(moved_b.guide[flat][3], 0.0);
    assert_eq!(moved_b.guide[idx(85,30)][3], 3100.0);
    assert_eq!(moved_b.guide[idx(110,51)][3], 0.0);
    assert_eq!(r.last_optical_passes, [false, false, true]);
    let forced = probe.draw_with(&mut r, "forced colors", 1.0, true);
    assert!(forced.rgba.chunks_exact(4).all(|p| p == [0, 0, 0, 255]));
    assert_eq!(probe.draw(&mut r, "forced colors off").bytes, moved_b.bytes);

    edit(&mut r, Control::Glass, 0.0);
    let disabled = probe.draw(&mut r, "global glass off");
    assert!(disabled.guide.iter().all(|p| p[3] == 0.0));
    assert_eq!(r.set_chat_glass(&[clipped, status]), Ok(true));
    assert!(!r.needs_frame(false), "offscreen geometry should not dirty a disabled material");
    assert_eq!(probe.draw(&mut r, "disabled measured update").bytes, disabled.bytes);
    assert_eq!(r.last_optical_passes, [false; 3]);
    edit(&mut r, Control::Glass, 1.0);
    assert_eq!(probe.draw(&mut r, "latest layout reenabled").bytes, clipped_b.bytes);

    assert_eq!(r.set_chat_glass(&[]), Ok(true));
    assert_eq!(probe.draw(&mut r, "both chat surfaces removed").bytes, disabled.bytes);
    assert_eq!(r.last_optical_passes, [false, false, true]);
    assert_eq!(r.set_chat_glass(&[]), Ok(false));
    assert_eq!(probe.draw(&mut r, "absent cache").bytes, disabled.bytes);
    assert_eq!(r.last_optical_passes, [false; 3]);
    r.update_media_background(342, 3, W, H, &a).unwrap();
    assert_eq!(probe.draw(&mut r, "no chat returns to initial bytes").bytes, bare_a.bytes);
    finish_hardware_fixture(&r, &errors);
}

#[test]
#[ignore = "explicit headless readback on a hardware Vulkan GPU"]
fn real_gpu_mounted_sidebar_lens_layers_and_returns_finite_rear_rays() {
    use crate::glass_surface::ChatGlassSurface;
    let (_adapter, mut r, errors) = lens_hardware_fixture(FORMAT);
    r.set_composer_visible(false);
    r.set_ui_lights(&[]).unwrap();
    edit(&mut r, Control::EdgeWidth, 0.070);
    edit(&mut r, Control::ReflectionStrength, 1.0);
    edit(&mut r, Control::ReflectionRoughness, 0.0);
    edit(&mut r, Control::Opacity, 0.0);
    edit(&mut r, Control::BackgroundBlur, 0.0);
    let source = media(|_, _| [210, 88, 26, 255]);
    r.update_media_background(343, 1, W, H, &source).unwrap();
    let probe = Probe::new(&r);
    let rail = GlassSurface { x: 0.0, y: 0.0, width: 110.0, height: H as f32,
        viewport_width: W as f32, viewport_height: H as f32, corner_radius: 0.0 };
    let disc = ChatGlassSurface {
        surface: GlassSurface { x: 17.75, y: 18.5, width: 28.0, height: 28.0,
            corner_radius: 14.0, ..rail },
        clip: [0.0, 0.0, W as f32, H as f32],
    };
    let flat = idx(31, 32);
    let clip_pixel = idx(36, 32);
    let beside = idx(48, 32);
    let rim = idx(45, 32);
    let partial = idx(17, 32);
    let corner = idx(19, 20);
    let bare = probe.draw(&mut r, "bare wall");
    assert_eq!(r.set_layout_glass(&[], Some(disc)), Ok(true));
    let single = probe.draw(&mut r, "disc in isolation");
    r.set_glass_panels(Some(rail), None).unwrap();
    assert_eq!(r.set_chat_glass(&[]), Ok(true));
    let under = probe.draw(&mut r, "wide rail");
    assert_eq!(r.set_chat_glass(&[disc]), Ok(true));
    assert_eq!(probe.draw(&mut r, "unmarked disc under rail").hdr[flat], under.hdr[flat]);
    assert_eq!(r.set_layout_glass(&[disc], Some(disc)), Ok(true));
    let stack = probe.draw(&mut r, "wide rail and mounted disc");
    assert_eq!(r.last_optical_passes, [false, false, true]);
    assert_eq!(r.set_layout_glass(&[disc], Some(disc)), Ok(false));
    assert!(!r.needs_frame(false));

    assert_eq!(under.guide[flat][3], 3002.0);
    assert_eq!(stack.guide[flat][3], 3101.0);
    assert!(stack.guide[flat][2] < under.guide[flat][2]);
    assert_eq!(stack.hdr[flat][3], 7.0);
    for c in 0..3 {
        let expected = under.hdr[flat][c] * single.hdr[flat][c] / bare.hdr[flat][c];
        assert!((stack.hdr[flat][c] - expected).abs() < 0.001);
    }
    assert_eq!(stack.guide[corner], under.guide[corner], "corner of the disc's AABB is rail");
    assert_eq!(stack.hdr[beside], under.hdr[beside]);
    assert_eq!(stack.guide[partial], under.guide[partial], "center outside, some covered area");
    assert_eq!(stack.hdr[partial][3], 0.0);
    assert_eq!(stack.guide[rim][3], 3101.0);
    assert_eq!(stack.hdr[rim][3], 0.0);

    let trim = ChatGlassSurface { clip: [0.0, 0.0, 36.25, H as f32], ..disc };
    assert_eq!(r.set_layout_glass(&[disc], Some(trim)), Ok(true));
    let clipped = probe.draw(&mut r, "clip crosses a flat circular face");
    assert_eq!(clipped.guide[clip_pixel], under.guide[clip_pixel]);
    assert_eq!(clipped.hdr[clip_pixel][3], 0.0);
    for c in 0..3 {
        let expected = 0.75 * under.hdr[clip_pixel][c] + 0.25 * stack.hdr[clip_pixel][c];
        assert!((clipped.hdr[clip_pixel][c] - expected).abs() < 0.001);
    }
    assert_eq!(r.set_layout_glass(&[], None), Ok(true));
    assert_eq!(probe.draw(&mut r, "retired mount restores wide rail").bytes, under.bytes);

    // Keep the original .020 half-Z / .070 edge setting for this exact
    // rear-ray witness; the same rim ray is blocked by the wide rail and
    // clears the narrow one. No UI lamps are active, so reflection here is W.
    assert_eq!(r.set_layout_glass(&[], Some(disc)), Ok(true));
    r.chat_glass.use_legacy_mounted_profile();
    r.chat_dirty = true;
    let blocked = probe.draw(&mut r, "wide rail blocks mounted rear rays");
    assert_eq!(blocked.guide[rim][3], 3100.0);
    assert_eq!(&blocked.reflected[rim][..3], &[0.0; 3]);

    assert_eq!(r.set_layout_glass(&[], None), Ok(true));
    r.set_glass_panels(Some(GlassSurface { width: 47.5, ..rail }), None).unwrap();
    let narrow = probe.draw(&mut r, "narrow rail alone");
    assert_eq!(&narrow.reflected[rim][..3], &[0.0; 3]);
    assert_eq!(r.set_layout_glass(&[], Some(disc)), Ok(true));
    r.chat_glass.use_legacy_mounted_profile();
    r.chat_dirty = true;
    let open = probe.draw(&mut r, "direct rim rays pass beyond the narrow rail");
    assert_eq!(open.guide[rim], blocked.guide[rim]);
    let [red, green, _, _] = open.reflected[rim];
    assert!(red.is_finite() && red > 0.001 && red > 3.0 * green,
        "expected direct red rear return: {:?}", open.reflected[rim]);

    assert_eq!(r.set_layout_glass(&[], Some(disc)), Ok(true));
    let lamp = UiLight { id: 25, center: [31.5, 32.5], viewport: [W as f32, H as f32],
        color: [0.25, 0.6, 1.0], power: 2.0, shape: UiLightShape::Disc { radius: 1.0 } };
    r.set_ui_lights(&[lamp]).unwrap();
    r.set_glass_panels(None, None).unwrap();
    let lamp_single = probe.draw(&mut r, "mounted face alone reflects finite lamp");
    r.set_glass_panels(Some(rail), None).unwrap();
    let lamp_stack = probe.draw(&mut r, "mounted face takes sole lamp ownership");
    assert!(lamp_single.reflected[flat][2] > 0.001);
    assert_eq!(lamp_stack.reflected[flat], lamp_single.reflected[flat]);
    finish_hardware_fixture(&r, &errors);
}

#[test]
#[ignore = "explicit headless readback on a hardware Vulkan GPU"]
fn real_gpu_mounted_session_profile_reduces_dark_annulus() {
    use crate::{glass_surface::ChatGlassSurface, ui_material::UI_GOLD};
    const WIDTH: u32 = 192;
    const HEIGHT: u32 = 1382;
    const CENTER: [f32; 2] = [56.0, 691.5];
    const RADIUS: f32 = 18.0;
    let viewport = [WIDTH as f32, HEIGHT as f32];
    let at = |x: u32, y: u32| (y * WIDTH + x) as usize;
    let (_adapter, mut r, errors) = lens_hardware_fixture(FORMAT);
    r.resize(WIDTH, HEIGHT).unwrap();
    r.set_composer_visible(false);
    edit(&mut r, Control::Sharpen, 0.0);
    let source = media_at(WIDTH, HEIGHT, |_, _| [32, 32, 32, 255]);
    r.update_media_background(344, 1, WIDTH, HEIGHT, &source).unwrap();
    let rail = GlassSurface {
        x: 0.0, y: 0.0, width: 352.0 / 3.0, height: viewport[1],
        viewport_width: viewport[0], viewport_height: viewport[1], corner_radius: 0.0,
    };
    r.set_glass_panels(Some(rail), None).unwrap();
    let disc = ChatGlassSurface {
        surface: GlassSurface {
            x: CENTER[0] - RADIUS, y: CENTER[1] - RADIUS,
            width: 2.0 * RADIUS, height: 2.0 * RADIUS, corner_radius: RADIUS, ..rail
        },
        clip: [0.0, 0.0, viewport[0], viewport[1]],
    };
    // Analytic unwaved section of the selected orbit, at its mean power.
    r.set_ui_lights(&[UiLight {
        id: 12_101, center: CENTER, viewport, color: UI_GOLD, power: 0.99,
        shape: UiLightShape::Ring { radius: 14.95, stroke: 1.5 },
    }]).unwrap();
    assert_eq!(r.set_layout_glass(&[], Some(disc)), Ok(true));
    let probe = Probe::new(&r);
    r.chat_glass.use_legacy_mounted_profile();
    r.chat_dirty = true;
    let legacy = probe.draw(&mut r, "legacy mounted session profile");
    assert_eq!(r.set_layout_glass(&[], Some(disc)), Ok(true));
    let production = probe.draw(&mut r, "0.75px roll / 9px thick mounted session profile");

    let flat = at(56, 691);
    let shoulder = at(72, 691); // depth 1.5px, fully outside the direct ring (outer radius 15.70px)
    let transmission = |f: &Frame, i: usize| energy(f.hdr[i]) - energy(f.reflected[i]);
    let display = |f: &Frame, i: usize| {
        let [red, green, blue, _]: [u8; 4] = f.rgba[4 * i..4 * i + 4].try_into().unwrap();
        energy([f32::from(red), f32::from(green), f32::from(blue), 0.0])
    };
    let mut shoulder_pixels = Vec::new();
    for y in 674..710 {
        for x in 38..74 {
            let radius = (x as f32 + 0.5 - CENTER[0]).hypot(y as f32 + 0.5 - CENTER[1]);
            // Whole pixel inside the aperture and clear of the direct lamp.
            if (16.5..=17.25).contains(&radius) { shoulder_pixels.push(at(x, y)); }
        }
    }
    let deficit = |f: &Frame| -> f32 {
        shoulder_pixels.iter().map(|&i| (display(f, flat) - display(f, i)).max(0.0)).sum()
    };
    let (old_flat, new_flat) = (transmission(&legacy, flat), transmission(&production, flat));
    let (old_t, new_t) = (transmission(&legacy, shoulder), transmission(&production, shoulder));
    let (old_r, new_r) = (legacy.reflected[shoulder][0], production.reflected[shoulder][0]);
    let (old_red, new_red) = (legacy.rgba[4 * shoulder], production.rgba[4 * shoulder]);
    let (old_deficit, new_deficit) = (deficit(&legacy), deficit(&production));
    eprintln!("mounted session: flat T {old_flat:.6} -> {new_flat:.6}; shoulder T {old_t:.6} -> {new_t:.6}; \
        shoulder red R {old_r:.6} -> {new_r:.6}, red code {old_red} -> {new_red}; \
        annulus deficit {old_deficit:.2} -> {new_deficit:.2} code-pixels ({} pixels)", shoulder_pixels.len());

    assert!(old_flat > 0.0 && new_flat > 0.0);
    assert!(old_t.abs() < 0.05 * old_flat && new_t > 0.70 * new_flat,
        "the finite wall should go from missed to substantially visible at the shoulder");
    assert!(new_r > old_r && new_red > old_red, "expected stronger visible gold return at the shoulder");
    assert!(old_deficit > 0.0 && new_deficit < old_deficit, "expected a reduced dark annulus");

    for f in [&legacy, &production] {
        assert_eq!(f.guide[flat][3], 3100.0);
        assert_eq!(&f.guide[flat][..2], &[0.0; 2]);
        assert_eq!(f.guide[at(73, 691)][3], 3100.0);
        assert_eq!(f.guide[at(74, 691)][3], 3002.0);
        assert_eq!(f.guide[at(38, 674)][3], 3002.0, "AABB corner stays outside the disc");
    }
    assert!(legacy.guide.iter().zip(&production.guide).all(|(a, b)| a[3] == b[3]),
        "profile must preserve the measured aperture and ownership");
    for (i, owner) in [(at(96, 691), 3002.0), (at(160, 691), 0.0)] {
        assert_eq!(legacy.guide[i][3], owner);
        assert_eq!(legacy.guide[i], production.guide[i]);
        assert_eq!(legacy.hdr[i], production.hdr[i]);
        assert_eq!(legacy.reflected[i], production.reflected[i]);
        assert_eq!(legacy.rgba[4 * i..4 * i + 4], production.rgba[4 * i..4 * i + 4]);
    }
    finish_hardware_fixture(&r, &errors);
}
