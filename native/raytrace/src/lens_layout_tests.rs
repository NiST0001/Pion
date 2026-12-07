//! Compiler regressions: offline Vulkan validation and an isolated CPU-ICD pixel check.
//! Neither test constructs the application renderer or changes its adapter admission.
use super::*;

const MIXED: &str = r#"
struct Record { rgb: vec3u, tag: u32, extra: array<u32, 2> }
@group(0) @binding(0) var<storage,read_write> records: array<Record>;
@group(0) @binding(1) var pixels: texture_storage_2d<rgba16float,write>;
var<workgroup> tile: array<Record,4>;
@compute @workgroup_size(4,1) fn mixed(@builtin(global_invocation_id) id: vec3u,
        @builtin(local_invocation_index) lane: u32) {
    let size = textureDimensions(pixels);
    let i = id.y * size.x + id.x;
    let inside = all(id.xy < size);
    if (inside) { tile[lane] = records[i]; }
    workgroupBarrier();
    if (!inside) { return; }
    // The test supplies even row widths; every live lane has a live peer.
    var v = tile[lane ^ 1u];
    v.rgb = (v.rgb + vec3u(v.tag, v.extra[0], v.extra[1])) & vec3u(7);
    records[i] = v;
    textureStore(pixels, id.xy, vec4f(vec3f(v.rgb) * 0.125, 1.0));
}
"#;

#[test]
#[ignore = "offline; requires spirv-val with Vulkan explicit-layout validation"]
fn checked_vulkan_stage_layout() {
    use naga::{back::{pipeline_constants, spv}, valid::{Capabilities, ValidationFlags, Validator}};
    use std::{io::Write, process::{Command, Stdio}};
    let resolve = resolve_source();
    let plain_bindings = &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 14, 15, 17, 18];
    let full_bindings = &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 14, 15, 17, 18, 19];
    use ReflectionQuality::{Balanced, Coarse, Full, Minimal, Performance};
    let mut lens_modules = std::collections::HashSet::new();
    for (wgsl, entry, bindings, off, quality) in [
        (MIXED, "mixed", &[0,1][..], false, None),
        (FROST_SOURCE, "frost_seed", &[0,1,2,3,4], false, None),
        (FROST_SOURCE, "frost_reduce", &[3,5,7], false, None),
        (TRANSMISSION, LENS_ENTRY, plain_bindings, false, None),
        (FULL_UNCACHED, LENS_ENTRY, plain_bindings, true, None),
        (FULL_UNCACHED, LENS_ENTRY, plain_bindings, false, Some(Full)),
        (FULL_UNCACHED, LENS_ENTRY, plain_bindings, false, Some(Balanced)),
        (FULL_UNCACHED, LENS_ENTRY, plain_bindings, false, Some(Performance)),
        (FULL_UNCACHED, LENS_ENTRY, plain_bindings, false, Some(Minimal)),
        (FULL_UNCACHED, LENS_ENTRY, plain_bindings, false, Some(Coarse)),
        (FULL_OPTICS, LENS_ENTRY, full_bindings, true, None),
        (FULL_OPTICS, LENS_ENTRY, full_bindings, false, Some(Full)),
        (FULL_OPTICS, LENS_ENTRY, full_bindings, false, Some(Balanced)),
        (FULL_OPTICS, LENS_ENTRY, full_bindings, false, Some(Performance)),
        (FULL_OPTICS, LENS_ENTRY, full_bindings, false, Some(Minimal)),
        (FULL_OPTICS, LENS_ENTRY, full_bindings, false, Some(Coarse)),
        (&resolve, "vs_main", &[0,1,2,3,4,5,14,15,17,18], false, None),
        (&resolve, "fs_main", &[0,1,2,3,4,5,14,15,17,18], false, None),
    ] {
        let module = naga::front::wgsl::parse_str(wgsl).unwrap();
        let info = Validator::new(ValidationFlags::all(), Capabilities::empty()).validate(&module).unwrap();
        let stage = module.entry_points.iter().find(|ep| ep.name == entry).unwrap().stage;
        let mut constants = naga::back::PipelineConstants::default();
        if off { constants.insert("LENS_GLASS_REFLECTIONS".into(), 0.0); }
        if let Some(quality) = quality {
            assert!(!off, "a historical off reference is not a quality tier");
            constants.insert(QUALITY_OVERRIDE.into(), f64::from(quality as u32));
        }
        let (module, info) = pipeline_constants::process_overrides(&module, &info, Some((stage, entry)), &constants).unwrap();
        for (version, env, init) in [(5, "vulkan1.2", spv::ZeroInitializeWorkgroupMemoryMode::Polyfill),
                                     (6, "vulkan1.3", spv::ZeroInitializeWorkgroupMemoryMode::Native)] {
            let mut options = spv::Options { lang_version: (1, version), fake_missing_bindings: false,
                zero_initialize_workgroup_memory: init, ..Default::default() };
            for (i,&binding) in bindings.iter().enumerate() {
                options.binding_map.insert(naga::ResourceBinding { group: 0, binding }, spv::BindingInfo {
                    descriptor_set: 0, binding: i as u32, binding_array_size: None });
            }
            let words = spv::write_vec(&module, &info, &options, Some(&spv::PipelineOptions {
                shader_stage: stage, entry_point: entry.into() })).unwrap();
            let mut child = Command::new("spirv-val").args(["--target-env", env, "-"])
                .stdin(Stdio::piped()).stderr(Stdio::piped()).spawn().expect("spirv-val");
            child.stdin.take().unwrap().write_all(bytemuck::cast_slice(&words)).unwrap();
            let out = child.wait_with_output().unwrap();
            assert!(out.status.success(), "{env} {entry} bindings={bindings:?} reflection_off={off} quality={quality:?}: {}", String::from_utf8_lossy(&out.stderr));
            if entry == LENS_ENTRY {
                assert!(lens_modules.insert((env, words)), "duplicate {env} lens binary: bindings={bindings:?} off={off} quality={quality:?}");
            }
        }
    }
    assert_eq!(lens_modules.len(), 2 * (2 * (ReflectionQuality::ALL.len() + 1) + 1));
}

