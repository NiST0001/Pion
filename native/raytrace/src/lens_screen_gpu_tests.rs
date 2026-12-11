// Small opt-in screen-glass integration matrix. Mount as a CHILD module of
// renderer::tests::lens_preview to reuse its private Probe/readback owners:
// `mod screen_glass { include!("lens_screen_gpu_tests.rs"); }`
// This file deliberately leaves the physical reference matrix untouched.
use super::{edit, lane, media_at, readback, Frame, Probe, FORMAT};
use crate::{
    glass_surface::GlassSurface,
    panel::{Control, PanelDraw, PanelEdit},
    renderer::{RenderOptions, Renderer, tests::{finish_hardware_fixture, lens_hardware_fixture_with_options}},
    ui_material::{UiLight, UiLightShape},
};

const WIDTH: u32 = 97;
const HEIGHT: u32 = 65;
const VIEWPORT: [f32; 2] = [WIDTH as f32, HEIGHT as f32];
fn at(x: u32, y: u32) -> usize { (y * WIDTH + x) as usize }
fn slab(x: f32, y: f32, width: f32, height: f32) -> GlassSurface {
    GlassSurface { x, y, width, height, corner_radius: 6.,
        viewport_width: VIEWPORT[0], viewport_height: VIEWPORT[1] }
}
fn setup(r: &mut Renderer) {
    r.resize(WIDTH, HEIGHT).unwrap();
    r.set_oneiron_ui(true).unwrap();
    r.set_glass_panels(None, None).unwrap();
    r.set_glass_surface(slab(12., 19., 73., 39.)).unwrap();
    r.set_ui_lights(&[]).unwrap();
    for (control, value) in [
        (Control::Glass, 1.), (Control::GlassBrightness, 1.),
        (Control::Opacity, 0.), (Control::ReflectionStrength, 0.),
        (Control::BackgroundBlur, 0.), (Control::GlassDispersion, 0.),
        (Control::AntiAlias, 0.), (Control::Sharpen, 0.), (Control::Exposure, 0.),
        (Control::EdgeWidth, 0.07),
    ] { edit(r, control, value); }
}
fn finite(frame: &Frame) {
    assert_eq!(frame.rgba.len(), (WIDTH * HEIGHT * 4) as usize);
    for values in [&frame.hdr, &frame.reflected, &frame.guide] {
        assert_eq!(values.len(), (WIDTH * HEIGHT) as usize);
        assert!(values.iter().flatten().all(|v| v.is_finite()));
    }
}

#[test]
#[ignore = "explicit headless screen-glass readback on a hardware Vulkan GPU"]
fn screen_topbar_upward_emission_cuts_receivers_below_without_changing_direct_geometry() {
    let (_, mut r, errors) = lens_hardware_fixture_with_options(FORMAT,
        RenderOptions { glass_reflections: true, ui_lights: true, ..Default::default() });
    setup(&mut r);
    r.update_media_background(1, 1, WIDTH, HEIGHT,
        &media_at(WIDTH, HEIGHT, |_, _| [0, 0, 0, 255])).unwrap();
    edit(&mut r, Control::ReflectionStrength, 4.);
    edit(&mut r, Control::ReflectionRoughness, 0.35);
    let probe = Probe::new(&r);
    let segment = UiLight::graded_segment(9044, [35., 36.], [65., 36.], VIEWPORT,
        [1., 0.23, 0.025], 2., [1.65, 0.7]).unwrap()
        .clipped_to([36., 0., 64., 65.]).unwrap();
    let trapezoid = UiLight::topbar_tab(48., [0., 37.], VIEWPORT, 36.).unwrap();
    for lamp in [segment, trapezoid] {
        r.set_ui_lights(&[lamp]).unwrap();
        let unrestricted = probe.draw(&mut r, "topbar: unrestricted reference");
        r.set_ui_lights(&[lamp.upward()]).unwrap();
        let upward = probe.draw(&mut r, "topbar: upward receiver half-space");
        finite(&upward);
        assert_eq!(unrestricted.guide, upward.guide);
        let mut above = 0.;
        let mut removed = 0.;
        for y in 0..HEIGHT { for x in 0..WIDTH {
            let i = at(x,y);
            // Entire pixel footprint below the real logical source bottom (37).
            if y >= 38 {
                assert_eq!(upward.reflected[i][..3], [0.;3], "downward leak at {x},{y}: {:?}", lamp.shape);
                removed += unrestricted.reflected[i][0];
            } else if y < 36 {
                assert_eq!(upward.reflected[i], unrestricted.reflected[i]);
                above += upward.reflected[i][0];
            }
        }}
        assert!(above > 0.001 && removed > 0.001, "missing positive/negative receiver witnesses: above={above}, removed={removed}");
        // Reflection disabled isolates direct visibility: kind tags must preserve
        // fillets, graded profile, clip and pixel AA exactly.
        edit(&mut r, Control::ReflectionStrength, 0.);
        let direct_up = probe.draw(&mut r, "topbar: upward direct geometry");
        r.set_ui_lights(&[lamp]).unwrap();
        let direct_plain = probe.draw(&mut r, "topbar: reference direct geometry");
        assert_eq!(direct_up.bytes, direct_plain.bytes);
        edit(&mut r, Control::ReflectionStrength, 4.);
    }
    finish_hardware_fixture(&r, &errors);
}

