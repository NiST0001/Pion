//! A rectangular marker pill; its optical clip follows the measured row aperture.
use gpui::{Bounds, Pixels, Window};
use pion_raytrace_lab::glass_surface::{ChatGlassSurface, GlassSurface};

pub(super) const CORNER: f32 = 10.;
pub(super) const INSET: f32 = 3.;
const INSET_X: f32 = 1.;

pub(super) fn measure(bounds: Bounds<Pixels>, clip: Bounds<Pixels>, window: &Window) -> Option<ChatGlassSurface> {
    let viewport = window.viewport_size();
    if !window.is_visible() { return None; }
    layout(bounds, clip, [viewport.width.into(), viewport.height.into()])
}

fn layout(bounds: Bounds<Pixels>, clip: Bounds<Pixels>, viewport: [f32; 2]) -> Option<ChatGlassSurface> {
    let x = f32::from(bounds.left()) + INSET_X;
    let y = f32::from(bounds.top()) + INSET;
    let width = f32::from(bounds.size.width) - INSET_X * 2.;
    let height = f32::from(bounds.size.height) - INSET * 2.;
    let clip = clip.intersect(&bounds);
    let clip = [f32::from(clip.left()).max(0.), f32::from(clip.top()).max(0.),
        f32::from(clip.right()).min(viewport[0]), f32::from(clip.bottom()).min(viewport[1])];
    if width <= 0. || height <= 0.
        || x.max(clip[0]) >= (x + width).min(clip[2]) || y.max(clip[1]) >= (y + height).min(clip[3]) {
        return None;
    }
    Some(ChatGlassSurface { surface: GlassSurface { x, y, width, height,
        viewport_width: viewport[0], viewport_height: viewport[1],
        corner_radius: CORNER.min(width.min(height) * 0.5) }, clip })
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, px, size};

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
        Bounds { origin: point(px(x), px(y)), size: size(px(w), px(h)) }
    }

    #[test]
    fn marker_pill_keeps_bounded_geometry_under_disclosure_and_viewport_clips() {
        let marker_x = 77.;
        let row = rect(marker_x, -12., super::super::MARK_BOX, 46.);
        let slab = layout(row, rect(-5., 0., 500., 20.), [416., 800.]).unwrap();
        assert_eq!((slab.surface.x, slab.surface.y, slab.surface.width, slab.surface.height),
            (marker_x + INSET_X, -9., super::super::MARK_BOX - INSET_X * 2., 40.));
        assert!(slab.surface.x + slab.surface.width < marker_x + super::super::MARK_BOX);
        assert_eq!(slab.surface.corner_radius, (super::super::MARK_BOX - INSET_X * 2.) * 0.5);
        assert_eq!(slab.clip, [marker_x, 0., marker_x + super::super::MARK_BOX, 20.]);
        assert!(layout(row, rect(0., 31., 416., 20.), [416., 800.]).is_none());
        assert!(layout(rect(0., 0., 2., 46.), rect(0., 0., 416., 800.), [416., 800.]).is_none());
    }
}
