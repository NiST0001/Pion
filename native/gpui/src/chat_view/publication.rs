//! Adopt backend rows, preserve reading anchors and accept history placement.

use super::*;

impl ChatView {
    pub(crate) fn use_backend(&mut self) {
        if !self.bot_mode { self.backend.get_or_insert_with(BackendChat::default); }
    }

    pub(crate) fn retire_history_images(&mut self, window: &mut Window) {
        let mut images = self.history_image_atlas.take();
        images.extend(self.activity_image_atlas.take());
        // Atlas allocations belong to the visible pane. Parsed rows belong to the session.
        for (_, image) in images { let _ = window.drop_image(image); }
    }

    /// Witness for the displayed document. Reselecting a route can reuse its buffer;
    /// gesture and selection generations still change independently.
    pub(crate) fn backend_publication(&self, route: &str) -> Option<(std::rc::Weak<Transcript>, &BackendHistory)> {
        if !self.on_route(false, route) { return None; }
        let backend = self.backend.as_ref()?;
        Some((Rc::downgrade(&backend.rows), &backend.history))
    }

    pub(crate) fn patch_assistant_tail(&mut self, key: u64, text: &str) -> bool {
        let Some(backend) = &self.backend else { return false; };
        let Some(row) = backend.rows.base.last() else { return false; };
        if row.user || row.text.is_empty() || text.is_empty()
            || backend.merge_index.unique(MergeRowKey::Message(key)) != Some(backend.rows.len() - 1) {
            return false;
        }
        let tail = BackendRow { text: text.to_owned(), ..row.clone() };
        let rows = TranscriptRows(Rc::new(Transcript { base: backend.rows.base.clone(), tail: Some(tail) }));
        self.adopt_document(&self.route.clone(), BackendChat { rows, ..backend.clone() }, true)
    }

    /// The caller verified the same mounted history and row-projection inputs.
    /// A new label or busy flag leaves measurements, notes and activities intact.
    pub(crate) fn set_backend_status(&mut self, route: &str, label: &str, busy: bool) -> bool {
        if !self.on_route(false, route) { return false; }
        let Some(backend) = self.backend.as_mut() else { return false; };
        if backend.status_label.as_str() == label && backend.busy == busy { return false; }
        backend.status_label = SharedString::new(label);
        backend.busy = busy;
        true
    }

    pub(crate) fn set_history_reading_rows(&mut self, route: &str, reading: Option<crate::reading_session::ReadingRows>) -> bool {
        if !self.on_route(false, route) { return false; }
        let Some(backend) = self.backend.as_mut() else { return false; };
        if backend.reading == reading { return false; }
        // Equal rows may be reused. The new root still needs its own paint.
        let mut state = self.history_viewport.borrow_mut();
        state.invalidate();
        if !backend.reading.as_ref().zip(reading.as_ref()).is_some_and(|(old, next)| old.same_branch(next)) {
            state.reading_placement = None;
            if matches!(state.placement, Some(HistoryPlacement::Jump { .. })) {
                state.placement = None;
                state.jump_motion = None;
            }
        } else if let Some((_, receipt @ ReadingPlacement::Prepared(..))) = &mut state.reading_placement
            && let ReadingPlacement::Prepared(target, _) = std::mem::replace(receipt,
                ReadingPlacement::Finished(HistoryReadingPlacementResult::Retired))
        {
            *receipt = ReadingPlacement::Pending(target);
        }
        backend.reading = reading;
        true
    }

    #[cfg(test)]
    pub(crate) fn set_backend_chat(&mut self, bot_mode: bool, route: &str, rows: Vec<BackendRow>,
        history: BackendHistory, status_label: String, busy: bool,
    ) -> bool {
        self.publish_backend_chat(bot_mode, route, rows, history, status_label, busy, None)
    }