#[cfg(target_os = "linux")]
struct SoftwareGpu {
    _instance: wgpu::Instance,
    name: String,
    device: wgpu::Device,
    queue: wgpu::Queue,
    errors: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
}

#[cfg(target_os = "linux")]
fn isolated_software_gpu() -> SoftwareGpu {
    use std::{path::Path, sync::{Arc, Mutex}};
    // Fail before creating an instance outside the owned headless fixture.
    assert_eq!(std::env::var("PION_TEST_SOFTWARE_VULKAN").as_deref(), Ok("1"));
    let manifest = std::env::var("VK_DRIVER_FILES").expect("explicit software ICD manifest");
    assert!(Path::new(&manifest).is_absolute() && Path::new(&manifest).is_file()
        && Path::new(&manifest).file_name().is_some_and(|n| n == "vk_swiftshader_icd.json")
        && !manifest.contains(':'));
    assert!(["/dev/dri","/dev/nvidia0","/dev/nvidiactl"].iter().all(|p| !Path::new(p).exists()));
    assert!(["WAYLAND_DISPLAY","DISPLAY"].iter().all(|key| std::env::var_os(key).is_none()));
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor { backends: wgpu::Backends::VULKAN,
        ..wgpu::InstanceDescriptor::new_without_display_handle() });
    let adapters = pollster::block_on(instance.enumerate_adapters(wgpu::Backends::VULKAN));
    let [adapter] = adapters.as_slice() else { panic!("expected exactly one software ICD") };
    let info = adapter.get_info();
    assert_eq!((info.backend, info.device_type, info.vendor, info.device),
        (wgpu::Backend::Vulkan, wgpu::DeviceType::Cpu, 0x1ae0, 0xc0de));
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        required_limits: wgpu::Limits::default().using_resolution(adapter.limits()), ..Default::default()
    })).unwrap();
    let errors = Arc::new(Mutex::new(Vec::new()));
    let report = Arc::clone(&errors);
    device.on_uncaptured_error(Arc::new(move |e| report.lock().unwrap().push(e.to_string())));
    let report = Arc::clone(&errors);
    device.set_device_lost_callback(move |reason, msg| {
        if reason != wgpu::DeviceLostReason::Destroyed { report.lock().unwrap().push(format!("{reason:?}: {msg}")); }
    });
    SoftwareGpu { _instance: instance, name: info.name, device, queue, errors }
}

