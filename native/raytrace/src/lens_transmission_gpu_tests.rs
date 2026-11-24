#[test]
#[ignore = "explicit headless Vulkan optics timestamps; requires PION_TRANSMISSION_RGBA"]
fn populated_transmission_timing() {
    use crate::glass_surface::ChatGlassSurface;
    use crate::renderer::{frame_texture, RenderOptions};
    use crate::ui_material::UiLight;
    use std::time::Instant;

    let wallpaper = reference_rgba("PION_TRANSMISSION_RGBA").expect("supply original 2880x2880 RGBA");
    assert_eq!(wallpaper.len(), 2880 * 2880 * 4);
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        ..Default::default()
    })).unwrap();
    let info = adapter.get_info();
    assert_ne!(info.device_type, wgpu::DeviceType::Cpu);
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        required_features: wgpu::Features::TIMESTAMP_QUERY,
        required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
        ..Default::default()
    })).unwrap();
    let start = Instant::now();
    let mut r = pollster::block_on(Renderer::new_shared(&adapter, device, queue, TW, TH, FORMAT,
        RenderOptions::default(), true)).unwrap();
    eprintln!("OPTICS_INIT {:?} {}ms", info, start.elapsed().as_millis());
    let rect = |[x, y, width, height, corner_radius]: [f32; 5]| GlassSurface {
        x, y, width, height, corner_radius, viewport_width: TW as f32, viewport_height: TH as f32,
    };
    let clip = [117.33, 91.0, TW as f32, 1220.0];
    let chat: Vec<_> = (0..9).flat_map(|i| {
        let y = 104.0 + i as f32 * 122.0;
        let x = if i % 2 == 0 { 331.0 } else { 961.0 };
        [[x, y, 399.0, 78.0, 22.0], [x - 60.0, y, 46.0, 46.0, 17.0]]
    }).chain([[593.0, 1133.0, 528.0, 62.0, 19.0]]).map(|bounds| ChatGlassSurface { surface: rect(bounds), clip }).collect();
    r.set_chat_glass(&chat).unwrap();
    r.set_glass_surface(rect([521.2, 1218.3, 650.0, 141.0, 51.0])).unwrap();
    r.set_glass_panels(Some(rect([0.0, 0.0, 117.33, TH as f32, 0.0])),
        Some(rect([117.33, 0.0, TW as f32 - 117.33, 91.0, 0.0]))).unwrap();
    let attachment = |offset| UiMaterialSnapshot {
        glass: Some(rect([418.2 + offset, 1264.3, 76.0, 68.0, 34.0])), emission: None,
    };
    r.set_ui_materials(attachment(0.0)).unwrap();
    let set_tab = |r: &mut Renderer, x| {
        let tab = UiLight::topbar_tab(x, [0.0, 91.0], [TW as f32, TH as f32], 80.0).unwrap();
        r.set_ui_lights(&[tab]).unwrap();
    };
    set_tab(&mut r, 720.0);
    for (c, v) in [(Control::Glass, 1.0), (Control::Target, 3.0), (Control::ReflectionStrength, 1.0),
        (Control::Target, 4.0), (Control::BackgroundBlur, 0.7), (Control::Target, 0.0)] {
        edit(&mut r, c, v);
    }
    let target = frame_texture(&r.device, "optics timing", (TW, TH), FORMAT, wgpu::TextureUsages::RENDER_ATTACHMENT);
    let view = target.create_view(&Default::default());
    let draw = |r: &mut Renderer, label, expected| {
        eprintln!("OPTICS_FRAME {label}");
        let start = Instant::now();
        if let Err(e) = r.render_into(false, &PanelDraw::default(), 1.0, false, &target, &view) {
            if r.finish().is_err() { unknown(&e); }
            panic!("{e}");
        }
        match r.finish() {
            Ok(error) => assert!(error.is_none(), "{error:?}"),
            Err(e) => unknown(&e),
        }
        let timings = r.gpu_timings.as_mut().unwrap();
        timings.poll();
        timings.flush_idle();
        assert_eq!(r.last_optical_passes, expected);
        eprintln!("OPTICS_SUBMIT_WAIT {label} {}ms", start.elapsed().as_millis());
    };
    for (i, (width, rough, frost)) in [(0.005, 0.08, 0.6), (0.054, 0.05, 0.4)].into_iter().enumerate() {
        eprintln!("OPTICS_SETTINGS {width}/{rough}/{frost}");
        for (c, v) in [(Control::EdgeWidth, width), (Control::ReflectionRoughness, rough), (Control::BackgroundBlur, frost)] {
            edit(&mut r, c, v);
        }
        assert!(r.update_media_background(36, 2 * i as u64 + 1, 2880, 2880, &wallpaper).unwrap());
        draw(&mut r, "populate", [false, true, true]);
        for _ in 0..2 { draw(&mut r, "cache", [false, false, false]); }
        set_tab(&mut r, 733.5 + 20.0 * i as f32);
        draw(&mut r, "light", [false, false, true]);
        r.set_ui_materials(attachment(1.25 + i as f32)).unwrap();
        draw(&mut r, "pose", [false, false, true]);
        assert!(r.update_media_background(36, 2 * i as u64 + 2, 2880, 2880, &wallpaper).unwrap());
        draw(&mut r, "media", [false, true, true]);
    }
}

