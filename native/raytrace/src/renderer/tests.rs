use super::background::{accept_media_revision, phase_step};
use super::*;

#[test]
fn lens_cache_retires_for_changed_same_frame_inputs() {
    assert!(!lens_inputs_invalid(true, false, false, false));
    for inputs in [(false, false, false, false), (true, true, false, false),
        (true, false, true, false), (true, false, false, true)] {
        assert!(lens_inputs_invalid(inputs.0, inputs.1, inputs.2, inputs.3));
    }
}

#[test]
fn idle_material_ordinal_only_advances_on_a_queue_empty_observation() {
    let mut progress = MaterialProgress { submit_calls: 1, submit_returns: 1, ..Default::default() };
    progress.observed_poll(wgpu::PollStatus::Poll);
    assert_eq!(progress.last_observed_idle, None);
    progress.observed_poll(wgpu::PollStatus::QueueEmpty);
    progress.submit_calls += 1;
    progress.submit_returns = progress.submit_calls;
    progress.observed_poll(wgpu::PollStatus::Poll);
    assert_eq!(progress.last_observed_idle, Some(1));
}

#[test]
fn primitive_upload_tracks_bvh_indices_and_record_bits() {
    let primitive = |id| GpuPrimitive { data: [0, 0, 0, id], ..GpuPrimitive::zeroed() };
    let mut scene = [primitive(3000), primitive(1000), primitive(3002), primitive(3001), primitive(3003)];
    let accepted = LensPrimitiveSlots::from_primitives(&scene);
    scene[1].a[0] = 0.25;
    let background_only = LensPrimitiveSlots::from_primitives(&scene);
    assert_eq!(background_only.changed_records(Some(&accepted)).count(), 0);

    scene.swap(0, 2);
    scene[4].b[3] = -0.0; // Numerically equal, but a different GPU record.
    let reordered = LensPrimitiveSlots::from_primitives(&scene);
    assert_eq!(reordered.indices(), [2, 3, 0, 4]);
    assert!(reordered.changed_records(Some(&accepted)).map(|(i, p)| (i, p.data[3]))
        .eq([(2, 3000), (0, 3002), (4, 3003)]));
    assert_eq!(reordered.changed_records(None).count(), 4); // Unaccepted writes require a full live-slot refresh.

    let cleared = LensPrimitiveSlots::from_primitives(&scene[..3]);
    assert_eq!(cleared.indices(), [2, u32::MAX, 0, u32::MAX]);
    assert_eq!(cleared.changed_records(Some(&reordered)).count(), 0);
    assert!(reordered.changed_records(Some(&cleared)).map(|(i, _)| i).eq([3, 4]));
}

mod lens_preview {
    mod screen_glass { include!("../lens_screen_gpu_tests.rs"); }
    mod glass_background_regression { include!("../glass_background_regression_tests.rs"); }
    mod reflection_color { include!("../lens_reflection_color_gpu_tests.rs"); }
    mod glass_sources { include!("../glass_sources_gpu_tests.rs"); include!("../layered_performance_gpu_tests.rs"); }
    include!("../lens_preview_gpu_tests.rs");

