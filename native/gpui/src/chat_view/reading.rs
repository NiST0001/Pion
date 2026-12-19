//! Reading placements, physical edge gestures and measured scroll motion.

use std::{cell::Cell, rc::Rc, time::{Duration, Instant}};
use gpui::{Bounds, Pixels, px};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HistoryEdge { Top, Bottom }

#[derive(Debug, PartialEq)]
pub(crate) enum HistoryPlacement {
    Top,
    Bottom,
    FollowBottom,
    Extend { edge: HistoryEdge, previous_max: Pixels },
    Preserve { entry_id: String, relative_y: Pixels },
    Jump { entry_id: String },
    Keyword { row: usize, relative_y: Option<Pixels> },
    Restore(ReadingRestore),
}

#[derive(Debug, PartialEq)]
pub(crate) struct ReadingRestore {
    pub(crate) anchor: Option<ReadingRestoreAnchor>, // None: latest bottom
    pub(crate) live: Rc<Cell<bool>>,
}

#[derive(Debug, PartialEq)]
pub(crate) struct ReadingRestoreAnchor {
    pub(crate) user: String,
    pub(crate) relative_y: Pixels,
    pub(crate) legacy: bool,
    pub(crate) relay: Option<ReadingRelay>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ReadingRelay {
    pub(crate) entry: String,
    // This row's top relative to the *desired* reference, not the current scroll.
    pub(super) relative_y: Pixels,
    pub(super) height: Pixels,
    pub(super) viewport: Bounds<Pixels>,
    pub(super) clip: Bounds<Pixels>,
    pub(super) scale: f32,
}

/// A one-shot receipt armed by physical input and completed by measured layout.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct HistoryEdgeInput {
    pub selection: u64,
    pub edge: HistoryEdge,
    // Empty/tool-only physical windows still carry measured viewport input.
    // No SDK row is invented when there is no stable transcript anchor.
    pub anchor: Option<(String, Pixels)>,
    pub(super) scope: u64,
    pub(super) direction_generation: u64,
    pub(super) viewport: Bounds<Pixels>,
    pub(super) offset: gpui::Point<Pixels>,
    pub(super) max_y: Pixels,
}

impl HistoryEdgeInput {
    pub(crate) fn unanchored_placement(&self) -> HistoryPlacement {
        HistoryPlacement::Extend { edge: self.edge, previous_max: self.max_y }
    }
    pub(crate) fn prefetch_only(&self) -> bool {
        !history_edge_near(self.offset.y, self.max_y, self.edge,
            extension_distance(self.viewport.size.height, self.anchor.is_some()))
    }
}

#[derive(Clone, Copy)]
pub(super) enum EdgeStroke { Wheel(Instant), Touch, Key { repeat: bool } }

#[derive(Default)]
pub(super) struct EdgeLatch {
    pub(super) last: Option<(HistoryEdge, EdgeStroke)>,
}

impl EdgeLatch {
    pub(super) fn enter(&mut self, edge: HistoryEdge, stroke: EdgeStroke) -> bool {
        let previous = self.last;
        let accepted = match (stroke, previous) {
            (EdgeStroke::Key { repeat }, _) => !repeat,
            (EdgeStroke::Touch, Some((same, EdgeStroke::Touch))) => same != edge,
            (EdgeStroke::Wheel(now), Some((same, EdgeStroke::Wheel(last)))) =>
                same != edge || now.saturating_duration_since(last) >= Duration::from_millis(220),
            _ => true,
        };
        // Rejected wheel packets must not postpone the next physical stroke
        // forever during continuous scrolling. Host ticks never enter here.
        if accepted { self.last = Some((edge, stroke)); }
        accepted
    }
}

// Commit while the user still has two screens of measured content to scroll.
// A window without a visible SDK seam can only advance at the boundary.
pub(super) fn extension_distance(height: Pixels, anchored: bool) -> Pixels {
    if anchored { (height * 2.).max(px(96.)) } else { px(96.) }
}

pub(super) fn history_edge_near(offset_y: Pixels, max_y: Pixels, edge: HistoryEdge, distance: Pixels) -> bool {
    f32::from(offset_y).is_finite() && f32::from(max_y).is_finite() && max_y >= px(0.)
        && match edge { HistoryEdge::Top => offset_y.abs() <= distance,
            HistoryEdge::Bottom => (offset_y + max_y).abs() <= distance }
}

