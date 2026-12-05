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

#[test]
#[ignore = "explicit headless readback on a hardware Vulkan GPU"]
fn front_menu_occludes_only_the_covered_part_of_a_back_light() {
    use super::{lens_hardware_fixture_with_options, RenderOptions};
    use crate::glass_surface::ChatGlassSurface;

    const TW: u32 = 160;
    const TH: u32 = 80;
    let (_, mut r, errors) = lens_hardware_fixture_with_options(FORMAT, RenderOptions {
        glass_reflections: false, ..RenderOptions::default()
    });
    let viewport = [W as f32, H as f32];
    let bounds = |x, y, width, height, corner_radius| GlassSurface { x, y, width, height,
        viewport_width: viewport[0], viewport_height: viewport[1], corner_radius };
    r.set_oneiron_ui(true).unwrap();
    r.set_glass_surface(bounds(20.0, 24.0, 94.0, 30.0, 6.0)).unwrap();
    for (c, v) in [(Control::Glass, 1.0), (Control::GlassBrightness, 1.0), (Control::Opacity, 0.0),
        (Control::BackgroundBlur, 0.0), (Control::Exposure, 0.0)] { edit(&mut r, c, v); }
    r.update_media_background(345, 1, W, H, &media(|_, _| [32, 32, 32, 255])).unwrap();
    let probe = Probe::with_target(&r, TW, TH);
    let draw = |r: &mut Renderer, label| probe.draw_with(r, label, 1.25, false);
    let rgb = |f: &Frame, x, y| linear_pixel(f, TW, x, y);
    let red = |off: &Frame, on: &Frame, x, y| rgb(on,x,y)[0] - rgb(off,x,y)[0];
    let card = ChatGlassSurface { surface: bounds(25.0, 22.0, 76.0, 34.0, 0.0),
        clip: [0.0, 0.0, viewport[0], viewport[1]] };
    let menu = ChatGlassSurface { surface: bounds(48.0, 16.0, 52.0, 35.0, 16.0),
        clip: [56.4, 0.0, 86.4, viewport[1]] };
    let light = UiLight { id: 1, center: [32.0, 32.4], viewport,
        color: [0.5, 0.2, 0.05], power: 1.0, shape: UiLightShape::Segment { end: [96.0, 32.4], stroke: 3.2 } };
    let corner = UiLight { id: 2, center: [57.2, 16.4], shape: UiLightShape::Disc { radius: 0.8 }, ..light };

    // No transcript source is admitted. The pane owns the fully covered
    // pixels; an independent clip cuts through the center of the target pixel.
    r.set_oneiron_layout_glass(&[], &[(menu, 0.62)], &[card]).unwrap();
    let menu_only = draw(&mut r, "menu without light");
    r.set_ui_lights(&[light, corner]).unwrap();
    let behind = draw(&mut r, "card light behind menu");
    assert_eq!(behind.guide[idx(65, 32)][3], 3101.0);
    assert_eq!(rgb(&behind, 80, 40), rgb(&menu_only, 80, 40));
    assert!((red(&menu_only, &behind, 69, 40) - 0.5).abs() < 0.009);
    assert!((red(&menu_only, &behind, 70, 40) - 0.25).abs() < 0.009);
    assert_eq!(rgb(&behind, 71, 40), rgb(&menu_only, 71, 40));
    assert!((red(&menu_only, &behind, 109, 40) - 0.5).abs() < 0.009);
    assert!((red(&menu_only, &behind, 71, 20) - 0.5).abs() < 0.009, "light outside the rounded silhouette");
    assert_eq!(behind.hdr, menu_only.hdr, "direct layer touched transmission");
    no_reflection(&behind, "transmission recipe");

    // A subpixel source wholly inside the pane must vanish even though the
    // light and pane each have only partial coverage of the same pixel.
    let tiny = UiLight { center: [56.6, 32.4], shape: UiLightShape::Disc { radius: 0.12 }, ..light };
    r.set_ui_lights(&[tiny]).unwrap();
    let hidden = draw(&mut r, "subpixel source inside half-covered pixel");
    assert_eq!(rgb(&hidden, 70, 40), rgb(&menu_only, 70, 40));

    // The menu covers the right half of this disk aperture. Use logical
    // coordinates for its center and radius at the 1.25x resolve target.
    let [x, y] = [56.4, 32.4];
    let a = 0.56418958_f32 / 1.25;
    // Slope magnitude .01, half-width .016 A. Inside the disk the lamp
    // stays within |y| < .027 A; the old closest row was .0282 A away.
    let thin = UiLight { center: [x-100.0*a, y-a], color: [1.0, 0.0, 0.0], power: 8.0,
        shape: UiLightShape::Segment { end: [x+100.0*a, y+a], stroke: 0.032*a }, ..light };
    // Outer ring touches the aperture near (0.707, 0.707) in units of A.
    // Both outer and inner circles cross the aperture in the small cap.
    let diag = (5.0-0.0002)*a*std::f32::consts::FRAC_1_SQRT_2;
    let ring = UiLight { center: [x+diag, y-diag], power: 10_000.0,
        shape: UiLightShape::Ring { radius: (4.0-0.00005)*a, stroke: 0.0001*a }, ..thin };
    let clear_ring = UiLight { center: [x-diag, y-diag], ..ring };
    // The left slant skims (0.707, -0.707) in world XY. Its AABB spans
    // the full aperture, but the cap is narrower than a regular Gauss band.
    let slant = std::f32::consts::SQRT_2*(1.0-0.00018);
    let tab = UiLight { center: [x+5.0*a, y], shape: UiLightShape::Trapezoid {
        top_width: 2.0*a*(2.0-slant), bottom_width: 2.0*a*(8.0-slant), height: 6.0*a,
    }, ..ring };

    r.set_oneiron_layout_glass(&[], &[], &[card]).unwrap();
    r.set_ui_lights(&[]).unwrap();
    let open_only = draw(&mut r, "open reference without source");
    for (label, source, visible) in [("thin sloped capsule", thin, 0.5), ("thin ring cap", ring, 0.0),
        ("ring cap outside menu", clear_ring, 1.0), ("slanting trapezoid cap", tab, 0.0)] {
        r.set_oneiron_layout_glass(&[], &[], &[card]).unwrap();
        r.set_ui_lights(&[source]).unwrap();
        let open = draw(&mut r, label);
        let whole = red(&open_only, &open, 70, 40);
        assert!(whole > 0.005 && whole < 0.8, "{label}: source must be measurable and unsaturated ({whole})");
        r.set_oneiron_layout_glass(&[], &[(menu, 0.62)], &[card]).unwrap();
        let clipped = draw(&mut r, label);
        let remaining = red(&menu_only, &clipped, 70, 40);
        if visible == 0.0 {
            // Each source and the pane cover a fraction of the pixel, yet
            // all of this source lies under the pane. Independent products leak.
            assert_eq!(remaining, 0.0, "{label}: leaked through foreground");
        } else {
            // Each subtraction decodes two independently rounded sRGB8 values.
            // Derive their linear error bounds before comparing a small cap.
            let quantization = |frame: &Frame| {
                let value = frame.rgba[(4 * (40 * TW + 70)) as usize] as f32;
                let center = rgb(frame, 70, 40)[0];
                [(value-0.5).max(0.0)/255.0, (value+0.5).min(255.0)/255.0].into_iter()
                    .map(|v| (pion_ui::color::srgb_to_linear(v)-center).abs()).fold(0.0, f32::max)
            };
            let error = quantization(&menu_only) + quantization(&clipped)
                + visible * (quantization(&open_only) + quantization(&open));
            assert!((remaining-whole*visible).abs() <= error + whole*0.01,
                "{label}: expected remaining fraction {visible}, got {remaining}/{whole}, RGB8 bound {error}");
        }
    }

    // The same explicit glass at Z=.45 is behind the ordinary .495 source
    // but in front of the Composer mount (at .395 in this fixture).
    r.set_oneiron_layout_glass(&[], &[(menu, 0.45)], &[card]).unwrap();
    let mounted = UiLight { shape: UiLightShape::ComposerCorner { end: [96.0, 32.4], stroke: 3.2, clip: None }, ..light };
    r.set_ui_lights(&[mounted]).unwrap();
    let mounted_behind = draw(&mut r, "mounted source behind shallower pane");
    r.set_ui_lights(&[]).unwrap();
    let shallow = draw(&mut r, "shallower pane without lights");
    assert_eq!(rgb(&mounted_behind, 80, 40), rgb(&shallow, 80, 40));
    r.set_ui_lights(&[light]).unwrap();
    let in_front = draw(&mut r, "ordinary source in front of shallower pane");
    assert!((red(&shallow, &in_front, 80, 40) - 0.5).abs() < 0.009);

    r.set_oneiron_layout_glass(&[], &[], &[card]).unwrap();
    let retired = draw(&mut r, "menu retired with card and light still present");
    assert!(rgb(&retired, 80, 40)[0] > 0.49);
    finish_hardware_fixture(&r, &errors);
}

