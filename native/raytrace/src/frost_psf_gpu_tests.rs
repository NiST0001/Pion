// Included last by renderer::tests::lens_preview; reuse its hardware/readback fixture.
const PSF_W: u32 = 512;
const PSF_H: u32 = 384;
const PSF_X: i32 = 241;
const PSF_Y: i32 = 185;

fn psf_i(x: i32, y: i32) -> usize {
    (y * PSF_W as i32 + x) as usize
}

fn psf_decode(v: u8) -> f64 {
    let s = f64::from(v) / 255.0;
    if s <= 0.04045 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
}

fn psf_encode(v: f64) -> u8 {
    let s = if v <= 0.0031308 { 12.92 * v } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
    (255.0 * s).round() as u8
}

fn psf_source(dx: i32, dy: i32, fx: f64, fy: f64) -> Vec<u8> {
    media_at(PSF_W, PSF_H, |x, y| {
        let (x, y) = (x as f64 - (PSF_X + dx) as f64 - fx, y as f64 - (PSF_Y + dy) as f64 - fy);
        let spot = (1.0 - x.abs()).max(0.0) * (1.0 - y.abs()).max(0.0);
        let ridge = |u: f64, v: f64, slope: f64, length: f64| {
            (1.0 - (v - slope * u).abs() / 1.45).max(0.0)
                * (length - u.abs()).clamp(0.0, 1.0)
        };
        // R is an isolated, energy-preserving bilinear point. G and B are
        // dissimilar finite oblique ridges, deliberately off the image axes.
        [psf_encode(spot), psf_encode(ridge(x - 43.0, y + 25.0, 0.57, 37.0)),
            psf_encode(0.85 * ridge(y - 36.0, x + 53.0, -0.32, 29.0)), 255]
    })
}

fn psf_reference(rgba: &[u8], sigma: f64, gain: [f64; 3]) -> Vec<[f64; 3]> {
    // Direct convolution of the uploaded sRGB texels with an independently
    // normalized Gaussian. No mip scales, interpolation, or GPU PSF fitting.
    // All energy starts far from the image boundary. Five sigma bounds the
    // omitted 1D Gaussian mass to <0.000001.
    let radius = (5.0 * sigma).ceil() as i32;
    let mut kernel: Vec<_> = (0..=radius).map(|d| (-0.5 * (d as f64 / sigma).powi(2)).exp()).collect();
    let z = 2.0 * kernel.iter().sum::<f64>() - 1.0;
    kernel.iter_mut().for_each(|v| *v /= z);
    let mut out = vec![[0.0; 3]; (PSF_W * PSF_H) as usize];
    for (i, src) in rgba.chunks_exact(4).enumerate() {
        if src[..3] == [0, 0, 0] { continue; }
        let value: [f64; 3] = std::array::from_fn(|c| gain[c] * psf_decode(src[c]));
        let (u, v) = (i as i32 % PSF_W as i32, i as i32 / PSF_W as i32);
        for y in (v - radius).max(0)..=(v + radius).min(PSF_H as i32 - 1) {
            let ky = kernel[y.abs_diff(v) as usize];
            for x in (u - radius).max(0)..=(u + radius).min(PSF_W as i32 - 1) {
                let k = ky * kernel[x.abs_diff(u) as usize];
                for c in 0..3 { out[psf_i(x, y)][c] += k * value[c]; }
            }
        }
    }
    out
}

#[derive(Debug)]
struct PsfMetrics {
    rgb_nrmse: [f64; 3],
    radial: f64,
    angular: f64,
    stair: f64,
    tail_excess: f64,
    red_mass_ratio: f64,
}

