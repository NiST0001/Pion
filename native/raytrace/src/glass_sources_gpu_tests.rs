// Mounted beneath renderer::tests::lens_preview by the coordinating change.
// These opt-in fixtures use only local offscreen GPU resources.
use super::{edit, lane, media_at, readback, Frame, Probe, FORMAT};
use crate::{glass_surface::{ChatGlassSurface, GlassSurface}, panel::{Control},
    renderer::{Renderer, RenderOptions, tests::{finish_hardware_fixture, lens_hardware_fixture_with_options}}};

const W: u32 = 128;
const H: u32 = 96;
const LOWER: [u32; 4] = [12, 30, 104, 58];
const BAR: [u32; 4] = [8, 0, 112, 18];
const POPUP: [u32; 4] = [64, 28, 48, 46];
fn index(x: u32, y: u32) -> usize { (y * W + x) as usize }
fn slab(x: f32, y: f32, width: f32, height: f32) -> GlassSurface {
    GlassSurface { x, y, width, height, corner_radius: 3., viewport_width: W as f32, viewport_height: H as f32 }
}
fn setup(r: &mut Renderer) {
    r.resize(W, H).unwrap();
    r.set_oneiron_ui(true).unwrap();
    r.set_glass_panels(None, None).unwrap();
    r.set_glass_surface(slab(12., 30., 104., 58.)).unwrap();
    r.set_ui_lights(&[]).unwrap();
    for (control, value) in [(Control::Glass, 1.), (Control::GlassBrightness, 1.),
        (Control::Opacity, 0.), (Control::ReflectionStrength, 0.), (Control::BackgroundBlur, 0.),
        (Control::GlassDispersion, 0.), (Control::AntiAlias, 0.), (Control::Sharpen, 0.),
        (Control::Exposure, 0.), (Control::EdgeWidth, 0.005)] { edit(r, control, value); }
}

// Load plus a physical scissor deliberately preserves the other two sources.
// Whole-target clears would hide an ordering/copy regression in overlapping crops.
fn ink_pipeline(r: &Renderer, color: [f32; 3]) -> wgpu::RenderPipeline {
    source_pipeline(r, &format!("vec4f({}, {}, {}, 1.)", color[0], color[1], color[2]))
}
fn source_pipeline(r: &Renderer, color: &str) -> wgpu::RenderPipeline {
    let shader = r.device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("independent glass source ink"),
        source: wgpu::ShaderSource::Wgsl(format!(r#"
@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {{
    let p = array<vec2f, 3>(vec2f(-1., -1.), vec2f(3., -1.), vec2f(-1., 3.));
    return vec4f(p[i], 0., 1.);
}}
@fragment fn fs(@builtin(position) p: vec4f) -> @location(0) vec4f {{ return {color}; }}
"#).into()),
    });
    r.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("scissored source ink"), layout: None,
        vertex: wgpu::VertexState { module: &shader, entry_point: Some("vs"), buffers: &[], compilation_options: Default::default() },
        fragment: Some(wgpu::FragmentState { module: &shader, entry_point: Some("fs"),
            targets: &[Some(wgpu::ColorTargetState { format: r.frame.hdr.format(), blend: None, write_mask: wgpu::ColorWrites::ALL })],
            compilation_options: Default::default() }),
        primitive: Default::default(), depth_stencil: None, multisample: Default::default(), multiview_mask: None, cache: None,
    })
}
fn source_draw(r: &mut Renderer, probe: &Probe, popup: Option<u32>, inks: &[wgpu::RenderPipeline; 3]) -> Vec<u8> {
    source_draw_crops(r, probe, popup, inks, [LOWER, BAR, POPUP])
}
fn source_draw_crops(r: &mut Renderer, probe: &Probe, popup: Option<u32>, inks: &[wgpu::RenderPipeline; 3],
    [lower, bar, foreground]: [[u32; 4]; 3]) -> Vec<u8> {
    let mut calls = Vec::new();
    let mut frame = r.glass_frame();
    let popup_source = popup.map(|owner| (foreground, owner));
    assert!(frame.admits_glass_sources(Some(lower), Some(bar), popup_source));
    assert_eq!(frame.transcript_guide_view().is_some(), frame.plan.overlap);
    frame.render_into_with_sidebar_source(false, false, &probe.target, &probe.view,
        Some(lower), Some(bar), popup_source, None, |encoder, view, band| {
            calls.push(band);
            let (rect, pipeline) = match band { 1 => (lower, &inks[0]), 2 => (bar, &inks[1]),
                4 => (foreground, &inks[2]), _ => panic!("unknown source {band}") };
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("one source rectangle only"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment { view, resolve_target: None, depth_slice: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store } })],
                ..Default::default()
            });
            pass.set_pipeline(pipeline);
            pass.set_scissor_rect(rect[0], rect[1], rect[2], rect[3]);
            pass.draw(0..3, 0..1);
            Ok(())
        }).unwrap();
    assert_eq!(calls, if popup.is_some() { vec![1, 2, 4] } else { vec![1, 2] });
    assert!(r.last_optical_passes[2], "source paint must reach the shared lens transaction");
    source_pixels(r, probe)
}
fn source_pixels(r: &Renderer, probe: &Probe) -> Vec<u8> {
    let n = (W * H) as usize;
    readback(r, 48*n, |encoder, dst| {
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&probe.unpack);
            pass.set_bind_group(0, &probe.inputs, &[]);
            pass.dispatch_workgroups(W.div_ceil(8), H.div_ceil(8), 1);
        }
        encoder.copy_buffer_to_buffer(&probe.unpacked, 0, dst, 0, (48*n) as u64);
    })
}
fn pixel(raw: &[u8], plane: usize, x: u32, y: u32) -> [f32; 4] {
    let start = 16 * (plane * (W * H) as usize + index(x, y));
    std::array::from_fn(|c| lane(&raw[start..start+16], c))
}
fn source_witness(raw: &[u8], x: u32, y: u32, owner: u32, removal: u32, channel: usize) {
    assert_eq!(pixel(raw, 0, x, y)[3], owner as f32 + removal as f32 / 256., "guide owner/source at {x},{y}");
    let rgb = pixel(raw, 1, x, y);
    assert!(rgb[channel] > 0.6, "source color absent at {x},{y}: {rgb:?}");
    for c in 0..3 { if c != channel { assert!(rgb[c] < 0.08, "source contaminated at {x},{y}: {rgb:?}"); } }
}

