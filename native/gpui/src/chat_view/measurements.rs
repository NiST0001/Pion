//! Virtual transcript geometry: occupied heights, placement trials, and visible-row prepaint.

use std::{collections::{BTreeSet, HashMap}, rc::Rc};

use gpui::{AnyElement, App, Bounds, Pixels, Window, px};

use super::{BackendHistoryRows, HistoryAnchor, HistoryGeometry, HistoryRailLayout, HistoryRowPose,
    HistoryTurnSample, MergePlacement, RevealProgress, VisibleMergeRows};
use super::super::{BottomInput, HistoryEdge, HistoryJumpMotion, HistoryPlacement, HistoryReadingGesture, HistoryReadingMeasurement,
    HistoryReadingPlacementResult, HistoryViewport, MergeRowIndex, ReadingPlacement, ReadingRelay, TranscriptRows,
    history_edge_at, history_scroll_max};

#[cfg(all(test, target_os = "linux"))]
#[path = "history_scroll_bench.rs"]
mod history_scroll_bench;
#[cfg(all(test, target_os = "linux"))]
#[path = "history_geometry_tests.rs"]
mod history_geometry_tests;
#[cfg(all(test, target_os = "linux"))]
#[path = "load_hotspots.rs"]
mod load_hotspots;

/// Occupied heights are hints until measured at the current width/DPI. Nearby
/// rows can warm layout without prepaint, hitboxes or glass; distant rows keep
/// spacer geometry. Keep the tracked ScrollHandle and its host-clock controller.
#[derive(Default)]
pub(super) struct HistoryMeasurements {
    rows: TranscriptRows,
    heights: Vec<Pixels>,
    exact: Vec<bool>,
    // Starts of unmeasured runs. Point checks stay O(1), and even a very
    // long measured turn can certify a span without walking its rows.
    gaps: BTreeSet<usize>,
    tops: Vec<Pixels>,
    cached_extent: Option<Pixels>,
    before_tail: Pixels,
    family: gpui::SharedString,
    code_family: gpui::SharedString,
    fallbacks: Option<gpui::FontFallbacks>,
    has_height: bool,
    width: Pixels,
    scale: f32,
    forced: bool,
    oneiron: bool,
    pub(super) resume: Option<HistoryPlacement>,
    preload: Option<HistoryPreload>,
    last_scroll: Option<(u64, gpui::Size<Pixels>, Pixels)>,
    pub(super) evicted: HashMap<usize, RevealProgress>,
}
impl HistoryMeasurements {
    pub(super) fn sync(&mut self, rows: &TranscriptRows, index: &MergeRowIndex) -> bool {
        if Rc::ptr_eq(&self.rows, rows) { return false; }
        self.preload = None;
        if Rc::ptr_eq(&self.rows.base, &rows.base) {
            let last = rows.len() - 1;
            self.evicted.remove(&last);
            if self.exact[last] {
                self.exact[last] = false;
                if last == 0 || self.exact[last - 1] { self.gaps.insert(last); }
            }
            self.rows = rows.clone();
            // The mounted keys and every other row entity remain valid.
            return false;
        }
        if self.rows.is_empty() {
            // A cold branch has no height receipts to reconcile. Seed the
            // existing estimates directly, without inspecting screen-off rows.
            self.heights.resize(rows.len(), px(96.));
            self.exact.resize(rows.len(), false);
            if !rows.is_empty() { self.gaps.insert(0); }
        } else {
            let old = MergeRowIndex::new(&self.rows.base);
            // A prepend moves the slots. Only the same immutable message can
            // use byte positions from a previous Markdown parse.
            self.evicted = self.evicted.drain().filter_map(|(i, progress)| {
                let before = &self.rows[i];
                let next = index.unique(before.merge_key()?)?;
                before.same_body(&rows[next]).then_some((next, progress))
            }).collect();
            let (heights, exact) = rows.iter().map(|row| row.merge_key().and_then(|key| {
                let i = old.unique(key)?;
                // A live delta invalidates exactness, not the occupied height of
                // the same row. Resetting a long reply to the cold estimate made
                // the parent clamp the offset on every publication.
                index.unique(key).is_some().then_some((self.heights[i], self.exact[i] && self.rows[i] == *row))
            }).unwrap_or((px(96.), false))).unzip();
            self.heights = heights;
            self.exact = exact;
            self.gaps = self.exact.iter().enumerate().filter_map(|(i, exact)|
                (!exact && (i == 0 || self.exact[i - 1])).then_some(i)).collect();
        }
        self.rows = rows.clone();
        self.cached_extent = None;
        true
    }
    fn set_measured(&mut self, index: usize, height: Pixels) {
        if f32::from(self.heights[index]).to_bits() != f32::from(height).to_bits() {
            self.heights[index] = height;
            self.cached_extent = if index + 1 == self.heights.len() && self.cached_extent.is_some() {
                self.has_height = self.before_tail > px(0.) || height > px(0.);
                Some(px(32.) + (self.before_tail + height) + px(18.) * index as f32)
            } else { None };
        }
        if !self.exact[index] {
            self.gaps.remove(&index);
            if self.exact.get(index + 1) == Some(&false) { self.gaps.insert(index + 1); }
            self.exact[index] = true;
        }
    }
    fn adopt_preload(&mut self, heights: &mut [(usize, Pixels)]) {
        // Keep old hints for a pane resize only discovered in prepaint.
        for (i, height) in heights {
            debug_assert!(!self.exact[*i]);
            let hint = self.heights[*i];
            self.set_measured(*i, *height);
            *height = hint;
        }
    }
    fn rollback_preload(&mut self, hints: Vec<(usize, Pixels)>) {
        for (i, hint) in hints {
            self.set_measured(i, hint);
            self.exact[i] = false;
            if i == 0 || self.exact[i - 1] { self.gaps.insert(i); }
            self.gaps.remove(&(i + 1));
        }
    }
    fn invalidate_exact(&mut self) {
        self.preload = None;
        self.exact.fill(false);
        self.gaps.clear();
        if !self.exact.is_empty() { self.gaps.insert(0); }
    }
    pub(super) fn extent(&mut self) -> Pixels {
        if let Some(extent) = self.cached_extent { return extent; }
        // Keep the original addition order for both the tops and the occupied
        // extent; deriving one from the other can change scroll rounding.
        let mut top = px(18.);
        self.tops.clear();
        self.tops.extend(self.heights.iter().map(|height| { let y = top; top += *height + px(18.); y }));
        let (last, prefix) = self.heights.split_last().map_or((px(0.), &[][..]), |(&last, prefix)| (last, prefix));
        self.before_tail = prefix.iter().copied().sum();
        let extent = px(32.) + (self.before_tail + last)
            + px(18.) * self.heights.len().saturating_sub(1) as f32;
        self.has_height = self.heights.iter().any(|&height| height > px(0.));
        self.cached_extent = Some(extent);
        extent
    }
    fn tops(&mut self) -> &[Pixels] {
        self.extent();
        &self.tops
    }
    fn index_at(&mut self, top: Pixels) -> usize {
        let tops = self.tops();
        tops.partition_point(|y| *y <= top).saturating_sub(1).min(tops.len().saturating_sub(1))
    }
    fn next_gap(&self, span: std::ops::RangeInclusive<usize>) -> Option<usize> {
        if span.is_empty() { return None; }
        if !self.exact[*span.start()] { return Some(*span.start()); }
        self.gaps.range(span).next().copied()
    }
    fn buffered_rows(&mut self, top: Pixels, height: Pixels) -> std::ops::Range<usize> {
        if self.heights.is_empty() || height <= px(0.) { return 0..0; }
        let margin = height.clamp(px(240.), px(1200.)) * 3.;
        let first = self.index_at((top - margin).max(px(0.)));
        let end = self.tops().partition_point(|y| *y < top + height + margin);
        first..end
    }

    /// Three viewports on either side, prepared nearest-first in small batches.
    /// The real visible range remains the only prepaint/reveal admission gate.
    fn preload_candidates(&mut self, top: Pixels, height: Pixels, visible: std::ops::Range<usize>,
        above: bool,
    ) -> Vec<usize> {
        let band = self.buffered_rows(top, height);
        let cold = |i: &usize| !self.exact[*i] || self.evicted.contains_key(i);
        let mut before = (band.start..visible.start.min(band.end)).rev().filter(|i| above && cold(i));
        let mut after = (visible.end.max(band.start)..band.end).filter(cold);
        let mut candidates = Vec::with_capacity(4);
        for _ in 0..2 {
            if let Some(i) = before.next() { candidates.push(i); }
            if let Some(i) = after.next() { candidates.push(i); }
        }
        candidates
    }
}

// Keep the reading edge or tail in place before the parent adopts the
// new scroll extent after a resize or a history update.
#[derive(Clone, Copy)]
enum ReflowAnchor {
    Row(usize, Pixels),
    Tail,
}

/// Borrow the settled frame geometry through all placement trials and receipt
/// queries. The only trial-dependent value is GPUI's snapped offset delta.
struct HistoryLayouts<'a> {
    measurements: &'a HistoryMeasurements,
    origin: gpui::Point<Pixels>,
    width: Pixels,
    snapped_offset: gpui::Point<Pixels>,
    // The exact intermediate pose whose visible rows were laid out this frame.
    jump_step: Option<(Pixels, Option<HistoryJumpMotion>)>,
    reflow: Option<ReflowAnchor>,
}
impl<'a> HistoryLayouts<'a> {
    fn at(&self, window: &Window) -> HistoryRowsAt<'a> {
        HistoryRowsAt { measurements: self.measurements, origin: self.origin, width: self.width,
            delta: window.pixel_snap_point(window.element_offset()) - self.snapped_offset }
    }
    fn bounds(&self, index: usize, window: &Window) -> Bounds<Pixels> {
        self.at(window).bounds(index)
    }
    fn is_exact(&self, index: usize) -> bool { self.measurements.exact[index] }
    fn exact_span(&self, start: usize, end: usize) -> bool {
        self.measurements.next_gap(start..=end).is_none()
    }
}