#[test]
#[ignore = "explicit headless screen-glass readback on a hardware Vulkan GPU"]
fn screen_topbar_flush_underline_keeps_direct_and_reflected_peaks_in_one_band_after_resize() {
    let (_, mut r, errors) = lens_hardware_fixture_with_options(FORMAT,
        RenderOptions { glass_reflections: true, ui_lights: true, ..Default::default() });
    setup(&mut r);
    r.update_media_background(1, 1, 1, 1, &[0, 0, 0, 255]).unwrap();
    // Recreate the readback owner after each resize: its bindings belong to that
    // frame's real textures. The panel is production slot 3003, with a square
    // XY outline and its real bevel/face height used by lens_mount.wgsl.
    for (width, height, bar_height, bevel) in [
        (240, 160, 40., 0.02),
        (240, 160, 40., 0.07),
        (320, 160, 40., 0.07),
        (240, 200, 52., 0.07),
    ] {
        r.resize(width, height).unwrap();
        let viewport = [width as f32, height as f32];
        r.set_glass_surface(GlassSurface { x: 16., y: height as f32 - 48.,
            width: viewport[0] - 32., height: 40., corner_radius: 6.,
            viewport_width: viewport[0], viewport_height: viewport[1] }).unwrap();
        r.set_glass_panels(None, Some(GlassSurface { x: 8., y: 0.,
            width: viewport[0] - 16., height: bar_height, corner_radius: 0.,
            viewport_width: viewport[0], viewport_height: viewport[1] })).unwrap();
        edit(&mut r, Control::EdgeWidth, bevel);
        // Reuse one matrix case for the roughness endpoints; only its rough
        // combined/direct frames add draws to the existing resize/span matrix.
        let roughness_witness = width == 240 && height == 160 && bevel == 0.07;
        edit(&mut r, Control::ReflectionRoughness, if roughness_witness { 0. } else { 0.1 });
        edit(&mut r, Control::ReflectionStrength, 0.);
        r.set_ui_lights(&[]).unwrap();
        let probe = Probe::new(&r);
        let dark = probe.draw(&mut r, "topbar single band: unlit reference");
        let center = viewport[0] * 0.5;
        // Same flush capsule placement as the native indicator: lower edge
        // touches the panel bottom. UpwardSegment packs GPU kind 2.25 and
        // production mount clears the actual front by 0.25 logical px.
        let underline = UiLight::graded_segment(9044,
            [center - 20., bar_height - 1.], [center + 20., bar_height - 1.],
            viewport, [1., 0.23, 0.025], 2., [0.4; 2]).unwrap().upward();
        assert!(matches!(underline.shape, UiLightShape::UpwardSegment { .. }));
        let mut lamps = vec![underline];
        // Exercise the production span coarse-cull as well as the single lamp.
        lamps.extend((0..8).map(|i| UiLight { id: 9050 + i,
            center: [16., 16.], viewport, color: [1.; 3], power: 0.,
            shape: UiLightShape::Disc { radius: 1. } }));
        r.set_ui_lights(&lamps).unwrap();
        let direct = probe.draw(&mut r, "topbar single band: direct-only measurement");
        edit(&mut r, Control::ReflectionStrength, 4.);
        let combined = probe.draw(&mut r, "topbar single band: both contributions enabled");
        let index = |x: u32, y: u32| (y * width + x) as usize;
        let direct_row = |y: u32| (center as u32 - 8..center as u32 + 8)
            .map(|x| {
                let i = 4 * index(x, y);
                direct.rgba[i].saturating_sub(dark.rgba[i]) as f32
            }).sum::<f32>();
        let reflected_row = |y: u32| (center as u32 - 8..center as u32 + 8)
            .map(|x| combined.reflected[index(x, y)][0]).sum::<f32>();
        let peak_row = |profile: &dyn Fn(u32) -> f32| (0..height)
            .max_by(|&a, &b| profile(a).total_cmp(&profile(b))).unwrap();
        let direct_y = peak_row(&direct_row);
        let reflected_y = peak_row(&reflected_row);
        let context = format!("{width}x{height}, bar={bar_height}, bevel={bevel}");
        eprintln!("TOPBAR_SINGLE_BAND {context}: direct_y={direct_y} reflected_y={reflected_y}");
        assert!(direct_row(direct_y) > 16., "direct source missing: {context}");
        assert!(reflected_row(reflected_y) > 0.0001,
            "usable reflected underline missing: {context}; peak={}", reflected_row(reflected_y));
        assert!(direct_y.abs_diff(reflected_y) <= 2,
            "detached source/reflection peaks: {context}; direct={direct_y}, reflected={reflected_y}");
        // Normalize independently so a bright direct core cannot conceal a
        // detached reflection. Every intervening row belongs to one band.
        for y in direct_y.min(reflected_y)..=direct_y.max(reflected_y) {
            let band = direct_row(y) / direct_row(direct_y)
                + reflected_row(y) / reflected_row(reflected_y);
            assert!(band >= 0.25, "split optical band at y={y}: {context}, band={band}");
        }
        let mut topbar_witnesses = 0;
        for y in 0..height { for x in 0..width {
            let i = index(x, y);
            assert!(combined.reflected[i].iter().all(|v| v.is_finite()));
            if combined.guide[i][3].floor() == 3003. && combined.reflected[i][0] > 0.00001 {
                topbar_witnesses += 1;
            }
            if combined.guide[i] == [0.; 4] || y as f32 >= bar_height + 1. {
                assert_eq!(combined.reflected[i][..3], [0.; 3],
                    "reflection outside topbar at {x},{y}: {context}");
            }
        }}
        assert!(topbar_witnesses >= 8, "reflection lacks actual 3003 receivers: {context}");
        assert!(combined.rgba.iter().zip(&direct.rgba).any(|(both, source)| both > source),
            "reflected contribution vanished from resolved image: {context}");

        if roughness_witness {
            edit(&mut r, Control::ReflectionRoughness, 0.35);
            let rough = probe.draw(&mut r, "topbar single band: roughness 0.35 endpoint");
            let rough_row = |y: u32| (center as u32 - 8..center as u32 + 8)
                .map(|x| rough.reflected[index(x, y)][0]).sum::<f32>();
            let rough_y = peak_row(&rough_row);
            let sharp_peak = reflected_row(reflected_y);
            let rough_peak = rough_row(rough_y);
            // Measure reflection alone, in the central span away from capsule
            // endpoints. Its transverse second moment exposes widening even
            // while the real mounted source and its direct core stay fixed.
            let transverse_variance = |frame: &Frame| {
                let mut energy = 0.;
                let mut first = 0.;
                let mut second = 0.;
                for y in 0..bar_height as u32 { for x in center as u32 - 8..center as u32 + 8 {
                    let i = index(x, y);
                    if frame.guide[i][3].floor() == 3003. {
                        let weight = frame.reflected[i][0];
                        let offset = y as f32 - reflected_y as f32;
                        energy += weight;
                        first += weight * offset;
                        second += weight * offset * offset;
                    }
                }}
                assert!(energy > 0.0001, "missing roughness measurement energy: {context}");
                second / energy - (first / energy).powi(2)
            };
            let sharp_variance = transverse_variance(&combined);
            let rough_variance = transverse_variance(&rough);
            assert!(rough_peak < sharp_peak * 0.99,
                "roughness retained reflected peak: {context}; sharp={sharp_peak}, rough={rough_peak}");
            assert!(rough_variance > sharp_variance + 0.01,
                "roughness failed to widen reflected band: {context}; sharp_variance={sharp_variance}, rough_variance={rough_variance}");
            assert!(direct_y.abs_diff(rough_y) <= 2,
                "rough source/reflection peaks detached: {context}; direct={direct_y}, reflected={rough_y}");
            for y in direct_y.min(rough_y)..=direct_y.max(rough_y) {
                let band = direct_row(y) / direct_row(direct_y) + rough_row(y) / rough_peak;
                assert!(band >= 0.25, "rough optical band split at y={y}: {context}, band={band}");
            }
            let mut outside_core_changed = 0;
            let mut max_resolved_delta = 0;
            for y in 0..height { for x in 0..width {
                let i = index(x, y);
                assert!(rough.reflected[i].iter().all(|v| v.is_finite()));
                if rough.guide[i] == [0.; 4] || y as f32 >= bar_height + 1. {
                    assert_eq!(rough.reflected[i][..3], [0.; 3],
                        "rough reflection outside topbar at {x},{y}: {context}");
                }
                // Exclude every pixel touched by the resolved direct core,
                // rather than letting its brightness stand in for reflection.
                let direct_core = (0..3).any(|c| direct.rgba[4*i+c] > dark.rgba[4*i+c]);
                if rough.guide[i][3].floor() == 3003. && !direct_core {
                    let delta = (0..3).map(|c|
                        rough.rgba[4*i+c].abs_diff(combined.rgba[4*i+c])).max().unwrap();
                    max_resolved_delta = max_resolved_delta.max(delta);
                    if delta >= 2 { outside_core_changed += 1; }
                }
            }}
            assert!(outside_core_changed > 0,
                "roughness invisible outside direct core: {context}; max_delta={max_resolved_delta}");
            edit(&mut r, Control::ReflectionStrength, 0.);
            let rough_direct = probe.draw(&mut r, "topbar single band: rough direct-only invariance");
            assert_eq!(direct.bytes, rough_direct.bytes,
                "roughness changed actual direct source: {context}");
            eprintln!("TOPBAR_ROUGHNESS {context}: peak={sharp_peak}->{rough_peak}, transverse_variance_px2={sharp_variance}->{rough_variance}, outside_core_changed={outside_core_changed}, max_resolved_delta_u8={max_resolved_delta}, direct_exact=true");
            edit(&mut r, Control::ReflectionStrength, 4.);
        }

        // Ordinary Segment keeps its unrestricted global-plane response. An
        // interior source provides real receivers below its complete footprint;
        // accidentally applying the topbar/upward treatment would erase them.
        edit(&mut r, Control::ReflectionRoughness, 0.35);
        r.set_ui_lights(&[UiLight { id: 9045,
            center: [center - 20., bar_height * 0.5], viewport, color: [1., 0.23, 0.025],
            power: 0.4, shape: UiLightShape::Segment {
                end: [center + 20., bar_height * 0.5], stroke: 2.,
            } }]).unwrap();
        let ordinary = probe.draw(&mut r, "topbar single band: ordinary segment remains unrestricted");
        let below = (bar_height as u32 / 2 + 2..bar_height as u32 - 2)
            .flat_map(|y| (center as u32 - 8..center as u32 + 8).map(move |x| (x, y)))
            .filter(|&(x, y)| ordinary.guide[index(x, y)][3].floor() == 3003.)
            .map(|(x, y)| ordinary.reflected[index(x, y)][0]).sum::<f32>();
        assert!(below > 0.0001, "ordinary segment lost lower receivers: {context}, sum={below}");
    }
    finish_hardware_fixture(&r, &errors);
}

