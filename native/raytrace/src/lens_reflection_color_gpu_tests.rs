// Include as a CHILD of renderer::tests::lens_preview:
// mod reflection_color { include!("lens_reflection_color_gpu_tests.rs"); }
// Explicit hardware-only readbacks; parent fixture owns device completion.
use super::{edit, media_at, Frame, Probe, FORMAT};
use crate::{
    glass_surface::{ChatGlassSurface, GlassSurface},
    panel::{Control, PanelEdit},
    renderer::{tests::{finish_hardware_fixture, lens_hardware_fixture_with_options}, RenderOptions, Renderer},
    ui_material::{UiEmission, UiLight, UiLightShape, UiMaterialSnapshot},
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
    // Measure gains relative to neutral light and reflection, independent of the installation preset.
    for (control, value) in [
        (Control::UiBrightness, 1.), (Control::ReflectionExposure, 0.), (Control::ReflectionAttenuation, 0.),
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
fn model_glass_transmits_without_tint_and_reverses_the_optical_normal_without_lamps() {
    use crate::glass_surface::GlassPose;
    let (_, mut r, errors) = lens_hardware_fixture_with_options(FORMAT,
        RenderOptions { glass_reflections: false, ui_lights: false, ..Default::default() });
    setup(&mut r);
    r.set_composer_visible(false);
    r.update_media_background(77, 1, WIDTH, HEIGHT,
        &media_at(WIDTH, HEIGHT, |_, _| [14, 14, 14, 255])).unwrap();
    let probe = Probe::new(&r);
    let card = ChatGlassSurface { surface: surface(180., 60., 120., 120., 10.), clip: [0., 0., 480., 240.] };
    let hidden = ChatGlassSurface { clip: [0., 0., 120., 120.], ..card };
    let mut draw = |pose| {
        r.set_posed_layout_glass(&[], &[], &[(hidden, 0.36, false), (card, 0.36, false)], &[], &[],
            &[(card, pose)]).unwrap();
        probe.draw(&mut r, "pointer glass")
    };
    let flat = GlassPose::new([0.; 2], 0., true);
    let idle = draw(flat);
    let left = draw(GlassPose::new([-1., 0.], 1., true));
    let right = draw(GlassPose::new([1., 0.], 1., true));
    let restored = draw(flat);
    let center = at(240, 120);
    let wall = idle.hdr[at(130, 120)][0];
    for c in 0..3 { assert!((idle.hdr[center][c] - wall).abs() < 0.0001); }
    assert!(left.guide[center][0] < -0.15 && right.guide[center][0] > 0.15);
    assert!(left.hdr[at(205, 120)][0] > right.hdr[at(205, 120)][0]);
    assert_eq!(idle.hdr, restored.hdr);
    assert_eq!(idle.guide, restored.guide);
    finish_hardware_fixture(&r, &errors);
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

#[test]
#[ignore = "explicit headless screen-glass readback on a hardware Vulkan GPU"]
fn divider_arrow_reflection_reaches_neighbors_and_corner_glints_follow_the_rim() {
    let (_, mut r, errors) = lens_hardware_fixture_with_options(FORMAT,
        RenderOptions { glass_reflections: true, ui_lights: true, ..Default::default() });
    setup(&mut r);
    r.set_composer_visible(false);
    r.update_media_background(77, 1, WIDTH, HEIGHT,
        &media_at(WIDTH, HEIGHT, |_, _| [14, 14, 14, 255])).unwrap();
    let probe = Probe::new(&r);
    // Exercise the global setting both below and beyond the geometric roll cap.
    for (horizontal, width) in [false, true].into_iter().flat_map(|h| [0.005, 0.02, 0.033].map(|w| (h, w))) {
        edit(&mut r, Control::EdgeWidth, width);
        let face = if horizontal { surface(80., 113., 320., 14., 1.5) }
            else { surface(232., 20., 16., 200., 1.5) };
        let neighbors = if horizontal {
            [surface(80., 45., 320., 62., 6.), surface(80., 133., 320., 62., 6.)]
        } else {
            [surface(100., 20., 126., 200., 6.), surface(254., 20., 126., 200., 6.)]
        };
        let patch = |surface| ChatGlassSurface { surface, clip: [0., 0., WIDTH as f32, HEIGHT as f32] };
        r.set_workspace_layout_glass(&neighbors.map(patch), &[patch(face)], &[], &[], &[]).unwrap();
        // Separate the pale environment glint from the colored lamp on the
        // same glass. The peak position must be checked across the strip.
        let axis_pixel = |inset: u32, along: u32| if horizontal { at(along, 113+inset) } else { at(232+inset, along) };
        let span = if horizontal { 14 } else { 16 };
        r.set_ui_lights(&[]).unwrap();
        let wall = probe.draw(&mut r, "divider: environment");
        let white: Vec<_> = (0..span).map(|i| wall.reflected[axis_pixel(i, 120)][0]).collect();
        let normals: Vec<_> = (0..span).map(|i| wall.guide[axis_pixel(i, 120)][usize::from(horizontal)]).collect();
        for i in 0..span as usize / 2 {
            let j = span as usize - 1 - i;
            assert!((normals[i] + normals[j]).abs() < 0.0001);
            assert!((white[i] - white[j]).abs() < 0.000001);
        }
        let flat = (0..span).filter(|&i| wall.guide[axis_pixel(i, 120)][..2] == [0., 0.]).count();
        let roll = (2. * width * HEIGHT as f32).min(span as f32 * 0.25);
        assert!((flat as f32 - (span as f32 - 2. * roll)).abs() <= 1.,
            "unexpected bevel: {face:?}, {width}, {flat}");
        for side in 0..2 {
            let pane = if horizontal { surface(152., if side == 0 { 35. } else { 151. }, 132., 54., 9.) }
                else { surface(if side == 0 { 76. } else { 272. }, 92., 132., 54., 9.) };
            r.set_ui_lights(&corners(pane, 12640, false)).unwrap();
            let card = probe.draw(&mut r, "divider: corner lights");
            let orange: Vec<_> = (0..span).map(|i| (35..210).map(|along| {
                let j = axis_pixel(i, along);
                card.reflected[j][0] - wall.reflected[j][0]
            }).fold(0., f32::max)).collect();
            let edge = if side == 0 { 0 } else { span as usize - 1 };
            let half = span as usize / 2;
            assert_eq!(white[edge], white[side*half..(side+1)*half].iter().copied().fold(0., f32::max));
            assert!(orange[edge] > 0.001 && orange[edge] == orange.iter().copied().fold(0., f32::max),
                "misaligned glint: horizontal={horizontal} edge={edge} white={white:?} orange={orange:?}");
        }
        let point = |along: f32, across: f32| if horizontal { [240. + across, 120. + along] }
            else { [240. + along, 120. + across] };
        let tip = point(2.5, 0.);
        let arms: Vec<_> = [-3.75, 3.75].into_iter().enumerate().map(|(i, across)| UiLight {
            id: 12500 + i as u64, center: tip, viewport: [WIDTH as f32, HEIGHT as f32],
            color: [1., 0.035, 0.025], power: 0.275,
            shape: UiLightShape::MountedSegment { end: point(-2.5, across), stroke: 1.4,
                plane_z: crate::ui_material::corner_light_plane(crate::scene::GLASS_FRONT_Z, HEIGHT as f32), clip: None },
        }.clipped_to(match (horizontal, i) {
            (true, 0) => [0., 0., 240., 240.],
            (false, 0) => [0., 0., 480., 120.],
            (true, _) => [240., 0., 480., 240.],
            (false, _) => [0., 120., 480., 240.],
        }).unwrap()).collect();
        let bright: Vec<_> = arms.iter().map(|&lamp| UiLight { power: 0.55, ..lamp }).collect();
        r.set_ui_lights(&bright).unwrap();
        let previous = probe.draw(&mut r, "divider: former arrow power");
        r.set_ui_lights(&arms).unwrap();
        let arrow = probe.draw(&mut r, "divider: shared arrow mount");
        finite(&arrow);
        reflections(&mut r, false);
        let direct = probe.draw(&mut r, "divider: direct light only");
        reflections(&mut r, true);
        no_reflection(&direct);
        // Exclude the arrow, outline and both GPUI glow strokes. Check each
        // neighboring receiver separately, including the final resolved image.
        for pane in [face, neighbors[0], neighbors[1]] {
            let mut peak = 0.0_f32;
            let mut visible = 0;
            for y in pane.y as u32..(pane.y + pane.height) as u32 {
                for x in pane.x as u32..(pane.x + pane.width) as u32 {
                    let across = if horizontal { (x as f32 + 0.5 - 240.).abs() } else { (y as f32 + 0.5 - 120.).abs() };
                    let along = if horizontal { (y as f32 + 0.5 - 120.).abs() } else { (x as f32 + 0.5 - 240.).abs() };
                    if along < 6. && across < 7.5 { continue; }
                    let j = at(x,y);
                    let red = arrow.reflected[j][0] - wall.reflected[j][0];
                    peak = peak.max(red);
                    let old_red = previous.reflected[j][0] - wall.reflected[j][0];
                    if old_red > 0.0005 {
                        assert!((red / old_red - 0.5).abs() < 0.002);
                        if arrow.rgba[4*j] > wall.rgba[4*j] && arrow.rgba[4*j] > direct.rgba[4*j] { visible += 1; }
                    }
                }
            }
            assert!(visible > 0, "missing red reflection outside the glyph: {pane:?}, width={width}, peak={peak}");
        }
    }
    // Off-center at 125% DPI. Compare the actual display on a mirrored,
    // high-contrast background, with AA, sharpening and dispersion enabled.
    r.set_ui_lights(&[]).unwrap();
    for (control, value) in [(Control::AntiAlias, 1.), (Control::Sharpen, 2.),
        (Control::GlassDispersion, 0.5), (Control::EdgeWidth, 0.02)] { edit(&mut r, control, value); }
    let mut face = surface(99.2, 16., 16., 160., 1.5);
    face.viewport_width /= 1.25;
    face.viewport_height /= 1.25;
    let strip = ChatGlassSurface { surface: face, clip: [99.2, 16., 115.2, 176.] };
    r.set_workspace_layout_glass(&[], &[strip], &[], &[], &[]).unwrap();
    r.update_media_background(77, 2, WIDTH, HEIGHT, &media_at(WIDTH, HEIGHT, |x, _| {
        let distance = (x as i32 * 2 + 1 - 268).unsigned_abs();
        let v = if distance < 15 { 220 } else { 35 };
        [v, v, v, 255]
    })).unwrap();
    let mirrored = probe.draw(&mut r, "divider: fractional DPI mirror");
    for channel in 0..3 {
        let row: Vec<_> = (124..144).map(|x| mirrored.rgba[4 * at(x, 120) + channel]).collect();
        assert!(row[2] > row[0] && row[2] < row[9], "missing bevel: {row:?}");
        for i in 0..10 {
            assert!(row[i].abs_diff(row[19 - i]) <= 1, "{row:?}");
        }
    }
    finish_hardware_fixture(&r, &errors);
}

// The production logical corner dimensions/colors and shared mounting policy.
// Cards retain their emitting clip; Composer retains its unclipped brackets.
fn corners(s: GlassSurface, first_id: u64, composer: bool) -> Vec<UiLight> {
    let (x, y, w, h, c) = (s.x, s.y, s.width, s.height, s.corner_radius);
    [([x, y+c], [x+c, y]), ([x+w-c, y], [x+w, y+c]),
        ([x+w, y+h-c], [x+w-c, y+h]), ([x+c, y+h], [x, y+h-c])]
        .into_iter().enumerate().filter_map(|(i, (center, end))| {
            let light = UiLight {
                id: first_id + i as u64, center, viewport: [s.viewport_width, s.viewport_height],
                color: [1., 0.23, 0.025], power: 1.65,
                shape: UiLightShape::MountedSegment { end, stroke: 1.8,
                    plane_z: crate::ui_material::corner_light_plane(
                        crate::scene::GLASS_FRONT_Z, s.viewport_height), clip: None },
            };
            if composer { Some(light) } else { light.clipped_to([x, y, x+w, y+h]) }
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
        // A contact-mounted lamp can have a subpixel rough footprint. Require
        // connected finite support at the actual cut, rather than a mandatory
        // broad interior shoulder several pixels away from its real plane.
        inward_witness |= samples.windows(2).any(|pair| pair.iter().all(|v| *v > peak * 0.01));
        for i in 1..samples.len()-1 {
            assert!(!(samples[i-1] > peak*0.15 && samples[i+1] > peak*0.15 && samples[i] < peak*0.01),
                "{label}: hard hole inside the reflected lobe at sample {i}");
        }
    }
    assert!(inward_witness, "{label}: cut reflection has no connected finite support");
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
        // Shallow mounts deliberately remove the old independently bright
        // shoulder. The single profile must still decay away from its core.
        assert!(a.shoulder > 0. && a.shoulder < a.core * 0.5,
            "{label}: reflected footprint must decay from the core: {a:?}");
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

#[test]
#[ignore = "explicit headless screen-glass readback on a hardware Vulkan GPU"]
fn screen_card_corners_light_the_interior_like_composer_without_a_composer_owner() {
    let (_, mut r, errors) = lens_hardware_fixture_with_options(FORMAT,
        RenderOptions { glass_reflections: true, ui_lights: true, ..Default::default() });
    setup(&mut r);
    r.update_media_background(93, 1, WIDTH, HEIGHT,
        &media_at(WIDTH, HEIGHT, |_, _| [0, 0, 0, 255])).unwrap();
    // Both registrations use precisely the same bounds, 9px cut, front Z and
    // globally explicit material. Session-card packing derives its cut from size.
    let face = surface(80., 60., 130., 54., 9.);
    let patch = ChatGlassSurface { surface: face, clip: [80., 60., 210., 114.] };
    r.set_oneiron_layout_glass(&[], &[], &[patch]).unwrap();
    r.set_composer_visible(false);
    let probe = Probe::new(&r);
    let unlit = probe.draw(&mut r, "card: no lamps and no Composer");
    let lamps = corners(face, 12910, false);
    r.set_ui_lights(&lamps).unwrap();
    let card = probe.draw(&mut r, "card: independent corner lights without Composer");
    finite(&card);
    same_transmission(&card, &unlit);
    let mut interior = Vec::new();
    for (corner, (x, y, sx, sy)) in [
        (face.x, face.y, 1., 1.),
        (face.x + face.width, face.y, -1., 1.),
        (face.x + face.width, face.y + face.height, -1., -1.),
        (face.x, face.y + face.height, 1., -1.),
    ].into_iter().enumerate() {
        let mut values = Vec::new();
        for depth in 3..8 { for tangent in [-1., 0., 1.] {
            let px = (x + sx * (4.5 + depth as f32 + tangent)).floor() as u32;
            let py = (y + sy * (4.5 + depth as f32 - tangent)).floor() as u32;
            // These witnesses sit several pixels inward of the authored
            // diagonal, beyond the direct capsule and its AA footprint.
            let point = [px as f32 + 0.5, py as f32 + 0.5];
            for light in &lamps {
                let UiLightShape::MountedSegment { end, stroke, .. } = light.shape else { unreachable!() };
                let axis = [end[0] - light.center[0], end[1] - light.center[1]];
                let offset = [point[0] - light.center[0], point[1] - light.center[1]];
                let t = ((offset[0]*axis[0] + offset[1]*axis[1]) /
                    (axis[0]*axis[0] + axis[1]*axis[1])).clamp(0., 1.);
                let distance = (offset[0] - t*axis[0]).hypot(offset[1] - t*axis[1]);
                assert!(distance > stroke * 0.5 + 2., "interior witness overlaps a direct lamp");
            }
            let i = at(px, py);
            assert_eq!(card.guide[i][..2], [0., 0.], "witness must be on the flat face");
            values.push((card.reflected[i][0] - unlit.reflected[i][0]).max(0.));
            interior.push(i);
        }}
        let mean = values.iter().sum::<f32>() / values.len() as f32;
        let supported = values.iter().filter(|&&v| v > 0.0001).count();
        eprintln!("CARD_INTERIOR corner={corner} mean={mean:.6} pixels_gt_1e-4={supported}");
        assert!(mean > 0.0001 && supported >= 6,
            "card corner {corner} needs measurable flat-face illumination outside its direct body: {values:?}");
    }
    // A distant, differently sized 3000 must leave this card's light plane and
    // local field unchanged. Moving it catches accidental mount-to-3000 use.
    for other in [surface(260., 140., 180., 80., 20.), surface(290., 20., 150., 70., 14.)] {
        r.set_glass_surface(other).unwrap();
        r.set_composer_visible(true);
        let present = probe.draw(&mut r, "card: unrelated Composer present and moved");
        for y in 60..114 { for x in 80..210 {
            let i = at(x, y);
            assert_eq!(present.reflected[i], card.reflected[i],
                "unrelated Composer changed card field at {x},{y}");
        }}
    }
    r.set_composer_visible(false);
    let hidden = probe.draw(&mut r, "card: Composer hidden again");
    assert_eq!(hidden.reflected, card.reflected, "hiding Composer changed card illumination");
    r.set_oneiron_layout_glass(&[], &[], &[]).unwrap();
    r.set_glass_surface(face).unwrap();
    r.set_composer_visible(true);
    r.set_ui_lights(&corners(face, 12910, true)).unwrap();
    let composer = probe.draw(&mut r, "same geometry and material registered as Composer");
    finite(&composer);
    // Compare the complete flat face, including the explicit inward witnesses.
    // Guide identities differ by design; only normals and reflected RGB match.
    let mut compared = 0;
    for y in 63..111 { for x in 83..207 {
        let i = at(x, y);
        // A zero XY normal can also mean air at a diagonal boundary.
        // Compare only pixels whose entire footprint lies beyond the roll.
        let dx = (x - 80).min(209 - x) as f32;
        let dy = (y - 60).min(113 - y) as f32;
        if dx+dy < face.corner_radius + std::f32::consts::SQRT_2*0.005*HEIGHT as f32 { continue; }
        assert_eq!(card.guide[i][..2], [0., 0.]);
        assert_eq!(composer.guide[i][..2], [0., 0.]);
        for channel in 0..3 {
            let (a, b) = (card.reflected[i][channel], composer.reflected[i][channel]);
            let storage = a.abs().max(b.abs()) * 0.003 + 0.000002;
            assert!((a-b).abs() <= storage,
                "registration changed corner response at {x},{y} channel {channel}: card={a}, Composer={b}");
        }
        compared += 1;
    }}
    assert!(compared > 1000, "fixture needs a substantial common flat face");
    for i in interior {
        assert_eq!(composer.guide[i][..2], [0., 0.]);
        let (a, b) = (card.reflected[i][0], composer.reflected[i][0]);
        assert!((a-b).abs() <= a.max(b) * 0.003 + 0.000002,
            "inward illumination differs between card and Composer: {a}/{b}");
    }
    finish_hardware_fixture(&r, &errors);
}

#[test]
#[ignore = "explicit headless screen-glass readback on a hardware Vulkan GPU"]
fn screen_finite_lamp_core_and_tail_share_one_profile_and_linear_controls() {
    let (_, mut r, errors) = lens_hardware_fixture_with_options(FORMAT,
        RenderOptions { glass_reflections: true, ui_lights: true, ..Default::default() });
    setup(&mut r);
    r.update_media_background(91, 1, WIDTH, HEIGHT,
        &media_at(WIDTH, HEIGHT, |_, _| [0, 0, 0, 255])).unwrap();
    r.set_ui_lights(&[UiLight {
        id: 12900, center: [220.5, 160.5], viewport: [WIDTH as f32, HEIGHT as f32],
        color: [1., 0.23, 0.025], power: 1.65,
        shape: UiLightShape::MountedSegment { end: [420.5, 160.5], stroke: 2.,
            plane_z: crate::scene::GLASS_FRONT_Z + 18. / HEIGHT as f32, clip: None },
    }]).unwrap();
    let probe = Probe::new(&r);
    edit(&mut r, Control::ReflectionStrength, 1.);
    let mut previous_peak = f32::INFINITY;
    for roughness in [0.1, 0.2, 0.35] {
        edit(&mut r, Control::ReflectionRoughness, roughness);
        let frame = probe.draw(&mut r, "single finite-lamp profile across roughness");
        finite(&frame);
        let red = |dy| frame.reflected[at(320, 160 + dy)][0];
        let peak = red(0);
        assert!(peak > 0. && peak < previous_peak,
            "broadening must lower the finite-source peak: roughness={roughness}, {peak}/{previous_peak}");
        previous_peak = peak;
        // A single squared-Cauchy profile has sqrt(peak/value)-1 proportional
        // to squared distance outside the 1px source radius. A separately
        // weighted sharp core plus broad shoulder breaks this relation.
        let scaled = |dy: u32| {
            let outside = dy as f32 - 1.;
            // Remove the real receiver cosine/Fresnel before measuring the
            // spatial profile; oblique illumination itself dims farther rows.
            let incident_z = 18. / (18_f32.powi(2) + outside.powi(2)).sqrt();
            let halfway_z = ((1. + incident_z) * 0.5).sqrt();
            let response = 6. * (0.04 + 0.96 * (1. - halfway_z).powi(5)) * incident_z;
            ((peak / (red(dy) * 0.24 / response)).sqrt() - 1.) / outside.powi(2)
        };
        let near = scaled(3);
        let far = scaled(7);
        assert!((near - far).abs() < near.max(far) * 0.02,
            "core and tail detached: roughness={roughness}, near={near}, far={far}");
        for dy in 2..14 {
            assert!(red(dy) > red(dy + 1), "secondary lamp band at offset {dy}");
            assert_eq!(frame.guide[at(320, 160 + dy)][..2], [0., 0.]);
        }
        edit(&mut r, Control::ReflectionStrength, 4.);
        let strong = probe.draw(&mut r, "single profile strength four");
        for dy in [0, 3, 7] {
            let expected = 4. * red(dy);
            assert!((strong.reflected[at(320, 160 + dy)][0] - expected).abs() < expected * 0.003,
                "reflection control lost linearity at offset {dy}");
        }
        edit(&mut r, Control::ReflectionStrength, 1.);
    }
    finish_hardware_fixture(&r, &errors);
}

#[test]
#[ignore = "explicit headless screen-glass readback on a hardware Vulkan GPU"]
fn screen_contact_mounted_lamp_roughness_broadens_reflection_without_changing_direct_light() {
    let (_, mut r, errors) = lens_hardware_fixture_with_options(FORMAT,
        RenderOptions { glass_reflections: true, ui_lights: true, ..Default::default() });
    setup(&mut r);
    r.update_media_background(92, 1, WIDTH, HEIGHT,
        &media_at(WIDTH, HEIGHT, |_, _| [0, 0, 0, 255])).unwrap();
    let probe = Probe::new(&r);
    for gap in [0.25, 1.] {
        // Keep authored endpoints, stroke, color and power fixed across every
        // roughness sample. Only the two production contact heights differ.
        r.set_ui_lights(&[UiLight {
            id: 12901, center: [220.5, 160.5], viewport: [WIDTH as f32, HEIGHT as f32],
            color: [1., 0.23, 0.025], power: 1.65,
            shape: UiLightShape::MountedSegment { end: [420.5, 160.5], stroke: 2.,
                plane_z: crate::scene::GLASS_FRONT_Z + gap / HEIGHT as f32, clip: None },
        }]).unwrap();
        let mut samples = Vec::new();
        let mut direct_reference: Option<Frame> = None;
        for roughness in [0., 0.1, 0.35] {
            edit(&mut r, Control::ReflectionRoughness, roughness);
            edit(&mut r, Control::ReflectionStrength, 0.);
            let direct = probe.draw(&mut r, "contact lamp: direct-only roughness control");
            finite(&direct);
            no_reflection(&direct);
            if let Some(reference) = &direct_reference {
                assert_eq!(direct.rgba, reference.rgba,
                    "roughness changed direct-only resolved pixels: gap={gap}, roughness={roughness}");
                assert_eq!(direct.bytes, reference.bytes,
                    "roughness changed direct-only attachments: gap={gap}, roughness={roughness}");
            } else { direct_reference = Some(direct); }
            edit(&mut r, Control::ReflectionStrength, 1.);
            let frame = probe.draw(&mut r, "contact lamp: reflected roughness control");
            finite(&frame);
            let direct = direct_reference.as_ref().unwrap();
            assert_eq!(frame.guide, direct.guide);
            same_transmission(&frame, direct);
            // Flat glass and the middle of a long segment avoid bevel normals,
            // endpoint caps and direct-lamp coverage. Read the independent
            // reflected attachment; no resolved hot pixel can fake this lobe.
            let peak = frame.reflected[at(320, 160)][0];
            assert!(peak > 0.0001, "contact lamp lost reflected core: gap={gap}, roughness={roughness}");
            let near_tail = [158, 162, 157, 163].into_iter()
                .map(|y| frame.reflected[at(320, y)][0]).sum::<f32>() / (4. * peak);
            eprintln!("CONTACT_ROUGHNESS gap={gap} roughness={roughness} peak={peak:.6} normalized_near_tail={near_tail:.6}");
            samples.push((frame, peak, near_tail));
        }
        for step in 1..samples.len() {
            let (before, before_peak, before_tail) = &samples[step - 1];
            let (after, after_peak, after_tail) = &samples[step];
            assert!(*after_peak < *before_peak * 0.98,
                "contact roughness must lower the energy-normalized peak: gap={gap}, step={step}, {before_peak}/{after_peak}");
            assert!(*after_tail > *before_tail * 1.2,
                "contact roughness must broaden normalized near-side support: gap={gap}, step={step}, {before_tail}/{after_tail}");
            // The outer rows sit beyond the 1px source radius, so identical
            // direct lamps leave a genuine reflected display difference here.
            let visible = [158, 162].into_iter().flat_map(|y| (300..340).map(move |x| at(x, y)))
                .filter(|&i| after.rgba[4*i].abs_diff(before.rgba[4*i]) >= 3).count();
            eprintln!("CONTACT_ROUGHNESS gap={gap} step={step} outer_pixels_delta_ge3={visible}");
            assert!(visible >= 16,
                "contact roughness needs a visible resolved outer-lobe change: gap={gap}, step={step}, pixels={visible}");
        }
        // A zero setting restores the actual sharp recipe after broadening;
        // this also catches a stale nonzero roughness/cache roundtrip.
        edit(&mut r, Control::ReflectionRoughness, 0.);
        let sharp = probe.draw(&mut r, "contact lamp: restore zero roughness");
        assert_eq!(sharp.bytes, samples[0].0.bytes);
        assert_eq!(sharp.rgba, samples[0].0.rgba);
    }
    finish_hardware_fixture(&r, &errors);
}

// Decode the actual rgba32float guide: xy stores signed world-space normal
// components, z stores CAMERA_Z - surface Z, and floor(w) is the real owner.
// There is no octahedral remap and guide.z is a depth, not normal.z.
fn bevel_normal(guide: [f32; 4]) -> [f32; 3] {
    [guide[0], guide[1], (1. - guide[0]*guide[0] - guide[1]*guide[1]).max(0.).sqrt()]
}

#[test]
#[ignore = "explicit headless screen-glass readback on a hardware Vulkan GPU"]
fn screen_actual_l4_corner_roll_receives_rough_light_beyond_the_mirror_horizon() {
    let (_, mut r, errors) = lens_hardware_fixture_with_options(FORMAT,
        RenderOptions { glass_reflections: true, ui_lights: true, ..Default::default() });
    setup(&mut r);
    // Two physical pixels per logical px expose the outer 15.91% of the L4
    // roll without changing authored cuts, 1.8px strokes or corner mounts.
    // Probe target and optical raster agree; host scale carries the logical
    // viewport (480x320), just as in an actual high-DPI window.
    let (width, height, scale) = (960_u32, 640_u32, 2_f32);
    let viewport = [width as f32 / scale, height as f32 / scale];
    r.resize(width, height).unwrap();
    r.update_media_background(94, 1, width, height,
        &media_at(width, height, |_, _| [0, 0, 0, 255])).unwrap();
    let logical_surface = |cut| GlassSurface {
        x: 80., y: 110., width: 280., height: 90., corner_radius: cut,
        viewport_width: viewport[0], viewport_height: viewport[1],
    };
    let probe = Probe::with_target(&r, width, height);
    for composer in [true, false] {
        let face = logical_surface(if composer { 20. } else { 9. });
        let label = if composer { "Composer20 steep roll" } else { "card9 actual roll" };
        r.set_oneiron_layout_glass(&[], &[], &[]).unwrap();
        r.set_glass_surface(face).unwrap();
        r.set_composer_visible(composer);
        if !composer {
            r.set_oneiron_layout_glass(&[], &[], &[ChatGlassSurface {
                surface: face, clip: [face.x, face.y, face.x+face.width, face.y+face.height],
            }]).unwrap();
        }
        // Keep the roll <= half the authored cut. A 9px card's steep outer
        // 0.716px is covered by its 0.9px-radius direct capsule even at high
        // DPI, so its independent witnesses use the real tilted inner roll.
        // The 20px Composer supplies the mandatory below-horizon regression.
        let edge = face.corner_radius * 0.5;
        edit(&mut r, Control::EdgeWidth, edge / viewport[1]);
        edit(&mut r, Control::ReflectionStrength, 0.);
        edit(&mut r, Control::UiBrightness, 4.);
        r.set_ui_lights(&[]).unwrap();
        let dark = probe.draw(&mut r, label);
        let lamps = corners(face, 12930, composer);
        r.set_ui_lights(&lamps).unwrap();
        let direct = probe.draw(&mut r, label);
        no_reflection(&direct);
        let owner = if composer { 3000. } else { 3100. };
        let mut witnesses: [Vec<usize>; 4] = std::array::from_fn(|_| Vec::new());
        let mut incidence: [Vec<f32>; 4] = std::array::from_fn(|_| Vec::new());
        for (corner, light) in lamps.iter().enumerate() {
            let UiLightShape::MountedSegment { end, stroke, plane_z, .. } = light.shape else { unreachable!() };
            let axis = [end[0]-light.center[0], end[1]-light.center[1]];
            let length2 = axis[0]*axis[0]+axis[1]*axis[1];
            for py in 0..height { for px in 0..width {
                let i = (py*width+px) as usize;
                let guide = direct.guide[i];
                if guide[3].floor() != owner { continue; }
                let point = [(px as f32+0.5)/scale, (py as f32+0.5)/scale];
                let offset = [point[0]-light.center[0], point[1]-light.center[1]];
                let t = (offset[0]*axis[0]+offset[1]*axis[1])/length2;
                // Middle 30% of each diagonal excludes the normal-blended
                // straight-edge junctions and source endpoint caps.
                if !(0.35..=0.65).contains(&t) { continue; }
                let nearest = [light.center[0]+t*axis[0], light.center[1]+t*axis[1]];
                let distance = (point[0]-nearest[0]).hypot(point[1]-nearest[1]);
                // Entire square pixel footprint clears the direct capsule,
                // including its coverage AA; also clear the glass silhouette.
                let pixel_radius = std::f32::consts::FRAC_1_SQRT_2/scale;
                if distance <= stroke*0.5+pixel_radius || distance >= edge-pixel_radius { continue; }
                let n = bevel_normal(guide);
                if composer {
                    if n[2] >= std::f32::consts::FRAC_1_SQRT_2 { continue; }
                } else if n[2] >= 0.985 { continue; }
                let roll_x = 1. - distance/edge;
                let roll_y = (1. - roll_x.powi(4)).sqrt().sqrt();
                let expected_z = roll_y.powi(3) / roll_x.powi(3).hypot(roll_y.powi(3));
                assert!((n[2]-expected_z).abs() < 0.0001,
                    "{label}: guide normal must match the actual midpoint L4 roll: n={n:?}, expected_z={expected_z}, depth={distance}");
                // Read the true L4 height from guide.z, then use the authored
                // source above it. Screen Y is inverted into world Y here.
                let source_gap = plane_z - (2.5-guide[2]);
                let direction = [(nearest[0]-point[0])/viewport[1],
                    (point[1]-nearest[1])/viewport[1], source_gap];
                let cosine = n[0]*direction[0]+n[1]*direction[1]+n[2]*direction[2];
                assert!(source_gap > 0. && cosine > 0.,
                    "{label} corner={corner} source must face the actual roll at {px},{py}: n={n:?}, direction={direction:?}");
                assert!(n[2] < 1., "flat pixels must never qualify as bevel witnesses");
                if composer {
                    assert!(2.*n[2]*n[2]-1. <= 0., "ideal reflected ray must miss the lamp plane");
                }
                assert_eq!(&direct.rgba[4*i..4*i+4], &dark.rgba[4*i..4*i+4],
                    "{label} witness overlaps direct emission or its AA at {px},{py}");
                witnesses[corner].push(i);
                incidence[corner].push(cosine);
            }}
            assert!(witnesses[corner].len() >= 3,
                "{label} corner={corner}: need >=3 real L4 pixels outside direct/AA, got {}", witnesses[corner].len());
        }
        let mut sharp: Option<Frame> = None;
        for roughness in [0., 0.1, 0.35] {
            edit(&mut r, Control::ReflectionRoughness, roughness);
            edit(&mut r, Control::ReflectionStrength, 0.);
            let direct_again = probe.draw(&mut r, label);
            assert_eq!(direct_again.bytes, direct.bytes, "{label}: roughness changed direct-only attachments");
            edit(&mut r, Control::ReflectionStrength, 4.);
            let lit = probe.draw(&mut r, label);
            for data in [&lit.guide, &lit.hdr, &lit.reflected] {
                assert_eq!(data.len(), (width*height) as usize);
                assert!(data.iter().flatten().all(|v| v.is_finite()));
            }
            assert_eq!(lit.guide, direct.guide);
            same_transmission(&lit, &direct);
            for (i, guide) in lit.guide.iter().enumerate() {
                if guide[3].floor() == 0. {
                    // A center in air can still contain real glass in its AA
                    // footprint. Reject only pixels wholly outside the octagon.
                    let (px, py) = (i as u32 % width, i as u32 / width);
                    let (l, t) = ((px as f32 / scale).max(face.x), (py as f32 / scale).max(face.y));
                    let (r, b) = (((px+1) as f32 / scale).min(face.x+face.width),
                        ((py+1) as f32 / scale).min(face.y+face.height));
                    let outside = l >= r || t >= b ||
                        (r-face.x).min(face.x+face.width-l) + (b-face.y).min(face.y+face.height-t) <= face.corner_radius;
                    if outside { assert_eq!(lit.reflected[i][..3], [0.; 3], "reflection outside actual glass footprint"); }
                }
            }
            for corner in 0..4 {
                let indices = &witnesses[corner];
                let mean = indices.iter().map(|&i| lit.reflected[i][0]).sum::<f32>() / indices.len() as f32;
                let visible = indices.iter().filter(|&&i| lit.rgba[4*i] >= direct.rgba[4*i].saturating_add(2)).count();
                let min_cosine = incidence[corner].iter().copied().fold(f32::INFINITY, f32::min);
                eprintln!("ACTUAL_L4 {label} corner={corner} roughness={roughness} strength=4 brightness=4 owner={owner} pixels={} mean_red={mean:.8} display_delta_ge2={visible} min_source_dot={min_cosine:.8}", indices.len());
                if roughness > 0. {
                    let supported = indices.iter().filter(|&&i| lit.reflected[i][0] > 0.00001).count();
                    assert!(supported >= 3 && mean > 0.00001,
                        "{label} corner={corner} roughness={roughness}: actual roll remains dark, mean={mean}, supported={supported}");
                    assert!(visible >= 3,
                        "{label} corner={corner} roughness={roughness}: rough reflected light needs >=3 resolved witnesses beyond direct/AA; got {visible}");
                    if composer {
                        let sharp = sharp.as_ref().unwrap();
                        let changed = indices.iter().filter(|&&i| lit.rgba[4*i] >= sharp.rgba[4*i].saturating_add(2)).count();
                        assert!(changed >= 3, "roughness must illuminate the steep mirror-horizon band: {label} corner={corner}, pixels={changed}");
                    }
                }
            }
            if roughness == 0. { sharp = Some(lit); }
        }
        // Record the ordinary controls on the same independently selected
        // pixels as well; the maximum-control assertions above exercise the
        // user's current 4/4 appearance without hiding the default response.
        edit(&mut r, Control::ReflectionRoughness, 0.1);
        edit(&mut r, Control::ReflectionStrength, 0.4);
        edit(&mut r, Control::UiBrightness, 1.);
        let ordinary = probe.draw(&mut r, label);
        for (corner, indices) in witnesses.iter().enumerate() {
            let mean = indices.iter().map(|&i| ordinary.reflected[i][0]).sum::<f32>() / indices.len() as f32;
            let visible = indices.iter().filter(|&&i| ordinary.rgba[4*i] >= dark.rgba[4*i].saturating_add(2)).count();
            eprintln!("ACTUAL_L4_DEFAULT {label} corner={corner} roughness=0.1 strength=0.4 brightness=1 mean_red={mean:.8} display_delta_ge2={visible}");
            assert!(mean > 0., "{label}: default controls lost actual bevel reflection");
        }
    }
    finish_hardware_fixture(&r, &errors);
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

#[test]
#[ignore = "explicit headless screen-glass readback on a hardware Vulkan GPU"]
fn attachment_cross_3001_exposure_attenuation_and_sparse_inheritance() {
    let (_, mut r, errors) = lens_hardware_fixture_with_options(FORMAT,
        RenderOptions { glass_reflections: true, ui_lights: true, ..Default::default() });
    setup(&mut r);
    r.update_media_background(3001, 1, WIDTH, HEIGHT,
        &media_at(WIDTH, HEIGHT, |_, _| [0, 0, 0, 255])).unwrap();
    // Keep the Cross separate from the ordered UiLight upload, with exposed
    // Composer glass below it and no attachment self-reflection to measure.
    let snapshot = UiMaterialSnapshot { glass: None, emission: Some(UiEmission {
        center: [320., 160.], viewport: [WIDTH as f32, HEIGHT as f32],
        rotation: 0., scale: [1., 1.], size: 24., power: 0.2,
    }) };
    r.set_ui_materials(snapshot).unwrap();
    let probe = Probe::new(&r);
    let base = probe.draw(&mut r, "Cross3001 legacy sparse defaults");
    finite(&base);
    let legacy = r.settings_snapshot(false);
    for c in [Control::LightExposure, Control::LightAttenuation] {
        assert!(!legacy.globals.iter().any(|e| e.control == c));
    }
    let signal = |f: &Frame| -> f32 {
        f.reflected.iter().zip(&f.guide)
            .filter(|(_, guide)| guide[3].floor() == 3000.)
            .map(|(pixel, _)| pixel[0]).sum()
    };
    let baseline = signal(&base);
    parameter_ratio(baseline, baseline, 1., "Cross default reflected witness");
    // These belong to the receiving Composer material, independently of the
    // Cross's own LightExposure/LightAttenuation fields on source 3001.
    for (ev, gain) in [(1., 2.), (-1., 0.5)] {
        edit(&mut r, Control::ReflectionExposure, ev);
        let reflected = probe.draw(&mut r, "Cross receiving-material reflection EV");
        finite(&reflected);
        parameter_ratio(signal(&reflected), baseline, gain, "Cross reflection-only EV");
        same_transmission(&reflected, &base);
    }
    edit(&mut r, Control::ReflectionExposure, 0.);
    for a in [1., -1., 50., -50.] {
        edit(&mut r, Control::ReflectionAttenuation, a);
        let reflected = probe.draw(&mut r, "Cross receiving-material signed attenuation");
        finite(&reflected);
        assert!(if a > 0. { signal(&reflected) < baseline } else { signal(&reflected) > baseline });
        same_transmission(&reflected, &base);
    }
    edit(&mut r, Control::ReflectionAttenuation, 0.);
    assert_eq!(probe.draw(&mut r, "Cross reflection parameters reset").bytes, base.bytes);
    edit(&mut r, Control::LightExposure, 1.);
    let exposed = probe.draw(&mut r, "Cross global plus one EV");
    finite(&exposed);
    parameter_ratio(signal(&exposed), baseline, 2., "Cross global EV");
    parameter_override(&mut r, 3001, Control::LightExposure, Some(0.));
    assert_eq!(probe.draw(&mut r, "Cross local EV zero").bytes, base.bytes);
    parameter_override(&mut r, 3001, Control::LightExposure, None);
    assert_eq!(probe.draw(&mut r, "Cross EV single-field inherit").bytes, exposed.bytes);
    edit(&mut r, Control::UiBrightness, 0.5);
    assert_eq!(probe.draw(&mut r, "Cross brightness times exp2 EV").bytes, base.bytes);
    edit(&mut r, Control::UiBrightness, 1.);
    r.apply_panel_edit(PanelEdit::inherit(Control::LightExposure)).unwrap();
    assert_eq!(probe.draw(&mut r, "Cross global EV inherit defaults to zero").bytes, base.bytes);

    edit(&mut r, Control::LightAttenuation, 1.);
    let attenuated = probe.draw(&mut r, "Cross global attenuation one");
    finite(&attenuated);
    assert!(signal(&attenuated) > 0. && signal(&attenuated) < baseline * 0.99,
        "Cross attenuation missed reflected signal: {} / {baseline}", signal(&attenuated));
    same_transmission(&attenuated, &base);
    parameter_override(&mut r, 3001, Control::LightAttenuation, Some(0.));
    assert_eq!(probe.draw(&mut r, "Cross local attenuation zero").bytes, base.bytes);
    // Clear only EV while retaining the independently authored attenuation zero.
    edit(&mut r, Control::LightExposure, 1.);
    parameter_override(&mut r, 3001, Control::LightExposure, Some(0.));
    let saved = r.settings_snapshot(false);
    r.restore_settings(&saved).unwrap();
    assert_eq!(probe.draw(&mut r, "Cross saved local explicit zeros").bytes, base.bytes);
    parameter_override(&mut r, 3001, Control::LightExposure, None);
    assert_eq!(probe.draw(&mut r, "Cross clearing EV retains attenuation zero").bytes, exposed.bytes);
    parameter_override(&mut r, 3001, Control::LightAttenuation, None);
    let inherited = probe.draw(&mut r, "Cross both fields inherit globals");
    parameter_ratio(signal(&inherited), signal(&attenuated), 2., "Cross inherited EV and attenuation");
    parameter_override(&mut r, 3001, Control::LightExposure, Some(0.));
    parameter_override(&mut r, 3001, Control::LightAttenuation, Some(0.));
    parameter_override(&mut r, 3001, Control::Defaults, Some(0.));
    assert_eq!(probe.draw(&mut r, "Cross local Defaults resumes global fields").bytes, inherited.bytes);
    r.apply_panel_edit(PanelEdit::inherit(Control::LightExposure)).unwrap();
    r.apply_panel_edit(PanelEdit::inherit(Control::LightAttenuation)).unwrap();
    assert_eq!(probe.draw(&mut r, "Cross global fields inherit zero").bytes, base.bytes);
    edit(&mut r, Control::LightExposure, 0.);
    edit(&mut r, Control::LightAttenuation, -50.);
    let enhanced = probe.draw(&mut r, "Cross negative attenuation enhances distant light");
    finite(&enhanced);
    assert!(signal(&enhanced) > baseline, "Cross negative attenuation lost distance gain");
    same_transmission(&enhanced, &base);
    parameter_override(&mut r, 3001, Control::LightAttenuation, Some(0.));
    assert_eq!(probe.draw(&mut r, "Cross local zero overrides negative global").bytes, base.bytes);
    parameter_override(&mut r, 3001, Control::LightAttenuation, Some(1.));
    assert_eq!(probe.draw(&mut r, "Cross local positive overrides negative global").bytes, attenuated.bytes);
    parameter_override(&mut r, 3001, Control::LightAttenuation, None);
    assert_eq!(probe.draw(&mut r, "Cross resumes negative global inheritance").bytes, enhanced.bytes);
    edit(&mut r, Control::LightAttenuation, 0.);
    assert_eq!(probe.draw(&mut r, "Cross explicit zero matches legacy shader defaults").bytes, base.bytes);
    edit(&mut r, Control::LightExposure, 50.);
    edit(&mut r, Control::ReflectionExposure, 50.);
    let combined = probe.draw(&mut r, "Cross source EV50 times receiver EV50 through coat");
    finite(&combined);
    assert!(signal(&combined) > 0., "combined EV endpoint lost the reflected witness");
    edit(&mut r, Control::LightExposure, 0.);
    edit(&mut r, Control::ReflectionExposure, 0.);
    assert_eq!(probe.draw(&mut r, "Cross combined EV endpoint reset").bytes, base.bytes);

    reflections(&mut r, false);
    let direct = probe.draw(&mut r, "Cross direct with attenuation zero");
    assert!(direct.rgba.chunks_exact(4).any(|p| p[..3] != [0, 0, 0]),
        "Cross fixture lost visible direct emission");
    for a in [-50., 50.] {
        edit(&mut r, Control::LightAttenuation, a);
        let direct_attenuated = probe.draw(&mut r, "Cross direct with signed attenuation endpoint");
        finite(&direct_attenuated);
        no_reflection(&direct_attenuated);
        assert_eq!(direct_attenuated.bytes, direct.bytes);
    }
    for control in [Control::ReflectionExposure, Control::ReflectionAttenuation] {
        for value in [-50., 50.] {
            edit(&mut r, control, value);
            let unchanged = probe.draw(&mut r, "Cross direct ignores receiving-material parameters");
            finite(&unchanged);
            no_reflection(&unchanged);
            assert_eq!(unchanged.bytes, direct.bytes);
        }
        edit(&mut r, control, 0.);
    }
    parameter_override(&mut r, 3001, Control::LightAttenuation, Some(0.));
    assert_eq!(probe.draw(&mut r, "Cross direct with local attenuation zero").bytes, direct.bytes);
    parameter_override(&mut r, 3001, Control::LightAttenuation, None);
    assert_eq!(probe.draw(&mut r, "Cross direct attenuation inherit").bytes, direct.bytes);
    // Global Defaults clears the authored keys; restore the legacy optical
    // fixture afterward so its output can be compared at identical geometry.
    edit(&mut r, Control::LightExposure, 1.);
    edit(&mut r, Control::Defaults, 0.);
    let defaults = r.settings_snapshot(false);
    for c in [Control::LightExposure, Control::LightAttenuation] {
        assert_eq!(r.panel_values(false).get(c), 0.);
        assert!(!defaults.globals.iter().any(|e| e.control == c));
    }
    r.restore_settings(&legacy).unwrap();
    reflections(&mut r, true);
    r.set_ui_materials(snapshot).unwrap();
    assert_eq!(probe.draw(&mut r, "Cross legacy snapshot restores exact default output").bytes, base.bytes);
    finish_hardware_fixture(&r, &errors);
}

// Index 16 deliberately crosses the first packed attenuation metadata block.
// Zero-power records retain unique source identities and count as real records.
fn parameter_lamps() -> Vec<UiLight> {
    (0..17).map(|index| UiLight {
        id: match index { 0 => 100, 16 => 101, _ => 50000 + index },
        center: [220.5, 160.5], viewport: [WIDTH as f32, HEIGHT as f32],
        color: match index { 0 => [1., 0., 0.], 16 => [0., 0., 1.], _ => [0.; 3] },
        power: if index == 0 || index == 16 { 0.125 } else { 0. },
        shape: UiLightShape::MountedSegment {
            end: [420.5, 160.5], stroke: 3.,
            plane_z: crate::scene::GLASS_FRONT_Z + 100. / HEIGHT as f32, clip: None,
        },
    }).collect()
}
fn parameter_target(r: &mut Renderer, id: u64) {
    let index = crate::appearance::UI_TARGETS.iter().position(|&(target, _)| target == id).unwrap();
    edit(r, Control::Target, index as f32);
}
fn parameter_override(r: &mut Renderer, id: u64, control: Control, value: Option<f32>) {
    parameter_target(r, id);
    r.apply_panel_edit(match value {
        Some(value) => PanelEdit::scalar(control, value),
        None => PanelEdit::inherit(control),
    }).unwrap();
    parameter_target(r, 0);
}
fn parameter_ratio(actual: f32, baseline: f32, gain: f32, label: &str) {
    assert!(baseline > 0.00001, "{label}: fixture lost reflected signal: {baseline}");
    let expected = baseline * gain;
    assert!((actual - expected).abs() <= expected.abs() * 0.01 + 0.000002,
        "{label}: expected {gain}x of {baseline}, got {actual}");
}

#[test]
#[ignore = "explicit headless screen-glass readback on a hardware Vulkan GPU"]
fn screen_light_attenuation_tracks_source_ids_across_packed_blocks_and_count_roundtrip() {
    let (_, mut r, errors) = lens_hardware_fixture_with_options(FORMAT,
        RenderOptions { glass_reflections: true, ui_lights: true, ..Default::default() });
    setup(&mut r);
    r.update_media_background(94, 1, WIDTH, HEIGHT,
        &media_at(WIDTH, HEIGHT, |_, _| [0, 0, 0, 255])).unwrap();
    let lamps = parameter_lamps();
    r.set_ui_lights(&lamps).unwrap();
    let probe = Probe::new(&r);
    let base = probe.draw(&mut r, "attenuation default zero, seventeen records");
    finite(&base);
    let spans = std::mem::take(&mut r.ui_light_spans);
    assert_eq!(spans.width, 5);
    r.frame.lens_valid = false;
    let full = probe.draw(&mut r, "same lights without span rejection");
    assert_eq!(full.bytes, base.bytes);
    assert_eq!(full.rgba, base.rgba);
    r.ui_light_spans = spans;
    let i = at(320, 160);
    assert_eq!(base.guide[i][..2], [0., 0.]);
    // The receiver lies directly below the source at a real 100 logical px
    // gap, so a=1 gives 1/(1+1*1^2). RGB isolates each metadata-block source.
    edit(&mut r, Control::LightAttenuation, 1.);
    let global = probe.draw(&mut r, "attenuation-only global edit refreshes upload");
    finite(&global);
    assert_ne!(global.bytes, base.bytes, "attenuation-only edit left stale GPU data");
    for channel in [0, 2] {
        parameter_ratio(global.reflected[i][channel], base.reflected[i][channel], 0.5, "100px attenuation");
    }
    assert_eq!(global.reflected[i][1], 0.);
    same_transmission(&global, &base);
    parameter_override(&mut r, 100, Control::LightAttenuation, Some(0.));
    let red_restored = probe.draw(&mut r, "local red zero overrides global attenuation");
    parameter_ratio(red_restored.reflected[i][0], base.reflected[i][0], 1., "red local zero");
    assert_eq!(red_restored.reflected[i][2], global.reflected[i][2]);
    parameter_override(&mut r, 101, Control::LightAttenuation, Some(0.));
    let both_restored = probe.draw(&mut r, "second metadata block local blue zero");
    assert_eq!(both_restored.bytes, base.bytes);
    parameter_override(&mut r, 100, Control::LightAttenuation, None);
    let blue_restored = probe.draw(&mut r, "red resumes inheritance, blue retains local zero");
    assert_eq!(blue_restored.reflected[i][0], global.reflected[i][0]);
    parameter_ratio(blue_restored.reflected[i][2], base.reflected[i][2], 1., "blue local zero");
    r.set_ui_lights(&lamps[..1]).unwrap();
    let single = probe.draw(&mut r, "shrink seventeen sources to one");
    finite(&single);
    assert_eq!(single.reflected[i][2], 0., "retired blue source survived a count shrink");
    assert_eq!(single.reflected[i][0], global.reflected[i][0]);
    r.set_ui_lights(&lamps).unwrap();
    assert_eq!(probe.draw(&mut r, "restore second packed metadata block").bytes, blue_restored.bytes);
    parameter_override(&mut r, 101, Control::LightAttenuation, None);
    assert_eq!(probe.draw(&mut r, "both sources resume global attenuation").bytes, global.bytes);
    for (a, gain) in [(50., 1. / 51.), (-50., 51.)] {
        edit(&mut r, Control::LightAttenuation, a);
        let endpoint = probe.draw(&mut r, "seventeen sources signed attenuation endpoint");
        finite(&endpoint);
        for channel in [0, 2] {
            parameter_ratio(endpoint.reflected[i][channel], base.reflected[i][channel], gain,
                "100px signed attenuation endpoint");
        }
        same_transmission(&endpoint, &base);
        if a < 0. {
            parameter_override(&mut r, 100, Control::LightAttenuation, Some(0.));
            let red_zero = probe.draw(&mut r, "red local zero overrides negative global");
            parameter_ratio(red_zero.reflected[i][0], base.reflected[i][0], 1., "negative global red override");
            assert_eq!(red_zero.reflected[i][2], endpoint.reflected[i][2]);
            parameter_override(&mut r, 101, Control::LightAttenuation, Some(0.));
            assert_eq!(probe.draw(&mut r, "both local zeros override negative global").bytes, base.bytes);
            parameter_override(&mut r, 100, Control::LightAttenuation, None);
            let red_inherited = probe.draw(&mut r, "red inherits negative global across packed blocks");
            assert_eq!(red_inherited.reflected[i][0], endpoint.reflected[i][0]);
            parameter_ratio(red_inherited.reflected[i][2], base.reflected[i][2], 1., "negative global blue override");
            parameter_override(&mut r, 101, Control::LightAttenuation, None);
            assert_eq!(probe.draw(&mut r, "both inherit negative global").bytes, endpoint.bytes);
        }
        edit(&mut r, Control::LightAttenuation, 0.);
        assert_eq!(probe.draw(&mut r, "signed attenuation endpoint exact zero restoration").bytes, base.bytes);
    }
    edit(&mut r, Control::LightAttenuation, 0.);
    assert_eq!(probe.draw(&mut r, "attenuation zero exact restoration").bytes, base.bytes);
    // With reflection disabled, even the strongest attenuation leaves every
    // direct-light and display byte unchanged, including both packed sources.
    reflections(&mut r, false);
    let direct = probe.draw(&mut r, "direct-only attenuation zero");
    for a in [-50., 50.] {
        edit(&mut r, Control::LightAttenuation, a);
        let attenuated_direct = probe.draw(&mut r, "direct-only signed attenuation endpoint");
        finite(&attenuated_direct);
        no_reflection(&attenuated_direct);
        assert_eq!(attenuated_direct.bytes, direct.bytes);
    }
    edit(&mut r, Control::LightAttenuation, 0.);
    assert_eq!(probe.draw(&mut r, "direct-only attenuation exact zero restoration").bytes, direct.bytes);
    finish_hardware_fixture(&r, &errors);
}

#[test]
#[ignore = "explicit headless screen-glass readback on a hardware Vulkan GPU"]
fn screen_light_exposure_scales_reflection_and_direct_but_preserves_background() {
    let (_, mut r, errors) = lens_hardware_fixture_with_options(FORMAT,
        RenderOptions { glass_reflections: true, ui_lights: true, ..Default::default() });
    setup(&mut r);
    r.update_media_background(95, 1, WIDTH, HEIGHT,
        &media_at(WIDTH, HEIGHT, |_, _| [0, 0, 0, 255])).unwrap();
    r.set_ui_lights(&parameter_lamps()).unwrap();
    let probe = Probe::new(&r);
    let base = probe.draw(&mut r, "light exposure default zero");
    let i = at(320, 160);
    for (ev, gain) in [(1., 2.), (-1., 0.5)] {
        edit(&mut r, Control::LightExposure, ev);
        let exposed = probe.draw(&mut r, "light exposure plus/minus one EV");
        finite(&exposed);
        for channel in [0, 2] {
            parameter_ratio(exposed.reflected[i][channel], base.reflected[i][channel], gain, "light EV reflection");
        }
        assert_eq!(exposed.guide, base.guide);
    }
    edit(&mut r, Control::LightExposure, 1.);
    parameter_override(&mut r, 100, Control::LightExposure, Some(0.));
    let local = probe.draw(&mut r, "red exposure zero with global plus one EV");
    parameter_ratio(local.reflected[i][0], base.reflected[i][0], 1., "red exposure override");
    parameter_ratio(local.reflected[i][2], base.reflected[i][2], 2., "blue exposure inheritance");
    parameter_override(&mut r, 101, Control::LightExposure, Some(0.));
    assert_eq!(probe.draw(&mut r, "both local exposure zeros").bytes, base.bytes);
    parameter_override(&mut r, 100, Control::LightExposure, None);
    let inherited = probe.draw(&mut r, "red exposure inheritance restored");
    parameter_ratio(inherited.reflected[i][0], base.reflected[i][0], 2., "red restored EV inheritance");
    parameter_ratio(inherited.reflected[i][2], base.reflected[i][2], 1., "blue exposure override");
    parameter_override(&mut r, 101, Control::LightExposure, None);
    edit(&mut r, Control::LightExposure, 0.);
    assert_eq!(probe.draw(&mut r, "light exposure zero exact restoration").bytes, base.bytes);
    // Endpoint EV values exercise the full accepted range; existing HDR
    // storage limits determine the peak, so only finite output and reset match.
    for ev in [-50., 50.] {
        edit(&mut r, Control::LightExposure, ev);
        finite(&probe.draw(&mut r, "light exposure endpoint remains finite"));
        edit(&mut r, Control::LightExposure, 0.);
        assert_eq!(probe.draw(&mut r, "light exposure endpoint exact zero restoration").bytes, base.bytes);
    }
    reflections(&mut r, false);
    let direct = probe.draw(&mut r, "low-power direct lamps at zero EV");
    edit(&mut r, Control::LightExposure, 1.);
    let brighter = probe.draw(&mut r, "low-power direct lamps at plus one EV");
    finite(&brighter);
    no_reflection(&brighter);
    for channel in [0, 2] {
        let witnesses = (0..direct.hdr.len()).filter(|&pixel| {
            let before = direct.rgba[4*pixel+channel];
            let after = brighter.rgba[4*pixel+channel];
            before >= 8 && (after as i16 - before as i16) > 3 && after < 245
        }).count();
        assert!(witnesses > 20, "channel {channel}: unsaturated direct lamps missed the EV increase ({witnesses})");
    }
    edit(&mut r, Control::LightExposure, 0.);
    assert_eq!(probe.draw(&mut r, "direct exposure zero exact restoration").bytes, direct.bytes);
    for ev in [-50., 50.] {
        edit(&mut r, Control::LightExposure, ev);
        let endpoint = probe.draw(&mut r, "direct exposure endpoint remains finite");
        finite(&endpoint);
        no_reflection(&endpoint);
        edit(&mut r, Control::LightExposure, 0.);
        assert_eq!(probe.draw(&mut r, "direct exposure endpoint exact zero restoration").bytes, direct.bytes);
    }
    // Colored background exercises transmission and environment reflection,
    // with no emitter available to carry a legitimate exposure change.
    r.set_ui_lights(&[]).unwrap();
    r.update_media_background(95, 2, WIDTH, HEIGHT, &media_at(WIDTH, HEIGHT, |x, y|
        if (x / 32 + y / 32) % 2 == 0 { [96, 48, 24, 255] } else { [24, 64, 112, 255] })).unwrap();
    reflections(&mut r, true);
    let background = probe.draw(&mut r, "colored background without lamps");
    for ev in [-1., 1.] {
        edit(&mut r, Control::LightExposure, ev);
        assert_eq!(probe.draw(&mut r, "light EV preserves unlit background and glass").bytes, background.bytes);
    }
    finish_hardware_fixture(&r, &errors);
}

#[test]
#[ignore = "explicit headless screen-glass readback on a hardware Vulkan GPU"]
fn screen_reflection_parameters_scale_seventeen_lamps_independently_of_source_parameters() {
    let (_, mut r, errors) = lens_hardware_fixture_with_options(FORMAT,
        RenderOptions { glass_reflections: true, ui_lights: true, ..Default::default() });
    let defaults = r.settings_snapshot(false);
    for control in [Control::ReflectionExposure, Control::ReflectionAttenuation] {
        assert_eq!(r.panel_values(false).get(control), crate::panel::PanelValues::default().get(control));
        assert!(!defaults.globals.iter().any(|e| e.control == control));
    }
    setup(&mut r);
    r.update_media_background(96, 1, WIDTH, HEIGHT,
        &media_at(WIDTH, HEIGHT, |_, _| [0, 0, 0, 255])).unwrap();
    r.set_ui_lights(&parameter_lamps()).unwrap();
    let probe = Probe::new(&r);
    let base = probe.draw(&mut r, "neutral reflection, seventeen lamps");
    finite(&base);
    // Both colored records illuminate the same flat receiver, directly below
    // their finite segments at a real 100 logical px mount-plane gap.
    let i = at(320, 160);
    assert_eq!(base.guide[i][3].floor(), 3000.);
    assert_eq!(base.guide[i][..2], [0., 0.]);
    for (ev, gain) in [(1., 2.), (-1., 0.5)] {
        edit(&mut r, Control::ReflectionExposure, ev);
        let changed = probe.draw(&mut r, "seventeen lamps reflection-only EV");
        finite(&changed);
        for channel in [0, 2] {
            parameter_ratio(changed.reflected[i][channel], base.reflected[i][channel], gain, "material reflection EV");
        }
        same_transmission(&changed, &base);
    }
    edit(&mut r, Control::ReflectionExposure, 0.);
    for (a, gain) in [(1., 0.5), (-1., 2.), (50., 1. / 51.), (-50., 51.)] {
        edit(&mut r, Control::ReflectionAttenuation, a);
        let changed = probe.draw(&mut r, "seventeen lamps material signed attenuation");
        finite(&changed);
        for channel in [0, 2] {
            parameter_ratio(changed.reflected[i][channel], base.reflected[i][channel], gain, "material 100px attenuation");
        }
        same_transmission(&changed, &base);
    }
    // Source attenuation and receiver attenuation multiply independently.
    edit(&mut r, Control::ReflectionAttenuation, -1.);
    edit(&mut r, Control::LightAttenuation, 1.);
    let cancelled = probe.draw(&mut r, "source attenuation times inverse material attenuation");
    for channel in [0, 2] {
        parameter_ratio(cancelled.reflected[i][channel], base.reflected[i][channel], 1., "independent attenuation cancellation");
    }
    same_transmission(&cancelled, &base);
    edit(&mut r, Control::LightAttenuation, 0.);
    edit(&mut r, Control::ReflectionAttenuation, 0.);
    for control in [Control::ReflectionExposure, Control::ReflectionAttenuation] {
        for value in [-50., 50.] {
            edit(&mut r, control, value);
            finite(&probe.draw(&mut r, "reflection parameter full-range finite output"));
            edit(&mut r, control, 0.);
            assert_eq!(probe.draw(&mut r, "reflection parameter endpoint reset").bytes, base.bytes);
        }
    }
    reflections(&mut r, false);
    let direct = probe.draw(&mut r, "seventeen lamps direct-only reflection defaults");
    assert!(direct.rgba.chunks_exact(4).any(|p| p[..3] != [0, 0, 0]));
    for control in [Control::ReflectionExposure, Control::ReflectionAttenuation] {
        for value in [-50., 50.] {
            edit(&mut r, control, value);
            let unchanged = probe.draw(&mut r, "direct lamps ignore reflection-only parameters");
            finite(&unchanged);
            no_reflection(&unchanged);
            assert_eq!(unchanged.bytes, direct.bytes);
        }
        edit(&mut r, control, 0.);
    }
    finish_hardware_fixture(&r, &errors);
}

#[test]
#[ignore = "explicit headless screen-glass readback on a hardware Vulkan GPU"]
fn screen_base_glass_reflection_slots_keep_independent_controls_at_two_x_logical_dpi() {
    let (_, mut r, errors) = lens_hardware_fixture_with_options(FORMAT,
        RenderOptions { glass_reflections: true, ui_lights: false, ..Default::default() });
    setup(&mut r);
    r.set_oneiron_layout_glass(&[], &[], &[]).unwrap();
    // The 480x240 framebuffer contains a 240x120 logical layout, including
    // the circular attachment. Four separated faces expose actual slots 0..3.
    let surfaces = [20., 130., 240., 350.].map(|x| GlassSurface {
        x: x / 2., y: 20., width: 45., height: 60., corner_radius: 4.,
        viewport_width: WIDTH as f32 / 2., viewport_height: HEIGHT as f32 / 2.,
    });
    r.set_glass_surface(surfaces[0]).unwrap();
    r.set_ui_materials(UiMaterialSnapshot { glass: Some(surfaces[1]), emission: None }).unwrap();
    r.set_glass_panels(Some(surfaces[2]), Some(surfaces[3])).unwrap();
    r.update_media_background(98, 1, WIDTH, HEIGHT,
        &media_at(WIDTH, HEIGHT, |_, _| [96, 64, 32, 255])).unwrap();
    let probe = Probe::new(&r);
    let base = probe.draw(&mut r, "four actual base slots at 2x logical DPI");
    finite(&base);
    let sites = [at(65, 100), at(175, 100), at(285, 100), at(395, 100)];
    for (slot, &i) in sites.iter().enumerate() {
        assert_eq!(base.guide[i][3].floor(), (3000 + slot) as f32);
        assert_eq!(base.guide[i][..2], [0., 0.], "slot {slot}: expected a flat receiver");
        parameter_override(&mut r, 3000 + slot as u64, Control::ReflectionExposure, Some((slot + 1) as f32));
    }
    let exposed = probe.draw(&mut r, "distinct reflection EV in each actual base slot");
    finite(&exposed);
    for (slot, &i) in sites.iter().enumerate() { for channel in 0..3 {
        parameter_ratio(exposed.reflected[i][channel], base.reflected[i][channel],
            ((slot + 1) as f32).exp2(), "four-slot reflection EV routing");
    }}
    // slot0/1/2 read reserved2.y/z/w; slot3 reads quality.x. Distinct signed
    // values catch neighboring-lane reuse and accidental blur-quality reads.
    let attenuation = [1., -1., 2., -2.];
    for (slot, &a) in attenuation.iter().enumerate() {
        parameter_override(&mut r, 3000 + slot as u64, Control::ReflectionExposure, Some(0.));
        parameter_override(&mut r, 3000 + slot as u64, Control::ReflectionAttenuation, Some(a));
    }
    let attenuated = probe.draw(&mut r, "four independent reflection attenuation lanes at 2x DPI");
    finite(&attenuated);
    for (slot, &i) in sites.iter().enumerate() {
        // Flat-face Screen environment samples stay at the same XY on Z=0.
        // The attachment front sits above the three structural fronts.
        let z = crate::scene::GLASS_FRONT_Z + if slot == 1 {
            0.03 + crate::scene::GLASS_FULL_THICKNESS
        } else { 0. };
        let d = z * (HEIGHT as f32 / 2.) / 100.;
        let a: f32 = attenuation[slot];
        let gain = if a > 0. { 1. / (1. + a*d*d) } else { 1. + a.abs()*d*d };
        for channel in 0..3 {
            parameter_ratio(attenuated.reflected[i][channel], base.reflected[i][channel],
                gain, "four-slot attenuation uses logical distance, not framebuffer pixels");
        }
    }
    same_transmission(&exposed, &base);
    same_transmission(&attenuated, &base);
    for slot in 0..4 {
        parameter_override(&mut r, 3000 + slot, Control::ReflectionExposure, None);
        parameter_override(&mut r, 3000 + slot, Control::ReflectionAttenuation, None);
    }
    assert_eq!(probe.draw(&mut r, "four-slot parameter inheritance reset").bytes, base.bytes);
    finish_hardware_fixture(&r, &errors);
}

#[test]
#[ignore = "explicit headless screen-glass readback on a hardware Vulkan GPU"]
fn screen_environment_reflection_parameters_inherit_per_material_without_tinting_neighbor_cards() {
    let (_, mut r, errors) = lens_hardware_fixture_with_options(FORMAT,
        RenderOptions { glass_reflections: true, ui_lights: false, ..Default::default() });
    setup(&mut r);
    r.update_media_background(97, 1, WIDTH, HEIGHT, &media_at(WIDTH, HEIGHT, |x, y|
        if (x / 32 + y / 32) % 2 == 0 { [96, 48, 24, 255] } else { [24, 64, 112, 255] })).unwrap();
    let probe = Probe::new(&r);
    let base = probe.draw(&mut r, "colored environment neutral reflection");
    finite(&base);
    let neutral = r.settings_snapshot(false);
    let composer = at(310, 175);
    let card = at(90, 62);
    assert_eq!(base.guide[composer][3].floor(), 3000.);
    assert_ne!(base.guide[card][3].floor(), 0.);
    assert_ne!(base.guide[card][3].floor(), 3000.);
    for (ev, gain) in [(1., 2.), (-1., 0.5)] {
        edit(&mut r, Control::ReflectionExposure, ev);
        let changed = probe.draw(&mut r, "colored environment reflection-only EV");
        finite(&changed);
        for i in [composer, card] { for channel in 0..3 {
            parameter_ratio(changed.reflected[i][channel], base.reflected[i][channel], gain, "environment material EV");
        }}
        same_transmission(&changed, &base);
    }
    edit(&mut r, Control::ReflectionExposure, 0.);
    edit(&mut r, Control::ReflectionAttenuation, 1.);
    let attenuated = probe.draw(&mut r, "environment finite background-plane distance");
    same_transmission(&attenuated, &base);
    for i in [composer, card] {
        assert!(attenuated.reflected[i][0] > 0. && attenuated.reflected[i][0] < base.reflected[i][0]);
    }
    edit(&mut r, Control::ReflectionExposure, 1.);
    let inherited = probe.draw(&mut r, "environment both global reflection fields");
    parameter_override(&mut r, 3000, Control::ReflectionExposure, Some(0.));
    parameter_override(&mut r, 3000, Control::ReflectionAttenuation, Some(0.));
    let local = probe.draw(&mut r, "Composer local explicit zeros, card inherits globals");
    assert_eq!(local.reflected[composer], base.reflected[composer]);
    assert_eq!(local.reflected[card], inherited.reflected[card]);
    same_transmission(&local, &base);
    let saved = r.settings_snapshot(false);
    r.restore_settings(&saved).unwrap();
    assert_eq!(probe.draw(&mut r, "reflection local zeros survive settings restore").bytes, local.bytes);
    parameter_override(&mut r, 3000, Control::ReflectionExposure, None);
    let one_field = probe.draw(&mut r, "Composer EV inherits while attenuation stays local zero");
    for channel in 0..3 {
        parameter_ratio(one_field.reflected[composer][channel], base.reflected[composer][channel], 2., "single-field material inheritance");
    }
    assert_eq!(one_field.reflected[card], inherited.reflected[card]);
    parameter_override(&mut r, 3000, Control::Defaults, Some(0.));
    assert_eq!(probe.draw(&mut r, "Composer Defaults resumes both global fields").bytes, inherited.bytes);
    for control in [Control::ReflectionExposure, Control::ReflectionAttenuation] {
        r.apply_panel_edit(PanelEdit::inherit(control)).unwrap();
        assert_eq!(r.panel_values(false).get(control), crate::panel::PanelValues::default().get(control));
    }
    r.restore_settings(&neutral).unwrap();
    assert_eq!(probe.draw(&mut r, "explicit neutral reflection restored").bytes, base.bytes);
    for control in [Control::ReflectionExposure, Control::ReflectionAttenuation] {
        for value in [-50., 50.] {
            edit(&mut r, control, value);
            let changed = probe.draw(&mut r, "environment reflection full-range endpoints");
            finite(&changed);
            if control == Control::ReflectionAttenuation {
                assert!(if value > 0. { changed.reflected[composer][0] < base.reflected[composer][0] }
                    else { changed.reflected[composer][0] > base.reflected[composer][0] });
            }
            edit(&mut r, control, 0.);
            assert_eq!(probe.draw(&mut r, "environment reflection endpoint reset").bytes, base.bytes);
        }
    }
    reflections(&mut r, false);
    let direct = probe.draw(&mut r, "environment reflection disabled");
    for control in [Control::ReflectionExposure, Control::ReflectionAttenuation] {
        for value in [-50., 50.] {
            edit(&mut r, control, value);
            let unchanged = probe.draw(&mut r, "disabled environment reflection ignores material fields");
            finite(&unchanged);
            no_reflection(&unchanged);
            assert_eq!(unchanged.bytes, direct.bytes);
        }
        edit(&mut r, control, 0.);
    }
    edit(&mut r, Control::ReflectionExposure, 1.);
    edit(&mut r, Control::ReflectionAttenuation, 1.);
    edit(&mut r, Control::Defaults, 0.);
    let defaults = r.settings_snapshot(false);
    for control in [Control::ReflectionExposure, Control::ReflectionAttenuation] {
        assert_eq!(r.panel_values(false).get(control), crate::panel::PanelValues::default().get(control));
        assert!(!defaults.globals.iter().any(|e| e.control == control));
    }
    r.restore_settings(&neutral).unwrap();
    reflections(&mut r, true);
    assert_eq!(probe.draw(&mut r, "neutral snapshot restores environment reflection").bytes, base.bytes);
    finish_hardware_fixture(&r, &errors);
}