#[derive(Clone, Copy)]
pub(super) struct HistoryRowsAt<'a> {
    pub(super) measurements: &'a HistoryMeasurements,
    pub(super) origin: gpui::Point<Pixels>,
    pub(super) width: Pixels,
    pub(super) delta: gpui::Point<Pixels>,
}
impl<'a> HistoryRowsAt<'a> {
    fn project_top(&self, local: Pixels) -> Pixels {
        // Preserve both f32 additions, including their order and snapping.
        (self.origin.y + local) + self.delta.y
    }
    fn top(&self, index: usize) -> Pixels { self.project_top(self.measurements.tops[index]) }
    fn bounds(&self, index: usize) -> Bounds<Pixels> {
        Bounds::new(gpui::point((self.origin.x + px(0.)) + self.delta.x, self.top(index)),
            gpui::size(self.width, self.measurements.heights[index]))
    }
    fn end_at(&self, y: Pixels) -> usize {
        self.measurements.tops.partition_point(|&top| self.project_top(top) <= y)
    }
    fn pose(&self) -> HistoryRowPose {
        HistoryRowPose { origin: self.origin, width: self.width, delta: self.delta }
    }
    fn visible_range(&self, clip: Bounds<Pixels>) -> std::ops::Range<usize> {
        self.visible_range_between(clip.top(), clip.bottom())
    }
    fn visible_range_between(&self, top: Pixels, bottom: Pixels) -> std::ops::Range<usize> {
        let tops = &self.measurements.tops;
        let end = tops.partition_point(|&top| self.project_top(top) < bottom);
        // Search on successor tops rather than on bottoms: after f32
        // translation, variable-height bottoms need not be monotone. A
        // successor bounds the previous local bottom, up to one rounding;
        // allow that and the three projection/bottom additions in f64. The
        // clip test below still uses the exact f32 rectangle (including ties).
        let origin = f32::from(self.origin.y) as f64;
        let delta = f32::from(self.delta.y) as f64;
        let offset = origin + delta;
        let magnitude = origin.abs() + delta.abs() + f32::from(tops.last().copied().unwrap_or_default()) as f64;
        let rounding = 4. * f64::from(f32::EPSILON) * magnitude.max(1.);
        let clip_top = f32::from(top) as f64;
        let start = tops[..end].partition_point(|&top| offset + f32::from(top) as f64 + rounding <= clip_top)
            .saturating_sub(1);
        start..end
    }
    fn visible_exact(self, reference: Pixels, clip: Bounds<Pixels>) -> impl Iterator<Item = (usize, Pixels)> + 'a {
        self.visible_range(clip).filter_map(move |i| {
            if !self.measurements.exact[i] { return None; }
            let row = self.bounds(i);
            history_row_intersects(row, clip).then(|| (i, row.top() - reference))
        })
    }
}

#[cfg_attr(test, derive(Debug, PartialEq))]
struct MeasuredRows {
    top: Option<HistoryAnchor>,
    bottom: Option<HistoryAnchor>,
    anchor: Option<HistoryAnchor>,
    any_visible: bool,
    merge_rows: VisibleMergeRows,
}

/// Bounded measurements and their source frame, owned by the route's cache.
/// The optional placement belongs to one layout, never to the scroll intent.
pub(in crate::chat_view) struct HistoryPreload {
    heights: Vec<(usize, Pixels)>,
    merge: Option<MergePlacement>,
    generation: u64,
    gesture: HistoryReadingGesture,
    selection: Option<u64>,
    following: bool,
    viewport: Bounds<Pixels>,
    clip: Bounds<Pixels>,
    offset: gpui::Point<Pixels>,
    max_y: Pixels,
    window_size: gpui::Size<Pixels>,
    clearance: Pixels,
    top_inset: Pixels,
}

impl HistoryPreload {
    fn owns_position(&self, state: &HistoryViewport) -> bool {
        self.gesture == state.gesture && self.selection == state.selection && self.following == state.following
    }

    fn rollback_y(&self, state: &HistoryViewport, physical: gpui::Point<Pixels>, admitted_max: Pixels,
        restored_max: Pixels,
    ) -> Option<Pixels> {
        // Undo only the tracked Div's exact clamp attributable to this batch.
        if !self.owns_position(state) || self.following || physical.x != self.offset.x || physical.y != -admitted_max
            || self.offset.y >= physical.y { return None; }
        let y = self.offset.y.max(-restored_max);
        (y < physical.y).then_some(y)
    }
}

// GPUI's tracked Div supplies the admitted max. Newly measured shrinkage
// can tighten it now; growth becomes reachable on the next parent layout.
fn follow_offset(max: Pixels, admitted_height: Pixels, measured_height: Pixels) -> Pixels {
    -(max + (measured_height - admitted_height).min(px(0.))).max(px(0.))
}

fn clamp_preload_rollback(y: Pixels, occupied: Pixels, viewport_height: Pixels) -> Pixels {
    y.max(-history_scroll_max(occupied, viewport_height))
}

impl BackendHistoryRows {
    fn leading(&self) -> Pixels {
        // Empty notices provide their own in-flow inset above the rows element.
        if self.rows.is_empty() { px(0.) } else { self.top_inset }
    }

    fn row_origin(&self, mut origin: gpui::Point<Pixels>) -> gpui::Point<Pixels> {
        origin.y += self.leading();
        origin
    }

    pub(super) fn occupied_height(&self, rows_extent: Pixels, clearance: Pixels) -> Pixels {
        rows_extent + clearance + self.leading()
    }

    fn reading_reference(&self, viewport: Bounds<Pixels>) -> Pixels {
        // The new physical viewport starts above the old reading reference.
        // Keep entry-relative offsets anchored to the top of uncovered content.
        viewport.top() + self.top_inset
    }

    fn has_latest_tail(&self) -> bool {
        self.ready && self.rows.first().is_some_and(|row| row.latest_page)
    }

    fn can_preload(&self, state: &HistoryViewport) -> bool {
        self.ready && !self.blocked && state.generation == self.generation && state.input_enabled
            && state.placement.is_none() && state.merge_placement.is_none() && state.reading_placement.is_none()
            && state.pending_bottom_input.is_none() && !state.edge_pending && state.edge_input.is_none()
    }

    pub(super) fn adopt_preload(&self, measurements: &mut HistoryMeasurements, clearance: Pixels, window: &Window) -> Option<HistoryPreload> {
        let mut preload = measurements.preload.take()?;
        let state = self.viewport.borrow();
        let handle = &self.scroll.handle;
        // transcript_with_clearance retires the public geometry on each new
        // tree. Accept only that single transition and the unchanged handle.
        if !window.is_visible() || !(self.generation == preload.generation || self.generation == preload.generation.wrapping_add(1))
            || preload.gesture.scope != state.gesture.scope || preload.window_size != window.viewport_size()
            || preload.clearance != clearance || preload.top_inset != self.top_inset || measurements.scale != window.scale_factor()
            || measurements.forced != self.forced || measurements.oneiron != self.oneiron
        { return None; }
        if !self.can_preload(&state) || !preload.owns_position(&state)
            || preload.viewport != handle.bounds() || preload.offset != handle.offset() || preload.max_y != handle.max_offset().y
        {
            // At most one batch may be reused when the next settled frame
            // picks its own candidates and anchor. Never apply a stale anchor.
            measurements.preload = Some(preload);
            return None;
        }
        drop(state);
        let old_extent = measurements.extent();
        measurements.adopt_preload(&mut preload.heights);
        let delta = measurements.extent() - old_extent;
        // Don't let GPUI clamp a manual offset to the proposed extent before
        // we have a chance to verify the pane and apply the anchored offset.
        if !preload.following && handle.offset().y < -(preload.max_y + delta.min(px(0.))).max(px(0.)) {
            measurements.rollback_preload(preload.heights);
            return None;
        }
        Some(preload)
    }

    pub(super) fn preload_offset(&self, preload: &HistoryPreload, measurements: &HistoryMeasurements, bounds: Bounds<Pixels>,
        viewport: Bounds<Pixels>, clip: Bounds<Pixels>, window: &mut Window,
    ) -> Option<Pixels> {
        let width = (bounds.size.width - px(12.)).max(px(0.));
        let state = self.viewport.borrow();
        if !self.can_preload(&state) || !preload.owns_position(&state) || !window.is_visible()
            || viewport != preload.viewport || clip != preload.clip || width != measurements.width { return None; }
        drop(state);
        let handle = &self.scroll.handle;
        let offset = handle.offset();
        if preload.following { return Some(offset.y); } // The normal tail placement owns this frame.
        if offset != preload.offset { return None; }
        let Some(merge) = &preload.merge else { return Some(offset.y); };
        let layouts = HistoryLayouts { measurements, origin: self.row_origin(bounds.origin), width,
            snapped_offset: window.pixel_snap_point(window.element_offset()), jump_step: None, reflow: None };
        self.merge_offset(merge, &layouts, viewport, clip, offset, handle.max_offset().y, window)
    }