    #[test]
    #[ignore = "explicit headless readback on a hardware Vulkan GPU"]
    fn real_gpu_chat_moves_across_former_band_boundary() {
        use crate::glass_surface::ChatGlassSurface;
        let (_, mut r, errors) = lens_hardware_fixture(FORMAT);
        r.set_composer_visible(false);
        let pixels = media(|x, y| [(17 + 13 * x % 219) as u8, (231 - 3 * y) as u8,
            (19 + 7 * (x + y) % 223) as u8, 255]);
        r.update_media_background(343, 1, W, H, &pixels).unwrap();
        let probe = Probe::new(&r);
        let bare = probe.draw(&mut r, "colored media without chat");
        let back = ChatGlassSurface {
            surface: GlassSurface { x: 10.0, y: 8.0, width: 48.0, height: 42.0,
                viewport_width: W as f32, viewport_height: H as f32, corner_radius: 4.0 },
            clip: [0.0, 0.0, W as f32, H as f32],
        };
        // At H=64 the old band boundary was at y=16. Move the authored
        // edge across y=16 and its neighboring pixel centers, not the clip.
        let front = |dy: f32| ChatGlassSurface {
            surface: GlassSurface { x: 16.25, y: 16.0 + dy, width: 30.0, height: 22.0,
                ..back.surface },
            clip: [23.0, 0.0, W as f32, H as f32],
        };
        for (dy, line_id) in [(-0.75, 3163.0), (0.75, 3162.0)] {
            let mut stack = [back; 64];
            stack[63] = front(dy);
            assert_eq!(r.set_chat_glass(&stack), Ok(true));
            let drawn = probe.draw(&mut r, "moving clipped chat");
            assert_eq!(r.last_optical_passes, [false, false, true]);
            assert_eq!(drawn.guide[idx(30, 16)][3], line_id);
            assert_eq!(drawn.guide[idx(30, 24)][3], 3163.0, "last painted wins");
            assert_eq!(drawn.guide[idx(22, 24)][3], 3162.0, "hard clip reveals back");
            assert_ne!(drawn.hdr[idx(30, 24)], bare.hdr[idx(30, 24)]);
            assert_eq!(drawn.hdr[idx(60, 24)], bare.hdr[idx(60, 24)]);
            assert_eq!(r.set_chat_glass(&stack), Ok(false));
            assert!(!r.needs_frame(false));
            assert_eq!(probe.draw(&mut r, "cached chat").bytes, drawn.bytes);
            assert_eq!(r.last_optical_passes, [false; 3]);
            r.optics.as_mut().unwrap().frame.lens_valid = false;
            assert_eq!(probe.draw(&mut r, "fresh same-input optics").bytes, drawn.bytes);
            assert_eq!(r.last_optical_passes, [false, false, true]);
        }
        assert_eq!(r.set_chat_glass(&[]), Ok(true));
        assert_eq!(probe.draw(&mut r, "all descriptors cleared").bytes, bare.bytes);
        assert_eq!(r.last_optical_passes, [false, false, true]);
        finish_hardware_fixture(&r, &errors);
    }
}

#[test]
fn chat_descriptor_uniform_obeys_lens_binding_limits() {
    let bytes = chat_glass::ChatGlass::UNIFORM_SIZE;
    let mut limits = wgpu::Limits {
        max_storage_buffers_per_shader_stage: 3,
        max_uniform_buffers_per_shader_stage: 4,
        max_uniform_buffer_binding_size: bytes,
        max_buffer_size: bytes,
        ..wgpu::Limits::downlevel_defaults()
    };
    assert!(validate_lens_limits(&limits, "test").is_ok());
    limits.max_uniform_buffer_binding_size -= 1;
    assert!(validate_lens_limits(&limits, "test").is_err());
    limits.max_uniform_buffer_binding_size += 1;
    limits.max_buffer_size -= 1;
    assert!(validate_lens_limits(&limits, "test").is_err());
    limits.max_buffer_size += 1;
    limits.max_compute_workgroup_storage_size = 31;
    assert!(validate_lens_limits(&limits, "test").is_err());
    limits.max_compute_workgroup_storage_size += 1;
    assert!(validate_lens_limits(&limits, "test").is_ok());
}

fn lens_hardware_fixture(format:wgpu::TextureFormat)->(wgpu::Adapter,Renderer,Arc<Mutex<Vec<String>>>) {
    lens_hardware_fixture_with_options(format, RenderOptions::default())
}

