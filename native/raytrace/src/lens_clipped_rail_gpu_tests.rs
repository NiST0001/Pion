// Included by lens_tail_profile_gpu_tests.rs; use its hardware readback fixture.

// Independent oracle: integrate rays about the GGX peak, with radial mass
// exact and midpoint quadrature only in azimuth. No shader chord math here.
fn rail_annulus_oracle(q: [f32; 4], bounds: [f32; 4], n: usize) -> f64 {
    let [x, y, width, a] = q.map(f64::from);
    let b = bounds.map(f64::from);
    let r = f64::from(0.16_f32);
    let mut sum = 0.0;
    for i in 0..n {
        let (s, c) = (std::f64::consts::TAU * (i as f64 + 0.5) / n as f64).sin_cos();
        let mut lo = 0.0_f64;
        let mut hi = f64::INFINITY;
        for (p, v, l, h) in [(x, c, b[0], b[2]), (y, s, b[1], b[3])] {
            let t = (l - p) / v;
            let u = (h - p) / v;
            lo = lo.max(t.min(u));
            hi = hi.min(t.max(u));
        }
        if hi <= lo { continue; }
        let along = -x * c - y * s;
        let across = x * s - y * c;
        let outer = (r + width * 0.5).powi(2) - across * across;
        if outer <= 0.0 { continue; }
        let outer = outer.sqrt();
        lo = lo.max(along - outer);
        hi = hi.min(along + outer);
        let interval = |l: f64, h: f64| {
            if h <= l { return 0.0; }
            a * a * (h - l) * (h + l) / ((a * a + l * l) * (a * a + h * h))
        };
        let hole = (r - width * 0.5).powi(2) - across * across;
        if hole > 0.0 {
            let cut = hole.sqrt();
            sum += interval(lo, hi.min(along - cut)) + interval(lo.max(along + cut), hi);
        } else {
            sum += interval(lo, hi);
        }
    }
    sum / n as f64
}