#[test]
#[ignore = "explicit headless screen-glass readback on a hardware Vulkan GPU"]
fn screen_finite_reflection_keeps_thin_lines_slants_endpoints_and_roughness_energy() {
    let (_, mut r, errors) = lens_hardware_fixture_with_options(FORMAT,
        RenderOptions { glass_reflections: true, ui_lights: true, ..Default::default() });
    setup(&mut r);
    r.update_media_background(1, 1, WIDTH, HEIGHT,
        &media_at(WIDTH, HEIGHT, |_, _| [0, 0, 0, 255])).unwrap();
    edit(&mut r, Control::ReflectionStrength, 1.);
    edit(&mut r, Control::ReflectionRoughness, 0.);
    let line = |start, end, power| UiLight { id: 502, center: start, viewport: VIEWPORT,
        power, color: [1., 0.3, 0.05], shape: UiLightShape::Segment { end, stroke: 1. } };
    r.set_ui_lights(&[line([35., 38.], [65., 38.], 1.)]).unwrap();
    let probe = Probe::new(&r);
    let thin = probe.draw(&mut r, "screen: finite thin line");
    finite(&thin);
    let red = |f: &Frame, x, y| f.reflected[at(x, y)][0];
    let peak = red(&thin, 48, 38).max(red(&thin, 48, 37));
    assert!(peak > 0.001, "thin reflected source witness missing: {peak}");
    assert!(red(&thin, 48, 42) < peak * 0.01, "thin lamp became a broad orange patch");
    assert!(red(&thin, 70, 38) < peak * 0.01, "line endpoint extended into a bright blob");

    edit(&mut r, Control::ReflectionRoughness, 0.35);
    let rough = probe.draw(&mut r, "screen: depth-scaled rough line");
    finite(&rough);
    let rough_peak = red(&rough, 48, 38).max(red(&rough, 48, 37));
    assert!(rough_peak < peak * 0.8, "widening retained the full source peak");
    assert!(red(&rough, 48, 40) > red(&thin, 48, 40) + 0.00001,
        "roughness failed to broaden the reflected footprint");
    let energy = |f: &Frame| (27..50).flat_map(|y| (28..73).map(move |x| (x, y)))
        .map(|(x, y)| red(f, x, y)).sum::<f32>();
    assert!(energy(&rough) < energy(&thin) * 1.5,
        "roughness added orange energy: thin={} rough={}", energy(&thin), energy(&rough));

    edit(&mut r, Control::ReflectionRoughness, 0.);
    r.set_ui_lights(&[line([40., 30.], [52., 42.], 1.)]).unwrap();
    let diagonal = probe.draw(&mut r, "screen: finite diagonal corner");
    let slant_peak = red(&diagonal, 45, 35).max(red(&diagonal, 46, 36));
    assert!(slant_peak > 0.001, "slanted reflected source witness missing");
    assert!(red(&diagonal, 49, 31) < slant_peak * 0.01, "corner lamp filled its AABB");
    assert!(red(&diagonal, 56, 46) < slant_peak * 0.01, "corner lamp lost its endpoint");
    r.set_ui_lights(&[line([40., 30.], [52., 42.], 0.)]).unwrap();
    let unpowered = probe.draw(&mut r, "screen: finite lamp exact power bypass");
    assert!(unpowered.reflected.iter().all(|p| p[..3] == [0.; 3]));
    r.set_ui_lights(&[line([40., 30.], [52., 42.], 1.)]).unwrap();
    edit(&mut r, Control::ReflectionStrength, 0.);
    let zero_strength = probe.draw(&mut r, "screen: exact F12 reflection bypass");
    assert!(zero_strength.reflected.iter().all(|p| p[..3] == [0.; 3]));
    finish_hardware_fixture(&r, &errors);
}

