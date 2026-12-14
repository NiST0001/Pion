//! Oneiron session card geometry, shared by glass, finite emitters and forced colors.
use gpui::{Bounds, ContentMask, PathBuilder, Pixels, Point, Size, Window, bounds, point, px, rgb};
use pion_raytrace_lab::{
    glass_surface::{ChatGlassSurface, GlassPose, GlassSurface, session_card_cut},
    ui_material::UiLight,
};

use crate::controls::{chamfered_rect_points, orange_corner_lights_scaled};

// Keep the original four slots; extra visible selections have their own ID range.
const CORNER_LIGHT_BASE: u64 = 12_100;
const EXTRA_CORNER_BASE: u64 = 1 << 32;

#[derive(Clone, Copy)]
pub(in crate::sidebar) struct CardFace {
    bounds: Bounds<Pixels>,
    cut: Pixels,
}

impl CardFace {
    pub(in crate::sidebar) fn new(bounds: Bounds<Pixels>) -> Self {
        let cut = px(session_card_cut(bounds.size.width.into(), bounds.size.height.into()));
        Self { bounds, cut }
    }

    fn points(self) -> [Point<Pixels>; 8] {
        chamfered_rect_points(self.bounds, self.cut)
    }

    pub(in crate::sidebar) fn visible_clip(self, mask: Bounds<Pixels>) -> Option<Bounds<Pixels>> {
        let b = self.bounds;
        let clip = b.intersect(&mask);
        if clip.size.width <= px(0.) || clip.size.height <= px(0.) {
            return None;
        }
        // The cutouts are disjoint. Reject a clip whose farthest point from
        // one of the original rectangle's corners only touches its cut line.
        let left = clip.right() - b.left();
        let right = b.right() - clip.left();
        let top = clip.bottom() - b.top();
        let bottom = b.bottom() - clip.top();
        (left.min(right) + top.min(bottom) > self.cut).then_some(clip)
    }

    pub(in crate::sidebar) fn projected(self, mask: Bounds<Pixels>, viewport: Size<Pixels>, pointer: Point<Pixels>,
        lift: f32) -> Option<(Self, ChatGlassSurface, GlassPose)> {
        let face = self.layout(mask, viewport)?;
        if lift == 0. { return Some((self, face, GlassPose::default())); }
        let (mut patch, pose) = crate::controls::content_glass::project(face, pointer, lift, false);
        let s = patch.surface;
        let card = Self::new(bounds(point(px(s.x), px(s.y)), gpui::size(px(s.width), px(s.height))));
        patch.surface.corner_radius = card.cut.into();
        Some((card, patch, pose))
    }

    pub(in crate::sidebar) fn bounds(self) -> Bounds<Pixels> { self.bounds }

    fn layout(self, mask: Bounds<Pixels>, viewport: Size<Pixels>) -> Option<ChatGlassSurface> {
        let clip = mask.intersect(&bounds(point(px(0.), px(0.)), viewport));
        // Validate overlap without narrowing the independent optical clip.
        self.visible_clip(clip)?;
        let b = self.bounds;
        Some(ChatGlassSurface {
            surface: GlassSurface {
                x: b.left().into(), y: b.top().into(),
                width: b.size.width.into(), height: b.size.height.into(),
                viewport_width: viewport.width.into(), viewport_height: viewport.height.into(),
                corner_radius: self.cut.into(),
            },
            clip: clip_rect(clip),
        })
    }

    pub(in crate::sidebar) fn corner_lights(
        self, slot: usize, clip: Bounds<Pixels>, viewport: Size<Pixels>, gain: f32, selected_mix: f32,
    ) -> impl Iterator<Item = UiLight> {
        // Signed mixes let a secondary selection sit below the hover floor.
        let selection_gain = (0.09 + 0.91 * selected_mix).clamp(0., 1.);
        let base = if slot < 4 { CORNER_LIGHT_BASE } else { EXTRA_CORNER_BASE };
        orange_corner_lights_scaled(
            self.bounds, self.cut, clip, viewport, base + (slot * 4) as u64,
            [gain, selection_gain],
        )
    }