// Inspect the actual wall Frost bound to production optics, including every mip.
// The replay atlas may have the same extent, so dimensions alone carry no source identity.
fn wall_frost_witness(r: &Renderer, expected: [f32; 4]) {
    let shader = r.device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("wall Frost source identity witness"),
        source: wgpu::ShaderSource::Wgsl(r#"
@group(0) @binding(7) var wall: texture_2d_array<f32>;
@group(1) @binding(0) var<storage, read_write> samples: array<vec4f>;
@compute @workgroup_size(1) fn inspect() {
    samples[0] = vec4f(f32(textureNumLevels(wall)));
    for (var mip = 0u; mip < textureNumLevels(wall); mip++) {
        let size = textureDimensions(wall, mip);
        samples[3u * mip + 1u] = textureLoad(wall, vec2i(0), 0, i32(mip));
        samples[3u * mip + 2u] = textureLoad(wall, vec2i(size / 2u), 0, i32(mip));
        samples[3u * mip + 3u] = textureLoad(wall, vec2i(size - 1u), 0, i32(mip));
    }
}"#.into()),
    });
    let source_layout = r.pipelines.lens.compute.get_bind_group_layout(0);
    let output_layout = r.device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("wall Frost witness output"), entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0, visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: false },
                has_dynamic_offset: false, min_binding_size: None }, count: None,
        }],
    });
    let layout = r.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("production wall Frost witness"), bind_group_layouts: &[Some(&source_layout), Some(&output_layout)],
        immediate_size: 0,
    });
    let pipeline = r.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("wall Frost mip readback"), layout: Some(&layout), module: &shader,
        entry_point: Some("inspect"), compilation_options: Default::default(), cache: None,
    });
    // u32 dimensions support at most 32 levels; query the actual bound view in WGSL.
    let bytes = 16 * (1 + 3 * 32);
    let output = r.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("wall Frost samples"), size: bytes as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC, mapped_at_creation: false,
    });
    let group = r.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("wall Frost samples"), layout: &output_layout,
        entries: &[wgpu::BindGroupEntry { binding: 0, resource: output.as_entire_binding() }],
    });
    let raw = readback(r, bytes, |encoder, dst| {
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &r.frame.lens_optics, &[]);
            pass.set_bind_group(1, &group, &[]);
            pass.dispatch_workgroups(1, 1, 1);
        }
        encoder.copy_buffer_to_buffer(&output, 0, dst, 0, bytes as u64);
    });
    let levels = lane(&raw[..16], 0) as usize;
    assert!((1..=32).contains(&levels), "missing wall Frost mip chain");
    for (i, sample) in raw[16..16 + 48 * levels].chunks_exact(16).enumerate() { for c in 0..3 {
        let actual = lane(sample, c);
        assert!(actual.is_finite() && (actual - expected[c]).abs() < 0.003,
            "wall Frost contaminated by replay at mip {}, sample {}, channel {c}: {actual}, expected {}",
            i / 3, i % 3, expected[c]);
    } }
}

#[test]
#[ignore = "explicit offscreen hardware Vulkan three-source regression"]
fn model_card_frost_covers_replayed_image_and_retires_sharp_ink() {
    let (_, mut r, errors) = lens_hardware_fixture_with_options(FORMAT,
        RenderOptions { glass_reflections: false, ui_lights: false, ..Default::default() });
    setup(&mut r);
    r.set_glass_panels(None, Some(slab(8., 0., 112., 18.))).unwrap();
    r.set_svg_dot_background(W, H, &media_at(W, H, |_, _| [0, 0, 0, 255]), crate::dot_matrix::DotAnimation::Dawn).unwrap();
    let probe = Probe::new(&r);
    let stripes = source_pipeline(&r, "vec4f(vec3f(f32((u32(p.x) / 4u) % 2u)), 1.)");
    let inks = [stripes, ink_pipeline(&r, [0.; 3]), ink_pipeline(&r, [0.; 3])];
    let card = ChatGlassSurface { surface: slab(31., 32., 66., 52.), clip: [31., 32., 97., 84.] };
    let pose = crate::glass_surface::GlassPose::new([0.; 2], 0., true).selection_card();
    r.set_posed_layout_glass(&[], &[], &[(card, 0.36, false)], &[], &[], &[(card, pose)]).unwrap();
    let raw = source_draw(&mut r, &probe, None, &inks);
    for x in 45..85 {
        assert_eq!(pixel(&raw, 0, x, 56)[3], 3100. + 4. / 256.);
        let rgb = pixel(&raw, 1, x, 56);
        assert!((rgb[0] - rgb[1]).abs() < 0.002 && (0.40..0.60).contains(&rgb[0]), "{rgb:?}");
    }
    assert_eq!(pixel(&raw, 0, 20, 56)[3], 3000. + 4. / 256.);
    let outside = |x| pixel(&raw, 1, x, 56)[0];
    assert!(outside(22) - outside(26) > 0.8, "outside stripes: {} {}", outside(22), outside(26));
    finish_hardware_fixture(&r, &errors);
}

#[test]
#[ignore = "explicit offscreen hardware Vulkan sidebar ink regression"]
fn sidebar_list_ink_reaches_both_frost_faces_and_retires_in_air() {
    use crate::glass_surface::GlassPose;
    let (_, mut r, errors) = lens_hardware_fixture_with_options(FORMAT,
        RenderOptions { glass_reflections: false, ui_lights: false, ..Default::default() });
    setup(&mut r);
    r.set_glass_surface(slab(64., 30., 52., 58.)).unwrap();
    r.set_svg_dot_background(W, H, &media_at(W, H, |_, _| [0, 0, 0, 255]), crate::dot_matrix::DotAnimation::Dawn).unwrap();
    let probe = Probe::new(&r);
    let stroke = ink_pipeline(&r, [1., 1., 1.]);
    let panel = ChatGlassSurface { surface: slab(4., 16., 48., 40.), clip: [0., 0., 56., 96.] };
    let menu = ChatGlassSurface { surface: slab(64., 28., 48., 46.), clip: [64., 28., 112., 74.] };
    let rect = [4, 16, 48, 72];
    for (standalone, combined) in [(false, false), (true, false), (false, true)] {
        // A lone unread layer paints and restores the wall itself. The next
        // seat count changes both input/output parity and the replay atlas.
        r.set_composer_visible(!standalone);
        r.set_glass_panels(None, (!standalone).then(|| slab(0., 0., 116., 16.))).unwrap();
        let pose = GlassPose::new([0.4, -0.3], 1., false).sidebar_overlay();
        // A projected 40.449364px strip on a 1080px viewport hits a rounding
        // tie when reconstructing front Z. Preserve that ratio on this target.
        let height = if combined { 40.449364 * H as f32 / 1080. } else { 24. };
        let strip = ChatGlassSurface { surface: GlassSurface { corner_radius: 1.,
            ..slab(4., 76. - height * 0.5, 48., height) }, ..panel };
        let mut fronts = vec![(strip, 0.54, false), (panel, 0.54, false)];
        if combined {
            fronts.push((menu, 0.62, false));
            let bar = crate::appearance::UI_TARGETS.iter().position(|&(id, _)| id == 3003).unwrap();
            edit(&mut r, Control::Target, bar as f32);
            edit(&mut r, Control::BackgroundBlur, 0.4);
        }
        let card = combined.then(|| ChatGlassSurface { surface: slab(4., -6., 48., 32.), ..panel });
        r.set_posed_layout_glass(&[], &[], &fronts, card.as_slice(), &[], &[(panel, pose), (strip, pose)]).unwrap();
        assert!(r.admits_sidebar_source(rect, 48*72*8));
        if standalone { assert_eq!(r.layer_plan().seats(&r, true).len(), 1); }
        let popup = combined.then(|| (POPUP, r.foreground_transcript_owner(3).unwrap()));
        let mut bands = Vec::new();
        r.render_into_with_sidebar_source(false, false, &probe.target, &probe.view,
            combined.then_some([64, 30, 52, 58]), combined.then_some([0, 0, 116, 16]), popup,
            Some(rect), |encoder, view, band| {
                bands.push(band);
                if matches!(band, 2 | 8) {
                    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment { view, resolve_target: None, depth_slice: None,
                            ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store } })], ..Default::default()
                    });
                    pass.set_pipeline(&stroke);
                    let (y, height) = if band == 2 { (0, 16) } else { (16, 72) };
                    pass.set_scissor_rect(26, y, 4, height);
                    pass.draw(0..3, 0..1);
                }
                Ok(())
            }).unwrap();
        assert_eq!(bands, if combined { vec![1, 2, 8, 4] } else { vec![8] });
        assert!(r.transcript_planes().is_some());
        let raw = source_pixels(&r, &probe);
        if combined {
            let ink = pixel(&raw, 1, 28, 8)[0];
            let spread = pixel(&raw, 1, 32, 8)[0];
            assert!(ink < 0.99 && ink > spread && spread > 0., "topbar Frost over the card: {ink}, {spread}");
            assert_eq!(pixel(&raw, 0, 28, 8)[3], 3003. + 20. / 256.);
        }
        for y in [36, 76] {
            let center = pixel(&raw, 1, 28, y)[0];
            let spread = pixel(&raw, 1, 32, y)[0];
            assert!(center < 0.95 && center > spread && spread > 0.015, "unread Frost at {y}: {center}, {spread}");
            assert_eq!(pixel(&raw, 0, 28, y)[3].fract(), 4. / 256.);
        }
        assert!(pixel(&raw, 1, 28, 60)[0] < 0.01);
        assert_eq!(pixel(&raw, 0, 28, 60)[3].fract(), 0.);
        let clear = probe.draw(&mut r, "sidebar replay retirement");
        assert!(clear.hdr[index(28, 36)][0] < 0.01 && !r.had_transcript_source());
    }
    finish_hardware_fixture(&r, &errors);
}