pub(super) fn lens_hardware_fixture_with_options(format: wgpu::TextureFormat, options: RenderOptions)
    -> (wgpu::Adapter, Renderer, Arc<Mutex<Vec<String>>>) {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN, ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance, compatible_surface: None,
        force_fallback_adapter: false, ..Default::default()
    })).expect("headless Vulkan adapter unavailable");
    let info = adapter.get_info();
    assert_eq!(info.backend, wgpu::Backend::Vulkan);
    assert_ne!(info.device_type, wgpu::DeviceType::Cpu, "software GPU rejected: {info:?}");
    let limits = wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits());
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("media reflection regression"), required_features: adapter.features() & wgpu::Features::TIMESTAMP_QUERY,
        required_limits: limits, ..Default::default()
    })).expect("hardware Vulkan device unavailable");
    let errors = Arc::new(Mutex::new(Vec::new()));
    let report = errors.clone();
    device.on_uncaptured_error(Arc::new(move |error: wgpu::Error| report.lock().unwrap().push(error.to_string())));
    let report = errors.clone();
    device.set_device_lost_callback(move |reason, message| {
        if reason != wgpu::DeviceLostReason::Destroyed { report.lock().unwrap().push(format!("device lost {reason:?}: {message}")); }
    });
    let renderer = pollster::block_on(Renderer::new_shared(&adapter, device, queue, 128, 64, format,
        options, false))
        .expect("renderer GPU requirements unavailable");
    (adapter,renderer,errors)
}

pub(super) fn finish_hardware_fixture(owner: &Renderer, errors: &Mutex<Vec<String>>) {
    match owner.finish() {
        Ok(None) => assert!(errors.lock().unwrap().is_empty()),
        Ok(Some(e)) => panic!("GPU error after confirmed completion: {e}"),
        Err(e) => {
            eprintln!("hardware fixture completion unknown; retaining device/queue: {e}");
            loop { std::thread::park(); }
        }
    }
}

#[test]
#[ignore = "requires an explicitly authorized non-CPU Vulkan GPU"]
fn real_gpu_media_frame_replacement_and_display_encoding() {
    for format in [wgpu::TextureFormat::Rgba8UnormSrgb, wgpu::TextureFormat::Rgba8Unorm,
        wgpu::TextureFormat::Bgra8UnormSrgb, wgpu::TextureFormat::Bgra8Unorm] {
        let (_, mut r, errors) = lens_hardware_fixture(format);
        r.apply_panel_edit(crate::panel::PanelEdit::scalar(crate::panel::Control::Sharpen, 0.0)).unwrap();
        r.resize(64, 32).unwrap();
        let target = frame_texture(&r.device, "media display regression", (64, 32), format,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC);
        let view = target.create_view(&Default::default());
        let buffer = r.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("media display readback"), size: 256 * 32,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false,
        });
        for (sequence, color) in [(1, [32u8, 128, 224, 255]), (2, [224, 96, 48, 255])] {
            assert!(r.update_media_background(1, sequence, 2, 1, &color.repeat(2)).unwrap());
            assert!(r.needs_frame(false));
            if let Err(error) = r.render_into(false, false, &view) {
                finish_hardware_fixture(&r, &errors);
                panic!("media display: {error}");
            }
            let scope = r.device.push_error_scope(wgpu::ErrorFilter::Validation);
            let mut encoder = r.device.create_command_encoder(&Default::default());
            encoder.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo { texture: &target, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                wgpu::TexelCopyBufferInfo { buffer: &buffer, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(256), rows_per_image: Some(32) } },
                wgpu::Extent3d { width: 64, height: 32, depth_or_array_layers: 1 },
            );
            r.queue.submit([encoder.finish()]);
            let (tx, rx) = std::sync::mpsc::channel();
            buffer.map_async(wgpu::MapMode::Read, .., move |result| { let _ = tx.send(result); });
            finish_hardware_fixture(&r, &errors);
            match rx.try_recv() {
                Ok(result) => result.unwrap(),
                Err(error) => {
                    eprintln!("media readback map completion unknown; retaining resources: {error}");
                    loop { std::thread::park(); }
                }
            }
            assert!(pollster::block_on(scope.pop()).is_none());
            let data = buffer.get_mapped_range(..).unwrap();
            let bgra = matches!(format, wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb);
            let pixels = crate::capture::rgb(&data, 64, 32, bgra).unwrap();
            drop(data);
            buffer.unmap();
            for (actual, expected) in pixels[..3].iter().zip(color) {
                assert!(actual.abs_diff(expected) <= 2, "{format:?}: {:?} vs {color:?}", &pixels[..3]);
            }
            assert!(!r.needs_frame(false));
        }
    }
}

