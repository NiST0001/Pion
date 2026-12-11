// Mount under renderer::tests::lens_preview to reuse the existing GPU owners:
// mod glass_background_regression { include!("glass_background_regression_tests.rs"); }
use super::{edit, lane, media_at, readback, Frame, Probe, FORMAT};
use crate::{
    glass_surface::{ChatGlassSurface, GlassSurface},
    panel::{Control, PanelDraw, PanelEdit},
    renderer::{Renderer, RenderOptions, tests::{finish_hardware_fixture, lens_hardware_fixture_with_options}},
};

const W: u32 = 128;
const H: u32 = 64;
fn index(x: u32, y: u32) -> usize { (y * W + x) as usize }
fn slab(x: f32, y: f32, width: f32, height: f32) -> GlassSurface {
    GlassSurface { x, y, width, height, corner_radius: 2_f32.min(width.min(height) * 0.5), viewport_width: W as f32, viewport_height: H as f32 }
}
fn setup(r: &mut Renderer) {
    r.set_oneiron_ui(true).unwrap();
    r.set_glass_panels(None, None).unwrap();
    r.set_glass_surface(slab(80., 40., 40., 20.)).unwrap();
    r.set_ui_lights(&[]).unwrap();
    for (c, value) in [
        (Control::Glass, 1.), (Control::GlassBrightness, 1.), (Control::Opacity, 0.),
        (Control::ReflectionStrength, 0.8), (Control::ReflectionRoughness, 0.35),
        (Control::BackgroundBlur, 1.), (Control::GlassDispersion, 0.),
        (Control::AntiAlias, 0.), (Control::Sharpen, 0.), (Control::Exposure, 0.),
    ] { edit(r, c, value); }
}
fn cards(x: f32, y: f32) -> Vec<ChatGlassSurface> {
    // All 256 descriptors are genuinely visible. The last descriptor is a
    // larger card, spatially separate from the first 255 small cards.
    let mut cards: Vec<_> = (0..255).map(|i| ChatGlassSurface {
        surface: slab(2. + (i % 17) as f32 * 1.8, 2. + (i / 17) as f32 * 1.8, 1.5, 1.5),
        clip: [0., 0., W as f32, H as f32],
    }).collect();
    cards.push(ChatGlassSurface { surface: slab(x, y, 36., 18.), clip: [0., 0., W as f32, H as f32] });
    cards
}
fn witness(frame: &Frame, x: u32, y: u32, owner: f32, stage: &str) {
    let i = index(x, y);
    assert_eq!(frame.guide[i][3].floor(), owner, "{stage}: glass geometry absent at {x},{y}");
    assert!(frame.hdr.iter().flatten().all(|v| v.is_finite()), "{stage}: nonfinite HDR");
    assert!(frame.hdr[i][..3].iter().all(|&v| v > 0.015),
        "{stage}: colored background missing behind actual glass: {:?}", frame.hdr[i]);
    eprintln!("BACKGROUND {stage}: guide={:?} HDR={:?}", frame.guide[i], frame.hdr[i]);
}
fn reflections(r: &mut Renderer, on: bool) {
    if let Some(job) = r.prepare_reflections(on).unwrap() {
        let prepared = std::thread::spawn(move || job.run()).join().unwrap().unwrap();
        assert!(r.complete_reflections(prepared, on).unwrap());
    } else {
        r.apply_panel_edit(PanelEdit::scalar(Control::GlassReflections, if on { 1. } else { 0. })).unwrap();
    }
    assert_eq!(r.render_options().glass_reflections, on);
}

