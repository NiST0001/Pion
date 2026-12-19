//! Offscreen layout budget and next-frame adoption or rollback of measured heights.

use gpui::{Bounds, Pixels, Window, px};

use super::{BackendHistoryRows, HistoryLayouts, HistoryMeasurements, HistoryPreload, HistoryViewport,
    history_scroll_max};

impl HistoryMeasurements {
    pub(super) fn adopt_preload(&mut self, heights: &mut [(usize, Pixels)]) {
        // Keep old hints for a pane resize only discovered in prepaint.
        for (i, height) in heights {
            debug_assert!(!self.exact[*i]);
            let hint = self.heights[*i];
            self.set_measured(*i, *height);
            *height = hint;
        }
    }

    pub(super) fn rollback_preload(&mut self, hints: Vec<(usize, Pixels)>) {
        for (i, hint) in hints {
            self.set_measured(i, hint);
            self.exact[i] = false;
            if i == 0 || self.exact[i - 1] { self.gaps.insert(i); }
            self.gaps.remove(&(i + 1));
        }
    }

    pub(super) fn buffered_rows(&mut self, top: Pixels, height: Pixels) -> std::ops::Range<usize> {
        if self.heights.is_empty() || height <= px(0.) { return 0..0; }
        let margin = height.clamp(px(240.), px(1200.)) * 3.;
        let first = self.index_at((top - margin).max(px(0.)));
        let end = self.tops().partition_point(|y| *y < top + height + margin);
        first..end
    }

    /// Three viewports on either side, prepared nearest-first in small batches.
    /// The real visible range remains the only prepaint/reveal admission gate.
    pub(super) fn preload_candidates(&mut self, top: Pixels, height: Pixels, visible: std::ops::Range<usize>,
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

impl HistoryPreload {
    fn owns_position(&self, state: &HistoryViewport) -> bool {
        self.gesture == state.gesture && self.selection == state.selection && self.following == state.following
    }

    pub(super) fn rollback_y(&self, state: &HistoryViewport, physical: gpui::Point<Pixels>, admitted_max: Pixels,
        restored_max: Pixels,
    ) -> Option<Pixels> {
        // Undo only the tracked Div's exact clamp attributable to this batch.
        if !self.owns_position(state) || self.following || physical.x != self.offset.x || physical.y != -admitted_max
            || self.offset.y >= physical.y { return None; }
        let y = self.offset.y.max(-restored_max);
        (y < physical.y).then_some(y)
    }
}

pub(super) fn clamp_preload_rollback(y: Pixels, occupied: Pixels, viewport_height: Pixels) -> Pixels {
    y.max(-history_scroll_max(occupied, viewport_height))
}

impl BackendHistoryRows {
    pub(super) fn can_preload(&self, state: &HistoryViewport) -> bool {
        self.ready && !self.blocked && state.generation == self.generation && state.input_enabled
            && state.placement.is_none() && state.merge_placement.is_none() && state.reading_placement.is_none()
            && state.pending_bottom_input.is_none() && !state.edge_pending && state.edge_input.is_none()
    }

    pub(in crate::chat_view::history_rows) fn adopt_preload(&self, measurements: &mut HistoryMeasurements,
        clearance: Pixels, window: &Window,
    ) -> Option<HistoryPreload> {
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

    pub(in crate::chat_view::history_rows) fn preload_offset(&self, preload: &HistoryPreload,
        measurements: &HistoryMeasurements, bounds: Bounds<Pixels>, viewport: Bounds<Pixels>, clip: Bounds<Pixels>,
        window: &mut Window,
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

    pub(in crate::chat_view::history_rows) fn rollback_preload(&self, mut preload: HistoryPreload,
        measurements: &mut HistoryMeasurements, viewport: Bounds<Pixels>, clip: Bounds<Pixels>, clearance: Pixels,
        window: &Window,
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
}