#[test]
#[ignore = "explicit headless readback on a hardware Vulkan GPU"]
fn real_gpu_oneiron_session_cards_keep_clipped_octagonal_coverage() {
    use crate::glass_surface::ChatGlassSurface;

    let (_, mut r, errors) = lens_hardware_fixture(FORMAT);
    r.update_media_background(344, 1, W, H, &media(|_, _| [64, 64, 64, 255])).unwrap();
    let bounds = |x, y, width, height, corner_radius| GlassSurface { x, y, width, height,
        viewport_width: W as f32, viewport_height: H as f32, corner_radius };
    let live = |surface| ChatGlassSurface { surface, clip: [0.0, 0.0, W as f32, H as f32] };
    let card = ChatGlassSurface { clip: [0.0, 24.25, W as f32, H as f32],
        ..live(bounds(12.0, 22.0, 50.0, 30.0, 0.0)) };
    let ordinary = [live(bounds(34.0, 32.0, 12.0, 8.0, 2.0)), live(bounds(94.0, 6.0, 20.0, 11.0, 0.0))];
    let foreground = [(live(bounds(39.0, 35.0, 17.0, 9.0, 2.0)), 0.62)];
    r.set_glass_surface(bounds(76.0, 37.0, 40.0, 18.0, 4.0)).unwrap();
    edit(&mut r, Control::EdgeWidth, 0.030);
    let probe = Probe::new(&r);
    assert_eq!(r.set_oneiron_layout_glass(&ordinary, &foreground, &[card]), Ok(true));
    assert_eq!(r.set_oneiron_layout_glass(&ordinary, &foreground, &[card]), Ok(false));
    assert!(r.set_oneiron_layout_glass(&ordinary, &foreground, &[card; 64]).is_err());
    assert_eq!(r.set_oneiron_layout_glass(&ordinary, &foreground, &[card]), Ok(false));
    let base = probe.draw(&mut r, "chamfered and overlapping glass");
    r.set_oneiron_ui(true).unwrap();
    let oneiron = probe.draw(&mut r, "Oneiron with the original material resolve");
    for (x, y, owner) in [(12, 24, 0.0), (61, 24, 0.0), (12, 50, 0.0), (61, 50, 0.0),
        (12, 31, 3100.0), (61, 31, 3100.0), (36, 23, 0.0), (36, 24, 3100.0),
        (37, 35, 3101.0), (42, 37, 3103.0), (103, 11, 3102.0), (96, 46, 3000.0)] {
        assert_eq!(oneiron.guide[idx(x, y)][3], owner, "owner at {x},{y}");
    }
    let flat = oneiron.guide[idx(29, 41)];
    for (x, y, sx, sy) in [(15, 25, -1.0, 1.0), (58, 25, 1.0, 1.0),
        (15, 48, -1.0, -1.0), (58, 48, 1.0, -1.0)] {
        let g = oneiron.guide[idx(x, y)];
        assert_eq!(g[3], 3100.0);
        assert!(sx * g[0] > 0.1 && sy * g[1] > 0.1 && (g[0].abs() - g[1].abs()).abs() < 0.001,
            "diagonal bevel at {x},{y}: {g:?}");
        assert!(g[2] > flat[2]);
    }
    let side = oneiron.guide[idx(12, 31)];
    assert!(side[0] < -0.1 && side[1] == 0.0, "vertical bevel: {side:?}");
    assert!(oneiron.guide[idx(42, 37)][2] < oneiron.guide[idx(37, 35)][2]);
    assert_eq!(oneiron.hdr[idx(36, 24)][3], 0.0, "protected partial footprint at original trim");
    for i in [idx(15, 25), idx(61, 31), idx(36, 24), idx(42, 37), idx(103, 11), idx(36, 23), idx(120, 5)] {
        assert_eq!(oneiron.hdr[i], base.hdr[i]);
        assert_eq!(oneiron.reflected[i], base.reflected[i]);
        assert_eq!(oneiron.rgba[i*4..i*4+4], base.rgba[i*4..i*4+4]);
    }

    // With the card optically dark, raw T is exactly uncovered area times
    // the wall. (15,24) crosses both the diagonal and the original trim.
    edit(&mut r, Control::GlassBrightness, 0.0);
    edit(&mut r, Control::ReflectionStrength, 0.0);
    let coverage = probe.draw(&mut r, "clip and chamfer area");
    let wall = coverage.hdr[idx(36, 23)][0];
    assert!(wall > 0.01);
    for (x, y, uncovered) in [(36, 24, 0.25), (15, 24, 0.53125), (15, 49, 0.5)] {
        assert!((coverage.hdr[idx(x, y)][0] / wall - uncovered).abs() < 0.003,
            "uncovered area at {x},{y}");
        assert_eq!(coverage.hdr[idx(x, y)][3], 0.0, "protected fractional area at {x},{y}");
    }
    edit(&mut r, Control::Glass, 0.0);
    let hidden = probe.draw(&mut r, "F12 disabled all inherited glass");
    assert!(hidden.guide.iter().all(|g| *g == [0.0; 4]));
    assert!(hidden.rgba.chunks_exact(4).all(|rgba| rgba == [64, 64, 64, 255]));
    finish_hardware_fixture(&r, &errors);
}

