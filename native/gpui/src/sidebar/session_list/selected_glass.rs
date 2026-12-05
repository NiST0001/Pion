//! The selected session slab shares its horizontal span with the measured button.
use gpui::{Bounds, Pixels, Window};
use pion_raytrace_lab::glass_surface::{ChatGlassSurface, GlassSurface};

use super::super::session_marker::ROW_INSET as INSET;

pub(super) const CORNER: f32 = 5.;

pub(super) fn measure(bounds: Bounds<Pixels>, clip: Bounds<Pixels>, window: &Window) -> Option<ChatGlassSurface> {
    let viewport = window.viewport_size();
    if !window.is_visible() { return None; }
    layout(bounds, clip, [viewport.width.into(), viewport.height.into()])
}

fn layout(bounds: Bounds<Pixels>, clip: Bounds<Pixels>, viewport: [f32; 2]) -> Option<ChatGlassSurface> {
    let x = f32::from(bounds.left());
    let y = f32::from(bounds.top()) + INSET;
    let width = f32::from(bounds.size.width);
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
    fn session_slab_shares_action_edges_under_disclosure_and_viewport_clips() {
        let (left, width) = super::super::session_span(416., 77.);
        let row = rect(left, -12., width, 60.);
        let slab = layout(row, rect(-5., 0., 500., 20.), [416., 800.]).unwrap();
        assert_eq!((slab.surface.x, slab.surface.y, slab.surface.width, slab.surface.height),
            (75., -9., 331., 54.));
        assert_eq!(slab.surface.x, f32::from(row.left()));
        assert_eq!(slab.surface.x + slab.surface.width, f32::from(row.right()));
        assert_eq!(slab.surface.corner_radius, CORNER);
        assert_eq!(slab.clip, [75., 0., 406., 20.]);
        assert!(layout(row, rect(0., 45., 416., 20.), [416., 800.]).is_none());
        assert!(layout(rect(0., 0., 0., 60.), rect(0., 0., 416., 800.), [416., 800.]).is_none());
        let face = rect(left, 0., width, 60.);
        for clip in [rect(0., 0., 416., 3.), rect(0., 57., 416., 3.), rect(0., 60., 416., 10.)] {
            assert!(layout(face, clip, [416., 800.]).is_none());
        }
        assert!(layout(face, rect(0., 56.999, 416., 10.), [416., 800.]).is_some());
    }
}