#[test]
#[ignore = "requires an explicitly authorized non-CPU Vulkan GPU"]
fn real_gpu_display_edits_reuse_lens_cache() {
    use crate::panel::{Control::*, PanelEdit};
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let options = RenderOptions::default();
    let (_, mut r, errors) = lens_hardware_fixture_with_options(format, options);
    let target = frame_texture(&r.device, "display dirty regression", (128, 64), format,
        wgpu::TextureUsages::RENDER_ATTACHMENT);
    let view = target.create_view(&Default::default());
    let render = |r: &mut Renderer, forced| {
        let result = r.render_into(false, forced, &view);
        finish_hardware_fixture(r, &errors);
        result.unwrap();
    };
    render(&mut r, false);
    assert_eq!(r.last_optical_passes, [true; 3]);
    assert!(!r.needs_frame(false));
    for (control, value) in [(Exposure, 1.0), (Sharpen, 2.0), (AntiAlias, 1.0), (AaStrength, 0.5),
        (AaThreshold, 0.125), (AaRadius, 1.5), (GlassRed, 0.25), (Opacity, 0.5)] {
        let edit = PanelEdit::scalar(control, value);
        r.apply_panel_edit(edit).unwrap();
        assert!(r.needs_frame(false));
        render(&mut r, false);
        // The skipped lens pass is the sole writer of the HDR, reflection and guide.
        assert_eq!(r.last_optical_passes, [false; 3], "{}", control.key());
        assert!(!r.needs_frame(false));
        r.apply_panel_edit(edit).unwrap();
        assert!(!r.needs_frame(false));
    }
    r.apply_panel_edit(PanelEdit::scalar(Target, 1.0)).unwrap();
    r.apply_panel_edit(PanelEdit::scalar(Opacity, 0.75)).unwrap();
    render(&mut r, false);
    assert_eq!(r.last_optical_passes, [false; 3]);
    r.apply_panel_edit(PanelEdit::scalar(Defaults, 0.0)).unwrap();
    assert!(r.needs_frame(false));
    render(&mut r, false);
    assert_eq!(r.last_optical_passes, [false; 3]);
    r.apply_panel_edit(PanelEdit::scalar(Target, 0.0)).unwrap();
    r.apply_panel_edit(PanelEdit::scalar(AntiAlias, 0.0)).unwrap();
    render(&mut r, false);
    assert_eq!(r.last_optical_passes, [false; 3]);
    r.set_image_background(2, 1, &[32, 128, 224, 255].repeat(2)).unwrap();
    render(&mut r, false);
    assert_eq!(r.last_optical_passes, [false, true, true]);
    r.apply_panel_edit(PanelEdit::scalar(AntiAlias, 1.0)).unwrap();
    assert!(r.needs_frame(false));
    render(&mut r, false);
    assert_eq!(r.last_optical_passes, [false; 3]);
    assert!(!r.needs_frame(false));
    r.apply_panel_edit(PanelEdit::scalar(Exposure, 0.0)).unwrap();
    render(&mut r, true);
    assert!(r.display_dirty);
    render(&mut r, false);
    assert_eq!(r.last_optical_passes, [false, false, true]);
    assert!(!r.needs_frame(false));

    // At a fixed wallpaper time each switch still refreshes lens, but
    // leaves the accepted backdrop pyramid in place in either direction.
    r.set_dawn_procedural_background(619).unwrap();
    render(&mut r, false);
    assert_eq!(r.last_optical_passes, [true; 3]);

    for (control, value) in [(GlassReflections, 0.0), (UiLights, 0.0),
        (UiLights, 1.0), (GlassReflections, 1.0), (BlurQuality, 2.0), (BlurQuality, 3.0)] {
        r.apply_panel_edit(PanelEdit::scalar(control, value)).unwrap();
        render(&mut r, false);
        assert_eq!(r.last_optical_passes, [false, false, true], "{}", control.key());
    }
    r.set_dawn_procedural_seed(620).unwrap();
    r.apply_panel_edit(PanelEdit::scalar(GlassReflections, 0.0)).unwrap();
    render(&mut r, false);
    assert_eq!(r.last_optical_passes, [true; 3], "switch must not revive invalid Frost");

    r.set_landscape_background(crate::landscape::Landscape::Trail).unwrap();
    assert!(r.motion_running());
    render(&mut r, false);
    assert_eq!(r.last_optical_passes, [true; 3]);
    render(&mut r, false);
    assert_eq!(r.last_optical_passes, [false; 3]);
    r.set_scene_time(r.source_seconds + 1.0);
    render(&mut r, false);
    assert_eq!(r.last_optical_passes, [true; 3]);
}