#[test]
#[ignore = "explicit headless readback on a hardware Vulkan GPU"]
fn oneiron_composer_owns_covered_bubble_taps_even_at_partial_edges() {
    use crate::{appearance::SettingsSnapshot, glass_surface::ChatGlassSurface};

    let (_, mut r, errors) = lens_hardware_fixture(FORMAT);
    r.update_media_background(346, 1, W, H, &media(|_, _| [0, 0, 0, 255])).unwrap();
    r.set_glass_panels(None, None).unwrap();
    r.set_ui_materials(UiMaterialSnapshot::default()).unwrap();
    r.set_oneiron_ui(true).unwrap();
    let bounds = |x, y, width, height, corner_radius| GlassSurface { x, y, width, height,
        viewport_width: W as f32, viewport_height: H as f32, corner_radius };
    let patch = |surface| ChatGlassSurface { surface, clip: [0.0, 0.0, W as f32, H as f32] };
    r.set_glass_surface(bounds(32.0, 32.25, 64.0, 24.0, 8.0)).unwrap();
    let bubble = patch(bounds(24.0, 16.0, 80.0, 36.0, 0.0));
    let menu = patch(bounds(52.0, 32.75, 24.0, 12.0, 0.0));
    // Resolve owns all of the visible color: red is composer, green is
    // transient glass, black is air. This catches a center ID washing its
    // coating across an entire mixed footprint even if raw T is correct.
    let edits = |r, g| [(Control::Glass, 1.0), (Control::Opacity, 1.0), (Control::GlassRed, r),
        (Control::GlassGreen, g), (Control::GlassBlue, 0.0), (Control::ReflectionStrength, 0.0)]
        .map(|(c, v)| PanelEdit::scalar(c, v)).to_vec();
    r.restore_settings(&SettingsSnapshot { globals: edits(0.0, 1.0), instances: vec![(3000, edits(1.0, 0.0))] }).unwrap();
    edit(&mut r, Control::Sharpen, 0.0);
    edit(&mut r, Control::AaStrength, 1.0);
    let probe = Probe::new(&r);
    let srgb = |linear: f32| (255.0 * pion_ui::color::linear_to_srgb(linear)).round() as u8;
    let check = |f: &Frame, x, y, owner, [composer, transient]: [f32; 2]| {
        let i = idx(x, y);
        assert_eq!(f.guide[i][3], owner, "center owner at {x},{y}");
        if composer > 0.0 && composer < 1.0 {
            assert!((-4.0 - f.hdr[i][3] - composer).abs() < 0.003, "composer coverage at {x},{y}");
            assert!((f.reflected[i][3] - transient).abs() < 0.003, "transient coverage at {x},{y}");
        }
        let pixel = &f.rgba[i*4..i*4+4];
        let expected = [srgb(0.08 * composer), srgb(0.08 * transient), 0, 255];
        assert!(pixel.iter().zip(expected).all(|(&v, e)| v.abs_diff(e) <= 1), "{x},{y}: {pixel:?} vs {expected:?}");
    };
    for enabled in [0.0, 1.0] {
        edit(&mut r, Control::AntiAlias, enabled);
        r.set_oneiron_layout_glass(&[bubble], &[], &[]).unwrap();
        let ordinary = probe.draw(&mut r, "transcript bubble crossing the composer edge");
        check(&ordinary, 64, 42, 3000.0, [1.0, 0.0]);
        check(&ordinary, 64, 32, 3000.0, [0.75, 0.25]);
        // Center is in the bubble; the lower-right triangle belongs to 3000.
        check(&ordinary, 35, 36, 3100.0, [0.28125, 0.71875]);

        let overlapping_only = ChatGlassSurface { clip: [0.0, 32.25, W as f32, H as f32], ..bubble };
        r.set_oneiron_layout_glass(&[overlapping_only], &[], &[]).unwrap();
        let clipped = probe.draw(&mut r, "bubble clipped to the covered part of a straight edge");
        check(&clipped, 64, 32, 3000.0, [0.75, 0.0]);

        r.set_oneiron_layout_glass(&[bubble], &[(menu, 0.62)], &[]).unwrap();
        let foreground = probe.draw(&mut r, "foreground menu over both composer and bubble");
        check(&foreground, 64, 32, 3000.0, [0.5, 0.5]);
        check(&foreground, 64, 37, 3101.0, [0.0, 1.0]);
    }
    finish_hardware_fixture(&r, &errors);
}

