// Included by lens_preview_gpu_tests.rs; use its production optics readback.
include!("topbar_fillet_test_oracle.rs");
include!("topbar_profile_gpu_tests.rs");

// Straight L4 bottom roll in raster coordinates (+y outward). Receiver z
// and xy use pixel units, including the distance to the finite lamp plane.
#[derive(Clone, Copy)]
struct LampRoll {
    bottom: f64,
    width: f64,
    gap: f64,
}

impl LampRoll {
    fn at(self, y: f64) -> (f64, f64, f64) {
        if self.width == 0.0 { return (0.0, 1.0, self.gap); }
        let t = ((y - self.bottom) / self.width + 1.0).clamp(0.0, 1.0);
        let z = (1.0 - t.powi(4)).sqrt().sqrt();
        let norm = t.powi(3).hypot(z.powi(3));
        (t.powi(3) / norm, z.powi(3) / norm, self.gap + self.width * (1.0 - z))
    }

    // Integrate over the covered receiver strip, splitting only at the true
    // bevel boundary. Fine midpoint quadrature is independent of GPU shells.
    fn pixel(self, row: u32, eval: impl Fn(f64, f64, f64, f64) -> f64) -> f64 {
        let lo = f64::from(row);
        let hi = (lo + 1.0).min(self.bottom);
        if hi <= lo { return 0.0; }
        let split = (self.bottom - self.width).clamp(lo, hi);
        [(lo, split, 16), (split, hi, 128)].into_iter().map(|(a, b, n)| {
            if b <= a { return 0.0; }
            let dy = (b - a) / f64::from(n);
            (0..n).map(|j| {
                let y = a + (f64::from(j) + 0.5) * dy;
                let (ny, nz, gap) = self.at(y);
                dy * eval(y, ny, nz, gap)
            }).sum::<f64>()
        }).sum()
    }
}

fn lamp_fresnel(c: f64) -> f64 { 1.0 + 24.0 * (1.0 - c).powi(5) }

// Direct directional BRDF times the solid angle of an emitter area element.
// Each source point must actually be above the receiver horizon (n·l > 0).
// The renderer's strength convention is normalized by dielectric F0=0.04.
fn lamp_ggx(dx: f64, dy: f64, dz: f64, ny: f64, nz: f64, alpha2: f64) -> f64 {
    let dist = dx.hypot(dy).hypot(dz);
    let ni = (ny * dy + nz * dz) / dist;
    if ni <= 0.0 { return 0.0; }
    let h_len = (2.0 + 2.0 * dz / dist).sqrt();
    let nh = (ni + nz) / h_len;
    let smith = |c: f64| 2.0 * c / (c + (alpha2 + (1.0 - alpha2) * c * c).sqrt());
    let d = alpha2 / (std::f64::consts::PI * (1.0 - (1.0 - alpha2) * nh * nh).powi(2));
    lamp_fresnel(h_len * 0.5) * d * smith(ni) * smith(nz) / (4.0 * nz) * dz / dist.powi(3)
}

fn tab_polygon(tab: UiLight) -> [[f64; 2]; 4] {
    tab.trapezoid_corners().unwrap().map(|p| p.map(f64::from))
}

fn tab_inside(polygon: [[f64; 2]; 4], [x, y]: [f64; 2]) -> bool {
    (0..4).all(|i| {
        let [ax, ay] = polygon[i];
        let [bx, by] = polygon[(i + 1) % 4];
        (bx - ax) * (y - ay) >= (by - ay) * (x - ax)
    })
}

