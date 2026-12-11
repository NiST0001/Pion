// Include as a CHILD of renderer::tests::lens_preview:
// mod reflection_color { include!("lens_reflection_color_gpu_tests.rs"); }
// Explicit hardware-only readbacks; parent fixture owns device completion.
use super::{edit, media_at, Frame, Probe, FORMAT};
use crate::{
    glass_surface::{ChatGlassSurface, GlassSurface},
    panel::{Control, PanelEdit},
    renderer::{tests::{finish_hardware_fixture, lens_hardware_fixture_with_options}, RenderOptions, Renderer},
    ui_material::{UiLight, UiLightShape},
};

const WIDTH: u32 = 480;
const HEIGHT: u32 = 240;
fn at(x: u32, y: u32) -> usize { (y * WIDTH + x) as usize }
fn surface(x: f32, y: f32, width: f32, height: f32, cut: f32) -> GlassSurface {
    GlassSurface { x, y, width, height, corner_radius: cut,
        viewport_width: WIDTH as f32, viewport_height: HEIGHT as f32 }
}
fn setup(r: &mut Renderer) {
    r.resize(WIDTH, HEIGHT).unwrap();
    r.set_oneiron_ui(true).unwrap();
    r.set_glass_panels(None, None).unwrap();
    r.set_glass_surface(surface(180., 130., 280., 90., 20.)).unwrap();
    let card = surface(24., 35., 130., 54., 9.);
    r.set_oneiron_layout_glass(&[], &[], &[ChatGlassSurface {
        surface: card, clip: [24., 35., 154., 89.],
    }]).unwrap();
    r.set_ui_lights(&[]).unwrap();
    for (control, value) in [
        (Control::Glass, 1.), (Control::GlassBrightness, 1.),
        (Control::Opacity, 0.), (Control::ReflectionStrength, 0.4),
        (Control::ReflectionRoughness, 0.1), (Control::BackgroundBlur, 0.),
        (Control::GlassDispersion, 0.), (Control::AntiAlias, 0.),
        (Control::Sharpen, 0.), (Control::Exposure, 0.), (Control::EdgeWidth, 0.005),
    ] { edit(r, control, value); }
}
fn finite(f: &Frame) {
    assert_eq!(f.rgba.len(), (WIDTH * HEIGHT * 4) as usize);
    for data in [&f.hdr, &f.guide, &f.reflected] {
        assert_eq!(data.len(), (WIDTH * HEIGHT) as usize);
        assert!(data.iter().flatten().all(|v| v.is_finite()));
    }
}
fn no_reflection(f: &Frame) {
    assert!(f.reflected.iter().all(|p| p[..3] == [0.; 3]));
}
fn same_transmission(a: &Frame, b: &Frame) {
    for i in 0..a.hdr.len() { for c in 0..3 {
        // HDR stores transmission + reflection in half precision. Recover the
        // former with the independently read reflection attachment. At HDR
        // highlights the binary16 ULP exceeds 0.001; budget precisely half an
        // ULP per stored operand, rather than a fixed absolute tolerance.
        let ulp = |v: f32| (v.abs().log2().floor() - 10.).exp2().max(2.0_f32.powi(-24));
        let av = a.hdr[i][c] - a.reflected[i][c];
        let bv = b.hdr[i][c] - b.reflected[i][c];
        let rounding = 0.5 * (ulp(a.hdr[i][c]) + ulp(a.reflected[i][c])
            + ulp(b.hdr[i][c]) + ulp(b.reflected[i][c])) + 0.000002;
        assert!((av-bv).abs() <= rounding, "transmission changed at {i}, channel {c}: {av} / {bv}, storage bound {rounding}");
    }}
}
fn reflections(r: &mut Renderer, enabled: bool) {
    if let Some(job) = r.prepare_reflections(enabled).unwrap() {
        let ready = std::thread::spawn(move || job.run()).join().unwrap().unwrap();
        assert!(r.complete_reflections(ready, enabled).unwrap());
    }
    r.apply_panel_edit(PanelEdit::scalar(Control::GlassReflections, if enabled { 1. } else { 0. })).unwrap();
    assert_eq!(r.render_options().glass_reflections, enabled);
}

