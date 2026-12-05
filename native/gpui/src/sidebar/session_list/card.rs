//! Oneiron session card geometry, shared by glass, finite emitters and forced colors.
use gpui::{Bounds, ContentMask, PathBuilder, Pixels, Point, Size, Window, bounds, point, px, rgb};
use pion_raytrace_lab::{
    glass_surface::{ChatGlassSurface, GlassSurface, session_card_cut},
    ui_material::UiLight,
};

use crate::controls::{chamfered_rect_points, orange_corner_lights_scaled};

// Four chamfers per fade slot, in the sidebar's existing light ID range.
const CORNER_LIGHT_BASE: u64 = 12_100;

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

    pub(super) fn measure(self, mask: Bounds<Pixels>, window: &Window) -> Option<ChatGlassSurface> {
        if !window.is_visible() { return None; }
        self.layout(mask, window.viewport_size())
    }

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
        let selection_gain = 0.38 + 0.62 * selected_mix.clamp(0., 1.);
        orange_corner_lights_scaled(
            self.bounds, self.cut, clip, viewport, CORNER_LIGHT_BASE + (slot * 4) as u64,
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
            assert!(matches!(light.shape, UiLightShape::ClippedSegment { end, clip, faded: false, .. }
                if end == b && clip == clip_rect(face)));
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
        assert_eq!(light.power, CORNER_POWER * 0.5 * 0.38);
        assert!(matches!(light.shape, UiLightShape::ClippedSegment { end, clip, faded: false, .. }
            if end == ends[0].1 && clip == [40., 14., 65., 24.]));
        assert_eq!(card.corner_lights(0, clip, viewport, 0., 1.).count(), 0);
        let middle = card.visible_clip(rect(40., 20., 200., 40.)).unwrap();
        assert_eq!(card.corner_lights(0, middle, viewport, 1., 1.).count(), 0);
    }
}
