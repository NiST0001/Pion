//! Explicitly authorized headless Vulkan regression; never used by production.
use crate::{fog_flow::FogFlow, fog_flow_clock::FlowClock, scene::Scene, volume::FogVolume};
use std::{fs::{self, OpenOptions}, io::Write, path::PathBuf, sync::{Arc, Mutex, mpsc}};

const WIDTH: u32 = 80;
const HEIGHT: u32 = 50;
const DEPTH: u32 = 12;
const ROW: u32 = WIDTH * 8;
const PADDED_ROW: u32 = 768;
const STEPS: u32 = 300;
const STRIDE: u64 = 256;

fn wait(device: &wgpu::Device, errors: &Arc<Mutex<Vec<String>>>) {
    device.poll(wgpu::PollType::wait_indefinitely()).expect("GPU completion unknown");
    let errors = errors.lock().expect("GPU error collector poisoned");
    assert!(errors.is_empty(), "uncaptured GPU errors: {errors:?}");
}

fn mapped(device: &wgpu::Device, buffer: &wgpu::Buffer, errors: &Arc<Mutex<Vec<String>>>) -> Vec<u8> {
    let (tx, rx) = mpsc::channel();
    buffer.map_async(wgpu::MapMode::Read, .., move |result| { let _ = tx.send(result); });
    wait(device, errors);
    rx.recv().expect("map callback lost").expect("map failed");
    let view = buffer.get_mapped_range(..).expect("mapped range failed");
    let bytes = view.to_vec();
    drop(view);
    buffer.unmap();
    bytes
}

macro_rules! check_scope {
    ($scope:expr, $label:expr) => {
        if let Some(error) = pollster::block_on($scope.pop()) { panic!("{}: {error}", $label); }
    };
}

fn read_output(device: &wgpu::Device, queue: &wgpu::Queue, flow: &FogFlow, errors: &Arc<Mutex<Vec<String>>>) -> Vec<u8> {
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("fog regression readback"), size: u64::from(PADDED_ROW * HEIGHT * DEPTH),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo { texture: flow.output_texture(), mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
        wgpu::TexelCopyBufferInfo { buffer: &buffer, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(PADDED_ROW), rows_per_image: Some(HEIGHT) } },
        wgpu::Extent3d { width: WIDTH, height: HEIGHT, depth_or_array_layers: DEPTH },
    );
    queue.submit([encoder.finish()]);
    wait(device, errors);
    check_scope!(scope, "readback validation");
    let padded = mapped(device, &buffer, errors);
    let mut bytes = Vec::with_capacity((ROW * HEIGHT * DEPTH) as usize);
    for row in padded.chunks_exact(PADDED_ROW as usize) { bytes.extend_from_slice(&row[..ROW as usize]); }
    bytes
}

fn upload(queue: &wgpu::Queue, texture: &wgpu::Texture, bytes: &[u8]) {
    queue.write_texture(
        wgpu::TexelCopyTextureInfo { texture, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
        bytes, wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(ROW), rows_per_image: Some(HEIGHT) },
        wgpu::Extent3d { width: WIDTH, height: HEIGHT, depth_or_array_layers: DEPTH },
    );
}

fn lane(texel: &[u8], channel: usize) -> u16 {
    u16::from_le_bytes([texel[channel * 2], texel[channel * 2 + 1]])
}

// Opt-in test artifacts are raw little-endian RGBA16F, in x-major texture order.
fn export_fields(base: &[u8], moved: &[u8], min: [f32; 3], size: [f32; 3]) {
    let Some(path) = std::env::var_os("PION_FOG_FLOW_TEST_ARTIFACT_DIR") else { return; };
    let dir = PathBuf::from(path);
    assert!(dir.is_absolute(), "fog artifact directory must be absolute");
    fs::create_dir(&dir).expect("create new fog artifact directory");
    let write_new = |name: &str, bytes: &[u8]| {
        let mut file = OpenOptions::new().write(true).create_new(true).open(dir.join(name))
            .expect("create new fog artifact");
        file.write_all(bytes).expect("write fog artifact");
    };
    write_new("base.rgba16", base);
    write_new("moved.rgba16", moved);
    let metadata = format!(
        "{{\n  \"dimensions\": [{WIDTH}, {HEIGHT}, {DEPTH}],\n  \"min\": {min:?},\n  \"size\": {size:?},\n  \"step\": {STEPS},\n  \"format\": \"rgba16float-le\",\n  \"order\": \"x-fastest\"\n}}\n"
    );
    write_new("metadata.json", metadata.as_bytes());
}