fn tab_samples(tab: UiLight) -> Vec<[f64; 3]> {
    let polygon = tab_polygon(tab);
    let contour = TabContour::new(polygon, f64::from(tab.trapezoid_corner_radius()));
    let [tl, tr, br, bl] = polygon;
    const NY: u32 = 48;
    const NX: u32 = 256;
    let dy = (bl[1] - tl[1]) / f64::from(NY);
    (0..NY).flat_map(|j| {
        let t = (f64::from(j) + 0.5) / f64::from(NY);
        let left = tl[0] + t * (bl[0] - tl[0]);
        let right = tr[0] + t * (br[0] - tr[0]);
        let dx = (right - left) / f64::from(NX);
        (0..NX).map(move |i| [left + (f64::from(i) + 0.5) * dx,
            tl[1] + t * (bl[1] - tl[1]), f64::from(tab.power) * dx * dy])
    }).filter(|&[x, y, _]| contour.radius == 0.0 || contour.distance([x, y]) <= 0.0).collect()
}

fn tab_rough_at(source: &[[f64; 3]], x: f64, y: f64, ny: f64, nz: f64, dz: f64, a2: f64) -> f64 {
    source.iter().map(|&[sx, sy, area]| area * lamp_ggx(sx - x, sy - y, dz, ny, nz, a2)).sum()
}

fn tab_lamp_reference(roll: LampRoll, tab: UiLight, source: &[[f64; 3]], x: u32, y: u32, rough: f64) -> f64 {
    let x = f64::from(x) + 0.5;
    let polygon = tab_polygon(tab);
    let contour = TabContour::new(polygon, f64::from(tab.trapezoid_corner_radius()));
    let a2 = rough.powi(4);
    roll.pixel(y, |y, ny, nz, dz| {
        if a2 == 0.0 {
            // Orthographic view, so a delta reflection hits at one point.
            let rz = 2.0 * nz * nz - 1.0;
            if rz <= 0.0 { return 0.0; }
            let hit = [x, y + dz * (2.0 * nz * ny) / rz];
            let inside = if contour.radius == 0.0 { tab_inside(polygon, hit) } else { contour.distance(hit) <= 0.0 };
            return if inside { f64::from(tab.power) * lamp_fresnel(nz) } else { 0.0 };
        }
        tab_rough_at(source, x, y, ny, nz, dz, a2)
    })
}

fn assert_lamp_relative(actual: f64, expected: f64, rel: f64, label: &str) {
    assert!(expected > 0.0 && (actual - expected).abs() <= rel * expected,
        "{label}: linear GPU {actual:.8}, directional reference {expected:.8} (±{:.0}%)", 100.0 * rel);
}

