//! Explicit same-device integration of the production Screen renderer and GPUI replay.
use super::*;
use pion_raytrace_lab::{
    glass_surface::{ChatGlassSurface, GlassSurface},
    panel::{Control, PanelDraw, PanelEdit},
    renderer::{RenderOptions, Renderer},
};

const SIZE: wgpu::Extent3d = wgpu::Extent3d { width: 32, height: 32, depth_or_array_layers: 1 };

fn slab(x: f32, y: f32, width: f32, height: f32) -> GlassSurface {
    GlassSurface { x, y, width, height, corner_radius: 0., viewport_width: 32., viewport_height: 32. }
}

// Read the callback's real HDR source and the renderer's current guide without
// requiring any production readback API or substituting a synthetic guide.
struct Witness {
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
}
impl Witness {
    fn new(device: &wgpu::Device) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Screen + GPUI source witness"),
            source: wgpu::ShaderSource::Wgsl(r#"
@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var guide: texture_2d<f32>;
@group(0) @binding(2) var<storage, read_write> pixels: array<vec4f>;
@compute @workgroup_size(8, 8) fn inspect(@builtin(global_invocation_id) p: vec3u) {
    if (p.x >= 32u || p.y >= 32u) { return; }
    let i = p.y * 32u + p.x;
    pixels[i] = textureLoad(source, vec2i(p.xy), 0);
    pixels[1024u + i] = textureLoad(guide, vec2i(p.xy), 0);
}"#.into()),
        });
        let texture = |binding| wgpu::BindGroupLayoutEntry {
            binding, visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2, multisampled: false }, count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("real source and guide witness"), entries: &[texture(0), texture(1), wgpu::BindGroupLayoutEntry {
                binding: 2, visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: false },
                    has_dynamic_offset: false, min_binding_size: None }, count: None,
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None, bind_group_layouts: &[Some(&layout)], immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("inspect actual composited replay"), layout: Some(&pipeline_layout), module: &shader,
            entry_point: Some("inspect"), compilation_options: Default::default(), cache: None,
        });
        Self { pipeline, layout }
    }
    fn encode(&self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder,
        source: &wgpu::TextureView, guide: &wgpu::TextureView) -> wgpu::Buffer {
        let output = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("source witness storage"), size: 32768,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC, mapped_at_creation: false,
        });
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("source witness readback"), size: 32768,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false,
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None, layout: &self.layout, entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(source) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(guide) },
                wgpu::BindGroupEntry { binding: 2, resource: output.as_entire_binding() },
            ],
        });
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups(4, 4, 1);
        }
        encoder.copy_buffer_to_buffer(&output, 0, &readback, 0, 32768);
        readback
    }
}
fn mapped(device: &wgpu::Device, buffer: &wgpu::Buffer) -> anyhow::Result<Vec<u8>> {
    let (tx, rx) = std::sync::mpsc::channel();
    buffer.slice(..).map_async(wgpu::MapMode::Read, move |r| { let _ = tx.send(r); });
    device.poll(wgpu::PollType::Wait { submission_index: None, timeout: Some(std::time::Duration::from_secs(30)) })?;
    rx.recv_timeout(std::time::Duration::from_secs(30))??;
    let bytes = buffer.slice(..).get_mapped_range()?.to_vec();
    buffer.unmap();
    Ok(bytes)
}
fn pixel(bytes: &[u8], plane: usize, x: usize, y: usize) -> [f32; 4] {
    let at = (plane * 1024 + y * 32 + x) * 16;
    std::array::from_fn(|c| f32::from_le_bytes(bytes[at + c * 4..at + c * 4 + 4].try_into().unwrap()))
}