#[test]
#[ignore = "explicit offscreen hardware Vulkan neutral glass regression"]
fn unread_and_menu_frost_preserve_color_through_resolve() {
    use crate::glass_surface::GlassPose;
    let (_, mut r, errors) = lens_hardware_fixture_with_options(FORMAT,
        RenderOptions { glass_reflections: true, ui_lights: false, ..Default::default() });
    setup(&mut r);
    // Put a colour step under the top bevel so flat blur cannot pass for refraction.
    let split = media_at(W, H, |x, y| if x < 54 && y >= 20 { [220, 35, 75, 255] } else { [20, 100, 230, 255] });
    r.update_media_background(1, 1, W, H, &split).unwrap();
    edit(&mut r, Control::EdgeWidth, 0.02);
    // The two silhouettes share one AA pixel without overlapping. Keep the
    // Composer clear to isolate any global coating leaking onto neutral taps.
    r.set_glass_surface(slab(98.6, 20., 22., 56.)).unwrap();
    let pane = ChatGlassSurface { surface: slab(8., 20., 90.4, 56.), clip: [0., 0., 128., 96.] };
    let composer = crate::appearance::UI_TARGETS.iter().position(|&(id, _)| id == 3000).unwrap();
    edit(&mut r, Control::Target, composer as f32);
    for (control, value) in [(Control::Opacity, 0.), (Control::GlassBrightness, 1.),
        (Control::BackgroundBlur, 0.), (Control::ReflectionStrength, 0.)] { edit(&mut r, control, value); }
    edit(&mut r, Control::Target, 0.);
    let probe = Probe::new(&r);
    for (pose, z, sigma) in [(GlassPose::default().sidebar_overlay(), 0.54, 5_f32),
        (GlassPose::default().context_menu(), 0.62, 9.)] {
        let front = [(pane, z, false)];
        r.set_posed_layout_glass(&[], &[], &front, &[], &[], &[]).unwrap();
        for (control, value) in [(Control::Opacity, 0.), (Control::GlassBrightness, 1.),
            (Control::BackgroundBlur, (sigma / 32.).sqrt()), (Control::ReflectionStrength, 0.)] {
            edit(&mut r, control, value);
        }
        let reference = probe.draw(&mut r, "untinted Frost reference");
        r.set_posed_layout_glass(&[], &[], &front, &[], &[], &[(pane, pose)]).unwrap();
        for (control, value) in [(Control::Opacity, 1.), (Control::GlassBrightness, 0.3),
            (Control::BackgroundBlur, 1.)] { edit(&mut r, control, value); }
        let actual = probe.draw(&mut r, "neutral overlay under dark global glass");
        assert!(r.frame.layered.is_none());
        assert_eq!(actual.hdr[index(98, 48)][3], -4.5);
        assert_eq!(actual.guide[index(54, 48)][3], 3100.);
        assert!(actual.hdr[index(25, 48)][0] - actual.hdr[index(80, 48)][0] > 0.6);
        let rim = index(25, 20);
        assert!(reference.guide[rim][1].abs() > 0.1);
        assert!((actual.hdr[rim][0] - reference.hdr[rim][0]).abs() < 0.003,
            "{pose:?} bevel must refract as finite glass: {} vs {}", actual.hdr[rim][0], reference.hdr[rim][0]);
        for x in (40..68).chain([25, 80, 98]) {
            let i = index(x, 48);
            for c in 0..3 {
                assert!((actual.hdr[i][c] - reference.hdr[i][c]).abs() < 0.003, "{pose:?} HDR at {x}/{c}");
                assert!(actual.rgba[4*i+c].abs_diff(reference.rgba[4*i+c]) <= 1, "{pose:?} resolve at {x}/{c}");
            }
        }
        edit(&mut r, Control::ReflectionStrength, 4.);
        let lit = probe.draw(&mut r, "neutral glass bevel reflection");
        assert!(lit.reflected[rim][2] > actual.reflected[rim][2], "{pose:?} missing bevel reflection");
    }
    finish_hardware_fixture(&r, &errors);
}

