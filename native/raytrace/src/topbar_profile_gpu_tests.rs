// Included by lens_lamp_bevel_gpu_tests.rs. Only read the measured strip back.
const TAB_ROI_X: u32 = 113;
const TAB_ROI_Y: u32 = 48;
const TAB_ROI_W: u32 = 122;
const TAB_ROI_H: u32 = 48;

type TabSample = ([f32; 3], [f32; 3], [f32; 4], [u8; 4]);

fn tab_roi(r: &mut Renderer, target: &wgpu::Texture, view: &wgpu::TextureView) -> Vec<TabSample> {
    if let Err(error) = r.render_into(false, &PanelDraw::default(), 1.0, false, target, view) {
        if r.finish().is_err() { unknown(&error); }
        panic!("tab ROI: {error}");
    }
    let stride = 2048;
    let plane = stride * TAB_ROI_H;
    let raw = readback(r, (4 * plane) as usize, |encoder, dst| {
        for (i, texture) in [&r.frame.hdr, &r.frame.reflected, &r.frame.guide, target].into_iter().enumerate() {
            encoder.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo { texture, mip_level: 0,
                    origin: wgpu::Origin3d { x: TAB_ROI_X, y: TAB_ROI_Y, z: 0 }, aspect: wgpu::TextureAspect::All },
                wgpu::TexelCopyBufferInfo { buffer: dst, layout: wgpu::TexelCopyBufferLayout {
                    offset: i as u64 * u64::from(plane), bytes_per_row: Some(stride), rows_per_image: Some(TAB_ROI_H),
                } }, wgpu::Extent3d { width: TAB_ROI_W, height: TAB_ROI_H, depth_or_array_layers: 1 },
            );
        }
    });
    let half = |i: usize| {
        let v = u16::from_le_bytes(raw[i..i + 2].try_into().unwrap());
        let e = i32::from((v >> 10) & 31);
        let f = f32::from(v & 1023) / 1024.0;
        assert!(v & 0x8000 == 0 && e < 31);
        if e == 0 { f * 2.0_f32.powi(-14) } else { (1.0 + f) * 2.0_f32.powi(e - 15) }
    };
    (0..TAB_ROI_H).flat_map(|y| (0..TAB_ROI_W).map(move |x| (x, y))).map(|(x, y)| {
        let base = (y * stride) as usize;
        let p = plane as usize;
        let x = x as usize;
        let hdr = std::array::from_fn(|c| half(base + 8 * x + 2 * c));
        let refl = std::array::from_fn(|c| half(base + p + 8 * x + 2 * c));
        let g = base + 2 * p + 16 * x;
        let guide = std::array::from_fn(|c| lane(&raw[g..g + 16], c));
        let d = base + 3 * p + 4 * x;
        (hdr, refl, guide, raw[d..d + 4].try_into().unwrap())
    }).collect()
}

// Measure 4-connected return on 3003 in linear, unit-power R. Skip the
// seam-straddling column: a center guide there does not identify every donor.
const ROLL_SUPPORT: f32 = 0.016;
fn detached_tab_roll(on: &[TabSample], core_support: &[bool], power: f32, seam: f32) -> (usize, f32) {
    let w = TAB_ROI_W as usize;
    let receiver = |i: usize| TAB_ROI_X + (i % w) as u32 >= seam.ceil() as u32 && on[i].2[3] == 3003.0;
    let supported = |i: usize| receiver(i) && on[i].1[2] / power >= ROLL_SUPPORT;
    let mut reached: Vec<_> = core_support.iter().enumerate().map(|(i, &covered)| covered && receiver(i)).collect();
    let mut queue: Vec<_> = (0..on.len()).filter(|&i| reached[i]).collect();
    while let Some(i) = queue.pop() {
        for j in [(i % w > 0).then(|| i - 1), (i % w < w - 1).then(|| i + 1),
            i.checked_sub(w), (i + w < on.len()).then(|| i + w)].into_iter().flatten() {
            if !reached[j] && supported(j) {
                reached[j] = true;
                queue.push(j);
            }
        }
    }
    reached.into_iter().enumerate().filter(|&(i, reached)| !reached && supported(i))
        .fold((0, 0.0_f32), |(count, peak), (i, _)| (count + 1, peak.max(on[i].1[2] / power)))
}

