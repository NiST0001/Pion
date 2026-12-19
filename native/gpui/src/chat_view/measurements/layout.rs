//! Measure the visible window and required anchor gaps, then settle reflow against the tracked extent.

use gpui::{AnyElement, App, Bounds, Pixels, Window, px};

use super::{BackendHistoryRows, BottomInput, HistoryEdge, HistoryJumpMotion, HistoryLayouts, HistoryMeasurements,
    HistoryPlacement, HistoryRowsAt, MergePlacement, ReadingPlacement, ReflowAnchor, history_scroll_max};

impl BackendHistoryRows {
    pub(super) fn measure_row(&self, i: usize, width: Pixels, resident: Option<&mut HistoryMeasurements>,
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
    pub(super) fn layout_visible<'a>(&self, bounds: Bounds<Pixels>, snapped_offset: gpui::Point<Pixels>, viewport: Bounds<Pixels>, clip: Bounds<Pixels>,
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
}
