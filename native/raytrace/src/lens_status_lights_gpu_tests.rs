// Included by renderer::tests::lens_preview.
#[test]
#[ignore = "explicit headless readback on a hardware Vulkan GPU"]
fn status_segments_subpixel_join() {
    use std::sync::{Arc, Mutex};
    use Control::*;

    const W: u32 = 512;
    const H: u32 = 256;
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
    assert_ne!(adapter.get_info().device_type, wgpu::DeviceType::Cpu);
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
        ..Default::default()
    })).unwrap();
    let errors = Arc::new(Mutex::new(Vec::new()));
    for render_scale in [1.0, 0.5] {
        let report = errors.clone();
        device.on_uncaptured_error(Arc::new(move |e| report.lock().unwrap().push(e.to_string())));
        let mut r = pollster::block_on(Renderer::new_shared(&adapter, device.clone(), queue.clone(), W, H,
            FORMAT, super::super::RenderOptions { render_scale, ..Default::default() }, false)).unwrap();
        for (control, value) in [(Glass, 0.0), (ReflectionStrength, 0.0), (AntiAlias, 0.0), (Sharpen, 0.0), (Exposure, 0.0)] {
            edit(&mut r, control, value);
        }
        assert!(r.update_media_background(1, 1, 1, 1, &[0, 0, 0, 255]).unwrap());
        let mut lights = Vec::new();
        let cases = [(64u32, 0.0), (160, -0.25), (256, 0.25), (352, 0.5)];
        for (column, phase) in cases {
            let x = column as f32 + 0.5 + phase;
            let y = 100.5;
            for (index, (left, right, powers)) in [(x-20.0, x, [0.48, 0.24]), (x, x+20.0, [0.24, 0.48])].into_iter().enumerate() {
                lights.push(UiLight::graded_segment(u64::from(column)+index as u64, [left, y], [right, y],
                    [W as f32, H as f32], [1.0, 0.34, 0.052], 2.65, powers).unwrap()
                    .clipped_to([left, 0.0, right, H as f32]).unwrap());
            }
        }
        assert_eq!(r.set_ui_lights(&lights), Ok(true));
        let f = Probe::with_target(&r, W, H).draw(&mut r, "graded subpixel joins");
        let red = |x, y| pion_ui::color::srgb_to_linear(f32::from(f.rgba[(4 * (y * W + x)) as usize])/255.0);
        let samples = cases.map(|(x, phase)| (phase, [red(x-1, 100), red(x, 100), red(x+1, 100)], red(x, 101)));
        eprintln!("STATUS optics {render_scale}: {samples:?}");
        finish_hardware_fixture(&r, &errors);
        for (_, core, edge) in samples {
            assert!(core.into_iter().all(|v| (v-0.24).abs() < 0.008), "center seam: {core:?}");
            assert!(edge > 0.17 && edge < 0.22, "edge seam: {edge}");
        }
        assert_eq!(red(64, 102), 0.0, "direct escaped the finite aperture");
    }
}

