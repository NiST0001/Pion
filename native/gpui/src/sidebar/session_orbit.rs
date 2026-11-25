//! One finite ring shared by hovered and selected session marks.
use super::bots::{BLUE, GOLD};
use pion_raytrace_lab::ui_material::{UiLight, UiLightShape};

pub(super) const MARK_BOX: f32 = 20.0;
pub(super) const HOVER_RING_IDS: [u64; 4] = [12_100, 12_150, 12_200, 12_250];
pub(super) const HOVER_RING_RADIUS: f32 = 7.75;
pub(super) const HOVER_RING_STROKE: f32 = 1.5;

const HOVER_RING_POWER: f32 = 1.35;

/// Test a finite annulus (or a disc with zero inner radius) against a measured clip.
pub(super) fn radial_support_visible(
    center: [f32; 2], clip: [f32; 4], inner: f32, outer: f32,
) -> bool {
    let [x, y] = center;
    let [l, t, r, b] = clip;
    if !center.into_iter().chain(clip).all(f32::is_finite) || l >= r || t >= b {
        return false;
    }
    let nearest = (x - x.clamp(l, r)).hypot(y - y.clamp(t, b));
    let farthest = (x - l)
        .abs()
        .max((x - r).abs())
        .hypot((y - t).abs().max((y - b).abs()));
    nearest < outer && farthest > inner
}

/// `clip` already includes the viewport, scroller, and real row aperture.
pub(super) fn hover_ring_light(
    id: u64, center: [f32; 2], viewport: [f32; 2], clip: [f32; 4], gain: f32,
) -> Option<UiLight> {
    if !gain.is_finite() || gain <= 0.0 {
        return None;
    }
    UiLight {
        id,
        center,
        viewport,
        color: BLUE,
        power: HOVER_RING_POWER * gain.min(1.0),
        shape: UiLightShape::Ring { radius: HOVER_RING_RADIUS, stroke: HOVER_RING_STROKE },
    }.clipped_to(clip)
}