    /// Publish rows after `set_route`. Parent admits responses by selection
    /// incarnation. Cached rows keep their viewport during refresh or failure.
    pub(crate) fn publish_backend_chat(
        &mut self, bot_mode: bool, route: &str, mut rows: Vec<BackendRow>,
        history: BackendHistory, status_label: String, busy: bool, reading: Option<crate::reading_session::ReadingRows>,
    ) -> bool {
        if bot_mode || !self.on_route(false, route) { return false; }
        let (history, notes) = match history {
            BackendHistory::WithNotes(history, notes) => (*history, notes),
            history => (history, HashMap::new()),
        };
        let mut activities = split_backend_activity(&mut rows, &notes);
        let previous = self.backend.as_ref().map(|p| (&p.rows, &p.merge_index));
        let (rows, merge_index) = if let Some((body, index)) = previous.filter(|(body, _)|
            body.len() == rows.len() && body.iter().eq(&rows)) {
            (body.clone(), index.clone())
        } else {
            let merge_index = Rc::new(MergeRowIndex::new(&rows));
            // Bound spare row storage retained by the route's measurements.
            if rows.capacity() - rows.len() > 256 { rows.shrink_to_fit(); }
            (TranscriptRows::from(rows), merge_index)
        };
        let shown = self.history_viewport.borrow().displayed_user();
        if shown.is_some_and(|key| merge_index.unique_render_user(&rows.base, key).is_none()) {
            self.set_activity_turn(None);
        }
        let old_activities = self.backend.as_ref().map_or(&[][..], |b| b.activities.as_ref());
        tool_group_view::reconcile(old_activities, &mut activities, &mut self.tool_serial, &self.tool_groups);
        reasoning_summary_view::reconcile(&activities, &self.reasoning_summaries);
        if !old_activities.iter().map(activity_identity).eq(activities.iter().map(activity_identity)) {
            self.activity_generation = self.activity_generation.wrapping_add(1);
        }
        let activities = if old_activities == activities.as_slice() {
            self.backend.as_ref().map_or_else(|| Rc::from([]), |b| b.activities.clone())
        } else { activities.into() };
        let projection = BackendChat { rows, merge_index, activities, notes: Rc::new(notes), history, reading, status_label: status_label.into(), busy };
        self.adopt_document(route, projection, false)
    }