#[cfg(target_os = "linux")]
#[path = "lens_transmission_tests.rs"]
mod transmission;

#[cfg(target_os = "linux")]
#[test]
#[ignore = "only in an isolated software Vulkan environment with exclusive flock"]
fn software_layout_round_trip_and_frost_pixels() {
    use std::sync::mpsc;
    use wgpu::util::DeviceExt;
    let SoftwareGpu { _instance, name, device, queue, errors } = isolated_software_gpu();
    const W: u32 = 34;
    const H: u32 = 18;
    let extent = |w,h| wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 };
    let image = |w,h,usage| device.create_texture(&wgpu::TextureDescriptor { label: None, size: extent(w,h),
        mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format: FROST_FORMAT,
        usage, view_formats: &[] });
    let src = image(W,H,wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING);
    let seed_usage = wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC;
    let dst = image(W/2,H/2,seed_usage);
    let composed_dst = image(W/2,H/2,seed_usage);
    let src_view = src.create_view(&Default::default());
    let array = wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::D2Array), ..Default::default() };
    let dst_view = dst.create_view(&array);
    let composed_dst_view = composed_dst.create_view(&array);
    // Offset the crop off the seed lattice on both axes; filtering must cross
    // all its edges using the same full-render-grid phase as the legacy seed.
    let [cx, cy, cw, ch] = [7u32, 3, 9, 5];
    let crop = image(cw, ch, wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST);
    let crop_view = crop.create_view(&Default::default());
    let patch: Vec<[u16; 4]> = vec![[0x3c00, 0, 0x3800, 0x3c00]; (cw * ch) as usize];
    queue.write_texture(crop.as_image_copy(), bytemuck::cast_slice(&patch),
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(cw * 8), rows_per_image: None },
        extent(cw, ch));
    let init = |bytes: &[u8], usage| device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytes, usage });
    let record = |x:u32,y:u32| [(3*x+y)&7,(x^y)&7,(x+2*y)&7,(x+3*y)&7,(x+y)&3,(x^y)&3,0,0];
    let accepted = |x,y| {
        let mut r = record(x^1,y);
        for c in 0..3 { r[c] = (r[c] + r[c+3]) & 7; }
        r
    };
    let records: Vec<_> = (0..H).flat_map(|y|(0..W).map(move |x|record(x,y))).collect();
    let bytes = bytemuck::cast_slice(&records);
    let data = init(bytes, wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC);
    let main_layout = layout(&device, vec![buffer_entry(0, wgpu::ShaderStages::COMPUTE,
        wgpu::BufferBindingType::Storage { read_only: false }, 32), image_entry(1,FROST_FORMAT)]);
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("layout round trip"), source: wgpu::ShaderSource::Wgsl(MIXED.into()) });
    let pipeline = compute_pipeline(&device, &main_layout, &module, "mixed");
    let inputs = bind(&device, &main_layout, vec![data.as_entire_binding(), wgpu::BindingResource::TextureView(&src_view)]);
    let frost = FrostPipelines::new(&device);
    // The wall seed still reads wallpaper even with the live replay mask and
    // crop coordinates shared by the composed seed, because it binds no atlas.
    let uniform = init(bytemuck::bytes_of(&GpuUniforms { viewport: [W,H,0,0],
        glass_optics: [0.0, 0.0, 0.0, 1.0], ..Default::default() }), wgpu::BufferUsages::UNIFORM);
    let crop_input = init(bytemuck::cast_slice(&[[0u32,0,0,1],[cx,cy,cw,ch],[0;4]]),wgpu::BufferUsages::UNIFORM);
    let seed = FrostFrame::bind_source(&device,&frost,&uniform,&crop_input,&src_view,&dst_view,&src_view);
    let composed_seed = FrostFrame::bind_source(&device,&frost,&uniform,&crop_input,&src_view,&composed_dst_view,&crop_view);
    let buffer_len = bytes.len() as u64;
    let seed_bytes = u64::from(H/2)*256;
    let read = device.create_buffer(&wgpu::BufferDescriptor { label: Some("layout readback"),
        size: buffer_len + 2*seed_bytes, usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
    let mut encoder = device.create_command_encoder(&Default::default());
    for (p,g,x,y) in [(&pipeline,&inputs,W.div_ceil(4),H),
        (&frost.seed,&seed,(W/2).div_ceil(8),(H/2).div_ceil(4)),
        (&frost.seed,&composed_seed,(W/2).div_ceil(8),(H/2).div_ceil(4))] {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(p); pass.set_bind_group(0,g,&[]); pass.dispatch_workgroups(x,y,1);
    }
    encoder.copy_buffer_to_buffer(&data,0,&read,0,Some(buffer_len));
    for (source, offset) in [(&dst, buffer_len), (&composed_dst, buffer_len + seed_bytes)] {
        encoder.copy_texture_to_buffer(source.as_image_copy(),wgpu::TexelCopyBufferInfo { buffer: &read,
            layout: wgpu::TexelCopyBufferLayout { offset, bytes_per_row: Some(256), rows_per_image: None } },extent(W/2,H/2));
    }
    let index = queue.submit([encoder.finish()]);
    let (tx,rx) = mpsc::channel(); queue.on_submitted_work_done(move || { let _ = tx.send(()); });
    let (mt,mr) = mpsc::channel(); read.map_async(wgpu::MapMode::Read,..,move |r| { let _ = mt.send(r); });
    device.poll(wgpu::PollType::Wait { submission_index: Some(index), timeout: None }).unwrap();
    rx.try_recv().unwrap(); mr.try_recv().unwrap().unwrap();
    assert!(errors.lock().unwrap().is_empty());
    let mapped = read.get_mapped_range(..).unwrap();
    for y in 0..H { for x in 0..W {
        let pos = (y*W+x) as usize * 32;
        assert_eq!(&mapped[pos..pos+24], bytemuck::cast_slice::<_,u8>(&accepted(x,y)[..6]), "record {x},{y}");
    }}
    // Even-size seed = separable [1,3,3,1]/8 on the finite, clamped input.
    // Each source channel is k/8; all reference outputs sum/512 are exact in f16.
    let half = |n:u32| -> u16 {
        if n == 0 { return 0; }
        let b = n.ilog2();
        ((b+6)<<10 | ((n-(1<<b)) << (10-b))) as u16
    };
    for y in 0..H/2 { for x in 0..W/2 {
        let mut sums = [[0;3]; 2];
        for (j,wy) in [1,3,3,1].into_iter().enumerate() { for (i,wx) in [1,3,3,1].into_iter().enumerate() {
            let ix = (2*x+i as u32).saturating_sub(1).min(W-1);
            let iy = (2*y+j as u32).saturating_sub(1).min(H-1);
            let r = accepted(ix,iy);
            let composed = if (cx..cx+cw).contains(&ix) && (cy..cy+ch).contains(&iy) {
                [8, 0, 4]
            } else { [r[0], r[1], r[2]] };
            for c in 0..3 {
                sums[0][c] += wx*wy*r[c];
                sums[1][c] += wx*wy*composed[c];
            }
        }}
        for (i, sum) in sums.iter().enumerate() {
            let pos = (buffer_len + i as u64 * seed_bytes) as usize + y as usize*256 + x as usize*8;
            assert_eq!(&mapped[pos..pos+8], bytemuck::cast_slice::<_,u8>(&[half(sum[0]),half(sum[1]),half(sum[2]),0x3c00]),
                "frost pixel {x},{y}, composer={}", i == 1);
        }
    }}
    drop(mapped); read.unmap();
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    assert!(errors.lock().unwrap().is_empty());
    eprintln!("{}: original submission complete; 612 records and 306 RGBA16F frost pixels exact",name);
}