// Headless production shader probe. White is a geometric control; dark source
// texels and missing wall directions must still contribute zero radiance.
const TW: u32 = 1714;
const TH: u32 = 1382;

#[derive(Clone, Copy)]
struct TReceiver {
    id: f32,
    rect: [f64; 4],
    corner: f64,
    ellipse: bool,
    z: f64,
}
impl TReceiver {
    fn surface(self) -> GlassSurface {
        let [x, y, width, height] = self.rect.map(|v| v as f32);
        GlassSurface {
            x,
            y,
            width,
            height,
            viewport_width: TW as f32,
            viewport_height: TH as f32,
            corner_radius: self.corner as f32,
        }
    }

    // Numerical normal of an independently written f64 implicit profile.
    fn normal(self, at: [f64; 3], e: f64) -> [f64; 3] {
        let gradient = std::array::from_fn(|i| {
            let (mut a, mut b) = (at, at);
            a[i] -= 1e-8;
            b[i] += 1e-8;
            self.field(b, e) - self.field(a, e)
        });
        let len = t_dot(gradient, gradient).sqrt();
        gradient.map(|v| v / len)
    }

    fn side(self, p: [f64; 3]) -> f64 {
        let [hx, hy] = [self.rect[2], self.rect[3]].map(|v| v / (2.0 * TH as f64));
        if self.ellipse {
            return ((p[0] / hx).hypot(p[1] / hy) - 1.0) * hx.min(hy);
        }
        let r = self.corner / TH as f64;
        let (a, b) = (p[0].abs() - hx + r, p[1].abs() - hy + r);
        a.max(0.0).hypot(b.max(0.0)) + a.max(b).min(0.0) - r
    }

    fn field(self, p: [f64; 3], e: f64) -> f64 {
        (e + self.side(p)).max(0.0).powi(4) + (p[2].abs() - 0.075 + e).max(0.0).powi(4) - e.powi(4)
    }

    fn center(self) -> [f64; 2] {
        [
            self.rect[0] + self.rect[2] * 0.5,
            self.rect[1] + self.rect[3] * 0.5,
        ]
    }

    fn local(self, x: f64, y: f64) -> [f64; 3] {
        let [cx, cy] = self.center();
        [(x - cx) / TH as f64, (cy - y) / TH as f64, 0.0]
    }

    fn footprint(self, x: f64, y: f64) -> (bool, bool) {
        // The receiver is convex: containing all four corners contains their
        // hull. For these axis-symmetric shapes the point of the footprint
        // closest to the axes certifies any positive-area intersection.
        let [cx, cy] = self.center();
        let full = [x, x + 1.0].into_iter().all(|a| {
            [y, y + 1.0]
                .into_iter()
                .all(|b| self.side(self.local(a, b)) <= 0.0)
        });
        let overlaps = self.side(self.local(cx.clamp(x, x + 1.0), cy.clamp(y, y + 1.0))) < 0.0;
        (full, overlaps)
    }

    fn edge(self, width: f64) -> f64 {
        width
            .min(0.075)
            .min(self.rect[2].min(self.rect[3]) / (2.0 * TH as f64))
    }