#[test]
#[ignore = "requires explicitly authorized Vulkan GPU"]
fn real_fog_flow_seed_transport_relight_and_reset() {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor { backends: wgpu::Backends::VULKAN, ..wgpu::InstanceDescriptor::new_without_display_handle() });
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance, compatible_surface: None,
        force_fallback_adapter: false, ..Default::default()
    })).expect("headless Vulkan adapter unavailable");
    let info = adapter.get_info();
    assert_eq!(info.backend, wgpu::Backend::Vulkan);
    assert_ne!(info.device_type, wgpu::DeviceType::Cpu, "CPU adapter rejected: {info:?}");
    let format = adapter.get_texture_format_features(wgpu::TextureFormat::Rgba16Float);
    assert!(format.flags.contains(wgpu::TextureFormatFeatureFlags::FILTERABLE));
    assert!(format.allowed_usages.contains(wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST));
    let timestamp = adapter.features().contains(wgpu::Features::TIMESTAMP_QUERY);
    let features = if timestamp { wgpu::Features::TIMESTAMP_QUERY } else { wgpu::Features::empty() };
    let limits = wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits());
    assert!(limits.max_texture_dimension_3d >= WIDTH);
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("fog-flow-regression"), required_features: features, required_limits: limits, ..Default::default()
    })).expect("GPU device unavailable");
    let errors = Arc::new(Mutex::new(Vec::new()));
    let report = errors.clone();
    device.on_uncaptured_error(Arc::new(move |error: wgpu::Error| report.lock().unwrap().push(error.to_string())));
    let report = errors.clone();
    device.set_device_lost_callback(move |reason, message| {
        if reason != wgpu::DeviceLostReason::Destroyed { report.lock().unwrap().push(format!("device lost {reason:?}: {message}")); }
    });

    let scene = Scene::reference(true);
    let volume = FogVolume::build(&scene.primitives, &scene.materials, &scene.fog);
    assert_eq!(volume.dimensions, [WIDTH, HEIGHT, DEPTH]);
    let base = volume.half_bytes();
    assert!(base.chunks_exact(8).any(|t| lane(t, 3) > 0));
    assert!(base.chunks_exact(8).any(|t| (0..3).any(|i| lane(t, i) > 0)));
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let source = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("fog regression source"), size: wgpu::Extent3d { width: WIDTH, height: HEIGHT, depth_or_array_layers: DEPTH },
        mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D3,
        format: wgpu::TextureFormat::Rgba16Float,
        usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING, view_formats: &[],
    });
    let view = source.create_view(&Default::default());
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        mag_filter: wgpu::FilterMode::Linear, min_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    });
    let mut flow = FogFlow::new(&device, &view, &sampler, volume.dimensions, volume.min, volume.size);
    let queries = timestamp.then(|| device.create_query_set(&wgpu::QuerySetDescriptor {
        label: Some("fog regression timestamps"), ty: wgpu::QueryType::Timestamp, count: STEPS * 4,
    }));
    let timing_size = u64::from(STEPS * 2) * STRIDE;
    let timing_buffers = timestamp.then(|| {
        let make = |label, usage| device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size: timing_size, usage, mapped_at_creation: false });
        (make("fog timestamp resolve", wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC),
         make("fog timestamp readback", wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST))
    });
    upload(&queue, &source, &base);
    wait(&device, &errors);
    check_scope!(scope, "initialization validation");

    let mut clock = FlowClock::default();
    // The accepted clock and ping-pong index move only after validation and completion.
    for index in 0..=STEPS {
        let step = clock.plan(f64::from(index) / 60.0).expect("step");
        assert_eq!(step.reset, index == 0);
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        flow.prepare(&queue, step.dt, step.phase, step.reset);
        let mut encoder = device.create_command_encoder(&Default::default());
        let pass_writes = |pass: u32| queries.as_ref().filter(|_| index > 0).map(|set| {
            let first = (index - 1) * 4 + pass * 2;
            wgpu::ComputePassTimestampWrites { query_set: set, beginning_of_pass_write_index: Some(first), end_of_pass_write_index: Some(first + 1) }
        });
        flow.encode_advect(&mut encoder, pass_writes(0));
        flow.encode_compose(&mut encoder, true, pass_writes(1));
        if let (Some(set), Some((resolve, readback))) = (&queries, &timing_buffers) {
            if index > 0 {
                for pass in 0..2 {
                    let pair = (index - 1) * 2 + pass;
                    let offset = u64::from(pair) * STRIDE;
                    encoder.resolve_query_set(set, pair * 2..pair * 2 + 2, resolve, offset);
                    encoder.copy_buffer_to_buffer(resolve, offset, readback, offset, 16);
                }
            }
        }
        queue.submit([encoder.finish()]);
        wait(&device, &errors);
        check_scope!(scope, "transport validation");
        flow.commit();
        clock.commit(step);
        assert!(clock.plan(f64::from(index) / 60.0).is_none(), "frozen scene clock must not advance");
        if index == 0 { assert_eq!(read_output(&device, &queue, &flow, &errors), base, "seed RGBA16F differs from source"); }
    }

    let moved = read_output(&device, &queue, &flow, &errors);
    let max_base = base.chunks_exact(8).map(|t| lane(t, 3)).max().unwrap();
    let mut changed = 0usize;
    let mut absolute_delta = 0u64;
    for (a, b) in base.chunks_exact(8).zip(moved.chunks_exact(8)) {
        for i in 0..3 { assert_eq!(lane(a, i), lane(b, i), "lighting changed during transport"); }
        let density = lane(b, 3);
        assert!(density & 0x8000 == 0 && density & 0x7c00 != 0x7c00, "density must be finite and nonnegative: {density:#06x}");
        assert!(density <= max_base.saturating_add(1), "density exceeds base maximum plus one half ulp");
        let original = lane(a, 3);
        changed += usize::from(density != original);
        absolute_delta += u64::from(density.abs_diff(original));
    }
    assert!(changed > base.len() / 8 / 20 && absolute_delta > 10_000, "insufficient transport: changed={changed}, delta={absolute_delta}");

    let mut dark = base.clone();
    for texel in dark.chunks_exact_mut(8) { texel[..6].fill(0); }
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    upload(&queue, &source, &dark);
    let mut encoder = device.create_command_encoder(&Default::default());
    flow.encode_compose(&mut encoder, false, None);
    queue.submit([encoder.finish()]);
    wait(&device, &errors);
    check_scope!(scope, "relight validation");
    let relit = read_output(&device, &queue, &flow, &errors);
    for (before, after) in moved.chunks_exact(8).zip(relit.chunks_exact(8)) {
        assert_eq!(&after[..6], &[0; 6]);
        assert_eq!(lane(before, 3), lane(after, 3), "relighting changed density");
    }

    clock.reset();
    let seed = clock.plan(5.0).unwrap();
    assert!(seed.reset);
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    flow.prepare(&queue, seed.dt, seed.phase, seed.reset);
    let mut encoder = device.create_command_encoder(&Default::default());
    flow.encode_advect(&mut encoder, None);
    flow.encode_compose(&mut encoder, true, None);
    queue.submit([encoder.finish()]);
    wait(&device, &errors);
    check_scope!(scope, "reset validation");
    flow.commit();
    clock.commit(seed);
    assert!(clock.plan(5.0).is_none());
    assert_eq!(read_output(&device, &queue, &flow, &errors), dark, "reset failed to restore base density");

    if let Some((_, readback)) = timing_buffers {
        let bytes = mapped(&device, &readback, &errors);
        let period = f64::from(queue.get_timestamp_period());
        assert!(period.is_finite() && period > 0.0, "invalid timestamp period");
        for pass in 0..2 {
            let mut sum = 0.0f64;
            let mut max = 0.0f64;
            for step in 0..STEPS {
                let offset = ((u64::from(step * 2 + pass)) * STRIDE) as usize;
                let start = u64::from_ne_bytes(bytes[offset..offset + 8].try_into().unwrap());
                let end = u64::from_ne_bytes(bytes[offset + 8..offset + 16].try_into().unwrap());
                let ms = end.checked_sub(start).expect("timestamp order") as f64 * period / 1_000_000.0;
                sum += ms;
                max = max.max(ms);
            }
            eprintln!("{} GPU ms mean={:.6} max={:.6} samples={STEPS}", if pass == 0 { "advect" } else { "compose" }, sum / f64::from(STEPS), max);
        }
    } else {
        eprintln!("advect GPU ms=unmeasured compose GPU ms=unmeasured (TIMESTAMP_QUERY unavailable)");
    }
    export_fields(&base, &moved, volume.min, volume.size);
    eprintln!("fog flow explicit GPU allocation: textures=1152000 bytes, uniform=64 bytes; timing/readback/driver overhead separate; adapter={info:?}");
}