#[test]
#[ignore = "explicit offscreen hardware Vulkan request and menu regression"]
fn request_frost_and_ink_coverage_survive_opening_a_context_menu() {
    use crate::glass_surface::GlassPose;
    let (_, mut r, errors) = lens_hardware_fixture_with_options(FORMAT,
        RenderOptions { glass_reflections: false, ui_lights: false, ..Default::default() });
    setup(&mut r);
    r.set_glass_surface(slab(12., 70., 104., 18.)).unwrap();
    r.set_composer_clip(Some([12., 70., 116., 88.])).unwrap();
    r.set_glass_panels(None, Some(slab(8., 0., 112., 18.))).unwrap();
    r.set_svg_dot_background(W, H, &media_at(W, H, |_, _| [0, 0, 0, 255]), crate::dot_matrix::DotAnimation::Dawn).unwrap();
    let probe = Probe::new(&r);
    let stripes = source_pipeline(&r, "vec4f(f32(u32(p.x) % 2u), 0., 0., 1.)");
    let inks = [stripes, ink_pipeline(&r, [0., 1., 0.]), ink_pipeline(&r, [0., 0., 1.])];
    let request = ChatGlassSurface { surface: slab(20., 24., 82., 40.), clip: [24., 24., 102., 64.] };
    let button = ChatGlassSurface { surface: slab(30., 48., 60., 11.), ..request };
    let menu = ChatGlassSurface { surface: slab(64., 28., 48., 46.), clip: [64., 28., 112., 74.] };
    let pose = GlassPose::new([0.4, -0.3], 1., false).request_panel();
    let mut draw = |open| {
        let mut faces = vec![(button, 0.59, false), (request, 0.56, false)];
        if open { faces.push((menu, 0.62, false)); }
        r.set_posed_layout_glass(&[], &[], &faces, &[], &[],
            &[(request, pose), (menu, GlassPose::default().context_menu())]).unwrap();
        let owner = open.then(|| r.foreground_transcript_owner(faces.len()).unwrap());
        source_draw_crops(&mut r, &probe, owner, &inks, [[12, 24, 104, 64], BAR, POPUP])
    };
    let before = draw(false);
    let open = draw(true);
    assert_eq!(draw(false), before);
    for (y, id) in [(42, 3101.), (53, 3100.)] {
        for x in 42..50 {
            assert_eq!(pixel(&open, 0, x, y)[3], id + 4. / 256.);
            let color = pixel(&open, 1, x, y);
            assert_eq!(color, pixel(&before, 1, x, y));
            assert!((0.2..0.7).contains(&color[0]), "expected frosted stripes at {x},{y}: {color:?}");
        }
    }
    source_witness(&open, 84, 53, 3102, 104, 2); // menu over an action
    assert_eq!(pixel(&open, 0, 107, 48)[3], 3102. + 100. / 256.); // menu only
    assert_eq!(pixel(&open, 0, 22, 42)[3], 0.); // clipped panel
    assert_eq!(pixel(&open, 0, 42, 67)[3], 0.); // gap above Composer
    assert_eq!(pixel(&open, 0, 42, 79)[3], 3000. + 4. / 256.);
    finish_hardware_fixture(&r, &errors);
}

#[test]
#[ignore = "explicit offscreen hardware Vulkan popup stack regression"]
fn tooltip_preserves_full_panel_frost_and_sharp_ink_removal() {
    use crate::glass_surface::GlassPose;
    let (_, mut r, errors) = lens_hardware_fixture_with_options(FORMAT,
        RenderOptions { glass_reflections: false, ui_lights: false, ..Default::default() });
    setup(&mut r);
    r.set_glass_panels(None, Some(slab(8., 0., 112., 18.))).unwrap();
    r.set_svg_dot_background(W, H, &media_at(W, H, |_, _| [0, 0, 0, 255]), crate::dot_matrix::DotAnimation::Dawn).unwrap();
    let probe = Probe::new(&r);
    let stripes = source_pipeline(&r, "vec4f(f32((u32(p.x) / 3u) % 2u), 0.8, 0.1, 1.)");
    let inks = [ink_pipeline(&r, [0.; 3]), ink_pipeline(&r, [0.; 3]), stripes];
    let panel = ChatGlassSurface { surface: slab(64., 28., 48., 46.), clip: [64., 28., 112., 74.] };
    let tip = ChatGlassSurface { surface: slab(72., 34., 32., 14.), ..panel };
    for pose in [GlassPose::default().selection_card(), GlassPose::default().context_menu()] {
        r.set_posed_layout_glass(&[], &[], &[(tip, 0.68, false), (panel, 0.62, false)],
            &[], &[], &[(panel, pose)]).unwrap();
        let owner = r.foreground_transcript_owner(2).unwrap();
        let raw = source_draw(&mut r, &probe, Some(owner), &inks);
        assert_eq!(pixel(&raw, 0, 86, 40)[3], 3100. + 104. / 256.);
        for x in 80..98 {
            assert_eq!(pixel(&raw, 0, x, 57)[3], owner as f32 + 104. / 256.);
            let red = pixel(&raw, 1, x, 57)[0];
            assert!((0.21..0.68).contains(&red), "sharp stripe at {x}: {red}");
        }
        if pose == GlassPose::default().context_menu() {
            assert!(pixel(&raw, 1, 88, 52)[1] > 0.72, "menu darkened the replayed color");
        }
    }
    // The request stack, picker and context menu retain their replay
    // beneath a raised action or a tilting option.
    let button = ChatGlassSurface { surface: slab(72., 51., 32., 12.), ..panel };
    let tilt = GlassPose::new([0.8, -0.6], 1., false);
    for (base, child) in [
        (tilt.selection_card(), tilt),
        (GlassPose::default().selection_card(), tilt.selection_card()),
        (GlassPose::default().context_menu(), tilt.context_menu()),
    ] {
        r.set_posed_layout_glass(&[], &[], &[(button, 0.65, false), (panel, 0.62, false)],
            &[], &[], &[(panel, base), (button, child)]).unwrap();
        let owner = r.foreground_transcript_owner(2).unwrap();
        let raw = source_draw(&mut r, &probe, Some(owner), &inks);
        for (y, id) in [(42, owner), (57, 3100)] {
            assert_eq!(pixel(&raw, 0, 86, y)[3], id as f32 + 104. / 256.);
            let green = pixel(&raw, 1, 86, y)[1];
            assert!(green > 0.25, "lost panel ink under layer {id}: {green}");
        }
    }
    finish_hardware_fixture(&r, &errors);
}

