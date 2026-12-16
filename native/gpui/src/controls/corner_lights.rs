//! Finite orange emitters along the chamfers of Oneiron glass controls.

use gpui::{Bounds, Pixels, Point, Size, point};
use pion_raytrace_lab::{scene::GLASS_FRONT_Z, ui_material::{UiLight, UiLightShape, corner_light_plane}};

const CORNER_COLOR: [f32; 3] = [1., 0.14, 0.014]; // Signal orange in linear RGB.
const CORNER_POWER: f32 = 1.65;
const CORNER_STROKE: f32 = 1.8;

/// Clockwise vertices starting at the left end of the top edge.
pub(crate) fn chamfered_rect_points(b: Bounds<Pixels>, cut: Pixels) -> [Point<Pixels>; 8] {
    [
        point(b.left() + cut, b.top()),
        point(b.right() - cut, b.top()),
        point(b.right(), b.top() + cut),
        point(b.right(), b.bottom() - cut),
        point(b.right() - cut, b.bottom()),
        point(b.left() + cut, b.bottom()),
        point(b.left(), b.bottom() - cut),
        point(b.left(), b.top() + cut),
    ]
}

/// The four composer brackets; `gain` is in [0, 1]. IDs stay clockwise from the top left.
pub(crate) fn orange_corner_lights(
    bounds: Bounds<Pixels>,
    cut: Pixels,
    clip: Bounds<Pixels>,
    viewport: Size<Pixels>,
    first_id: u64,
    gain: f32,
) -> impl Iterator<Item = UiLight> + Clone {
    corner_emitters(bounds, cut, clip, viewport, first_id, [gain, 1.], GLASS_FRONT_Z)
}

// Keep the fade and selection scale separate to preserve the card's f32 rounding order.
pub(crate) fn orange_corner_lights_scaled(
    bounds: Bounds<Pixels>,
    cut: Pixels,
    clip: Bounds<Pixels>,
    viewport: Size<Pixels>,
    first_id: u64,
    gains: [f32; 2],
) -> impl Iterator<Item = UiLight> + Clone {
    corner_emitters(bounds, cut, clip, viewport, first_id, gains, GLASS_FRONT_Z)
}

fn corner_segments(bounds: Bounds<Pixels>, cut: Pixels) -> [(Point<Pixels>, Point<Pixels>); 4] {
    let p = chamfered_rect_points(bounds, cut);
    [(p[7], p[0]), (p[1], p[2]), (p[3], p[4]), (p[5], p[6])]
}

fn corner_emitters(
    bounds: Bounds<Pixels>, cut: Pixels, clip: Bounds<Pixels>, viewport: Size<Pixels>,
    first_id: u64, [gain, scale]: [f32; 2], front_z: f32,
) -> impl Iterator<Item = UiLight> + Clone {
    let plane_z = corner_light_plane(front_z, viewport.height.as_f32());
    let power = CORNER_POWER * gain.clamp(0., 1.) * scale;
    let stroke = CORNER_STROKE.min(cut.as_f32() * 0.5);
    let clip = [clip.left(), clip.top(), clip.right(), clip.bottom()].map(f32::from);
    // The clip limits the capsule's area, preserving its endpoints and radiance.
    corner_segments(bounds, cut)
        .into_iter()
        .enumerate()
        .filter_map(move |(corner, (a, b))| {
            if power <= 0. || stroke <= 0. {
                return None;
            }
            UiLight {
                id: first_id + corner as u64,
                center: [a.x.into(), a.y.into()],
                viewport: [viewport.width.into(), viewport.height.into()],
                color: CORNER_COLOR,
                power,
                shape: UiLightShape::MountedSegment {
                    end: [b.x.into(), b.y.into()], stroke, plane_z, clip: None,
                },
            }
            .clipped_to(clip)
        })
}

/// Append after the selection glass so the lamps follow the same lifted face as its label.
#[cfg(feature = "creation")]
pub(crate) fn selection_corners(key: gpui::ElementId, selected: bool, palette: crate::theme::NativePalette)
    -> impl gpui::IntoElement {
    use super::content_glass::{SurfaceLevel, light_frame};
    use gpui::{Styled, px};
    use pion_raytrace_lab::glass_surface::session_card_cut;

    let contrast = palette == crate::theme::NativePalette::Contrast;
    gpui::canvas(move |slot, window, cx| {
        let frame = light_frame(window).filter(|_| !contrast);
        let target = if selected { 1_f32 } else { 0. };
        let gain = if frame.is_some() {
            let timing = super::motion_timing(if selected { 160 } else { 85 }, palette, window, cx);
            gpui_base::motion::transition((key, "corners"), target, timing, window, cx)
        } else { target };
        if gain <= 0. { return None; }

        let face = crate::p4_models::panel_style::projected_icon(slot);
        let cut = px(session_card_cut(face.size.width.into(), face.size.height.into()));
        let Some(frame) = frame else { return Some((face, cut)); };
        let mut frame = frame.borrow_mut();
        // Reserve four IDs even when the scroll mask clips individual corners.
        let first_id = (1 << 41) + 4 * frame.lights.len() as u64;
        frame.lights.extend(corner_emitters(face, cut, window.content_mask().bounds,
            window.viewport_size(), first_id, [gain, 1.], SurfaceLevel::Raised.depth().unwrap()));
        None
    }, move |_, mark, window, _| {
        let Some((face, cut)) = mark else { return };
        // Separate the static marks from the white high-contrast outline.
        let face = if contrast { face.dilate(px(-3.)) } else { face };
        let mut path = gpui::PathBuilder::stroke(px(CORNER_STROKE));
        for (a, b) in corner_segments(face, cut) {
            path.move_to(a);
            path.line_to(b);
        }
        if let Ok(path) = path.build() { window.paint_path(path, gpui::rgb(palette.selection_ink())); }
    }).absolute().inset_0().size_full()
}