    pub(super) fn rollback_preload(&self, mut preload: HistoryPreload, measurements: &mut HistoryMeasurements,
        viewport: Bounds<Pixels>, clip: Bounds<Pixels>, clearance: Pixels, window: &Window,
    ) -> Option<Pixels> {
        measurements.rollback_preload(std::mem::take(&mut preload.heights));
        let state = self.viewport.borrow();
        if !self.can_preload(&state) || !window.is_visible()
            || clip.size.width <= px(0.) || clip.size.height <= px(0.) { return None; }
        let handle = &self.scroll.handle;
        // The new viewport is known now. Undo only the part of the clamp that
        // the rolled-back heights make reachable, even if admitted max is zero.
        let occupied = self.occupied_height(measurements.extent(), clearance);
        let restored_max = history_scroll_max(window.pixel_snap(occupied), viewport.size.height);
        preload.rollback_y(&state, handle.offset(), handle.max_offset().y, restored_max)
    }

    pub(super) fn prepaint_rows(&self, bounds: Bounds<Pixels>, snapped_offset: gpui::Point<Pixels>, viewport: Bounds<Pixels>,
        clip: Bounds<Pixels>, reading_clip: Bounds<Pixels>, clearance: Pixels, old_offset: gpui::Point<Pixels>,
        window: &mut Window, cx: &mut App,
    ) -> Vec<AnyElement> {
        let reading_visible = reading_clip.size.height > px(0.);
        {
            let mut state = self.viewport.borrow_mut();
            if state.generation == self.generation && state.jump_motion.is_some_and(|m|
                m.expected != old_offset || m.viewport != viewport || m.scale != window.scale_factor()
                || !reading_visible || !window.is_window_active() || gpui_base::active_focus_trap(window, cx).is_some())
            { state.cancel_jump_motion(); }
        }
        let mut measurements = self.scroll.measurements.borrow_mut();
        let layout_visible = window.is_visible();
        #[cfg(test)]
        let layout_visible = layout_visible || self.viewport.borrow().synthetic_layout;
        let can_measure = layout_visible && clip.size.width > px(0.) && clip.size.height > px(0.);
        if can_measure && self.ready && !self.blocked && !self.rows.is_empty() && measurements.resume.is_some() {
            let mut state = self.viewport.borrow_mut();
            if state.generation == self.generation && let Some(position) = measurements.resume.take()
                && state.gesture.generation == 0 && state.placement.is_none() && state.reading_placement.is_none()
            {
                match position {
                    HistoryPlacement::FollowBottom if self.has_latest_tail() => state.enter_follow(),
                    HistoryPlacement::Preserve { ref entry_id, .. } if self.merge_index.unique_sdk(entry_id).is_some() =>
                        state.placement = Some(position),
                    _ => {}
                }
            }
        }
        let (layouts, mut elements, settled, occupied) = self.layout_visible(bounds, snapped_offset, viewport, clip, reading_clip, clearance,
            &mut measurements, can_measure, window, cx);
        let layouts = &layouts;
        let handle = &self.scroll.handle;
        let mut offset = old_offset;
        let mut locate_keyword = None;
        let mut state = self.viewport.borrow_mut();
        let current = state.generation == self.generation;
        let visible = current && !self.blocked && window.is_visible()
            && clip.size.width > px(0.) && clip.size.height > px(0.);
        let paint_visible = current && !self.blocked && can_measure;
        let moving = current && (std::mem::take(&mut state.scroll_pending) || state.lift_remaining() > px(0.)
            || matches!(state.placement, Some(HistoryPlacement::Top | HistoryPlacement::Bottom | HistoryPlacement::FollowBottom
                | HistoryPlacement::Keyword { .. } | HistoryPlacement::Jump { .. })));
        let max = handle.max_offset().y;
        // The rollback trial may restore a position that the parent will admit
        // only on its next layout. Keep that frame out of the receipt path.
        let restoring_preload_range = old_offset.y < -max && old_offset != handle.offset();
        if visible && restoring_preload_range {
            // A row brought into view by the trial can shrink the rolled-back estimate.
            offset.y = clamp_preload_rollback(old_offset.y, window.pixel_snap(occupied), viewport.size.height);
            if settled { window.request_animation_frame(); }
        }
        let settled = settled && !restoring_preload_range;
        let range = if settled { max } else { history_scroll_max(window.pixel_snap(occupied), viewport.size.height) };
        if current {
            // A dirty layout withholds receipts, not physical input. A wheel
            // up must still be able to interrupt the tail during a live burst.
            state.input_enabled = visible && settled;
            state.measuring_visible = visible && !settled;
            state.reading_painted = false;
            state.rail_visible = visible && self.ready;
            state.rail_layout = None;
            state.bottom_clip = (state.rail_visible && reading_visible && !self.rows.is_empty()).then_some(reading_clip);
            let latest = self.has_latest_tail();
            state.latest_page = visible && latest;
            state.latest_layout = state.latest_page && settled;
            // This internal edge witness does not publish reading or rail
            // receipts. The tail row must have been measured in this pass.
            state.measuring_tail_max = (state.latest_page && !settled && !restoring_preload_range
                && elements.last().is_some_and(|(i, _)| *i + 1 == self.rows.len()))
                .then_some(range);
            if !state.latest_page { state.pending_bottom_input = None; }
            state.following &= latest;
            if state.settle_bottom_input(old_offset.y, max) { self.scroll.smooth.cancel(); }
            // A verified explicit return can take ownership even if a live
            // update is still measuring. Only anchor-based receipts wait.
            if visible && latest && state.placement == Some(HistoryPlacement::FollowBottom) {
                state.placement = None;
                self.scroll.smooth.cancel();
                state.enter_follow();
            }
            // Layout has already selected the rows around this SDK anchor.
            // Move their paint origin in the same frame, even if another row
            // changed height and the parent will accept the new extent later.
            if paint_visible && let Some(y) = self.preserved_origin(state.placement.as_ref(), layouts, viewport, old_offset, range, window) {
                offset.y = y;
                state.placement = None;
            }
            // Keyword positioning uses only painted layout, independently of
            // the reading/save receipt and physical input gates.
            if paint_visible && settled && let Some(HistoryPlacement::Keyword { row, relative_y }) =
                state.placement.take_if(|p| matches!(p, HistoryPlacement::Keyword { .. })) {
                if relative_y.is_none() { locate_keyword = Some(row); }
                offset.y = Self::placement_y(layouts.bounds(row, window), self.reading_reference(viewport),
                    old_offset, max, relative_y.unwrap_or(px(30.)), window);
            }
            let placement = if visible && settled { state.placement.take() } else { None };
            let merge = if visible && settled && reading_visible { state.merge_placement.take() } else { None };
            if !settled || !reading_visible { state.measured = None; }
            if !visible {
                state.cancel_jump_motion();
                // A temporarily empty clip has no geometry receipt. Keep the
                // request for the next owned layout; host retirement clears it.
                state.touch_pan = false;
            }
            if visible && settled {
                // Only the first displayed successful window defaults to the
                // tail. Cached/error frames and later updates never force it.
                let first = self.ready && !self.rows.is_empty() && !self.scroll.showed_rows.replace(true);
                let reading = state.reading_placement.take();
                let restoring = matches!(&reading, Some((_, ReadingPlacement::Pending(_))));
                let placement = placement.or_else(|| (reading.is_none() && first && state.gesture.generation == 0).then_some(
                    if latest { HistoryPlacement::FollowBottom } else { HistoryPlacement::Bottom }));
                if placement.is_some() || restoring { state.following = false; }
                state.reading_placement = match reading {
                    Some((token, ReadingPlacement::Pending(target))) if self.ready && reading_visible => {
                        let (y, result) = self.resolve_reading_placement(&target, layouts, viewport, reading_clip, old_offset, max, window);
                        if let Some(y) = y { offset.y = y; }
                        if latest && y == Some(-max) && result == HistoryReadingPlacementResult::Applied
                            && matches!(&target, HistoryPlacement::Restore(restore) if restore.anchor.is_none())
                        { state.enter_follow(); }
                        // A short Context window can exclude geometry needed
                        // by this anchor. Use a successful placement now; let
                        // the full window decide negative placement results.
                        let receipt = if result == HistoryReadingPlacementResult::Pending || (self.context_preview
                            && matches!(result, HistoryReadingPlacementResult::Unattainable | HistoryReadingPlacementResult::Extend(..)))
                        {
                            ReadingPlacement::Pending(target)
                        } else {
                            ReadingPlacement::Prepared(target, result)
                        };
                        Some((token, receipt))
                    }
                    other => other,
                };
                if let Some(placement) = placement {
                    offset.y = match placement {
                        HistoryPlacement::Top => px(0.),
                        HistoryPlacement::Bottom => -max,
                        HistoryPlacement::FollowBottom if latest => {
                            state.enter_follow();
                            old_offset.y
                        }
                        HistoryPlacement::FollowBottom => old_offset.y,
                        HistoryPlacement::Restore(_) | HistoryPlacement::Keyword { .. } => old_offset.y,
                        HistoryPlacement::Jump { entry_id } => {
                            if let Some(index) = self.unique_sdk_user(&entry_id).filter(|&i| layouts.is_exact(i)) {
                                let y = Self::placement_y(layouts.bounds(index, window), self.reading_reference(viewport), old_offset, max, px(0.), window);
                                let visible_target = window.with_element_offset(gpui::point(px(0.), y - old_offset.y), |window|
                                    history_row_relative_y(layouts.bounds(index, window), viewport, reading_clip).is_some());
                                if visible_target {
                                    if let Some((next, Some(motion))) = layouts.jump_step {
                                        state.jump_motion = Some(motion);
                                        state.placement = Some(HistoryPlacement::Jump { entry_id });
                                        next
                                    } else { state.jump_motion = None; y }
                                } else { state.jump_motion = None; old_offset.y }
                            } else { state.jump_motion = None; old_offset.y }
                        }
                        HistoryPlacement::Preserve { .. } | HistoryPlacement::Extend { .. } => old_offset.y,
                    };
                } else if !state.following && !restoring && self.ready && let Some(merge) = merge
                    && merge.gesture == state.gesture
                {
                    if let Some(y) = self.merge_offset(&merge, layouts, viewport, reading_clip, old_offset, max, window) {
                        offset.y = y;
                    }
                }
            }
            if paint_visible && let Some(anchor) = layouts.reflow {
                // Align prepaint, hit boxes and the next physical scroll in this
                // frame. Reading receipts still wait for the parent to settle.
                offset.y = match anchor {
                    ReflowAnchor::Tail => -range,
                    ReflowAnchor::Row(i, relative) => Self::placement_y(layouts.bounds(i, window),
                        self.reading_reference(viewport), old_offset, range, relative, window),
                };
            } else if visible && state.following {
                offset.y = if settled { -max } else { follow_offset(max, bounds.size.height, occupied) };
            }
            if visible && state.following && self.animate_reply(window, cx) && !restoring_preload_range
                && let Some((i, _)) = elements.last().filter(|(i, _)| *i + 1 == self.rows.len())
            {
                let measured = state.measuring_tail_max.unwrap_or(max);
                let lag = state.follow_growth(&self.rows[*i], layouts.measurements.heights[*i], measured,
                    viewport.size, window.scale_factor(), std::time::Instant::now());
                if lag > px(0.) {
                    // The new range may not be admitted until the next frame.
                    offset.y = offset.y.max((lag - measured).min(px(0.)));
                    window.request_animation_frame();
                }
            } else { state.tail_lift = None; }
        }
        // Prepending rows and subsequent height corrections
        // translate the active wheel trajectory along with the visible row.
        let scrolling = visible && state.direction.is_some() && !state.following
            && state.placement.is_none() && state.reading_placement.is_none();
        if scrolling { self.scroll.smooth.rebase_history(offset, window); }
        if offset != handle.offset() {
            if !scrolling { self.scroll.smooth.cancel(); }
            handle.set_offset(offset);
        }
        if visible && state.jump_motion.is_some() { window.request_animation_frame(); }
        let gesture = state.gesture;
        let following = state.following;
        drop(state);
        let max_y = handle.max_offset().y;

        let (top, preload) = window.with_element_offset(offset - old_offset, |window| {
            let mut preload = None;
            let rows_at = layouts.at(window);
            let top = clip.top() - rows_at.project_top(px(0.));
            if visible && settled {
                // Paint reads the same-frame Composer for both consumers.
                // Live rows can establish a drawer turn before the SDK rail is ready.
                let rail_clip = history_reading_clip(viewport, clip, self.top_inset, px(0.));
                self.viewport.borrow_mut().rail_layout = Some(HistoryRailLayout {
                    pose: rows_at.pose(), clip: rail_clip, viewport, offset, max_y, gesture,
                    rail_valid: self.ready, turn: HistoryTurnSample::Pending,
                });
            }
            // The reading receipt keeps its own clip and reference.
            if visible && settled && reading_visible {
                let MeasuredRows { top, bottom, anchor, any_visible, merge_rows } =
                    self.measure_rows(rows_at, viewport, reading_clip, self.ready && !following);
                let mut state = self.viewport.borrow_mut();
                if self.can_preload(&state) {
                    // The clip can begin in a gutter. Use a measured row
                    // that will actually prepaint, not index_at(clip.top()).
                    let anchor = merge_rows.iter().copied().find(|(key, _)| self.merge_index.unique(*key)
                        .is_some_and(|i| elements.binary_search_by_key(&i, |(i, _)| *i).is_ok()));
                    preload = Some((HistoryPreload { heights: Vec::new(), merge: None, generation: self.generation,
                        gesture, selection: state.selection, following, viewport, clip: reading_clip, offset, max_y, window_size: window.viewport_size(),
                        clearance, top_inset: self.top_inset },
                        anchor, rows_at.visible_range(clip), layouts.width));
                }
                state.measured = Some(HistoryGeometry {
                    ready: self.ready, gesture,
                    viewport, offset, top, bottom, max_y, merge_rows,
                    reading: (self.ready && any_visible).then_some(HistoryReadingMeasurement {
                        anchor, at_bottom: history_edge_at(offset.y, max_y, HistoryEdge::Bottom),
                        following, clip: reading_clip, gesture,
                    }),
                });
                let had_edge = state.edge_input.is_some();
                state.measure_edge_input(handle);
                if !had_edge && state.edge_input.is_some() { window.request_animation_frame(); }
            }
            let mut images = HashMap::new();
            let rows_at = layouts.at(window);
            elements.retain_mut(|(i, row)| {
                let bounds = rows_at.bounds(*i);
                if !paint_visible || history_row_relative_y(bounds, viewport, clip).is_none() { return false; }
                if let Some(strip) = &self.rows[*i].user_images {
                    for image in strip.images() { images.insert(image.id, image.clone()); }
                }
                row.prepaint_at(bounds.origin, window, cx);
                // All leaves of a measured bubble have their wrapped TextLayout
                // now, including those far below the first screen of a code block.
                if locate_keyword == Some(*i) && reading_visible
                    && let Some(marks) = self.selection.as_ref().and_then(|s| s.marks.as_ref())
                    && let Some(y) = marks.borrow_mut().line.take()
                    && (y < reading_clip.top() || y + px(36.) > reading_clip.bottom()) {
                    let relative_y = reading_clip.size.height * 0.35 - (y - bounds.top());
                    self.viewport.borrow_mut().placement = Some(HistoryPlacement::Keyword { row: *i, relative_y: Some(relative_y) });
                    window.request_animation_frame();
                }
                true
            });
            if paint_visible && self.show_metadata {
                use gpui::{AvailableSpace::Definite, point, size};
                let height = px(super::METADATA_HEIGHT);
                // The gap can remain visible after the bubble scrolls offscreen.
                // Keep it outside body measurement, hit geometry and reading receipts.
                for i in rows_at.visible_range(clip) {
                    if !layouts.is_exact(i) { continue; }
                    let row = rows_at.bounds(i);
                    let gap = if i + 1 == self.rows.len() { px(14.) } else { px(18.) };
                    let origin = point(row.left(), row.bottom() + (gap - height) * 0.5);
                    if !history_row_intersects(Bounds::new(origin, size(row.size.width, height)), clip) { continue; }
                    if let Some(mut label) = super::backend_row_metadata(&self.rows[i], self.forced, self.oneiron) {
                        label.prepaint_as_root(origin, size(Definite(row.size.width), Definite(height)), window, cx);
                        elements.push((i, label));
                    }
                }
            }
            for (id, image) in self.image_atlas.replace(images) {
                if !self.image_atlas.borrow().contains_key(&id) { let _ = window.drop_image(image); }
            }
            (top, preload)
        });
        // Compare final offsets only within a single visible scroll scope.
        // Returning to a route or changing pane size establishes a new baseline.
        if paint_visible && self.ready {
            let previous = measurements.last_scroll.replace((gesture.scope, viewport.size, offset.y));
            if moving && previous.is_some_and(|(scope, size, y)| scope == gesture.scope && size == viewport.size && y != offset.y) {
                let band = measurements.buffered_rows(top, viewport.size.height);
                self.entities.borrow_mut().retain(|_, entity| {
                    let content = &entity.read(cx).content;
                    if band.contains(&content.index) { return true; }
                    let progress = content.progress(&self.rows[content.index], self.markdown_now);
                    measurements.evicted.insert(content.index, progress);
                    false
                });
            }
        }
        let deferred = measurements.preload.take();
        if let Some((mut preload, anchor, visible, width)) = preload {
            let first = visible.start;
            let above = preload.following || anchor.is_some();
            for i in measurements.preload_candidates(top, viewport.size.height, visible, above) {
                // An existing disclosure can change height on the host clock.
                // Leave those rows to normal layout, including on re-exposure.
                if self.rows[i].turn_files.as_ref().is_some_and(|card|
                    self.turn_cards.borrow().contains_key(&card.changes.user_key)) { continue; }
                if measurements.exact[i] {
                    // Rebuild an evicted parse in the same four-row budget. Its
                    // measured height remains valid and needs no layout trial.
                    drop(self.render_row(i, true, Some(&mut measurements), window, cx));
                    continue;
                }
                let height = deferred.as_ref().and_then(|batch|
                    batch.heights.iter().find_map(|&(j, height)| (j == i).then_some(height)))
                    .unwrap_or_else(|| self.measure_row(i, width, Some(&mut measurements), window, cx));
                preload.heights.push((i, height));
            }
            if let Some(row) = anchor && preload.heights.iter().any(|&(i, _)| i < first) {
                preload.merge = Some(MergePlacement { gesture, rows: vec![row] });
            }
            if !preload.heights.is_empty() { measurements.preload = Some(preload); }
        }
        elements.into_iter().map(|(_, element)| element).collect()
    }

