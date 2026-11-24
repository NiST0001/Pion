// Included by lens_preview_gpu_tests.rs; use its production optics readback.

// Independent f64 reference: Cartesian scanlines intersect the outer SDF
// contour and a conservative inset (0.16 * edge). Spend dense ray samples
// only in the resulting band, evaluating the original signed ray and sharp
// bilinear scene independently at each sample. No polar slices, viewport
// root solve, projected filter or mip approximations from the shader.
fn fine_rear_pixel(g: RearGeometry, x: u32, y: u32, axis: usize, rows: u32, rays: u32,
    scene: &[[f64; 3]],
) -> [f64; 3] {
    let mut sum = [0.0; 3];
    let other = 1 - axis;
    let pixel = [f64::from(x), f64::from(y)];
    let extent = |t: f64, inset: f64| {
        let half = g.half.map(|v| v - inset);
        let r = (g.corner - inset).max(0.0);
        if t >= half[other] { return None; }
        let q = (t - (half[other] - r)).max(0.0);
        Some(g.scale[axis] * (half[axis] - r + ((r - q) * (r + q)).sqrt()))
    };
    for j in 0..rows {
        let mut sample = pixel;
        sample[other] += (f64::from(j) + 0.5) / f64::from(rows) - 0.5;
        let t = (sample[other] - g.center[other]).abs() / g.scale[other];
        let Some(outer) = extent(t, 0.0) else { continue; };
        let inner = extent(t, 0.16 * g.edge).unwrap_or(0.0);
        for (a, b) in [(-outer, -inner), (inner, outer)] {
            let lo = (g.center[axis] + a).max(pixel[axis] - 0.5);
            let hi = (g.center[axis] + b).min(pixel[axis] + 0.5);
            if lo >= hi { continue; }
            let step = (hi - lo) / f64::from(rays);
            for i in 0..rays {
                sample[axis] = lo + (f64::from(i) + 0.5) * step;
                rear_reference_ray(g, sample, step / f64::from(rows), scene, &mut sum);
            }
        }
    }
    sum
}

fn rear_reference_ray(g: RearGeometry, sample: [f64; 2], area: f64, scene: &[[f64; 3]], sum: &mut [f64; 3]) {
    let p = [sample[0] - g.center[0], sample[1] - g.center[1]];
    let q = g.q(p.map(f64::abs));
    let d = g.distance(q);
    if d > 0.0 || d < -g.edge { return; }
    let roll = 1.0 + d / g.edge;
    let lift = (1.0 - roll.powi(4)).max(0.0).powf(0.25);
    let length = q[0].hypot(q[1]);
    let radial = if q[0] > 0.0 && q[1] > 0.0 { q.map(|a| a / length) }
        else if q[0] > q[1] { [1.0, 0.0] } else { [0.0, 1.0] };
    let side = roll.powi(3);
    let normal = [radial[0] * side * p[0].signum() / g.scale[0],
        radial[1] * side * p[1].signum() / g.scale[1], lift.powi(3)];
    let len = normal[0].hypot(normal[1]).hypot(normal[2]);
    let nz = normal[2] / len;
    let down = 1.0 - 2.0 * nz * nz;
    let z = g.top - (1.0 - lift) * g.edge / H as f64;
    if down <= 0.0 || z <= 0.0 { return; }
    let hit = [sample[0] + 2.0 * nz * normal[0] / len * z * H as f64 / down,
        sample[1] + 2.0 * nz * normal[1] / len * z * H as f64 / down];
    if !(-0.5..W as f64 - 0.5).contains(&hit[0]) || !(-0.5..H as f64 - 0.5).contains(&hit[1]) { return; }
    let bx = hit[0].clamp(0.0, W as f64 - 1.0);
    let by = hit[1].clamp(0.0, H as f64 - 1.0);
    let (a, b) = (bx as u32, by as u32);
    let weight = (0.04 + 0.96 * (1.0 - nz).powi(5)) / 0.04 * area;
    for (dy, fy) in [(0, 1.0 - by.fract()), (1, by.fract())] {
        for (dx, fx) in [(0, 1.0 - bx.fract()), (1, bx.fract())] {
            let rgb = scene[idx((a + dx).min(W - 1), (b + dy).min(H - 1))];
            for c in 0..3 { sum[c] += weight * fx * fy * rgb[c]; }
        }
    }
}