#[test]
#[ignore = "explicit offscreen hardware Vulkan three-source regression"]
fn glass_sources_overlap_preserves_composer_popup_topbar_and_retirement() {
    let (_, mut r, errors) = lens_hardware_fixture_with_options(FORMAT,
        RenderOptions { glass_reflections: false, ui_lights: false, ..Default::default() });
    setup(&mut r);
    r.set_glass_panels(None, Some(slab(8., 0., 112., 18.))).unwrap();
    let constant = media_at(W, H, |_, _| [84, 143, 196, 255]);
    r.set_svg_dot_background(W, H, &constant, crate::dot_matrix::DotAnimation::Dawn).unwrap();
    let probe = Probe::new(&r);
    let wall = probe.draw(&mut r, "three-source wallpaper baseline");
    let inks = [ink_pipeline(&r, [0.8, 0.02, 0.02]), ink_pipeline(&r, [0.02, 0.8, 0.02]), ink_pipeline(&r, [0.02, 0.02, 0.8])];
    for blur in [0., 0.4] {
        edit(&mut r, Control::BackgroundBlur, blur);
        let composer = source_draw(&mut r, &probe, None, &inks);
        if blur > 0. { wall_frost_witness(&r, wall.hdr[index(2, 45)]); }
        let popup = ChatGlassSurface { surface: slab(64., 28., 48., 46.), clip: [64., 28., 112., 74.] };
        r.set_oneiron_layout_glass(&[], &[(popup, 0.62)], &[]).unwrap();
        let owner = r.foreground_transcript_owner(1).expect("independent popup owner");
        assert!(r.admits_glass_sources(Some(LOWER), Some(BAR), Some((POPUP, owner))));
        let all = source_draw(&mut r, &probe, Some(owner), &inks);
        let accepted_crop=r.frame.transcript.as_ref().unwrap().crop.clone();
        let groups = r.frame.transcript.as_ref().unwrap().groups.clone();
        assert!(!groups.is_empty());
        let input = r.frame.layered.as_ref().unwrap().input.clone();
        let repeated=source_draw(&mut r,&probe,Some(owner),&inks);
        assert_eq!(all,repeated,"same-frame source repaint must retain every optical plane");
        assert_eq!(groups, r.frame.transcript.as_ref().unwrap().groups);
        assert_eq!(input, r.frame.layered.as_ref().unwrap().input);
        assert_eq!(accepted_crop,r.frame.transcript.as_ref().unwrap().crop,
            "same-size admitted source must reuse its allocation");
        assert_eq!(r.frame.transcript.as_ref().unwrap().frost_layers(), if blur > 0. { 3 } else { 0 });
        source_witness(&all, 44, 58, 3000, 4, 0);
        source_witness(&all, 86, 52, owner, 104, 2);
        source_witness(&all, 42, 8, 3003, 20, 1);
        if blur > 0. { wall_frost_witness(&r, wall.hdr[index(2, 45)]); }
        for (x, y) in [(2, 45), (122, 92), (45, 24)] {
            let i = index(x, y);
            assert_eq!(pixel(&all, 0, x, y), wall.guide[i], "unowned guide changed");
            assert_eq!(pixel(&all, 1, x, y), wall.hdr[i], "unowned wallpaper changed");
        }
        r.set_oneiron_layout_glass(&[], &[], &[]).unwrap();
        let restored = source_draw(&mut r, &probe, None, &inks);
        assert_eq!(restored, composer, "closing popup must completely restore Composer source, blur {blur}");
        source_witness(&restored, 86, 58, 3000, 4, 0);
        if blur > 0. { wall_frost_witness(&r, wall.hdr[index(2, 45)]); }
    }

    // Packed atlas 128 × (58 + 18 + 20) exactly equals the viewport.
    // Each real crop stays local; matching extents must still select replay seeding.
    r.set_glass_panels(None, Some(slab(0., 0., W as f32, 18.))).unwrap();
    let crops = [[0, 30, W, 58], [0, 0, W, 18], [64, 28, 48, 20]];
    let atlas = pion_ui::replay_atlas::ReplayAtlas::new_with_foreground(
        Some([W, 58]), Some([W, 18]), Some([48, 20])).unwrap();
    assert_eq!(atlas.size, [W, H]);
    let popup = ChatGlassSurface { surface: slab(64., 28., 48., 20.), clip: [64., 28., 112., 48.] };
    r.set_oneiron_layout_glass(&[], &[(popup, 0.62)], &[]).unwrap();
    let owner = r.foreground_transcript_owner(1).unwrap();
    assert!(r.admits_glass_sources(Some(crops[0]), Some(crops[1]), Some((crops[2], owner))));
    let equal_extent = source_draw_crops(&mut r, &probe, Some(owner), &inks, crops);
    assert_eq!(r.frame.transcript.as_ref().unwrap().frost_layers(), 3);
    source_witness(&equal_extent, 44, 58, 3000, 4, 0);
    source_witness(&equal_extent, 86, 38, owner, 104, 2);
    source_witness(&equal_extent, 42, 8, 3003, 20, 1);
    wall_frost_witness(&r, wall.hdr[index(2, 45)]);
    finish_hardware_fixture(&r, &errors);
}

#[test]
#[ignore = "explicit offscreen hardware Vulkan Composer clip regression"]
fn glass_sources_composer_clip_masks_optical_guide_and_restores() {
    let (_, mut r, errors) = lens_hardware_fixture_with_options(FORMAT,
        RenderOptions { glass_reflections: false, ui_lights: false, ..Default::default() });
    setup(&mut r);
    let probe = Probe::new(&r);
    let full = probe.draw(&mut r, "full Composer silhouette");
    assert_eq!(full.guide[index(44, 58)][3].floor(), 3000.);
    r.set_composer_clip(Some([32., 42., 88., 76.])).unwrap();
    let clipped = probe.draw(&mut r, "partially clipped Composer silhouette");
    assert_eq!(clipped.guide[index(44, 58)][3].floor(), 3000.);
    for (x, y) in [(24, 58), (98, 58), (44, 36), (44, 82)] {
        assert_eq!(full.guide[index(x, y)][3].floor(), 3000.);
        assert_eq!(clipped.guide[index(x, y)], [0.; 4], "Composer guide escaped clip at {x},{y}");
    }
    r.set_composer_clip(None).unwrap();
    assert_eq!(probe.draw(&mut r, "Composer clip retired").bytes, full.bytes);
    finish_hardware_fixture(&r, &errors);
}

#[test]
#[ignore = "explicit offscreen hardware Vulkan popup fallback material regression"]
fn glass_sources_unreplayed_popup_keeps_the_f12_effective_frost_default() {
    let (_, mut r, errors) = lens_hardware_fixture_with_options(FORMAT,
        RenderOptions { glass_reflections: false, ui_lights: false, ..Default::default() });
    setup(&mut r);
    r.set_composer_visible(false);
    let menu = ChatGlassSurface { surface: slab(25., 42., 70., 37.), clip: [25., 42., 95., 79.] };
    r.set_oneiron_layout_glass(&[], &[(menu, 0.62)], &[]).unwrap();
    let tiles = media_at(W, H, |x, y| { let c = if (x / 2 + y / 2) % 2 == 0 { 24 } else { 232 }; [c,c,c,255] });
    r.update_media_background(1, 1, W, H, &tiles).unwrap();
    let probe = Probe::new(&r);
    let clear = probe.draw(&mut r, "popup explicit zero Frost without replay ink");
    r.apply_panel_edit(crate::panel::PanelEdit::inherit(Control::BackgroundBlur)).unwrap();
    assert_eq!(r.panel_values(false).background_blur, 0.4);
    let frosted = probe.draw(&mut r, "popup inherits the actual themed F12 material without replay");
    assert!(!r.had_transcript_source());
    assert_eq!(clear.guide, frosted.guide);
    assert!(contrast(&frosted) < contrast(&clear) * 0.85, "unreplayed panel lost its inherited glass Frost");
    edit(&mut r, Control::BackgroundBlur, 0.);
    assert_eq!(probe.draw(&mut r, "popup explicit zero restored").bytes, clear.bytes);

    // A warm static overlap must also update the lower Base coating inside the
    // optical stack, alongside the final display tint. No geometry/source change.
    r.set_oneiron_layout_glass(&[menu], &[(menu, 0.36)], &[]).unwrap();
    edit(&mut r, Control::Opacity, 0.5);
    edit(&mut r, Control::GlassGreen, 0.2);
    let before = probe.draw(&mut r, "warm Base coating");
    edit(&mut r, Control::GlassGreen, 0.8);
    let warm = probe.draw(&mut r, "edit Base coating without layout or replay changes");
    r.optics.as_mut().unwrap().frame.lens_valid = false;
    let fresh = probe.draw(&mut r, "reference fresh optical coating");
    assert_ne!(before.bytes, fresh.bytes);
    assert!(warm.bytes == fresh.bytes, "display-only coating invalidation left stale Base transmission");
    finish_hardware_fixture(&r, &errors);
}