    fn measure_row(&self, i: usize, width: Pixels, resident: Option<&mut HistoryMeasurements>,
        window: &mut Window, cx: &mut App) -> Pixels {
        use gpui::{AvailableSpace, size};
        let mut element = self.render_row(i, true, resident, window, cx);
        element.layout_as_root(size(AvailableSpace::Definite(width), AvailableSpace::MinContent), window, cx).height.max(px(0.))
    }

    fn layout_row_window(&self, start: usize, reading_top: Pixels, height: Pixels, clearance: Pixels, width: Pixels,
        measurements: &mut HistoryMeasurements, window: &mut Window, cx: &mut App,
    ) -> Vec<(usize, AnyElement)> {
        use gpui::{AvailableSpace, size};
        let mut elements = Vec::new();
        let mut layout = |i, measurements: &mut HistoryMeasurements| {
            let mut element = self.render_row(i, false, Some(measurements), window, cx);
            let measured = element.layout_as_root(size(AvailableSpace::Definite(width), AvailableSpace::MinContent), window, cx);
            let height = measured.height.max(px(0.));
            measurements.set_measured(i, height);
            elements.push((i, element));
            height + px(18.)
        };
        // Pixel coverage, including offsets deep within a long row.
        let start_y = measurements.tops().get(start).copied().unwrap_or(px(18.));
        let mut y = start_y;
        let mut i = start;
        let bottom = reading_top + height;
        while i < self.rows.len() && y < bottom {
            y += layout(i, measurements);
            i += 1;
        }
        // Fill above the pivot, including the strip behind the topbar.
        // At the tail allow for the 14px last gap and Composer clearance.
        let mut above = start_y - reading_top;
        if i == self.rows.len() {
            above = above.max(height - (y - start_y + clearance - px(4.)));
        }
        let mut leading = start;
        while leading > 0 && above > px(0.) {
            leading -= 1;
            above -= layout(leading, measurements);
        }
        if leading < start { elements.sort_unstable_by_key(|(i, _)| *i); }
        elements
    }

