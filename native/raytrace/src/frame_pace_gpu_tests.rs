// Opt-in only. See the frame-pace bench runner for fixture provenance and locking.
#[cfg(target_os = "linux")]
mod frame_pace {
    use super::*;
    use crate::{gpu_timings::GpuTimings, renderer::RenderOptions, ui_material::UiEmission};
    use std::{fs::File, io::{Read, Write}, sync::{Arc, Mutex}};

    const VW: u32 = 1714;
    const VH: u32 = 1382;
    const V: [f32; 2] = [VW as f32, VH as f32];
    const MW: u32 = 2880;
    const MH: u32 = 2880;
    const WARM: usize = 4;
    const SAMPLES: usize = 12;
    const SIDE: f32 = 88. * 4. / 3.;

    fn slab(x: f32, y: f32, width: f32, height: f32, corner_radius: f32) -> GlassSurface {
        GlassSurface { x, y, width, height, corner_radius, viewport_width: V[0], viewport_height: V[1] }
    }

    fn chat(r: &mut Renderer, folded: bool) -> bool {
        use crate::glass_surface::ChatGlassSurface;
        let y = if folded { 1200. } else { 1116. };
        let right = V[0] - 24.;
        let left = SIDE + 24.;
        let transcript = [left, 91., right, y];
        let clip = [left, 91., right, V[1]];
        let patch = |surface, clip| ChatGlassSurface { surface, clip };
        r.set_chat_glass(&[
            patch(slab(right - 662., 135., 600., 51., 14.), transcript),
            patch(slab(left + 50., 204., 600., 109., 14.), transcript),
            patch(slab(right - 547., 331., 485., 51., 14.), transcript),
            patch(slab(left + 50., 400., 600., 80., 14.), transcript),
            patch(slab(left, y, right - left, 1252. - y, 51_f32.min((1252. - y) * 0.5)), clip),
        ]).unwrap()
    }

    fn fixed_lights() -> Vec<UiLight> {
        let colors = [[0.30, 0.80, 1.], [1., 0.55, 0.25], [0.65, 0.39, 1.], [0.28, 1., 0.68]];
        let x = SIDE * 0.5;
        let anchor = V[1] - 75.;
        let mut lights = vec![UiLight { id: 400, center: [x, anchor], viewport: V,
            color: colors[1], power: 1.6, shape: UiLightShape::Ring { radius: 8., stroke: 1. } }];
        let clip = [0., 24., SIDE, anchor - 42.];
        // A settled scroll offset cuts one incoming link and the last visible
        // outgoing link. Use the producer's mark, gap, and trimmed-cap sizes.
        let ys: Vec<_> = (0..32).map(|i| 90. - 110. + if i == 0 { 0. } else { 192. + (i - 1) as f32 * 96. }).collect();
        let marks = (0..32).map(|i| if i == 1 { 24. } else { 3. }).collect::<Vec<_>>();
        let ids = |i: usize, slots: [u64; 4], base| slots.get(i).copied().unwrap_or(base + i as u64 + 1);
        for (i, &y) in ys.iter().enumerate() {
            let radius = marks[i];
            lights.extend((UiLight { id: ids(i, [100, 101, 102, 103], 11000), center: [x, y], viewport: V,
                color: colors[i % 4], power: if i == 1 { 1.87 } else { 0.22 },
                shape: if i == 1 { UiLightShape::Ring { radius: radius - 0.875, stroke: 1.75 } }
                        else { UiLightShape::Disc { radius } }, }).clipped_to(clip));
        }
        for i in 0..ys.len() - 1 {
            lights.extend((UiLight { id: ids(i, [200, 201, 202, 10003], 10000), center: [x, ys[i] + marks[i] + 0.3], viewport: V,
                color: colors[i % 4], power: if i == 1 { 0.05 } else { 0.025 },
                shape: UiLightShape::Segment { end: [x, ys[i + 1] - marks[i + 1] - 0.3], stroke: 0.6 }, }).clipped_to(clip));
        }
        lights.push(UiLight::topbar_tab(SIDE + 431., [0., 91.], V, 80.).unwrap());
        lights
    }

