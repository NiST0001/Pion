pub use gpui_wgpu::wgpu;
#[path = "../../gpui-wgpu/src/text_outline.rs"]
mod text_outline;
use text_outline::{params_bytes, TextOutlineRegion};

#[test]
fn outline_uniform_and_geometry_contract() {
    let region = TextOutlineRegion { origin: [7, 8], size: [20, 30] };
    let bytes = params_bytes(Some(region), 1.5);
    let words: Vec<u32> = bytes.chunks_exact(4).map(|b| u32::from_ne_bytes(b.try_into().unwrap())).collect();
    assert_eq!(words, [7, 8, 20, 30, 1, 1.5f32.to_bits(), 0, 0]);
    assert_eq!(params_bytes(None, 0.0), [0; 32]);
    assert_eq!(params_bytes(Some(region), f32::NAN), [0; 32]);
    assert_eq!(region.clipped([10, 12]), Some(TextOutlineRegion { origin: [7, 8], size: [3, 4] }));
    assert_eq!(region.clipped([7, 12]), None);
    let common = include_str!("../../gpui-wgpu/src/text_outline.wgsl");
    assert!(common.contains("fn outline_radius_for_quad(bounds: Bounds, transform: TransformationMatrix)"));
    assert!(common.contains("all(lo < region_hi) && all(hi > region_lo)"));
    assert!(common.contains("length(matrix * vec2f(bounds.size.x, 0.0))"));
    assert!(common.contains("length(matrix * vec2f(0.0, bounds.size.y))"));
    for source in [include_str!("../../gpui-wgpu/src/shaders.wgsl"), include_str!("../../gpui-wgpu/src/shaders_subpixel.wgsl")] {
        assert!(source.contains("outline_radius_for_quad(sprite.bounds, sprite.transformation)"));
        assert!(source.contains("outline_unit_vertex(vertex, sprite.bounds, sprite.transformation, radius)"));
        assert!(source.contains("distance_from_clip_rect_transformed(unit_vertex"));
        assert!(source.contains("dpdx(input.tile_position)"));
    }
    // A 20x10 glyph at 2x scale gains one physical pixel on each side.
    let extension = [1.0f32 / 40.0, 1.0 / 20.0];
    assert!((extension[0] * 40.0 - 1.0).abs() < 1e-6);
    assert!((extension[1] * 20.0 - 1.0).abs() < 1e-6);
}

