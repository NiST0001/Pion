// Included by lens_preview_gpu_tests.rs; inspect actual native sRGB resolve pixels.

const CONTOUR_BARS: [(std::ops::Range<u32>, u8); 6] = [
    (3..9, 128), (10..15, 164), (17..24, 143), (27..33, 156), (48..54, 136), (55..61, 152),
];

fn contour_media(x: u32, y: u32) -> [u8; 4] {
    if x < 62 {
        // An unrelated, dark transmission pattern. No red under the bevel.
        return [0, 22 + 6 * ((x / 5 + y / 7) % 3) as u8, 13, 255];
    }
    let red = if x < 76 { 0 } else {
        CONTOUR_BARS.iter().find(|(ys, _)| ys.contains(&y)).map_or(0, |(_, red)| {
            red - 9 * ((x / 11) % 3) as u8
        })
    };
    // Constant reference channels through the support actually reflected by x=63.
    // Green and blue provide independent DC and chromaticity checks.
    [red, 80, 110, 255]
}

fn contour_curvature(profile: &[f32]) -> f32 {
    profile.windows(3).map(|p| (p[0] - 2.0 * p[1] + p[2]).abs()).sum()
}

#[test]
#[ignore = "explicit headless readback on a hardware Vulkan GPU"]
fn softly_blended_rear_bevel_contour() {
    let (_, mut r, errors) = lens_hardware_fixture(FORMAT);
    let probe = Probe::new(&r);
    rear_controls(&mut r, 0.012); // 0.768 px authored bevel; rear-going portion thinner still.
    const EDGE: u32 = 63;
    const STRENGTH: f32 = 2.0;
    const ROWS: std::ops::Range<u32> = 2..62;
    const GAPS: [(std::ops::Range<u32>, u32, u32); 3] = [
        (9..10, 6, 12), (15..17, 12, 20), (24..27, 20, 30),
    ];
    r.set_glass_surface(GlassSurface {
        // Top, bottom and left edges are offscreen; the right bevel's center
        // lies inside its rear-going footprint at x=63.5 in target coordinates.
        x: -20.0, y: -10.0, width: 83.57, height: 84.0, corner_radius: 0.0,
        viewport_width: W as f32, viewport_height: H as f32,
    }).unwrap();
    edit(&mut r, Control::GlassBrightness, 1.0);
    edit(&mut r, Control::ReflectionRoughness, 0.1); // Keep the user's normal roughness, not the mirror control.
    edit(&mut r, Control::AaStrength, 0.75);
    edit(&mut r, Control::AaThreshold, 0.01);
    edit(&mut r, Control::AaRadius, 1.0);
    r.set_ui_lights(&[UiLight {
        id: 101, center: [68.5, 41.5], viewport: [W as f32, H as f32],
        color: [0.0, 0.0, 1.0], power: 0.4, shape: UiLightShape::Disc { radius: 1.6 },
    }]).unwrap();
    assert!(r.update_media_background(1, 1, W, H, &media(contour_media)).unwrap());

    // Reuse the independent sharp, finite rear-ray integral. A treatment
    // upstream of resolve could already soften `Frame::reflected`; the
    // reference must remain unsmoothed. Red isolates media R from the lamp.
    let g = rear_geometry(&r, W, H)[0];
    let scene = (0..W * H).map(|i| contour_media(i % W, i / W))
        .map(|rgba| std::array::from_fn(|c| f64::from(pion_ui::color::srgb_to_linear(rgba[c] as f32 / 255.0))))
        .collect::<Vec<_>>();
    let sharp = ROWS.map(|y| STRENGTH * fine_rear_pixel(g, EDGE, y, 0, 8, 1024, &scene)[0] as f32)
        .collect::<Vec<_>>();
    let at = |y: u32| (y - ROWS.start) as usize;
    let sharp_sum: f32 = sharp.iter().sum();
    let sharp_hf = contour_curvature(&sharp);
    let peak = sharp.iter().copied().fold(0.0, f32::max);
    assert!(sharp_sum > 0.3 && peak > 0.02 && sharp_hf > 0.25, "weak sharp control");

    for (ys, _, _) in GAPS {
        assert!(ys.clone().all(|y| contour_media(95, y)[0] == 0));
    }
    // Sharp pixel footprints may pick up bilinear light from nearby
    // shoulders; the middle of the 3 px gap is black even in the integral.
    assert!(sharp[at(25)] < 0.0001);

    let mut results = Vec::new();
    for (label, aa, opacity) in [("uncoated/AA off", 0.0, 0.0), ("coated/AA on", 1.0, 0.8)] {
        edit(&mut r, Control::AntiAlias, aa);
        edit(&mut r, Control::Opacity, opacity);
        edit(&mut r, Control::ReflectionStrength, 0.0);
        let off = probe.draw(&mut r, label);
        edit(&mut r, Control::ReflectionStrength, STRENGTH);
        let on = probe.draw(&mut r, label);
        let red = |f, x, y| linear_pixel(f, W, x, y)[0];
        let front = |f, x, y| linear_pixel(f, W, x, y)[2];
        let profile = ROWS.map(|y| red(&on, EDGE, y) - red(&off, EDGE, y)).collect::<Vec<_>>();
        let sum: f32 = profile.iter().sum();
        let dark = (39..44).map(|y| profile[at(y)].abs()).fold(0.0, f32::max);
        let gain = GAPS.map(|(ys, _, _)| ys.map(|y| profile[at(y)]).fold(f32::INFINITY, f32::min));
        let contrast = 0.5 * (profile[at(20)] + profile[at(30)]) - profile[at(25)];
        let hf = contour_curvature(&profile);
        let expected = fine_rear_pixel(g, EDGE, 20, 0, 8, 1024, &scene);
        let mut max_dc_error: f32 = 0.0;
        let mut max_chroma_error: f32 = 0.0;
        for y in 10..27 {
            let i = idx(EDGE, y);
            let dc = [1, 2].map(|c| on.reflected[i][c] - off.reflected[i][c]);
            let target = [1, 2].map(|c| STRENGTH * expected[c] as f32);
            assert!(target[0] > 0.02 && target[1] > 0.03);
            for k in 0..2 { max_dc_error = max_dc_error.max((dc[k] / target[k] - 1.0).abs()); }
            max_chroma_error = max_chroma_error.max((dc[0] / dc[1] / (target[0] / target[1]) - 1.0).abs());
        }
        eprintln!("CONTOUR {label}: energy={sum:.5}/{sharp_sum:.5}, HF={hf:.5}/{sharp_hf:.5}, gap minima={gain:.5?}, medium Δ={contrast:.5}, dark={dark:.5}, max DC/chroma err={max_dc_error:.5}/{max_chroma_error:.5}");
        assert!(max_dc_error < 0.02 && max_chroma_error < 0.01,
            "{label}: DC error {max_dc_error:.5}, chromaticity error {max_chroma_error:.5}");

        // Red is zero or a constant coat backing in the off frame. The
        // independently patterned T path does not contribute to red gaps.
        let backing = code(&off, EDGE, 41);
        assert!(if aa == 0.0 { backing <= 2 } else { (40..=75).contains(&backing) },
            "{label}: unexpected red backing: {backing}");
        for y in ROWS {
            assert!(close_code(code(&off, EDGE, y), backing), "{label}: red leak from T at y={y}");
            // Even the immediate exterior and flat neighbors must not pick
            // up reflection-dependent AA. The foreground lamp is blue only.
            assert_eq!(code(&on, EDGE + 1, y), code(&off, EDGE + 1, y), "cross-edge red AA at y={y}");
            for x in (0..W).filter(|&x| x != EDGE) {
                let i = 4 * idx(x, y);
                assert!((0..3).all(|c| on.rgba[i + c].abs_diff(off.rgba[i + c]) <= 1),
                    "{label}: resolve halo or altered source/flat at ({x},{y})");
            }
            assert!(close_code(code(&on, 95, y), contour_media(95, y)[0]),
                "{label}: source bars or black gaps changed at y={y}");
        }
        let blue_backing = pion_ui::color::srgb_to_linear(110.0 / 255.0);
        assert!(front(&on, 68, 41) > blue_backing + 0.37 &&
            (front(&on, 71, 41) - blue_backing).abs() < 0.01,
            "{label}: direct disc core lost or broadened");
        results.push((label, profile, sum, dark, hf, contrast));
    }
    finish_hardware_fixture(&r, &errors);

    for (label, profile, sum, dark, hf, contrast) in results {
        assert!((0.92..=1.08).contains(&(sum / sharp_sum)), "{label}: changed integrated linear contour energy");
        assert!(dark < 0.04 * peak, "{label}: long black interval filled: {dark}");
        for (gap, before, after) in GAPS {
            let shoulder = sharp[at(before)].min(sharp[at(after)]);
            let fraction = if gap.len() <= 2 { 0.43 } else { 0.27 };
            for y in gap {
                let i = at(y);
                assert!(profile[i] > (fraction * shoulder).max(sharp[i] + 0.004),
                    "{label}: break at {y}: {} (sharp {}, shoulder {shoulder})", profile[i], sharp[i]);
            }
        }
        // The intermediate band needs both a low and supported neighboring highs.
        // Too little HF erases the folds; too much retraces the sharp control.
        assert!((0.20..0.40).contains(&(hf / sharp_hf)), "{label}: contour curvature {hf}/{sharp_hf}");
        assert!(contrast > 0.036, "{label}: medium bright/dark contrast {contrast}");
        // Follow the isolated bar's falling shoulder into the long black run,
        // then its neighbor's rising shoulder; tolerate sRGB rounding only.
        for (range, direction) in [(30..41, -1.0), (41..50, 1.0)] {
            for y in range {
                let delta = profile[at(y + 1)] - profile[at(y)];
                assert!(direction * delta >= -0.0025, "{label}: detached peak near y={y}: {delta}");
            }
        }
    }
}

