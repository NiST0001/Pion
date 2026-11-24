//! Shared logical geometry for the lit rail, forced-colors marks and targets.
use crate::composer_view::INITIAL_ATTACHMENT_BOTTOM_INSET;
use pion_raytrace_lab::ui_material::{UiLight, UiLightShape};

use super::bots::{BOTS, BOT_COUNT};

const FIRST_GAP: f32 = 192.0;
const GAP: f32 = 96.0;
pub(super) const BOT_HIT: f32 = 48.0;
const MAX_MARK_OUTER: f32 = BOT_HIT * 0.5;
const MARK_FADE_CLEARANCE: f32 = MAX_MARK_OUTER + 1.0;
const FADE_DEPTH: f32 = 150.0;
const TAIL_LENGTH: f32 = 38.0;
pub(super) const ANCHOR_WIDTH: f32 = 40.0;
pub(super) const ANCHOR_OUTER: f32 = 8.5;
pub(super) const SEGMENT_STROKE: f32 = 0.6;

/// Bottom emission envelope in displayed logical coordinates. Construct it
/// from the scroller's actual content mask, then sample post-scroll positions.
#[derive(Clone, Copy)]
pub(super) struct RailFade {
    start: f32,
    bottom: f32,
}

impl RailFade {
    pub(super) fn new(top: f32, bottom: f32) -> Self {
        // Short masks move the onset down to leave room for a bright mark;
        // shrink that reserve if a full-size circle will barely fit.
        let mark_room = (bottom - MARK_FADE_CLEARANCE - top).max(0.0);
        let reserve = (mark_room * 0.75).min(MAX_MARK_OUTER);
        Self { start: (bottom - FADE_DEPTH).max(top + reserve), bottom }
    }

    pub(super) fn mark_gain(self, center_y: f32) -> f32 {
        self.gain(center_y, self.bottom - MARK_FADE_CLEARANCE)
    }

    fn gain(self, y: f32, end: f32) -> f32 {
        if end <= self.start { return 0.0; }
        let t = ((end - y) / (end - self.start)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    }
}

#[derive(Clone, Copy)]
pub(super) struct RailLayout {
    pub anchor_y: f32,
    pub anchor_hit: f32,
    pub content_bottom: f32,
    pub content_top: f32,
    first: f32,
}

impl RailLayout {
    pub fn new(height: f32) -> Self {
        let height = height.max(0.0);
        // Fix the footer to the initial one-line baseline. Only the rail's
        // own height can move it; keep space for the rows on tiny viewports.
        let row_reserve = (ANCHOR_WIDTH * 1.5).min(height * (2.0 / 3.0));
        let anchor_y = (height - INITIAL_ATTACHMENT_BOTTOM_INSET).max(row_reserve);
        let inset = height - anchor_y;
        let anchor_hit = ANCHOR_WIDTH.min(height * 0.4).min(anchor_y * 1.5).min(inset * 2.0);
        let content_bottom = (anchor_y - anchor_hit * 0.5 - 22.0_f32.min(anchor_y * 0.1)).max(0.0);
        let content_top = 24.0_f32.min(content_bottom * 0.2);
        // The first center stays near its original top inset in tall windows.
        let first = ((height * 0.2).min(90.0) - content_top).max(BOT_HIT * 0.5);
        Self { anchor_y, anchor_hit, content_bottom, content_top, first }
    }

    /// Positions relative to the scrolling content origin (not the window).
    pub fn bot_y(self, index: usize) -> f32 {
        self.first + if index == 0 { 0.0 } else { FIRST_GAP + GAP * (index - 1) as f32 }
    }

    pub fn rail_height(self) -> f32 {
        // Keep the authored tail, and give the last center enough scroll room
        // to reach the full-gain side of the nominal mask's fade.
        let fade = RailFade::new(self.content_top, self.content_bottom);
        self.bot_y(BOT_COUNT - 1) + TAIL_LENGTH.max(self.content_bottom - fade.start)
    }

    pub fn anchor_outer(self) -> f32 { ANCHOR_OUTER.min(self.anchor_hit * 0.5) }
}

#[derive(Clone, Copy)]
pub(super) struct Mark {
    pub outer: f32,
    pub inner: f32,
}

impl Mark {
    pub fn new(weight: f32) -> Self {
        let weight = weight.clamp(0.0, 1.0);
        let outer = 3.0 + (MAX_MARK_OUTER - 3.0) * weight;
        Self { outer, inner: (outer - 1.75) * weight }
    }

