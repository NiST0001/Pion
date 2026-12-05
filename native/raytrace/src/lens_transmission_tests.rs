//! Offscreen material test. No application Renderer, surface, display, or adapter-policy override.
use super::*;
use crate::{glass_surface::{ChatGlassSurface, GlassSurface}, ui_material::{UiLight, UiLightShape}};
use std::{collections::BTreeSet, sync::mpsc};

#[test]
fn transmission_module_has_only_the_chat_workgroup_mask() {
    let module = naga::front::wgsl::parse_str(TRANSMISSION).unwrap();
    let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::empty()).validate(&module).unwrap();
    assert_eq!(module.entry_points.len(), 1);
    assert_eq!(module.entry_points[0].workgroup_size, [8, 8, 1]);
    let mut scratch = Vec::new();
    let mut inputs = Vec::new();
    for (h, v) in module.global_variables.iter() {
        if v.space == naga::AddressSpace::WorkGroup { scratch.push(v.name.as_deref().unwrap()); }
        if let Some(b) = v.binding.as_ref() {
            assert_ne!(b.binding, 19, "cache binding is full-only");
            if !info.get_entry_point(0)[h].is_empty() { inputs.push(b.binding); }
        }
    }
    inputs.sort_unstable();
    assert_eq!(scratch, ["chat_tile_bits"]);
    assert_eq!(inputs, [0,1,2,3,4,5,6,7,8,9,10,14,15,18]);
    assert!(module.overrides.is_empty());
    // A stray quality argument to this stripped module must fail pipeline creation.
    for quality in ReflectionQuality::ALL {
        let constants = [(QUALITY_OVERRIDE.to_owned(), f64::from(quality as u32))].into_iter().collect();
        assert!(matches!(naga::back::pipeline_constants::process_overrides(&module, &info,
            Some((naga::ShaderStage::Compute, LENS_ENTRY)), &constants),
            Err(naga::back::pipeline_constants::PipelineConstantError::NotFound(k)) if k == QUALITY_OVERRIDE));
    }
    assert!(!module.functions.iter().any(|(_, f)| f.name.as_deref().is_some_and(
        |name| name.starts_with("lens_rear_") || name.starts_with("lens_lamp_") || name == "chat_rear")));
}

// Use three-storage full for the historical false override. Its declared ABI
// matches product transmission even before specialization; share the actual
// layout and group rather than guessing what an implicit layout will retain.
fn override_reference(device: &wgpu::Device, lens: &LensPipelines) -> wgpu::ComputePipeline {
    assert!(!lens.lamp_cache_supported());
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("override reference optics"), bind_group_layouts: &[Some(&lens.optical_layout)], immediate_size: 0,
    });
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("reference external reflections off"), source: wgpu::ShaderSource::Wgsl(FULL_UNCACHED.into()),
    });
    device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("checked override reference"), layout: Some(&layout), module: &module,
        entry_point: Some(LENS_ENTRY), cache: None,
        compilation_options: wgpu::PipelineCompilationOptions { constants: &[("LENS_GLASS_REFLECTIONS", 0.0)], ..Default::default() },
    })
}

