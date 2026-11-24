// Included by lens_seam_gpu_tests.rs; full-size, windowless production readback.
#[test]
#[ignore = "explicit headless readback on a hardware Vulkan GPU"]
fn wide_join_matches_measured_lip_and_filters_contact_source() {
    const W: u32 = 1714;
    const H: u32 = 1382;
    const EDGE: f32 = 0.054;
    let (adapter, mut r, errors) = lens_hardware_fixture(FORMAT);
    r.resize(W, H).unwrap();
    eprintln!("WIDE JOIN adapter={}", adapter.get_info().name);
    let surface = |x, y, width, height, corner_radius| GlassSurface {
        x, y, width, height, viewport_width: W as f32, viewport_height: H as f32, corner_radius,
    };
    let target = |r: &mut Renderer, id| edit(r, Control::Target,
        crate::appearance::UI_TARGETS.iter().position(|&(key, _)| key == id).unwrap() as f32);
    for (key, value) in [(Control::Glass, 1.0), (Control::EdgeWidth, EDGE),
        (Control::ReflectionStrength, 0.4), (Control::ReflectionRoughness, 0.05),
        (Control::Opacity, 0.0), (Control::BackgroundBlur, 0.4),
        (Control::AntiAlias, 0.0), (Control::Sharpen, 0.0), (Control::Exposure, 0.0)] {
        edit(&mut r, key, value);
    }
    target(&mut r, 3002);
    edit(&mut r, Control::BackgroundBlur, 1.0);
    edit(&mut r, Control::GlassBrightness, 1.4);
    r.set_composer_visible(true);
    let mut sequence = 0;
    let decoded = reference_rgba("PION_CONTACT_RGBA");
    let (mw, mh) = if decoded.is_some() { (2880, 2880) } else { (W, H) };
    let white = media_at(mw, mh, |_, _| [255; 4]);
    let stripes = media_at(mw, mh, |x, y| if ((x / 4) ^ (y / 6)) & 1 == 0 {
        [255, 48, 24, 255]
    } else { [24, 48, 255, 255] });
    let mut supply = |r: &mut Renderer, image: &[u8]| {
        sequence += 1;
        assert!(r.update_media_background(1, sequence, mw, mh, image).unwrap());
    };
    let draw_idx = |x, y| (y * W + x) as usize;
    let probe = Probe::new(&r);
    for (base, phase, image, name) in [(117, 1.0 / 3.0, decoded.as_deref().unwrap_or(&white), "wall"),
        (117, 0.25, white.as_slice(), "white 1/4"), (117, 0.75, &white, "white 3/4"),
        (416, 0.25, &stripes, "striped 1/4"), (416, 0.75, &stripes, "striped 3/4")] {
        let seam = base as f32 + phase;
        let rail = surface(0.0, 0.0, seam, H as f32, 0.0);
        let bar = surface(seam, 0.0, W as f32 - seam, 91.0, 0.0);
        let input = surface(seam + 24.0, 1256.0, W as f32 - seam - 48.0, 102.0, 51.0);
        let attachment = surface(seam + 48.0, 1278.5, 57.0, 57.0, 28.5);
        r.set_glass_panels(Some(rail), Some(bar)).unwrap();
        r.set_glass_surface(input).unwrap();
        r.set_ui_materials(UiMaterialSnapshot { glass: Some(attachment), emission: None }).unwrap();
        let tab = UiLight::topbar_tab(seam + 54.0, [0.0, 91.0], [W as f32, H as f32], 84.0).unwrap();
        r.set_ui_lights(&[tab]).unwrap();
        supply(&mut r, image);
        let clear = probe.draw(&mut r, name);
        let lip = 0.295 - EDGE.min(0.5 * seam / H as f32);
        for y in [0, 1, 12, 30, 45, 79, 89, 90] {
            let rail_px = clear.guide[draw_idx(base - 1, y)];
            let bar_px = clear.guide[draw_idx(base + 1, y)];
            let bar_reference = clear.guide[draw_idx(base + 28, y)];
            assert_eq!((rail_px[3], bar_px[3]), (3002.0, 3003.0), "{name} y={y}");
            assert!(rail_px[2] < 2.5 - lip);
            assert!((bar_px[2] - bar_reference[2]).abs() < 2e-6 && bar_px[0] == 0.0,
                "bar cut must continue its real top/bottom bevel at {name} y={y}: {bar_px:?} {bar_reference:?}");
            for x in base - 4..base + 5 {
                let i = draw_idx(x, y);
                assert!(clear.hdr[i][..3].iter().chain(&clear.reflected[i][..3]).all(|v| v.is_finite() && *v >= 0.0),
                    "invalid RGB at {x},{y}: HDR={:?} R={:?}", clear.hdr[i], clear.reflected[i]);
            }
        }
        assert_eq!(clear.guide[draw_idx(base, 45)][3], if phase < 0.5 { 3003.0 } else { 3002.0 });
        let gather = |frame: &Frame| {
            [30, 45, 90, 91, 1255, 1256, 1307, 1357, 1380].map(|y|
                [base - 2, base - 1, base, base + 1].map(|x| {
                    let i = draw_idx(x, y);
                    (frame.guide[i], frame.hdr[i][0] - frame.reflected[i][0], frame.reflected[i][..3].to_vec())
                }))
        };
        eprintln!("WIDE JOIN {name} seam={seam} [guide, T.r, R] {:?}", gather(&clear));
        let positive_contact = |open: &Frame, shut: &Frame, rows: std::ops::Range<u32>| {
            rows.flat_map(|y| (base - 2..=base).map(move |x| draw_idx(x, y))).map(|i|
                open.reflected[i][..3].iter().zip(shut.reflected[i]).map(|(a, b)| (a - b).max(0.0)).sum::<f32>()).sum::<f32>()
        };
        for id in [3000, 3003] {
            target(&mut r, id);
            edit(&mut r, Control::Opacity, 1.0);
        }
        let opaque = probe.draw(&mut r, "opaque in-bounds neighbors");
        let upper = positive_contact(&clear, &opaque, 25..65);
        let lower = positive_contact(&clear, &opaque, 1256..1358);
        eprintln!("WIDE JOIN {name} return above opaque upper={upper:.6} lower={lower:.6}");
        assert!(upper > 0.001 && lower > 0.001, "finite return at true rail lip: {name}");
        for id in [3000, 3003] {
            target(&mut r, id);
            edit(&mut r, Control::Opacity, 0.0);
            edit(&mut r, Control::BackgroundBlur, 0.0);
        }
        let sharp = probe.draw(&mut r, "transmitted contact without neighbor frost");
        if base == 416 {
            let delta = positive_contact(&clear, &sharp, 25..65) + positive_contact(&sharp, &clear, 25..65);
            let lower_delta = positive_contact(&clear, &sharp, 1256..1358) + positive_contact(&sharp, &clear, 1256..1358);
            eprintln!("WIDE JOIN {name} contact frost L1 upper={delta:.6} lower={lower_delta:.6}");
            assert!(delta > 0.001, "struck bar frost changes the visible returned stripes");
            // This wide lower ROI returns interface Fresnel rather than a
            // transmitted chord. It should retain its sharp source.
            assert!(lower_delta < 0.001, "interface Fresnel must bypass neighbor frost");
        }
        for id in [3000, 3003] {
            target(&mut r, id);
            edit(&mut r, Control::BackgroundBlur, 0.4);
        }
        if phase == 0.25 {
            r.set_ui_lights(&[]).unwrap();
            let unlit = probe.draw(&mut r, "same geometry and media without 9000");
            let lamp_peak = |rows: std::ops::Range<u32>| rows
                .flat_map(|y| (base + 6..base + 100).map(move |x| draw_idx(x, y)))
                .map(|i| (clear.reflected[i][0] - unlit.reflected[i][0]).max(0.0)).fold(0.0_f32, f32::max);
            let (far, near) = (lamp_peak(54..64), lamp_peak(64..77));
            eprintln!("WIDE JOIN {name} 9000 peak added R.r far={far:.6} near={near:.6}");
            assert!(far < 0.01 && near > 0.02, "9000 R must stay close to its core");
            assert_eq!(clear.guide, unlit.guide);
            r.set_ui_lights(&[tab]).unwrap();
            r.set_composer_visible(false);
            let disabled = probe.draw(&mut r, "composer disabled");
            r.set_glass_surface(GlassSurface { x: W as f32 + 24.0, ..input }).unwrap();
            r.set_composer_visible(true);
            let absent = probe.draw(&mut r, "composer beyond finite wall");
            for y in [1255, 1257, 1307, 1357] {
                for x in base - 2..=base {
                    let i = draw_idx(x, y);
                    assert_eq!(disabled.reflected[i], absent.reflected[i]);
                    assert_eq!(disabled.guide[i], absent.guide[i]);
                }
            }
            target(&mut r, 3003);
            edit(&mut r, Control::Glass, 0.0);
            let disabled_bar = probe.draw(&mut r, "registered but disabled bar");
            r.set_glass_panels(Some(rail), None).unwrap();
            let absent_bar = probe.draw(&mut r, "bar absent");
            for y in [0, 30, 45, 90, 1307, 1380] {
                for x in base - 3..=base + 1 {
                    let i = draw_idx(x, y);
                    assert_eq!(disabled_bar.guide[i], absent_bar.guide[i]);
                    assert_eq!(disabled_bar.reflected[i], absent_bar.reflected[i]);
                    if clear.guide[i][3] == 3002.0 { assert_eq!(clear.guide[i], absent_bar.guide[i]); }
                }
            }
            edit(&mut r, Control::Glass, 1.0);
            r.set_glass_panels(Some(GlassSurface { x: -12.0, ..rail }), Some(bar)).unwrap();
            let flight = probe.draw(&mut r, "rail in measured flight");
            assert_eq!(flight.guide[draw_idx(base - 2, 45)][3], 0.0);
            let front = flight.guide[draw_idx(base + 100, 45)];
            assert_eq!(front[3], 3003.0);
            assert!((front[2] - (2.5 - 0.295)).abs() < 1.0e-5);
        }
    }
    finish_hardware_fixture(&r, &errors);
}