    pub(in crate::sidebar) fn paint_forced(self, clip: Bounds<Pixels>, selected: bool, window: &mut Window) {
        let [first, rest @ ..] = self.points();
        let mut path = PathBuilder::fill();
        path.move_to(first);
        for vertex in rest { path.line_to(vertex); }
        path.close();
        if let Ok(path) = path.build() {
            window.with_content_mask(Some(ContentMask { bounds: clip }), |window| {
                window.paint_path(path, rgb(if selected { 0x606060 } else { 0x383838 }));
            });
        }
    }
}

fn clip_rect(clip: Bounds<Pixels>) -> [f32; 4] {
    [clip.left(), clip.top(), clip.right(), clip.bottom()].map(f32::from)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::size;
    use pion_raytrace_lab::ui_material::UiLightShape;

    const CORNER_POWER: f32 = 1.65;

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
        bounds(point(px(x), px(y)), size(px(w), px(h)))
    }

    #[test]
    fn octagon_uses_shared_cut_and_keeps_full_glass_under_clipping() {
        let card = CardFace::new(rect(40., -10., 200., 60.));
        assert_eq!(card.points(), [
            point(px(49.), px(-10.)), point(px(231.), px(-10.)),
            point(px(240.), px(-1.)), point(px(240.), px(41.)),
            point(px(231.), px(50.)), point(px(49.), px(50.)),
            point(px(40.), px(41.)), point(px(40.), px(-1.)),
        ]);
        assert_eq!(CardFace::new(rect(0., 0., 20., 60.)).cut, px(4.));
        assert_eq!(CardFace::new(rect(0., 0., 200., 30.)).cut, px(6.));
        let viewport = size(px(220.), px(800.));
        let glass = card.layout(rect(0., -6., 250., 32.), viewport).unwrap();
        assert_eq!((glass.surface.x, glass.surface.y, glass.surface.width, glass.surface.height),
            (40., -10., 200., 60.));
        assert_eq!(glass.surface.corner_radius, 9.);
        assert_eq!(glass.clip, [0., 0., 220., 26.]);
        assert!(card.layout(rect(40., 50., 200., 10.), viewport).is_none());
        assert!(card.layout(rect(40., 45., 4., 5.), viewport).is_none()); // Diagonal tangent.
        assert!(card.layout(rect(40., 45., 4.25, 5.), viewport).is_some());
    }

    #[test]
    fn card_and_composer_corners_share_mount_geometry_gain_and_clipping() {
        let face = rect(40., 10., 200., 60.);
        let card = CardFace::new(face);
        for (height, rise_px) in [(720., 72.), (1080., 108.), (1440., 120.)] {
            let viewport = size(px(1920.), px(height));
            for gain in [0., 0.5, 1.] {
                for clip in [face, rect(40., 14., 25., 10.), rect(40., 20., 200., 40.)] {
                    let card_lights: Vec<_> = card.corner_lights(0, clip, viewport, gain, 1.).collect();
                    let composer_lights: Vec<_> = crate::controls::orange_corner_lights(
                        face, card.cut, clip, viewport, CORNER_LIGHT_BASE, gain,
                    ).collect();
                    assert_eq!(card_lights, composer_lights);
                    for light in card_lights {
                        let UiLightShape::MountedSegment { plane_z, .. } = light.shape else {
                            panic!("corner light must use the shared explicit mount");
                        };
                        assert!(((plane_z - pion_raytrace_lab::scene::GLASS_FRONT_Z)
                            * height - rise_px).abs() < 0.001);
                    }
                }
            }
        }
    }

    #[test]
    fn hover_projects_the_octagon_and_mounted_lights_together() {
        let mask = rect(0., 0., 320., 500.);
        let slot = rect(20., 80., 260., 46.);
        let face = CardFace::new(slot);
        let (tilted, patch, pose) = face.projected(mask, mask.size, slot.origin, 1.).unwrap();
        assert!(pose.lifted() && tilted.bounds != slot);
        assert_eq!(patch.clip, clip_rect(mask));
        let lamps: Vec<_> = tilted.corner_lights(0, tilted.bounds, mask.size, 1., 1.).collect();
        assert_eq!(lamps.len(), 4);
        assert_eq!(lamps[0].center, [patch.surface.x, patch.surface.y + patch.surface.corner_radius]);
        assert_eq!(face.projected(mask, mask.size, slot.origin, 0.).unwrap().0.bounds, slot);
    }

    #[test]
    fn four_finite_corners_share_the_face_and_keep_geometry_through_fade_and_clip() {
        let face = rect(40., 10., 200., 60.);
        let card = CardFace::new(face);
        let viewport = size(px(300.), px(800.));
        let selected: Vec<_> = card.corner_lights(0, face, viewport, 1., 1.).collect();
        assert_eq!(selected.len(), 4);
        let ends = [([40., 19.], [49., 10.]), ([231., 10.], [240., 19.]),
            ([240., 61.], [231., 70.]), ([49., 70.], [40., 61.])];
        for (i, (light, (a, b))) in selected.iter().zip(ends).enumerate() {
            assert_eq!(light.id, CORNER_LIGHT_BASE + i as u64);
            assert_eq!(light.center, a);
            assert_eq!(light.power, CORNER_POWER);
            assert!(matches!(light.shape, UiLightShape::MountedSegment {
                end, stroke, plane_z, clip: Some(clip),
            } if end == b && stroke == 1.8 && clip == clip_rect(face)
                && plane_z == pion_raytrace_lab::ui_material::corner_light_plane(
                    pion_raytrace_lab::scene::GLASS_FRONT_Z, 800.)));
        }

        // Mid-fade: scroller/disclosure crop one chamfer, leaving all other
        // lamps out. Gain changes radiance, and the crop only changes support.
        let clip = card.visible_clip(rect(35., 14., 30., 10.)).unwrap();
        let cropped: Vec<_> = card.corner_lights(0, clip, viewport, 0.5, 0.).collect();
        assert_eq!(cropped.len(), 1);
        let [light] = cropped.as_slice() else { unreachable!() };
        assert_eq!(light.id, selected[0].id);
        assert_eq!(light.center, ends[0].0);
        assert_eq!(light.color, selected[0].color);
        assert_eq!(light.power, CORNER_POWER * 0.5 * 0.09);
        assert!(matches!(light.shape, UiLightShape::MountedSegment {
            end, stroke, plane_z, clip: Some(clip),
        } if end == ends[0].1 && stroke == 1.8 && clip == [40., 14., 65., 24.]
            && plane_z == pion_raytrace_lab::ui_material::corner_light_plane(
                pion_raytrace_lab::scene::GLASS_FRONT_Z, 800.)));
        let resized: Vec<_> = card.corner_lights(0, clip, size(px(600.), px(400.)), 0.5, 0.).collect();
        assert_eq!(resized.len(), 1);
        assert_eq!(resized[0].id, light.id);
        assert_eq!(resized[0].center, light.center);
        assert_eq!(resized[0].power, light.power);
        assert_eq!(resized[0].viewport, [600., 400.]);
        assert!(matches!(resized[0].shape, UiLightShape::MountedSegment {
            end, stroke, plane_z, clip: Some(clip),
        } if end == ends[0].1 && stroke == 1.8 && clip == [40., 14., 65., 24.]
            && plane_z == pion_raytrace_lab::ui_material::corner_light_plane(
                pion_raytrace_lab::scene::GLASS_FRONT_Z, 400.)));
        assert_eq!(card.corner_lights(0, clip, viewport, 0., 1.).count(), 0);
        let middle = card.visible_clip(rect(40., 20., 200., 40.)).unwrap();
        assert_eq!(card.corner_lights(0, middle, viewport, 1., 1.).count(), 0);
    }
}