    pub(super) fn adopt_document(&mut self, route: &str, projection: BackendChat, text_only: bool) -> bool {
        let bot_mode = false;
        let document_changed = text_only || self.backend.as_ref().is_none_or(|previous| {
            !Rc::ptr_eq(&previous.rows, &projection.rows) || previous.notes != projection.notes || previous.history != projection.history
        });
        let previous_reading = self.backend.as_ref().and_then(|previous| previous.reading.as_ref());
        let same_reading_branch = match (previous_reading, projection.reading.as_ref()) {
            (Some(old), Some(next)) => old.same_branch(next),
            (None, None) => true,
            _ => false,
        };
        let same_context = same_reading_branch && previous_reading.is_some_and(|old| old.preview)
            && projection.reading.as_ref().is_some_and(|next| next.preview || next.version.is_some());
        if !document_changed {
            let reading_changed = self.set_history_reading_rows(route, projection.reading.clone());
            if self.backend.as_ref().is_some_and(|previous| {
                Rc::ptr_eq(&previous.activities, &projection.activities)
                    && previous.status_label == projection.status_label && previous.busy == projection.busy
            }) { return reading_changed; }
        }
        if document_changed {
            // Capture before replacing measured rows. A burst can publish more
            // than once before the next layout, so carry the original measurement.
            let mut state = self.history_viewport.borrow_mut();
            // A persisted image strip can change geometry on either page
            // class. Explicit page/jump placement still takes precedence.
            let same_latest = self.backend.as_ref().is_some_and(BackendChat::has_latest_tail)
                && projection.has_latest_tail();
            if state.following && same_latest {
                let tail_key = |chat: &BackendChat| chat.rows.base.last().and_then(BackendRow::merge_key);
                state.scroll_pending |= text_only || self.backend.as_ref().and_then(tail_key) != tail_key(&projection);
            }
            let merge = self.backend.as_ref().and_then(|previous| {
                if previous.history != BackendHistory::Ready || projection.history != BackendHistory::Ready
                    || previous.rows.first()?.latest_page != projection.rows.first()?.latest_page
                    || state.following || state.placement.is_some()
                    || matches!(&state.reading_placement, Some((_, ReadingPlacement::Pending(_))))
                { return None; }
                // A tail text patch changes no row origins. Only a prior
                // structural edit can still need an anchor on this frame.
                if text_only { return state.merge_placement.take(); }
                let handle = &self.backend_scroll.get(&(bot_mode, route.to_owned()))?.handle;
                let mut merge = if let Some(pending) = state.merge_placement.take() {
                    if pending.gesture != state.gesture { return None; }
                    pending
                } else {
                    let measured = state.measured.as_ref()?;
                    let reading = measured.reading.as_ref()?;
                    if !state.input_enabled || reading.gesture != state.gesture || !measured.matches_scroll(handle) {
                        return None;
                    }
                    MergePlacement { gesture: reading.gesture, rows: measured.merge_rows.clone() }
                };
                merge.rows.retain(|(key, _)| projection.merge_index.unique(*key).is_some());
                (!merge.rows.is_empty()).then_some(merge)
            });
            // Live tail updates can arrive after the explicit click and before
            // the next layout. Keep its intent only across latest→latest.
            let bottom = same_latest && state.placement == Some(HistoryPlacement::FollowBottom);
            // The queue still owns the explicit jump until a settled layout.
            // The same frozen branch can reorder its rows on full admission;
            // keep the SDK user identity and let the new layout resolve it.
            let jump = state.placement.take_if(|placement| match placement {
                HistoryPlacement::Keyword { .. } | HistoryPlacement::Preserve { .. }
                | HistoryPlacement::Extend { .. } => text_only,
                HistoryPlacement::Jump { entry_id } => same_context && projection.history == BackendHistory::Ready
                    && projection.merge_index.unique_sdk_user(&projection.rows.base, entry_id).is_some(),
                _ => false,
            });
            // A same-source context upgrade keeps the original restore token
            // and pixel intent, including a trial that had not yet painted.
            // Input, selection and host retirement already clear this slot.
            let restore = state.reading_placement.take().and_then(|(token, placement)| {
                match placement {
                    ReadingPlacement::Pending(HistoryPlacement::Restore(restore))
                    | ReadingPlacement::Prepared(HistoryPlacement::Restore(restore), _)
                        if restore.live.get() && (same_context || (same_reading_branch && same_latest && restore.anchor.is_none())) =>
                    {
                        Some((token, ReadingPlacement::Pending(HistoryPlacement::Restore(restore))))
                    }
                    _ => None,
                }
            });
            state.retire_placements();
            state.reading_placement = restore;
            if !same_latest {
                state.tail_lift = None;
                // The new page earns input ownership in its own prepaint.
                state.latest_page = false;
                state.pending_bottom_input = None;
                state.following = false;
                if !same_reading_branch || state.direction.is_none() {
                    state.wheel_to_bottom = false;
                    if let Some(scroll) = self.backend_scroll.get(&(bot_mode, route.to_owned())) { scroll.smooth.cancel(); }
                }
            }
            state.placement = if bottom { Some(HistoryPlacement::FollowBottom) } else { jump };
            state.merge_placement = merge;
        }
        if !text_only {
            self.turn_cards.borrow_mut().retain(|key, (model, _)| projection.rows.iter()
                .filter_map(|row| row.turn_files.as_ref()).any(|card| card.changes.user_key == *key && card.as_ref() == model.as_ref()));
        }
        if self.backend.is_none() { self.suspend_status(); }
        self.backend = Some(projection);
        true
    }

    /// Queue only after publishing the accepted Ready window, then request a
    /// render. Only FollowBottom on a verified latest page enables following.
    pub(crate) fn queue_history_placement(&mut self, route: &str, placement: HistoryPlacement) {
        if self.route != route || !self.backend.as_ref().is_some_and(|backend| {
            backend.history == BackendHistory::Ready && !backend.rows.is_empty()
        }) { return; }
        if matches!(placement, HistoryPlacement::Preserve { .. } | HistoryPlacement::Extend { .. }) {
            // The measured row is still under the same gesture. Its new
            // content origin is a coordinate change, not a navigation.
            let mut state = self.history_viewport.borrow_mut();
            state.retire_placements();
            state.following = false;
            state.pending_bottom_input = None;
            state.placement = Some(placement);
            state.edge_input = None;
            state.edge_armed = false;
            state.edge_prefetched = false;
            // Rebasing the seam is still the same wheel burst or touch pan.
            return;
        }
        if !matches!(placement, HistoryPlacement::FollowBottom | HistoryPlacement::Keyword { .. }) {
            self.turn_cards.borrow_mut().clear();
            self.turn_card_anchor = None;
        }
        if let Some(scroll) = self.backend_scroll.get(&(self.bot_mode, self.route.clone())) { scroll.smooth.cancel(); }
        let mut viewport = self.history_viewport.borrow_mut();
        viewport.invalidate();
        // An explicit return supersedes rail jumps waiting for Full.
        let returning = placement == HistoryPlacement::FollowBottom;
        viewport.begin_navigation(returning || matches!(placement, HistoryPlacement::Keyword { .. }));
        if returning { viewport.retire_edge(); }
        else { viewport.edge_input = None; viewport.edge_armed = false; }
        viewport.placement = Some(placement);
    }