    pub fn shape(self) -> UiLightShape {
        // A fully closed ring uses the equivalent disc; keep numerical headroom
        // for the renderer's strict stroke < diameter check after normalization.
        if self.inner <= 0.0001 { UiLightShape::Disc { radius: self.outer } }
        else { UiLightShape::Ring { radius: (self.outer + self.inner) * 0.5, stroke: self.outer - self.inner } }
    }

    pub fn light(self, index: usize, center: [f32; 2], viewport: [f32; 2], weight: f32, emission: f32) -> UiLight {
        let bot = &BOTS[index];
        let power = (0.22 + 1.65 * weight) * emission;
        UiLight { id: bot.light, center, viewport, color: bot.color, power, shape: self.shape() }
    }
}

pub(super) struct RailSegment {
    pub start: [f32; 2],
    pub end: [f32; 2],
    pub tail: bool,
}

impl RailSegment {
    pub fn light(self, index: usize, viewport: [f32; 2], power: f32) -> UiLight {
        let owner = &BOTS[index];
        let (id, shape) = if self.tail {
            (250, UiLightShape::FadedSegment { end: self.end, stroke: SEGMENT_STROKE })
        } else {
            (owner.link, UiLightShape::Segment { end: self.end, stroke: SEGMENT_STROKE })
        };
        // Each outgoing link (including the tail) uses its start Bot's authored
        // color. Instance overrides are applied downstream by stable light ID.
        UiLight { id, center: self.start, viewport, color: owner.color, power, shape }
    }