// The opt-in fixture renders the same measured glass with ordinary and
// independently graded capsule lamps.
#[test]
#[ignore = "explicit headless readback on a hardware Vulkan GPU"]
fn status_segments_share_lens_and_cache() {
    use crate::{glass_surface::ChatGlassSurface, gpu_timings::GpuTimings};
    use std::sync::{Arc, Mutex};
    use Control::*;

    const WIDTH: u32 = 1714;
    const HEIGHT: u32 = 1382;
    const CLIP_BOTTOM: u32 = 1161;
    const LENS: [bool; 3] = [false, false, true];
    const CACHED: [bool; 3] = [false; 3];
    let viewport = [WIDTH as f32, HEIGHT as f32];
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        ..Default::default()
    })).expect("headless Vulkan adapter unavailable");
    let info = adapter.get_info();
    assert_eq!(info.backend, wgpu::Backend::Vulkan);
    assert_ne!(info.device_type, wgpu::DeviceType::Cpu, "software GPU rejected: {info:?}");
    let required_features = GpuTimings::required_features(adapter.features(), true);
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("status segment fixture"),
        required_features,
        required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
        ..Default::default()
    })).unwrap();
    let errors = Arc::new(Mutex::new(Vec::new()));
    let report = errors.clone();
    device.on_uncaptured_error(Arc::new(move |e| report.lock().unwrap().push(e.to_string())));
    let report = errors.clone();
    device.set_device_lost_callback(move |reason, message| {
        if reason != wgpu::DeviceLostReason::Destroyed {
            report.lock().unwrap().push(format!("device lost {reason:?}: {message}"));
        }
    });
    eprintln!("STATUS segments hardware: {} ({}), timestamps={}", info.name, info.driver_info,
        required_features.contains(wgpu::Features::TIMESTAMP_QUERY));
    let mut r = pollster::block_on(Renderer::new_shared(&adapter, device, queue, WIDTH, HEIGHT,
        FORMAT, super::super::RenderOptions::default(), false)).unwrap();
    let surface = |x, y, width, height, corner_radius| GlassSurface {
        x, y, width, height, corner_radius, viewport_width: viewport[0], viewport_height: viewport[1],
    };
    let seam = 117.0 + 1.0 / 3.0;
    r.set_glass_panels(Some(surface(0.0, 0.0, seam, viewport[1], 0.0)),
        Some(surface(seam, 0.0, viewport[0] - seam, 91.0, 0.0))).unwrap();
    r.set_glass_surface(surface(seam + 24.0, 1256.0, viewport[0] - seam - 48.0, 102.0, 51.0)).unwrap();
    let status = ChatGlassSurface {
        surface: surface(145.0, 1090.0, 1543.0, 128.0, 20.0),
        clip: [145.0, 1090.0, 1688.0, 1218.0],
    };
    assert_eq!(r.set_chat_glass(&[status]), Ok(true));
    for (control, value) in [(Glass, 1.0), (Opacity, 0.0), (BackgroundBlur, 0.0),
        (ReflectionStrength, 0.4), (ReflectionRoughness, 0.22), (AntiAlias, 0.0),
        (Sharpen, 0.0), (Exposure, 0.0)] {
        edit(&mut r, control, value);
    }
    // Green-only media provides a nonzero T witness while keeping the lamp's
    // red R and red foreground core independently observable. Upload once.
    assert!(r.update_media_background(1, 1, 1, 1, &[0, 96, 0, 255]).unwrap());
    let probe = Probe::new(&r);
    let base = probe.draw(&mut r, "status: initial no-light frame");
    let pixel = |x, y| (y * WIDTH + x) as usize;
    let inside = pixel(460, CLIP_BOTTOM);
    assert_eq!(base.guide[inside][3], 3100.0);
    assert!(base.hdr[inside][1] > 0.05);
    let draw = |r: &mut Renderer, label, passes, timed| {
        // At most one timestamp interval per active pass in each named draw.
        // Probe's readback polls completion outside the timestamp intervals.
        if timed && required_features.contains(wgpu::Features::TIMESTAMP_QUERY) {
            r.gpu_timings = Some(GpuTimings::new(&r.device, &r.queue));
            eprintln!("STATUS {label}");
        }
        let f = probe.draw(r, label);
        if let Some(mut timings) = r.gpu_timings.take() {
            timings.poll();
            timings.flush_idle();
        }
        assert_eq!(r.last_optical_passes, passes, "{label}");
        assert_eq!(r.media_revision, Some((1, 1)));
        f
    };
    assert!(draw(&mut r, "static cached, no lights", CACHED, true).bytes == base.bytes);

    for (x, n, label) in [(450, 6, "phase A (6 lamps)"), (524, 10, "phase B (10 lamps)")] {
        let right = x + 4 * n - 2;
        let lights: Vec<_> = (0..n).map(|j| {
            let x = (x + 4 * j) as f32;
            let y = CLIP_BOTTOM as f32 - 0.5;
            let light = UiLight { id: 6000 + u64::from(j), center: [x, y], viewport,
                color: [1.0, 0.0, 0.0], power: 0.32,
                shape: UiLightShape::Segment { end: [x + 2.0, y], stroke: 3.5 },
            };
            let clipped = light.clipped_to([145.0, 1090.0, 1688.0, CLIP_BOTTOM as f32]).unwrap();
            assert!(matches!(clipped.shape, UiLightShape::ClippedSegment { .. }));
            clipped
        }).collect();
        assert_eq!(r.set_ui_lights(&lights), Ok(true));
        assert!(r.needs_frame(false));
        let on = draw(&mut r, label, LENS, true);
        let core = pixel(x + 1, CLIP_BOTTOM - 1);
        // This receiver is inside the underlying glass but the pixel's entire
        // area is beyond the source clip. Only the GGX return can reach it.
        let adjacent = pixel(x + 1, CLIP_BOTTOM);
        assert_eq!(on.guide, base.guide);
        let reflected = on.reflected[adjacent][0];
        let delta = on.rgba[4 * core] as i16 - on.rgba[4 * adjacent] as i16;
        eprintln!("STATUS {label}: off-core raw R={reflected:.8}, core-to-adjacent red code delta={delta}");
        assert!(reflected > 0.0001, "{label}: missing off-core R");
        assert!(on.rgba[4 * core] > 110, "{label}: missing direct core");
        for (i, p) in on.hdr.iter().enumerate() {
            // The green backdrop also makes real rear-wall R at bevels;
            // subtract it in both frames to isolate T. HDR and raw R are f16.
            for (c, value) in p.iter().enumerate().take(3) {
                let expected = base.hdr[i][c] + (on.reflected[i][c] - base.reflected[i][c]);
                assert!((value - expected).abs() <= 0.002 * expected.abs() + 0.000001,
                    "{label}: T changed at {i} channel {c}: {value} vs {expected}");
            }
            let px = (i as u32) % WIDTH;
            let py = (i as u32) / WIDTH;
            let red_without_core = (255.0 * pion_ui::color::linear_to_srgb(p[0].clamp(0.0, 1.0))).round() as u8;
            // Conservative capsule footprint in display pixels, intersected
            // with the exact clip. Resolve is native-sized and AA is off.
            let possible_core = (x - 2..right + 2).contains(&px)
                && (CLIP_BOTTOM - 3..CLIP_BOTTOM).contains(&py);
            let actual = on.rgba[4 * i];
            if i == core { assert!(actual.saturating_sub(red_without_core) > 30, "{label}: core came from HDR"); }
            if !possible_core {
                assert!(actual.abs_diff(red_without_core) <= 1, "{label}: direct light escaped at {px},{py}: {actual} vs {red_without_core}");
            }
        }
        assert_eq!(r.set_ui_lights(&lights), Ok(false));
        assert!(!r.needs_frame(false));
        assert!(draw(&mut r, "identical accepted list", CACHED, n == 10).bytes == on.bytes);
    }
    let clip = [145.0, 1090.0, 1688.0, CLIP_BOTTOM as f32];
    let gold = [1.0, 0.50, 0.0];
    let blue = [0.0, 0.28, 1.0];
    let make = |id, start, end, color, powers| {
        UiLight::graded_segment(id, start, end, viewport, color, 6.0, powers).unwrap()
    };
    let a = make(9100, [452.5, 1159.5], [480.0, 1159.5], gold, [0.60, 0.24]);
    let b = make(9101, [480.0, 1159.5], [509.5, 1159.5], gold, [0.24, 0.48]);
    let c = make(9102, [605.5, 1153.5], [641.5, 1159.5], blue, [0.72, 0.0]);
    let join_left = [clip[0], clip[1], 480.0, clip[3]];
    let join_right = [480.0, clip[1], clip[2], clip[3]];
    let lamps = [a.clipped_to(join_left).unwrap(), b.clipped_to(join_right).unwrap(), c.clipped_to(clip).unwrap()];
    assert_eq!(r.set_ui_lights(&lamps), Ok(true));
    let graded = draw(&mut r, "graded gold join & blue taper", LENS, true);
    assert_eq!(graded.guide, base.guide);
    for (i, p) in graded.hdr.iter().enumerate() {
        for (channel, value) in p.iter().enumerate().take(3) {
            let expected = base.hdr[i][channel] + (graded.reflected[i][channel] - base.reflected[i][channel]);
            assert!((value - expected).abs() <= 0.002 * expected.abs() + 0.000001, "graded T delta at {i}");
        }
    }
    let direct = |f: &Frame, x, y, channel| {
        let i = pixel(x,y);
        pion_ui::color::srgb_to_linear(f32::from(f.rgba[4*i+channel])/255.0) - f.hdr[i][channel]
    };
    let warm = |x| direct(&graded, x, 1159, 0);
    let cold = |x, y| direct(&graded, x, y, 2);
    let rr = |f: &Frame, x, channel| f.reflected[pixel(x, CLIP_BOTTOM)][channel];
    let gold_join = [warm(479), warm(480)];
    let blue_tip = [cold(605, 1153), cold(623, 1156), cold(634, 1158), cold(638, 1159), cold(642, 1159)];
    let gold_r = [rr(&graded, 452, 0), rr(&graded, 479, 0), rr(&graded, 480, 0)];
    let blue_r = [rr(&graded, 608, 2), rr(&graded, 623, 2), rr(&graded, 641, 2)];
    eprintln!("STATUS graded: gold direct join {gold_join:?}; blue direct {blue_tip:?}; gold off-core R {gold_r:?}; blue off-core R {blue_r:?}");
    assert!((warm(452)-0.60).abs() < 0.01 && (warm(509)-0.48).abs() < 0.01);
    assert!(gold_join.into_iter().all(|v| (v-0.24).abs() < 0.008), "clip seam or double core");
    assert!(blue_tip.windows(2).all(|w| w[0] > w[1]) && blue_tip[4].abs() < 0.001);
    assert!((blue_tip[0]-0.72).abs() < 0.01 && (blue_tip[1]-0.36).abs() < 0.01);
    // At the join rough R includes both retained half-caps; at the
    // outer tip there is less emitting area even with higher local power.
    assert!(gold_r[0] > 0.001 && gold_r[1] > 0.001 && (gold_r[1]-gold_r[2]).abs() < 0.001);
    assert!(blue_r[0] > blue_r[1] && blue_r[1] > blue_r[2] && blue_r[2] > 0.00001);
    // The first outside center can see the sliver of its equal-area disk
    // inside the clip. One pixel farther away the footprint is disjoint.
    assert!(direct(&graded, 480, CLIP_BOTTOM, 0).abs() < 0.009);
    assert!(direct(&graded, 623, CLIP_BOTTOM, 2).abs() < 0.013);
    assert!(direct(&graded, 480, CLIP_BOTTOM + 1, 0).abs() < 0.001);
    assert!(direct(&graded, 623, CLIP_BOTTOM + 1, 2).abs() < 0.001);
    assert_eq!(r.set_ui_lights(&lamps), Ok(false));
    assert!(draw(&mut r, "graded cache hit", CACHED, false).bytes == graded.bytes);

    // Remove just the bright portion with an oblique capsule crossing the
    // crop: reflect the retained dim portion, without moving the fade origin.
    let mut trimmed = lamps;
    trimmed[2] = c.clipped_to([623.0, clip[1], clip[2], clip[3]]).unwrap();
    assert_eq!(r.set_ui_lights(&trimmed), Ok(true));
    let crop = draw(&mut r, "graded hidden bright end", LENS, false);
    let hidden_r = rr(&crop, 608, 2);
    eprintln!("STATUS graded crop: blue off-core R at hidden end {} -> {hidden_r}", blue_r[0]);
    assert!(hidden_r > 0.0 && hidden_r < 0.4*blue_r[0]);
    assert!(direct(&crop, 605, 1153, 2).abs() < 0.001);
    assert!((direct(&crop, 634, 1158, 2)-blue_tip[2]).abs() < 0.003);
    assert_eq!(rr(&crop, 479, 0), gold_r[1]);
    assert_eq!(r.set_ui_lights(&[]), Ok(true));
    assert!(r.needs_frame(false));
    assert!(draw(&mut r, "retired / no-light lens", LENS, true).bytes == base.bytes);
    assert_eq!(r.set_ui_lights(&[]), Ok(false));
    assert!(!r.needs_frame(false));
    finish_hardware_fixture(&r, &errors);
}

