pub use gpui_wgpu::wgpu;
#[path = "../../gpui-wgpu/src/text_outline.rs"]
mod text_outline;
use text_outline::{MONO_GLYPH_TAG, PARAMS_SIZE, SenderGlow, TextOutline, TitleGlow, params_bytes};

#[test]
fn outline_uniform_and_geometry_contract() {
    let base = TextOutline { radius: 1.5, title_glow: None, sender_glow: None };
    let glow = TitleGlow { bounds: [1.0, 2.0, 7.0, 9.0], strength: 0.8, color: [0.25, 0.9, 1.0] };
    let sender = SenderGlow { bounds: [90.0, 100.0, 140.0, 125.0], strength: 0.5 };
    let with_glow = |title_glow| Some(TextOutline { title_glow: Some(title_glow), ..base });
    let both = TextOutline { title_glow: Some(glow), sender_glow: Some(sender), ..base };
    let bytes = params_bytes(Some(both));
    assert_eq!(bytes.len(), 64);
    let words: Vec<f32> = bytes.chunks_exact(4).map(|b| f32::from_ne_bytes(b.try_into().unwrap())).collect();
    assert_eq!(words, [1.5, 0.8, 0.5, 0.0, 1.0, 2.0, 7.0, 9.0, 0.25, 0.9, 1.0, 0.0, 90.0, 100.0, 140.0, 125.0]);
    let clamped_sender = params_bytes(Some(TextOutline { sender_glow: Some(SenderGlow { strength: 2.0, ..sender }), ..both }));
    assert_eq!(&clamped_sender[8..12], &1.0f32.to_ne_bytes());
    for invalid in [SenderGlow { strength: 0.0, ..sender }, SenderGlow { strength: f32::NAN, ..sender },
        SenderGlow { bounds: [90.0, 125.0, 140.0, 100.0], ..sender }] {
        assert_eq!(params_bytes(Some(TextOutline { sender_glow: Some(invalid), ..both })), params_bytes(with_glow(glow)));
    }
    let clamped = params_bytes(with_glow(TitleGlow { strength: 2.0, color: [-0.5, 0.9, 2.0], ..glow }));
    assert_eq!(&clamped[4..8], &1.0f32.to_ne_bytes());
    assert_eq!(&clamped[32..36], &0.0f32.to_ne_bytes());
    assert_eq!(&clamped[40..44], &1.0f32.to_ne_bytes());
    let baseline = params_bytes(Some(base));
    assert_eq!(&baseline[..4], &1.5f32.to_ne_bytes());
    assert_eq!(&baseline[4..], &[0; PARAMS_SIZE - 4]);
    assert_eq!(&params_bytes(Some(TextOutline { radius: 8.0, ..base }))[..4], &4.0f32.to_ne_bytes());
    assert_eq!(params_bytes(None), [0; PARAMS_SIZE]);
    for radius in [f32::NAN, f32::INFINITY, 0.0, -1.0] {
        assert_eq!(params_bytes(Some(TextOutline { radius, ..both })), [0; PARAMS_SIZE]);
    }
    for invalid in [
        TitleGlow { strength: f32::NAN, ..glow },
        TitleGlow { strength: 0.0, ..glow },
        TitleGlow { bounds: [0.0, 0.0, f32::INFINITY, 5.0], ..glow },
        TitleGlow { bounds: [0.0, 0.0, 0.0, 5.0], ..glow },
        TitleGlow { color: [0.0, f32::NAN, 1.0], ..glow },
    ] {
        assert_eq!(params_bytes(with_glow(invalid)), baseline);
        assert_eq!(params_bytes(Some(TextOutline { title_glow: Some(invalid), ..both })),
            params_bytes(Some(TextOutline { title_glow: None, ..both })));
    }
    let common = include_str!("../../gpui-wgpu/src/text_outline.wgsl");
    assert!(common.contains(&format!("const MONO_GLYPH_TAG: u32 = 0x{MONO_GLYPH_TAG:08x}u")));
    let mono = include_str!("../../gpui-wgpu/src/shaders.wgsl");
    assert!(mono.contains("(sprite.tile.padding & MONO_GLYPH_TAG) != 0u"));
    assert!(common.contains("length(matrix * vec2f(bounds.size.x, 0.0))"));
    assert!(common.contains("length(matrix * vec2f(0.0, bounds.size.y))"));
    assert!(common.contains("glow_contains(text_outline.title_bounds, center)"));
    assert!(!common.contains("glow_contains(text_outline.sender_bounds, center)"));
    assert!(common.contains("text_outline.sender_bounds == vec4f(clip.origin, clip.origin + clip.size)"));
    assert!(common.contains("expanded_glyph_intersects_clip(center, bounds, transform, tile, glow_outer_radius(radius), clip)"));
    assert!(common.contains("bounds.size * (vec2f(0.5) + outline_unit_extension(bounds, transform, tile, radius))"));
    assert!(common.contains("all(position >= bounds.xy) && all(position < bounds.zw)"));
    assert!(common.contains("glow_contains(text_outline.sender_bounds, position)"));
    assert!(common.contains("glow_contains(text_outline.title_bounds, position)"));
    assert!(common.contains("max(rim - base_stroke, 0.0)"));
    assert!(common.contains("max(base_stroke, max(outer, rim))"));
    for source in [include_str!("../../gpui-wgpu/src/shaders.wgsl"), include_str!("../../gpui-wgpu/src/shaders_subpixel.wgsl")] {
        assert!(source.contains("text_outline.radius"));
        assert!(source.contains("outline_unit_vertex(vertex, sprite.bounds, sprite.transformation, sprite.tile, extent)"));
        assert!(source.contains("distance_from_clip_rect_transformed(unit_vertex"));
        assert!(source.contains("dpdx(input.tile_position)"));
        assert!(source.contains("glyph_glow_scopes(radius, sprite.bounds, sprite.transformation, sprite.tile, sprite.content_mask)"));
        assert!(source.contains("fragment_glow(scopes, input.position.xy)"));
        assert!(source.contains("input.outline_radius, raw_stroke, stroke)"));
        assert!(source.contains("glow_strength(glow)"));
    }
    // A 20x10 glyph at 2x scale gains one physical pixel of stroke sampling on each side, before the bilinear fringe.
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
    eprintln!("outline readback adapter: {info:?}");
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor { label: Some("outline-test"), required_features: wgpu::Features::empty(), required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()), ..Default::default() })).expect("device");
    let source = format!("{}\n{}\n{}", include_str!("../../gpui-wgpu/src/text_outline.wgsl"), include_str!("../../gpui-wgpu/src/shaders.wgsl"), include_str!("../../gpui-wgpu/src/shaders_storage.wgsl"));
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("actual mono shader"), source: wgpu::ShaderSource::Wgsl(source.into()) });
    let uniform = |binding| wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::VERTEX_FRAGMENT, ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: if binding == 2 { std::num::NonZeroU64::new(PARAMS_SIZE as u64) } else { None } }, count: None };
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
        for (enabled, clipped, svg, fractional, title_right, sender) in [
            (true, false, false, false, None, None), (true, true, false, false, None, None),
            (false, false, false, false, None, None), (false, true, false, false, None, None),
            (true, false, true, false, None, None), (true, false, false, true, None, None),
            (true, false, false, false, Some(5.5), None), // translated glyph center at x=5 is inside
            (true, true, false, false, Some(5.5), None),
            (true, false, true, false, Some(5.5), None),
            (true, false, false, false, Some(5.0), None), // title center exactly at R
            // (content mask R, sender R); the translated glyph starts at x=2, center x=5.
            (true, false, false, false, None, Some((3.5, 3.5))),
            (true, false, false, false, None, Some((2.0, 2.0))), // only expanded geometry intersects
            (true, false, false, false, None, Some((0.5, 0.5))), // halo pixel center exactly at R
            (true, false, false, false, None, Some((3.5, 3.0))), // differently clipped neighbor
            (true, false, true, false, None, Some((3.5, 3.5))), // untagged SVG
        ] {
            let translated = title_right.is_some() || sender.is_some();
            let offset = usize::from(fractional || translated);
            let radius = if fractional { 1.25 } else { 1.0 };
            // WGSL MonochromeSprite: order/pad, tile, bounds, content mask,
            // HSLA, then column-major identity transform and translation (112 bytes).
            fn floats(values: &[f32]) -> impl Iterator<Item = u32> + '_ {
                values.iter().map(|v| v.to_bits())
            }
            let words: Vec<u32> = [0, 0, 0, 0, 0, if svg { 0 } else { MONO_GLYPH_TAG }, 0, 0, 6, 3].into_iter()
                .chain(floats(&[1.0 + u8::from(fractional) as f32, 1.0, 6.0, 3.0]))
                .chain(floats(&[0.0, 0.0, sender.map_or(if clipped { 4.0 } else { 10.0 }, |(clip_right, _)| clip_right), 5.0]))
                .chain(floats(&[0.0, 0.0, 0.8, 0.5]))
                .chain(floats(&[1.0, 0.0, 0.0, 1.0, u8::from(translated) as f32, 0.0]))
                .collect();
            assert_eq!(words.len(), 28);
            let sprite_bytes: Vec<u8> = words.iter().flat_map(|word| word.to_ne_bytes()).collect();
            let sprite = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: &sprite_bytes, usage: wgpu::BufferUsages::STORAGE });
            let sprite_bind = device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &sprite_layout, entries: &[wgpu::BindGroupEntry { binding: 0, resource: sprite.as_entire_binding() }] });
            let title_glow = title_right.map(|right| TitleGlow { bounds: [0.5, 0.0, right, 5.0], strength: 0.8, color: [0.24, 0.90, 1.0] });
            let sender_glow = sender.map(|(_, right)| SenderGlow { bounds: [0.0, 0.0, right, 5.0], strength: 1.0 });
            let params = buffer(&params_bytes(enabled.then_some(TextOutline { radius, title_glow, sender_glow })));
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
                    assert!((*channel as i32 - expected).abs() <= 4, "{format:?} enabled={enabled} radius={radius} clipped={clipped} svg={svg} {label}: {rgba:?}");
                }
                assert_eq!(rgba[3], 255, "white background stays opaque: {rgba:?}");
            };
            let fill = if format.is_srgb() { 243 } else { 230 };
            let dark = if format.is_srgb() { 188 } else { 128 };
            let (red, blue) = match format {
                wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb => (2, 0),
                _ => (0, 2),
            };
            if let Some((clip_right, scope_right)) = sender {
                let admitted = !svg && clip_right == scope_right;
                if admitted && clip_right == 0.5 {
                    check(0, 2, 255, "no halo at the exclusive clip edge");
                    check(2, 2, 255, "clipped glyph core");
                } else if admitted {
                    let halo = pixel(0, 2);
                    assert!(i32::from(halo[red]) - i32::from(halo[blue]) > 5,
                        "{format:?} orange halo with glyph center outside {clip_right}: {halo:?}");
                    if clip_right > 2.0 {
                        let core = pixel(2, 2);
                        assert!(i32::from(core[red]) >= fill + 8, "{format:?} warm core: {core:?}");
                    } else {
                        check(2, 2, 255, "clipped glyph core");
                    }
                } else {
                    check(0, 2, 255, "sender clip mismatch or SVG bypass");
                    check(2, 2, fill, "original foreground");
                }
                check(1, 2, if svg || clip_right == 0.5 { 255 } else { dark }, "original black coverage and opacity");
                check(4, 2, 255, "sender content mask");
                check(8, 2, 255, "neighbor tile");
                drop(data); readback.unmap();
                continue;
            }
            if title_right == Some(5.5) && !svg {
                let core = pixel(2, 2);
                assert!(core[..3].iter().all(|&c| i32::from(c) >= fill + 8), "{format:?} near-white core: {core:?}");
                let rim = pixel(1, 2);
                assert!(i32::from(rim[blue]) - i32::from(rim[red]) > 20 && i32::from(rim[1]) - i32::from(rim[red]) > 15, "{format:?} cyan contour: {rim:?}");
                let outer = pixel(0, 2);
                assert!(i32::from(rim[blue]) - i32::from(outer[blue]) > 10, "{format:?} dark outer contour: {outer:?}, rim {rim:?}");
                assert!(core[3] == 255 && rim[3] == 255 && outer[3] == 255);
            } else {
                check(1 + offset, 2, fill, "fill, opacity applied once");
            }
            let fringe = if format.is_srgb() { 240 } else { 223 };
            if translated {
                if title_right == Some(5.0) || svg {
                    check(1, 2, if svg { 255 } else if format.is_srgb() { 188 } else { 128 }, "title center or SVG bypass");
                    check(0, 2, 255, "no title extension");
                }
            } else if fractional {
                // 1.5 px outside the tile, a 1.25 px tap still reaches 25%
                // coverage from the opaque edge texel.
                check(0, 2, fringe, "left fractional outline AA fringe");
            } else {
                check(0, 2, if enabled && !svg { if format.is_srgb() { 188 } else { 128 } } else { 255 }, "expanded black outline or SVG bypass");
            }
            check(4 + offset, 2, if clipped { 255 } else { fill }, "content mask or half-open title fragment boundary");
            check(6 + offset, 2, if fractional { fringe } else { 255 }, "right tile edge coverage");
            check(7 + offset, 2, 255, "neighbor tile");
            drop(data); readback.unmap();
        }
    }
}