#[test]
fn media_revision_rejects_foreign_and_stale_frames() {
    assert!(accept_media_revision(None, 1, 0).unwrap());
    assert!(accept_media_revision(None, 0, 0).is_err());
    assert!(accept_media_revision(Some((0, 0)), 1, 1).is_err());
    assert!(accept_media_revision(Some((1, 4)), 2, 5).is_err());
    assert!(!accept_media_revision(Some((1, 4)), 1, 4).unwrap());
    assert!(!accept_media_revision(Some((1, 4)), 1, 3).unwrap());
    assert!(accept_media_revision(Some((1, 4)), 1, 5).unwrap());
}
#[test]
fn speed_changes_settle_prior_interval_and_resume_without_replay() {
    let phase = phase_step(0.0, 2.0, 1.0);
    assert_eq!(phase, 2.0);
    assert_eq!(phase_step(phase, 1.0, 3.0), 5.0);
    let frozen = phase_step(phase, 12.0, 0.0);
    assert_eq!(frozen, phase);
    assert_eq!(phase_step(frozen, 1.0, 0.5), 2.5);
}
#[test]
fn backdrop_and_frost_precede_optics_and_commit_after_validation() {
    let source = include_str!("../renderer.rs");
    let render = source.split("fn render_target(").nth(1).unwrap().split("fn write_uniforms(").next().unwrap();
    let order = ["dots.encode(", "wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)", ".frost.encode(",
        "&optics.pipelines.lens.compute", "raytrace-resolve",
        "optics.frame.background_valid = false", "self.queue.submit(Some(commands))",
        "self.poll_device(wgpu::PollType::Poll, \"material frame poll\")", "dots.accept(",
        "optics.frame.background_valid = true", "optics.frame.frost_valid = true"];
    for pair in order.windows(2) { assert!(render.find(pair[0]).unwrap() < render.find(pair[1]).unwrap()); }
}

#[test]
fn forced_colors_startup_has_no_optical_frame() {
    let options = RenderOptions::default();
    let limits = wgpu::Limits { max_texture_dimension_2d: 16384, max_compute_workgroup_storage_size: 0,
        ..wgpu::Limits::downlevel_defaults() };
    let size = (1714, 1382);
    for glass_reflections in [false, true] {
        for ui_lights in [false, true] {
            let options = RenderOptions { glass_reflections, ui_lights, ..options };
            assert_eq!(startup_optical_size(size, &options, &limits, true), Ok(None));
        }
    }
    assert!(startup_optical_size(size, &options, &limits, false).is_err());
    let limits = wgpu::Limits { max_compute_workgroup_storage_size: 7, ..limits };
    assert!(startup_optical_size(size, &options, &limits, false).is_err());
    let limits = wgpu::Limits { max_compute_workgroup_storage_size: 8, ..limits };
    assert_eq!(startup_optical_size(size, &options, &limits, false), Ok(Some(size)));
    assert!(startup_optical_size((16384, 16384), &options, &limits, false).is_err());
    assert_eq!(startup_optical_size((16384, 16384), &options, &limits, true), Ok(None));
    assert!(startup_optical_size((16385, 1382), &options, &limits, true).is_err());
    assert!(startup_optical_size((0, 1382), &options, &limits, true).is_err());
}