    fn snapshots() -> [Vec<UiLight>; 3] {
        let path = std::env::var_os("PION_FRAME_PACE_FIXTURE").expect("use bench runner to supply frozen 926 lamp chords");
        let file = File::open(path).unwrap();
        let mut text = String::new();
        file.take(48 * 1024).read_to_string(&mut text).unwrap();
        let mut lights = [fixed_lights(), fixed_lights(), fixed_lights()];
        for row in text.lines() {
            let mut row = row.split_ascii_whitespace();
            let pose: usize = row.next().unwrap().parse().unwrap();
            let id: u64 = row.next().unwrap().parse().unwrap();
            let [ax, ay, bx, by, red, green, blue, stroke, p, q, l, t, r, b] =
                std::array::from_fn(|_| row.next().unwrap().parse::<f32>().unwrap());
            assert!(row.next().is_none());
            let light = UiLight::graded_segment(id, [ax, ay], [bx, by], V, [red, green, blue], stroke, [p, q])
                .and_then(|light| light.clipped_to([l, t, r, b])).unwrap();
            assert!(matches!(light.shape, UiLightShape::ClippedGradedSegment { .. }));
            lights[pose].push(light);
        }
        for pose in &lights {
            for base in [9100, 9200] {
                assert!((8..=10).contains(&pose.iter().filter(|p| (base..base + 10).contains(&p.id)).count()));
            }
        }
        lights
    }