#[test]
#[ignore = "explicit headless readback on a hardware Vulkan GPU"]
fn clipped_rail_annulus_flux_and_contact() {
    let (_, r, errors) = lens_hardware_fixture(FORMAT);
    let mut inputs = Vec::<[f32; 4]>::new();
    for width in [0.0006, 0.025] {
        for a in [0.00004, 0.006, 0.4] {
            for (spot, crop) in [
                ([0.16, 0.0], [-1.0, -1.0, 1.0, 1.0]), // uncut
                ([0.16, -0.00006], [-1.0, 0.0, 1.0, 1.0]), // just across clip
                ([0.028, 0.158], [-1.0, 0.1598, 1.0, 1.0]), // thin cap
                ([0.020, -0.04], [-0.145, 0.05, 0.1, 1.0]), // box corner, over the hole
                ([-0.16, -0.00006], [-1.0, -1.0, -0.1598, 1.0]), // negative crop plane
                ([0.16, 0.0], [-0.023, -0.025, 0.023, 0.025]), // completely hidden in hole
            ] {
                inputs.extend([[spot[0], spot[1], width, a], crop]);
            }
        }
    }
    // The radial projection is removed. Clamping it to y=0 would put it
    // inside the hole. The true point is the inner-circle/clip intersection.
    inputs.extend([[0.05, -0.08, 0.02, 0.03], [-1.0, 0.0, 1.0, 1.0]]);
    let groups = (inputs.len() / 2) as u32;
    let raw = rail_ggx_readback(&r, &inputs, [groups, 1], groups as usize * 16, r#"
@group(0) @binding(24) var<storage, read> cases: array<vec4f>;
@group(0) @binding(25) var<storage, read_write> result: array<vec4f>;
@compute @workgroup_size(1) fn rail_probe(@builtin(global_invocation_id) id: vec3u) {
    let q = cases[id.x*2u];
    let r = 0.16;
    let outer = r+0.5*q.z;
    let clip = cases[id.x*2u+1u];
    let bounds = vec4f(max(clip.xy,vec2f(-outer)),min(clip.zw,vec2f(outer)));
    let light = UiLight(vec4f(0.0),vec4f(1.0,r,q.z,1.0),vec4f(1.0),bounds);
    let shape = lens_regular_area(light,q.xy);
    var flux = 0.0;
    var contact = vec3f(0.0);
    if (any(shape.clip < vec4f(1.0e30))) {
        contact = lens_clip_contact(shape,bounds);
        flux = lens_clipped_ggx(light,shape,bounds,q.w,contact);
    } else {
        flux = lens_ggx_ring(shape.r,r,q.z,q.w);
    }
    result[id.x] = vec4f(flux,contact);
}
"#);
    let rows: &[[f32; 4]] = bytemuck::cast_slice(&raw);
    for (i, (out, case)) in rows.iter().zip(inputs.chunks_exact(2)).enumerate() {
        let expected = rail_annulus_oracle(case[0], case[1], 262_144);
        let actual = f64::from(out[0]);
        if expected == 0.0 {
            assert_eq!(actual, 0.0, "hidden annulus case {i}");
        } else {
            assert!(actual > 0.0 && (actual - expected).abs() <= expected * 0.025 + 2.0e-8,
                "case {i} {case:?}: GPU {actual:.9e}, independent {expected:.9e}");
        }
    }
    let [_, x, y, d2] = *rows.last().unwrap();
    assert!((x - 0.15).abs() < 1.0e-6 && y == 0.0 && (d2 - 0.0164).abs() < 1.0e-6,
        "retained ring contact: {x}, {y}, {d2}");
    finish_hardware_fixture(&r, &errors);
}

fn rail_ggx_readback(
    r: &Renderer, inputs: &[[f32; 4]], groups: [u32; 2], size: usize, probe: &str,
) -> Vec<u8> {
    use wgpu::util::DeviceExt;
    let storage = wgpu::BufferUsages::STORAGE;
    let queries = r.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("rail GGX cases"), contents: bytemuck::cast_slice(inputs), usage: storage,
    });
    let output = r.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("rail GGX results"), size: size as u64, usage: storage | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let mut source = super::super::lens::source();
    source.push_str(probe);
    let module = r.device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("active lens plus rail probe"), source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let pipeline = r.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("rail GGX numeric readback"), layout: None, module: &module,
        entry_point: Some("rail_probe"), compilation_options: Default::default(), cache: None,
    });
    let group = r.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("rail GGX numeric inputs"), layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry { binding: 24, resource: queries.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 25, resource: output.as_entire_binding() },
        ],
    });
    readback(r, size, |encoder, dst| {
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups(groups[0], groups[1], 1);
        }
        encoder.copy_buffer_to_buffer(&output, 0, dst, 0, size as u64);
    })
}