/// Selection and hover share one source; colour is already linear RGB.
pub(super) fn session_ring_light(
    id: u64, center: [f32; 2], viewport: [f32; 2], clip: [f32; 4], gain: f32, gold_mix: f32,
) -> Option<UiLight> {
    if !gold_mix.is_finite() { return None; }
    let mut light = hover_ring_light(id, center, viewport, clip, gain)?;
    light.color = if gold_mix <= 0.0 { BLUE } else if gold_mix >= 1.0 { GOLD } else {
        std::array::from_fn(|i| BLUE[i] + (GOLD[i] - BLUE[i]) * gold_mix)
    };
    Some(light)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CENTER: [f32; 2] = [48.0, 48.0];
    const VIEWPORT: [f32; 2] = [96.0, 96.0];
    const CLIP: [f32; 4] = [0.0, 0.0, 96.0, 96.0];

    #[test]
    fn hover_gain_preserves_ids_geometry_and_exact_power() {
        for id in HOVER_RING_IDS {
            let ring = hover_ring_light(id, CENTER, VIEWPORT, CLIP, 1.0).unwrap();
            assert_eq!((ring.id, ring.center, ring.viewport), (id, CENTER, VIEWPORT));
            assert_eq!((ring.color, ring.power), (BLUE, HOVER_RING_POWER));
            assert!(matches!(ring.shape, UiLightShape::Ring { radius, stroke }
                if radius == HOVER_RING_RADIUS && stroke == HOVER_RING_STROKE));
            for gain in [0.125, 0.5, 0.875, 1.0, 2.0] {
                assert_eq!(
                    hover_ring_light(id, CENTER, VIEWPORT, CLIP, gain),
                    Some(UiLight { power: HOVER_RING_POWER * gain.min(1.0), ..ring })
                );
            }
        }
        for gain in [0.0, -1.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert!(hover_ring_light(HOVER_RING_IDS[0], CENTER, VIEWPORT, CLIP, gain).is_none());
        }
    }

    #[test]
    fn selection_reuses_the_hover_shape_power_clip_and_exact_colour_endpoints() {
        let hover = hover_ring_light(HOVER_RING_IDS[0], CENTER, VIEWPORT, CLIP, 1.0).unwrap();
        let blue = session_ring_light(hover.id, CENTER, VIEWPORT, CLIP, 1.0, 0.0).unwrap();
        let gold = session_ring_light(hover.id, CENTER, VIEWPORT, CLIP, 1.0, 1.0).unwrap();
        assert_eq!(blue, hover);
        assert_eq!(gold, UiLight { color: GOLD, ..hover });
        for mix in [0.25, 0.5, 0.75] {
            let light = session_ring_light(hover.id, CENTER, VIEWPORT, CLIP, 0.5, mix).unwrap();
            assert_eq!(light.shape, hover.shape);
            assert_eq!(light.power, HOVER_RING_POWER * 0.5);
            assert_eq!(light.color, std::array::from_fn(|i| BLUE[i] + (GOLD[i] - BLUE[i]) * mix));
        }
        assert!(session_ring_light(hover.id, CENTER, VIEWPORT, CLIP, 0.0, 1.0).is_none());
        assert!(session_ring_light(hover.id, CENTER, VIEWPORT, CLIP, 1.0, f32::NAN).is_none());
    }

    #[test]
    fn hover_crop_preserves_source_and_measured_clip() {
        for clip in [
            [0.0, 0.0, 48.0, 48.0],
            [48.0, 0.0, 96.0, 48.0],
            [0.0, 48.0, 48.0, 96.0],
            [48.0, 48.0, 96.0, 96.0],
        ] {
            let ring = hover_ring_light(HOVER_RING_IDS[1], CENTER, VIEWPORT, clip, 0.5).unwrap();
            assert_eq!((ring.id, ring.center, ring.viewport), (12_150, CENTER, VIEWPORT));
            assert_eq!((ring.color, ring.power), (BLUE, HOVER_RING_POWER * 0.5));
            assert!(matches!(ring.shape, UiLightShape::ClippedRing { radius, stroke, clip: c }
                if radius == HOVER_RING_RADIUS && stroke == HOVER_RING_STROKE && c == clip));
        }
    }

    #[test]
    fn hover_omits_invisible_and_invalid_sources() {
        for clip in [
            [47.0, 47.0, 49.0, 49.0],
            [60.0, 60.0, 64.0, 64.0],
            [48.0, 0.0, 48.0, 96.0],
            [49.0, 0.0, 48.0, 96.0],
            [0.0, 0.0, f32::INFINITY, 96.0],
            [0.0, f32::NAN, 96.0, 96.0],
        ] {
            assert!(hover_ring_light(HOVER_RING_IDS[0], CENTER, VIEWPORT, clip, 1.0).is_none());
        }
        for center in [[48.0, -24.0], [f32::NAN, 48.0], [48.0, f32::INFINITY]] {
            assert!(hover_ring_light(HOVER_RING_IDS[0], center, VIEWPORT, CLIP, 1.0).is_none());
        }
        for viewport in [[0.0, 96.0], [96.0, -1.0], [f32::NAN, 96.0]] {
            assert!(hover_ring_light(HOVER_RING_IDS[0], CENTER, viewport, CLIP, 1.0).is_none());
        }
    }

    #[test]
    fn radial_support_keeps_strict_annulus_and_disc_visibility() {
        let inner = HOVER_RING_RADIUS - HOVER_RING_STROKE * 0.5;
        let outer = HOVER_RING_RADIUS + HOVER_RING_STROKE * 0.5;
        assert!(radial_support_visible(CENTER, CLIP, inner, outer));
        assert!(!radial_support_visible(CENTER, [47.0, 47.0, 49.0, 49.0], inner, outer));
        assert!(radial_support_visible(CENTER, [47.0, 47.0, 49.0, 49.0], 0.0, outer));
        assert!(!radial_support_visible(CENTER, [48.0 + outer, 47.0, 60.0, 49.0], inner, outer));
        assert!(radial_support_visible(CENTER, [48.0 + outer - 0.25, 47.0, 60.0, 49.0], inner, outer));
        for clip in [
            [48.0, 0.0, 48.0, 96.0],
            [49.0, 0.0, 48.0, 96.0],
            [0.0, 0.0, f32::INFINITY, 96.0],
            [0.0, f32::NAN, 96.0, 96.0],
        ] {
            assert!(!radial_support_visible(CENTER, clip, inner, outer));
        }
        assert!(!radial_support_visible([f32::NAN, 48.0], CLIP, inner, outer));
    }
}
