// SPDX-License-Identifier: MIT
// Included by lens_reflection_dynamics_probe.rs for the production readback helpers.

#[test]
#[ignore = "explicit headless readback on a hardware Vulkan GPU"]
fn moving_media_rear_return() {
    const WIDTH: u32 = 1024;
    const HEIGHT: u32 = 1024;
    const EDGE: u32 = 191;
    const STRENGTH: f32 = 0.4;
    let index = |x, y| (y * WIDTH + x) as usize;
    let (_, mut r, errors) = lens_hardware_fixture(FORMAT);
    r.resize(WIDTH, HEIGHT).unwrap();
    rear_controls(&mut r, 0.005);
    edit(&mut r, Control::ReflectionStrength, STRENGTH);
    edit(&mut r, Control::BackgroundBlur, 0.45);
    r.set_glass_surface(GlassSurface {
        x: -20.0,
        y: -10.0,
        width: 211.87,
        height: HEIGHT as f32 + 20.0,
        viewport_width: WIDTH as f32,
        viewport_height: HEIGHT as f32,
        corner_radius: 0.0,
    })
    .unwrap();
    let probe = Probe::new(&r);
    let [g] = rear_geometry(&r, WIDTH, HEIGHT)
        .try_into()
        .unwrap_or_else(|_| panic!("expected one glass"));
    let mut seq = 0;
    let mut draw = |r: &mut Renderer, pixels: Vec<u8>| {
        seq += 1;
        assert!(r
            .update_media_background(1, seq, WIDTH, HEIGHT, &pixels)
            .unwrap());
        probe.draw(r, "moving media rear")
    };
    let mut amplitude = [[0.0_f32; 2]; 2];
    let mut totals = [[0.0_f32; 2]; 2];
    let mut dc = [0.0; 2];
    let mut expected = [0.0; 2];
    for (pass, rough) in [0.0, 0.1].into_iter().enumerate() {
        edit(&mut r, Control::ReflectionRoughness, rough);
        let flat = draw(&mut r, media_at(WIDTH, HEIGHT, |_, _| [0, 100, 0, 255]));
        dc[pass] = flat.reflected[index(EDGE, 320)][1];
        let dc_ref = straight_return_mass(g, EDGE, WIDTH, HEIGHT, STRENGTH, |_| linear_media(100));
        assert!(
            (dc[pass] / dc_ref - 1.0).abs() < 0.008,
            "DC: {} / {dc_ref}",
            dc[pass]
        );
        assert!(flat.reflected.iter().all(|p| p[0] == 0.0 && p[2] == 0.0));
        let mut prior = None::<(u32, u32)>;
        let mut repeated = None;
        // Advance four positions, then return to the third with a fresh frame ID.
        for (sy, px, py) in [
            (160_u32, 552_u32, 498_u32),
            (183, 601, 517),
            (212, 651, 540),
            (240, 697, 568),
            (212, 651, 540),
        ] {
            let frame = draw(
                &mut r,
                media_at(WIDTH, HEIGHT, |x, y| {
                    let stripe = x >= 460 && y.abs_diff(sy) <= 3;
                    let point = x.abs_diff(px).pow(2) + y.abs_diff(py).pow(2) <= 25;
                    [
                        if stripe { 210 } else { 0 },
                        100,
                        if point { 255 } else { 0 },
                        255,
                    ]
                }),
            );
            for (i, p) in frame.reflected.iter().enumerate() {
                if i % WIDTH as usize != EDGE as usize {
                    assert_eq!(
                        &p[..3],
                        &[0.0; 3],
                        "reflection away from finite bevel at {i}"
                    );
                } else {
                    assert_eq!(p[1], flat.reflected[i][1], "varying DC during motion");
                }
            }
            let crop = || {
                (0..HEIGHT)
                    .map(|y| frame.reflected[index(EDGE, y)])
                    .collect::<Vec<_>>()
            };
            if sy == 212 {
                if let Some(saved) = &repeated {
                    assert_eq!(&crop(), saved);
                } else {
                    repeated = Some(crop());
                }
            }
            if pass == 0 {
                // Integrate the source columns over y analytically, then trace
                // a dense independent receiver scanline to get total energy.
                expected[0] += straight_return_mass(g, EDGE, WIDTH, HEIGHT, STRENGTH, |x| {
                    if x >= 460 {
                        7.0 * linear_media(210)
                    } else {
                        0.0
                    }
                });
                expected[1] += straight_return_mass(g, EDGE, WIDTH, HEIGHT, STRENGTH, |x| {
                    (-5_i32..=5)
                        .filter(|dy| x.abs_diff(px).pow(2) + dy.unsigned_abs().pow(2) <= 25)
                        .count() as f64
                });
            }
            for (k, (channel, y)) in [(0, sy), (2, py)].into_iter().enumerate() {
                let profile = |a| frame.reflected[index(EDGE, a)][channel];
                let peak = profile(y);
                let total: f32 = (0..HEIGHT).map(profile).sum();
                let center = (0..HEIGHT).map(|a| a as f32 * profile(a)).sum::<f32>() / total;
                let dark = profile(y + 85);
                let display = frame.rgba[4 * index(EDGE, y) + channel];
                eprintln!("MOVING rough={rough} src=({px},{y}) c={channel} Rpeak={peak:.6} Rmass={total:.6} center={center:.3} dark={dark:.6} sRGB={display}");
                assert!((center - y as f32).abs() < 0.8 && peak > 0.0001);
                assert!(
                    dark < 0.00005 && display > if channel == 0 { 20 } else { 0 },
                    "missing visible return or distant leakage"
                );
                if let Some((old_sy, old_py)) = prior {
                    let departure = profile([old_sy, old_py][k]);
                    assert!(departure < 0.4 * peak, "return lagged the uploaded frame");
                }
                for distance in 5..70 {
                    for side in [-1, 1] {
                        let a = (y as i32 + side * distance) as u32;
                        let b = (y as i32 + side * (distance + 1)) as u32;
                        assert!(
                            profile(b) <= profile(a) + 0.02 * peak,
                            "detached return shoulder at {b}: {} -> {} (peak {peak})",
                            profile(a),
                            profile(b)
                        );
                    }
                }
                // The peak is concentrated, with actual shoulders outside the
                // source's original width. An unfiltered rear lookup fails.
                let core: f32 = (y - 5..=y + 5).map(profile).sum();
                assert!(core < 0.86 * total, "lost defocus shoulders");
                amplitude[pass][k] += peak;
                totals[pass][k] += total;
            }
            prior = Some((sy, py));
        }
    }
    let black = draw(&mut r, media_at(WIDTH, HEIGHT, |_, _| [0, 0, 0, 255]));
    assert!(black.reflected.iter().all(|p| p[..3] == [0.0; 3]));
    finish_hardware_fixture(&r, &errors);
    eprintln!("MOVING DC={dc:?} sums of peaks={amplitude:?} integrated={totals:?}; f64 reference={expected:?}");
    for k in 0..2 {
        for pass in 0..2 {
            assert!(
                (0.90..=1.10).contains(&(totals[pass][k] / expected[k])),
                "changed integrated moving energy"
            );
        }
    }
    // Frozen 849 sum of the five peaks: stripe .28571, point .01087.
    // Keep a margin against small driver variation, with no energy gain.
    assert!(
        amplitude[1][0] > 1.3 * 0.28571 && amplitude[1][1] > 1.2 * 0.01087,
        "moving return lost contrast at saved roughness"
    );
}