fn four_planes(gpu: &SoftwareGpu, optics: &Optics, dawn: &DotMatrix,
        (pipeline, group): (&wgpu::ComputePipeline, &wgpu::BindGroup), sentinel: u8,
        format: wgpu::TextureFormat) -> [Vec<u8>; 4] {
    use wgpu::TextureUsages as T;
    let (device, queue, frame) = (&gpu.device, &gpu.queue, &optics.frame);
    let (width, height) = frame.size;
    let target = frame_texture(device, "display readback", frame.size, format, T::RENDER_ATTACHMENT | T::COPY_SRC);
    let images = [&frame.hdr, &frame.reflected, &frame.guide, &target];
    let mut total = 0u64;
    let layout = images.map(|t| {
        let row = width * t.format().block_copy_size(None).unwrap();
        let stride = row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let start = total;
        total += u64::from(stride) * u64::from(height);
        (start, row, stride)
    });
    // Different sentinels expose even one skipped optical store at a tile edge.
    for (t, &(_, row, _)) in images[..3].iter().zip(&layout) {
        queue.write_texture(t.as_image_copy(), &vec![sentinel; row as usize * height as usize],
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: None }, t.size());
    }
    let read = device.create_buffer(&wgpu::BufferDescriptor { label: Some("four planes"), size: total,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
    let mut encoder = device.create_command_encoder(&Default::default());
    dawn.encode(queue, &mut encoder, &frame.background_view, frame.size, 2.25, None);
    frame.frost.encode(&mut encoder, &optics.pipelines.frost, None);
    compute(&mut encoder, pipeline, group, frame.size, None);
    {
        let target = target.create_view(&Default::default());
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("ordinary resolve"), color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &target, depth_slice: None, resolve_target: None, ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store,
                },
            })], ..Default::default()
        });
        pass.set_pipeline(&optics.pipelines.lens.resolve);
        pass.set_bind_group(0, &frame.lens_resolve, &[]);
        pass.draw(0..3, 0..1);
    }
    for (t, &(offset, _, stride)) in images.iter().zip(&layout) {
        encoder.copy_texture_to_buffer(t.as_image_copy(), wgpu::TexelCopyBufferInfo { buffer: &read,
            layout: wgpu::TexelCopyBufferLayout { offset, bytes_per_row: Some(stride), rows_per_image: None } }, t.size());
    }
    let index = queue.submit([encoder.finish()]);
    let (tx, rx) = mpsc::channel();
    read.map_async(wgpu::MapMode::Read, .., move |r| { let _ = tx.send(r); });
    device.poll(wgpu::PollType::Wait { submission_index: Some(index), timeout: None }).unwrap();
    rx.try_recv().unwrap().unwrap();
    assert!(gpu.errors.lock().unwrap().is_empty(), "{:?}", gpu.errors);
    let mapped = read.get_mapped_range(..).unwrap();
    let result = layout.map(|(offset, row, stride)| {
        mapped[offset as usize..].chunks(stride as usize).take(height as usize)
            .flat_map(|r| r[..row as usize].iter().copied()).collect()
    });
    drop(mapped);
    read.unmap();
    result
}

