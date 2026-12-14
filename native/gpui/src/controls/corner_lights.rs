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
    corner_emitters(bounds, cut, clip, viewport, first_id, [gain, 1.])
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
    corner_emitters(bounds, cut, clip, viewport, first_id, gains)
}

fn corner_emitters(
    bounds: Bounds<Pixels>, cut: Pixels, clip: Bounds<Pixels>, viewport: Size<Pixels>,
    first_id: u64, [gain, scale]: [f32; 2],
) -> impl Iterator<Item = UiLight> + Clone {
    // Composer and session cards share the structural glass front.
    let plane_z = corner_light_plane(GLASS_FRONT_Z, viewport.height.as_f32());
    let power = CORNER_POWER * gain.clamp(0., 1.) * scale;
    let stroke = CORNER_STROKE.min(cut.as_f32() * 0.5);
    let p = chamfered_rect_points(bounds, cut);
    let clip = [clip.left(), clip.top(), clip.right(), clip.bottom()].map(f32::from);
    // The clip limits the capsule's area, preserving its endpoints and radiance.
    [(p[7], p[0]), (p[1], p[2]), (p[3], p[4]), (p[5], p[6])]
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