#[test]
#[ignore = "explicit offscreen hardware Vulkan attachment depth regression"]
fn layered_attachment_sorts_with_local_raised_and_skips_unregistered_seats() {
    let (_, mut r, errors) = lens_hardware_fixture_with_options(FORMAT,
        RenderOptions { glass_reflections: false, ui_lights: false, ..Default::default() });
    setup(&mut r);
    r.set_composer_visible(false);
    r.set_ui_materials(crate::ui_material::UiMaterialSnapshot {
        glass: Some(slab(40.,35.,40.,40.)), emission: None,
    }).unwrap();
    let pane = ChatGlassSurface { surface: slab(20.,30.,90.,55.), clip: [20.,30.,110.,85.] };
    r.set_oneiron_layout_glass(&[], &[(pane,0.36)], &[]).unwrap();
    let attachment = r.scene.primitives.iter().position(|p| p.data[3] == 3001).unwrap();
    let front = r.scene.primitives[attachment].a[2] + r.scene.primitives[attachment].b[2];
    assert!(front > 0.36);
    assert!(!r.layered_seats().is_empty());
    let probe = Probe::new(&r);
    let frame = probe.draw(&mut r,"local Raised below mounted attachment");
    let guide = frame.guide[index(60,55)];
    assert_eq!(guide[3].floor(),3001.,"attachment must retain final front ownership: {guide:?}");
    assert!((guide[2] - (2.5-front)).abs() < 0.001,
        "guide must report the attachment front: {guide:?}");
    let registered = r.scene.primitives[attachment];
    for axis in 0..3 {
        r.scene.primitives[attachment] = registered;
        r.scene.primitives[attachment].b[axis] = 0.;
        assert!(r.layered_seats().is_empty(),"zero half-extent {axis} created an optical seat");
    }
    r.scene.primitives[attachment] = registered;
    r.scene.primitives[attachment].data[0] = 2;
    assert!(r.layered_seats().is_empty(),"wrong structural shape created an optical seat");
    r.scene.primitives[attachment] = registered;
    r.scene.primitives[attachment].data[1] = r.scene.materials.len() as u32;
    assert!(r.layered_seats().is_empty(),"unregistered material created an optical seat");
    r.scene.primitives[attachment] = registered;
    finish_hardware_fixture(&r,&errors);
}

#[test]
#[ignore = "explicit offscreen hardware Vulkan layered Screen regression"]
fn layered_screen_coats_each_seat_and_replaces_equal_depth_peers() {
    let (_, mut r, errors) = lens_hardware_fixture_with_options(FORMAT,
        RenderOptions { glass_reflections: false, ui_lights: false, ..Default::default() });
    setup(&mut r);
    r.set_composer_visible(false);
    let constant = media_at(W,H,|_,_| [120,160,200,255]);
    r.set_svg_dot_background(W,H,&constant,crate::dot_matrix::DotAnimation::Dawn).unwrap();
    let probe = Probe::new(&r);
    let wall = probe.draw(&mut r,"layered constant wall");
    assert!(r.transcript_guide_view().is_none(), "single-seat replay must skip unbudgeted HDR retirement snapshots");
    for control in [Control::GlassRed,Control::GlassGreen,Control::GlassBlue] { edit(&mut r,control,0.); }
    edit(&mut r,Control::Opacity,0.5);
    let pane = ChatGlassSurface {surface:slab(20.,30.,90.,55.),clip:[20.,30.,110.,85.]};
    r.set_oneiron_layout_glass(&[pane],&[(pane,0.36)],&[]).unwrap();
    let stack = probe.draw(&mut r,"Base then Raised optical coat");
    assert!(r.frame.layered.is_some());
    assert!(r.transcript_guide_view().is_some());
    let cached = probe.draw(&mut r,"unchanged layered cache");
    assert_eq!(cached.bytes,stack.bytes);
    assert!(!r.last_optical_passes[2],"static layered graph dispatched again");
    for c in 0..3 {
        let expected = wall.hdr[index(60,55)][c]*0.75*0.75;
        let actual = stack.hdr[index(60,55)][c];
        assert!((actual-expected).abs()<0.002,"coat seat {c}: {actual} vs {expected}");
    }
    r.set_oneiron_layout_glass(&[pane,pane],&[(pane,0.36)],&[]).unwrap();
    let peers = probe.draw(&mut r,"same-Z peer replaces its previous paint");
    assert!(peers.hdr.iter().zip(&stack.hdr).all(|(a,b)|a[..3]==b[..3]),
        "equal-depth peers added optical thickness");
    edit(&mut r,Control::BackgroundBlur,0.5);
    let blurred = probe.draw(&mut r,"upper Frost seeded from shaded Base");
    assert!(blurred.hdr.iter().flatten().all(|v|v.is_finite()));
    for c in 0..3 {
        assert!((blurred.hdr[index(60,55)][c]-stack.hdr[index(60,55)][c]).abs()<0.003,
            "constant shaded underlay lost DC through its Frost mip chain");
    }
    r.set_oneiron_layout_glass(&[],&[],&[]).unwrap();
    let retired = probe.draw(&mut r,"layered allocation retirement");
    assert!(r.frame.layered.is_none());
    assert_eq!(retired.hdr,wall.hdr);
    // A no-op Popup replay inherits already shaded Lower, and sees the
    // stable guide's Lower digit before its own optical dispatch.
    r.set_composer_visible(true);
    edit(&mut r,Control::BackgroundBlur,0.);
    r.set_oneiron_layout_glass_scoped(&[pane],&[],&[],&[(pane,0.36)]).unwrap();
    let scoped = probe.draw(&mut r,"history scope keeps two shaded donors under Composer");
    assert_eq!(scoped.guide[index(60,55)][3].floor(),3000.);
    for c in 0..3 {
        let expected=wall.hdr[index(60,55)][c]*0.75*0.75*0.75;
        assert!((scoped.hdr[index(60,55)][c]-expected).abs()<0.003,
            "Composer scope discarded its shaded history donor, channel {c}");
    }
    edit(&mut r,Control::Opacity,0.);
    edit(&mut r,Control::BackgroundBlur,0.);
    let popup = ChatGlassSurface {surface:slab(64.,40.,40.,30.),clip:[64.,40.,104.,70.]};
    r.set_oneiron_layout_glass(&[],&[(popup,0.62)],&[]).unwrap();
    let owner = r.foreground_transcript_owner(1).unwrap();
    let guide = r.transcript_guide_view().unwrap();
    let saved = r.device.create_buffer(&wgpu::BufferDescriptor {label:Some("Popup-entry composed guide"),
        size:u64::from(W*H*16),usage:wgpu::BufferUsages::COPY_DST|wgpu::BufferUsages::COPY_SRC,mapped_at_creation:false});
    let mut bands = Vec::new();
    r.render_into_with_glass_sources(false,false,&probe.target,&probe.view,
        Some(LOWER),None,Some(([64,40,40,30],owner)),|encoder,target,band| {
            bands.push(band);
            if band == 1 {
                let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    color_attachments:&[Some(wgpu::RenderPassColorAttachment {view:target,resolve_target:None,depth_slice:None,
                        ops:wgpu::Operations {load:wgpu::LoadOp::Clear(wgpu::Color {r:0.8,g:0.02,b:0.02,a:1.}),store:wgpu::StoreOp::Store}})],
                    ..Default::default()});
            } else {
                encoder.copy_texture_to_buffer(wgpu::TexelCopyTextureInfo {texture:guide.texture(),mip_level:0,
                    origin:wgpu::Origin3d::ZERO,aspect:wgpu::TextureAspect::All},
                    wgpu::TexelCopyBufferInfo {buffer:&saved,layout:wgpu::TexelCopyBufferLayout {
                        offset:0,bytes_per_row:Some(W*16),rows_per_image:Some(H)}},
                    wgpu::Extent3d {width:W,height:H,depth_or_array_layers:1});
            }
            Ok(())
        }).unwrap();
    assert_eq!(bands,vec![1,4]);
    let raw = readback(&r,(W*H*16) as usize,|encoder,dst|
        encoder.copy_buffer_to_buffer(&saved,0,dst,0,u64::from(W*H*16)));
    let at = index(84,55)*16;
    assert_eq!(lane(&raw[at..at+16],3),3000.+4./256.,"Popup replay missed composed Lower guide");
    // Read the production atlas after Popup copied its no-op source.
    let source = r.frame.transcript.as_ref().unwrap().crop.clone();
    let raw = readback(&r,(256*30) as usize,|encoder,dst| {
        encoder.copy_texture_to_buffer(wgpu::TexelCopyTextureInfo {texture:&source,mip_level:0,
            origin:wgpu::Origin3d {x:0,y:LOWER[3],z:0},aspect:wgpu::TextureAspect::All},
            wgpu::TexelCopyBufferInfo {buffer:dst,layout:wgpu::TexelCopyBufferLayout {
                offset:0,bytes_per_row:Some(512),rows_per_image:Some(30)}},
            wgpu::Extent3d {width:40,height:15,depth_or_array_layers:1});
    });
    let first = u16::from_le_bytes(raw[..2].try_into().unwrap());
    assert!(first>0x3800 && first<0x7c00,"Popup source reset shaded Lower to wallpaper: half {first:x}");
    finish_hardware_fixture(&r,&errors);
}

