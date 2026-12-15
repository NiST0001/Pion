use super::*;
use crate::scene::GLASS_FRONT_Z;

fn mounted_plane(front: f32, lamp: GpuUiLight) -> f32 {
    let rise = (-lamp.shape[1]).min(0.5 * (UI_EMITTER_PLANE_Z - front).max(0.));
    UI_EMITTER_PLANE_Z.min(front + rise)
}

#[test]
fn composer_corner_packs_only_standoff_through_clip_and_fade() {
    let end = [120., 80.];
    let stroke = 1.8;
    let clip = [100., 80., 118., 100.];
    for (h, rise_px) in [(720., 72.), (1080., 108.), (1440., 120.)] {
        let lamp = UiLight { id: 12_640, center: [100., 100.], viewport: [1920., h],
            color: [1., 0.23, 0.025], power: 1.65, shape: UiLightShape::ComposerCorner { end, stroke, clip: None } };
        let regular = UiLight { shape: UiLightShape::Segment { end, stroke }, ..lamp };
        let pack = |l: UiLight| l.clipped_to(clip).unwrap().gpu().unwrap();
        let (g, card) = (pack(lamp), pack(regular));
        assert_eq!(std::mem::size_of::<GpuUiLight>(), 64);
        assert_eq!(g.shape, [2., -120. / h, stroke / h, h.recip()]);
        assert_eq!(card.shape[1], 0.);
        assert_eq!((g.position, g.params, g.color), (card.position, card.params, card.color));
        assert_eq!(g.color, [1., 0.23, 0.025, 1.65]);
        assert_eq!(g.position, lamp.gpu().unwrap().position);
        assert_ne!(g.params, lamp.gpu().unwrap().params);
        assert!(lamp.clipped_to([101., 81., 102., 82.]).is_none());
        assert_eq!(pack(UiLight { power: 0.2, ..lamp }).color[3], 0.2);
        assert_eq!(pack(UiLight { power: 0., ..lamp }).color[3], 0.);
        assert!(((mounted_plane(GLASS_FRONT_Z, g) - GLASS_FRONT_Z) * h - rise_px).abs() < 0.001);
        assert_eq!(mounted_plane(UI_EMITTER_PLANE_Z + 0.02, g), UI_EMITTER_PLANE_Z);
    }
}

#[test]
fn shared_corner_plane_matches_legacy_composer_mount_across_viewports() {
    for (height, rise_px) in [(720., 72.), (1080., 108.), (1440., 120.)] {
        let light = UiLight { id: 12_640, center: [100., 100.], viewport: [1920., height],
            color: [1., 0.23, 0.025], power: 1.65,
            shape: UiLightShape::ComposerCorner { end: [120., 80.], stroke: 1.8, clip: None } };
        let plane = corner_light_plane(GLASS_FRONT_Z, height);
        assert_eq!(plane, mounted_plane(GLASS_FRONT_Z, light.gpu().unwrap()));
        assert!(((plane - GLASS_FRONT_Z) * height - rise_px).abs() < 0.001);
        let mounted = UiLight { shape: UiLightShape::MountedSegment {
            end: [120., 80.], stroke: 1.8, plane_z: plane, clip: None,
        }, ..light };
        let clipped = mounted.clipped_to([100., 80., 118., 100.]).unwrap();
        assert_eq!(mounted.gpu().unwrap().shape[1], -plane);
        assert_eq!(clipped.gpu().unwrap().shape, mounted.gpu().unwrap().shape);
        assert_eq!(clipped.gpu().unwrap().color, light.gpu().unwrap().color);
    }
}