#[test]
#[ignore = "scoped hardware Vulkan native readback"]
fn measured_topbar_lamp_profile() {
    const WIDTH: u32 = 1714;
    const HEIGHT: u32 = 1382;
    let (adapter, mut r, errors) = lens_hardware_fixture(FORMAT);
    eprintln!("TOPBAR adapter={:?}", adapter.get_info());
    r.resize(WIDTH, HEIGHT).unwrap();
    r.set_composer_visible(false);
    let viewport = [WIDTH as f32, HEIGHT as f32];
    let seam = 117.0 + 1.0 / 3.0;
    let surface = |x, width, height| GlassSurface {
        x, y: 0.0, width, height, viewport_width: viewport[0], viewport_height: viewport[1], corner_radius: 0.0,
    };
    for (c, v) in [(Control::Glass, 1.0), (Control::GlassBrightness, 1.0),
        (Control::BackgroundBlur, 0.0), (Control::Opacity, 0.0),
        (Control::AntiAlias, 0.0), (Control::Sharpen, 0.0), (Control::Exposure, 0.0)] {
        edit(&mut r, c, v);
    }
    let target = r.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("measured topbar ROI"),
        size: wgpu::Extent3d { width: WIDTH, height: HEIGHT, depth_or_array_layers: 1 },
        mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2,
        format: FORMAT, view_formats: &[],
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
    });
    let view = target.create_view(&Default::default());
    assert!(r.update_media_background(1, 1, 1, 1, &[0, 0, 0, 255]).unwrap());
    let idx = |x, y| ((y - TAB_ROI_Y) * TAB_ROI_W + x - TAB_ROI_X) as usize;
    let mut zero_phase: Option<Vec<f32>> = None;
    for (edge, roughness, phase, bar_override) in [
        (0.004, 0.10, 0.0, None), (0.004, 0.10, 0.37, None), (0.004, 0.10, 0.73, None),
        (0.005, 0.10, 0.0, None), (0.005, 0.10, 0.37, None), (0.005, 0.10, 0.73, None),
        (0.005, 0.08, 0.0, None), (0.005, 0.08, 0.37, None),
        (0.004, 0.00, 0.0, None), (0.004, 0.00, 0.37, None), (0.004, 0.00, 0.73, None),
        (0.054, 0.10, 0.0, None), (0.054, 0.10, 0.37, None), (0.054, 0.10, 0.73, None),
        (0.054, 0.05, 0.0, None), (0.054, 0.05, 0.37, None), (0.054, 0.05, 0.73, None),
        (0.054, 0.00, 0.0, None), (0.054, 0.00, 1.0, None),
        (0.004, 0.10, 0.0, Some(0.35)), (0.004, 0.10, 0.37, Some(0.35)),
        (0.004, 0.10, 0.73, Some(0.35)),
    ] {
        edit(&mut r, Control::EdgeWidth, edge);
        edit(&mut r, Control::ReflectionRoughness, roughness);
        let bottom = 91.0 + phase;
        // Translate the whole bar for the mirror comparison; resizing it
        // would also change the maximum roll radius.
        let top = if roughness == 0.0 { phase } else { 0.0 };
        let bar = GlassSurface { y: top, ..surface(seam, viewport[0] - seam, bottom - top) };
        r.set_glass_panels(Some(surface(0.0, seam, HEIGHT as f32)), Some(bar)).unwrap();
        if let Some(value) = bar_override {
            let bar = crate::appearance::UI_TARGETS.iter().position(|&(key, _)| key == 3003).unwrap();
            edit(&mut r, Control::Target, bar as f32);
            edit(&mut r, Control::ReflectionRoughness, value);
            edit(&mut r, Control::Target, 0.0);
        }
        let x_phase = if roughness == 0.0 { 0.0 } else { phase };
        let tab = UiLight::topbar_tab(seam + 54.0 + x_phase, [top, bottom], viewport, 88.0).unwrap();
        check_authored_tab(tab);
        r.set_ui_lights(&[]).unwrap();
        edit(&mut r, Control::ReflectionStrength, 1.0);
        let off = tab_roi(&mut r, &target, &view);
        // Compare the former authored power at the same geometry, before resolve.
        const PRIOR_POWER: f32 = 13.50;
        let prior = if phase == 0.0 && roughness == 0.1 && edge == 0.005 {
            r.set_ui_lights(&[UiLight { power: PRIOR_POWER, ..tab }]).unwrap();
            Some(tab_roi(&mut r, &target, &view))
        } else { None };
        r.set_ui_lights(&[tab]).unwrap();
        let on = tab_roi(&mut r, &target, &view);
        edit(&mut r, Control::ReflectionStrength, 0.0);
        // Keep the direct core below the media resolve's linear [0,1] clamp.
        const CORE_EV: f32 = -2.0;
        edit(&mut r, Control::Exposure, CORE_EV);
        let core = tab_roi(&mut r, &target, &view);
        edit(&mut r, Control::Exposure, 0.0);
        let same_exposure_core = tab_roi(&mut r, &target, &view);
        let [tl, _, br, _] = tab.trapezoid_corners().unwrap();
        let black = [0, 0, 0, 255];
        let direct = |x, y| pion_ui::color::srgb_to_linear(f32::from(core[idx(x, y)].3[2]) / 255.0)
            / (tab.power * CORE_EV.exp2());
        assert_filled_tab(tab, true, direct);
        let core_support: Vec<_> = same_exposure_core.iter().map(|p| p.3 != black).collect();
        if let Some(prior) = prior {
            let mut measured = 0;
            let mut max_error = 0.0_f32;
            for (i, &covered) in core_support.iter().enumerate() {
                let new_r = on[i].1[2] / tab.power;
                let prior_r = prior[i].1[2] / PRIOR_POWER;
                // Compare above the finite-light tail cutoff used by either power.
                if !covered && new_r.max(prior_r) * tab.power >= 0.002 {
                    let error = (prior_r - new_r).abs() / new_r.max(prior_r);
                    assert!(error < 0.004, "edge {edge}, off-core R.b/power {prior_r} → {new_r}");
                    max_error = max_error.max(error);
                    measured += 1;
                }
            }
            eprintln!("TAB_POWER edge={edge} checked {measured} off-core R.b samples; max relative error={max_error:.6}");
            assert!(measured >= 20, "too few measurable off-core samples for edge {edge}");
        }
        for ((unlit, direct), lit) in off.iter().zip(&core).zip(&on) {
            assert_eq!((unlit.0, unlit.1), ([0.0; 3], [0.0; 3]));
            assert_eq!((direct.0, direct.1), (unlit.0, unlit.1));
            assert_eq!(lit.0, lit.1, "on black, all off-core optical light is R");
            assert_eq!(lit.2, unlit.2);
        }
        let x = 171;
        let r_blue = |y| on[idx(x, y)].1[2] / tab.power;
        let outside_core = |y| !core_support[idx(x, y)];
        let rows = TAB_ROI_Y..bottom.ceil() as u32;
        let peak_y = rows.clone().filter(|&y| outside_core(y))
            .max_by(|&a, &b| r_blue(a).total_cmp(&r_blue(b))).unwrap();
        let width = rows.clone().filter(|&y| outside_core(y) && r_blue(y) >= 0.0075).count();
        let tail = r_blue(tl[1].floor() as u32 - 5);
        eprintln!("TAB_PROFILE edge={edge:.3} global={roughness:.2} bar={bar_override:?} phase={phase:.2} R5/power={tail:.6} width@0.0075={width} peak=({peak_y},{:.6})", r_blue(peak_y));
        let mut far_peak = 0.0_f32;
        for x in 118..TAB_ROI_X + TAB_ROI_W {
            for y in TAB_ROI_Y..TAB_ROI_Y + TAB_ROI_H {
                let i = idx(x,y);
                if y as f32 + 5.0 < tl[1] || y as f32 > br[1] + 5.0 {
                    far_peak = far_peak.max(on[i].1[2] / tab.power);
                }
                if y as f32 >= bottom.ceil() {
                    assert_eq!(on[i], off[i], "lamp outside finite bar at ({x},{y})");
                }
            }
        }
        let (detached, detached_peak) = detached_tab_roll(&on, &core_support, tab.power, seam);
        let off_core_peak = |id| on.iter().zip(&core_support).filter(|&(p, covered)| !covered && p.2[3] == id)
            .map(|(p, _)| p.1[2] / tab.power).fold(0.0, f32::max);
        eprintln!("TAB_ROLL phase={phase:.2} edge={edge:.3} rough={roughness:.2} bar={bar_override:?} rail_peak/power={:.6} bar_peak/power={:.6} far_peak/power={far_peak:.6} bar_detached={detached} bar_detached_peak/power={detached_peak:.6}", off_core_peak(3002.0), off_core_peak(3003.0));
        assert_eq!(detached, 0, "detached 3003 return at R.b/power >= {ROLL_SUPPORT}");
        // Only linear, measured R may appear beyond direct support. The
        // contact/mount changes the lobe shape when the seat moves to the lip.
        for (i, &covered) in core_support.iter().enumerate() {
            if !covered && on[i].1 == [0.0; 3] {
                assert_eq!(on[i].3, black, "display-only halo at ROI pixel {i}");
            }
        }
        // Center guide must face down the bottom roll, and the whole
        // footprint must be inside its physical rows. Also require zero
        // geometric core coverage, independent of display quantization.
        let contour = TabContour::new(tab_polygon(tab), f64::from(tab.trapezoid_corner_radius()));
        let mut roll_peak = (0.0_f32, 0, 0);
        let mut last_rows = (0.0_f32, 0, 0);
        let mut rail_peak = 0.0_f32;
        let roll = (edge * HEIGHT as f32).min((bottom - top) * 0.5);
        for y in (bottom - 10.0).floor() as u32..bottom.ceil() as u32 {
            for x in TAB_ROI_X..TAB_ROI_X + TAB_ROI_W {
                let i = idx(x, y);
                if core_support[i] { continue; }
                let [nx, ny, _, id] = on[i].2;
                if id == 3002.0 && nx > 0.0 { rail_peak = rail_peak.max(on[i].1[2]); }
                let d = bottom - (y as f32 + 0.5);
                if id == 3003.0 && nx == 0.0 && ny < -0.001 && d >= 0.5 && d + 0.5 <= roll
                    && contour.square_coverage([f64::from(x) + 0.5, f64::from(y) + 0.5]) == 0.0 {
                    let sample = (on[i].1[2], x, y);
                    if sample.0 > roll_peak.0 { roll_peak = sample; }
                    if d <= 3.0 && sample.0 > last_rows.0 { last_rows = sample; }
                }
            }
        }
        eprintln!("TAB_PHYSICAL phase={phase:.2} edge={edge:.3} rough={roughness:.2} bar={bar_override:?} roll={roll_peak:?} last={last_rows:?} rail={rail_peak:.6}");
        if edge == 0.004 && bar_override == Some(0.35) {
            // Frozen 926 at phase 0 peaked at .18543 on the true roll and
            // .03058 within the last 3 px. The brighter flat strip and rail
            // had different normals and must not satisfy these checks.
            assert!(roll_peak.0 > 0.50 && last_rows.0 > 0.07 && rail_peak > 0.5);
            let display = on[idx(last_rows.1, last_rows.2)].3[2];
            assert!(display > 60, "raw roll return should be visible with dark T");
        }
        if edge == 0.054 && roughness == 0.05 {
            // The forward mirror branch of the L4 bottom roll begins at
            // 15.91% of its width, deeper inboard than the entire 5.5 px
            // tab. Avoid counting a detached strip as contact lighting.
            assert!(0.15910359 * roll > br[1] - tl[1]);
            assert!(roll_peak.0 < 0.01);
        }
        if edge > 0.01 && roughness == 0.0 {
            let first_core = rows.clone().find(|&y| !outside_core(y)).unwrap();
            let strip: Vec<_> = (first_core - 5..first_core + 6).map(r_blue).collect();
            if let Some(prior) = &zero_phase {
                assert!(strip.iter().zip(prior).all(|(&a, &b)| (a - b).abs() < 0.0008),
                    "mirror did not translate with one-pixel phase shift: {prior:?} -> {strip:?}");
            } else {
                zero_phase = Some(strip);
            }
        }
    }
    // On nonblack media, switching the lamp leaves the underlying T
    // intact. Use the same off-core bottom-roll witness from phase 0.
    assert!(r.update_media_background(1, 2, 1, 1, &[90, 90, 90, 255]).unwrap());
    r.set_ui_lights(&[]).unwrap();
    let off = tab_roi(&mut r, &target, &view);
    let tab = UiLight::topbar_tab(seam + 54.0, [0.0, 91.0], viewport, 88.0).unwrap();
    r.set_ui_lights(&[tab]).unwrap();
    edit(&mut r, Control::ReflectionStrength, 1.0);
    let on = tab_roi(&mut r, &target, &view);
    let (before, lit) = (off[idx(136, 88)], on[idx(136, 88)]);
    assert!(before.0[2] > 0.05 && lit.1[2] > 0.07);
    for c in 0..3 {
        assert!((lit.0[c] - lit.1[c] - before.0[c]).abs() < 0.004, "T changed in the off-core strip");
    }
    assert_eq!(lit.2, before.2);
    eprintln!("TAB_T ({:?}, {:?}, {:?})", before.0, lit.0, lit.1);
    finish_hardware_fixture(&r, &errors);
}