#[test]
#[ignore = "explicit headless readback on a hardware Vulkan GPU"]
fn finite_tab_lamp_glint_on_topbar_bevel() {
    const WIDTH: u32 = 384;
    const HEIGHT: u32 = 240;
    const X: u32 = 171;
    const BOTTOM: f64 = 91.0;
    const EDGE: f64 = 0.005;
    const ROUGH: f64 = 0.2;
    let viewport = [WIDTH as f32, HEIGHT as f32];
    let pixel = |x, y| (y * WIDTH + x) as usize;
    let rgb = |frame: &Frame, x, y| -> [f32; 3] { frame.reflected[pixel(x, y)][..3].try_into().unwrap() };
    let (adapter, mut r, errors) = lens_hardware_fixture(FORMAT);
    eprintln!("LENS tab adapter={}", adapter.get_info().name);
    r.resize(WIDTH, HEIGHT).unwrap();
    let probe = Probe::new(&r);
    r.set_composer_visible(false);
    r.set_glass_panels(None, Some(GlassSurface {
        x: 117.0, y: 0.0, width: WIDTH as f32 - 117.0, height: BOTTOM as f32,
        viewport_width: viewport[0], viewport_height: viewport[1], corner_radius: 0.0,
    })).unwrap();
    for (c, v) in [
        (Control::Glass, 1.0), (Control::GlassBrightness, 1.0),
        (Control::EdgeWidth, EDGE as f32), (Control::ReflectionStrength, 0.0),
        (Control::ReflectionRoughness, ROUGH as f32), (Control::BackgroundBlur, 0.0),
        (Control::Opacity, 0.0), (Control::AntiAlias, 0.0),
        (Control::Sharpen, 0.0), (Control::Exposure, 0.0),
    ] { edit(&mut r, c, v); }
    assert!(r.update_media_background(1, 1, 1, 1, &[0, 0, 0, 255]).unwrap());

    let tab = UiLight::topbar_tab(171.5, [0.0, BOTTOM as f32], viewport, 88.0).unwrap();
    check_authored_tab(tab);
    let short_tab = UiLight::topbar_tab(171.5, [0.0, 4.0], viewport, 88.0).unwrap();
    let [tl, _, br, _] = tab_polygon(short_tab);
    assert!((f64::from(short_tab.trapezoid_corner_radius()) - 0.18 * (br[1] - tl[1])).abs() < 1e-6);
    let off = probe.draw(&mut r, "black topbar, no tab light");
    let cloned_tab = UiLight { id: 42, ..tab };
    assert_eq!(cloned_tab.trapezoid_corner_radius(), tab.trapezoid_corner_radius());
    r.set_ui_lights(&[cloned_tab]).unwrap();
    // Avoid the media resolve's linear clamp in direct coverage readback.
    const CORE_EV: f32 = -4.0;
    edit(&mut r, Control::Exposure, CORE_EV);
    let core = probe.draw(&mut r, "production tab XY and radiance, direct core only");
    edit(&mut r, Control::Exposure, 0.0);
    no_reflection(&off, "no lamp");
    no_reflection(&core, "strength zero");
    assert_eq!(core.hdr, off.hdr, "foreground tab entered the optics buffer");
    assert_eq!(tab_polygon(tab), [[147.5, 85.5], [195.5, 85.5], [211.5, 91.0], [131.5, 91.0]]);
    assert_filled_tab(tab, true, |x, y| linear_pixel(&core, WIDTH, x, y)[2] / (tab.power * CORE_EV.exp2()));
    // Keep a separate planar fixture at the common lamp plane for the
    // directional GGX and mirror oracles below. Flush roll is tested in the
    // measured profile, where the mount height depends on the receiver.
    let planar_center = [tab.center[0], tab.center[1] - 15.0];
    let tab = UiLight { center: planar_center, ..tab };
    let cloned_tab = UiLight { center: planar_center, ..cloned_tab };

    let roll = LampRoll { bottom: BOTTOM, width: EDGE * f64::from(HEIGHT), gap: 0.20 * f64::from(HEIGHT) };
    // A lower roll points out of the bar, toward larger raster y. Put the
    // source in that half-space to isolate a genuine, visible narrow glint.
    // The production flush lamp is checked separately at its real placement.
    let exterior_tab = UiLight { id: 42, center: [tab.center[0], BOTTOM as f32 + 10.0],
        shape: UiLightShape::Trapezoid { top_width: 48.0, bottom_width: 80.0, height: 12.0 }, ..tab };
    r.set_ui_lights(&[exterior_tab]).unwrap();
    edit(&mut r, Control::ReflectionStrength, 1.0);
    let lit = probe.draw(&mut r, "finite source in the outward roll's mirror path");
    let samples = tab_samples(exterior_tab);
    let reference = |y, rough| tab_lamp_reference(roll, exterior_tab, &samples, X, y, rough);
    let y = (88..91).max_by(|a, b| reference(*a, 0.0).total_cmp(&reference(*b, 0.0))).unwrap();
    let hit = pixel(X, y);
    let blue = rgb(&lit, X, y)[2];
    let expected_rough = reference(y, ROUGH);
    eprintln!("LENS narrow peak row={y}: GPU={blue:.6}, oracle={expected_rough:.6}");
    assert_lamp_relative(f64::from(blue), expected_rough, 0.25, "narrow off-core glint");
    assert!(lit.rgba[4 * hit + 2] > off.rgba[4 * hit + 2]);
    assert_eq!(lit.guide[hit], off.guide[hit]);
    let [nx, ny, depth, id] = lit.guide[hit];
    assert_eq!(id, 3003.0);
    let (expected_ny, _, gap) = roll.at(f64::from(y) + 0.5);
    let expected_z = 0.495 - gap / f64::from(HEIGHT);
    assert!((f64::from(depth) - (2.5 - expected_z)).abs() < 2.0e-6, "rolled guide Z: {depth}");
    assert!(nx.abs() < 1.0e-5 && (f64::from(ny) + expected_ny).abs() < 2.0e-4, "roll normal: [{nx}, {ny}]");
    close_rgb(rgb(&lit, X, y), tab.color.map(|c| c * blue), 0.001 * blue, "lamp chromaticity");
    check_additive_hdr(&lit, &off);
    let outside = pixel(X, 92);
    assert_eq!(lit.guide[outside][3], 0.0);
    assert_eq!(lit.hdr[outside], off.hdr[outside]);
    assert_eq!(lit.rgba[4 * outside..4 * outside + 4], off.rgba[4 * outside..4 * outside + 4]);

    let core_y = 73;
    r.set_ui_lights(&[tab]).unwrap();
    let mounted = probe.draw(&mut r, "mounted tab lights its own topbar");
    let mounted_blue = rgb(&mounted, X, core_y)[2];
    assert!(mounted_blue > 0.1);
    // Same nominal source and common UI plane (the 64 px stand-off reaches
    // the 48 px plane cap here). Compare rough lobes where the tips changed,
    // and use a straight span and filled interior as controls.
    let sharp_tab = UiLight {
        shape: UiLightShape::Trapezoid { top_width: 48.0, bottom_width: 80.0, height: 5.5 },
        ..cloned_tab
    };
    assert_eq!(tab_polygon(sharp_tab), tab_polygon(tab));
    assert_eq!(sharp_tab.trapezoid_corner_radius(), 0.0);
    r.set_ui_lights(&[sharp_tab]).unwrap();
    let sharp_rough = probe.draw(&mut r, "matched sharp control on the flat face");
    r.set_ui_lights(&[tab]).unwrap();
    let round_source = tab_samples(tab);
    let sharp_source = tab_samples(sharp_tab);
    for (x, y) in [(133, 75), (209, 75)] {
        let a = f64::from(rgb(&mounted, x, y)[2]);
        let b = f64::from(rgb(&sharp_rough, x, y)[2]);
        let ar = tab_lamp_reference(roll, tab, &round_source, x, y, ROUGH);
        let br = tab_lamp_reference(roll, sharp_tab, &sharp_source, x, y, ROUGH);
        eprintln!("TOPBAR rough corner ({x},{y}) rounded={a:.6}/{ar:.6}, sharp={b:.6}/{br:.6}");
        assert_lamp_relative(a, ar, 0.12, "rounded flat GGX corner");
        assert!(br - ar > 0.03 * f64::from(tab.power), "probe misses the rough corner change");
        assert_lamp_relative(b - a, br - ar, 0.25, "rough GGX flux removed by the fillet");
    }
    for (x, y) in [(X, 70), (X, core_y)] {
        assert!((rgb(&mounted, x, y)[2] - rgb(&sharp_rough, x, y)[2]).abs() < 0.002);
    }
    let target = crate::appearance::UI_TARGETS.iter().position(|(id, _)| *id == tab.id).unwrap();
    edit(&mut r, Control::Target, target as f32);
    edit(&mut r, Control::UiBrightness, 0.0);
    let dark = probe.draw(&mut r, "tab power override zero");
    assert_eq!(dark.bytes, off.bytes, "zero power left a core or glint");
    edit(&mut r, Control::UiBrightness, 0.5);
    edit(&mut r, Control::UiGreen, 0.5);
    edit(&mut r, Control::UiBlue, 0.25);
    let gain = [1.0, 0.5, 0.25].map(pion_ui::color::srgb_to_linear);
    let expected = std::array::from_fn(|i| tab.color[i] * gain[i] * mounted_blue * 0.5);
    let edited = probe.draw(&mut r, "live tab RGB and power overrides");
    close_rgb(rgb(&edited, X, core_y), expected, mounted_blue * 0.001, "live lamp overrides");
    let new_x = X + 96;
    let translated = |light: UiLight| UiLight { center: [new_x as f32 + 0.5, light.center[1]], ..light };
    r.set_ui_lights(&[translated(tab)]).unwrap();
    let moved = probe.draw(&mut r, "translated tab reflection with overrides retained");
    close_rgb(rgb(&moved, new_x, core_y), expected, mounted_blue * 0.001, "translated tab reflection");
    // At this viewport the raised flat mount reaches the common UI plane.
    // A rough finite lamp has a small physical tail at the old core after
    // translation. Compare both symmetric probes to the angular area integral.
    let tail_ref = tab_lamp_reference(roll, tab, &tab_samples(tab), new_x, core_y, ROUGH);
    assert!(tail_ref < 0.001 * f64::from(mounted_blue));
    for (sample, scale) in [(rgb(&mounted, new_x, core_y), [1.0; 3]),
        (rgb(&moved, X, core_y), gain.map(|v| 0.5 * v))] {
        for i in 0..3 {
            assert_lamp_relative(f64::from(sample[i]), tail_ref * f64::from(tab.color[i] * scale[i]),
                0.12, "translated finite tail");
        }
    }
    edit(&mut r, Control::Target, 0.0);
    edit(&mut r, Control::ReflectionStrength, 0.0);
    r.set_ui_lights(&[translated(tab)]).unwrap();
    edit(&mut r, Control::Exposure, CORE_EV);
    let moved_core = probe.draw(&mut r, "moved foreground core with overrides retained");
    assert_eq!(linear_pixel(&moved_core, WIDTH, X, core_y), [0.0; 3]);
    close_rgb(linear_pixel(&moved_core, WIDTH, new_x, core_y),
        std::array::from_fn(|i| tab.color[i] * gain[i] * tab.power * 0.5 * CORE_EV.exp2()), 0.002, "translated core");
    edit(&mut r, Control::Exposure, 0.0);
    edit(&mut r, Control::ReflectionStrength, 1.0);
    edit(&mut r, Control::Target, target as f32);
    edit(&mut r, Control::Defaults, 0.0);
    edit(&mut r, Control::Target, 0.0);
    edit(&mut r, Control::ReflectionRoughness, 0.0);
    r.set_ui_lights(&[exterior_tab]).unwrap();
    let mirror = probe.draw(&mut r, "sharp mirror hits finite polygon");
    // The ideal mirror hit occupies only a fraction of this narrow roll
    // pixel. The GPU's finite aperture and receiver sampling reconstruct
    // that discontinuity differently; check the supported row here.
    assert!(reference(y, 0.0) > 0.0 && rgb(&mirror, X, y)[2] > 0.0);
    let neighbor = y - 1;
    assert_eq!(reference(neighbor, 0.0), 0.0);
    assert_eq!(rgb(&mirror, X, neighbor), [0.0; 3]);
    r.set_ui_lights(&[tab]).unwrap();
    let miss = probe.draw(&mut r, "inboard tab leaves no bright outer-lip image");
    // The planar fixture has no exact mirror hit in this row. Allow the
    // small reconstruction fringe of the aperture at the finite edge.
    assert!(rgb(&miss, X, y)[2] < 0.001);
    // Reflection still uses the compute aperture, independently of display AA.
    assert_filled_tab(tab, false, |x, y| rgb(&miss, x, y)[2] / tab.power);

    let flat_tab = UiLight { center: [tab.center[0], 50.0], ..exterior_tab };
    r.set_ui_lights(&[flat_tab]).unwrap();
    let flat = probe.draw(&mut r, "filled trapezoid delta on flat glass");
    assert_filled_tab(flat_tab, false, |x, y| rgb(&flat, x, y)[2] / tab.power);
    edit(&mut r, Control::ReflectionRoughness, 0.2);
    let flat_rough = probe.draw(&mut r, "trapezoid GGX on flat glass");
    let flat_source = tab_samples(flat_tab);
    for (x, y) in [(X + 32, 46), (X, 50), (X + 32, 54)] {
        let expected = tab_lamp_reference(roll, flat_tab, &flat_source, x, y, 0.2);
        assert_lamp_relative(f64::from(rgb(&flat_rough, x, y)[2]), expected, 0.08, "flat GGX");
    }

    edit(&mut r, Control::ReflectionRoughness, ROUGH as f32);
    r.set_ui_lights(&[exterior_tab]).unwrap();
    // The registered attachment is disjoint from the receiver's footprint,
    // but the rising segment enters it before reaching the emitter plane.
    let blocker = GlassSurface {
        x: tab.center[0] - 64.0, y: 91.0, width: 128.0, height: 84.0, corner_radius: 0.0,
        viewport_width: viewport[0], viewport_height: viewport[1],
    };
    r.set_ui_materials(UiMaterialSnapshot { glass: Some(blocker), emission: None }).unwrap();
    let shadow = probe.draw(&mut r, "attachment intersects receiver-to-lamp segment");
    assert_eq!(shadow.guide[hit], lit.guide[hit]);
    assert_eq!(shadow.guide[pixel(X, 110)][3], 3001.0);
    assert_eq!(rgb(&shadow, X, y), [0.0; 3], "lamp glint through blocker");
    r.set_ui_materials(UiMaterialSnapshot {
        glass: Some(GlassSurface { x: 260.0, ..blocker }), emission: None,
    }).unwrap();
    let unblocked = probe.draw(&mut r, "attachment moved out of the light segment");
    assert_eq!(rgb(&unblocked, X, y), rgb(&lit, X, y));
    r.set_ui_materials(Default::default()).unwrap();
    r.set_ui_lights(&[]).unwrap();
    assert!(probe.draw(&mut r, "tab removed").bytes == off.bytes, "stale lamp contribution");
    // Exercise the full F12 multiplier on a non-black transmission source.
    assert!(r.update_media_background(1, 2, 1, 1, &[128, 128, 128, 255]).unwrap());
    let no_tab = probe.draw(&mut r, "gray media, no tab");
    r.set_ui_lights(&[tab]).unwrap();
    let unity = probe.draw(&mut r, "gray media, authored tab power");
    edit(&mut r, Control::Target, target as f32);
    edit(&mut r, Control::UiBrightness, 4.0);
    let boosted = probe.draw(&mut r, "gray media, 4x tab gain");
    let i = pixel(X, core_y);
    let lamp_r = |f: &Frame| f.reflected[i][0] - no_tab.reflected[i][0];
    let transmission = |f: &Frame| f.hdr[i][0] - f.reflected[i][0];
    assert!(lamp_r(&unity) > 0.1 && transmission(&no_tab) > 0.1);
    assert_lamp_relative(lamp_r(&boosted).into(), (4.0 * lamp_r(&unity)).into(), 0.002, "F12 max gain on R.r");
    for frame in [&unity, &boosted] {
        assert!((transmission(frame) - transmission(&no_tab)).abs() < 0.02, "F12 changed T.r");
    }
    edit(&mut r, Control::UiBrightness, 0.0);
    assert_eq!(probe.draw(&mut r, "finished tab at zero gain").bytes, no_tab.bytes);
    edit(&mut r, Control::Defaults, 0.0);
    edit(&mut r, Control::Target, 0.0);
    assert!(r.update_media_background(1, 3, 1, 1, &[0, 0, 0, 255]).unwrap());
    check_tab_thin_phase(&mut r);
    finish_hardware_fixture(&r, &errors);
}