pub(super) fn history_edge_at(offset_y: Pixels, max_y: Pixels, edge: HistoryEdge) -> bool {
    history_edge_near(offset_y, max_y, edge, px(0.5))
}

// Match the tracked Div's range rounding for extents not yet admitted by it.
pub(super) fn history_scroll_max(content_height: Pixels, viewport_height: Pixels) -> Pixels {
    px(((f32::from(content_height - viewport_height) * 100.).round() / 100.).max(0.))
}

/// Compare generations only within the same scope. A route change (including
/// A→B→A) or host retirement starts a new scope, not a new gesture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct HistoryReadingGesture {
    pub scope: u64,
    pub generation: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct HistoryReadingMeasurement {
    pub anchor: Option<(String, Pixels)>,
    /// Bottom of the displayed window. The parent checks that it is latest.
    pub at_bottom: bool,
    pub following: bool,
    pub clip: Bounds<Pixels>,
    pub gesture: HistoryReadingGesture,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum HistoryReadingPlacementResult {
    Pending,
    Applied,
    Extend(HistoryEdge, Vec<ReadingRelay>),
    Unattainable,
    Retired,
}

pub(super) enum ReadingPlacement {
    Pending(HistoryPlacement),
    Prepared(HistoryPlacement, HistoryReadingPlacementResult),
    Finished(HistoryReadingPlacementResult),
}

#[derive(Clone, Copy)]
pub(super) enum BottomInput {
    // End explicitly seeks the tail; a stroke at a measured edge can also
    // keep its intent across output that grows before the next layout.
    Seek,
    Confirm(Pixels),
}

#[derive(Clone, Copy)]
pub(super) struct PendingBottomInput {
    pub(super) gesture: HistoryReadingGesture,
    pub(super) selection: Option<u64>,
    pub(super) input: BottomInput,
}

/// One explicit jump in a measured window. The next pose is a trial until
/// layout admits it; both visible-row layout and the scroll write use that pose.
#[derive(Clone, Copy)]
pub(super) struct HistoryJumpMotion {
    started: Instant,
    duration: f64,
    progress: f64,
    pub(super) expected: gpui::Point<Pixels>,
    pub(super) viewport: Bounds<Pixels>,
    pub(super) scale: f32,
}

impl HistoryJumpMotion {
    pub(super) fn step(previous: Option<Self>, now: Instant, old: gpui::Point<Pixels>, target: Pixels,
        viewport: Bounds<Pixels>, scale: f32,
    ) -> (Pixels, Option<Self>) {
        if previous.is_some_and(|p| p.expected != old || p.viewport != viewport || p.scale != scale) {
            return (old.y, None); // External scroll or layout owns the new pose.
        }
        let distance = f64::from(f32::from(target - old.y));
        let mut motion = previous.unwrap_or_else(|| Self {
            started: now, duration: (0.180 + distance.abs().sqrt() * 0.008).clamp(0.240, 0.480),
            progress: 0., expected: old, viewport, scale,
        });
        let t = (now.saturating_duration_since(motion.started).as_secs_f64() / motion.duration).min(1.);
        let progress = t * t * (3. - 2. * t);
        // Incremental easing follows a remeasured target from the displayed pose.
        if progress >= 1. { return (target, None); }
        let fraction = (progress - motion.progress).max(0.) / (1. - motion.progress);
        let y = old.y + px((distance * fraction) as f32);
        if (target - y).abs() <= px(0.5 / scale) { return (target, None); }
        motion.progress = progress;
        motion.expected.y = y;
        (y, Some(motion))
    }
}

// The layout owns the bottom. Only the unconsumed growth of the same
// streaming reply eases in; changes above it still compensate immediately.
pub(super) struct TailLift {
    pub(super) key: u64,
    pub(super) bytes: usize,
    pub(super) height: Pixels,
    pub(super) size: gpui::Size<Pixels>,
    pub(super) scale: f32,
    pub(super) last: Instant,
    pub(super) spring: pion_ui::scroll::SmoothScroll,
}

impl TailLift {
    pub(super) fn remaining(&self) -> Pixels {
        px((self.spring.target() - self.spring.position()) as f32)
    }
}