#[test]
#[ignore = "explicit headless readback on a hardware Vulkan GPU"]
fn four_finite_corner_lamps_reflect_on_the_session_card() {
    use crate::glass_surface::{ChatGlassSurface, session_card_cut};

    let (_, mut r, errors) = lens_hardware_fixture(FORMAT);
    r.set_composer_visible(false);
    r.update_media_background(345, 1, W, H, &media(|_, _| [0, 0, 0, 255])).unwrap();
    let viewport = [W as f32, H as f32];
    let (l, t, right, b) = (12.0, 22.0, 62.0, 52.0);
    let cut = session_card_cut(right - l, b - t);
    let clip = [0.0, 0.0, viewport[0], viewport[1]];
    let card = ChatGlassSurface { surface: GlassSurface { x: l, y: t, width: right - l, height: b - t,
        viewport_width: viewport[0], viewport_height: viewport[1], corner_radius: cut }, clip };
    r.set_oneiron_layout_glass(&[], &[], &[card]).unwrap();
    let lamps = [([l, t + cut], [l + cut, t]), ([right - cut, t], [right, t + cut]),
        ([right, b - cut], [right - cut, b]), ([l + cut, b], [l, b - cut])]
        .map(|(center, end)| UiLight { id: 0, center, viewport, color: [1.0, 0.23, 0.025], power: 1.65,
            shape: UiLightShape::Segment { end, stroke: 1.8 } });
    let lamps: Vec<_> = lamps.into_iter().enumerate().map(|(i, lamp)| {
        UiLight { id: 12_100 + i as u64, ..lamp }.clipped_to(clip).unwrap()
    }).collect();
    r.set_ui_lights(&lamps).unwrap();
    edit(&mut r, Control::EdgeWidth, 0.030);
    edit(&mut r, Control::ReflectionRoughness, 0.35);
    edit(&mut r, Control::ReflectionStrength, 0.0);
    let probe = Probe::new(&r);
    let cores = probe.draw(&mut r, "orange corner cores without reflection");
    no_reflection(&cores, "corner cores are independent of R");
    edit(&mut r, Control::ReflectionStrength, 0.4);
    let lit = probe.draw(&mut r, "four finite orange lamps on the local bevels");
    for (x, y) in [(16, 25), (57, 25), (57, 48), (16, 48)] {
        let i = idx(x, y);
        assert_eq!(lit.guide[i][3], 3100.0);
        assert!(lit.guide[i][0].abs() > 0.005 && lit.guide[i][1].abs() > 0.005, "diagonal bevel at {x},{y}");
        let [red, green, blue, _] = lit.reflected[i];
        assert!(red > 0.001 && red > green && green > blue, "corner lamp R at {x},{y}: {:?}", lit.reflected[i]);
        assert_eq!(cores.rgba[i * 4], 0, "witness lies outside the direct core");
    }
    // Keep the lamp table unchanged and scroll past the original top facets.
    // The glass's independent clip bounds the receiving area.
    let trimmed = ChatGlassSurface { clip: [0.0, 26.0, viewport[0], viewport[1]], ..card };
    r.set_oneiron_layout_glass(&[], &[], &[trimmed]).unwrap();
    let clipped = probe.draw(&mut r, "trimmed card with unchanged corner lights");
    for (x, y) in [(16, 25), (57, 25)] {
        assert_eq!(clipped.guide[idx(x, y)][3], 0.0);
        assert_eq!(energy(clipped.reflected[idx(x, y)]), 0.0);
    }
    for (x, y) in [(16, 48), (57, 48)] {
        assert_eq!(clipped.reflected[idx(x, y)], lit.reflected[idx(x, y)]);
    }
    finish_hardware_fixture(&r, &errors);
}

