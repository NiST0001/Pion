use super::*;
use crate::scene::{GLASS_FRONT_Z, GLASS_FULL_THICKNESS, glass_shape::{chamfered_projected, projected}};
use std::f32::consts::FRAC_1_SQRT_2;

// One source plane for every receiver. Only the registered owner's front goes here.
fn mounted_plane(front: f32, lamp: GpuUiLight) -> f32 {
    let rise = (-lamp.shape[1]).min(0.5 * (UI_EMITTER_PLANE_Z - front).max(0.));
    UI_EMITTER_PLANE_Z.min(front + rise)
}

#[test]
fn composer_corner_packs_only_standoff_through_clip_and_fade() {
    let end = [120., 80.];
    let stroke = 1.8;
    let clip = [100., 80., 118., 100.]; // partial AABB cut, same two capsule endpoints
    for (h, rise_px) in [(720., 72.), (1080., 108.), (1440., 120.)] {
        let lamp = UiLight { id: 12_640, center: [100., 100.], viewport: [1920., h],
            color: [1., 0.23, 0.025], power: 1.65, shape: UiLightShape::ComposerCorner { end, stroke, clip: None } };
        let regular = UiLight { shape: UiLightShape::Segment { end, stroke }, ..lamp };
        let pack = |l: UiLight| l.clipped_to(clip).unwrap().gpu().unwrap();
        let (g, card) = (pack(lamp), pack(regular)); // Same ID and XY; only the authored mount decides.
        assert_eq!(std::mem::size_of::<GpuUiLight>(), 64);
        assert_eq!(g.shape, [2., -120. / h, stroke / h, h.recip()]);
        assert_eq!(card.shape[1], 0.);
        assert_eq!((g.position, g.params, g.color), (card.position, card.params, card.color));
        assert_eq!(g.color, [1., 0.23, 0.025, 1.65]);
        assert_eq!(g.position, lamp.gpu().unwrap().position);
        assert_ne!(g.params, lamp.gpu().unwrap().params);
        assert!(lamp.clipped_to([101., 81., 102., 82.]).is_none()); // disjoint inside the capsule AABB
        assert!(!g.same_lit_geometry(&card));
        let faded = pack(UiLight { power: 0.2, ..lamp });
        assert!(g.same_lit_geometry(&faded));
        assert_eq!(faded.color[3], 0.2);
        assert!(!pack(UiLight { power: 0., ..lamp }).optical_enabled());
        assert_eq!(g.regular_color_bounds().unwrap(), card.regular_color_bounds().unwrap());
        let spans = UiLightSpans::from_gpu(&[g], true);
        assert_eq!(spans.receiver_count_plus_one, 2);
        assert_ne!(spans.bounds[0], UiLightSpans::EMPTY);
        assert_eq!(spans.bounds[1], UiLightSpans::EMPTY);
        assert!(((mounted_plane(GLASS_FRONT_Z, g) - GLASS_FRONT_Z) * h - rise_px).abs() < 0.001);
        assert_eq!(mounted_plane(UI_EMITTER_PLANE_Z + 0.02, g), UI_EMITTER_PLANE_Z);
    }
}

// Strip comments/spacing so formatting does not change these cross-language bindings.
fn compact(source: &str) -> String {
    source.lines().flat_map(|line| line.split("//").next().unwrap().split_ascii_whitespace()).collect()
}

#[test]
fn composer_mount_shader_uses_owner_front_and_uniform_profile() {
    let lens = compact(include_str!("shaders/lens_lights.wgsl"));
    let plane = lens.split_once("fnlens_composer_corner_plane(").unwrap().1.split("fn").next().unwrap();
    let optics = compact(include_str!("shaders/lens_optics.wgsl"));
    let seat = optics.find("lens_composer_front_z=p.a.z+p.b.z;").unwrap();
    assert!(optics[..seat].ends_with("if(slot==0u&&ui_style.appearances[0].extra.z==1.0){"));
    assert!(optics[..seat].contains("if(!lens_registered(p,slot)){continue;}"));
    assert!(optics[seat..].contains("letlocal=xy-p.a.xy;"));
    assert!(plane.contains("lens_corner_mount_plane(light,lens_composer_front_z)"));
    let mount = compact(include_str!("shaders/lens_mount.wgsl"));
    let rise = "min(-light.shape.y,0.5*max(UI_EMITTER_PLANE_Z-front,0.0))";
    assert!(mount.contains(&format!("letrise={rise};returnmin(UI_EMITTER_PLANE_Z,front+rise);")));
    assert!(lens.contains("lens_composer_corner_plane(light)"));
    assert!(compact(include_str!("shaders/lens_area.wgsl")).contains("light.shape.y<=0.0){return1.0;}"));
    assert!(compact(include_str!("shaders/ui_material.wgsl")).contains(&format!("constUI_EMITTER_PLANE_Z:f32={UI_EMITTER_PLANE_Z};")));
}