    /// Keep the physical ScrollHandle, trial/snapping and relay geometry as one
    /// owner. A nested ListState introduces a second scroll domain; deferred
    /// root layout instead reuses the existing physical extent and host clock.
    fn layout_visible<'a>(&self, bounds: Bounds<Pixels>, snapped_offset: gpui::Point<Pixels>, viewport: Bounds<Pixels>, clip: Bounds<Pixels>,
        reading_clip: Bounds<Pixels>, clearance: Pixels, measurements: &'a mut HistoryMeasurements, can_measure: bool,
        window: &mut Window, cx: &mut App,
    ) -> (HistoryLayouts<'a>, Vec<(usize, AnyElement)>, bool, Pixels) {
        let width = (bounds.size.width - px(12.)).max(px(0.));
        let delta = window.pixel_snap_point(window.element_offset()) - snapped_offset;
        let origin = self.row_origin(bounds.origin);
        let current_top = clip.top() - (origin.y + delta.y);
        let mut paint_top = current_top;
        let reference = self.reading_reference(viewport);
        // Keep reflow and save anchors near the reading edge even as rows
        // above it continue to participate in the visible paint window.
        let read_shift = (reference - clip.top()).max(px(0.));
        let previous_start = measurements.index_at(current_top + read_shift);
        let previous_measured = measurements.exact.get(previous_start) == Some(&true);
        let resized = measurements.width != width && measurements.width > px(0.);
        let style = window.text_style();
        let family = style.font_family;
        let code_family = crate::p4_models::panel_style::CodeFont::family(cx);
        if measurements.family != family || measurements.code_family != code_family
            || measurements.fallbacks != style.font_fallbacks || measurements.width != width || measurements.scale != window.scale_factor()
            || measurements.forced != self.forced || measurements.oneiron != self.oneiron {
            measurements.family = family;
            measurements.code_family = code_family;
            measurements.fallbacks = style.font_fallbacks;
            measurements.width = width;
            measurements.scale = window.scale_factor();
            measurements.forced = self.forced;
            measurements.oneiron = self.oneiron;
            measurements.invalidate_exact();
        }
        let before = measurements.extent();
        let state = self.viewport.borrow();
        let placement = state.placement.as_ref().or_else(|| state.reading_placement.as_ref().and_then(|(_, placement)| {
            if let ReadingPlacement::Pending(target) = placement { Some(target) } else { None }
        }));
        let merge = state.merge_placement.as_ref().filter(|merge| !state.following && merge.gesture == state.gesture);
        let merge_anchor = merge.and_then(|merge| merge.rows.iter().find_map(|(key, y)| self.merge_index.unique(*key).map(|i| (i, *y))));
        let first = self.ready && !self.scroll.showed_rows.get() && state.gesture.generation == 0;
        let seek = state.generation == self.generation && !self.blocked && self.has_latest_tail()
            && matches!(state.current_bottom_input(), Some(BottomInput::Seek));
        let tail = (self.has_latest_tail() && state.following) || seek || first
            || matches!(placement, Some(HistoryPlacement::Bottom | HistoryPlacement::FollowBottom))
            || matches!(placement, Some(HistoryPlacement::Restore(restore)) if restore.anchor.is_none());
        let target = match placement {
            Some(HistoryPlacement::Keyword { row, .. }) => Some(*row),
            Some(HistoryPlacement::Jump { entry_id }) | Some(HistoryPlacement::Preserve { entry_id, .. }) =>
                self.merge_index.unique_sdk(entry_id),
            Some(HistoryPlacement::Restore(restore)) => restore.anchor.as_ref().and_then(|anchor|
                self.unique_sdk_user(&anchor.user).or_else(|| anchor.relay.as_ref()
                    .and_then(|relay| self.merge_index.unique_sdk(&relay.entry)))),
            _ => None,
        }.or_else(|| merge_anchor.map(|(i, _)| i));
        let occupied = self.occupied_height(before, clearance);
        let tail_top = (occupied - viewport.size.height).max(px(0.)) - self.leading();
        // GPUI snaps the two outer edges separately. Depending on the pane origin,
        // a fixed height can occupy either adjacent integer number of device pixels.
        let device_height = occupied.as_f32() * window.scale_factor();
        let actual = (bounds.size.height.as_f32() * window.scale_factor()).round();
        let admitted = (device_height.floor()..=device_height.ceil()).contains(&actual);
        let mut jump_step = None;
        let mut layout_height = viewport.size.height;
        let mut preserve_pivot = None;
        if let Some(i) = target.filter(|_| !seek) {
            let relative = match placement {
                Some(HistoryPlacement::Keyword { relative_y, .. }) => relative_y.unwrap_or(px(30.)),
                Some(HistoryPlacement::Preserve { relative_y, .. }) => *relative_y,
                Some(HistoryPlacement::Restore(restore)) => restore.anchor.as_ref().map_or(px(0.), |a|
                    if self.unique_sdk_user(&a.user).is_some() { a.relative_y }
                    else { a.relay.as_ref().map_or(a.relative_y, |relay| relay.relative_y) }),
                _ => merge_anchor.map_or(px(0.), |(_, y)| y),
            };
            let reference = match placement {
                Some(HistoryPlacement::Restore(restore)) if restore.anchor.as_ref().is_some_and(|anchor| anchor.legacy) =>
                    reading_clip.top() - viewport.top() + px((0.38 * f32::from(reading_clip.size.height)).min(260.)),
                _ => reference - viewport.top(),
            };
            // Page extensions can anchor either edge. Start at that row if
            // still in view, never walk from a seam already scrolled away.
            if matches!(placement, Some(HistoryPlacement::Preserve { .. }))
                && relative + reference < layout_height && relative + reference + measurements.heights[i] > px(0.)
            { preserve_pivot = Some(i); }
            // Animate only a measured path in the current window. A cold
            // target keeps its original direct layout/placement, without
            // animating over estimated rows or materializing the whole span.
            if matches!(placement, Some(HistoryPlacement::Jump { .. }))
                && can_measure && admitted && self.scroll.showed_rows.get()
                && !self.blocked && !self.forced && !cx.reduce_motion() && window.is_window_active()
                && gpui_base::active_focus_trap(window, cx).is_none()
                && measurements.next_gap(previous_start.min(i)..=previous_start.max(i)).is_none()
            {
                let rows = HistoryRowsAt { measurements, origin, width, delta };
                let old = self.scroll.handle.offset();
                let target = Self::placement_y(rows.bounds(i), self.reading_reference(viewport), old,
                    self.scroll.handle.max_offset().y, px(0.), window);
                let step = HistoryJumpMotion::step(state.jump_motion, std::time::Instant::now(), old,
                    target, viewport, window.scale_factor());
                let total = window.element_offset().y;
                paint_top = current_top - (window.pixel_snap(total + (step.0 - old.y)) - window.pixel_snap(total));
                jump_step = Some(step);
            } else { paint_top = measurements.tops()[i] - relative - reference; }
        } else if let Some(HistoryPlacement::Extend { edge: HistoryEdge::Top, previous_max }) = placement {
            paint_top += history_scroll_max(occupied, viewport.size.height) - *previous_max;
        } else if matches!(placement, Some(HistoryPlacement::Top)) {
            paint_top = -self.leading();
        } else if tail && !seek {
            // Include the strip still on screen above the final tail window.
            // Prepaint, hit testing and the rail will share the eased offset.
            let lag = if state.following && !resized { state.lift_remaining() } else { px(0.) };
            paint_top = tail_top - lag;
            layout_height += lag;
        }
        let restore_user = match placement {
            Some(HistoryPlacement::Restore(restore)) => restore.anchor.as_ref()
                .and_then(|anchor| self.unique_sdk_user(&anchor.user)),
            _ => None,
        };
        let restore_relay = match placement {
            Some(HistoryPlacement::Restore(restore)) => restore.anchor.as_ref()
                .and_then(|anchor| anchor.relay.as_ref())
                .and_then(|relay| self.merge_index.unique_sdk(&relay.entry)),
            _ => None,
        };
        let free = state.generation == self.generation && !self.blocked && self.scroll.showed_rows.get()
            && placement.is_none() && !seek;
        let compensate = free && merge.is_none() && !tail;
        // A refreshed row above the tail can grow by several screens without
        // a resize. Keep the last message in the layout and align it this frame.
        let align_tail = tail && !seek && target.is_none() && state.generation == self.generation && !self.blocked
            && (matches!(placement, Some(HistoryPlacement::Bottom | HistoryPlacement::FollowBottom))
                || matches!(placement, Some(HistoryPlacement::Restore(restore)) if restore.anchor.is_none())
                || (placement.is_none() && (first || state.following)));
        let mut reflow = if !can_measure || !self.ready || self.rows.is_empty() { None }
        else if align_tail {
            // A cold code block can span several screens. Measure from the
            // actual last row and align this paint, before the parent catches up.
            Some(ReflowAnchor::Tail)
        } else if free {
            if let Some((i, y)) = merge_anchor {
                Some(ReflowAnchor::Row(i, y))
            } else if compensate && !previous_measured && state.direction == Some(HistoryEdge::Top) {
                // Entering an unmeasured row from below: keep the already
                // visible successor in place, revealing the bottom of the row.
                (previous_start + 1..self.rows.len())
                    .take_while(|&i| measurements.tops[i] < current_top + viewport.size.height)
                    .find(|&i| measurements.exact[i])
                    .map(|i| ReflowAnchor::Row(i, origin.y + measurements.tops[i] + delta.y - reference))
            } else if resized && previous_measured && compensate {
                // A gap belongs to the next visible message, not the hidden
                // predecessor whose wrapping can change by several screens.
                let mut i = previous_start;
                if measurements.tops[i] + measurements.heights[i] <= current_top + read_shift
                    && measurements.exact.get(i + 1) == Some(&true) { i += 1; }
                Some(ReflowAnchor::Row(i, (origin.y + measurements.tops[i]) + delta.y - reference))
            } else { None }
        } else { None };
        drop(state);
        let mut seek_waiting = seek;
        if seek && can_measure {
            // Spend at most one inert layout on the target window. Filling its
            // first gap lets earlier rows make progress during recurring tail deltas.
            let span = measurements.index_at(tail_top)..=self.rows.len() - 1;
            if let Some(i) = measurements.next_gap(span.clone()) {
                measurements.set_measured(i, self.measure_row(i, width, None, window, cx));
            }
            // A same-height delta can finish the window on this frame. Any
            // new extent must wait for the parent, drawing at the physical offset.
            if admitted && measurements.next_gap(span).is_none() && measurements.extent() == before {
                seek_waiting = false;
                paint_top = tail_top;
            }
        }
        // Start at pixel coverage, including deep offsets within a turn. A
        // distant user anchor gets one necessary gap measurement per frame;
        // its entire turn never becomes a hidden root-layout fallback.
        let start = measurements.index_at(paint_top);
        let read_start = measurements.index_at(paint_top + read_shift);
        let anchor_start = restore_user.or(restore_relay)
            .or_else(|| (!tail).then(|| self.merge_index.users_before(read_start + 1).last().copied()).flatten());
        let necessary = anchor_start.map(|anchor|
            anchor.min(read_start).min(restore_relay.unwrap_or(read_start))..=anchor.max(read_start).max(restore_relay.unwrap_or(read_start)));
        // Lay out the reading edge first, even on first exposure. Measuring
        // the topbar strip or an earlier turn can move this whole slice.
        let compensate = compensate && reflow.is_none() && reading_clip.size.height > px(0.);
        let old_top = measurements.tops.get(read_start).copied();
        let mut elements = Vec::new();
        let mut jump_reflow = false;
        if can_measure {
            let pivot = match reflow {
                Some(ReflowAnchor::Row(i, _)) => i,
                // Start on the reply so an extra line still covers the old
                // upper edge while follow_growth eases in the new height.
                Some(ReflowAnchor::Tail) => self.rows.len() - 1,
                None if compensate => read_start,
                None => preserve_pivot.unwrap_or(start),
            };
            elements = self.layout_row_window(pivot, paint_top, layout_height, clearance, width, measurements, window, cx);
            jump_reflow = jump_step.is_some() && measurements.extent() != before;
            if jump_reflow || (seek && !seek_waiting && measurements.extent() != before) {
                // Even a measured row can change on layout (e.g. a disclosure).
                // Keep this frame at the physical offset and let the parent admit it.
                seek_waiting |= seek;
                let start = measurements.index_at(current_top);
                elements = self.layout_row_window(start, current_top, viewport.size.height, clearance, width, measurements, window, cx);
            }
            // Anchor save can also use one necessary, inert layout.
            if let Some(i) = necessary.clone().and_then(|span| measurements.next_gap(span)) {
                measurements.set_measured(i, self.measure_row(i, width, None, window, cx));
            }
        }
        let necessary_pending = necessary.is_some_and(|necessary| measurements.next_gap(necessary).is_some());
        let after = measurements.extent();
        if compensate && let Some(old) = old_top && measurements.tops[read_start] != old
            && measurements.exact[read_start] && let Some(key) = self.rows[read_start].merge_key()
            && self.merge_index.unique(key) == Some(read_start)
        {
            // A gap above the reader can finish measuring just after the drag.
            // Keep its displacement out of this paint as well as the next one.
            let relative = (origin.y + old) + delta.y - reference;
            if self.ready { reflow = Some(ReflowAnchor::Row(read_start, relative)); }
            let mut state = self.viewport.borrow_mut();
            state.merge_placement = Some(MergePlacement { gesture: state.gesture, rows: vec![(key, relative)] });
        }
        let settled = !seek_waiting && !jump_reflow && after == before && admitted;
        // Once the parent agrees, merge_offset can try all shared witnesses.
        if settled && merge_anchor.is_some() && !resized { reflow = None; }
        let layouts = HistoryLayouts { measurements, origin, width, snapped_offset, jump_step, reflow };
        // GPUI ignores refresh() during prepaint. Let the parent adopt the
        // new extent even with no wheel, token or animation to wake the view.
        if (!settled || necessary_pending) && can_measure { window.request_animation_frame(); }
        (layouts, elements, settled, self.occupied_height(after, clearance))
    }

    fn measure_rows(&self, rows_at: HistoryRowsAt<'_>, viewport: Bounds<Pixels>, clip: Bounds<Pixels>,
        collect_merge_rows: bool,
    ) -> MeasuredRows {
        let (mut top, mut bottom) = (None, None);
        let mut any_visible = false;
        let mut merge_rows = Vec::new();
        let reference = self.reading_reference(viewport);
        for (i, y) in rows_at.visible_exact(reference, clip) {
            let entry = &self.rows[i];
            any_visible = true;
            if let Some(id) = entry.sdk_id.as_deref().filter(|id| !id.is_empty()) {
                top.get_or_insert((id, y));
                bottom = Some((id, y));
            }
            if collect_merge_rows && f32::from(y).is_finite()
                && let Some(key) = entry.merge_key() && self.merge_index.unique(key).is_some()
            {
                merge_rows.push((key, y));
            }
        }
        let anchor = any_visible.then(|| self.reading_anchor(rows_at, reference)).flatten();
        let owned = |(id, y): (&str, Pixels)| (id.to_owned(), y);
        MeasuredRows { top: top.map(owned), bottom: bottom.map(owned), anchor: anchor.map(owned), any_visible, merge_rows }
    }

    pub(super) fn reading_turn(&self, rows: HistoryRowsAt<'_>, mut clip: Bounds<Pixels>, composer_top: Option<Pixels>) -> HistoryTurnSample {
        use HistoryTurnSample::*;
        let empty = Measured { sdk_id: None, user_key: None };
        let Some(top) = composer_top.filter(|y| f32::from(*y).is_finite()) else { return Pending; };
        // Take the real strip above the Composer; a row starting exactly at
        // the upper edge is covered, while a fragment strictly above counts.
        let reference = top.min(clip.bottom());
        clip.size.height = (reference - clip.top()).max(px(0.));
        if clip.size.height <= px(0.) { return Retired; }
        let span = rows.visible_range_between(clip.top(), reference);
        if span.is_empty() { return empty; }
        let witness = span.clone().rev().find(|&i| rows.measurements.exact[i]
            && history_row_relative_y(rows.bounds(i), clip, clip).is_some());
        let end = span.end;
        let Some(witness) = witness else {
            return if rows.measurements.next_gap(span.start..=end - 1).is_some() { Pending } else { empty };
        };
        if rows.measurements.next_gap(witness..=end - 1).is_some() { return Pending; }
        // Any earlier row is above this measured visible witness by row order.
        // This also handles a long reply whose opening user is offscreen at tail.
        let Some((&i, older)) = self.merge_index.users_before(end).split_last() else { return empty; };
        if older.last().is_some_and(|&j| rows.top(j) == rows.top(i)) { return empty; }
        let sdk_id = self.rows[i].sdk_id.as_ref().filter(|id| self.unique_sdk_user(id) == Some(i)).cloned();
        let user_key = self.rows[i].render_key.filter(|&key| self.merge_index.unique_render_user(&self.rows.base, key) == Some(i));
        Measured { sdk_id, user_key }
    }

    fn reading_anchor<'a>(&'a self, rows_at: HistoryRowsAt<'_>, reference: Pixels) -> Option<(&'a str, Pixels)> {
        let end = rows_at.end_at(reference);
        // Include clipped, estimated and unpersisted users. A newer user
        // shadows the old SDK row even if the new one cannot save a receipt.
        let (&i, older) = self.merge_index.users_before(end).split_last()?;
        let y = rows_at.top(i) - reference;
        if older.last().is_some_and(|&j| rows_at.top(j) - reference == y) { return None; }
        let id = self.rows[i].sdk_id.as_deref()?;
        if self.unique_sdk_user(id) != Some(i) || rows_at.measurements.next_gap(i..=end - 1).is_some() { return None; }
        Some((id, y))
    }

    fn unique_sdk_user(&self, entry_id: &str) -> Option<usize> {
        self.merge_index.unique_sdk_user(&self.rows.base, entry_id)
    }

    fn merge_offset(&self, merge: &MergePlacement, layouts: &HistoryLayouts<'_>, viewport: Bounds<Pixels>,
        clip: Bounds<Pixels>, old: gpui::Point<Pixels>, max: Pixels, window: &mut Window,
    ) -> Option<Pixels> {
        // The first retained visible row with a reachable measured top wins.
        let epsilon = px(0.5 / window.scale_factor());
        let reference = self.reading_reference(viewport);
        let exposed_y = |row: Bounds<Pixels>| history_row_intersects(row, clip).then(|| row.top() - reference);
        merge.rows.iter().find_map(|&(key, relative_y)| {
            let index = self.merge_index.unique(key).filter(|&i| layouts.is_exact(i))?;
            let layout = layouts.bounds(index, window);
            if exposed_y(layout) == Some(relative_y) { return Some(old.y); }
            let y = Self::placement_y(layout, reference, old, max, relative_y, window);
            let actual = window.with_element_offset(gpui::point(px(0.), y - old.y), |window| exposed_y(layouts.bounds(index, window)));
            actual.filter(|&actual| (actual - relative_y).abs() <= epsilon).map(|_| y)
        })
    }

    fn preserved_origin(&self, placement: Option<&HistoryPlacement>, layouts: &HistoryLayouts<'_>,
        viewport: Bounds<Pixels>, old: gpui::Point<Pixels>, max: Pixels, window: &mut Window,
    ) -> Option<Pixels> {
        if let Some(HistoryPlacement::Extend { edge, previous_max }) = placement {
            let shift = if *edge == HistoryEdge::Top { max - *previous_max } else { px(0.) };
            return Some((old.y - shift).clamp(-max, px(0.)));
        }
        let HistoryPlacement::Preserve { entry_id, relative_y } = placement? else { return None; };
        let index = self.merge_index.unique_sdk(entry_id)?;
        Some(Self::placement_y(layouts.bounds(index, window), self.reading_reference(viewport),
            old, max, *relative_y, window))
    }

    fn placement_y(layout: Bounds<Pixels>, reference: Pixels, old: gpui::Point<Pixels>, max: Pixels,
        relative_y: Pixels, window: &mut Window,
    ) -> Pixels {
        // Strip GPUI's snapped total offset before solving for raw scroll y.
        let total = window.element_offset().y;
        let top = layout.top() - window.pixel_snap(total) + (total - old.y);
        (reference + relative_y - top).clamp(-max, px(0.))
    }

    fn resolve_reading_placement(&self, placement: &HistoryPlacement, layouts: &HistoryLayouts<'_>,
        viewport: Bounds<Pixels>, clip: Bounds<Pixels>, old: gpui::Point<Pixels>, max: Pixels,
        window: &mut Window,
    ) -> (Option<Pixels>, HistoryReadingPlacementResult) {
        use HistoryReadingPlacementResult::*;
        let HistoryPlacement::Restore(restore) = placement else {
            let y = self.reading_placement_offset(placement, layouts, viewport, clip, old, max, window);
            return (y, if y.is_some() { Applied } else { Unattainable });
        };
        if !restore.live.get() { return (None, Retired); }
        let Some(anchor) = &restore.anchor else {
            let y = self.reading_placement_offset(&HistoryPlacement::Bottom, layouts, viewport, clip, old, max, window);
            return (y, if y.is_some() { Applied } else { Pending });
        };
        let fail = (None, Unattainable);
        if !anchor.legacy && anchor.relative_y > px(0.) { return fail; }
        let scale = window.scale_factor();
        let epsilon = px(0.5 / scale);
        let reference = if anchor.legacy {
            // Electron used top clearance + min(38% of the unobscured
            // viewport, 260px). The glass transcript supplies its real clip.
            clip.top() + px((0.38 * f32::from(clip.size.height)).min(260.))
        } else {
            self.reading_reference(viewport)
        };
        if reference < clip.top() || reference >= clip.bottom() { return (None, Pending); }
        let rows_at = layouts.at(window);
        if !layouts.measurements.has_height { return (None, Pending); }
        let unique = |id: &str| self.merge_index.unique_sdk(id);
        let user = self.unique_sdk_user(&anchor.user);
        if user.is_none() && unique(&anchor.user).is_some() { return fail; }
        let (i, relative_y) = if let Some(relay) = &anchor.relay {
            let Some(i) = unique(&relay.entry) else { return fail; };
            if !layouts.is_exact(i) { return (None, Pending); }
            if relay.viewport != viewport || relay.clip != clip || relay.scale != scale
                || (relay.height - rows_at.bounds(i).size.height).abs() > epsilon { return fail; }
            if let Some(u) = user {
                if !layouts.exact_span(u.min(i), u.max(i)) { return (None, Pending); }
                if (rows_at.top(u) - rows_at.top(i) + relay.relative_y - anchor.relative_y).abs() > epsilon {
                    return fail;
                }
                (u, anchor.relative_y)
            } else {
                (i, relay.relative_y)
            }
        } else {
            let Some(i) = user else { return fail; };
            (i, anchor.relative_y)
        };
        if !layouts.is_exact(i) || rows_at.bounds(i).size.height <= px(0.) { return (None, Pending); }
        let target = rows_at.top(i) - relative_y;
        let end = rows_at.end_at(target).max(i + 1);
        if !layouts.exact_span(i, end - 1) { return (None, Pending); }
        let total = window.element_offset().y;
        let top = rows_at.top(i) - window.pixel_snap(total) + (total - old.y);
        let desired = reference + relative_y - top;
        if !f32::from(desired).is_finite() { return fail; }
        // Test the turn at the intended reference, even when it extends beyond
        // this window. A later user (including an unpersisted user) ends it.
        if self.merge_index.next_turn_break(user.map_or(0, |u| u + 1))
            .is_some_and(|j| rows_at.top(j) <= target) { return fail; }
        if desired < -max - epsilon || desired > epsilon {
            let edge = if desired < -max { HistoryEdge::Bottom } else { HistoryEdge::Top };
            // Reverse extension keeps the original user in the overlap;
            // forward extension may hand off any contiguous measured row.
            let range = match edge {
                HistoryEdge::Top => i..i + usize::from(user == Some(i)),
                HistoryEdge::Bottom => i..layouts.measurements.next_gap(i..=self.rows.len() - 1).unwrap_or(self.rows.len()),
            };
            let candidates = range.filter_map(|j| {
                let entry = self.rows[j].sdk_id.as_ref()?;
                let height = rows_at.bounds(j).size.height;
                if unique(entry) != Some(j) || height <= px(0.) { return None; }
                Some(ReadingRelay { entry: entry.clone(), relative_y: rows_at.top(j) - target,
                    height, viewport, clip, scale })
            }).collect();
            return (None, Extend(edge, candidates));
        }
        let y = desired.clamp(-max, px(0.));
        let valid = window.with_element_offset(gpui::point(px(0.), y - old.y), |window| {
            let actual = layouts.bounds(i, window).top() - reference;
            (actual - relative_y).abs() <= epsilon
                && layouts.at(window).visible_exact(reference, clip).next().is_some()
        });
        if valid { (Some(y), Applied) } else { fail }
    }

    fn reading_placement_offset(&self, placement: &HistoryPlacement, layouts: &HistoryLayouts<'_>,
        viewport: Bounds<Pixels>, clip: Bounds<Pixels>, old: gpui::Point<Pixels>, max: Pixels,
        window: &mut Window,
    ) -> Option<Pixels> {
        let epsilon = px(0.5 / window.scale_factor());
        let (y, expected) = match placement {
            HistoryPlacement::Bottom => (-max, None),
            HistoryPlacement::Preserve { entry_id, relative_y } => {
                if !f32::from(*relative_y).is_finite() || *relative_y > px(0.) { return None; }
                let index = self.unique_sdk_user(entry_id)?;
                if !layouts.is_exact(index) { return None; }
                let layout = layouts.bounds(index, window);
                let y = Self::placement_y(layout, self.reading_reference(viewport), old, max, *relative_y, window);
                (y, Some((entry_id, *relative_y)))
            }
            HistoryPlacement::Top | HistoryPlacement::FollowBottom | HistoryPlacement::Extend { .. }
                | HistoryPlacement::Keyword { .. } | HistoryPlacement::Jump { .. } | HistoryPlacement::Restore(_) => return None,
        };
        // Trial the in-range candidate under GPUI's actual snapping before
        // changing the handle or prepainting any rows. A clamp alone proves nothing.
        let MeasuredRows { anchor, any_visible, .. } = window.with_element_offset(gpui::point(px(0.), y - old.y), |window| {
            self.measure_rows(layouts.at(window), viewport, clip, false)
        });
        if !any_visible { return None; }
        if let Some((entry_id, requested)) = expected {
            let (actual_id, actual_y) = anchor?;
            if &actual_id != entry_id || (actual_y - requested).abs() > epsilon { return None; }
        }
        Some(y)
    }
}