#[test]
fn active_display_defaults() {
    let defaults = crate::panel::PanelValues::default();
    let options = RenderOptions::default();
    assert_eq!(defaults.ui_lights, options.ui_lights);
    assert_eq!(defaults.glass_reflections, options.glass_reflections);
    assert_eq!(defaults.anti_alias, AntiAliasing::default().enabled);
    assert_eq!(defaults.glass_edge_width, crate::scene::GLASS_EDGE_WIDTH_DEFAULT);
    assert_eq!(defaults.reflection_strength, crate::scene::GLASS_REFLECTANCE_DEFAULT);
    assert_eq!(defaults.reflection_roughness, crate::scene::GLASS_ROUGHNESS_DEFAULT);
}

#[test]
fn options_and_device_dimensions() {
    let limits = wgpu::Limits::downlevel_defaults();
    let options = RenderOptions::default();
    assert!(options.validate().is_ok());
    assert_eq!(frame_size(1280, 800, &options, &limits).unwrap(), (1280, 800));
    assert!(frame_size(0, 800, &options, &limits).is_err());
    assert!(RenderOptions { render_scale: f32::NAN, ..options }.validate().is_err());
    let mut large = limits;
    large.max_texture_dimension_2d = 16384;
    assert_eq!(frame_size(16384, 16384, &options, &large).unwrap(), (16384, 16384));
    for render_scale in [0.125, 2.0] {
        let scaled = RenderOptions { render_scale, ..options };
        assert!(scaled.validate().is_ok());
        assert!(frame_size(1280, 800, &scaled, &large).is_ok());
    }
    assert!(frame_size(16384, 16384, &RenderOptions { render_scale: 2.0, ..options }, &large).is_err());
    assert!(frame_size(3840, 2160, &options, &large).is_ok());
    let half = RenderOptions { render_scale: 0.5, ..RenderOptions::default() };
    assert_eq!(frame_size(1280, 800, &half, &large).unwrap(), (640, 400));
}

#[test]
fn frame_image_accounting_keeps_overflow_detection_without_policy_ceiling() {
    let size = (4360, 4280);
    let wall = lens::FrostFrame::byte_size(size).unwrap();
    let base = frame_image_bytes(size).unwrap();
    assert_eq!(base, u64::from(size.0) * u64::from(size.1) * 40 + wall);
    assert!(base.checked_add(u64::MAX).is_none());
    assert_eq!(ReplayFrost::Lower.byte_size(size), Some(wall));
    assert_eq!(ReplayFrost::Topbar.byte_size(size), Some(wall));
    assert_eq!(ReplayFrost::Both.byte_size(size), Some(wall * 2));
    assert_eq!(frame_image_bytes((u32::MAX, u32::MAX)), None);
}

#[test]
fn wall_frost_tracks_background_and_validity_for_every_effect_pair() {
    for glass_reflections in [false, true] {
        for ui_lights in [false, true] {
            assert!(RenderOptions { glass_reflections, ui_lights, ..Default::default() }.validate().is_ok());
            assert!(!needs_frost_dispatch(false, true));
            assert!(needs_frost_dispatch(true, true));
            assert!(needs_frost_dispatch(false, false));
            assert!(lens_inputs_invalid(true, false, needs_frost_dispatch(true, true), false));
        }
    }
}