fn psf_metrics(frame: &Frame, reference: &[[f64; 3]], sigma: f64, cx: f64, cy: f64) -> PsfMetrics {
    let mut err = [0.0; 3];
    let mut norm = [0.0; 3];
    let mut radial = [0.0; 128];
    let mut count = [0u32; 128];
    let (mut red_err, mut red_norm, mut tail_excess, mut peak) = (0.0, 0.0, 0.0f64, 0.0f64);
    let (mut stair_err, mut stair_norm, mut mass, mut reference_mass) = (0.0, 0.0, 0.0, 0.0);
    for y in 32..352 {
        for x in 48..464 {
            let i = psf_i(x, y);
            let g = frame.guide[i];
            assert!(g[3] == 3000.0 && g[0].hypot(g[1]) < 1.0e-4, "PSF ROI missed flat receiver at {x},{y}: {g:?}");
            for c in 0..3 {
                let actual = f64::from(frame.hdr[i][c]);
                assert!(actual.is_finite() && actual >= 0.0);
                err[c] += (actual - reference[i][c]).powi(2);
                norm[c] += reference[i][c].powi(2);
            }
            let radius = (x as f64 - cx).hypot(y as f64 - cy);
            if radius >= 4.0 * sigma { continue; }
            let ring = (radius / sigma * 32.0) as usize;
            let a = f64::from(frame.hdr[i][0]);
            let b = reference[i][0];
            red_err += (a - b).powi(2);
            red_norm += b * b;
            radial[ring] += a - b;
            count[ring] += 1;
            mass += a;
            reference_mass += b;
            peak = peak.max(b);
            if radius > 2.0 * sigma { tail_excess = tail_excess.max(a - b); }
            if radius < 2.5 * sigma {
                // Two-pixel second derivative in both axes; level-aligned
                // bilinear plateaux concentrate curvature at coarse cell seams.
                for d in [2, 2 * PSF_W as usize] {
                    let a2 = f64::from(frame.hdr[i-d][0]) - 2.0 * a + f64::from(frame.hdr[i+d][0]);
                    let b2 = reference[i-d][0] - 2.0 * b + reference[i+d][0];
                    stair_err += (a2 - b2).powi(2);
                    stair_norm += b2 * b2;
                }
            }
        }
    }
    let ring_error: f64 = radial.iter().zip(count).filter(|(_, n)| *n > 0)
        .map(|(sum, n)| sum * sum / f64::from(n)).sum();
    PsfMetrics {
        rgb_nrmse: std::array::from_fn(|c| (err[c] / norm[c]).sqrt()),
        radial: (ring_error / red_norm).sqrt(),
        angular: ((red_err - ring_error).max(0.0) / red_norm).sqrt(),
        stair: (stair_err / stair_norm).sqrt(),
        tail_excess: tail_excess / peak,
        red_mass_ratio: mass / reference_mass,
    }
}