fn corner(h: f32) -> UiLight {
    // Top-left cut of the measured 640 × 140 shell at (400,300), native 1:1.
    UiLight { id: 12_640, center: [400., 320.], viewport: [1920., h], color: [1., 0.23, 0.025], power: 1.65,
        shape: UiLightShape::ComposerCorner { end: [420., 300.], stroke: 1.8, clip: None } }
}

#[test]
fn composer_bracket_intercepts_an_off_core_bevel_ray() {
    for h in [720., 1440.] {
        let lamp = corner(h).clipped_to([400., 300., 1040., 440.]).unwrap().gpu().unwrap();
        let half = [320., 70., 0.5 * GLASS_FULL_THICKNESS * h];
        let edge = crate::panel::PanelValues::default().glass_edge_width * h;
        let radius = 0.5 * lamp.shape[2] * h;
        // Scan the true L4 roll along the inward normal to the 20px chamfer's
        // midpoint. Rays stay in this meridian, so signed offsets from the
        // capsule axis at the source plane are exact finite-capsule hit tests.
        let mut best: Option<(f32, f32, f32)> = None;
        for i in 1..513 {
            let inset = edge * (i as f32 / 513.);
            if inset <= radius + FRAC_1_SQRT_2 { continue; } // even the nearest pixel corner clears the direct core
            let m = 10. + inset * FRAC_1_SQRT_2;
            let (outside, z) = chamfered_projected([m - half[0], half[1] - m], half, 20., edge);
            if outside > 0. || !(half[2] - edge < z && z < half[2]) { continue; }
            // lens_face: the unnormalized meridional normal is (q³,v³).
            let q = 1. - inset / edge;
            let v = (z - (half[2] - edge)) / edge;
            let slope = (q / v).powi(3);
            if !(0. < slope && slope < 1.) { continue; } // reflect(-Z,n).z must be positive
            let offset = |plane| inset - ((plane - GLASS_FRONT_Z) * h + (half[2] - z)) * 2. * slope / (1. - slope * slope);
            let new = offset(mounted_plane(GLASS_FRONT_Z, lamp));
            let old = offset(UI_EMITTER_PLANE_Z);
            if new.abs() < radius && old.abs() > radius && best.is_none_or(|(_, b, _)| new.abs() < b.abs()) {
                best = Some((inset, new, old));
            }
        }
        let (inset, new, old) = best.unwrap_or_else(|| panic!("no mounted-only off-core bevel hit at H={h}"));
        eprintln!("H={h} inset={inset:.3}px signed offsets mounted/shared={new:.3}/{old:.3}px radius={radius:.3}px");
    }
}

// Independent near-normal GGX area integral in the packed capsule's axial
// frame. Real end caps and packed mask; the transverse sampling follows each
// chord (avoids aliasing the 1.8px diagonal stroke on a square sample grid).
fn flat_corner_rgb(lamp: GpuUiLight, p: [f32; 2], gap: f32, rough: f32, strength: f32) -> [f32; 3] {
    let [ax, ay, bx, by] = lamp.position.map(f64::from);
    let [px, py] = p.map(f64::from);
    let [lx, ly, hx, hy] = lamp.params.map(f64::from);
    let span = (bx - ax).hypot(by - ay);
    let (ex, ey) = ((bx - ax) / span, (by - ay) / span);
    let radius = 0.5 * f64::from(lamp.shape[2]);
    let dz = f64::from(gap);
    let alpha2 = f64::from(rough).powi(4);
    let jacobian = 0.25 / (dz * dz);
    let width2 = alpha2 / jacobian;
    let du = (span + 2. * radius) / 512.;
    let mut mass = 0.;
    let mut contact2 = f64::INFINITY;
    for i in 0..512 {
        let u = (i as f64 + 0.5) * du - radius;
        let half = (radius * radius - (u - u.clamp(0., span)).powi(2)).sqrt();
        let dv = 2. * half / 32.;
        for j in 0..32 {
            let v = (j as f64 + 0.5) * dv - half;
            let (x, y) = (ax + u * ex - v * ey, ay + u * ey + v * ex);
            if x < lx || x > hx || y < ly || y > hy { continue; }
            let d2 = (x - px).powi(2) + (y - py).powi(2);
            contact2 = contact2.min(d2);
            mass += dv * width2 / (d2 + width2).powi(2);
        }
    }
    assert!(contact2.is_finite());
    mass *= du / std::f64::consts::PI;
    // lens_lamp_visible_gain at the nearest sampled contact, specialized to
    // n=v=+Z, unit stretch, full rough_mix and support. No direct-core term.
    let distance = dz.hypot(contact2.sqrt());
    let ni = dz / distance;
    let half_z = distance + dz;
    let actual = contact2 / half_z.powi(2) + alpha2;
    let approx = (contact2 + width2) * jacobian;
    let adjust = (ni / half_z.powi(2)) / jacobian * (approx / actual).powi(2);
    let smith = 2. * ni / (ni + (alpha2 + (1. - alpha2) * ni * ni).sqrt());
    let f_over_f0 = 1. + 24. * (1. - half_z / half_z.hypot(contact2.sqrt())).powi(5);
    let gain = f_over_f0 * (mass * smith * adjust).min(1.) * f64::from(strength) * f64::from(lamp.color[3]);
    std::array::from_fn(|i| (gain * f64::from(lamp.color[i])) as f32)
}

