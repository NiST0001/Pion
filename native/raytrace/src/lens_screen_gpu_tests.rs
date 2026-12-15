// Small opt-in screen-glass integration matrix. Mount as a CHILD module of
// renderer::tests::lens_preview to reuse its private Probe/readback owners:
// `mod screen_glass { include!("lens_screen_gpu_tests.rs"); }`
// This file deliberately leaves the physical reference matrix untouched.
use super::{edit, lane, media_at, readback, Frame, Probe, FORMAT};
use crate::{
    glass_surface::GlassSurface,
    panel::{Control, PanelEdit},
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
        (Control::UiBrightness, 1.), (Control::ReflectionExposure, 0.), (Control::ReflectionAttenuation, 0.),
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
fn selection_frost_keeps_model_reflection_and_hover_highlight() {
    use crate::glass_surface::{ChatGlassSurface, GlassPose};
    let (_, mut r, errors) = lens_hardware_fixture_with_options(FORMAT,
        RenderOptions { glass_reflections: true, ui_lights: false, ..Default::default() });
    setup(&mut r);
    r.set_composer_visible(false);
    r.update_media_background(9045, 1, WIDTH, HEIGHT,
        &media_at(WIDTH, HEIGHT, |_, _| [160, 160, 160, 255])).unwrap();
    edit(&mut r, Control::ReflectionStrength, 4.);
    edit(&mut r, Control::ReflectionExposure, 5.);
    let card = ChatGlassSurface { surface: slab(8., 4., 80., 56.), clip: [0., 0., VIEWPORT[0], VIEWPORT[1]] };
    let probe = Probe::new(&r);
    let i = at(48, 32);
    let mut draw = |pose| {
        r.set_posed_layout_glass(&[], &[], &[], &[], &[(card, 0.36, true)], &[(card, pose)]).unwrap();
        probe.draw(&mut r, "settings selection reflection")
    };
    for pose in [GlassPose::new([0.; 2], 0., true), GlassPose::new([0.75, -0.5], 1., true)] {
        let regular = draw(pose);
        let choice = draw(pose.selection_card());
        assert_eq!(regular.guide, choice.guide);
        assert!(regular.reflected[i][0] > 0.25);
        assert_eq!(regular.reflected, choice.reflected);
        // The uniform backdrop isolates the moving highlight from the blur radius.
        for (a, b) in regular.hdr.iter().zip(&choice.hdr) {
            assert!((a[0] - b[0]).abs() < 0.002);
        }
    }
    finish_hardware_fixture(&r, &errors);
}

#[test]
#[ignore = "explicit headless screen-glass readback on a hardware Vulkan GPU"]
fn thinking_star_keeps_four_tips_and_exposes_the_plate_around_them() {
    use crate::glass_surface::{ChatGlassSurface, GlassPose};
    let (_, mut r, errors) = lens_hardware_fixture_with_options(FORMAT,
        RenderOptions { glass_reflections: false, ui_lights: false, ..Default::default() });
    setup(&mut r);
    let probe = Probe::new(&r);
    let clip = [0., 0., VIEWPORT[0], VIEWPORT[1]];
    let plate = ChatGlassSurface { surface: slab(6., 3., 85., 59.), clip };
    let star = ChatGlassSurface { surface: slab(23.5, 7.5, 50., 50.), clip };
    for layered in [false, true] {
        r.set_composer_visible(layered);
        r.set_oneiron_layout_glass(&[], &[(plate, 0.36)], &[]).unwrap();
        let seats = r.layered_seats().len();
        r.set_posed_layout_glass(&[], &[], &[(plate, 0.36, false), (star, 0.36, false)],
            &[], &[], &[(star, GlassPose::STAR)]).unwrap();
        assert_eq!(r.layered_seats().len(), seats);
        let frame = probe.draw(&mut r, "four-point thinking star");
        finite(&frame);
        let guide = |x: i32, y: i32| frame.guide[at((48 + x) as u32, (32 + y) as u32)];
        for (x, y) in [(0, 0), (18, 0), (-18, 0), (0, 18), (0, -18)] {
            let sample = guide(x, y);
            assert_eq!(sample[3].floor(), 3101., "missing inlay at {x},{y}");
            if (x, y) != (0, 0) { assert!(sample[0].hypot(sample[1]) > 0.01); }
        }
        for y in -24_i32..=24 {
            for x in -24_i32..=24 {
                if x * x + y * y >= 20 * 20 || (x.abs() >= 9 && y.abs() >= 9) {
                    assert_eq!(guide(x, y)[3].floor(), 3100., "expected bare plate at {x},{y}");
                }
            }
        }
    }
    finish_hardware_fixture(&r, &errors);
}

#[test]
#[ignore = "explicit headless readback on a hardware Vulkan GPU"]
fn screen_message_strips_light_their_bubbles_and_follow_role_edits() {
    use crate::{appearance::{ASSISTANT_STRIP, UI_TARGETS}, glass_surface::ChatGlassSurface};
    let (_, mut r, errors) = lens_hardware_fixture_with_options(FORMAT,
        RenderOptions { glass_reflections: true, ui_lights: true, ..Default::default() });
    setup(&mut r);
    r.set_composer_visible(false);
    for (c, value) in [(Control::UiBrightness, 4.), (Control::EdgeWidth, 0.004),
        (Control::ReflectionStrength, 4.), (Control::ReflectionExposure, 4.5),
        (Control::ReflectionAttenuation, 3.65), (Control::ReflectionRoughness, 0.05)] {
        edit(&mut r, c, value);
    }
    let faces = [4.5, 53.5].map(|x| ChatGlassSurface {
        surface: slab(x, 4., 39., 56.), clip: [0., 0., VIEWPORT[0], VIEWPORT[1]],
    });
    r.set_chat_glass(&faces).unwrap();
    let lights = [UiLight::message_strip(faces[0].surface, 0, false), UiLight::message_strip(faces[1].surface, 1, true)];
    r.set_ui_lights(&lights).unwrap();
    let target = UI_TARGETS.iter().position(|&(id, _)| id == ASSISTANT_STRIP).unwrap();
    edit(&mut r, Control::Target, target as f32);
    let probe = Probe::new(&r);
    for (frame, bg) in [(1, 0), (2, 255)] {
        r.update_media_background(9200, frame, WIDTH, HEIGHT,
            &media_at(WIDTH, HEIGHT, |_, _| [bg, bg, bg, 255])).unwrap();
        r.apply_panel_edit(PanelEdit::inherit(Control::UiBrightness)).unwrap();
        let on = probe.draw(&mut r, "message strips: default colors");
        let left = super::linear_pixel(&on, WIDTH, 13, 32);
        let right = super::linear_pixel(&on, WIDTH, 83, 32);
        assert!(left[0] > left[1] + 0.4 && left[1] > left[2], "{left:?}");
        assert!(right[2] > right[1] && right[1] > right[0] + 0.25, "{right:?}");
        assert!(on.reflected[at(13, 32)][0] > 0. && on.reflected[at(83, 32)][2] > 0.);
        edit(&mut r, Control::UiBrightness, 0.);
        let off = probe.draw(&mut r, "message strips: only the user remains");
        if bg == 0 { assert!(super::linear_pixel(&off, WIDTH, 13, 32)[0] < 0.01); }
        assert_eq!(super::linear_pixel(&off, WIDTH, 83, 32), right);
    }
    finish_hardware_fixture(&r, &errors);
}

#[test]
#[ignore = "explicit headless readback on a hardware Vulkan GPU"]
fn thinking_thumb_disc_stays_dim_at_high_ui_and_reflection_exposure() {
    use crate::glass_surface::ChatGlassSurface;
    let (_, mut r, errors) = lens_hardware_fixture_with_options(FORMAT,
        RenderOptions { glass_reflections: true, ui_lights: true, ..Default::default() });
    setup(&mut r);
    let (w, h) = (320, 1080);
    r.resize(w, h).unwrap();
    let viewport = [w as f32, h as f32];
    let face = |x, y, width, height| GlassSurface { x, y, width, height, corner_radius: 10.,
        viewport_width: viewport[0], viewport_height: viewport[1] };
    r.set_glass_surface(face(8., 420., 304., 240.)).unwrap();
    let slider = ChatGlassSurface { surface: face(20., 500., 280., 80.), clip: [0., 0., viewport[0], viewport[1]] };
    r.set_oneiron_layout_glass(&[], &[(slider, 0.36)], &[]).unwrap();
    r.update_media_background(9046, 1, w, h, &media_at(w, h, |_, _| [0, 0, 0, 255])).unwrap();
    for (control, value) in [(Control::EdgeWidth, 0.01), (Control::UiBrightness, 4.),
        (Control::LightExposure, 1.5), (Control::ReflectionExposure, 5.),
        (Control::ReflectionStrength, 4.), (Control::ReflectionRoughness, 0.06)] {
        edit(&mut r, control, value);
    }
    let probe = Probe::new(&r);
    let mut peak = |power| {
        r.set_ui_lights(&[UiLight { id: 1 << 40, center: [160., 540.], viewport, power,
            color: [1., 0.29, 0.05], shape: UiLightShape::Disc { radius: 2. } }]).unwrap();
        let frame = probe.draw(&mut r, "thinking thumb: direct and reflected light");
        frame.rgba.chunks_exact(4).map(|p| p[0]).max().unwrap()
    };
    let (idle, hover, previous) = (peak(0.002), peak(0.004), peak(0.075));
    eprintln!("Thinking disc peak red: idle={idle}, hover={hover}, previous={previous}");
    assert!(idle > 0 && idle < hover && hover < 180 && hover < previous);
    finish_hardware_fixture(&r, &errors);
}

#[test]
#[ignore = "explicit headless readback on a hardware Vulkan GPU"]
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
        // production mount uses the shared half-distance corner-light plane.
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
fn screen_topbar_scrolling_body_edges_do_not_create_detached_or_white_light_bands() {
    use crate::glass_surface::ChatGlassSurface;
    let (_, mut r, errors) = lens_hardware_fixture_with_options(FORMAT,
        RenderOptions { glass_reflections: true, ui_lights: true, ..Default::default() });
    setup(&mut r);
    let (width, height) = (320u32, 1350u32);
    let viewport = [width as f32, height as f32];
    r.resize(width, height).unwrap();
    r.set_composer_visible(false);
    r.set_glass_panels(None, Some(GlassSurface { x: 8., y: 0., width: 304.,
        height: 91., corner_radius: 0., viewport_width: viewport[0], viewport_height: viewport[1] })).unwrap();
    r.update_media_background(9044, 1, 1, 1, &[24, 24, 24, 255]).unwrap();
    for (control, value) in [(Control::ReflectionStrength, 4.),
        (Control::ReflectionRoughness, 0.06), (Control::EdgeWidth, 0.01),
        (Control::ReflectionExposure, 5.), (Control::UiBrightness, 4.),
        (Control::LightExposure, 1.5), (Control::LightAttenuation, 0.30),
        (Control::ReflectionAttenuation, 2.35), (Control::BlurQuality, 3.),
        (Control::BackgroundBlur, 0.30)] { edit(&mut r, control, value); }
    let lamp = UiLight::graded_segment(9044, [126., 90.], [194., 90.], viewport,
        [1., 0.23, 0.025], 2., [1.65; 2]).unwrap().upward();
    let probe = Probe::new(&r);
    let index = |x: u32, y: u32| (y * width + x) as usize;
    r.set_ui_lights(&[]).unwrap();
    let reference_off = probe.draw(&mut r, "scrolling body edge: unobstructed lamp off");
    r.set_ui_lights(&[lamp]).unwrap();
    let reference_on = probe.draw(&mut r, "scrolling body edge: unobstructed lamp on");
    let core_y = (0..91).max_by_key(|&y| {
        let i = 4 * index(160,y);
        reference_on.rgba[i].saturating_sub(reference_off.rgba[i])
    }).unwrap();
    // Compare against the actual unoccluded profile at every X, including
    // the capsule ends. This distinguishes a moving donor from the same glow.
    let reference: Vec<_> = reference_on.rgba.chunks_exact(4).zip(reference_off.rgba.chunks_exact(4))
        .take((width * 91) as usize).map(|(on,off)| on[0] as i16 - off[0] as i16).collect();
    drop((reference_off, reference_on));
    // Scroll one horizontal edge through the title and the space above it,
    // using Root's BodyBase and transcript-owned BodyRaised production routes.
    for raised in [false, true] { for edge in [32., 56., 78.] {
        let patch = ChatGlassSurface { surface: GlassSurface { x: 16., y: edge,
            width: 288., height: 360., corner_radius: 0.,
            viewport_width: viewport[0], viewport_height: viewport[1] },
            clip: [16., edge, 304., edge + 360.] };
        r.set_oneiron_layout_glass_body_scoped(
            if raised { &[] } else { std::slice::from_ref(&patch) }, &[], &[],
            &if raised { vec![(patch, 0.36, true)] } else { vec![] }).unwrap();
        r.set_ui_lights(&[]).unwrap();
        let off = probe.draw(&mut r, "scrolling body edge: lamp off");
        r.set_ui_lights(&[lamp]).unwrap();
        let on = probe.draw(&mut r, "scrolling body edge: lamp on");
        let delta = |x, y, c| { let i = 4 * index(x, y) + c;
            on.rgba[i] as f32 - off.rgba[i] as f32 };
        let mut excess = 0.;
        for y in 8..core_y-3 { for x in 48..272 {
            let change = delta(x,y,0) - f32::from(reference[index(x,y)]);
            excess = f32::max(excess, change.abs());
        }}
        let white = (72..88).flat_map(|y| (116..204).map(move |x| (x,y)))
            .filter(|&(x,y)| { let i = 4 * index(x,y);
                on.rgba[i..i+3].iter().all(|&v| v >= 250)
                    && off.rgba[i..i+3].iter().any(|&v| v < 245) }).count();
        let warm: [f32; 3] = std::array::from_fn(|c|
            (144..176).map(|x| delta(x, core_y-6, c)).sum::<f32>() / 32.);
        let i = 4 * index(160,core_y);
        let core = on.rgba[i..i+3].to_vec();
        eprintln!("TOPBAR_SCROLL_EDGE raised={raised} edge={edge} excess={excess} white={white} warm={warm:?} core={core:?}");
        assert_eq!(white, 0, "near-source white clipping: raised={raised} edge={edge}");
        assert!(excess <= 4., "moving body changed lamp: raised={raised} edge={edge} excess={excess}");
        assert!(warm[0] >= 9. && warm[0] > warm[1] && warm[1] >= warm[2],
            "warm shoulder missing: raised={raised} edge={edge} {warm:?}");
        assert!(core[0] >= core[1].saturating_add(8)
            && core[1] >= core[2].saturating_add(8),
            "orange direct core missing: raised={raised} edge={edge} {core:?}");
    }}
    finish_hardware_fixture(&r, &errors);
}

#[test]
#[ignore = "explicit headless screen-glass readback on a hardware Vulkan GPU"]
fn screen_topbar_production_height_warm_shoulder_is_independent_of_background() {
    let (_, mut r, errors) = lens_hardware_fixture_with_options(FORMAT,
        RenderOptions { glass_reflections: true, ui_lights: true, ..Default::default() });
    setup(&mut r);
    // Production height keeps bevel and half-distance mount geometry intact.
    let (width, height) = (320u32, 1350u32);
    let viewport = [width as f32, height as f32];
    let bar_height = 91.;
    r.resize(width, height).unwrap();
    r.set_composer_visible(false);
    r.set_glass_panels(None, Some(GlassSurface { x: 8., y: 0.,
        width: viewport[0]-16., height: bar_height, corner_radius: 0.,
        viewport_width: viewport[0], viewport_height: viewport[1] })).unwrap();
    let half_distance_px = (crate::ui_material::corner_light_plane(
        crate::scene::GLASS_FRONT_Z, viewport[1]) - crate::scene::GLASS_FRONT_Z) * viewport[1];
    assert!((half_distance_px-120.).abs() < 0.001);
    // Real 3px upward underline and shared production mount.
    let lamp = UiLight::graded_segment(9044, [100., 89.5], [220., 89.5], viewport,
        [1., 0.23, 0.025], 3., [6.60; 2]).unwrap().upward();
    let probe = Probe::new(&r);
    let index = |x: u32, y: u32| (y*width+x) as usize;
    let mut reports = Vec::new();
    for actual in [false, true] {
        let strength = if actual { 4. } else { 0.4 };
        for (control, value) in [(Control::EdgeWidth, if actual { 0.01 } else { 0.005 }),
            (Control::ReflectionStrength, strength), (Control::ReflectionRoughness, if actual { 0.06 } else { 0.1 }),
            (Control::BlurQuality, if actual { 3. } else { 2. }),
            (Control::ReflectionExposure, if actual { 5. } else { 0. }),
            (Control::UiBrightness, if actual { 4. } else { 1. }),
            (Control::LightExposure, if actual { 1.5 } else { 0. }),
            (Control::LightAttenuation, if actual { 0.3 } else { 0. }),
            (Control::ReflectionAttenuation, if actual { 2.35 } else { 0. }),
            (Control::Exposure, 0.), (Control::BackgroundBlur, if actual { 0.30 } else { 0. })] {
            edit(&mut r, control, value);
        }
        // Locate the actual direct footprint once per profile; retire both
        // large readbacks before collecting each background A/B pair.
        let first_frame = 1 + u64::from(actual)*4;
        r.update_media_background(9044, first_frame, width, height, &media_at(width, height, |_,_| [0,0,0,255])).unwrap();
        edit(&mut r, Control::ReflectionStrength, 0.);
        r.set_ui_lights(&[]).unwrap();
        let base = probe.draw(&mut r, "topbar footprint: unlit");
        r.set_ui_lights(&[lamp]).unwrap();
        let direct = probe.draw(&mut r, "topbar footprint: direct only");
        let rows: Vec<_> = (0..100).map(|y| (136..184).map(|x| {
            let i = index(x,y); direct.rgba[4*i].saturating_sub(base.rgba[4*i]) as u32
        }).sum::<u32>()).collect();
        let direct_y = (0..100).max_by_key(|&y| rows[y as usize]).unwrap();
        let direct_top = (0..100).find(|&y| rows[y as usize] > 0).unwrap();
        drop((base, direct));
        edit(&mut r, Control::ReflectionStrength, strength);
        // A real corner emitter, aligned to the exact same lip and width,
        // is the reference for both gains. Compare the full measured profile
        // before the tab's display highlight compression.
        let lip = 89.5 - height as f32 * if actual { 0.01 } else { 0.005 };
        let reference = UiLight { id: 9010, center: [100.,lip], viewport,
            color: lamp.color, power: lamp.power, shape: UiLightShape::MountedSegment {
                end: [220.,lip], stroke: 3., plane_z: crate::ui_material::corner_light_plane(
                    crate::scene::GLASS_FRONT_Z, viewport[1]), clip: None } };
        r.set_ui_lights(&[reference]).unwrap();
        let corner = probe.draw(&mut r, "topbar: matched corner emitter");
        let reference_red: Vec<_> = (0..direct_top).map(|y| corner.reflected[index(160,y)][0]).collect();
        drop(corner);
        for (source, label) in ["black", "white", "white-strokes"].into_iter().enumerate() {
            // Font-independent white stems/crossbars; compare across their 8px edge.
            let pixels = media_at(width, height, |x, y| match source {
                0 => [0, 0, 0, 255],
                1 => [255, 255, 255, 255],
                _ if (x % 32 < 8 || y % 48 < 2) && (60..260).contains(&x) => [240, 240, 240, 255],
                _ => [24, 24, 24, 255],
            });
            r.update_media_background(9044, first_frame+1+source as u64, width, height, &pixels).unwrap();
            r.set_ui_lights(&[]).unwrap();
            let unlit = probe.draw(&mut r, "topbar background A: environment only");
            r.set_ui_lights(&[lamp]).unwrap();
            let lit = probe.draw(&mut r, "topbar background B: same environment plus underline");
            let mut shoulder = Vec::new();
            for depth in [2, 3, 4, 5, 8, 12, 16, 24] {
                let y = direct_top-depth; // measured actual direct footprint, not authored XY
                if source == 0 {
                    let raw = reference_red[y as usize];
                    let expected = raw / (1. + 6.9 * raw.sqrt()).powi(2);
                    let measured = lit.reflected[index(160,y)][0];
                    assert!(raw > 0. && (measured - expected).abs() < expected*0.01,
                        "different corner profile {actual} {depth}px: {raw} -> {expected}, got {measured}");
                }
                let mut rgb = [0.; 3];
                let mut reflected = [0.; 3];
                for x in 136..184 {
                    let i = index(x, y);
                    assert_eq!(lit.guide[i][3].floor(), 3003., "warm shoulder at {x},{y}");
                    assert_eq!(lit.guide[i], unlit.guide[i]);
                    for c in 0..3 {
                        rgb[c] += (lit.rgba[4*i+c] as f32-unlit.rgba[4*i+c] as f32)/48.;
                        reflected[c] += (lit.reflected[i][c]-unlit.reflected[i][c])/48.;
                    }
                }
                // Same 3003 plane and depth, well beyond either source endpoint.
                let far = [32, 287].map(|x| {
                    let i = index(x, y);
                    assert_eq!(lit.guide[i][3].floor(), 3003.);
                    (lit.rgba[4*i] as f32-unlit.rgba[4*i] as f32,
                        lit.reflected[i][0]-unlit.reflected[i][0])
                });
                eprintln!("TOPBAR_BACKGROUND actual={actual} {label} inward={depth}px y={y} receiver=3003 resolved_delta={rgb:?} reflected_delta={reflected:?} far_delta={far:?}");
                shoulder.push((depth, rgb, reflected, far));
            }
            for y in 91..95 { for x in 100..220 {
                let i = index(x,y);
                assert_eq!(lit.reflected[i][..3], unlit.reflected[i][..3],
                    "actual={actual} {label}: downward leak at {x},{y}");
            }}
            let mut white_patch_pixels = 0;
            for y in direct_top-5..direct_top { for x in 110..210 {
                let i = index(x,y);
                if lit.rgba[4*i..4*i+3].iter().all(|v| *v >= 250)
                    && unlit.rgba[4*i..4*i+3].iter().any(|v| *v < 245) { white_patch_pixels += 1; }
            }}
            // Compare rendered ink contrast, including the user's blur setting.
            let mut minimum_ink_contrast = 1_f32;
            let mut ink_edges = 0;
            for y in direct_top-5..direct_top-1 { for x in 110..210 {
                let a = 4*index(x,y);
                let b = 4*index(x+8,y);
                let base = unlit.rgba[a] as f32-unlit.rgba[b] as f32;
                if base.abs() >= 40. {
                    let changed = lit.rgba[a] as f32-lit.rgba[b] as f32;
                    minimum_ink_contrast = minimum_ink_contrast.min(changed/base);
                    ink_edges += 1;
                }
            }}
            let row_signal = |frame: &Frame, y| (136..184).map(|x| {
                let i = index(x,y); (frame.reflected[i][0]-unlit.reflected[i][0]).max(0.)
            }).sum::<f32>();
            let peak_y = (0..91).max_by(|&a,&b| row_signal(&lit,a).total_cmp(&row_signal(&lit,b))).unwrap();
            let peak = row_signal(&lit,peak_y);
            let core = &lit.rgba[4*index(160,direct_y)..4*index(160,direct_y)+3];
            eprintln!("TOPBAR_BACKGROUND actual={actual} {label}: direct_y={direct_y} direct_top={direct_top} peak_y={peak_y} peak={peak} white_patches={white_patch_pixels} contrast={minimum_ink_contrast} edges={ink_edges} core={core:?}");
            reports.push((actual, source, shoulder, peak_y.abs_diff(direct_y), white_patch_pixels,
                minimum_ink_contrast, ink_edges, core.to_vec(), peak));
        }
    }
    // Emit all profiles before asserting; retain scalar reports, never Frames.
    finish_hardware_fixture(&r, &errors);
    for (actual, source, shoulder, separation, white, contrast, edges, core, peak) in &reports {
        assert_eq!(*white, 0, "actual={actual} source={source}: clipped ink");
        assert!(*peak > 0.0001 && *separation <= 2, "actual={actual} source={source}: detached band");
        if *source == 2 { assert!(*edges >= 8 && *contrast >= 0.9, "actual={actual}: ink contrast={contrast}, edges={edges}"); }
        if *actual && *source == 1 { assert!(core[0] >= core[1].saturating_add(8)
            && core[1] >= core[2].saturating_add(8), "white background erased orange core: {core:?}"); }
        if *source == 0 {
            for (depth, rgb, reflected, far) in shoulder {
                // The default profile follows the corner reference above;
                // the high-EV profile must also stay visible well beyond the core.
                if *actual {
                    let minimum = match depth { 8 => 22., 12 => 14., 16 => 9., _ => 2. };
                    assert!(rgb[0] >= minimum, "missing warm shoulder {depth}px: {rgb:?}");
                }
                assert!(rgb[0] > rgb[1] && rgb[1] >= rgb[2] && reflected[0] > 0.0001);
                assert!(far.iter().all(|&(red, reflection)| red < rgb[0]*0.35 && reflection < reflected[0]*0.35),
                    "actual={actual}: endpoint spread at {depth}px: center={rgb:?}/{reflected:?}, far={far:?}");
            }
            for pair in shoulder.windows(2) {
                assert!(pair[1].1[0] <= pair[0].1[0] + 1.,
                    "actual={actual}: inward shoulder grew: {pair:?}");
            }
        }
    }
    // Retain only tiny scalar reports, with binary16 subtraction tolerance.
    for profile in reports.chunks_exact(3) { for other in &profile[1..] { for depth in 0..8 { for c in 0..3 {
        let black = profile[0].2[depth].2[c];
        assert!((black-other.2[depth].2[c]).abs() < 0.002_f32.max(black.abs()*0.002),
            "actual={}: background multiplied lamp at {depth}/{c}", profile[0].0);
    }}}}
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
    r.render_into_with_local_replays(false, false,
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
    // Hold the real wall, actualTopbar crop and lamp fixed; only replay ink
    // changes. Compare separated T/R, then move the lamp to identify its R.
    for (control, value) in [(Control::GlassReflections, 1.), (Control::UiLights, 1.),
        (Control::ReflectionStrength, 4.), (Control::ReflectionExposure, 5.),
        (Control::ReflectionRoughness, 0.05), (Control::UiBrightness, 4.),
        (Control::LightExposure, 1.5), (Control::LightAttenuation, 0.3),
        (Control::ReflectionAttenuation, 2.35), (Control::EdgeWidth, 0.01),
        (Control::Exposure, 0.), (Control::BackgroundBlur, 0.30)] { edit(&mut r, control, value); }
    let replay = |r: &mut Renderer, ink| {
        r.render_into_with_local_replays(false, false,
            &probe.target, &probe.view, None, Some(topbar), |encoder, source| {
                let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: source, resolve_target: None, depth_slice: None,
                        ops: wgpu::Operations { load: wgpu::LoadOp::Clear(ink),
                            store: wgpu::StoreOp::Store },
                    })], ..Default::default()
                });
                Ok(())
            }).unwrap();
        assert!(r.had_transcript_source(), "actualTopbar high-EV replay was retired");
        let raw = readback(r, 48*n, |encoder, dst| {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&probe.unpack);
            pass.set_bind_group(0, &probe.inputs, &[]);
            pass.dispatch_workgroups(WIDTH.div_ceil(8), HEIGHT.div_ceil(8), 1);
            drop(pass);
            encoder.copy_buffer_to_buffer(&probe.unpacked, 0, dst, 0, (48*n) as u64);
        });
        assert_eq!(lane(&raw[16*at(14,7)..], 3), 3003.+20./256., "actualTopbar owner");
        raw.chunks_exact(16).map(|p| std::array::from_fn::<_, 4, _>(|c| lane(p, c)))
            .collect::<Vec<_>>()
    };
    let lamp = |x| UiLight::graded_segment(9044, [x,13.], [x+8.,13.], VIEWPORT,
        [1.,0.23,0.025], 2., [1.65;2]).unwrap().upward();
    r.set_ui_lights(&[lamp(12.)]).unwrap();
    let dark = replay(&mut r, wgpu::Color::BLACK);
    let white = replay(&mut r, wgpu::Color::WHITE);
    assert_eq!(&dark[..n], &white[..n], "ink changed same-frame owner/dedup");
    let mut transmission_delta = 0.;
    let mut receivers = Vec::new();
    for i in 0..n {
        if white[i][3].floor() != 3003. { continue; }
        receivers.push(i);
        assert_eq!(dark[2*n+i], white[2*n+i], "replay ink amplified topbar R at {i}");
        // HDR stores T+R; subtract the independently stored reflection plane.
        for c in 0..3 {
            transmission_delta += (white[n+i][c]-white[2*n+i][c])
                - (dark[n+i][c]-dark[2*n+i][c]);
        }
    }
    assert!(receivers.len() > 100 && transmission_delta > 1.,
        "actualTopbar replay failed to change T: receivers={}, delta={transmission_delta}", receivers.len());
    r.set_ui_lights(&[lamp(60.)]).unwrap();
    let moved = replay(&mut r, wgpu::Color::WHITE);
    assert_eq!(&white[..n], &moved[..n], "moving lamp changed same-frame owner/dedup");
    let lamp_delta: f32 = receivers.iter().flat_map(|&i| (0..3).map(move |c| (i,c)))
        .map(|(i,c)| (moved[2*n+i][c]-white[2*n+i][c]).abs()).sum();
    assert!(lamp_delta > 0.001, "actualTopbar R ignored lamp position: delta={lamp_delta}");
    finish_hardware_fixture(&r, &errors);
}