#[test]
#[ignore = "explicit headless screen-glass readback on a hardware Vulkan GPU"]
fn screen_glass_odd_media_zero_blur_frost_and_transparency() {
    let (_, mut r, errors) = lens_hardware_fixture_with_options(FORMAT,
        RenderOptions { glass_reflections: false, ui_lights: false, ..Default::default() });
    setup(&mut r);
    let pixels = media_at(WIDTH, HEIGHT, |x, y| {
        let gray = if (x / 2 + y / 2) % 2 == 0 { 32 } else { 224 };
        [gray, gray, gray, 255]
    });
    r.update_media_background(1, 1, WIDTH, HEIGHT, &pixels).unwrap();
    let probe = Probe::new(&r);
    edit(&mut r, Control::Glass, 0.);
    let bare = probe.draw(&mut r, "screen: glass disabled");
    edit(&mut r, Control::Glass, 1.);
    let clear = probe.draw(&mut r, "screen: clear plane");
    finite(&clear);
    assert_eq!(clear.guide[at(48, 38)][3].floor(), 3000.);
    for y in 31..46 { for x in 30..67 {
        let i = at(x, y);
        for channel in 0..3 {
            assert!((clear.hdr[i][channel] - bare.hdr[i][channel]).abs() < 0.01,
                "zero-blur flat face changed media at {x},{y}, channel {channel}");
        }
    }}
    // Air includes the final texel of the odd-sized dispatch.
    for (x, y) in [(0, 0), (96, 0), (0, 64), (96, 64)] {
        let i = at(x, y);
        assert_eq!(clear.guide[i], [0.; 4]);
        assert_eq!(&clear.rgba[4*i..4*i+4], &bare.rgba[4*i..4*i+4]);
    }
    edit(&mut r, Control::BackgroundBlur, 0.5);
    let frosted = probe.draw(&mut r, "screen: fixed lightweight Frost");
    finite(&frosted);
    assert_eq!(clear.guide, frosted.guide);
    let contrast = |f: &Frame| (32..44).flat_map(|y| (32..64).map(move |x| (x, y)))
        .map(|(x, y)| (f.hdr[at(x, y)][0] - f.hdr[at(x+1, y)][0]).abs()).sum::<f32>();
    assert!(contrast(&clear) > 1., "source contrast witness missing");
    assert!(contrast(&frosted) < 0.95 * contrast(&clear), "Frost failed to soften the plane");
    edit(&mut r, Control::BackgroundBlur, 0.);
    assert_eq!(probe.draw(&mut r, "screen: zero blur restored").bytes, clear.bytes);

    // Transparent source RGB is deliberately poisoned. Production media alpha
    // handling must remove it before clear/Frost reads, including finite borders.
    let transparent = |poison| media_at(WIDTH, HEIGHT, |x, y| {
        if x < 4 || y < 3 || x > 92 || y > 61 || (x / 7 + y / 5) % 3 == 0 {
            poison
        } else { [72, 139, 201, 96] }
    });
    for (step, blur) in [0., 0.5].into_iter().enumerate() {
        edit(&mut r, Control::BackgroundBlur, blur);
        let sequence = 2 + 2 * step as u64;
        r.update_media_background(1, sequence, WIDTH, HEIGHT, &transparent([255, 0, 0, 0])).unwrap();
        let red = probe.draw(&mut r, "screen: transparent red poison");
        r.update_media_background(1, sequence + 1, WIDTH, HEIGHT, &transparent([0, 0, 255, 0])).unwrap();
        let blue = probe.draw(&mut r, "screen: transparent blue poison");
        finite(&blue);
        // The inherited clear-media contract interpolates straight RGBA,
        // then premultiplies; mixed-alpha fractional edge samples can retain
        // that interpolation. Exact flat texels and the premultiplied Frost
        // pyramid must ignore RGB hidden behind zero alpha.
        let mut compared = 0;
        for i in 0..red.hdr.len() {
            if red.hdr[i][3] == 2. && red.guide[i][..2] == [0., 0.] {
                assert_eq!(red.hdr[i], blue.hdr[i], "transparent RGB on full plane {i}, blur={blur}");
                compared += 1;
            }
        }
        assert!(compared > 100, "full clear/Frost plane witness missing");
        assert!(blue.hdr.iter().any(|p| p[2] > 0.01), "partial-alpha media disappeared");
    }
    finish_hardware_fixture(&r, &errors);
}