// Uses the production vertex, fragment and atlas sampler; no desktop capture or font dependency.
#[test]
#[ignore = "requires explicitly authorized non-CPU Vulkan GPU"]
fn gpu_mono_outline_real_shader() {
    use std::sync::mpsc;
    use wgpu::util::DeviceExt;
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor { backends: wgpu::Backends::VULKAN, ..wgpu::InstanceDescriptor::new_without_display_handle() });
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions { power_preference: wgpu::PowerPreference::HighPerformance, force_fallback_adapter: false, compatible_surface: None, ..Default::default() })).expect("adapter");
    let info = adapter.get_info();
    assert_eq!(info.backend, wgpu::Backend::Vulkan);
    assert_ne!(info.device_type, wgpu::DeviceType::Cpu);
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor { label: Some("outline-test"), required_features: wgpu::Features::empty(), required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()), ..Default::default() })).expect("device");
    let source = format!("{}\n{}\n{}", include_str!("../../gpui-wgpu/src/text_outline.wgsl"), include_str!("../../gpui-wgpu/src/shaders.wgsl"), include_str!("../../gpui-wgpu/src/shaders_storage.wgsl"));
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("actual mono shader"), source: wgpu::ShaderSource::Wgsl(source.into()) });
    let uniform = |binding| wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::VERTEX_FRAGMENT, ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None }, count: None };
    let globals_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries: &[uniform(0), uniform(1), uniform(2)] });
    let sprite_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries: &[wgpu::BindGroupLayoutEntry { binding: 0, visibility: wgpu::ShaderStages::VERTEX, ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: true }, has_dynamic_offset: false, min_binding_size: None }, count: None }] });
    let atlas_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries: &[
        wgpu::BindGroupLayoutEntry { binding: 0, visibility: wgpu::ShaderStages::VERTEX_FRAGMENT, ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false }, count: None },
        wgpu::BindGroupLayoutEntry { binding: 1, visibility: wgpu::ShaderStages::VERTEX_FRAGMENT, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), count: None },
    ] });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[Some(&globals_layout), Some(&sprite_layout), Some(&atlas_layout)], immediate_size: 0 });
    let buffer = |contents: &[u8]| device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents, usage: wgpu::BufferUsages::UNIFORM });
    let mut global_bytes = [0u8; 16];
    global_bytes[..4].copy_from_slice(&10.0f32.to_ne_bytes());
    global_bytes[4..8].copy_from_slice(&5.0f32.to_ne_bytes());
    let globals = buffer(&global_bytes);
    let gamma = buffer(&[0;32]);
    let atlas = device.create_texture(&wgpu::TextureDescriptor { label: None, size: wgpu::Extent3d { width: 8, height: 3, depth_or_array_layers: 1 }, mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format: wgpu::TextureFormat::R8Unorm, usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING, view_formats: &[] });
    queue.write_texture(wgpu::TexelCopyTextureInfo { texture: &atlas, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All }, &[0,0,0,0,0,0,255,255, 255,0,0,255,0,0,255,255, 0,0,0,0,0,0,255,255], wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(8), rows_per_image: Some(3) }, wgpu::Extent3d { width: 8, height: 3, depth_or_array_layers: 1 });
    let atlas_view = atlas.create_view(&Default::default());
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor { mag_filter: wgpu::FilterMode::Linear, min_filter: wgpu::FilterMode::Linear, ..Default::default() });
    let atlas_bind = device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &atlas_layout, entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&atlas_view) }, wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&sampler) }] });
    for format in [wgpu::TextureFormat::Rgba8Unorm, wgpu::TextureFormat::Rgba8UnormSrgb, wgpu::TextureFormat::Bgra8Unorm, wgpu::TextureFormat::Bgra8UnormSrgb] {
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor { label: None, layout: Some(&layout), vertex: wgpu::VertexState { module: &module, entry_point: Some("vs_mono_sprite"), buffers: &[], compilation_options: Default::default() }, fragment: Some(wgpu::FragmentState { module: &module, entry_point: Some("fs_mono_sprite"), targets: &[Some(wgpu::ColorTargetState { format, blend: Some(wgpu::BlendState::ALPHA_BLENDING), write_mask: wgpu::ColorWrites::ALL })], compilation_options: Default::default() }), primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleStrip, ..Default::default() }, depth_stencil: None, multisample: Default::default(), multiview_mask: None, cache: None });
        for (enabled, clipped, disjoint) in [(true, false, false), (true, true, false), (false, false, false), (false, true, false), (true, false, true)] {
            // WGSL MonochromeSprite: order/pad, tile, bounds, content mask,
            // HSLA, then column-major identity transform and translation (112 bytes).
            fn floats(values: &[f32]) -> impl Iterator<Item = u32> + '_ {
                values.iter().map(|v| v.to_bits())
            }
            let words: Vec<u32> = [0, 0, 0, 0, 0, 0, 0, 0, 6, 3].into_iter()
                .chain(floats(&[1.0, 1.0, 6.0, 3.0]))
                .chain(floats(&[0.0, 0.0, if clipped { 4.0 } else { 10.0 }, 5.0]))
                .chain(floats(&[0.0, 0.0, 0.8, 0.5]))
                .chain(floats(&[1.0, 0.0, 0.0, 1.0, 0.0, 0.0]))
                .collect();
            assert_eq!(words.len(), 28);
            let sprite_bytes: Vec<u8> = words.iter().flat_map(|word| word.to_ne_bytes()).collect();
            let sprite = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: &sprite_bytes, usage: wgpu::BufferUsages::STORAGE });
            let sprite_bind = device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &sprite_layout, entries: &[wgpu::BindGroupEntry { binding: 0, resource: sprite.as_entire_binding() }] });
            let region = if disjoint {
                TextOutlineRegion { origin: [8,0], size: [2,5] }
            } else {
                TextOutlineRegion { origin: [0,0], size: [10,5] }
            };
            let params = buffer(&params_bytes(enabled.then_some(region), 1.0));
            let bind = device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &globals_layout, entries: &[wgpu::BindGroupEntry { binding: 0, resource: globals.as_entire_binding() }, wgpu::BindGroupEntry { binding: 1, resource: gamma.as_entire_binding() }, wgpu::BindGroupEntry { binding: 2, resource: params.as_entire_binding() }] });
            let target = device.create_texture(&wgpu::TextureDescriptor { label: None, size: wgpu::Extent3d { width: 10, height: 5, depth_or_array_layers: 1 }, mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format, usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC, view_formats: &[] });
            let view = target.create_view(&Default::default());
            let readback = device.create_buffer(&wgpu::BufferDescriptor { label: None, size: 1280, usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
            let mut encoder = device.create_command_encoder(&Default::default());
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor { label: None, color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &view, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::WHITE), store: wgpu::StoreOp::Store } })], depth_stencil_attachment: None, timestamp_writes: None, occlusion_query_set: None, multiview_mask: None });
                pass.set_pipeline(&pipeline); pass.set_bind_group(0, &bind, &[]); pass.set_bind_group(1, &sprite_bind, &[]); pass.set_bind_group(2, &atlas_bind, &[]); pass.draw(0..4, 0..1);
            }
            encoder.copy_texture_to_buffer(wgpu::TexelCopyTextureInfo { texture: &target, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All }, wgpu::TexelCopyBufferInfo { buffer: &readback, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(256), rows_per_image: Some(5) } }, wgpu::Extent3d { width: 10, height: 5, depth_or_array_layers: 1 });
            queue.submit([encoder.finish()]);
            let (tx, rx) = mpsc::channel(); readback.map_async(wgpu::MapMode::Read, .., move |v| { let _ = tx.send(v); });
            device.poll(wgpu::PollType::wait_indefinitely()).expect("completion"); rx.recv().unwrap().unwrap();
            let data = readback.get_mapped_range(..).unwrap();
            let pixel = |x: usize, y: usize| &data[y * 256 + x * 4..y * 256 + x * 4 + 4];
            let check = |x, y, expected: i32, label| {
                let rgba = pixel(x, y);
                for channel in &rgba[..3] {
                    assert!((*channel as i32 - expected).abs() <= 4, "{format:?} enabled={enabled} clipped={clipped} disjoint={disjoint} {label}: {rgba:?}");
                }
                assert_eq!(rgba[3], 255, "white background stays opaque: {rgba:?}");
            };
            let fill = if format.is_srgb() { 243 } else { 230 };
            check(1, 2, fill, "fill, opacity applied once");
            check(0, 2, if enabled && !disjoint { if format.is_srgb() { 188 } else { 128 } } else { 255 }, "expanded black outline or disjoint bypass");
            check(4, 2, if clipped { 255 } else { fill }, "content mask");
            check(6, 2, 255, "tile boundary");
            check(7, 2, 255, "neighbor tile");
            drop(data); readback.unmap();
        }
    }
}