fn linear_media(code: u8) -> f64 {
    f64::from(pion_ui::color::srgb_to_linear(f32::from(code) / 255.0))
}

// Sharp finite-plane reference for the unobstructed right edge. Integrating
// along its tangent first reduces bilinear source reconstruction to lerping
// two column sums. No projected chords, mip sampling, or shader depth grid.
fn straight_return_mass(
    g: RearGeometry,
    x: u32,
    width: u32,
    height: u32,
    gain: f32,
    column: impl Fn(u32) -> f64,
) -> f32 {
    assert_eq!(g.scale, [1.0, 1.0]);
    assert_eq!(g.corner, 0.0);
    let right = g.center[0] + g.half[0];
    let n = 65_536;
    let step = 1.0 / f64::from(n);
    let mut sum = 0.0;
    for i in 0..n {
        let receiver = f64::from(x) - 0.5 + (f64::from(i) + 0.5) * step;
        let roll = 1.0 + (receiver - right) / g.edge;
        if !(0.0..=1.0).contains(&roll) {
            continue;
        }
        let lift = (1.0 - roll.powi(4)).powf(0.25);
        let h = roll.powi(3);
        let v = lift.powi(3);
        let nz = v / h.hypot(v);
        let down = 1.0 - 2.0 * nz * nz;
        let z = g.top - (1.0 - lift) * g.edge / f64::from(height);
        if down <= 0.0 || z <= 0.0 {
            continue;
        }
        let hit = receiver + 2.0 * nz * h / h.hypot(v) * z * f64::from(height) / down;
        if !(-0.5..f64::from(width) - 0.5).contains(&hit) {
            continue;
        }
        let hit = hit.clamp(0.0, f64::from(width - 1));
        let x0 = hit as u32;
        let w = (0.04 + 0.96 * (1.0 - nz).powi(5)) / 0.04;
        sum += step
            * w
            * (column(x0) * (1.0 - hit.fract()) + column((x0 + 1).min(width - 1)) * hit.fract());
    }
    (sum * f64::from(gain)) as f32
}