#[test]
#[ignore = "explicit headless screen-glass readback on a hardware Vulkan GPU"]
fn screen_unlit_rgb_environment_and_exact_reflection_bypasses() {
    let (_, mut r, errors) = lens_hardware_fixture_with_options(FORMAT,
        RenderOptions { glass_reflections: true, ui_lights: false, ..Default::default() });
    setup(&mut r);
    let probe = Probe::new(&r);
    // Each source has exactly one live primary. This catches luminance-only,
    // lamp-only, channel-swapped and constant-white environment approximations.
    for channel in 0..3 {
        let mut primary = [0, 0, 0, 255];
        primary[channel] = 192;
        r.update_media_background(1, channel as u64 + 1, WIDTH, HEIGHT,
            &media_at(WIDTH, HEIGHT, |_, _| primary)).unwrap();
        let on = probe.draw(&mut r, "RGB environment without emitters");
        finite(&on);
        let plane = at(310, 175);
        assert_eq!(on.guide[plane][3].floor(), 3000.);
        assert!(on.reflected[plane][channel] > 0.00001,
            "primary {channel} missing on unlit flat glass: {:?}", on.reflected[plane]);
        let mut edge_witnesses = 0;
        for (i, guide) in on.guide.iter().enumerate() {
            if guide[3].floor() == 3000. && guide[..2] != [0., 0.] {
                if on.reflected[i][channel] > 0.00001 { edge_witnesses += 1; }
                for other in 0..3 {
                    if other != channel {
                        assert!(on.reflected[i][other].abs() < 0.000001,
                            "primary {channel} leaked into {other} at {i}");
                    }
                }
            }
        }
        assert!(edge_witnesses > 20, "primary {channel} missing along real bevel");
        // Toggle and strength bypass use identical sources, geometry and Probe.
        reflections(&mut r, false);
        let off = probe.draw(&mut r, "RGB environment reflection toggle off");
        no_reflection(&off);
        reflections(&mut r, true);
        edit(&mut r, Control::ReflectionStrength, 0.);
        let zero = probe.draw(&mut r, "RGB environment exact strength zero");
        no_reflection(&zero);
        assert_eq!(zero.bytes, off.bytes, "zero strength diverged from disabled recipe");
        assert_eq!(on.guide, off.guide);
        same_transmission(&on, &off);
        edit(&mut r, Control::ReflectionStrength, 0.4);
        assert_eq!(probe.draw(&mut r, "RGB environment restored").bytes, on.bytes);
    }
    finish_hardware_fixture(&r, &errors);
}

// The production logical corner dimensions/colors, with ordinary card segments
// and Composer's independently seated brackets. No optical shader math here.
fn corners(s: GlassSurface, first_id: u64, composer: bool) -> Vec<UiLight> {
    let (x, y, w, h, c) = (s.x, s.y, s.width, s.height, s.corner_radius);
    [([x, y+c], [x+c, y]), ([x+w-c, y], [x+w, y+c]),
        ([x+w, y+h-c], [x+w-c, y+h]), ([x+c, y+h], [x, y+h-c])]
        .into_iter().enumerate().map(|(i, (center, end))| UiLight {
            id: first_id + i as u64, center, viewport: [WIDTH as f32, HEIGHT as f32],
            color: [1., 0.23, 0.025], power: 1.65,
            shape: if composer { UiLightShape::ComposerCorner { end, stroke: 1.8, clip: None } }
                else { UiLightShape::Segment { end, stroke: 1.8 } },
        }).collect()
}