    fn hardware() -> (Renderer, Arc<Mutex<Vec<String>>>) {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN, ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance, force_fallback_adapter: false,
            ..Default::default()
        })).expect("headless Vulkan adapter");
        let info = adapter.get_info();
        assert_eq!(info.backend, wgpu::Backend::Vulkan);
        assert_ne!(info.device_type, wgpu::DeviceType::Cpu);
        let features = GpuTimings::required_features(adapter.features(), true);
        assert!(features.contains(wgpu::Features::TIMESTAMP_QUERY));
        let mut limits = wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits());
        limits.max_storage_buffer_binding_size = u64::from(48 * VW * VH).max(limits.max_storage_buffer_binding_size);
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_features: features, required_limits: limits, ..Default::default()
        })).expect("timestamp-capable Vulkan device and readback limits");
        let errors = Arc::new(Mutex::new(Vec::new()));
        let report = errors.clone();
        device.on_uncaptured_error(Arc::new(move |error| report.lock().unwrap().push(error.to_string())));
        let report = errors.clone();
        device.set_device_lost_callback(move |reason, message| {
            if reason != wgpu::DeviceLostReason::Destroyed { report.lock().unwrap().push(format!("device lost {reason:?}: {message}")); }
        });
        eprintln!("PACE device={info:?} viewport={VW}x{VH} samples={SAMPLES} warmup={WARM}");
        let owner = pollster::block_on(Renderer::new_shared(&adapter, device, queue, VW, VH, FORMAT,
            RenderOptions::default(), false)).unwrap();
        (owner, errors)
    }

    fn update_media(r: &mut Renderer, rev: &mut u64, rgba: &[u8]) {
        *rev += 1;
        assert!(r.update_media_background(1, *rev, MW, MH, rgba).unwrap());
        assert!(!r.update_media_background(1, *rev, MW, MH, rgba).unwrap());
    }

    fn render(r: &mut Renderer, p: &Probe, errors: &Mutex<Vec<String>>) {
        assert!(r.needs_frame(false), "fixture failed to invalidate");
        if let Err(error) = r.render_into(false, &PanelDraw::default(), 1., false, &p.target, &p.view) {
            finish_hardware_fixture(r, errors);
            panic!("{error}");
        }
        finish_hardware_fixture(r, errors);
        assert!(!r.needs_frame(false), "fixture failed to settle");
        if let Some(timing) = &mut r.gpu_timings {
            timing.poll();
            timing.flush_idle();
        }
    }

    fn measure(r: &mut Renderer, p: &Probe, errors: &Mutex<Vec<String>>, preset: &str, kind: &str,
               mut update: impl FnMut(&mut Renderer, usize)) {
        for i in 0..WARM + SAMPLES {
            let sample = i >= WARM;
            if i == WARM { r.gpu_timings = Some(GpuTimings::new(&r.device, &r.queue)); }
            if sample { eprintln!("PACE sample {preset} {kind} {}", i - WARM); }
            update(r, i);
            render(r, p, errors);
        }
        r.gpu_timings = None;
    }

    #[derive(Default)]
    struct Delta { lanes: usize, changed: usize, violations: usize, max: f32, square: f64, worst: usize }

    impl Delta {
        fn add(&mut self, index: usize, a: f32, b: f32, tolerance: f32) {
            self.lanes += 1;
            if !a.is_finite() || !b.is_finite() { self.violations += 1; return; }
            let d = (a - b).abs();
            self.changed += usize::from(d > 0.);
            self.violations += usize::from(d > tolerance);
            self.square += f64::from(d).powi(2);
            if d > self.max { self.max = d; self.worst = index; }
        }
    }

    fn lens_region(x: u32, y: u32) -> usize {
        // The boxes identify reporting partitions rather than support masks.
        // All pixels, including all gaps and weak reflection tails, are checked.
        match (x, y) {
            (x, _) if x < 118 => 0, // sidebar, clipping boundaries and links
            (_, 0..=91) => 1, // topbar/tab
            (x, 1116..=1168 | 1200..=1252) if (495..=800).contains(&x) || (1020..=1360).contains(&x) => 2,
            (_, 1116..=1252) => 3, // between/beyond status sources
            _ => 4, // transcript, composer and outside lamps
        }
    }

    enum Reference { None, Record(File), Compare(File) }

    impl Reference {
        fn open() -> Self {
            let Some(mode) = std::env::var_os("PION_FRAME_PACE_REFERENCE_MODE") else { return Self::None; };
            let fd: i32 = std::env::var("PION_FRAME_PACE_REFERENCE_FD").unwrap().parse().unwrap();
            assert!(fd >= 3);
            // Open an independent cursor on the runner-owned anonymous memfd.
            let path = format!("/proc/self/fd/{fd}");
            let file = match mode.to_str().unwrap() {
                "record" => std::fs::OpenOptions::new().write(true).open(path).unwrap(),
                "compare" => File::open(path).unwrap(),
                _ => panic!("invalid reference mode"),
            };
            if mode == "record" { Self::Record(file) } else { Self::Compare(file) }
        }
    }

    fn image_evidence(reference: &mut Reference, preset: &str, tag: &str, frame: &Frame) -> [u64; 4] {
        use std::hash::{DefaultHasher, Hasher};
        let n = (VW * VH) as usize;
        let layers = ["final", "guide", "hdr", "reflection"];
        let mut hashes = [0; 4];
        let mut total_violations = 0;
        for (layer, name) in layers.into_iter().enumerate() {
            let (bytes, stride) = if layer == 0 { (&frame.bytes[..4 * n], 4) }
                else { (&frame.bytes[(4 + 16 * (layer - 1)) * n..(4 + 16 * layer) * n], 16) };
            let mut hasher = DefaultHasher::new();
            hasher.write(bytes);
            hashes[layer] = hasher.finish();
            eprintln!("PACE checksum {preset} {tag} {name} {:016x}", hashes[layer]);
            if let Reference::Record(file) = reference { file.write_all(bytes).unwrap(); }
            if let Reference::Compare(file) = reference {
                let mut regions: [Delta; 5] = std::array::from_fn(|_| Delta::default());
                let mut buf = vec![0; stride * VW as usize];
                for (y, row) in bytes.chunks_exact(buf.len()).enumerate() {
                    file.read_exact(&mut buf).unwrap();
                    for (x, (a, b)) in row.chunks_exact(stride).zip(buf.chunks_exact(stride)).enumerate() {
                        let rect = lens_region(x as u32, y as u32);
                        for c in 0..4 {
                            let (a, b, tol) = if layer == 0 { (f32::from(a[c]), f32::from(b[c]), 1.) }
                                else {
                                    let (a, b) = (lane(a, c), lane(b, c));
                                    // RGBA16F: two representable steps at the reference magnitude,
                                    // including subnormals. RGBA32F guide is an exact geometry contract.
                                    let tol = if layer == 1 { 0. } else { 2_f32.powi(b.abs().log2().floor().max(-14.) as i32 - 9) };
                                    (a, b, tol)
                                };
                            regions[rect].add(4 * (y * VW as usize + x) + c, a, b, tol);
                        }
                    }
                }
                for (region, d) in regions.iter().enumerate() {
                    let rms = (d.square / d.lanes as f64).sqrt();
                    let material_limit = if layer == 0 { 0.05 } else if layer == 1 { 0. } else { 0.0001 };
                    total_violations += d.violations + usize::from(rms > material_limit);
                    eprintln!("PACE delta {preset} {tag} {name} region={region} changed={}/{} max={:.8} rms={rms:.8} violations={} worst=({},{},{})",
                        d.changed, d.lanes, d.max, d.violations, (d.worst / 4) % VW as usize, (d.worst / 4) / VW as usize, d.worst % 4);
                }
            }
        }
        assert_eq!(total_violations, 0, "material delta: {preset}/{tag}");
        hashes
    }

    #[test]
    #[ignore = "opt-in hardware timestamps/readback; use frame-pace bench runner with measure.lock"]
    fn expanded_926_frame_pace() {
        let (Ok(lock), Some(mode)) = (std::env::var("PION_FRAME_PACE_LOCK_FD"), std::env::var_os("PION_FRAME_PACE")) else { return; };
        assert_eq!(std::fs::read_link(format!("/proc/self/fd/{lock}")).unwrap(),
            std::path::Path::new("/tmp/pion-before-frame-pace-JhWZGXS1/measure.lock"));
        let mode = mode.to_str().unwrap();
        assert!(matches!(mode, "timing" | "evidence" | "both"));
        let lamps = snapshots();
        let original = reference_rgba("PION_FRAME_PACE_RGBA");
        let media_label = if original.is_some() { "external-original-rgba" } else { "numeric-surrogate" };
        let a = original.unwrap_or_else(|| media_at(MW, MH, |x, y| {
            [((x / 11 + y / 19) % 233) as u8, ((x / 7 + y / 29) % 217) as u8, ((2 * x + y / 3) % 181) as u8, 255]
        }));
        let b = media_at(MW, MH, |x, y| [(91 + (x / 11 + y / 23) % 154) as u8,
            (23 + (x / 31 + y / 7) % 124) as u8, (13 + (x / 9 + y / 19) % 99) as u8, 255]);
        eprintln!("PACE media={media_label} initial={MW}x{MH} replacement=numeric-same-dimensions lights={:?}", lamps.each_ref().map(Vec::len));
        let mut reference = Reference::open();
        for (preset, edge, rough, top) in [("narrow", 0.004, 0.10, 0.35), ("wide", 0.054, 0.05, 0.05)] {
            let (mut r, errors) = hardware();
            let p = Probe::new(&r);
            assert_eq!(p.target.size().width, VW);
            assert_eq!(p.target.size().height, VH);
            let left = SIDE + 24.;
            let right = V[0] - 24.;
            let mut rev = 0;
            update_media(&mut r, &mut rev, &a);
            edit(&mut r, Control::Paused, 1.);
            edit(&mut r, Control::EdgeWidth, edge);
            edit(&mut r, Control::ReflectionRoughness, rough);
            edit(&mut r, Control::Target, 4.);
            assert_eq!(r.selected_target(), 3003);
            edit(&mut r, Control::ReflectionRoughness, top);
            edit(&mut r, Control::Target, 0.);
            r.set_glass_surface(slab(left, 1256., right - left, 102., 51.)).unwrap();
            r.set_glass_panels(Some(slab(0., 0., SIDE, V[1], 0.)), Some(slab(SIDE, 0., V[0] - SIDE, 91., 0.))).unwrap();
            let center = [left + 51., 1307.];
            r.set_ui_materials(UiMaterialSnapshot {
                glass: Some(slab(center[0] - 22.5, center[1] - 22.5, 45., 45., 22.5)),
                emission: Some(UiEmission { center, viewport: V, rotation: 0., scale: [1.; 2], size: 24., power: 0. }),
            }).unwrap();
            assert!(chat(&mut r, false));
            eprintln!("PACE preset {preset} edge={edge} roughness={rough} topbar_roughness={top}");
            if mode != "evidence" {
                measure(&mut r, &p, &errors, preset, "hover-gold", |r, i| {
                    assert!(r.set_ui_lights(&lamps[i % 2]).unwrap());
                });
                measure(&mut r, &p, &errors, preset, "geometry", |r, i| {
                    let folded = i % 2 == 0;
                    assert!(chat(r, folded));
                    assert!(r.set_ui_lights(&lamps[if folded { 2 } else { 0 }]).unwrap());
                });
                measure(&mut r, &p, &errors, preset, "media", |r, i| {
                    update_media(r, &mut rev, if i % 2 == 0 { &b } else { &a });
                });
            }
            if mode != "timing" {
                r.set_ui_lights(&lamps[0]).unwrap();
                let first = image_evidence(&mut reference, preset, "both-a", &p.draw(&mut r, "both-a"));
                assert!(r.set_ui_lights(&lamps[1]).unwrap());
                let moved = image_evidence(&mut reference, preset, "both-b", &p.draw(&mut r, "both-b"));
                assert_eq!(first[1], moved[1], "lamp-only update changed guide");
                for i in [0, 2, 3] { assert_ne!(first[i], moved[i], "stale lamp output layer {i}"); }
                assert!(r.set_ui_lights(&fixed_lights()).unwrap());
                let dark = image_evidence(&mut reference, preset, "retired", &p.draw(&mut r, "retired"));
                assert_eq!(first[1], dark[1]);
                for i in [0, 2, 3] { assert_ne!(moved[i], dark[i], "stale retirement output layer {i}"); }
                assert!(chat(&mut r, true));
                assert!(r.set_ui_lights(&lamps[2]).unwrap());
                let folded = image_evidence(&mut reference, preset, "folded", &p.draw(&mut r, "folded"));
                assert_ne!(folded[1], first[1], "stale geometry guide");
                assert!(chat(&mut r, false));
                assert!(r.set_ui_lights(&lamps[0]).unwrap());
                update_media(&mut r, &mut rev, &b);
                let media_b = image_evidence(&mut reference, preset, "media-b", &p.draw(&mut r, "media-b"));
                assert_eq!(first[1], media_b[1]);
                for i in [0, 2, 3] { assert_ne!(first[i], media_b[i], "stale media output layer {i}"); }
                update_media(&mut r, &mut rev, &a);
                let restored = image_evidence(&mut reference, preset, "restored", &p.draw(&mut r, "restored"));
                assert_eq!(first, restored, "A→B→A failed exact restore");
            }
            finish_hardware_fixture(&r, &errors);
        }
        if let Reference::Compare(mut file) = reference { assert_eq!(file.read(&mut [0]).unwrap(), 0); }
    }
}