    fn white(self, mut o: [f64; 3], d: f64, e: f64) -> (f64, f64) {
        if d >= 0.0 {
            return (1.0, 1.0);
        } // uncovered, directly visible white wall
        const IOR: f64 = 1.5;
        if d <= -e {
            let f = ((IOR - 1.0) / (IOR + 1.0)).powi(2);
            let direct = 1.4 * (1.0 - f).powi(2) * (-0.24_f64 * 0.15).exp();
            return (direct, direct);
        }
        let h = TH as f64;
        let center = self.center();
        o[2] = 0.075 - e + (e.powi(4) - (e + d).powi(4)).sqrt().sqrt();
        let n = self.normal(o, e);
        let (mut ray, f) = t_snell([0.0, 0.0, -1.0], n, 1.0 / IOR);
        let mut power = 1.0 - f;
        let (mut length, mut first, mut total) = (0.0, 0.0, 0.0);
        for step in 0..6 {
            // Convex body: a point just past the inward surface and a point
            // two world units away bracket the exit of these fixtures.
            let point = |t| std::array::from_fn(|i| o[i] + ray[i] * t);
            let (mut a, mut b) = (1e-9, 2.0);
            if self.field(point(a), e) >= 0.0 {
                break;
            }
            assert!(self.field(point(b), e) > 0.0);
            for _ in 0..50 {
                let c = (a + b) * 0.5;
                if self.field(point(c), e) <= 0.0 {
                    a = c;
                } else {
                    b = c;
                }
            }
            o = point((a + b) * 0.5);
            length += (a + b) * 0.5;
            let n = self.normal(o, e);
            let (out, f) = t_snell(ray, n.map(|v| -v), IOR);
            if out[2] < 0.0 {
                let t = (self.z + o[2]) / -out[2];
                let wx = center[0] + (o[0] + t * out[0]) * h;
                let wy = center[1] - (o[1] + t * out[1]) * h;
                if (0.0..=TW as f64).contains(&wx) && (0.0..=TH as f64).contains(&wy) {
                    let v = 1.4 * power * (1.0 - f) * (-0.24 * length).exp();
                    total += v;
                    if step == 0 {
                        first = v;
                    }
                }
            }
            power *= f;
            if power < 0.002 {
                break;
            }
            let ci = t_dot(ray, n);
            ray = std::array::from_fn(|i| ray[i] - 2.0 * ci * n[i]);
        }
        (first, total)
    }

    // Uniform midpoint quadrature over the whole footprint. Covered rays
    // that miss the finite wall contribute zero, and uncovered rays one;
    // neither the path weights nor the covered area are renormalized.
    fn area_white(self, x: f64, y: f64, e: f64, n: u32) -> (f64, f64) {
        let (mut sum, mut uncovered) = (0.0, 0);
        for j in 0..n {
            for i in 0..n {
                let p = self.local(
                    x + (f64::from(i) + 0.5) / f64::from(n),
                    y + (f64::from(j) + 0.5) / f64::from(n),
                );
                let d = self.side(p);
                uncovered += u32::from(d >= 0.0);
                sum += self.white(p, d, e).1;
            }
        }
        let area = f64::from(n * n);
        (sum / area, f64::from(uncovered) / area)
    }
}

fn t_dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| a * b).sum()
}
fn t_snell(ray: [f64; 3], inward: [f64; 3], eta: f64) -> ([f64; 3], f64) {
    let ci = -t_dot(ray, inward);
    let st2 = (1.0 - ci * ci) * eta * eta;
    if st2 >= 1.0 {
        return ([0.0; 3], 1.0);
    }
    let ct = (1.0 - st2).sqrt();
    let s = (ci - ct / eta) / (ci + ct / eta);
    let p = (ci / eta - ct) / (ci / eta + ct);
    (
        std::array::from_fn(|i| eta * ray[i] + (eta * ci - ct) * inward[i]),
        (s * s + p * p) * 0.5,
    )
}