#[test]
#[ignore = "explicit headless readback on a hardware Vulkan GPU"]
fn packed_capsule_direction_bits() {
    const MISS: u32 = u32::MAX;
    const LANES: usize = 8;
    const MODES: [&str; 3] = ["resident", "small span", "mask miss"];
    const UNCUT: [f32; 4] = [-1.0, -1.0, 1.0, 1.0];
    // Edge.xy, radius, profile; crop; expected number of packed cuts.
    let cases = [
        ("horizontal signed-zero tie", [0.26, 0.0, 0.019, 0.0], UNCUT, MISS),
        ("horizontal cropped", [0.26, 0.0, 0.019, 0.0], [-0.012, -1.0, 0.251, 1.0], 2),
        ("vertical signed-zero tie", [0.0, 0.23, 0.021, 0.0], UNCUT, MISS),
        ("vertical cropped", [0.0, 0.23, 0.021, 0.0], [-0.017, 0.008, 0.017, 0.242], 1),
        ("NE clipped", [0.31, 0.24, 0.02, 0.0], [0.004, 0.002, 0.21, 0.164], 3),
        ("NW clipped", [-0.32, 0.16, 0.031, 0.0], [-0.275, 0.002, -0.011, 0.17], 4),
        ("SE clipped fade", [0.19, -0.23, 0.027, 1.0], [0.015, -0.208, 0.20, -0.029], 2),
        ("SW clipped fade", [-0.26, -0.27, 0.025, 1.0], [-0.22, -0.19, -0.014, -0.003], 2),
        ("near-axis clipped tip", [1.0e-8, -0.23, 0.028, 0.0], [0.0278, -0.235, 0.03, -0.224], 2),
        ("coincident ends", [0.0, 0.0, 0.027, 0.0], [-0.023, -0.023, 0.023, 0.009], MISS),
    ];
    let inputs: Vec<_> = cases.iter().flat_map(|&(_, g, b, _)| [g, b]).collect();
    let count = cases.len() * LANES * MODES.len();
    let (adapter, r, errors) = lens_hardware_fixture(FORMAT);
    eprintln!("Packed capsule parity on {}", adapter.get_info().name);
    let raw = rail_ggx_readback(&r, &inputs, [cases.len() as u32, MODES.len() as u32], count * 8, r#"
@group(0) @binding(24) var<storage, read> cases: array<vec4f>;
@group(0) @binding(25) var<storage, read_write> result: array<vec2u>;
@compute @workgroup_size(8) fn rail_probe(@builtin(workgroup_id) group: vec3u,
                                         @builtin(local_invocation_index) lane: u32) {
    let g = cases[2u*group.x];
    let edge = g.xy;
    let r = g.z;
    let crop = cases[2u*group.x+1u];
    let b = vec4f(max(crop.xy,min(vec2f(0.0),edge)-r),min(crop.zw,max(vec2f(0.0),edge)+r));
    let index = LENS_LAMP_MASK_CAPACITY-1u;
    if (lane == 0u) { lens_lamp_sources[index] = lens_ellipse_source(edge,r,b); }
    workgroupBarrier();

    // Exercise the production residency predicate with the same ordered
    // queries: resident, mask disabled (small span), and enabled but absent.
    lens_lamp_masked = group.y != 1u;
    lens_lamp_bits = vec4u(0u,0u,0u,select(0x80000000u,0u,group.y == 2u));
    let slot = select(LENS_SOURCE_MISS,index,lens_lamp_resident(index));
    var cuts = LENS_SOURCE_MISS;
    if (slot != LENS_SOURCE_MISS) { cuts = lens_lamp_sources[slot].count; }

    let light = UiLight(vec4f(0.0,0.0,edge),vec4f(2.0,g.w,2.0*r,1.0),vec4f(1.0),b);
    let p = vec2f(b.x+(b.z-b.x)/3.0,b.y+(b.w-b.y)/2.0);
    let spot = array<vec2f,8>(p,vec2f(0.0),edge,p+vec2f(0.12,0.038),p-vec2f(0.07,0.046),
        vec2f(p.x,b.y),vec2f(p.x,b.w),vec2f(b.z+0.01,b.y+0.00002))[lane];
    let axis = array<vec2f,4>(vec2f(1.0,0.0),vec2f(0.0,1.0),vec2f(0.6,0.8),vec2f(-0.8,0.6))[lane%4u];
    let stretch = array<f32,4>(1.0,0.17,0.62,0.023)[lane%4u];
    let a = select(0.000021,0.037,lane%2u == 0u);
    let shape = lens_regular_area(light,spot);
    let mass = lens_ellipse_ggx(light,shape,b,a,lens_clip_contact(shape,b),axis,stretch,slot);
    result[8u*(3u*group.x+group.y)+lane] = vec2u(bitcast<u32>(mass),cuts);
}
"#);
    finish_hardware_fixture(&r, &errors);
    let rows: &[[[[u32; 2]; LANES]; MODES.len()]] = bytemuck::cast_slice(&raw);
    assert_eq!(rows.len(), cases.len());
    for (&(label, _, _, expected), modes) in cases.iter().zip(rows) {
        let reference = &modes[1];
        assert!(reference.iter().any(|row| f32::from_bits(row[0]) > 0.0), "{label}: zero reflection");
        for (mode, (name, rows)) in MODES.iter().zip(modes).enumerate() {
            let expected_cuts = if mode == 0 { expected } else { MISS };
            for (lane, (&[bits, cuts], &[plain, _])) in rows.iter().zip(reference).enumerate() {
                let value = f32::from_bits(bits);
                assert!((0.0..=1.0).contains(&value), "{label}, {name}, lane {lane}: mass {value}");
                assert_eq!(cuts, expected_cuts, "{label}, {name}, lane {lane}: packed cut count");
                assert_eq!(bits, plain, "{label}, {name}, lane {lane}: {bits:08x} vs fallback {plain:08x}");
            }
        }
        eprintln!("{label}: {LANES} ordered queries, resident cut count {expected:#x}");
    }
}

#[test]
#[ignore = "explicit headless readback on a hardware Vulkan GPU"]
fn clipped_rail_footer_mirror_and_rough() {
    let (_, mut r, errors) = lens_hardware_fixture(FORMAT);
    let probe = Probe::new(&r);
    let viewport = [W as f32, H as f32];
    r.set_glass_surface(GlassSurface {
        x: 12.0, y: 3.0, width: 104.0, height: 58.0,
        viewport_width: viewport[0], viewport_height: viewport[1], corner_radius: 0.0,
    }).unwrap();
    assert!(r.update_media_background(1, 1, W, H, &media(|_, _| [0, 0, 0, 255])).unwrap());
    for (control, value) in [
        (Control::Glass, 1.0), (Control::Opacity, 0.0), (Control::BackgroundBlur, 0.0),
        (Control::ReflectionStrength, 0.4), (Control::ReflectionRoughness, 0.0),
        (Control::AntiAlias, 0.0), (Control::Sharpen, 0.0), (Control::Exposure, 0.0),
    ] { edit(&mut r, control, value); }

    // A scrolled 32-entry logical rail, including negative positions. The
    // last inter-mark link and the last mark straddle opposite boundaries.
    // The fixed footer anchor is independent of scroll.
    let clip = [0.0, 22.0, 116.0, 39.75];
    let lamp = |id, center, color, shape| UiLight { id, center, viewport, color, power: 0.7, shape };
    let mark_y = |i: u64| 37.5 - (31 - i) as f32 * 28.0;
    let marks: Vec<_> = (0..32).map(|i| lamp(100+i, [40.5, mark_y(i)], [1.0, 0.0, 0.0],
        UiLightShape::Ring { radius: 7.0, stroke: 2.5 })).collect();
    let last = marks[31];
    let links: Vec<_> = (0..31).map(|i| lamp(200+i, [40.5, mark_y(i)+9.0], [0.0, 1.0, 0.0],
        UiLightShape::Segment { end: [40.5, mark_y(i+1)-9.0], stroke: 2.0 })).collect();
    let tail = lamp(250, [63.5, 17.5], [0.0, 0.0, 1.0],
        UiLightShape::FadedSegment { end: [63.5, 54.5], stroke: 2.0 });
    let anchor = lamp(400, [40.5, 54.5], [1.0, 0.0, 0.0],
        UiLightShape::Ring { radius: 4.0, stroke: 1.4 });
    for mark in &marks[..31] { assert!(mark.clipped_to(clip).is_none()); }
    let visible: Vec<_> = marks.iter().chain(&links).chain([&tail])
        .filter_map(|lamp| lamp.clipped_to(clip)).chain([anchor]).collect();
    assert_eq!(visible.iter().map(|l| l.id).collect::<Vec<_>>(), [131, 230, 250, 400]);
    let sample = |f: &Frame, x, y, channel| f.reflected[idx(x, y)][channel];
    let draw = |r: &mut Renderer, lamps: &[UiLight], label| {
        r.set_ui_lights(lamps).unwrap();
        probe.draw(r, label)
    };
    let full = [last, links[30], tail, anchor];
    let base = draw(&mut r, &full, "uncut rail mirror");
    let cut = draw(&mut r, &visible, "cropped rail mirror");
    for (x, y, ch) in [(40, 44, 0), (40, 19, 1), (63, 44, 2)] {
        assert!(sample(&base, x, y, ch) > 0.02, "uncut tap {x},{y}");
        assert_eq!(sample(&cut, x, y, ch), 0.0, "mirror crop tap {x},{y}");
    }
    for (x, y, ch) in [(40, 30, 0), (40, 24, 1), (63, 35, 2), (40, 54-4, 0)] {
        assert!(sample(&cut, x, y, ch) > 0.02, "retained tap {x},{y}");
        assert_eq!(sample(&cut, x, y, ch), sample(&base, x, y, ch), "retained tap {x},{y}");
    }
    assert!(sample(&cut, 63, 37, 2) < sample(&cut, 63, 25, 2) * 0.9, "tail fade was reset");

    edit(&mut r, Control::ReflectionRoughness, 0.32);
    let base = draw(&mut r, &full, "uncut rail GGX");
    let cut = draw(&mut r, &visible, "cropped rail GGX");
    let red_cut = sample(&cut, 40, 44, 0);
    let red_anchor = sample(&draw(&mut r, &[anchor], "fixed anchor GGX"), 40, 44, 0);
    assert!(red_cut > red_anchor && red_cut-red_anchor < 0.35 * (sample(&base, 40, 44, 0)-red_anchor));
    for (x, y, ch) in [(40, 19, 1), (63, 44, 2)] {
        let value = sample(&cut, x, y, ch);
        assert!(value > 0.0 && value < 0.55 * sample(&base, x, y, ch),
            "rough clip leaves only its finite tail at {x},{y}: {value}, uncut {}", sample(&base, x, y, ch));
    }
    assert!(sample(&cut, 40, 24, 1) > 0.02 && sample(&cut, 63, 33, 2) > 0.02);
    r.set_ui_lights(&visible).unwrap();
    let target = crate::appearance::UI_TARGETS.iter().position(|(id, _)| *id == tail.id).unwrap();
    edit(&mut r, Control::Target, target as f32);
    edit(&mut r, Control::UiBrightness, 0.0);
    let muted = probe.draw(&mut r, "live override of clipped faded link");
    assert_eq!(sample(&muted, 63, 33, 2), 0.0);
    assert_eq!(sample(&muted, 40, 24, 1), sample(&cut, 40, 24, 1));
    edit(&mut r, Control::Target, 0.0);

    // Isolate the lower glass crest. The crop removes the arc closest to
    // the outward-facing roll but retains the far arc.
    edit(&mut r, Control::EdgeWidth, 0.05);
    let crest_lamp = UiLight { center: [40.5, 57.0], ..last };
    let crest_cut = crest_lamp.clipped_to([0.0, 0.0, 116.0, 55.0]).unwrap();
    let crest_full = draw(&mut r, &[crest_lamp], "uncut ring at crest");
    let crest_crop = draw(&mut r, &[crest_cut], "far ring arc at crest");
    let crest = idx(40, 60);
    assert_eq!(crest_full.guide[crest], crest_crop.guide[crest]);
    assert!(crest_full.guide[crest][1].abs() > 0.2);
    let before = crest_full.reflected[crest][0];
    let after = crest_crop.reflected[crest][0];
    // Directional quadrature over the annular area and over the straight
    // receiver strip. The crop intersects the far arc, and the n·l horizon
    // separately rejects some directions. Neither is a brightness cutoff.
    let UiLightShape::Ring { radius, stroke } = crest_lamp.shape else { unreachable!() };
    let roll = LampRoll { bottom: 61.0, width: 0.05 * f64::from(H), gap: 0.20 * f64::from(H) };
    let inner = f64::from(radius - stroke * 0.5);
    let outer = f64::from(radius + stroke * 0.5);
    let annulus = |row, max_y| roll.pixel(row, |y, ny, nz, dz| {
        const ANGLES: u32 = 1024;
        const RADII: u32 = 16;
        let dt = std::f64::consts::TAU / f64::from(ANGLES);
        let dr = (outer - inner) / f64::from(RADII);
        (0..ANGLES).map(|i| {
            let (s, c) = ((f64::from(i) + 0.5) * dt).sin_cos();
            (0..RADII).map(|j| {
                let rad = inner + (f64::from(j) + 0.5) * dr;
                let sy = f64::from(crest_lamp.center[1]) + rad * s;
                if sy > max_y { return 0.0; }
                lamp_ggx(rad * c, sy - y, dz, ny, nz, 0.32_f64.powi(4)) * rad * dr * dt
            }).sum::<f64>()
        }).sum::<f64>() * f64::from(crest_lamp.power) * 0.4
    });
    let full_ref = annulus(60, f64::INFINITY);
    let cut_ref = annulus(60, 55.0);
    let retained = f64::from(after / before);
    eprintln!("RAIL crest full={before:.8}/{full_ref:.8} crop={after:.8}/{cut_ref:.8} fraction={retained:.6}/{:.6}", cut_ref/full_ref);
    assert!(after > 0.0 && after < before, "crop must leave a partial crest");
    // Grazing absolute energy is sensitive to receiver quadrature; the
    // matched ratio isolates finite visibility with much less common bias.
    assert_lamp_relative(f64::from(before), full_ref, 0.50, "uncut crest");
    assert_lamp_relative(retained, cut_ref/full_ref, 0.30, "crest retained fraction");
    assert_lamp_relative(f64::from(sample(&crest_crop, 40, 50, 0)), annulus(50, 55.0), 0.20, "cropped flat receiver");
    finish_hardware_fixture(&r, &errors);
}