    /// Submit one finite capsule under the original ID and color. `fade` and
    /// `clip` describe the same logical mask; the result is already clipped.
    /// A single endpoint grade approximates the spatial curve over a whole
    /// link, so tapering may extend upstream of the fade onset on that link.
    pub(super) fn fading_light(mut self, index: usize, viewport: [f32; 2], power: f32,
        clip: [f32; 4], fade: RailFade) -> Option<UiLight> {
        if !(power.is_finite() && power > 0.0) { return None; }
        let cap = SEGMENT_STROKE * 0.5;
        let dark_y = fade.bottom - cap;
        if self.start[1] >= dark_y { return None; }
        if self.end[1] <= fade.start {
            return self.light(index, viewport, power).clipped_to(clip);
        }
        if self.end[1] > dark_y {
            // Intersect along the original axis and leave room for the now
            // dark round cap, including when a link is diagonal in flight.
            let t = (dark_y - self.start[1]) / (self.end[1] - self.start[1]);
            self.end = [self.start[0] + (self.end[0] - self.start[0]) * t, dark_y];
        }
        let start_power = power * fade.gain(self.start[1], dark_y);
        if start_power <= 0.0 { return None; }
        if self.tail {
            // The authored tail already reaches zero. Scale its attached end
            // and compress its existing profile only if the tip crosses the mask.
            return self.light(index, viewport, start_power).clipped_to(clip);
        }
        let owner = &BOTS[index];
        let end_power = power * fade.gain(self.end[1], dark_y);
        UiLight::graded_segment(owner.link, self.start, self.end, viewport, owner.color,
            SEGMENT_STROKE, [start_power, end_power])?.clipped_to(clip)
    }
}

pub(super) fn rail_segments(centers: [Option<[f32; 2]>; BOT_COUNT], marks: [Mark; BOT_COUNT]) -> [Option<RailSegment>; BOT_COUNT] {
    std::array::from_fn(|i| {
        let start = centers[i]?;
        let tail = i + 1 == BOT_COUNT;
        let (end, radius) = if tail {
            ([start[0], start[1] + TAIL_LENGTH], 0.0)
        } else {
            (centers[i + 1]?, marks[i + 1].outer)
        };
        if end[1] <= start[1] { return None; }
        let (start, end) = trim_segment(start, end, marks[i].outer, radius, SEGMENT_STROKE)?;
        Some(RailSegment { start, end, tail })
    })
}

/// Pull each endpoint to the outside of its mark, accounting for round caps.
/// A zero end radius denotes a free end, already specified at the cap's edge.
pub(super) fn trim_segment(start: [f32; 2], end: [f32; 2], start_radius: f32, end_radius: f32, stroke: f32) -> Option<([f32; 2], [f32; 2])> {
    let delta = [end[0] - start[0], end[1] - start[1]];
    let length = delta[0].hypot(delta[1]);
    let start_trim = start_radius + stroke * 0.5;
    let end_trim = end_radius + stroke * 0.5;
    if length <= start_trim + end_trim { return None; }
    let a = start_trim / length;
    let b = end_trim / length;
    Some(([start[0] + delta[0] * a, start[1] + delta[1] * a], [end[0] - delta[0] * b, end[1] - delta[1] * b]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn footer_keeps_the_initial_one_line_inset_and_its_hit_reserve() {
        for height in [96.0, 180.0, 240.0, 360.0, 800.0, 1382.0] {
            let layout = RailLayout::new(height);
            if height >= 180.0 {
                // 24px outer margin + half of the original 102px row,
                // including after a viewport resize with a multiline draft.
                assert_eq!(height - layout.anchor_y, 75.0);
            }
            assert!(layout.bot_y(0) >= BOT_HIT * 0.5);
            assert_eq!(layout.bot_y(1) - layout.bot_y(0), 192.0);
            for i in 2..BOT_COUNT {
                assert!((layout.bot_y(i) - layout.bot_y(i - 1) - 96.0).abs() < 0.001);
            }
            assert!(layout.content_top < layout.content_bottom);
            assert!(layout.content_bottom < layout.anchor_y - layout.anchor_hit * 0.5);
            assert!(layout.anchor_y + layout.anchor_hit * 0.5 <= height);
        }
    }

    #[test]
    fn mark_gain_follows_displayed_position_for_every_bot() {
        let fade = RailFade::new(100.0, 500.0);
        let layout = RailLayout::new(600.0);
        let y = 400.0;
        let gain = fade.mark_gain(y);
        assert!(gain > 0.0 && gain < 1.0);
        for i in 0..BOT_COUNT {
            let center = layout.bot_y(i);
            let scrolled_y = center + (y - center);
            assert_eq!(fade.mark_gain(scrolled_y), gain);
            assert!(fade.mark_gain(scrolled_y - 20.0) > gain);
        }
        assert_eq!(RailFade::new(160.0, 560.0).mark_gain(y + 60.0), gain);
        assert_eq!(fade.mark_gain(350.0), 1.0);
        assert_eq!(fade.mark_gain(500.0 - MAX_MARK_OUTER), 0.0);
    }

    #[test]
    fn crossing_lights_have_a_dark_tip_and_keep_their_authored_identity() {
        let clip = [0.0, 100.0, 120.0, 500.0];
        let fade = RailFade::new(clip[1], clip[3]);
        let viewport = [120.0, 600.0];
        let make = |y, end_y, tail| RailSegment { start: [48.0, y], end: [52.0, end_y], tail };
        let index = BOT_COUNT - 1;
        for (i, tail) in [(0, false), (index, true)] {
            let legacy = make(310.0, 340.0, tail).light(i, viewport, 1.0);
            assert_eq!(make(310.0, 340.0, tail).fading_light(i, viewport, 1.0, clip, fade), Some(legacy));
            let light = make(470.0, 507.0, tail).fading_light(i, viewport, 1.0, clip, fade).unwrap();
            assert_eq!(light.id, legacy.id);
            assert_eq!(light.color, legacy.color);
            assert!(light.power > 0.0 && light.power < legacy.power);
            let (end, stroke) = match light.shape {
                UiLightShape::GradedSegment { end, stroke, end_ratio } |
                UiLightShape::ClippedGradedSegment { end, stroke, end_ratio, .. }
                    if !tail && end_ratio == 0.0 => (end, stroke),
                UiLightShape::FadedSegment { end, stroke } |
                UiLightShape::ClippedSegment { end, stroke, faded: true, .. } if tail => (end, stroke),
                _ => panic!("expected a finite capsule graded to zero"),
            };
            assert!((end[1] + stroke * 0.5 - clip[3]).abs() < 0.001);
            assert!((48.0 + (end[1] - 470.0) * (4.0 / 37.0) - end[0]).abs() < 0.001);
            assert!(make(501.0, 538.0, tail).fading_light(i, viewport, 1.0, clip, fade).is_none());
        }
    }

    #[test]
    fn last_bot_can_scroll_above_the_fade() {
        for height in [180.0, 240.0, 360.0, 800.0, 1382.0] {
            let layout = RailLayout::new(height);
            let fade = RailFade::new(layout.content_top, layout.content_bottom);
            let mask_height = layout.content_bottom - layout.content_top;
            let max_scroll = layout.rail_height() - mask_height;
            let desired_scroll = layout.content_top + layout.bot_y(BOT_COUNT - 1) - fade.start;
            assert!(desired_scroll <= max_scroll + 0.001);
            assert!(fade.start - MAX_MARK_OUTER >= layout.content_top - 0.001);
            let last_y = layout.content_top + layout.bot_y(BOT_COUNT - 1) - max_scroll;
            assert!(fade.mark_gain(last_y) > 0.999);
            if height >= 240.0 { assert!(last_y - MAX_MARK_OUTER >= layout.content_top - 0.001); }
        }
    }

    #[test]
    fn progressively_open_mark_and_caps_clear_the_rim() {
        let start = [0.0, 0.0];
        let end = [30.0, 40.0];
        let unselected = Mark::new(0.0);
        let selected = Mark::new(1.0);
        assert_eq!(selected.outer, 24.0);
        assert_eq!(selected.outer - selected.inner, 1.75);
        assert!(matches!(unselected.shape(), UiLightShape::Disc { radius } if radius == 3.0));
        let mut prev = 0.0;
        for weight in [0.01, 0.25, 0.5, 1.0] {
            let mark = Mark::new(weight);
            assert!(mark.inner > prev);
            assert!(matches!(mark.shape(), UiLightShape::Ring { radius, stroke } if (radius + stroke * 0.5 - mark.outer).abs() < 0.0001));
            let (a, b) = trim_segment(start, end, mark.outer, unselected.outer, SEGMENT_STROKE).unwrap();
            assert!((a[0].hypot(a[1]) - SEGMENT_STROKE * 0.5 - mark.outer).abs() < 0.0001);
            assert!(((end[0] - b[0]).hypot(end[1] - b[1]) - SEGMENT_STROKE * 0.5 - unselected.outer).abs() < 0.0001);
            prev = mark.inner;
        }
        assert!(trim_segment(start, [0.0, 12.0], 6.0, 6.0, SEGMENT_STROKE).is_none());
    }

    #[test]
    fn marks_links_and_tail_emit_only_the_owners_blue_or_gold() {
        use super::super::bots::{BLUE, GOLD};

        assert_ne!(BLUE, GOLD);
        let viewport = [120.0, 800.0];
        let layout = RailLayout::new(viewport[1]);
        let centers = std::array::from_fn(|i| Some([60.0, layout.bot_y(i)]));
        // Selection changes shape and power while the owner's hue stays fixed.
        for weights in [[0.0, 1.0], [0.35, 0.65], [1.0, 0.0]] {
            let marks = std::array::from_fn(|i| Mark::new(weights[i % 2]));
            for (i, segment) in rail_segments(centers, marks).into_iter().enumerate() {
                let expected = [BLUE, GOLD][i % 2];
                let weight = weights[i % 2];
                let mark = marks[i].light(i, centers[i].unwrap(), viewport, weight, 1.0);
                let link = segment.unwrap().light(i, viewport, 0.04);
                assert_eq!(mark.color, expected, "mark {}", BOTS[i].key);
                assert_eq!(link.color, expected, "outgoing light {}", link.id);
                if weight == 1.0 {
                    assert_eq!(mark.power, 1.87);
                }
            }
        }
    }

    #[test]
    fn measured_content_fits_caps_and_only_free_tail_fades() {
        let cap = SEGMENT_STROKE * 0.5;
        for height in [96.0, 180.0, 240.0, 800.0] {
            let layout = RailLayout::new(height);
            let centers = std::array::from_fn(|i| Some([0.0, layout.bot_y(i)]));
            // Worst-case clearance even during a selection transition.
            let marks = [Mark::new(1.0); BOT_COUNT];
            for (i, segment) in rail_segments(centers, marks).into_iter().enumerate() {
                let segment = segment.unwrap();
                assert!(marks[i].outer * 2.0 <= BOT_HIT);
                assert!(segment.start[1] < segment.end[1]);
                assert!((segment.start[1] - cap - (layout.bot_y(i) + marks[i].outer)).abs() < 0.001);
                let end = segment.end;
                let light = segment.light(i, [100.0, height], 1.0);
                match (light.id, light.shape) {
                    (250, UiLightShape::FadedSegment { .. }) => {
                        assert_eq!(i, BOT_COUNT - 1);
                        assert!(end[1] + cap <= layout.rail_height() + 0.001);
                    }
                    (id, UiLightShape::Segment { .. }) if id == BOTS[i].link => {
                        assert!(i < BOT_COUNT - 1);
                        assert!((end[1] + cap - (layout.bot_y(i + 1) - marks[i + 1].outer)).abs() < 0.001);
                    }
                    _ => panic!("unexpected rail emitter at {i}"),
                }
            }
        }
    }
}