#[test]
#[ignore = "explicit offscreen non-CPU Vulkan optical A/B"]
fn frost_psf_and_wallpaper_layers() {
    let (adapter, mut r, errors) = lens_hardware_fixture(FORMAT);
    eprintln!("FROST_AB adapter={:?} size={PSF_W}x{PSF_H} roughness=0.1 strength=2.01", adapter.get_info());
    let setup = r.resize(PSF_W, PSF_H).and_then(|_| {
        r.set_glass_surface(GlassSurface { x: 24.0, y: 16.0, width: 464.0, height: 352.0,
            viewport_width: PSF_W as f32, viewport_height: PSF_H as f32, corner_radius: 0.0 })?;
        r.set_ui_materials(UiMaterialSnapshot::default())?;
        r.set_ui_lights(&[])?;
        Ok(())
    });
    if let Err(e) = setup {
        finish_hardware_fixture(&r, &errors);
        panic!("FROST_AB setup: {e}");
    }
    let probe = Probe::new(&r);
    let mut seq = 0;
    let mut upload = |r: &mut Renderer, data: &[u8]| {
        seq += 1;
        match r.update_media_background(1, seq, PSF_W, PSF_H, data) {
            Ok(true) => (),
            result => {
                finish_hardware_fixture(r, &errors);
                panic!("FROST_AB upload {seq}: {result:?}");
            }
        }
    };
    for (c, v) in [(Control::Glass, 1.0), (Control::GlassBrightness, 1.0),
        (Control::EdgeWidth, 0.005), (Control::Opacity, 0.0), (Control::AntiAlias, 0.0),
        (Control::Sharpen, 0.0), (Control::Exposure, 0.0), (Control::ReflectionStrength, 0.0),
        (Control::ReflectionRoughness, 0.1), (Control::BackgroundBlur, 0.0)] {
        edit(&mut r, c, v);
    }
    // Measure the interface/DC RGB gain once on an unrelated clear frame.
    // Keep the Gaussian reference independent of the frosted output's energy.
    upload(&mut r, &media_at(PSF_W, PSF_H, |_, _| [255; 4]));
    let dc = probe.draw(&mut r, "dc-clear-white");
    let gain: [f64; 3] = std::array::from_fn(|c| f64::from(dc.hdr[psf_i(PSF_X, PSF_Y)][c]));
    assert!(gain.iter().all(|v| (0.65..=1.02).contains(v)), "invalid receiver gain: {gain:?}");

    let mut failures = Vec::new();
    let mut check = |ok: bool, message: String| if !ok { failures.push(message); };
    for (setting, sigma) in [(0.72, 32.0 * 0.72f64.powi(2)), (1.0, 32.0)] {
        edit(&mut r, Control::BackgroundBlur, setting);
        let mut origin: Option<Frame> = None;
        for (phase, dx, dy, fx, fy) in [(0, 0, 0, 0.0, 0.0), (1, 5, 3, 0.0, 0.0),
            (2, 11, -7, 0.31, 0.67), (3, -9, 6, 0.74, 0.18)] {
            let label = format!("psf-{sigma:.4}-phase-{phase}");
            let source = psf_source(dx, dy, fx, fy);
            upload(&mut r, &source);
            let t_only = probe.draw(&mut r, &label);
            let cpu = psf_reference(&source, sigma, gain);
            let m = psf_metrics(&t_only, &cpu, sigma, (PSF_X + dx) as f64 + fx, (PSF_Y + dy) as f64 + fy);
            eprintln!("FROST_AB {label} {m:?}");
            check(m.rgb_nrmse.iter().all(|v| *v < 0.085) && m.radial < 0.065 && m.angular < 0.055,
                format!("{label} RGB/annular PSF failed: {m:?}"));
            check(m.stair < 1.25 && m.tail_excess < 0.025 && (0.965..=1.035).contains(&m.red_mass_ratio),
                format!("{label} stair/ghost/energy failed: {m:?}"));
            check(t_only.reflected.iter().all(|p| p[..3] == [0.0; 3]), format!("{label} strength-zero R leaked"));
            // Align the exact integer-shift pair without resampling. The other
            // two phases use their own edge/point coverage in the CPU reference.
            if phase == 1 {
                let before = origin.take().unwrap();
                let (mut diff, mut sum) = (0.0, 0.0);
                for y in 43..340 {
                    for x in 60..450 {
                        let a = before.hdr[psf_i(x, y)];
                        let b = t_only.hdr[psf_i(x + dx, y + dy)];
                        for c in 0..3 {
                            diff += (f64::from(a[c]) - f64::from(b[c])).powi(2);
                            sum += f64::from(a[c]).powi(2);
                        }
                    }
                }
                let equivariance = (diff / sum).sqrt();
                eprintln!("FROST_AB sigma={sigma:.4} shift=({dx},{dy}) RGB nrmse={equivariance:.6}");
                check(equivariance < 0.045, format!("sigma {sigma:.4} decimation phase drift: {equivariance}"));
            } else if phase == 0 {
                origin = Some(t_only);
            }
        }
    }

    // Bright finite, irregular groups of oblique narrow ridges interleaved
    // with dark wallpaper. Only the portion of a bevel pixel footprint
    // whose signed rays reach the finite wallpaper can pick up radiance.
    let wallpaper = media_at(PSF_W, PSF_H, |x, y| {
        let (x, y) = (x as i32, y as i32);
        let v = ((3 * x + 5 * y + 19 * (y / 51)) / 5).rem_euclid(37);
        if (35..481).contains(&x) && (23..351).contains(&y) && (v < 3 || (7..11).contains(&v)) {
            [255, 251, 224, 255]
        } else {
            [5, 9, 15, 255]
        }
    });
    upload(&mut r, &wallpaper);
    for (setting, sigma) in [(0.72, 16.5888), (1.0, 32.0)] {
        edit(&mut r, Control::BackgroundBlur, setting);
        edit(&mut r, Control::ReflectionStrength, 0.0);
        let t = probe.draw(&mut r, &format!("wallpaper-{sigma:.4}-t"));
        edit(&mut r, Control::ReflectionStrength, 2.01);
        let full = probe.draw(&mut r, &format!("wallpaper-{sigma:.4}-full"));
        let (mut active, mut r_nonzero, mut r_peak, mut rgb_diff, mut t_peak) = (0, 0, 0.0f32, 0.0f32, 0.0f32);
        for (i, reflect) in full.reflected.iter().enumerate() {
            if full.guide[i][3] == 3000.0 { active += 1; }
            if reflect[..3] != [0.0; 3] { r_nonzero += 1; }
            for c in 0..3 {
                assert!(reflect[c].is_finite() && full.hdr[i][c].is_finite() && t.hdr[i][c].is_finite());
                r_peak = r_peak.max(reflect[c].abs());
                rgb_diff = rgb_diff.max((full.hdr[i][c] - t.hdr[i][c]).abs());
                if full.guide[i][3] == 3000.0 { t_peak = t_peak.max(t.hdr[i][c]); }
            }
        }
        eprintln!("FROST_AB wallpaper sigma={sigma:.4} active={active} T_peak={t_peak:.6} R_nonzero={r_nonzero} R_peak={r_peak:.6} full_minus_T_peak={rgb_diff:.6}");
        check(active > 150_000 && t_peak > 0.1, format!("sigma {sigma:.4} wallpaper/receiver missing"));
        check(t.reflected.iter().all(|p| p[..3] == [0.0; 3]), format!("sigma {sigma:.4} wallpaper T-only R leaked"));
        no_reflection_outside_rear_footprint(&r, &full, PSF_W, PSF_H, "frosted wallpaper without lamps");
        check_additive_hdr(&full, &t);
        if r_nonzero == 0 {
            check(full.hdr == t.hdr && full.rgba == t.rgba,
                format!("sigma {sigma:.4} wallpaper changed with zero R (peak delta {rgb_diff})"));
        }
    }
    finish_hardware_fixture(&r, &errors);
    eprintln!("FROST_AB fixture completion confirmed; uncaptured GPU errors=0");
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
