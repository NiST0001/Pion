//! Shared transcript geometry, measured height cache and visible-row prepaint.

use std::{collections::{BTreeSet, HashMap}, rc::Rc};

use gpui::{AnyElement, App, Bounds, Pixels, Window, px};

use super::{BackendHistoryRows, HistoryAnchor, HistoryGeometry, HistoryRailLayout, HistoryRowPose,
    HistoryTurnSample, MergePlacement, RevealProgress, VisibleMergeRows};
use super::super::{BottomInput, HistoryEdge, HistoryJumpMotion, HistoryPlacement, HistoryReadingGesture, HistoryReadingMeasurement,
    HistoryReadingPlacementResult, HistoryViewport, MergeRowIndex, ReadingPlacement, ReadingRelay, TranscriptRows,
    history_edge_at, history_scroll_max};

#[path = "measurements/layout.rs"]
mod layout;
#[path = "measurements/preload.rs"]
mod preload;
#[path = "measurements/reading.rs"]
mod reading;
use preload::clamp_preload_rollback;

#[cfg(test)]
#[path = "measurements/tests.rs"]
mod tests;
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

// GPUI's tracked Div supplies the admitted max. Newly measured shrinkage
// can tighten it now; growth becomes reachable on the next parent layout.
fn follow_offset(max: Pixels, admitted_height: Pixels, measured_height: Pixels) -> Pixels {
    -(max + (measured_height - admitted_height).min(px(0.))).max(px(0.))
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
