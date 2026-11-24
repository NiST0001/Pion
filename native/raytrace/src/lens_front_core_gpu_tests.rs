// Included by lens_preview_gpu_tests.rs; share its Vulkan fixture and readback.
#[test]
#[ignore = "explicit headless readback on a hardware Vulkan GPU"]
fn front_cores_resolve_over_glass() {
    use crate::ui_material::UiEmission;

    const TW: u32 = 160;
    const TH: u32 = 80;
    const DPI: f32 = 1.25;
    let (_, mut r, errors) = lens_hardware_fixture(FORMAT);
    let probe = Probe::with_target(&r, TW, TH);
    let viewport = [W as f32, H as f32];
    r.set_glass_surface(GlassSurface {
        x: 12.0, y: 12.0, width: 104.0, height: 40.0,
        viewport_width: viewport[0], viewport_height: viewport[1], corner_radius: 6.0,
    }).unwrap();
    for (c, v) in [
        (Control::Glass, 1.0), (Control::GlassBrightness, 1.0), (Control::EdgeWidth, 0.07),
        (Control::Opacity, 0.75), (Control::GlassRed, 1.0), (Control::GlassGreen, 0.0),
        (Control::GlassBlue, 0.0), (Control::ReflectionStrength, 0.0),
        (Control::ReflectionRoughness, 0.0), (Control::BackgroundBlur, 0.0),
        (Control::AntiAlias, 0.0), (Control::Sharpen, 0.0), (Control::Exposure, 1.0),
    ] { edit(&mut r, c, v); }

    let draw = |r: &mut Renderer, label| probe.draw_with(r, label, DPI, false);
    let rgb = |f: &Frame, x, y| linear_pixel(f, TW, x, y);
    let mut disc = UiLight { id: 1, center: [40.4, 32.4], viewport,
        color: [0.8, 0.3, 0.6], power: 0.5, shape: UiLightShape::Disc { radius: 2.4 } };
    let disc_rgb = disc.color.map(|c| c * disc.power * 2.0); // EV +1 once
    let tint = [0.08, 0.0, 0.0];
    let coat = 0.75_f32.powi(2);
    let saturated = |channel: usize, core: [f32; 3]| -> [f32; 3] {
        // Fully saturated SDR backing in one channel; black in the others.
        // Mix the exposed glass+lamp and protected lamp+tint endpoints. The
        // saturated channel cannot be recovered by adding to the coated SDR
        // wall or by clamping T+core and then subtracting the core.
        std::array::from_fn(|c| {
            let uncoated = if c == channel { 1.0 } else { core[c] };
            (1.0 - coat) * uncoated + coat * (core[c] + tint[c])
        })
    };
    for (sequence, channel, sigma, aa, sharp) in [(1, 0, 0.0_f32, 0.0, 0.0), (2, 2, 8.0, 1.0, 6.0)] {
        // Same source, new revision and saturated hue; a visible stripe
        // texture in HDR exercises replacement and real frost work.
        let pixels = media(|x, _| {
            let mut p = [0, 0, 0, 255];
            p[channel] = if x % 8 < 4 { 215 } else { 255 };
            p
        });
        assert!(r.update_media_background(1, sequence, W, H, &pixels).unwrap());
        edit(&mut r, Control::BackgroundBlur, (sigma / 32.0).sqrt());
        edit(&mut r, Control::AntiAlias, aa);
        edit(&mut r, Control::AaStrength, 1.0);
        edit(&mut r, Control::Sharpen, sharp);
        r.set_ui_lights(&[]).unwrap();
        let off = draw(&mut r, "saturated tinted wall without disc");
        assert_eq!(off.guide[idx(40, 32)][3], 3000.0);
        close_rgb(rgb(&off, 50, 40), saturated(channel, [0.0; 3]), 0.005, "saturated wall reference");
        r.set_ui_lights(&[disc]).unwrap();
        let on = draw(&mut r, "front disc over saturated tinted wall");
        no_reflection(&on, "front-only disc");
        assert_eq!(on.hdr, off.hdr, "front disc modified raw transmission");
        close_rgb(rgb(&on, 50, 40), saturated(channel, disc_rgb), 0.006, "disc interior hue/exposure");
        // Center at (50.5,40.5) in the target, radius exactly 3 physical px.
        // One pixel inside is full, one outside is empty; a disk footprint
        // centered at the boundary has just under half coverage by curvature.
        close_rgb(rgb(&on, 52, 40), saturated(channel, disc_rgb), 0.006, "disc inner shoulder");
        let edge = rgb(&on, 53, 40);
        eprintln!("LENS front disc sigma={sigma} saturated_channel={channel} edge={edge:?}");
        close_rgb(edge, saturated(channel, disc_rgb.map(|c| 0.49 * c)), 0.018, "disc fractional coverage");
        assert_eq!(rgb(&on, 54, 40), rgb(&off, 54, 40), "disc spilled beyond its footprint");
    }

    // Exercise active glass AA/sharpen with an unsaturated, asymmetric
    // texture. A lamp-free draw gives the filtered backing at each pixel.
    assert!(r.update_media_background(1, 3, W, H, &media(|x, y| {
        [0, if 2 * x + y >= 113 { 146 } else { 30 }, 0, 255]
    })).unwrap());
    edit(&mut r, Control::BackgroundBlur, 0.0);
    edit(&mut r, Control::AaThreshold, 0.01);
    r.set_ui_lights(&[UiLight { power: 0.0, ..disc }]).unwrap();
    let aa_off = draw(&mut r, "filtered wall with powered-off disc");
    edit(&mut r, Control::AntiAlias, 0.0);
    edit(&mut r, Control::Sharpen, 0.0);
    let unfiltered = draw(&mut r, "unfiltered wall with powered-off disc");
    assert!(unfiltered.rgba != aa_off.rgba && unfiltered.hdr == aa_off.hdr,
        "display filters should affect the backing, with no change to raw optics");
    edit(&mut r, Control::AntiAlias, 1.0);
    edit(&mut r, Control::Sharpen, 6.0);
    r.set_ui_lights(&[disc]).unwrap();
    let aa_on = draw(&mut r, "disc over spatially filtered backing");
    // Green tops out below clipping even after adding the lamp. Full RGB
    // equals the glass-only output plus the analytic disc radiance.
    let expected_plus_disc = |f: &Frame, x, y| {
        let base = rgb(f, x, y);
        std::array::from_fn(|c| base[c] + disc_rgb[c])
    };
    close_rgb(rgb(&aa_on, 50, 40), expected_plus_disc(&aa_off, 50, 40), 0.009, "AA and sharpen leave core intact");
    disc.center[1] = 24.4;
    r.set_ui_lights(&[disc]).unwrap();
    let moved = draw(&mut r, "moved fractional-DPI disc");
    close_rgb(rgb(&moved, 50, 30), expected_plus_disc(&aa_off, 50, 30), 0.009, "disc followed logical pose");
    assert_eq!(rgb(&moved, 50, 40), rgb(&aa_off, 50, 40), "direct disc motion left a trail");

    // Grow the initial one-entry table. The newly added slot must appear in
    // both passes. Retain zero-power entries when testing retirement.
    assert!(r.update_media_background(1, 4, W, H, &media(|_, _| [65, 80, 98, 255])).unwrap());
    edit(&mut r, Control::BackgroundBlur, (5.0_f32 / 32.0).sqrt());
    edit(&mut r, Control::Opacity, 1.0);
    r.set_ui_lights(&[]).unwrap();
    let t_only = draw(&mut r, "coated wall with reflection disabled");
    no_reflection(&t_only, "strength zero");
    edit(&mut r, Control::ReflectionStrength, 0.15);
    let zero = draw(&mut r, "coated wall before growing lights");
    no_reflection_outside_rear_hits(&zero, W, H, "empty light table");
    assert!(zero.hdr[idx(63, 32)][0] > 0.02, "T+R check requires nonzero backing T");
    let capsule = UiLight { id: 2, center: [57.2, 32.4], viewport, color: [0.4, 0.9, 0.2],
        power: 0.5, shape: UiLightShape::Segment { end: [69.2, 32.4], stroke: 3.2 } };
    let cross = UiEmission { center: [80.4, 36.4], viewport, rotation: 0.0, scale: [1.0; 2], size: 24.0, power: 0.25 };
    r.set_ui_materials(UiMaterialSnapshot { glass: None, emission: Some(cross) }).unwrap();
    r.set_ui_lights(&[disc, capsule]).unwrap();
    let grown = draw(&mut r, "grown Disc/Capsule table and cross");
    check_additive_hdr(&grown, &t_only);
    let cap_r = grown.reflected[idx(63, 32)];
    assert!(cap_r[1] > 0.02, "new Capsule slot absent from raw R: {cap_r:?}");
    // At full coating opacity only R and the independently specified direct
    // source remain over the known tint. Reflection alone fails by >0.4.
    let expected = |emission: [f32; 3], reflection: [f32; 4]| {
        std::array::from_fn(|c| tint[c] + (emission[c] + 2.0 * reflection[c]).min(1.0))
    };
    close_rgb(rgb(&grown, 79, 40), expected(capsule.color, cap_r), 0.006, "grown Capsule slot in resolve");
    let cross_r = grown.reflected[idx(80, 36)];
    assert!(energy(cross_r) > 0.01, "cross absent from raw R");
    close_rgb(rgb(&grown, 100, 45), expected([0.5; 3], cross_r), 0.006, "cross core and reflection");
    edit(&mut r, Control::ReflectionStrength, 0.0);
    let shapes = draw(&mut r, "direct Capsule and cross footprints");
    close_rgb(rgb(&shapes, 70, 40), expected(capsule.color, [0.0; 4]), 0.006, "Capsule round end extends past segment");
    close_rgb(rgb(&shapes, 70, 37), tint, 0.005, "outside Capsule round end");
    close_rgb(rgb(&shapes, 106, 45), expected([0.5; 3], [0.0; 4]), 0.006, "cross horizontal arm");
    close_rgb(rgb(&shapes, 100, 51), expected([0.5; 3], [0.0; 4]), 0.006, "cross vertical arm");
    close_rgb(rgb(&shapes, 103, 48), tint, 0.005, "cross diagonal gap");

    // Preserve the same active lights and their order across two disjoint spans.
    // At fractional DPI the lit edges, empty spans and the independent Cross
    // must resolve to exactly the same pixels as the two-entry full scan.
    let mut padded: [UiLight; 12] = std::array::from_fn(|i| UiLight { id: 100 + i as u64, power: 0.0, ..disc });
    padded[3] = disc;
    padded[11] = capsule;
    r.set_ui_lights(&padded).unwrap();
    assert!(r.ui_light_spans.width > 0);
    assert!(draw(&mut r, "batched front cores").rgba == shapes.rgba);

    // Forced colors still bypasses optics on the same target; returning to
    // ordinary resolve must preserve the caller-registered layout and lights.
    let forced = probe.draw_with(&mut r, "forced colors with live emitters", DPI, true);
    assert!(forced.rgba.chunks_exact(4).all(|p| p == [0, 0, 0, 255]));
    assert!(draw(&mut r, "restored normal resolve").bytes == shapes.bytes);
    r.set_ui_lights(&[UiLight { power: 0.0, ..disc }, UiLight { power: 0.0, ..capsule }]).unwrap();
    r.set_ui_materials(UiMaterialSnapshot { glass: None, emission: Some(UiEmission { power: 0.0, ..cross }) }).unwrap();
    edit(&mut r, Control::ReflectionStrength, 0.15);
    let off = draw(&mut r, "all registered emitters powered off");
    assert!(off.bytes == zero.bytes, "powered-off entries left direct light or R");
    finish_hardware_fixture(&r, &errors);
}
