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
fn composer_mount_shader_uses_owner_front_and_uniform_profile() {
    let compact = |source: &str| -> String {
        source.lines().flat_map(|line| line.split("//").next().unwrap().split_ascii_whitespace()).collect()
    };
    let mount = compact(include_str!("shaders/lens_mount.wgsl"));
    assert!(mount.contains("if(lens_registered(p,0u)){returnlens_corner_mount_plane(light,p.a.z+p.b.z);}"));
    assert!(mount.contains("letrise=min(-light.shape.y,0.5*max(UI_EMITTER_PLANE_Z-front,0.0));"));
    let screen = compact(include_str!("shaders/lens_screen.wgsl"));
    assert!(screen.contains("letplane=direct_light_plane(light);if(!(plane>hit.z)){continue;}"));
    assert!(screen.contains("dot(normal,vec3f(nearest-xy,plane-hit.z))<=0.0"));
    assert!(compact(include_str!("shaders/lens_area.wgsl")).contains("light.shape.y<=0.0){return1.0;}"));
    assert!(compact(include_str!("shaders/ui_material.wgsl")).contains(&format!("constUI_EMITTER_PLANE_Z:f32={UI_EMITTER_PLANE_Z};")));
}