#[test]
#[ignore = "explicit small headless Vulkan background disappearance regression"]
fn background_survives_256_visible_cards_motion_retirement_and_reflection_roundtrip() {
    let (_, mut r, errors) = lens_hardware_fixture_with_options(FORMAT,
        RenderOptions { glass_reflections: false, ui_lights: false, ..Default::default() });
    setup(&mut r);
    r.update_media_background(91, 1, W, H, &media_at(W, H, |_, _| [90, 165, 220, 255])).unwrap();
    let probe = Probe::new(&r);
    r.set_oneiron_layout_glass(&[], &[], &cards(35., 26.)).unwrap();
    let initial = probe.draw(&mut r, "background: all 256 cards");
    witness(&initial, 53, 35, 3355., "256 cards, reflection off, high Frost");
    r.set_oneiron_layout_glass(&[], &[], &cards(39., 28.)).unwrap();
    r.set_glass_surface(slab(82., 38., 38., 22.)).unwrap();
    let moved = probe.draw(&mut r, "background: moved geometry");
    witness(&moved, 57, 37, 3355., "moved card");
    witness(&moved, 100, 49, 3000., "moved Composer");
    reflections(&mut r, true);
    witness(&probe.draw(&mut r, "background: reflection on"), 57, 37, 3355., "reflection on");
    reflections(&mut r, false);
    let off = probe.draw(&mut r, "background: reflection off again");
    witness(&off, 57, 37, 3355., "reflection off again");
    assert_eq!(off.bytes, moved.bytes, "reflection roundtrip changed transmitted background");
    r.set_oneiron_layout_glass(&[], &[], &[]).unwrap();
    let retired = probe.draw(&mut r, "background: cards retired");
    assert_eq!(retired.guide[index(57, 37)], [0.; 4]);
    assert!(retired.hdr[index(57, 37)][..3].iter().all(|&v| v > 0.015));
    r.set_oneiron_layout_glass(&[], &[], &cards(39., 28.)).unwrap();
    let restored = probe.draw(&mut r, "background: cards reentered");
    witness(&restored, 57, 37, 3355., "cards reentered");
    assert_eq!(restored.bytes, moved.bytes, "retired card changed background after reentry");
    finish_hardware_fixture(&r, &errors);
}

#[test]
#[ignore = "explicit small headless Vulkan same-frame source retirement regression"]
fn background_survives_high_frost_replay_retirement_with_full_card_budget() {
    let (_, mut r, errors) = lens_hardware_fixture_with_options(FORMAT,
        RenderOptions { glass_reflections: false, ui_lights: false, ..Default::default() });
    setup(&mut r);
    r.set_dawn_procedural_background(619).unwrap();
    r.set_oneiron_layout_glass(&[], &[], &cards(35., 26.)).unwrap();
    let probe = Probe::new(&r);
    let wall = probe.draw(&mut r, "background: wallpaper before replay");
    let n = (W * H) as usize;
    for on in [false, true, false] {
        reflections(&mut r, on);
        let expected = probe.draw(&mut r, "background: current reflection wallpaper");
        let mut calls = 0;
        r.render_into_with_local_replays(false, &PanelDraw::default(), 1., false,
            &probe.target, &probe.view, Some(([79, 38, 43, 24], 0)), None, |encoder, source| {
                calls += 1;
                let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("background regression colored replay"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: source, resolve_target: None, depth_slice: None,
                        ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.12, g: 0.7, b: 0.45, a: 1.,
                        }), store: wgpu::StoreOp::Store },
                    })], ..Default::default()
                });
                Ok(())
            }).unwrap();
        assert_eq!(calls, 1);
        assert!(r.had_transcript_source());
        // Observe exactly the submitted replay frame, with no retiring draw.
        let raw = readback(&r, 48 * n, |encoder, dst| {
            {
                let mut pass = encoder.begin_compute_pass(&Default::default());
                pass.set_pipeline(&probe.unpack);
                pass.set_bind_group(0, &probe.inputs, &[]);
                pass.dispatch_workgroups(W.div_ceil(8), H.div_ceil(8), 1);
            }
            encoder.copy_buffer_to_buffer(&probe.unpacked, 0, dst, 0, (48 * n) as u64);
        });
        let pixel = |plane: usize, i: usize| -> [f32; 4] {
            let offset = 16 * (plane * n + i);
            std::array::from_fn(|c| lane(&raw[offset..offset + 16], c))
        };
        assert_eq!(pixel(0, index(100, 49))[3], 3000. + 4. / 256., "replay Composer owner/Lower coverage absent");
        assert!(pixel(1, index(100, 49))[1] > expected.hdr[index(100, 49)][1] + 0.05,
            "colored current replay did not reach actual glass");
        assert_eq!(pixel(0, index(53, 35))[3].floor(), 3355.);
        assert_eq!(pixel(1, index(53, 35)), expected.hdr[index(53, 35)], "replay affected separate session card");
        let retired = probe.draw(&mut r, "background: replay source retired");
        assert!(!r.had_transcript_source());
        assert_eq!(retired.bytes, expected.bytes, "HDR wallpaper missing after replay retirement, reflections={on}");
        assert_eq!(retired.guide[index(53, 35)][3].floor(), 3355.);
        assert!(retired.hdr[index(53, 35)][..3].iter().any(|&v| v > 0.001), "retired replay erased session wallpaper");
        eprintln!("BACKGROUND replay retired reflections={on}: card HDR={:?}; Composer HDR={:?}",
            retired.hdr[index(53, 35)], retired.hdr[index(100, 49)]);
    }
    assert_eq!(probe.draw(&mut r, "background: final wall").bytes, wall.bytes);
    finish_hardware_fixture(&r, &errors);
}