#[test]
#[ignore = "explicit same-device Screen/GPUI headless GPU integration"]
fn headless_raytrace_composited_popup_uses_actual_gpui_replay_and_guide() -> anyhow::Result<()> {
    let mut gpui = WgpuHeadlessRenderer::new()?;
    let device = gpui.core.resources.device.clone();
    let queue = gpui.core.resources.queue.clone();
    let mut raytrace = gpui::block_on(Renderer::new_shared_with_loss(&gpui.context.adapter,
        device.as_ref().clone(), queue.as_ref().clone(), (32, 32), gpui.core.target_format,
        RenderOptions { glass_reflections: false, ui_lights: false, ..Default::default() }, false,
        gpui.context.errors().loss_state())).map_err(anyhow::Error::msg)?;
    raytrace.set_oneiron_ui(true).map_err(anyhow::Error::msg)?;
    raytrace.set_dawn_procedural_background(619).map_err(anyhow::Error::msg)?;
    raytrace.set_glass_panels(None, Some(slab(8., 8., 16., 4.))).map_err(anyhow::Error::msg)?;
    // Only the left part of the red body is covered; the source crop extends
    // beyond the actual Composer, exposing erroneous crop-wide retirement.
    raytrace.set_glass_surface(slab(8.25, 8., 4.5, 16.)).map_err(anyhow::Error::msg)?;
    raytrace.set_ui_lights(&[]).map_err(anyhow::Error::msg)?;
    for (control, value) in [(Control::Glass, 1.), (Control::GlassBrightness, 1.),
        (Control::GlassRed, 0.05), (Control::GlassGreen, 0.2), (Control::GlassBlue, 0.9),
        (Control::Opacity, 0.65), (Control::ReflectionStrength, 0.), (Control::BackgroundBlur, 0.),
        (Control::GlassDispersion, 0.), (Control::AntiAlias, 0.), (Control::Sharpen, 0.), (Control::Exposure, 0.)] {
        raytrace.apply_panel_edit(PanelEdit::scalar(control, value)).map_err(anyhow::Error::msg)?;
    }
    let witness = Witness::new(&device);
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("Screen GPUI integration final target"), size: SIZE, mip_level_count: 1, sample_count: 1,
        dimension: wgpu::TextureDimension::D2, format: gpui.core.target_format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC, view_formats: &[],
    });
    let view = target.create_view(&Default::default());
    let (mut scene, span) = crate::transcript_glass::tests::overlapping_sources_scene(!gpui.core.target_format.is_srgb());
    // The fixture's last quad is Popup's foreground. Leave the real Composer
    // foreground (green) intact so its exclusion from body retirement is visible.
    assert_eq!(scene.quads.pop().unwrap().background.as_solid(), Some(gpui::white()));
    let crop = [8, 8, 16, 16];
    let mut finals = Vec::new();
    let mut popup_witnesses = Vec::new();
    for popup_open in [false, true, false] {
        let popup = ChatGlassSurface { surface: slab(8., 8., 16., 16.), clip: [8., 8., 24., 24.] };
        let popup_surfaces = [(popup, 0.62)];
        raytrace.set_oneiron_layout_glass(&[], if popup_open { &popup_surfaces[..] } else { &[] }, &[])
            .map_err(anyhow::Error::msg)?;
        let owner = popup_open.then(|| raytrace.foreground_transcript_owner(1).unwrap());
        let guide = raytrace.transcript_guide_view();
        assert_eq!(guide.is_some(), popup_open, "only layered replay allocates retirement snapshots");
        let mut calls = Vec::new();
        let mut offset = 0;
        raytrace.render_into_with_glass_sources(false, &PanelDraw::default(), 1., false, &target, &view,
            Some(crop), Some(crop), owner.map(|owner| (crop, owner)), |encoder, source, band| {
                calls.push(band);
                if band == 4 { popup_witnesses.push(witness.encode(&device, encoder, source, guide.as_ref().unwrap())); }
                gpui.core.paint_transcript_source(&scene, &span, band,
                    Size { width: DevicePixels(32), height: DevicePixels(32) }, wgpu::CompositeAlphaMode::Opaque,
                    None, encoder, source, &mut offset, guide.as_ref().filter(|_| band == 4).map(|guide| (guide, 3)))
                    .map_err(|error| error.to_string())?;
                if band == 4 { popup_witnesses.push(witness.encode(&device, encoder, source, guide.as_ref().unwrap())); }
                Ok(())
            }).map_err(anyhow::Error::msg)?;
        assert_eq!(calls, if popup_open { vec![1, 2, 4] } else { vec![1, 2] });
        assert!(offset > 0, "real GPUI instances were uploaded");
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("close restoration readback"), size: 8192,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(target.as_image_copy(), wgpu::TexelCopyBufferInfo {
            buffer: &buffer, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(256), rows_per_image: Some(32) },
        }, SIZE);
        queue.submit([encoder.finish()]);
        finals.push(mapped(&device, &buffer)?);
    }
    let before = mapped(&device, &popup_witnesses[0])?;
    let after = mapped(&device, &popup_witnesses[1])?;
    let covered = pixel(&before, 0, 10, 14);
    let covered_guide = pixel(&before, 1, 10, 14)[3];
    assert!(covered_guide.fract() > 0., "Composer contributed actual replay coverage: {covered_guide}");
    assert!(covered[2] > 0.02 && covered[0] < 0.8, "Composer tint reached Popup's initialized source: {covered:?}");
    assert_eq!(pixel(&after, 0, 10, 14), covered, "covered body preserves already shaded Composer exactly");
    let exposed_guide = pixel(&before, 1, 14, 14)[3];
    assert_eq!(exposed_guide.fract(), 0., "crop alone grants no coverage: {exposed_guide}");
    assert_eq!(pixel(&after, 0, 14, 14), [1., 0., 0., 1.], "uncovered red body remains sharp");
    let mut partial = false;
    for y in 13..16 { for x in 8..16 {
        let guide = pixel(&before, 1, x, y)[3];
        let packed = (guide.fract() * 256.).round() as u32;
        let count = (packed % 5 + packed / 5 % 5).min(4);
        partial |= (1..4).contains(&count);
        let base = pixel(&before, 0, x, y);
        let actual = pixel(&after, 0, x, y);
        let red = [1., 0., 0., 1.];
        for c in 0..4 {
            let expected = base[c] + (red[c] - base[c]) * (1. - count as f32 * 0.25);
            assert!((actual[c] - expected).abs() < 0.002,
                "real coverage {count}/4 at {x},{y}, channel {c}: {actual:?}, base {base:?}");
        }
    } }
    assert!(partial, "subpixel Composer edge exercised actual partial guide coverage");
    assert_eq!(pixel(&after, 0, 20, 10), pixel(&before, 0, 20, 10),
        "Topbar's own covered blue ink preserves its already shaded source");
    assert_eq!(pixel(&after, 0, 10, 20), [0., 1., 0., 1.], "Composer foreground survives body retirement");
    assert_eq!(pixel(&before, 0, 2, 2), pixel(&after, 0, 2, 2), "local replay preserves outside pixels");
    assert_ne!(finals[0], finals[1], "Popup actually participates in final Screen optics");
    assert_eq!(finals[0], finals[2], "closing Popup restores the original preceding-layer Scene");
    gpui.check_gpu_errors()?;
    Ok(())
}