#[test]
fn mounted_segment_preserves_segment_geometry_clip_and_power() {
    let end = [120., 80.];
    let stroke = 1.8;
    let clip = [100., 80., 118., 100.];
    for viewport in [[1280., 720.], [1920., 1080.], [2560., 1440.]] {
        for plane_z in [0.32, 0.51, 0.65] {
            for power in [0., 0.2, 1.65] {
                let lamp = UiLight { id: 42, center: [100., 100.], viewport,
                    color: [1., 0.23, 0.025], power,
                    shape: UiLightShape::MountedSegment { end, stroke, plane_z, clip: None } };
                let regular = UiLight { shape: UiLightShape::Segment { end, stroke }, ..lamp };
                let packed = lamp.gpu().unwrap();
                let clipped = lamp.clipped_to(clip).unwrap();
                assert_eq!(clipped.shape, UiLightShape::MountedSegment { end, stroke, plane_z, clip: Some(clip) });
                for (g, ordinary) in [(packed, regular.gpu().unwrap()),
                    (clipped.gpu().unwrap(), regular.clipped_to(clip).unwrap().gpu().unwrap())] {
                    assert_eq!(std::mem::size_of::<GpuUiLight>(), 64);
                    assert_eq!(g.shape, [2.5, -plane_z, stroke / viewport[1], viewport[1].recip()]);
                    assert_eq!(ordinary.shape, [2., 0., stroke / viewport[1], viewport[1].recip()]);
                    assert_eq!((g.position, g.params, g.color), (ordinary.position, ordinary.params, ordinary.color));
                    assert_eq!(g.color, [1., 0.23, 0.025, power]);
                }
                assert_eq!(clipped.gpu().unwrap().position, packed.position);
                assert_ne!(clipped.gpu().unwrap().params, packed.params);
                assert!(lamp.clipped_to([101., 81., 102., 82.]).is_none());
            }
        }
    }
}

#[test]
fn mounted_segment_requires_positive_finite_plane() {
    for plane_z in [0., -0.1, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let light = UiLight { id: 42, center: [100., 100.], viewport: [1280., 720.],
            color: [1.; 3], power: 1., shape: UiLightShape::MountedSegment {
                end: [120., 80.], stroke: 1.8, plane_z, clip: None } };
        assert!(light.gpu().is_err());
    }
}

#[test]
fn mounted_segment_shader_shares_actual_plane_and_uniform_profile() {
    let compact = |source: &str| -> String {
        source.lines().flat_map(|line| line.split("//").next().unwrap().split_ascii_whitespace()).collect()
    };
    let mount = compact(include_str!("shaders/lens_mount.wgsl"));
    assert!(mount.contains("if(light.shape.x==2.5||light.shape.x==UI_LIGHT_MESSAGE_STRIP){return-light.shape.y;}"));
    assert!(mount.contains("returnUI_EMITTER_PLANE_Z;"));
    let support = compact(include_str!("shaders/light_support.wgsl"));
    assert!(support.contains("constUI_LIGHT_MESSAGE_STRIP:f32=2.75;"));
    assert!(support.contains("returnfloor(light.shape.x);"));
    assert!(support.contains("if(fract(light.shape.x)!=0.25){returntrue;}"));
    assert!(compact(include_str!("shaders/lens_area.wgsl")).contains("light.shape.y<=0.0){return1.0;}"));
    let core = compact(include_str!("shaders/lens_core.wgsl"));
    assert!(core.contains("direct_light_plane(mount),candidates,coverage);"));
    assert!(core.contains("letplane=direct_light_plane(mount);"));
    assert!(compact(include_str!("shaders/lens_screen.wgsl")).contains("letplane=direct_light_plane(mount);"));
}

#[test]
fn upward_topbar_segment_shares_corner_standoff_and_measured_lip_with_direct_source() {
    let compact = |source: &str| -> String {
        source.lines().flat_map(|line| line.split("//").next().unwrap().split_ascii_whitespace()).collect()
    };
    let mount = compact(include_str!("shaders/lens_mount.wgsl"));
    assert!(mount.contains("if(light.shape.x==2.25){"));
    assert!(mount.contains("letbar=lens_panel(index,3u);"));
    assert!(mount.contains("letshape=lens_shape(bar);"));
    assert!(mount.contains("returnlens_light_mount_plane(bar.a.z+shape.half_size.z,UI_LIGHT_MAX_STANDOFF_PX*light.shape.w);"));
    let direct_plane = mount.split("fndirect_light_plane").nth(1).unwrap();
    let upward_mount = direct_plane.split("if(light.shape.x==2.25){").nth(1).unwrap();
    assert!(upward_mount.find("joined=lens_join(").unwrap()
        < upward_mount.find("letbar=lens_panel(index,3u);").unwrap());
    assert!(mount.contains(&format!("constUI_LIGHT_MAX_STANDOFF_PX:f32={UI_LIGHT_MAX_STANDOFF_PX:.1};")));
    assert!(mount.contains("mounted.position+=vec4f(0.0,rise,0.0,rise);"));
    assert!(mount.contains("mounted.params+=vec4f(0.0,rise,0.0,rise);"));
    assert!(compact(include_str!("shaders/lens_screen.wgsl")).contains("letmount=lens_mounted_light(ui_lights[id]);"));
    let core = compact(include_str!("shaders/lens_core.wgsl"));
    assert!(core.contains("letmount=lens_mounted_light(ui_lights[i]);"));
    assert!(core.contains("lens_span_misses("));
    assert!(mount.contains("vec2f(margin)+mount_reach"));
    // No extra ABI lane or second source: the existing quarter-kind preserves
    // upward direction, profile, power and clipping through the shared mount.
    let light = UiLight::graded_segment(9044, [140., 90.], [188., 90.], [1280., 720.],
        [1., 0.23, 0.025], 2., [1.65; 2]).unwrap();
    let ordinary = light.gpu().unwrap();
    let mounted = light.upward().gpu().unwrap();
    assert_eq!(mounted.shape[0], 2.25);
    assert_eq!(mounted.shape[1..], ordinary.shape[1..]);
    assert_eq!((mounted.position, mounted.params, mounted.color),
        (ordinary.position, ordinary.params, ordinary.color));
}