#[test]
#[ignore = "explicit headless screen-glass readback on a hardware Vulkan GPU"]
fn screen_glass_background_reflection_prepare_roundtrip_and_dispersion() {
    let (_, mut r, errors) = lens_hardware_fixture_with_options(FORMAT,
        RenderOptions { glass_reflections: false, ui_lights: true, ..Default::default() });
    setup(&mut r);
    r.update_media_background(1, 1, WIDTH, HEIGHT, &media_at(WIDTH, HEIGHT, |x, y| {
        let v = if (x / 2 + y / 3) % 2 == 0 { 24 } else { 232 };
        [v, v, v, 255]
    })).unwrap();
    edit(&mut r, Control::ReflectionStrength, 0.8);
    r.set_ui_lights(&[UiLight { id: 501, center: [27., 29.], viewport: VIEWPORT,
        power: 1., color: [1., 0.3, 0.05],
        shape: UiLightShape::Segment { end: [65., 29.], stroke: 3. } }]).unwrap();
    let probe = Probe::new(&r);
    let off = probe.draw(&mut r, "screen: reflection off");
    assert!(off.reflected.iter().all(|p| p[..3] == [0.; 3]));
    let job = r.prepare_reflections(true).unwrap().expect("cold on recipe must prepare");
    let prepared = std::thread::spawn(move || job.run()).join().expect("reflection worker panicked").unwrap();
    assert!(!r.render_options().glass_reflections, "worker changed renderer before adoption");
    assert!(r.complete_reflections(prepared, true).unwrap());
    assert!(r.render_options().glass_reflections);
    let on = probe.draw(&mut r, "screen: approximate reflections on");
    finite(&on);
    assert_eq!(off.guide, on.guide);
    assert!(on.reflected.iter().any(|p| p[0] + p[1] + p[2] > 0.001), "on recipe produced no reflection");
    assert!(r.prepare_reflections(false).unwrap().is_none(), "warm off must use alternate cache");
    r.apply_panel_edit(PanelEdit::scalar(Control::GlassReflections, 0.)).unwrap();
    assert!(!r.render_options().glass_reflections);
    assert_eq!(probe.draw(&mut r, "screen: cached off").bytes, off.bytes);

    edit(&mut r, Control::GlassDispersion, 0.);
    let mono = probe.draw(&mut r, "screen: achromatic");
    edit(&mut r, Control::GlassDispersion, 1.);
    let rgb = probe.draw(&mut r, "screen: positive dispersion");
    finite(&rgb);
    assert_eq!(mono.guide, rgb.guide);
    assert_eq!(mono.reflected, rgb.reflected);
    // Wide central face and air remain achromatic. Non-flat edge samples must
    // actually move BOTH outer wavelengths; a no-op shader fails this witness.
    for (x, y) in [(0, 0), (96, 64), (40, 36), (55, 39)] {
        let i = at(x, y);
        for c in 0..3 { assert!((mono.hdr[i][c] - rgb.hdr[i][c]).abs() < 0.001); }
    }
    let edge = |x: u32, y: u32| (12..85).contains(&x) && (19..58).contains(&y)
        && (!(24..73).contains(&x) || !(29..48).contains(&y));
    for channel in [0, 2] {
        assert!((0..HEIGHT).flat_map(|y| (0..WIDTH).map(move |x| (x, y))).any(|(x, y)| {
            let i = at(x, y);
            edge(x, y) && rgb.guide[i][3].floor() == 3000.
                && (mono.hdr[i][channel] - rgb.hdr[i][channel]).abs() > 0.001
        }), "non-flat screen dispersion missing in channel {channel}");
    }
    assert!(mono.hdr.iter().zip(&rgb.hdr).all(|(a, b)| (a[1]-b[1]).abs() < 0.001 && a[3] == b[3]));
    finish_hardware_fixture(&r, &errors);
}

