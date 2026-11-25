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
    assert_eq!(r.accepted_optical_lights.len(), 11);
    let cached_sources = r.accepted_optical_lights[..sources.len()].to_vec();
    assert_eq!(r.set_ui_lights(&sources), Ok(true));
    let fallback = draw_full(&mut r, "three-source in-place fallback");
    assert_eq!(r.accepted_optical_lights.len(), 3);
    for ((cached_id, cached), (id, light)) in cached_sources.iter().zip(&r.accepted_optical_lights) {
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