    /// History gestures stay scoped to the real selection even when the UI route is reused.
    pub(crate) fn set_history_input(&mut self, selection: Option<u64>, pending: bool, cx: &mut App) {
        if self.history_focus.is_none() && selection.is_some() {
            self.history_focus = Some(cx.focus_handle().tab_stop(true));
        }
        if self.history_viewport.borrow().selection != selection {
            self.set_keyword(None);
            self.set_activity_turn(None);
            self.suspend_activity();
            self.activity_generation = self.activity_generation.wrapping_add(1);
        }
        let mut state = self.history_viewport.borrow_mut();
        if state.selection != selection {
            self.turn_card_anchor = None;
            self.transcript_selection = None;
            if let Some(scroll) = self.backend_scroll.get(&(self.bot_mode, self.route.clone())) {
                scroll.park_position(&state);
            }
            state.retire();
            state.selection = selection;
        }
        state.edge_pending = pending;
        if pending {
            state.pending_bottom_input = None;
            state.edge_input = None;
            state.edge_armed = false;
        }
    }

    pub(crate) fn set_history_prefs(&mut self, preferences: &pion_native_dev::p7_display::Preferences) -> bool {
        self.history_rail_state.borrow_mut().set_preferences(preferences)
    }

    pub(crate) fn set_history_rail(&mut self, rail: Option<history_rail::Projection>) -> bool {
        match (&self.history_rail, &rail) {
            (None, None) => return false,
            (Some(old), Some(new)) if old.same(new) => return false,
            (Some(old), next) if next.as_ref().is_none_or(|new| new.selection != old.selection) => {
                self.history_rail_state.borrow_mut().reset();
            }
            _ => {}
        }
        let owner_changed = self.history_rail.as_ref().map(|p| (p.selection, p.ticket))
            != rail.as_ref().map(|p| (p.selection, p.ticket));
        let mut state = self.history_viewport.borrow_mut();
        if owner_changed || rail.as_ref().is_some_and(|p| p.busy || p.active == history_rail::ActiveEntry::SourcePending) {
            state.cancel_jump_motion();
        }
        if owner_changed && let Some(layout) = state.rail_layout.as_mut() { layout.rail_valid = false; }
        self.history_rail = rail;
        true
    }

    pub(crate) fn take_history_edge(&self) -> Option<HistoryEdgeInput> {
        let mut state = self.history_viewport.borrow_mut();
        let mut input = state.take_edge_input()?;
        let scroll = &self.backend_scroll.get(&(self.bot_mode, self.route.clone()))?.handle;
        // Keep a measured SDK row's current position if a host-clock scroll
        // advanced after the frame that armed the receipt.
        if let Some((_, relative_y)) = &mut input.anchor {
            *relative_y += scroll.offset().y - input.offset.y;
        }
        input.offset = scroll.offset();
        Some(input)
    }

    /// A committed extension may sample the next settled layout once. Never
    /// spend a whole tool-heavy branch on one wheel/key stroke.
    pub(crate) fn continue_history_edge(&self, route: &str, input: &HistoryEdgeInput) {
        const PAGES_PER_STROKE: u8 = 8;
        if !self.history_edge_current(route, input) { return; }
        let mut state = self.history_viewport.borrow_mut();
        if !matches!(state.placement, Some(HistoryPlacement::Preserve { .. })) || state.edge_pending { return; }
        state.edge_pages += 1;
        if state.edge_pages < PAGES_PER_STROKE {
            state.edge_armed = true;
            state.edge_prefetched = true;
            state.edge_extent = Some(input.viewport);
        }
    }

    pub(crate) fn history_edge_current(&self, route: &str, input: &HistoryEdgeInput) -> bool {
        if self.route != route { return false; }
        let Some(scroll) = self.backend_scroll.get(&(self.bot_mode, self.route.clone())) else { return false; };
        let state = self.history_viewport.borrow();
        state.accepts_physical_scroll() && state.selection == Some(input.selection)
            && state.gesture.scope == input.scope && state.direction == Some(input.edge)
            && state.direction_generation == input.direction_generation
            && scroll.handle.bounds() == input.viewport
            && (input.anchor.is_some() || scroll.handle.max_offset().y == input.max_y)
    }