fn check_corner_lobe(lit: &Frame, unlit: &Frame, s: GlassSurface, label: &str) {
    // Read the upper-left cut on three parallel inward tracks. Locate support
    // from rendered pixels, allowing the actual lamp-plane depth to move it.
    let c = s.corner_radius;
    let signal = |x: i32, y: i32| {
        if x < 0 || y < 0 || x >= WIDTH as i32 || y >= HEIGHT as i32 { return 0.; }
        let i = at(x as u32, y as u32);
        (lit.reflected[i][0] - unlit.reflected[i][0]).max(0.)
    };
    let mut inward_witness = false;
    for tangent in [-2., 0., 2.] {
        let samples: Vec<_> = (-3..25).map(|depth| {
            let x = (s.x + c*0.5 + depth as f32 + tangent).round() as i32;
            let y = (s.y + c*0.5 + depth as f32 - tangent).round() as i32;
            signal(x, y)
        }).collect();
        let peak = samples.iter().copied().fold(0., f32::max);
        eprintln!("REFLECTION {label} track={tangent} peak={peak:.6} inward={:.6}", samples[7]);
        assert!(peak > 0.0001, "{label}: corner track {tangent} has no reflected core");
        // Consecutive interior pixels must carry a shoulder, not isolated sparks.
        inward_witness |= (5..samples.len()-2).any(|i|
            samples[i..i+3].iter().all(|v| *v > peak * 0.01));
        for i in 1..samples.len()-1 {
            assert!(!(samples[i-1] > peak*0.15 && samples[i+1] > peak*0.15 && samples[i] < peak*0.01),
                "{label}: hard hole inside the reflected lobe at sample {i}");
        }
    }
    assert!(inward_witness, "{label}: cut reflection has no continuous inward shoulder");
    // A finite diagonal must retain a slanted footprint. Measure covariance of
    // the bright support inside the real top-left glass, not its source AABB.
    let radius = (c + 22.).ceil() as i32;
    let mut points = Vec::new();
    let mut peak = 0_f32;
    for dy in 0..radius { for dx in 0..radius {
        let x = s.x as i32 + dx; let y = s.y as i32 + dy;
        let value = signal(x, y);
        peak = peak.max(value);
        points.push((dx as f32, dy as f32, value));
    }}
    let bright: Vec<_> = points.into_iter().filter(|p| p.2 > peak * 0.3).collect();
    assert!(bright.len() >= 4, "{label}: finite diagonal witness too small");
    let n = bright.len() as f32;
    let mx = bright.iter().map(|p| p.0).sum::<f32>() / n;
    let my = bright.iter().map(|p| p.1).sum::<f32>() / n;
    let covariance = bright.iter().map(|p| (p.0-mx)*(p.1-my)).sum::<f32>();
    let vx = bright.iter().map(|p| (p.0-mx).powi(2)).sum::<f32>();
    let vy = bright.iter().map(|p| (p.1-my).powi(2)).sum::<f32>();
    assert!(covariance < -0.1 * (vx*vy).sqrt(),
        "{label}: diagonal reflection became an axis-aligned fill: covariance={covariance}, variances={vx},{vy}");
}

// Quantitative visual guardrails, sampled from the actual renderer attachments.
// A 2% linear-red core is visible on the dark fixture; one linear-red unit at
// maximum gives genuine HDR headroom. Display gains are measured in encoded
// 8-bit levels over several pixels, avoiding a single hot-pixel witness.
#[derive(Debug)]
struct CornerContrast {
    core: f32,
    shoulder: f32,
    tail: f32,
    display_gain: i32,
}
fn corner_contrast(f: &Frame, dark: &Frame, s: GlassSurface) -> CornerContrast {
    let signal = |x: u32, y: u32| {
        let i = at(x, y);
        (f.reflected[i][0] - dark.reflected[i][0]).max(0.)
    };
    let radius = (s.corner_radius + 22.) as u32;
    let mut pixels = Vec::new();
    for dy in 0..radius { for dx in 0..radius {
        let (x, y) = (s.x as u32 + dx, s.y as u32 + dy);
        pixels.push((x, y, signal(x, y)));
    }}
    pixels.sort_by(|a, b| b.2.total_cmp(&a.2));
    let core = pixels[..4].iter().map(|p| p.2).sum::<f32>() / 4.;
    // Follow an inward diagonal from the measured bright-core centroid. This
    // follows actual lamp-plane placement instead of reproducing shader math.
    let x = pixels[..4].iter().map(|p| p.0 as f32).sum::<f32>() / 4.;
    let y = pixels[..4].iter().map(|p| p.1 as f32).sum::<f32>() / 4.;
    let samples: Vec<_> = (0..16).map(|d| signal(
        x.round() as u32 + d, y.round() as u32 + d)).collect();
    let shoulder = samples[3..7].iter().sum::<f32>() / 4.;
    let tail = samples[12..16].iter().sum::<f32>() / 4.;
    let mut gains: Vec<_> = pixels.iter().map(|p| {
        let i = 4 * at(p.0, p.1);
        // FORMAT is RGBA. Same-light/zero-reflection references preserve direct
        // lamps; measuring the four largest display deltas also avoids counting
        // an HDR core hidden behind an already saturated direct lamp.
        f.rgba[i] as i32 - dark.rgba[i] as i32
    }).collect();
    gains.sort_unstable_by(|a, b| b.cmp(a));
    let display_gain = gains[..4].iter().sum::<i32>() / 4;
    CornerContrast { core, shoulder, tail, display_gain }
}