#[test]
#[ignore = "headless hardware Vulkan physical-pixel readback"]
fn saturated_topbar_square_pixel_aa() {
    let (_, mut r, errors) = lens_hardware_fixture(FORMAT);
    r.set_composer_visible(false);
    for (c, v) in [(Control::Glass, 1.0), (Control::GlassBrightness, 1.0),
        (Control::ReflectionStrength, 0.0), (Control::BackgroundBlur, 0.0),
        (Control::AntiAlias, 0.0), (Control::Sharpen, 0.0), (Control::Exposure, 1.0)] {
        edit(&mut r, c, v);
    }
    assert!(r.update_media_background(1, 1, 1, 1, &[0, 0, 0, 255]).unwrap());
    for (w, h, dpi, render_scale, bottom_px, opacity) in [
        (384, 240, 1.0, 1.0, 91.0, 0.0),
        (385, 241, 1.25, 0.5, 113.75, 0.0),
        (386, 242, 1.5, 0.75, 136.5, 0.8),
        (387, 243, 2.0, 1.0, 182.0, 0.0),
    ] {
        r.options.render_scale = render_scale;
        r.resize(w, h).unwrap();
        assert_eq!(r.frame.size, ((w as f32 * render_scale).round() as u32,
                                 (h as f32 * render_scale).round() as u32));
        let viewport = [w as f32 / dpi, h as f32 / dpi];
        let bottom = bottom_px / dpi;
        let top = 0.0;
        r.set_glass_panels(None, Some(GlassSurface {
            x: 4.0, y: top, width: viewport[0] - 4.0, height: bottom,
            viewport_width: viewport[0], viewport_height: viewport[1], corner_radius: 0.0,
        })).unwrap();
        edit(&mut r, Control::Opacity, opacity);
        let tab = UiLight::topbar_tab(82.31, [top, bottom], viewport, 88.0).unwrap();
        let p = tab_polygon(tab).map(|p| p.map(|v| v * f64::from(dpi)));
        let contour = TabContour::new(p, f64::from(tab.trapezoid_corner_radius() * dpi));
        let [tl, tr, br, bl] = p;
        let probe = Probe::with_target(&r, w, h);
        r.set_ui_lights(&[]).unwrap();
        let off = probe.draw_with(&mut r, "uncovered endpoint", dpi, false);
        r.set_ui_lights(&[tab]).unwrap();
        let lit = probe.draw_with(&mut r, "saturated rounded tab", dpi, false);
        assert_eq!(lit.hdr, off.hdr, "direct AA must stay out of optics");
        assert_eq!(lit.reflected, off.reflected);
        let mut error = [0.0, 0.0];
        let mut slopes = 0;
        let mut endpoints = [0; 2];
        for y in (tl[1].floor() as u32 - 1)..=(br[1].ceil() as u32) {
            for x in (bl[0].floor() as u32 - 1)..=(br[0].ceil() as u32) {
                let q = [f64::from(x) + 0.5, f64::from(y) + 0.5];
                let coverage = contour.square_coverage(q);
                let dark = linear_pixel(&off, w, x, y)[2];
                let actual = linear_pixel(&lit, w, x, y)[2];
                // Blue reaches the display limit in the covered endpoint.
                let expected = f64::from(dark) + (1.0 - f64::from(dark)) * coverage;
                let delta = (f64::from(actual) - expected).abs();
                assert!(delta < 0.015, "dpi={dpi} ({x},{y}) actual={actual:.6} expected={expected:.6}");
                if coverage == 0.0 {
                    assert_eq!(linear_pixel(&lit, w, x, y), linear_pixel(&off, w, x, y), "uncovered ({x},{y}) dpi={dpi}");
                    endpoints[0] += 1;
                }
                if coverage == 1.0 {
                    assert_eq!(actual, 1.0);
                    endpoints[1] += 1;
                }
                if opacity == 0.0 && coverage > 0.02 && coverage < 0.98
                    && (q[0] < tl[0] || q[0] > tr[0]) && q[1] < br[1] - 1.2*dpi as f64 {
                    let old = (contour.disk_coverage(q) * f64::from(tab.power) * 2.0).min(1.0);
                    error[0] += delta;
                    error[1] += (old - expected).abs();
                    slopes += 1;
                }
            }
        }
        assert!(endpoints.into_iter().all(|n| n > 0));
        eprintln!("TAB_ENDPOINTS dpi={dpi} render_scale={render_scale}: uncovered={} full={}", endpoints[0], endpoints[1]);
        let x = (tab.center[0] * dpi) as u32;
        let y = bottom_px.floor() as u32;
        let dark = linear_pixel(&off, w, x, y)[2];
        let expected = dark + (1.0 - dark) * bottom_px.fract();
        assert!((linear_pixel(&lit, w, x, y)[2] - expected).abs() < 0.011,
            "whole/fractional bottom must use only the in-bar part of the pixel");
        if opacity == 0.0 {
            assert!(slopes >= 4 && error[0] < 0.05 * error[1]);
            eprintln!("TAB_EDGE dpi={dpi} render_scale={render_scale}: {slopes} slope samples, mean error new={:.5}, old={:.5}",
                error[0]/slopes as f64, error[1]/slopes as f64);
        }
    }
    finish_hardware_fixture(&r, &errors);
}