#[test]
#[ignore = "explicit bounded headless readback on hardware Vulkan"]
fn status_capsule_resolves_composer_top_roll() {
    use Control::*;

    const WIDTH: u32 = 1714;
    const HEIGHT: u32 = 1382;
    const TOP: u32 = 1256;
    const X: u32 = 852;
    const COLS: u32 = 4;
    const EDGE: f64 = 0.004;
    const STRENGTH: f64 = 0.4;
    const ROUGH: f64 = 0.1;
    const START: f64 = 838.0;
    const END: f64 = 870.0;
    const Y: f64 = 1159.25;
    const CLIP: f64 = 1160.0;
    const RADIUS: f64 = 2.65 / 2.0;
    const POWER: [f64; 2] = [2.56, 1.28];
    let viewport = [WIDTH as f32, HEIGHT as f32];
    let (adapter, mut r, errors) = lens_hardware_fixture(FORMAT);
    eprintln!("status roll Vulkan adapter: {}", adapter.get_info().name);
    r.resize(WIDTH, HEIGHT).unwrap();
    r.set_glass_surface(GlassSurface {
        x: 440.0, y: TOP as f32, width: 1250.0, height: 102.0, corner_radius: 51.0,
        viewport_width: viewport[0], viewport_height: viewport[1],
    }).unwrap();
    for (control, value) in [(Glass, 1.0), (Opacity, 0.0), (BackgroundBlur, 0.0),
        (EdgeWidth, EDGE as f32), (ReflectionStrength, STRENGTH as f32),
        (ReflectionRoughness, ROUGH as f32), (AntiAlias, 0.0), (Sharpen, 0.0), (Exposure, 0.0)] {
        edit(&mut r, control, value);
    }
    assert!(r.update_media_background(1, 1, 1, 1, &[0, 0, 0, 255]).unwrap());
    // Measured open-state scale: ~97 px to the axis, a 2.65 px rail, and
    // the thin specular return in the y=1258 pixel. Clip the lower edge;
    // the two rounded caps and the authored power gradient remain finite.
    let rail = UiLight::graded_segment(9100, [START as f32, Y as f32], [END as f32, Y as f32],
        viewport, [1.0, 0.0, 0.0], 2.0 * RADIUS as f32, POWER.map(|v| v as f32)).unwrap()
        .clipped_to([0.0, 0.0, viewport[0], CLIP as f32]).unwrap();

    let target = super::super::frame_texture(&r.device, "status roll", (WIDTH, HEIGHT), FORMAT,
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC);
    let view = target.create_view(&Default::default());
    const ROWS: u32 = 7; // One wholly exterior row followed by the six roll rows.
    let read = |r: &Renderer, texture: &wgpu::Texture, bpp: usize| {
        let stride = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        readback(r, (stride * ROWS) as usize, |encoder, dst| {
            encoder.copy_texture_to_buffer(wgpu::TexelCopyTextureInfo {
                texture, mip_level: 0, origin: wgpu::Origin3d { x: X, y: TOP - 1, z: 0 },
                aspect: wgpu::TextureAspect::All,
            }, wgpu::TexelCopyBufferInfo {
                buffer: dst, layout: wgpu::TexelCopyBufferLayout {
                    offset: 0, bytes_per_row: Some(stride), rows_per_image: Some(ROWS),
                },
            }, wgpu::Extent3d { width: COLS, height: ROWS, depth_or_array_layers: 1 });
        }).chunks_exact(stride as usize).flat_map(|row| row[..COLS as usize * bpp].chunks_exact(bpp)
            .map(|p| p.to_vec())).collect::<Vec<_>>()
    };
    let mut sum = 0.0;
    for lights in [&[][..], &[rail][..]] {
        let on = !lights.is_empty();
        assert_eq!(r.set_ui_lights(lights), Ok(on));
        if let Err(e) = r.render_into(false, &PanelDraw::default(), 1.0, false, &target, &view) {
            finish_hardware_fixture(&r, &errors);
            panic!("status roll: {e}");
        }
        let guide = read(&r, &r.frame.guide, 16);
        let reflected = read(&r, &r.frame.reflected, 8);
        let display = read(&r, &target, 4);
        for (i, ((g, reflection), rgb)) in guide.iter().zip(&reflected).zip(&display).enumerate() {
            let row = i as u32 / COLS;
            let bits = u16::from_le_bytes(reflection[..2].try_into().unwrap());
            let exponent = i32::from((bits >> 10) & 31);
            assert!(bits < 0x7c00, "invalid reflected red at ROI texel {i}");
            let mantissa = f32::from(bits & 1023) / 1024.0;
            let red = if exponent == 0 { mantissa * 2.0_f32.powi(-14) }
                else { (1.0 + mantissa) * 2.0_f32.powi(exponent - 15) };
            if row == 0 || !on {
                assert_eq!((red, rgb[0]), (0.0, 0), "off/exterior response at ROI texel {i}");
            }
            if row == 3 {
                assert_eq!(lane(g, 3), 3000.0);
                assert!(lane(g, 1) > 0.1, "expected the real upper roll normal");
            }
            // Black media, no coating or AA: displayed red is raw R encoded
            // once. Any direct-view core leakage into the receiver is extra red.
            let encoded = (255.0 * pion_ui::color::linear_to_srgb(red.clamp(0.0, 1.0))).round() as u8;
            assert!(close_code(rgb[0], encoded), "core leaked into ROI texel {i}");
            if on { sum += f64::from(red); }
        }
    }
    finish_hardware_fixture(&r, &errors);
    assert!(sum > 0.0, "missing specular return");

    // Independent area quadrature: the cross-section of the straight L4
    // roll is a superellipse. Integrate the actual source in solid angle
    // with a GGX BRDF (no affine source approximation or receiver shell cuts).
    let oracle = |n| {
        let midpoint = |i, count| (f64::from(i) + 0.5) / f64::from(count);
        let h = f64::from(HEIGHT);
        let depth = f64::from(ROWS - 1);
        let alpha2 = ROUGH.powi(4);
        // +y points out of this roll, so the top edge uses negative raster y.
        let roll = LampRoll { bottom: 0.0, width: h * EDGE, gap: h * (0.495 - 0.295) };
        let dx = (END - START + 2.0 * RADIUS) / 96.0;
        let mut sum = 0.0;
        for iy in 0..n {
            let inset = depth * midpoint(iy, n);
            let (ny, nz, dz) = roll.at(-inset);
            for j in 0..96 {
                let sx = START - RADIUS + (f64::from(j) + 0.5) * dx;
                let cap = sx - sx.clamp(START, END);
                let half = (RADIUS * RADIUS - cap * cap).sqrt();
                let bottom = (Y + half).min(CLIP);
                let top = Y - half;
                let t = ((sx - START) / (END - START)).clamp(0.0, 1.0);
                let power = POWER[0] + (POWER[1] - POWER[0]) * t * t * (3.0 - 2.0 * t);
                for k in 0..8 {
                    let dy = f64::from(TOP) + inset - (top + (bottom - top) * midpoint(k, 8));
                    for ix in 0..(2 * COLS) {
                        let tx = sx - (f64::from(X) + f64::from(COLS) * midpoint(ix, 2 * COLS));
                        sum += power * dx * (bottom - top) / 8.0 * lamp_ggx(tx, dy, dz, ny, nz, alpha2);
                    }
                }
            }
        }
        sum * STRENGTH * depth / (2.0 * f64::from(n))
    };
    let (coarse, reference) = (oracle(256), oracle(512));
    assert!((coarse - reference).abs() < 0.002 * reference, "oracle must converge");
    // Leave room for finite-source approximation and half-float storage.
    eprintln!("status roll integrated red: GPU {sum:.6}, directional GGX reference {reference:.6}");
    assert_lamp_relative(sum, reference, 0.15, "status capsule on composer top");
}