#[test]
#[ignore = "explicit offscreen hardware Vulkan layered direct-lamp regression"]
fn layered_screen_direct_lamp_is_composed_once_and_transmitted_by_popup() {
    use crate::ui_material::{UiLight,UiLightShape};
    let (_,mut r,errors)=lens_hardware_fixture_with_options(FORMAT,
        RenderOptions {glass_reflections:false,ui_lights:true,..Default::default()});
    setup(&mut r);
    edit(&mut r, Control::UiBrightness, 1.);
    let constant=media_at(W,H,|_,_|[40,40,40,255]);
    r.set_svg_dot_background(W,H,&constant,crate::dot_matrix::DotAnimation::Dawn).unwrap();
    let pane=ChatGlassSurface {surface:slab(20.,30.,90.,55.),clip:[20.,30.,110.,85.]};
    r.set_oneiron_layout_glass(&[pane],&[(pane,0.36),(pane,0.62)],&[]).unwrap();
    let probe=Probe::new(&r);
    let light=UiLight {id:77,center:[60.5,55.5],viewport:[W as f32,H as f32],
        color:[0.2,0.,0.],power:1.,shape:UiLightShape::Disc {radius:4.}};
    for opacity in [0.,0.5,1.] {
        edit(&mut r,Control::Opacity,opacity);
        r.set_ui_lights(&[]).unwrap();
        let dark=probe.draw(&mut r,"layered direct baseline");
        r.set_ui_lights(&[light]).unwrap();
        let lit=probe.draw(&mut r,"single lamp-plane interval through Popup");
        let delta=lit.hdr[index(60,55)][0]-dark.hdr[index(60,55)][0];
        let expected=0.2*(1.-opacity*opacity);
        assert!((delta-expected).abs()<0.004,"lamp repeated or lost behind Popup: {delta} vs {expected}");
    }
    // A .45 card separates the .395 Composer mount from the .495 UI plane.
    // The earlier mount is filtered once; the later ordinary lamp stays in front.
    r.set_oneiron_layout_glass(&[pane],&[(pane,0.36),(pane,0.45)],&[]).unwrap();
    edit(&mut r,Control::Opacity,0.5);
    r.set_ui_lights(&[]).unwrap();
    let dark=probe.draw(&mut r,"two real direct mount planes baseline");
    for (shape,expected) in [
        (UiLightShape::ComposerCorner {end:[80.5,55.5],stroke:4.,clip:None},0.15),
        (UiLightShape::Segment {end:[80.5,55.5],stroke:4.},0.2),
    ] {
        r.set_ui_lights(&[UiLight {center:[40.5,55.5],shape,..light}]).unwrap();
        let lit=probe.draw(&mut r,"real mount interval around local Raised");
        let delta=lit.hdr[index(60,55)][0]-dark.hdr[index(60,55)][0];
        assert!((delta-expected).abs()<0.004,"direct mount interval wrong: {delta} vs {expected}");
    }
    finish_hardware_fixture(&r,&errors);
}

#[test]
#[ignore = "explicit offscreen hardware Vulkan lower-glass boundary Frost regression"]
fn layered_upper_frost_blurs_the_shaded_lower_glass_boundary() {
    let (_, mut r, errors) = lens_hardware_fixture_with_options(FORMAT,
        RenderOptions { glass_reflections: false, ui_lights: false, ..Default::default() });
    setup(&mut r);
    r.set_svg_dot_background(W, H, &media_at(W, H, |_, _| [16, 16, 16, 255]),
        crate::dot_matrix::DotAnimation::Dawn).unwrap();
    r.set_glass_surface(slab(8., 20., 112., 66.)).unwrap();
    let lower = ChatGlassSurface { surface: slab(20., 30., 44., 45.), clip: [20., 30., 64., 75.] };
    r.set_oneiron_layout_glass(&[lower], &[], &[]).unwrap();
    for (control, value) in [(Control::GlassRed, 1.), (Control::GlassGreen, 0.),
        (Control::GlassBlue, 0.), (Control::Opacity, 0.6)] { edit(&mut r, control, value); }
    let composer = crate::appearance::UI_TARGETS.iter().position(|&(id, _)| id == 3000).unwrap();
    edit(&mut r, Control::Target, composer as f32);
    edit(&mut r, Control::Opacity, 0.);
    edit(&mut r, Control::GlassBrightness, 1.);
    edit(&mut r, Control::BackgroundBlur, 0.);
    let probe = Probe::new(&r);
    let clear = probe.draw(&mut r, "upper clear over a finite red lower pane");
    edit(&mut r, Control::BackgroundBlur, 0.5);
    let frost = probe.draw(&mut r, "upper Frost must spread the lower material boundary");
    assert_eq!(clear.guide, frost.guide);
    assert!(clear.hdr[index(63, 55)][0] > clear.hdr[index(65, 55)][0] + 0.01);
    assert!(frost.hdr[index(63, 55)][0] < clear.hdr[index(63, 55)][0] - 0.002);
    assert!(frost.hdr[index(65, 55)][0] > clear.hdr[index(65, 55)][0] + 0.002,
        "upper Frost sampled the wall instead of the shaded lower glass");
    edit(&mut r, Control::BackgroundBlur, 0.);
    assert_eq!(probe.draw(&mut r, "clear lower boundary restored").bytes, clear.bytes);
    finish_hardware_fixture(&r, &errors);
}