fn check_signed_rear_coordinate(r: &Renderer) {
    // Exercise the production signed projector on prescribed rays, apart
    // from integration. The .5px depth is the known right-wall point; left
    // and up retain their signs. A front-going point is rejected outright.
    let source = crate::renderer::material_shader_sources().0 + r#"
@group(0) @binding(30) var<storage, read_write> rear_probe: array<vec4f>;
@compute @workgroup_size(4) fn probe_rear(@builtin(local_invocation_index) i: u32) {
    let normals = array<vec2f, 4>(vec2f(1,0), vec2f(-1,0), vec2f(0,-1), vec2f(1,0));
    let receivers = array<vec2f, 4>(vec2f(63,32), vec2f(12,32), vec2f(63,50), vec2f(62,32));
    let depth = select(0.5, 1.5, i == 3u);
    let receiver = receivers[i];
    let n = normals[i];
    let ctx = LensRearPixel(vec2f(0), receiver, vec2f(128,64), vec2f(0), vec2f(1), 4.48,
        0.225, 0u, 0.0, 0u, vec4u(0));
    let slice = LensRearSlice(receiver + depth*n, -n, n, 1.0);
    let p = lens_rear_point(ctx, slice, depth);
    var hit = vec2f(0);
    if (p.down > 0.0) { hit = lens_rear_hit(ctx, slice, p); }
    rear_probe[i] = vec4f(hit, p.down, select(0.0, 1.0, lens_rear_in_view(ctx, slice, p)));
}"#;
    let shader = r.device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("signed rear coordinate"), source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let kernel = r.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("signed rear coordinate"), layout: None, module: &shader,
        entry_point: Some("probe_rear"), compilation_options: Default::default(), cache: None,
    });
    let out = r.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("signed rear coordinate"), size: 64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC, mapped_at_creation: false,
    });
    let bindings = r.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("signed rear coordinate"), layout: &kernel.get_bind_group_layout(0),
        entries: &[wgpu::BindGroupEntry { binding: 30, resource: out.as_entire_binding() }],
    });
    let bytes = readback(r, 64, |encoder, dst| {
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&kernel);
            pass.set_bind_group(0, &bindings, &[]);
            pass.dispatch_workgroups(1, 1, 1);
        }
        encoder.copy_buffer_to_buffer(&out, 0, dst, 0, 64);
    });
    for (i, expected) in [[109.477, 32.0, 1.0], [-34.477, 32.0, 0.0], [63.0, 3.523, 1.0]].into_iter().enumerate() {
        let p = &bytes[16*i..16*(i+1)];
        close_rgb([lane(p, 0), lane(p, 1), lane(p, 3)], expected, 0.003, "signed Z=0 intersection");
    }
    assert!(lane(&bytes[48..], 2) < 0.0 && lane(&bytes[48..], 3) == 0.0);
}

fn rear_controls(r: &mut Renderer, width: f32) {
    r.set_ui_materials(Default::default()).unwrap();
    r.set_glass_panels(None, None).unwrap();
    r.set_ui_lights(&[]).unwrap();
    for (c, v) in [
        (Control::Glass, 1.0), (Control::GlassBrightness, 0.0), (Control::EdgeWidth, width),
        (Control::ReflectionStrength, 1.0), (Control::ReflectionRoughness, 0.0),
        (Control::BackgroundBlur, 0.0), (Control::Opacity, 0.0),
        (Control::AntiAlias, 0.0), (Control::Sharpen, 0.0), (Control::Exposure, 0.0),
    ] { edit(r, c, v); }
}