fn check_tab_thin_phase(r: &mut Renderer) {
    const W: u32 = 128;
    const H: u32 = 64;
    const X: u32 = 64;
    const EDGE: f64 = 0.004;
    const ROUGH: f64 = 0.25;
    let viewport = [W as f32, H as f32];
    r.resize(W, H).unwrap();
    let probe = Probe::new(r);
    edit(r, Control::EdgeWidth, EDGE as f32); // 0.256 raster pixel across the L4 roll.
    edit(r, Control::ReflectionRoughness, ROUGH as f32);
    let mut range = [f64::INFINITY, 0.0_f64];
    for phase in [0.02_f32, 0.12, 0.34, 0.49, 0.51, 0.63, 0.77, 0.93, 1.02] {
        let bottom = 32.0 + phase;
        r.set_glass_panels(None, Some(GlassSurface {
            x: 20.0, y: 0.0, width: 108.0, height: bottom,
            viewport_width: viewport[0], viewport_height: viewport[1], corner_radius: 0.0,
        })).unwrap();
        // Put the whole source ahead of the outward mirror path. A lower
        // edge at bottom + 15 places the upper edge 3 px beyond the glass.
        let tab = UiLight { id: 42, center: [64.5, bottom + 9.0], viewport, color: [0.30,0.80,1.0], power: 2.70,
            shape: UiLightShape::Trapezoid { top_width: 48.0, bottom_width: 80.0, height: 12.0 } };
        let roll = LampRoll { bottom: f64::from(bottom), width: EDGE * f64::from(H), gap: 0.20 * f64::from(H) };
        let samples = tab_samples(tab);
        r.set_ui_lights(&[tab]).unwrap();
        edit(r, Control::ReflectionStrength, 0.0);
        let core = probe.draw(r, "subpixel roll, exterior source core only");
        edit(r, Control::ReflectionStrength, 1.0);
        let frame = probe.draw(r, "subpixel roll with finite lamp in its path");
        let cell = |y| (y * W + X) as usize;
        let center = frame.guide[cell(32)];
        assert_eq!(center[3], if phase < 0.5 { 0.0 } else { 3003.0 });
        if phase > 0.756 { assert_eq!(center[..2], [0.0; 2]); }
        assert_eq!(frame.reflected[cell(34)][2], 0.0, "lamp R leaked beyond covered footprint");
        let flat = LampRoll { bottom: roll.bottom - roll.width, width: 0.0, gap: roll.gap };
        let mut sum = 0.0;
        let mut target = 0.0;
        let mut row_masses = [[0.0; 2]; 3];
        for y in 31..=33 {
            assert_eq!(linear_pixel(&core, W, X, y), [0.0; 3]);
            // Subtract only the covered planar strip. The planar tail has
            // phase-dependent mass in these three rows; the bevel integral
            // is translation invariant because the emitter moves with it.
            let planar = flat.pixel(y, |y, _, _, dz| {
                tab_rough_at(&samples, f64::from(X) + 0.5, y, 0.0, 1.0, dz, ROUGH.powi(4))
            });
            let expected = tab_lamp_reference(roll, tab, &samples, X, y, ROUGH) - planar;
            let actual = f64::from(frame.reflected[cell(y)][2]) - planar;
            eprintln!("LENS thin phase={phase:.2} row={y} bevel={actual:.7}/{expected:.7} planar={planar:.7}");
            sum += actual;
            target += expected;
            row_masses[(y - 31) as usize] = [actual, expected];
        }
        assert_lamp_relative(sum, target, 0.15, "thin-edge phase energy");
        if phase == 0.12 {
            // The roll crosses the row boundary here. Test the distribution
            // as a share of total mass: shell midpoints can move some energy
            // between the two pixels, but neither may lose the glint.
            for [actual, expected] in &row_masses[..2] {
                assert!(*actual > 0.0 && (actual / sum - expected / target).abs() < 0.25,
                    "split thin-edge glint: {row_masses:?}");
            }
        }
        range = [range[0].min(sum), range[1].max(sum)];
    }
    eprintln!("LENS thin phase energy range={range:.6?}");
    assert!(range[1] / range[0] < 1.15, "subpixel shift changed reflected lamp energy");
}