#[test]
#[ignore = "explicit offscreen hardware Vulkan multi-depth Popup replay regression"]
fn glass_sources_noop_popup_preserves_lower_popup_material_and_reflection() {
    let (_, mut r, errors) = lens_hardware_fixture_with_options(FORMAT,
        RenderOptions { glass_reflections: true, ui_lights: false, ..Default::default() });
    setup(&mut r);
    r.set_composer_visible(false);
    r.set_svg_dot_background(W, H, &media_at(W, H, |_, _| [84, 143, 196, 255]),
        crate::dot_matrix::DotAnimation::Dawn).unwrap();
    for (control, value) in [(Control::GlassRed, 0.8), (Control::GlassGreen, 0.1),
        (Control::GlassBlue, 0.2), (Control::Opacity, 0.5)] { edit(&mut r, control, value); }
    let lower = ChatGlassSurface { surface: slab(20., 30., 72., 48.), clip: [20., 30., 92., 78.] };
    let upper = ChatGlassSurface { surface: slab(40., 38., 72., 48.), clip: [40., 38., 112., 86.] };
    let probe = Probe::new(&r);
    // Reverse descriptor/depth order also proves capture follows the source
    // owner rather than the final seat, and later seats retire its crop.
    for (lower_z, upper_z) in [(0.57, 0.62), (0.42, 0.46), (0.62, 0.57)] {
        let mut unreflected = None::<Vec<[f32; 4]>>;
        for reflection in [0., 1.] {
            edit(&mut r, Control::ReflectionStrength, reflection);
            r.set_oneiron_layout_glass(&[], &[(lower, lower_z)], &[]).unwrap();
            let lower_only = probe.draw(&mut r, "lower Popup material/reflection baseline");
            r.set_oneiron_layout_glass(&[], &[(lower, lower_z), (upper, upper_z)], &[]).unwrap();
            let plain = probe.draw(&mut r, "two real overlapping Popup depths without replay");
            if let Some(reference) = &unreflected {
                assert!((0..3).any(|c| (plain.hdr[index(30, 55)][c] - reference[index(30, 55)][c]).abs() > 0.001),
                    "lower Popup reflection witness must contribute real RGB");
            } else { unreflected = Some(plain.hdr.clone()); }
            let owner = r.foreground_transcript_owner(2).unwrap();
            let mut calls = Vec::new();
            r.render_into_with_glass_sources(false, false, &probe.target, &probe.view,
                None, None, Some(([40, 38, 72, 48], owner)), |_, _, band| { calls.push(band); Ok(()) }).unwrap();
            assert_eq!(calls, vec![4], "foreground source paints exactly once at its owner seat");
            let n = (W * H) as usize;
            let raw = readback(&r, 48*n, |encoder, dst| {
                {
                    let mut pass = encoder.begin_compute_pass(&Default::default());
                    pass.set_pipeline(&probe.unpack);
                    pass.set_bind_group(0, &probe.inputs, &[]);
                    pass.dispatch_workgroups(W.div_ceil(8), H.div_ceil(8), 1);
                }
                encoder.copy_buffer_to_buffer(&probe.unpacked, 0, dst, 0, (48*n) as u64);
            });
            for (x, y) in [(60, 55), (76, 62), (100, 60), (30, 55)] { for c in 0..3 {
                let actual = pixel(&raw, 1, x, y)[c];
                let expected = plain.hdr[index(x, y)][c];
                assert!((actual - expected).abs() < 0.003,
                    "no-op Popup lost lower material/reflection at depths {lower_z}/{upper_z}, reflection {reflection}, {x},{y}, channel {c}: {actual} vs {expected}");
            } }
            let visible_owner = if upper_z > lower_z { owner } else { owner - 1 };
            assert_eq!(pixel(&raw, 0, 60, 55)[3], visible_owner as f32 + 100./256.,
                "actual foreground owner must select its source, including rank4");
            r.set_oneiron_layout_glass(&[], &[(lower, lower_z)], &[]).unwrap();
            assert_eq!(probe.draw(&mut r, "upper Popup close restores lower").bytes, lower_only.bytes);
        }
    }
    finish_hardware_fixture(&r, &errors);
}

fn contrast(frame: &Frame) -> f32 {
    (48..70).flat_map(|y| (36..88).map(move |x| (x, y)))
        .map(|(x, y)| (frame.hdr[index(x, y)][0] - frame.hdr[index(x+1, y)][0]).abs()).sum()
}
#[test]
#[ignore = "explicit offscreen hardware Vulkan Frost quality regression"]
fn glass_sources_quality_zero_blur_exact_constant_conserved_and_tiles_softened() {
    let (_, mut r, errors) = lens_hardware_fixture_with_options(FORMAT,
        RenderOptions { glass_reflections: false, ui_lights: false, ..Default::default() });
    setup(&mut r);
    let tiles = media_at(W, H, |x, y| { let c = if (x / 2 + y / 2) % 2 == 0 { 24 } else { 232 }; [c, c, c, 255] });
    r.update_media_background(1, 1, W, H, &tiles).unwrap();
    let probe = Probe::new(&r);
    let clear = probe.draw(&mut r, "quality zero-blur baseline");
    assert!(contrast(&clear) > 10., "high-frequency source witness missing");
    for quality in [1., 2., 3.] {
        edit(&mut r, Control::BlurQuality, quality);
        assert_eq!(probe.draw(&mut r, "quality zero blur exact bypass").bytes, clear.bytes);
        edit(&mut r, Control::BackgroundBlur, 0.5);
        let smooth = probe.draw(&mut r, "quality tile smoothing");
        assert!(contrast(&smooth) < contrast(&clear) * 0.6, "quality {quality} retained high-frequency tile differences");
        edit(&mut r, Control::BackgroundBlur, 0.);
    }
    let constant = media_at(W, H, |_, _| [84, 143, 196, 255]);
    r.update_media_background(1, 2, W, H, &constant).unwrap();
    let constant_clear = probe.draw(&mut r, "constant source clear baseline");
    for quality in [1., 2., 3.] {
        edit(&mut r, Control::BlurQuality, quality);
        edit(&mut r, Control::BackgroundBlur, 0.5);
        let smooth = probe.draw(&mut r, "quality constant color conservation");
        for y in 48..70 { for x in 36..88 { for c in 0..3 {
            assert!((smooth.hdr[index(x, y)][c] - constant_clear.hdr[index(x, y)][c]).abs() < 0.003,
                "quality {quality} changed constant color at {x},{y}, channel {c}");
        } } }
    }
    finish_hardware_fixture(&r, &errors);
}