    pub(crate) fn history_active_entry(&self, route: &str, _latest: bool) -> history_rail::ActiveEntry {
        use history_rail::ActiveEntry;
        let state = self.history_viewport.borrow();
        if self.route != route || !state.rail_visible
            || self.backend.as_ref().is_none_or(|backend| backend.rows.is_empty()) {
            return ActiveEntry::Retired;
        }
        let Some(scroll) = self.backend_scroll.get(&(self.bot_mode, self.route.clone())) else { return ActiveEntry::Retired; };
        state.current_turn_layout(&scroll.handle).filter(|layout| layout.rail_valid)
            .map_or(ActiveEntry::Pending, |layout| layout.turn.rail_entry())
    }

    /// Observe input independently of layout to retire an in-flight restore.
    pub(crate) fn history_reading_gesture(&self, route: &str) -> Option<HistoryReadingGesture> {
        (self.route == route && self.backend.is_some()).then(|| self.history_viewport.borrow().gesture)
    }

    /// The SDK page can contain only drawer activity, or too little text
    /// to fill a following viewport. A new page needs its own layout first.
    pub(crate) fn short_history_tail(&self, root: u64) -> bool {
        let Some(backend) = self.backend.as_ref() else { return false; };
        if backend.reading.as_ref().and_then(|r| r.version).is_none_or(|v| v.root != root) { return false; }
        let state = self.history_viewport.borrow();
        backend.rows.is_empty() || state.following && state.measured.as_ref().is_some_and(|m| m.max_y == px(0.))
    }

    /// A settled, current viewport can have no visible rows and thus no reading receipt.
    pub(crate) fn history_layout_measured(&self, route: &str) -> bool {
        if !self.on_route(false, route) { return false; }
        let Some(scroll) = self.backend_scroll.get(&(false, route.to_owned())) else { return false; };
        let state = self.history_viewport.borrow();
        state.input_enabled && state.measured.as_ref().is_some_and(|measured| {
            measured.ready && measured.gesture == state.gesture && measured.matches_scroll(&scroll.handle)
        })
    }

    /// Measured on a visible, unblocked Ready frame with at least one visible
    /// row. The anchor is the nearest user row whose top is at or above the
    /// uncovered viewport top, including an offscreen row. Its signed offset is in logical
    /// pixels. Missing or ambiguous SDK identity leaves the anchor unset.
    /// Autosave only a usable sample carrying newer input in the same scope.
    /// After consuming it or starting a separate explicit jump, advance the
    /// parent's baseline so later layout-only samples do not trigger saves.
    pub(crate) fn history_reading_measurement(&self, route: &str) -> Option<HistoryReadingMeasurement> {
        if self.route != route { return None; }
        let handle = &self.backend_scroll.get(&(self.bot_mode, self.route.clone()))?.handle;
        let state = self.history_viewport.borrow();
        let measured = state.measured.as_ref()?;
        let reading = measured.reading.as_ref()?;
        (measured.matches_scroll(handle) && reading.gesture == state.gesture)
            .then(|| reading.clone())
    }

    pub(crate) fn history_save_measurement(&self, route: &str, version: crate::reading_session::ReadingRowsVersion)
        -> Option<HistoryReadingMeasurement>
    {
        let reading = self.backend.as_ref()?.reading.as_ref()?;
        if reading.version != Some(version) || !self.history_viewport.borrow().reading_painted { return None; }
        self.history_reading_measurement(route)
    }

    /// The return control only needs this frame's uncovered clip and gesture.
    /// It stays usable while manual reading awaits a fresh SDK row measurement.
    pub(crate) fn history_bottom_clip(&self, route: &str, has_newer: bool) -> Option<(Bounds<Pixels>, HistoryReadingGesture)> {
        if !self.on_route(false, route) || self.history_rail_state.borrow().preview_visible() { return None; }
        let state = self.history_viewport.borrow();
        let clip = state.bottom_clip?;
        if !state.accepts_physical_scroll() || state.placement == Some(HistoryPlacement::FollowBottom) { return None; }
        if !has_newer {
            if state.following || matches!(state.current_bottom_input(), Some(BottomInput::Seek)) { return None; }
            // Passive reflow can reach the tail without opting into auto-follow.
            if state.latest_layout && state.measured.as_ref().is_some_and(|m|
                history_edge_at(m.offset.y, m.max_y, HistoryEdge::Bottom)) && self.history_layout_measured(route)
            { return None; }
        }
        Some((clip, state.gesture))
    }