fn check_white_transmission(
    s: TReceiver,
    roi: impl Iterator<Item = (u32, u32, usize)>,
    frame: &Frame,
    width: f32,
    blur: f32,
    errors: &mut Vec<String>,
) {
    const DARK: f64 = 0.02;
    const LIT: f64 = 0.15;
    let e = s.edge(f64::from(width));
    let (mut valid, mut holes, mut end_valid, mut end_holes, mut bounce, mut bounce_holes) =
        (0, 0, 0, 0, 0, 0);
    let (mut legacy_miss, mut legacy_dark, mut legacy_valid, mut legacy_holes) = (0, 0, 0, 0);
    let (mut full_miss, mut full_dark, mut spatial_holes, mut covered_err) = (0, 0, 0, 0.0);
    let (mut sampled_misses, mut area_dark, mut area_dark_leak, mut area_miss_err) = (0, 0, 0, 0.0);
    let (mut mixed, mut mixed_miss, mut mixed_tested, mut mixed_dark, mut mixed_light) =
        (0, 0, 0, 0, 0);
    let (mut mixed_false_light, mut mixed_false_dark, mut uncovered_deficit) = (0, 0, 0);
    let (mut area_err, mut area_bias, mut area_peak) = (0.0, 0.0, 0.0_f64);
    for (x, y, i) in roi {
        let (x, y) = (f64::from(x), f64::from(y));
        let (full, overlaps) = s.footprint(x, y);
        if !overlaps {
            continue;
        }
        let p = s.local(x + 0.5, y + 0.5);
        let d = s.side(p);
        let (first, center) = s.white(p, d, e);
        let got = f64::from(frame.hdr[i][0]);
        let legacy = frame.guide[i][3] == s.id && d < -0.42 / f64::from(TH) && d > -e;
        if legacy && center == 0.0 {
            legacy_miss += 1;
            legacy_dark += u32::from(got < DARK);
        }
        if legacy && center > LIT {
            legacy_valid += 1;
            legacy_holes += u32::from(got < DARK);
        }
        if !full {
            mixed += 1;
            mixed_miss += u32::from(legacy && center == 0.0);
            // Sample the perimeter independently of GPU ownership, and also
            // integrate all previous misses and any covered center-lit hole.
            let discrepant = (legacy && center == 0.0) || (d < 0.0 && center > LIT && got < DARK);
            if !discrepant && mixed % 16 != 1 {
                continue;
            }
            let (area, _) = s.area_white(x, y, e, 32);
            let (fine, uncovered) = s.area_white(x, y, e, 64);
            if (area - fine).abs() > 0.025 {
                errors.push(format!(
                    "mixed reference did not converge: id={} ({x},{y}) {area:.4} vs {fine:.4}",
                    s.id
                ));
            }
            mixed_tested += 1;
            area_err += (got - fine).abs();
            area_bias += got - fine;
            area_peak = area_peak.max((got - fine).abs());
            // Reserve a small guard band for integration error at .02.
            mixed_dark += u32::from(fine < 0.015);
            mixed_light += u32::from(fine > 0.04);
            mixed_false_light += u32::from(fine < 0.015 && got >= DARK);
            mixed_false_dark += u32::from(fine > 0.04 && got < DARK);
            // Positive covered radiance can only add to the uncovered white.
            uncovered_deficit += u32::from(got + 0.02 < uncovered);
            continue;
        }
        if frame.guide[i][3] != s.id {
            errors.push(format!(
                "wholly covered pixel lacks its owner: id={} ({x},{y})",
                s.id
            ));
            continue;
        }
        if d <= -e {
            continue;
        }
        if center > LIT {
            valid += 1;
            holes += u32::from(got < DARK);
            let [left, _, span, _] = s.rect;
            let along = x + 0.5 - left;
            if along.min(span - along) < s.corner {
                end_valid += 1;
                end_holes += u32::from(got < DARK);
            }
            covered_err += (got - center).abs();
            if first < 0.001 {
                bounce += 1;
                bounce_holes += u32::from(got < DARK);
            }
            if got < DARK {
                let (area, _) = s.area_white(x, y, e, 64);
                let (fine, _) = s.area_white(x, y, e, 128);
                eprintln!(
                    "FINITE_T covered hole width={width} blur={blur} id={} ({x},{y}) center={center:.5} gpu={got:.5} area64={area:.5} area128={fine:.5}",
                    s.id
                );
                spatial_holes += u32::from(fine >= DARK || (fine - area).abs() > 0.005);
            }
        } else if center == 0.0 {
            full_miss += 1;
            full_dark += u32::from(got < DARK);
            // On a fully covered critical roll a center miss can still have
            // bright *covered* paths elsewhere in this pixel. Test dark-side
            // retention against independent area radiance, not a point ray.
            if full_miss <= 3 || full_miss % 41 == 4 {
                let (fine, _) = s.area_white(x, y, e, 48);
                sampled_misses += 1;
                area_miss_err += (fine - got).abs();
                if (fine - got).abs() > 0.06 {
                    eprintln!("FINITE_T critical area id={} ({x},{y}) normalized_depth={:.3} expected={fine:.5} measured={got:.5}", s.id, -d / e);
                }
                if fine < 0.002 {
                    area_dark += 1;
                    area_dark_leak += u32::from(got >= DARK);
                }
            }
        }
    }
    let mae = covered_err / f64::from(valid.max(1));
    let mixed_mae = area_err / f64::from(mixed_tested.max(1));
    let mixed_bias = area_bias / f64::from(mixed_tested.max(1));
    eprintln!(
        "FINITE_T width={width} blur={blur} id={} legacy_center_dark={legacy_dark}/{legacy_miss} legacy_center_holes={legacy_holes}/{legacy_valid} covered_dark={full_dark}/{full_miss} covered_center_holes={holes}/{valid} spatial_holes={spatial_holes} end_dark={end_holes}/{end_valid} bounce_dark={bounce_holes}/{bounce} mae={mae:.5}",
        s.id
    );
    eprintln!(
        "FINITE_T mixed={mixed} legacy_mixed_misses={mixed_miss} tested={mixed_tested} mixed_false_light={mixed_false_light}/{mixed_dark} mixed_false_dark={mixed_false_dark}/{mixed_light} uncovered_deficit={uncovered_deficit} mae={mixed_mae:.5} bias={mixed_bias:.5} peak={area_peak:.5}"
    );
    let miss_mae = area_miss_err / f64::from(sampled_misses.max(1));
    eprintln!("FINITE_T covered center misses: area checked={sampled_misses}, truly dark={area_dark}, leaked={area_dark_leak}, area mae={miss_mae:.5}");
    if valid < 30
        || end_valid < 20
        || holes > 24
        || end_holes > 8
        || mae > 0.035
        || spatial_holes != 0
        || area_dark_leak != 0
        || miss_mae > 0.035
    {
        errors.push(format!(
            "white covered signed-path disagreement width={width} blur={blur} id={}",
            s.id
        ));
    }
    if mixed_tested < 10
        || mixed_mae > 0.035
        || mixed_bias.abs() > 0.02
        || area_peak > 0.15
        || mixed_false_light != 0
        || mixed_false_dark != 0
        || uncovered_deficit != 0
    {
        errors.push(format!(
            "white mixed area-radiance disagreement width={width} blur={blur} id={}",
            s.id
        ));
    }
}