#[test]
fn composer_corner_lights_flat_face_and_exposed_chat_outside_core() {
    let global = crate::panel::PanelValues::default();
    // The 3000 override in renderer_settings.rs::resolve_element_values; the
    // rounded chat surface inherits global. Keep the fixture at the defaults.
    let preset = compact(include_str!("renderer_settings.rs"));
    assert!(preset.contains("base.reflection_strength=0.14;") && preset.contains("base.reflection_roughness=0.18;"));
    for h in [720., 1080., 1440.] {
        let lamp = corner(h);
        let pack = |l: UiLight, left| l.clipped_to([left, 300., 1040., 440.]).unwrap().gpu().unwrap();
        let lit = pack(lamp, 400.);
        let off = pack(UiLight { power: 0., ..lamp }, 400.);
        let clipped = pack(lamp, 410.);
        let shared_gap = UI_EMITTER_PLANE_Z - GLASS_FRONT_Z;
        let gap = mounted_plane(GLASS_FRONT_Z, lit) - GLASS_FRONT_Z;
        let edge = global.glass_edge_width * h;
        let half = [320., 70., 0.5 * GLASS_FULL_THICKNESS * h];
        let face = |m| chamfered_projected([m - half[0], half[1] - m], half, 20., edge);
        // First whole flat diagonal pixel at this roll width; exposed bubble
        // sample is wholly outside 3000. Both fronts = GLASS_FRONT_Z, so the
        // ascending rays clear both owners. The lamp Z is independent of slot.
        let flat = (10. + edge * FRAC_1_SQRT_2).ceil() + 0.5;
        assert_eq!(face(flat - 0.5), (0., half[2]));
        assert!(face(9.).0 > 0.);
        assert_eq!(projected([9., -9.], [96., 32., half[2]], 12., edge), (0., half[2]));
        for (margin, rough, strength) in [(flat, 0.18, 0.14), (8.5, global.reflection_roughness, global.reflection_strength)] {
            let inset = (2. * margin - 20.) * FRAC_1_SQRT_2;
            assert!(inset.abs() > 0.5 * lit.shape[2] * h + FRAC_1_SQRT_2);
            assert!(2. * gap * rough * rough * h > 0.56419); // aperture at native 1:1
            let p = [0.8 + (400. + margin - lamp.viewport[0]) / h, 0.5 - (300. + margin) / h];
            let reflect = |l, dz, s| flat_corner_rgb(l, p, dz, rough, s);
            let rgb = reflect(lit, gap, strength);
            let old = reflect(lit, shared_gap, strength)[0];
            let cut = reflect(clipped, gap, strength)[0];
            assert!(rgb[0] > rgb[1] && rgb[1] > rgb[2] && rgb[2] > 0.);
            assert_eq!(reflect(off, gap, strength), [0.; 3]);
            assert_eq!(reflect(lit, gap, 0.), [0.; 3]);
            assert!((0.25..0.75).contains(&(cut / rgb[0])));
            // Neutral unsaturated SDR, EV0, local lamp-off display-linear .04;
            // resolve preserves R in both coating endpoints. All direct coverage = 0.
            let code = |r| (255. * pion_ui::color::linear_to_srgb(0.04 + r)).round() as i32;
            assert!(code(rgb[0]) - code(0.) >= 3);
            if h == 1080. && margin == flat {
                assert!(rgb[0] >= 1.10 * old && code(rgb[0]) >= code(old) + 1,
                    "default flat red shared={old}, mounted={}, sRGB8 {}→{}", rgb[0], code(old), code(rgb[0]));
            }
            eprintln!("H={h} inset={inset:.2}px R red shared/mounted/crop/off={old:.6}/{:.6}/{cut:.6}/0, sRGB8={:?}",
                rgb[0], [old, rgb[0], cut, 0.].map(code));
        }
    }
}