#[test]
#[ignore = "explicit headless screen-glass readback on a hardware Vulkan GPU"]
fn screen_corner_reflection_has_visual_contrast_and_control_headroom() {
    let (_, mut r, errors) = lens_hardware_fixture_with_options(FORMAT,
        RenderOptions { glass_reflections: true, ui_lights: true, ..Default::default() });
    setup(&mut r);
    r.update_media_background(1, 1, WIDTH, HEIGHT,
        &media_at(WIDTH, HEIGHT, |_, _| [16, 16, 16, 255])).unwrap();
    let composer = surface(180., 130., 280., 90., 20.);
    let card = surface(24., 35., 130., 54., 9.);
    let mut lamps = corners(composer, 900, true);
    lamps.extend(corners(card, 910, false));
    r.set_ui_lights(&lamps).unwrap();
    let probe = Probe::new(&r);
    // Reference retains identical direct lamps and transmission. Only reflected
    // light changes, so a bright direct lamp cannot satisfy the display test.
    edit(&mut r, Control::ReflectionStrength, 0.);
    let zero = probe.draw(&mut r, "visual contrast zero-reflection reference");
    edit(&mut r, Control::ReflectionStrength, 0.4);
    let ordinary = probe.draw(&mut r, "visual contrast default controls");
    edit(&mut r, Control::ReflectionStrength, 4.);
    let strong = probe.draw(&mut r, "visual contrast reflection strength four");
    edit(&mut r, Control::UiBrightness, 4.);
    let maximum = probe.draw(&mut r, "visual contrast both controls four");
    edit(&mut r, Control::ReflectionStrength, 0.);
    let bright_zero = probe.draw(&mut r, "visual contrast bright direct lamps only");
    for f in [&zero, &ordinary, &strong, &maximum, &bright_zero] { finite(f); }
    no_reflection(&zero);
    no_reflection(&bright_zero);
    same_transmission(&ordinary, &zero);
    same_transmission(&strong, &zero);
    same_transmission(&maximum, &bright_zero);
    let metrics: Vec<_> = [("Composer", composer), ("card", card)].into_iter().map(|(label, s)| {
        let a = corner_contrast(&ordinary, &zero, s);
        let b = corner_contrast(&strong, &zero, s);
        let c = corner_contrast(&maximum, &bright_zero, s);
        eprintln!("REFLECTION_CONTRAST {label}: default={a:?} strength4={b:?} both4={c:?}");
        (label, a, b, c)
    }).collect();
    // Finish and print every fixture before asserting: a failing baseline still
    // records both production corner types and all control combinations.
    finish_hardware_fixture(&r, &errors);
    for (label, a, b, c) in metrics {
        assert!(a.core >= 0.02, "{label}: default reflection needs a visibly bright core: {a:?}");
        assert!(a.shoulder > a.core * 0.02 && a.shoulder < a.core * 0.5,
            "{label}: shoulder must be continuous and visibly weaker than core: {a:?}");
        assert!(a.tail < a.shoulder, "{label}: lobe must decay toward interior: {a:?}");
        assert!(b.core > a.core * 4., "{label}: strength control lost useful range: {a:?} -> {b:?}");
        assert!(c.core > b.core * 2., "{label}: light brightness lost useful range: {b:?} -> {c:?}");
        assert!(c.core >= 1., "{label}: maximum reflection lacks meaningful HDR headroom: {c:?}");
        assert!(a.display_gain >= 8 && b.display_gain >= a.display_gain + 12,
            "{label}: strength control needs visible display gain: {a:?} -> {b:?}");
        assert!(c.display_gain >= b.display_gain + 8 && c.display_gain >= 32,
            "{label}: maximum light brightness needs visible display gain: {b:?} -> {c:?}");
    }
}