fn compare_frame(gpu: &SoftwareGpu, size: (u32, u32)) {
    let (device, queue) = (&gpu.device, &gpu.queue);
    let (w,h) = (size.0 as f32, size.1 as f32);
    let format = wgpu::TextureFormat::Bgra8Unorm;
    let surface = |x, y, width, height, radius| GlassSurface { x, y, width, height, corner_radius: radius,
        viewport_width: w, viewport_height: h };
    let patch = |s| ChatGlassSurface { surface: s, clip: [0.25, 0.5, w - 0.375, h - 0.5] };
    let mut scene = Scene::reference(true);
    scene.set_glass_surface(surface(w*0.27, h*0.59+0.25, w*0.62, h*0.33, (h*0.08).min(20.0)), 0.025).unwrap();
    let composer = Scene::first_ui_glass_indices(&scene.primitives)[0].unwrap() as u32;
    let chat = chat_glass::ChatGlass::with_cards(&[patch(surface(w*0.33, h*0.33, w*0.48, h*0.30, 3.25))],
        &[(patch(surface(w*0.64, h*0.54, w*0.22, h*0.18, 3.0)), 0.40)],
        &[patch(surface(w*0.04, h*0.18, w*0.23, h*0.32, 4.25))], None).unwrap();
    let optics = Optics::new(device, &scene, format, RenderOptions { glass_reflections: false,
        reflection_quality: ReflectionQuality::Performance, ..Default::default() }, size).unwrap();
    let lens = &optics.pipelines.lens;
    let dawn = DotMatrix::new_dawn_procedural(device, 619);
    let uniform = GpuUniforms {
        viewport: [size.0, size.1, chat.count(), (scene.materials.len()-4) as u32],
        counts: [scene.primitives.len() as u32, 0, 0, 7], look: [1.0, 0.0, 0.0, 0.0],
        reserved0: [[0;4], [0.4f32, 0.1, 5.12, 0.025].map(f32::to_bits)],
        reserved1: [1f32.to_bits(), chat.foreground_start(), 0, 0],
        quality: [0.0, 0.0, 2.0, 0.75], post: [0.0, 0.0625, 1.0, 1.0], ..Default::default()
    };
    let mut style = GpuUiStyle::new(u32::MAX, u32::MAX);
    style.appearances[0].optical[2] = 5.12;
    style.appearances[0].extra = [0.9, 1.0, 1.0, 0.0];
    style.appearances[0].coating = [0.027, 0.025, 0.021, 0.64];
    queue.write_buffer(&optics.ui_style_buffer, 0, bytemuck::bytes_of(&style));
    queue.write_buffer(&optics.uniform, 0, bytemuck::bytes_of(&uniform));
    queue.write_buffer(&optics.lens_input_uniform, 0, bytemuck::cast_slice(&[composer,0,0,1u32]));
    chat.upload(queue, &optics.uniform);
    let center = [(w*0.15).floor()+0.5, (h*0.32).floor()+0.5];
    let light = UiLight { id: 1, center, viewport: [w,h], color: [1.0, 0.26, 0.02], power: 0.8,
        shape: UiLightShape::Segment { end: [center[0]+4.0, center[1]+2.0], stroke: 2.5 } }.gpu().unwrap();
    queue.write_buffer(&optics.ui_lights_buffer, 0, bytemuck::bytes_of(&light));
    let mut material = GpuUiMaterial::from_snapshot(Default::default(), u32::MAX);
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let mut unlit_red = None;
    eprintln!("{} {size:?}: compiling checked override reference", gpu.name);
    let reference = override_reference(device, lens);
    for lamps in [0, 1] {
        material.indices[3] = lamps;
        queue.write_buffer(&optics.ui_material_buffer, 0, bytemuck::bytes_of(&material));
        let current = four_planes(gpu, &optics, &dawn, (&lens.compute, &optics.frame.lens_optics), 0x55, format);
        eprintln!("{size:?} lamps={lamps} transmission submission complete");
        let previous = four_planes(gpu, &optics, &dawn, (&reference, &optics.frame.lens_optics), 0x33, format);
        for (i, (a,b)) in current.iter().zip(&previous).enumerate() {
            if let Some(j) = a.iter().zip(b).position(|(a,b)| a != b) {
                panic!("plane {i}, byte {j}: {} vs {}", a[j], b[j]);
            }
            assert_eq!(a.len(), b.len());
        }
        let ids: BTreeSet<_> = current[2].chunks_exact(16)
            .map(|p| f32::from_le_bytes(p[12..16].try_into().unwrap()) as u32).collect();
        assert_eq!(ids, [0, 3000, 3100, 3101, 3102].into());
        assert!(current[1].chunks_exact(8).all(|p| p[..6] == [0; 6]));
        assert!(current[0].chunks_exact(8).any(|p| p[6..8] == 0x4000u16.to_le_bytes()));
        assert!(current[0].chunks_exact(8).any(|p| u16::from_le_bytes([p[6],p[7]]) >= 0xc400)); // mixed composer area
        let codes: BTreeSet<_> = current[3].chunks_exact(4).map(|p| p[2]).collect();
        assert!(codes.len() > 16, "non-uniform Dawn and glass");
        let red = current[3][4 * (center[1] as usize * size.0 as usize + center[0] as usize) + 2];
        if let Some(previous) = unlit_red { assert!(red > previous + 8, "missing direct orange lamp"); }
        else { unlit_red = Some(red); }
        eprintln!("{size:?} lamps={lamps} reference submission complete; HDR/R/guide/BGRA exact; owners={ids:?}, red={red}");
    }
    assert!(pollster::block_on(scope.pop()).is_none());
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    assert!(gpu.errors.lock().unwrap().is_empty());
}

#[test]
#[ignore = "CPU ICD only, no hardware nodes or display, under the exclusive test lock"]
fn ordinary_optics_pixels_match_override_reference() {
    let gpu = isolated_software_gpu();
    match std::env::var("PION_OPTICS_FIXTURE_SIZE").as_deref() {
        Ok("native") => compare_frame(&gpu, (1714, 1382)),
        Ok("both") => { compare_frame(&gpu, (83, 59)); compare_frame(&gpu, (1714, 1382)); }
        _ => compare_frame(&gpu, (83, 59)),
    }
}