    /// After publishing the accepted Ready page, queue a one-shot persisted
    /// restore and request render. Use a fresh parent token and the gesture
    /// captured before starting restore. Preserve verifies a unique SDK *user*
    /// anchor; Bottom requires the parent's latest page. Top is explicit-only.
    pub(crate) fn queue_history_reading_placement(
        &mut self, route: &str, token: u64, expected: HistoryReadingGesture, placement: HistoryPlacement,
    ) -> bool {
        if self.history_reading_gesture(route) != Some(expected) || placement == HistoryPlacement::Top
            || matches!(&placement, HistoryPlacement::Jump { .. })
            || !self.backend.as_ref().is_some_and(|backend| backend.history == BackendHistory::Ready && !backend.rows.is_empty())
        { return false; }
        if let Some(scroll) = self.backend_scroll.get(&(self.bot_mode, self.route.clone())) { scroll.smooth.cancel(); }
        let mut state = self.history_viewport.borrow_mut();
        state.invalidate();
        state.retire_edge();
        state.following = false;
        state.wheel_to_bottom = false;
        state.pending_bottom_input = None;
        state.placement = None;
        state.jump_motion = None;
        state.merge_placement = None;
        state.reading_placement = Some((token, ReadingPlacement::Pending(placement)));
        true
    }

    /// Poll after layout. A completed receipt is consumed once; wrong tokens
    /// leave newer requests intact. Unattainable includes off-window targets
    /// and leaves the handle at its normal layout-clamped position. Keep the
    /// stored source on Unattainable or Retired. Parent still guards its
    /// selection, page and restore intent.
    pub(crate) fn take_history_reading_placement(
        &mut self, route: &str, token: u64,
    ) -> HistoryReadingPlacementResult {
        use HistoryReadingPlacementResult::*;
        if self.route != route { return Retired; }
        let mut state = self.history_viewport.borrow_mut();
        match state.reading_placement.as_ref() {
            Some((current, ReadingPlacement::Pending(_) | ReadingPlacement::Prepared(..))) if *current == token => Pending,
            Some((current, ReadingPlacement::Finished(result))) if *current == token => {
                let result = result.clone();
                state.reading_placement = None;
                result
            }
            _ => Retired,
        }
    }

    /// The first/last visible SDK row and its signed top minus viewport top,
    /// in logical pixels. Read before replacing the current projection.
    pub(crate) fn history_anchor(&self, route: &str, edge: HistoryEdge) -> Option<(String, Pixels)> {
        if self.route != route { return None; }
        let scroll = &self.backend_scroll.get(&(self.bot_mode, self.route.clone()))?.handle;
        let state = self.history_viewport.borrow();
        let measured = state.measured.as_ref()?;
        if measured.viewport != scroll.bounds() || measured.offset != scroll.offset() { return None; }
        match edge {
            HistoryEdge::Top => measured.top.clone(),
            HistoryEdge::Bottom => measured.bottom.clone(),
        }
    }

    pub(crate) fn history_viewport(&self, route: &str) -> Option<(Bounds<Pixels>, gpui::Point<Pixels>)> {
        if self.route != route { return None; }
        let scroll = &self.backend_scroll.get(&(self.bot_mode, self.route.clone()))?.handle;
        let bounds = scroll.bounds();
        (bounds.size.width > px(0.) && bounds.size.height > px(0.)).then(|| (bounds, scroll.offset()))
    }

    #[cfg(test)]
    pub(crate) fn transcript_offset(&self) -> gpui::Point<Pixels> {
        let key = (self.bot_mode, self.route.clone());
        if self.backend.is_some() {
            self.backend_scroll.get(&key).map_or(gpui::Point::default(), |scroll| scroll.handle.offset())
        } else {
            self.views.get(&key).map_or(gpui::Point::default(), |view| view.transcript.offset())
        }
    }

    /// Call when the host omits the transcript or invalidates its geometry
    /// without rendering it. Reading offsets stay owned by the route handles.
    pub(crate) fn retire_history_placement(&mut self) {
        self.set_activity_turn(None);
        self.history_rail_state.borrow_mut().retire();
        self.history_preview_glass.set(None);
        self.turn_card_anchor = None;
        if let Some(scroll) = self.backend_scroll.get(&(self.bot_mode, self.route.clone())) {
            scroll.park_position(&self.history_viewport.borrow());
        }
        self.history_viewport.borrow_mut().retire();
        self.transcript_selection = None;
        self.retire_markdown_motion();
    }
}