fn optional_ppm(f: &Frame) {
    let Some(path) = std::env::var_os("PION_TEST_GLASS_PPM_DIR") else { return; };
    let path = std::path::PathBuf::from(path);
    assert!(path.is_absolute(), "PION_TEST_GLASS_PPM_DIR must be an explicit absolute NEW directory");
    // create_dir and write_ppm(create_new) deliberately refuse existing targets.
    let mut directory = std::fs::DirBuilder::new();
    #[cfg(unix)] {
        use std::os::unix::fs::DirBuilderExt;
        directory.mode(0o700);
    }
    directory.create(&path).expect("create private new glass capture directory");
    let after: Vec<_> = f.rgba.chunks_exact(4).flat_map(|p| p[..3].iter().copied()).collect();
    let reflection: Vec<_> = f.reflected.iter().flat_map(|p| p[..3].iter().map(|v|
        (pion_ui::color::linear_to_srgb(v.clamp(0., 1.)) * 255.).round() as u8)).collect();
    crate::capture::write_ppm(&path.join("after.ppm"), WIDTH, HEIGHT, &after, FORMAT, 1).unwrap();
    crate::capture::write_ppm(&path.join("reflection.ppm"), WIDTH, HEIGHT, &reflection, FORMAT, 1).unwrap();
}

#[test]
#[ignore = "explicit headless screen-glass readback on a hardware Vulkan GPU"]
fn screen_large_chamfer_composer_and_card_keep_finite_continuous_reflection() {
    let (_, mut r, errors) = lens_hardware_fixture_with_options(FORMAT,
        RenderOptions { glass_reflections: true, ui_lights: true, ..Default::default() });
    setup(&mut r);
    // Dim colored tiles reveal missing transmission while leaving lamp support
    // measurable by subtraction from the exact same unlit frame.
    r.update_media_background(1, 1, WIDTH, HEIGHT, &media_at(WIDTH, HEIGHT, |x, y|
        match (x / 40 + y / 40) % 3 {
            0 => [72, 16, 16, 255], 1 => [16, 72, 16, 255], _ => [16, 16, 72, 255],
        })).unwrap();
    let probe = Probe::new(&r);
    let unlit = probe.draw(&mut r, "large colored background without emitters");
    finite(&unlit);
    let composer = surface(180., 130., 280., 90., 20.);
    let card = surface(24., 35., 130., 54., 9.);
    let mut lamps = corners(composer, 900, true);
    lamps.extend(corners(card, 910, false));
    r.set_ui_lights(&lamps).unwrap();
    let lit = probe.draw(&mut r, "default roughness Composer and session card corners");
    finite(&lit);
    assert_eq!(lit.guide, unlit.guide);
    same_transmission(&lit, &unlit);
    optional_ppm(&lit);
    check_corner_lobe(&lit, &unlit, composer, "Composer 20px cut");
    check_corner_lobe(&lit, &unlit, card, "session card 9px cut");
    // Air and deep flat glass retain the same source identity; zero-light
    // roundtrip additionally catches stale lamp tables/cached optical outputs.
    for (x, y) in [(0, 0), (479, 239), (310, 175), (90, 62)] {
        let i = at(x, y);
        assert!(unlit.hdr[i][..3].iter().sum::<f32>() > 0.001,
            "unlit source disappeared at {x},{y}");
    }
    r.set_ui_lights(&[]).unwrap();
    assert_eq!(probe.draw(&mut r, "large lamp removal exact restoration").bytes, unlit.bytes);
    finish_hardware_fixture(&r, &errors);
}