#[test]
#[ignore = "explicit headless readback on a hardware Vulkan GPU"]
fn light_only_regions_match_full_optics() {
    use crate::{appearance::UI_TARGETS, glass_surface::ChatGlassSurface};

    // Meet the production damage size gate. Each raster pixel spans 6.25
    // logical pixels; the draw scale is for the panel, not this mapping.
    const RW: u32 = 256;
    const RH: u32 = 128;
    const VIEWPORT: [f32; 2] = [1600.0, 800.0];
    let (adapter, mut r, errors) = lens_hardware_fixture(FORMAT);
    eprintln!("LENS lamp damage: {:?}", adapter.get_info());
    if let Err(error) = r.resize(RW, RH) {
        finish_hardware_fixture(&r, &errors);
        panic!("lamp damage fixture resize: {error}");
    }
    assert_eq!(r.frame.size, (RW, RH));
    let probe = Probe::new(&r);
    r.set_glass_surface(GlassSurface {
        x: 37.5, y: 212.5, width: 1512.5, height: 537.5,
        viewport_width: VIEWPORT[0], viewport_height: VIEWPORT[1], corner_radius: 37.5,
    }).unwrap();
    assert_eq!(r.set_chat_glass(&[ChatGlassSurface {
        surface: GlassSurface { x: 412.5, y: 87.5, width: 200.0, height: 112.5,
            viewport_width: VIEWPORT[0], viewport_height: VIEWPORT[1], corner_radius: 18.75 },
        clip: [425.0, 87.5, 612.5, 200.0],
    }]), Ok(true));
    for (control, value) in [
        (Control::Glass, 1.0), (Control::EdgeWidth, 0.025), (Control::Opacity, 0.25),
        // A nonzero GGX tail is required to consume the shared source, not just build it.
        (Control::ReflectionStrength, 0.20), (Control::ReflectionRoughness, 0.32),
        (Control::BackgroundBlur, (5.0_f32 / 32.0).sqrt()), (Control::Exposure, 0.0),
    ] { edit(&mut r, control, value); }
    let backing = |blue| media(|x, y| [48 + (x % 16) as u8, 58 + (y % 19) as u8, blue, 255]);
    assert_eq!(r.update_media_background(1, 1, W, H, &backing(76)), Ok(true));
    // A powered legacy Cross forces full optics, so leave it disabled here.
    let ring = UiLight {
        id: 400, center: [131.25, 268.75], viewport: VIEWPORT,
        color: [0.8, 0.1, 0.15], power: 0.75,
        shape: UiLightShape::Ring { radius: 50.0, stroke: 28.0 },
    };
    let capsule = UiLight {
        id: 200, center: [193.75, 343.75], color: [0.1, 0.8, 0.2], power: 0.75,
        shape: UiLightShape::ClippedGradedSegment {
            end: [268.75, 343.75], stroke: 32.0, end_ratio: 0.25,
            clip: [187.5, 331.25, 250.0, 368.75],
        }, ..ring
    };
    let fixed = UiLight { id: 101, center: [1168.75, 506.25], color: [0.1, 0.25, 0.75], ..ring };
    let moved = UiLight { center: [531.25, 156.25], ..ring };
    let off = UiLight { power: 0.0, ..capsule };
    // Keep the same first three slots and stable, valid zero-power padding.
    // Production optics enables the workgroup mask for 9..=128 entries.
    let set_padded = |r: &mut Renderer, sources: [UiLight; 3]| {
        let lights: [UiLight; 11] = std::array::from_fn(|i| {
            if i < sources.len() { sources[i] }
            else { UiLight { id: 10_000 + i as u64, ..off } }
        });
        assert_eq!(r.set_ui_lights(&lights), Ok(true));
    };
    let pixel = |x: u32, y: u32| (y * RW + x) as usize;
    let (old_ring, old_capsule, new_ring) = (pixel(12, 42), pixel(31, 54), pixel(77, 24));
    let (unpresented, fixed_ring, far) = (pixel(194, 24), pixel(179, 80), pixel(120, 112));
    let draw = |r: &mut Renderer, label| probe.draw(r, label);
    let assert_partial = |r: &Renderer, label: &str| {
        assert_eq!(r.last_optical_passes, [false, false, true]);
        let rects = r.last_lamp_damage.unwrap_or_else(|| panic!("{label}: expected lamp damage"));
        // The tile at (120,112) is inside the composer but clear of chat
        // and all three packed lamp rectangles (changed and stationary).
        let (x, y) = (15, 14);
        assert!(rects.into_iter().all(|[lo, hi]| !(lo & 65535 <= x && x < hi & 65535
            && lo >> 16 <= y && y < hi >> 16)), "{label}: no retained witness tile: {rects:?}");
        rects[0][0]
    };
    let draw_full = |r: &mut Renderer, label| {
        r.frame.lens_valid = false;
        let full = draw(r, label);
        assert_eq!(r.last_optical_passes, [false, false, true]);
        assert_eq!(r.last_lamp_damage, None, "{label}");
        full
    };
    let compare_bytes = |got: &Frame, full: &Frame, label: &str| {
        assert_eq!(got.bytes.len(), (RW * RH) as usize * 52);
        assert_eq!(full.bytes.len(), got.bytes.len());
        // Probe bytes are tightly packed RGBA followed by raw guide, HDR, R
        // (16 bytes per texel each). Compare bits, including signed zero.
        let mut start = 0;
        for (plane, stride) in [("RGBA", 4), ("guide", 16), ("HDR", 16), ("reflection", 16)] {
            let end = start + (RW * RH) as usize * stride;
            if let Some(byte) = got.bytes[start..end].iter().zip(&full.bytes[start..end]).position(|(a, b)| a != b) {
                let i = byte / stride;
                panic!("{label}: {plane} differs from full at ({}, {}), byte {}: {} vs {}",
                    i % RW as usize, i / RW as usize, byte % stride, got.bytes[start + byte], full.bytes[start + byte]);
            }
            start = end;
        }
    };

    let compare_full = |r: &mut Renderer, got: &Frame, label: &str| {
        compare_bytes(got, &draw_full(r, "forced full optics with identical inputs"), label);
    };

    set_padded(&mut r, [UiLight { power: 0.0, ..ring }, off, fixed]);
    let stable = draw(&mut r, "first frame with backing, chat and distant ring");
    assert_eq!(r.last_lamp_damage, None, "first frame");
    assert_eq!(stable.guide[old_ring][3], 3000.0);
    assert_eq!(stable.guide[new_ring][3], 3100.0, "moved ring lands on chat glass");
    assert!(energy(stable.hdr[far]) > 0.01);
    let sources = [ring, capsule, fixed];
    set_padded(&mut r, sources);
    let accepted = draw(&mut r, "accepted ring and clipped graded capsule");
    assert_partial(&r, "power on");
    assert!(accepted.reflected[old_ring][0] > 0.0);
    let [red, green, _, _] = accepted.reflected[old_capsule];
    let [base_red, base_green, _, _] = stable.reflected[old_capsule];
    assert!(green > 0.0 && green - base_green > (red - base_red).max(0.0),
        "expected green graded reflection near the start: {green} vs {base_green}");
    assert!(accepted.rgba[4 * old_ring] > stable.rgba[4 * old_ring]);
    assert!(accepted.rgba[4 * old_capsule + 1] > stable.rgba[4 * old_capsule + 1]);

    // Strip only padding to force a three-entry scan and in-place source
    // construction in the same shader. Check the effective source bits too,
    // including clip, shape and profile, then re-accept the padded table.
    let records = r.accepted_optical_lights.as_deref().unwrap();
    assert_eq!(records.len(), 11);
    let cached_sources = records[..sources.len()].to_vec();
    assert_eq!(r.set_ui_lights(&sources), Ok(true));
    let fallback = draw_full(&mut r, "three-source in-place fallback");
    let records = r.accepted_optical_lights.as_deref().unwrap();
    assert_eq!(records.len(), 3);
    for ((cached_id, cached), (id, light)) in cached_sources.iter().zip(records) {
        assert_eq!(cached_id, id);
        assert_eq!(bytemuck::bytes_of(cached), bytemuck::bytes_of(light));
    }
    compare_bytes(&accepted, &fallback, "shared graded source vs in-place fallback");
    set_padded(&mut r, sources);
    compare_bytes(&accepted, &draw_full(&mut r, "restored eleven-entry cache"), "restored shared source");
    eprintln!("LENS graded source: 11-entry cache == 3-entry fallback ({} bytes), start green={green}", accepted.bytes.len());

    // Overwrite a requested pose before rendering. The final update must
    // erase the last accepted pose, not treat this distant pose as history.
    let pending = UiLight { center: [1268.75, 156.25], ..ring };
    set_padded(&mut r, [pending, capsule, fixed]);
    set_padded(&mut r, [moved, off, fixed]);
    let updated = draw(&mut r, "coalesced ring move and capsule retirement");
    assert_partial(&r, "coalesced move and retirement");
    for i in [old_ring, old_capsule, unpresented, fixed_ring, far] {
        assert_eq!(updated.reflected[i], stable.reflected[i], "unexpected reflection at {i}");
        assert_eq!(updated.rgba[4*i..4*i+4], stable.rgba[4*i..4*i+4], "unexpected display at {i}");
    }
    assert!(updated.rgba[4 * new_ring] > accepted.rgba[4 * new_ring]);
    assert!(updated.reflected[new_ring][0] > accepted.reflected[new_ring][0]);
    compare_full(&mut r, &updated, "coalesced move and retirement");

    // Change the distant ring via its stable instance ID, without another
    // layout setter. This lamp's dirty region has a nonzero X and Y origin.
    let target = UI_TARGETS.iter().position(|&(id, _)| id == fixed.id).unwrap();
    edit(&mut r, Control::Target, target as f32);
    edit(&mut r, Control::UiBrightness, 0.25);
    let dim = draw(&mut r, "same-ID effective ring dimmed");
    let origin = assert_partial(&r, "instance gain");
    assert!(origin & 65535 > 0 && origin >> 16 > 0, "expected an offset dirty rectangle");
    assert!(dim.rgba[4 * fixed_ring + 2] < updated.rgba[4 * fixed_ring + 2]);
    assert!(dim.reflected[fixed_ring][2] < updated.reflected[fixed_ring][2]);
    compare_full(&mut r, &dim, "same-ID gain change");

    // Media replacement and a light update in one frame still require full
    // optics: retained texels far outside the changed lamp must also update.
    edit(&mut r, Control::UiBrightness, 0.5);
    assert_eq!(r.update_media_background(1, 2, W, H, &backing(155)), Ok(true));
    let media_changed = draw(&mut r, "new media revision and ring gain");
    assert_eq!(r.last_optical_passes, [false, true, true]);
    assert_eq!(r.last_lamp_damage, None, "new media and lamp gain");
    assert!(media_changed.hdr[far][2] > dim.hdr[far][2]);
    assert!(media_changed.rgba[4 * far + 2] > dim.rgba[4 * far + 2]);
    compare_full(&mut r, &media_changed, "media and light update");
    finish_hardware_fixture(&r, &errors);
    eprintln!("LENS lamp damage: GPU completion confirmed");
}