#[test]
#[ignore = "explicit headless readback on a hardware Vulkan GPU"]
fn finite_rear_plane_bevel_reflection() {
    let (_, mut r, errors) = lens_hardware_fixture(FORMAT);
    let probe = Probe::new(&r);
    check_signed_rear_coordinate(&r);
    rear_controls(&mut r, 0.07);
    let slab = GlassSurface {
        x: 0.0, y: 12.0, width: 64.0, height: 40.0, corner_radius: 0.0,
        viewport_width: W as f32, viewport_height: H as f32,
    };
    r.set_glass_surface(slab).unwrap();
    let hit = idx(63, 32);
    let miss = idx(0, 32);
    let forward = idx(62, 32);
    let flat = idx(40, 32);
    let outside = idx(70, 32);
    let zero_at = |frame: &Frame, i: usize, label: &str| {
        assert_eq!(frame.reflected[i][..3], [0.0; 3], "{label}: unexpected raw R at {i}");
    };
    let g = rear_geometry(&r, W, H)[0];
    let procedural = probe.draw(&mut r, "procedural finite rear integral");
    edit(&mut r, Control::Glass, 0.0);
    let backdrop = probe.draw(&mut r, "procedural reference plane");
    edit(&mut r, Control::Glass, 1.0);
    let raster = backdrop.hdr.iter().map(|rgb| [rgb[0] as f64, rgb[1] as f64, rgb[2] as f64]).collect::<Vec<_>>();
    let coarse = fine_rear_pixel(g, 63, 32, 0, 32, 4096, &raster);
    let expected = fine_rear_pixel(g, 63, 32, 0, 64, 8192, &raster);
    eprintln!("REAR_PROCEDURAL gpu={:?} coarse={coarse:?} fine={expected:?}", procedural.reflected[hit]);
    assert!((0..3).all(|c| (expected[c] - coarse[c]).abs() < 0.00005), "procedural reference convergence");
    assert!(expected.iter().any(|&v| v > 0.002), "procedural reference unexpectedly black");
    close_rgb(procedural.reflected[hit][..3].try_into().unwrap(), expected.map(|v| v as f32), 0.035, "procedural rear integral");

    // A signed ramp in the red/green channels and a constant blue plane.
    // Green reaches zero toward the right end, maintaining >3:1 red/green
    // contrast even when the integral includes rays near the silhouette.
    let pattern = |x: u32| [2*x as u8, 210_u8.saturating_sub(2*x as u8), 255, 255];
    assert!(r.update_media_background(1, 1, W, H, &media(|x, _| pattern(x))).unwrap());
    let plane = (0..W*H).map(|i| {
        let rgb = pattern(i % W);
        std::array::from_fn(|c| pion_ui::color::srgb_to_linear(rgb[c] as f32 / 255.0) as f64)
    }).collect::<Vec<_>>();
    let mirror = probe.draw(&mut r, "signed finite footprint over a ramp");
    let expected = fine_rear_pixel(g, 63, 32, 0, 32, 4096, &plane).map(|v| v as f32);
    let actual: [f32; 3] = mirror.reflected[hit][..3].try_into().unwrap();
    eprintln!("REAR_RAMP gpu={actual:?} fine={expected:?}");
    close_rgb(actual, expected, 0.025, "signed mirror integral");
    assert!(actual[2] > 0.35 && actual[0] > 3.0 * actual[1]);
    assert_eq!(mirror.hdr[hit][..3], mirror.reflected[hit][..3], "zero T gain should isolate R");
    assert_eq!(mirror.hdr[hit][3], 0.0, "bevel should be protected from display taps");
    assert!(mirror.guide[hit][0] > 0.82 && mirror.guide[miss][0] < -0.82);
    for (i, label) in [(miss, "finite scene miss"), (forward, "front-going footprint"), (flat, "flat"), (outside, "outside glass")] {
        zero_at(&mirror, i, label);
    }
    no_reflection_outside_rear_footprint(&r, &mirror, W, H, "ramp without lamps");

    edit(&mut r, Control::ReflectionStrength, 0.5);
    let half = probe.draw(&mut r, "half reflection strength");
    close_rgb(half.reflected[hit][..3].try_into().unwrap(), actual.map(|c| c * 0.5), 0.002, "linear reflection strength");
    edit(&mut r, Control::ReflectionStrength, 1.0);
    edit(&mut r, Control::ReflectionRoughness, 0.35);
    let rough = probe.draw(&mut r, "rough finite footprint");
    assert_ne!(rough.reflected[hit], mirror.reflected[hit]);
    for i in [miss, forward, flat] { zero_at(&rough, i, "rough miss"); }
    edit(&mut r, Control::GlassBrightness, 1.0);
    edit(&mut r, Control::BackgroundBlur, 0.6);
    let frost = probe.draw(&mut r, "frosted T with the same rough rear R");
    assert_eq!(rough.reflected, frost.reflected, "transmission settings changed R");
    edit(&mut r, Control::ReflectionStrength, 0.0);
    let t_only = probe.draw(&mut r, "frosted T with reflection off");
    no_reflection(&t_only, "strength disabled");
    check_additive_hdr(&frost, &t_only);
    edit(&mut r, Control::ReflectionStrength, 1.0);

    // Recapture an advanced media revision with a uniform green plane.
    assert!(r.update_media_background(1, 2, W, H, &media(|_, _| [0, 255, 0, 255])).unwrap());
    let new_rough = probe.draw(&mut r, "rough rear after media revision");
    close_rgb(new_rough.reflected[hit][..3].try_into().unwrap(), [0.0, actual[2], 0.0], 0.002, "revised rough plane");
    edit(&mut r, Control::ReflectionRoughness, 0.0);
    let new_mirror = probe.draw(&mut r, "mirror after media revision");
    close_rgb(new_mirror.reflected[hit][..3].try_into().unwrap(), [0.0, actual[2], 0.0], 0.002, "revised mirror plane");

    // The sidebar begins just outside the receiving pixel, and intercepts
    // the descending bundle near its origin. A sidebar past the scene plane
    // endpoint (offscreen) has no effect on the original result.
    let blocker = GlassSurface { x: 64.0, y: 22.0, width: 16.0, height: 20.0, ..slab };
    assert!(r.set_glass_panels(Some(blocker), None).unwrap());
    let blocked = probe.draw(&mut r, "descending rear bundle blocked by sidebar");
    assert_eq!(blocked.guide[hit], new_mirror.guide[hit]);
    assert_eq!(blocked.guide[idx(70, 32)][3], 3002.0);
    zero_at(&blocked, hit, "blocked rear bundle");
    assert!(r.set_glass_panels(Some(GlassSurface { x: 128.0, ..blocker }), None).unwrap());
    let past_end = probe.draw(&mut r, "sidebar beyond finite rear hit");
    assert_eq!(past_end.reflected[hit], new_mirror.reflected[hit]);
    assert!(r.set_glass_panels(None, None).unwrap());

    r.set_ui_materials(UiMaterialSnapshot {
        glass: Some(GlassSurface { x: 48.0, y: 16.0, width: 32.0, height: 32.0, corner_radius: 16.0, ..slab }),
        emission: None,
    }).unwrap();
    let nearer = probe.draw(&mut r, "nearer flat attachment over a reflecting bevel");
    assert_eq!(nearer.guide[hit][3], 3001.0);
    assert_eq!(nearer.guide[hit][..2], [0.0; 2]);
    zero_at(&nearer, hit, "hidden input bevel");
    r.set_ui_materials(Default::default()).unwrap();
    edit(&mut r, Control::Glass, 0.0);
    no_reflection(&probe.draw(&mut r, "glass off over bright media"), "glass disabled");
    finish_hardware_fixture(&r, &errors);
}