#[test]
#[ignore = "explicit offscreen hardware Vulkan transmission A/B at H1382"]
fn wide_finite_transmission() {
    use crate::glass_surface::ChatGlassSurface;
    let (adapter, mut r, errors) = lens_hardware_fixture(FORMAT);
    r.resize(TW, TH).unwrap();
    let shapes = [
        TReceiver {
            id: 3000.0,
            rect: [521.2, 1218.3, 650.0, 141.0],
            corner: 51.0,
            ellipse: false,
            z: 0.22,
        },
        TReceiver {
            id: 3001.0,
            rect: [418.2, 1264.3, 76.0, 68.0],
            corner: 34.0,
            ellipse: true,
            z: 0.40,
        },
        TReceiver {
            id: 3100.0,
            rect: [982.1, 759.2, 286.0, 68.0],
            corner: 22.0,
            ellipse: false,
            z: 0.22,
        },
    ];
    r.set_glass_surface(shapes[0].surface()).unwrap();
    r.set_ui_materials(UiMaterialSnapshot {
        glass: Some(shapes[1].surface()),
        emission: None,
    })
    .unwrap();
    r.set_glass_panels(
        Some(GlassSurface {
            x: 0.0,
            y: 0.0,
            width: 117.33,
            height: TH as f32,
            viewport_width: TW as f32,
            viewport_height: TH as f32,
            corner_radius: 0.0,
        }),
        None,
    )
    .unwrap();
    r.set_chat_glass(&[ChatGlassSurface {
        surface: shapes[2].surface(),
        clip: [0.0, 0.0, TW as f32, TH as f32],
    }])
    .unwrap();
    r.set_ui_lights(&[]).unwrap();
    eprintln!("FINITE_T {:?} {TW}x{TH}", adapter.get_info());
    for (c, v) in [
        (Control::Glass, 1.0),
        (Control::GlassBrightness, 1.4),
        (Control::Opacity, 0.0),
        (Control::ReflectionRoughness, 0.05),
        (Control::BackgroundBlur, 0.4),
        (Control::AntiAlias, 1.0),
        (Control::AaStrength, 1.0),
        (Control::AaThreshold, 0.01),
        (Control::AaRadius, 2.0),
        (Control::Sharpen, 0.0),
        (Control::Exposure, 0.0),
    ] {
        edit(&mut r, c, v);
    }
    let probe = Probe::new(&r);
    let mut seq = 0;
    let mut errors_found = Vec::new();
    let wallpaper = reference_rgba("PION_TRANSMISSION_RGBA");
    let (mw, mh) = if wallpaper.is_some() {
        (2880, 2880)
    } else {
        (TW, TH)
    };
    let mut upload = |r: &mut Renderer, bytes: &[u8]| {
        seq += 1;
        assert_eq!(r.update_media_background(36, seq, mw, mh, bytes), Ok(true));
    };
    let white = vec![255; (mw * mh * 4) as usize];
    let roi = |shape: TReceiver| {
        let [x, y, w, h] = shape.rect.map(|v| v as u32);
        (y..y + h + 1).flat_map(move |y| (x..x + w + 1).map(move |x| (x, y, (y * TW + x) as usize)))
    };
    for (width, blur) in [(0.005, 0.0), (0.054, 0.0), (0.005, 0.4), (0.054, 0.4)] {
        edit(&mut r, Control::ReflectionStrength, 0.0);
        edit(&mut r, Control::EdgeWidth, width);
        edit(&mut r, Control::BackgroundBlur, blur);
        upload(&mut r, &white);
        let frame = probe.draw(&mut r, "finite-T white T only");
        no_reflection(&frame, "T-only");
        for s in shapes {
            check_white_transmission(s, roi(s), &frame, width, blur, &mut errors_found);
        }
        drop(frame);
    }
    let stripe = media_at(mw, mh, |x, y| {
        if (x / 37 + y / 27) % 2 == 0 {
            [0, 0, 0, 255]
        } else {
            [218, 201, 161, 255]
        }
    });
    let dark = [0, 0, 0, 255].repeat((mw * mh) as usize);
    // Exact local source coverage test, with neither artificial ambient nor a
    // renormalization over remaining paths. Wallpaper is supplied optionally.
    let mut inputs = vec![("true-black", dark), ("striped", stripe)];
    if let Some(wallpaper) = wallpaper {
        assert_eq!(wallpaper.len(), 2880 * 2880 * 4);
        inputs.push(("wallpaper", wallpaper));
    }
    for (label, bytes) in inputs {
        upload(&mut r, &bytes);
        edit(&mut r, Control::ReflectionStrength, 0.0);
        let t = probe.draw(&mut r, label);
        edit(&mut r, Control::ReflectionStrength, 0.4);
        edit(&mut r, Control::Target, 3.0);
        edit(&mut r, Control::ReflectionStrength, 1.0);
        edit(&mut r, Control::Target, 0.0);
        let full = probe.draw(&mut r, label);
        edit(&mut r, Control::Target, 3.0);
        edit(&mut r, Control::ReflectionStrength, 0.0);
        edit(&mut r, Control::Target, 0.0);
        for s in shapes {
            let (mut n, mut black, mut lit_r, mut peak_r, mut delta) = (0, 0, 0, 0.0f32, 0.0f32);
            for (_, _, i) in roi(s) {
                if t.guide[i][3] != s.id || t.guide[i][0].hypot(t.guide[i][1]) <= 0.01 {
                    continue;
                }
                n += 1;
                let r = energy(full.reflected[i]);
                lit_r += u32::from(r > 0.0001);
                peak_r = peak_r.max(r);
                black += u32::from(energy(t.hdr[i]) < 0.02);
                delta = delta.max((energy(full.hdr[i]) - r - energy(t.hdr[i])).abs());
            }
            eprintln!(
                "FINITE_T {label} id={} raw_roll={n} T_below_02={black} R_lit={lit_r} R_peak={peak_r:.5} delta={delta:.5}",
                s.id
            );
            assert!(n > 100 && delta < 0.004);
            if label == "true-black" {
                assert_eq!((black, lit_r), (n, 0));
            } else if label == "striped" {
                assert!(black > 0 && black < n && lit_r > 0);
            }
        }
    }
    finish_hardware_fixture(&r, &errors);
    assert!(errors_found.is_empty(), "{errors_found:?}");
}