#[test]
fn topbar_mount_keeps_nonflush_sources_on_the_legacy_plane() {
    let mount = include_str!("shaders/lens_mount.wgsl");
    assert!(mount.contains("if (abs(light.params.y - bottom) > tie) { return LensMount(light,false); }"));
    assert!(mount.contains("LensMount(mounted,ui_style.appearances[0].extra.z == 1.0)"));
    assert!(mount.contains("if (!mount.tab_surface) { return bar.a.z + shape.half_size.z + 0.25 * light.shape.w; }"));
}

#[test]
fn topbar_standoff_matches_corners_for_real_joined_front_and_logical_scale() {
    // Joined 3003 seats below the rail's lower lip, as in lens_join.
    let nominal_seat = 0.22_f32;
    let half_depth = 0.075_f32;
    for rail_edge in [0.005_f32, 0.02, 0.07] {
        let joined_seat = nominal_seat.min(GLASS_FRONT_Z - rail_edge - half_depth - 2.0e-7);
        for seat in [nominal_seat, joined_seat] {
            let front = seat + half_depth;
            for height in [160.0_f32, 720., 1080., 1440., 2160.] {
                let lamp = UiLight::graded_segment(9044, [140., 90.], [188., 90.],
                    [2560., height], [1., 0.23, 0.025], 2., [1.65; 2]).unwrap().upward().gpu().unwrap();
                let rise = (UI_LIGHT_MAX_STANDOFF_PX * lamp.shape[3])
                    .min(0.5 * (UI_EMITTER_PLANE_Z - front).max(0.));
                let topbar_plane = UI_EMITTER_PLANE_Z.min(front + rise);
                assert!((topbar_plane - corner_light_plane(front, height)).abs() < 1.0e-7);
                assert!((topbar_plane - front) * height <= UI_LIGHT_MAX_STANDOFF_PX + 0.001);
                assert!(topbar_plane > front + 0.25 * lamp.shape[3]);
            }
        }
    }
}

#[test]
fn composer_mount_shader_uses_owner_front_and_uniform_profile() {
    let compact = |source: &str| -> String {
        source.lines().flat_map(|line| line.split("//").next().unwrap().split_ascii_whitespace()).collect()
    };
    let mount = compact(include_str!("shaders/lens_mount.wgsl"));
    assert!(mount.contains("if(lens_registered(p,0u)){returnlens_corner_mount_plane(light,p.a.z+p.b.z);}"));
    assert!(mount.contains("returnlens_light_mount_plane(front,-light.shape.y);"));
    assert!(mount.contains("letrise=min(max_rise,0.5*max(UI_EMITTER_PLANE_Z-front,0.0));"));
    let screen = compact(include_str!("shaders/lens_screen.wgsl"));
    assert!(screen.contains("letplane=direct_light_plane(mount);if(!(plane>hit.z)){continue;}"));
    assert!(screen.contains("letgap=plane-hit.z;") && screen.contains("letincident=vec3f(nearest-xy,gap);"));
    assert!(screen.contains("dot(normal,incident)<=0.0"));
    assert!(compact(include_str!("shaders/lens_area.wgsl")).contains("light.shape.y<=0.0){return1.0;}"));
    assert!(compact(include_str!("shaders/ui_material.wgsl")).contains(&format!("constUI_EMITTER_PLANE_Z:f32={UI_EMITTER_PLANE_Z};")));
}