#[test]
#[ignore = "explicit headless readback on a hardware Vulkan GPU"]
fn thin_bevel_rear_footprint_continuity() {
    let (_, mut r, errors) = lens_hardware_fixture(FORMAT);
    let probe = Probe::new(&r);
    rear_controls(&mut r, 0.004); // minimum authored width; 0.256 raster px before the critical split
    let mut sequence = 0;
    for ellipse in [false, true] {
        // Independent high-frequency channels along X/Y plus an exact DC
        // control. Shift the phase of the stripes as well as the glass.
        let mut energy_range = [f64::INFINITY, 0.0_f64];
        for phase in [0.0_f32, 0.17, 0.43, 0.58, 0.91] {
            let surface = GlassSurface {
                x: 16.0 + phase, y: 10.0 + phase, width: 48.0, height: 32.0,
                corner_radius: 11.0, viewport_width: W as f32, viewport_height: H as f32,
            };
            if ellipse {
                r.set_glass_surface(GlassSurface { x: -200.0, ..surface }).unwrap();
                r.set_ui_materials(UiMaterialSnapshot { glass: Some(surface), emission: None }).unwrap();
            } else {
                r.set_glass_surface(surface).unwrap();
            }
            sequence += 1;
            let stripe = |x, y| [if (x + sequence as u32) % 2 == 0 { 255 } else { 0 },
                if (y + sequence as u32) % 2 == 0 { 255 } else { 0 }, 255, 255];
            assert!(r.update_media_background(1, sequence, W, H, &media(stripe)).unwrap());
            let scene = (0..W*H).map(|i| {
                let rgb = stripe(i % W, i / W);
                std::array::from_fn(|c| f64::from(rgb[c]) / 255.0)
            }).collect::<Vec<_>>();
            let frame = probe.draw(&mut r, "min-width thin bevel on Nyquist stripes");
            no_reflection_outside_rear_footprint(&r, &frame, W, H, "min-width bevel");
            assert_eq!(frame.reflected[idx(40, 26)][..3], [0.0; 3], "flat face leaked rear R");
            assert_eq!(frame.reflected[idx(90, 26)][..3], [0.0; 3], "exterior leaked rear R");
            let shapes = rear_geometry(&r, W, H);
            let g = *shapes.iter().find(|g| g.center[0] > 0.0).unwrap();
            // Rounded box: right straight side and transitions onto its arcs.
            // Affine ellipse: a nearly straight bottom arc, split across rows.
            let (xs, ys, axis) = if ellipse { (33..48, 40..44, 1) } else { (59..67, 17..36, 0) };
            let mut gpu = [0.0; 3];
            let mut fine = [0.0; 3];
            let mut dc_l1 = 0.0;
            let mut ref_l1 = [0.0; 3];
            let mut lines = [0.0_f64; 19];
            for y in ys.clone() {
                for x in xs.clone() {
                    let i = idx(x, y);
                    let expected = if rear_footprint_possible(i, W, &[g]) {
                        let coarse = fine_rear_pixel(g, x, y, axis, 32, 256, &scene);
                        let refined = fine_rear_pixel(g, x, y, axis, 64, 512, &scene);
                        for c in 0..3 { ref_l1[c] += (coarse[c] - refined[c]).abs(); }
                        refined
                    } else { [0.0; 3] };
                    let measured = frame.reflected[i].map(f64::from);
                    for c in 0..3 { gpu[c] += measured[c]; fine[c] += expected[c]; }
                    dc_l1 += (measured[2] - expected[2]).abs();
                    lines[if ellipse { (x - xs.start) as usize } else { (y - ys.start) as usize }] += measured[2];
                }
            }
            let line_count = if ellipse { xs.len() } else { ys.len() };
            let min_line = lines[..line_count].iter().copied().fold(f64::INFINITY, f64::min);
            eprintln!("REAR_FOOTPRINT ellipse={ellipse} phase={phase:.2} GPU={gpu:.6?} fine={fine:.6?} ref_l1={ref_l1:.6?} dc_l1={dc_l1:.6} min_line={min_line:.6}");
            assert!(ref_l1.into_iter().all(|v| v < 0.004 * fine[2]), "thin reference convergence");
            assert!(fine[2] > 0.25 && min_line > 0.012, "missing line of finite rear mass");
            assert!((gpu[2] / fine[2] - 1.0).abs() < 0.09 && dc_l1 / fine[2] < 0.15,
                "pixel support or total reflected energy drifted from the fine integral");
            assert!((gpu[axis] - fine[axis]).abs() < 0.09 * fine[2], "projected stripe energy disagrees with reference");
            assert!((0.35..0.65).contains(&(gpu[axis] / gpu[2])), "high-frequency lookup was not averaged");
            energy_range[0] = energy_range[0].min(gpu[2]);
            energy_range[1] = energy_range[1].max(gpu[2]);
        }
        eprintln!("REAR_FOOTPRINT ellipse={ellipse} phase_dc_range={energy_range:?}");
        assert!(energy_range[1] / energy_range[0] < 1.12, "subpixel phase changed total DC energy");
    }
    finish_hardware_fixture(&r, &errors);
}