pub(super) fn history_reading_clip(viewport: Bounds<Pixels>, mut clip: Bounds<Pixels>, top_inset: Pixels, clearance: Pixels) -> Bounds<Pixels> {
    if top_inset > px(0.) || clearance > px(0.) {
        let bottom = clip.bottom().min(viewport.bottom() - clearance);
        clip.origin.y = clip.top().max(viewport.top() + top_inset);
        clip.size.height = (bottom - clip.top()).max(px(0.));
    }
    clip
}

fn history_row_intersects(row: Bounds<Pixels>, clip: Bounds<Pixels>) -> bool {
    let visible = row.intersect(&clip);
    visible.size.width > px(0.) && visible.size.height > px(0.)
}

fn history_row_relative_y(row: Bounds<Pixels>, viewport: Bounds<Pixels>, clip: Bounds<Pixels>) -> Option<Pixels> {
    history_row_intersects(row, clip).then(|| row.top() - viewport.top())
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::content_row;
    use super::super::super::BackendRow;

    #[test]
    fn floating_history_clearance_only_removes_covered_rows_from_reading() {
        use gpui::{point, size};
        let viewport = Bounds::new(point(px(60.), px(20.)), size(px(260.), px(300.)));
        let paint_clip = Bounds::new(point(px(60.), px(40.)), size(px(260.), px(260.)));
        let reading_clip = history_reading_clip(viewport, paint_clip, px(91.), px(80.));
        assert_eq!(reading_clip.top(), px(111.));
        assert_eq!(reading_clip.bottom(), px(240.));
        assert_eq!(history_reading_clip(viewport, paint_clip, px(0.), px(0.)), paint_clip);
        assert_eq!(history_reading_clip(viewport, paint_clip, px(91.), px(300.)).size.height, px(0.));

        let exposed = Bounds::new(point(px(60.), px(120.)), size(px(200.), px(40.)));
        let under_header = Bounds::new(point(px(60.), px(50.)), size(px(200.), px(40.)));
        let under_composer = Bounds::new(point(px(60.), px(250.)), size(px(200.), px(40.)));
        assert_eq!(history_row_relative_y(exposed, viewport, reading_clip), Some(px(100.)));
        for covered in [under_header, under_composer] {
            assert_eq!(history_row_relative_y(covered, viewport, reading_clip), None);
            assert!(history_row_relative_y(covered, viewport, paint_clip).is_some());
        }
    }

    #[test]
    fn history_spacers_keep_unique_hints_without_certifying_changed_rows() {
        let rows: TranscriptRows = (1..=3).map(|key| BackendRow {
            render_key: Some(key), ..content_row("body", true)
        }).collect::<Vec<_>>().into();
        let mut cache = HistoryMeasurements::default();
        assert_eq!(cache.extent(), px(32.));
        assert!(cache.sync(&rows, &MergeRowIndex::new(&rows.base)));
        assert_eq!(cache.heights, vec![px(96.); 3]);
        assert_eq!(cache.next_gap(1..=2), Some(1));
        for (i, height) in [31.25, 418.5, 79.125].into_iter().enumerate() {
            cache.set_measured(i, px(height));
        }
        assert_eq!(cache.tops(), &[px(18.), px(67.25), px(503.75)]);
        assert_eq!(cache.extent(), px(596.875));
        assert_eq!(cache.index_at(px(400.)), 1);
        assert!(!cache.sync(&rows, &MergeRowIndex::new(&rows.base)));
        cache.invalidate_exact();
        for (i, height) in [31.25, 418.5, 79.125].into_iter().enumerate() {
            cache.set_measured(i, px(height));
        }
        assert!(cache.exact[1]);
        assert_eq!(cache.cached_extent, Some(px(596.875)));
        cache.evicted.insert(0, RevealProgress::default());
        cache.evicted.insert(1, RevealProgress::default());
        let changed: TranscriptRows = vec![rows[2].clone(), rows[0].clone(), BackendRow {
            text: "height changed".into(), ..rows[1].clone()
        }].into();
        cache.sync(&changed, &MergeRowIndex::new(&changed.base));
        assert_eq!(cache.evicted.len(), 1);
        assert!(cache.evicted.contains_key(&1), "only unchanged text retains its cursor after moving");
        assert_eq!(cache.heights, vec![px(79.125), px(31.25), px(418.5)]);
        assert_eq!(cache.exact, vec![true, true, false]);
        assert_eq!(cache.tops(), &[px(18.), px(115.125), px(164.375)]);
        assert_eq!(cache.extent(), px(596.875));
        let duplicate: TranscriptRows = vec![rows[0].clone(), rows[0].clone()].into();
        cache.sync(&duplicate, &MergeRowIndex::new(&duplicate.base));
        assert!(cache.evicted.is_empty());
        assert_eq!(cache.exact, vec![false, false]);
    }

    #[test]
    fn history_anchor_gap_work_is_bounded_and_dormant_outside_the_necessary_span() {
        let mut cache = HistoryMeasurements::default();
        cache.heights = vec![px(96.); 10_002];
        cache.exact = vec![false; 10_002];
        cache.invalidate_exact();
        let old_top = cache.tops()[9_999];
        assert_eq!(cache.index_at(old_top + px(114.)), 10_000);
        // A deep turn starts at its pixel-visible row, with one extra gap per
        // frame. Equal measured heights still retire work and eventually stop.
        assert_eq!(cache.next_gap(9_998..=10_000), Some(9_998));
        cache.set_measured(9_998, px(96.));
        assert_eq!(cache.next_gap(9_998..=10_000), Some(9_999));
        cache.set_measured(9_999, px(80_000.));
        assert_eq!(cache.index_at(old_top + px(70_000.)), 9_999);
        cache.set_measured(10_000, px(96.));
        assert_eq!(cache.next_gap(9_998..=10_000), None);
        assert!(!cache.exact[0]);
        // Width/DPI invalidation renews precisely the necessary interval.
        cache.invalidate_exact();
        assert_eq!(cache.next_gap(9_998..=10_000), Some(9_998));
    }

    #[test]
    fn history_virtual_layout_keeps_offscreen_roots_inert_and_reading_receipts_measured() {
        let element = include_str!("history_rows.rs").split("impl Element for BackendHistoryRows {").nth(1).unwrap();
        let request = element.split("fn request_layout(").nth(1).unwrap().split("fn prepaint(").next().unwrap();
        assert!(request.contains("window.request_layout(style, [], cx)"));
        assert!(!request.contains("row.request_layout("));
        assert!(request.find("self.adopt_preload(").unwrap() < request.find(".h(self.occupied_height(").unwrap());
        let source = include_str!("measurements.rs");
        let prepaint = source.split("fn prepaint_rows(&self").nth(1).unwrap().split("fn layout_visible").next().unwrap();
        assert!(prepaint.contains("if visible && settled"));
        assert!(prepaint.contains("history_row_relative_y(bounds, viewport, clip).is_none() { return false; }"));
        assert!(prepaint.contains("row.prepaint_at(bounds.origin, window, cx)"));
        let layout = source.split("fn layout_visible<'a>(&self").nth(1).unwrap().split("fn measure_rows").next().unwrap();
        let row_window = source.split("fn layout_row_window(&self").nth(1).unwrap().split("fn layout_visible").next().unwrap();
        assert!(row_window.contains("while i < self.rows.len() && y < bottom"));
        assert!(layout.contains("self.layout_row_window("));
        assert!(layout.contains("merge_placement = Some(MergePlacement"));
        assert!(layout.contains("let start = measurements.index_at(paint_top)"));
        assert!(!layout.contains("let start = target.unwrap_or_else"));
        assert!(layout.contains("measurements.next_gap(necessary)"));
        assert!(layout.contains("if (!settled || necessary_pending) && can_measure { window.request_animation_frame(); }"));
        assert!(layout.contains("None if compensate => read_start"));
        assert!(!layout.contains("preload_candidates("));
        let preload = prepaint.split("for i in measurements.preload_candidates").nth(1).unwrap()
            .split("fn measure_row").next().unwrap();
        assert!(preload.contains("self.measure_row("));
        assert!(preload.contains("measurements.preload = Some(preload)"));
        assert!(!preload.contains("set_measured("));
        assert!(!preload.contains("window.refresh("));
        assert!(!preload.contains("prepaint_at("));
    }

    #[test]
    fn history_anchor_uses_full_row_top_and_requires_a_visible_intersection() {
        let bounds = |top, bottom| Bounds::from_corners(gpui::point(px(0.), px(top)), gpui::point(px(100.), px(bottom)));
        let viewport = bounds(100., 200.);
        let clip = bounds(112., 180.);
        assert_eq!(history_row_relative_y(bounds(83.5, 113.), viewport, clip), Some(px(-16.5)));
        assert_eq!(history_row_relative_y(bounds(179., 220.), viewport, clip), Some(px(79.)));
        assert_eq!(history_row_relative_y(bounds(83.5, 112.), viewport, clip), None);
        assert_eq!(history_row_relative_y(bounds(180., 220.), viewport, clip), None);
    }
}