#[test]
#[ignore = "explicit headless screen-glass readback on a hardware Vulkan GPU"]
fn screen_glass_current_lower_topbar_source_and_owner_removal() {
    let (_, mut r, errors) = lens_hardware_fixture_with_options(FORMAT,
        RenderOptions { glass_reflections: false, ui_lights: false, ..Default::default() });
    setup(&mut r);
    r.set_glass_panels(None, Some(slab(8., 0., 89., 14.))).unwrap();
    // The production replay gate admits the same native wallpaper path as
    // GPUI; explicit media retains its independent source contract.
    r.set_dawn_procedural_background(619).unwrap();
    let probe = Probe::new(&r);
    let wall = probe.draw(&mut r, "screen: wall-only source");
    let lower = [5, 19, 87, 43];
    let topbar = [8, 0, 13, 18];
    assert!(r.admits_topbar_transcript_source(topbar, Some((lower, 0))));
    let mut calls = 0;
    r.render_into_with_local_replays(false, &PanelDraw::default(), 1., false,
        &probe.target, &probe.view, Some((lower, 0)), Some(topbar), |encoder, source| {
            calls += 1;
            // Synthetic ink is only the source paint. Production crop admission,
            // atlas packing, lens source selection and guide removal stay active.
            let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("screen replay cyan ink"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: source, resolve_target: None, depth_slice: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: 0.05, g: 0.8, b: 0.65, a: 1.,
                    }), store: wgpu::StoreOp::Store },
                })], ..Default::default()
            });
            Ok(())
        }).unwrap();
    assert_eq!(calls, 1);
    assert!(r.had_transcript_source());
    // Reuse the production fixture's exact-texture unpack + mapping helper;
    // avoid another draw, which would intentionally retire the same-frame source.
    let n = (WIDTH * HEIGHT) as usize;
    let raw = readback(&r, 48*n, |encoder, dst| {
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&probe.unpack);
            pass.set_bind_group(0, &probe.inputs, &[]);
            pass.dispatch_workgroups(WIDTH.div_ceil(8), HEIGHT.div_ceil(8), 1);
        }
        encoder.copy_buffer_to_buffer(&probe.unpacked, 0, dst, 0, (48*n) as u64);
    });
    let pixel = |plane: usize, i: usize| -> [f32; 4] {
        let offset = 16*(plane*n+i);
        std::array::from_fn(|c| lane(&raw[offset..offset+16], c))
    };
    for ((x, y), owner) in [((48, 38), 3000.), ((14, 7), 3003.)] {
        let i = at(x, y);
        let guide = pixel(0, i);
        let replay_owner = owner + if owner == 3003. { 20. / 256. } else { 4. / 256. };
        assert_eq!(guide[3], replay_owner, "actual replay owner/removal coverage {x},{y}");
        assert!(pixel(1, i)[1] > wall.hdr[i][1] + 0.1, "current replay ink missing for {owner}");
    }
    for (x, y) in [(40, 7), (96, 64), (2, 30)] {
        let i = at(x, y);
        assert_eq!(pixel(0, i), wall.guide[i], "crop leaked guide removal at {x},{y}");
        assert_eq!(pixel(1, i), wall.hdr[i], "crop leaked cyan source at {x},{y}");
    }
    let retired = probe.draw(&mut r, "screen: replay retired");
    assert_eq!(retired.bytes, wall.bytes, "same-frame replay left stale ink or owner");
    finish_hardware_fixture(&r, &errors);
}
