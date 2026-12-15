use super::*;

impl HistoryViewport {
    pub(super) fn current_turn_layout(&self, handle: &ScrollHandle) -> Option<&HistoryRailLayout> {
        self.rail_layout.as_ref().filter(|layout| layout.gesture == self.gesture
            && layout.viewport == handle.bounds() && layout.offset == handle.offset() && layout.max_y == handle.max_offset().y)
    }

    pub(super) fn displayed_user(&self) -> Option<u64> {
        self.activity_turn.filter(|&(scope, _)| scope == self.gesture.scope).map(|(_, key)| key)
    }

    pub(super) fn candidate_user(&self, handle: &ScrollHandle) -> Option<u64> {
        if !self.accepts_physical_scroll() { return None; }
        let pending = self.displayed_user();
        self.current_turn_layout(handle).map_or(pending, |layout| layout.turn.tool_user(pending))
    }

    pub(super) fn invalidate(&mut self) -> u64 {
        self.generation = self.generation.wrapping_add(1);
        self.measured = None;
        self.reading_painted = false;
        self.rail_layout = None;
        self.bottom_clip = None;
        self.latest_layout = false;
        self.measuring_tail_max = None;
        self.generation
    }

    pub(super) fn finish_reading_paint(&mut self, generation: u64) {
        if self.generation != generation || !self.input_enabled { return; }
        self.reading_painted = self.jump_motion.is_none() && self.lift_remaining() == px(0.)
            && self.measured.as_ref().is_some_and(|m| m.reading.is_some());
        if let Some((_, receipt @ ReadingPlacement::Prepared(..))) = &mut self.reading_placement
            && let ReadingPlacement::Prepared(_, result) = std::mem::replace(receipt,
                ReadingPlacement::Finished(HistoryReadingPlacementResult::Retired))
        {
            *receipt = ReadingPlacement::Finished(result);
        }
    }

    pub(super) fn cancel_jump_motion(&mut self) {
        if self.jump_motion.take().is_some() { self.placement = None; }
    }

    pub(super) fn retire_placements(&mut self) {
        self.invalidate();
        self.placement = None;
        self.jump_motion = None;
        self.merge_placement = None;
        self.reading_placement = None;
    }

    pub(super) fn lift_remaining(&self) -> Pixels {
        self.tail_lift.as_ref().map_or(px(0.), TailLift::remaining)
    }

    pub(super) fn follow_growth(&mut self, row: &BackendRow, height: Pixels, max: Pixels,
        size: gpui::Size<Pixels>, scale: f32, now: Instant,
    ) -> Pixels {
        let Some(key) = row.render_key.filter(|_| !row.user && self.following) else {
            self.tail_lift = None;
            return px(0.);
        };
        let bytes = row.text.len();
        let Some(lift) = self.tail_lift.as_mut().filter(|lift| lift.key == key && lift.size == size
            && lift.scale == scale && (height == lift.height || (height > lift.height && bytes > lift.bytes)))
        else {
            self.tail_lift = Some(TailLift { key, bytes, height, size, scale, last: now, spring: Default::default() });
            return px(0.);
        };
        // Sample before adding this frame's line(s). Bursts retain velocity,
        // and the first line after a pause starts at the displayed position.
        lift.spring.advance(now.saturating_duration_since(lift.last).as_secs_f64() * 1.5, true);
        let growth = (height - lift.height).min((max - lift.remaining()).max(px(0.)));
        lift.spring.scroll_by(f64::from(growth.as_f32()), false);
        lift.last = now;
        lift.height = height;
        lift.bytes = bytes;
        if lift.remaining() <= px(0.5 / scale) { lift.spring.advance(0., false); }
        lift.remaining()
    }

    pub(super) fn enter_follow(&mut self) {
        self.tail_lift = None;
        self.following = true;
        self.jump_motion = None;
        self.wheel_to_bottom = false;
        self.merge_placement = None;
        self.pending_bottom_input = None;
    }

    pub(super) fn follow_from_input(&mut self, toward_bottom: bool, y: Pixels, max: Pixels) -> bool {
        // This viewport's measurement supersedes the range still admitted by the parent.
        let max = self.measuring_tail_max.unwrap_or(max);
        toward_bottom && history_edge_at(y, max, HistoryEdge::Bottom) && self.request_bottom_follow(false, y)
    }

    pub(super) fn request_bottom_follow(&mut self, end: bool, y: Pixels) -> bool {
        if !self.latest_page || !self.accepts_physical_scroll() || self.edge_pending { return false; }
        if self.latest_layout {
            self.enter_follow();
            return true;
        }
        let measured_edge = self.measuring_tail_max.is_some_and(|max| history_edge_at(y, max, HistoryEdge::Bottom));
        self.pending_bottom_input = Some(PendingBottomInput { gesture: self.gesture, selection: self.selection,
            input: if end || measured_edge { BottomInput::Seek } else { BottomInput::Confirm(y) } });
        false
    }

    pub(super) fn current_bottom_input(&self) -> Option<BottomInput> {
        let pending = self.pending_bottom_input?;
        (self.latest_page && pending.gesture == self.gesture && pending.selection == self.selection
            && !self.edge_pending && self.placement.is_none() && self.reading_placement.is_none()).then_some(pending.input)
    }

    pub(super) fn settle_bottom_input(&mut self, y: Pixels, max: Pixels) -> bool {
        if !self.latest_layout { return false; }
        let input = self.current_bottom_input();
        self.pending_bottom_input = None;
        match input {
            Some(BottomInput::Seek) => {},
            Some(BottomInput::Confirm(sample)) if history_edge_at(sample, max, HistoryEdge::Bottom)
                && history_edge_at(y, max, HistoryEdge::Bottom) => {},
            _ => return false,
        }
        self.enter_follow();
        true
    }

    pub(super) fn accepts_physical_scroll(&self) -> bool { self.input_enabled || self.measuring_visible }

    pub(super) fn wheel_owns_scroll(&self) -> bool {
        self.accepts_physical_scroll() && !self.following && self.placement.is_none()
            && self.merge_placement.is_none() && self.reading_placement.is_none()
    }

    pub(super) fn retire(&mut self) {
        self.retire_placements();
        self.tail_lift = None;
        self.input_enabled = false;
        self.measuring_visible = false;
        self.rail_visible = false;
        self.touch_pan = false;
        self.retire_edge();
        self.following = false;
        self.wheel_to_bottom = false;
        self.latest_page = false;
        self.pending_bottom_input = None;
        self.scroll_pending = false;
        self.gesture = HistoryReadingGesture { scope: self.gesture.scope.wrapping_add(1), generation: 0 };
    }

    pub(super) fn record_input(&mut self, scope: u64) -> bool {
        if !self.accepts_physical_scroll() || self.gesture.scope != scope { return false; }
        self.begin_navigation(true);
        self.scroll_pending = true;
        true
    }

    pub(super) fn begin_navigation(&mut self, user_input: bool) {
        if user_input { self.gesture.generation = self.gesture.generation.wrapping_add(1); }
        self.tail_lift = None;
        self.following = false;
        self.wheel_to_bottom = false;
        self.pending_bottom_input = None;
        self.reading_placement = None;
        self.placement = None;
        self.jump_motion = None;
        self.merge_placement = None;
    }

    pub(super) fn retire_edge(&mut self) {
        self.direction_generation = self.direction_generation.wrapping_add(1);
        self.direction = None;
        self.edge_input = None;
        self.edge_armed = false;
        self.edge_prefetched = false;
        self.edge_pages = 0;
        self.edge_latch = EdgeLatch::default();
    }

    pub(super) fn edge_snapshot(&self, handle: &ScrollHandle, edge: HistoryEdge) -> Option<HistoryEdgeInput> {
        let selection = self.selection?;
        let measured = self.measured.as_ref()?;
        let anchor = match edge { HistoryEdge::Top => &measured.top, HistoryEdge::Bottom => &measured.bottom };
        let height = measured.viewport.size.height;
        let distance = if self.edge_prefetched { extension_distance(height, anchor.is_some()) }
            else { (height * 4.).max(px(96.)) };
        if !self.input_enabled || !measured.ready || !measured.matches_scroll(handle)
            || !history_edge_near(measured.offset.y, measured.max_y, edge, distance) { return None; }
        Some(HistoryEdgeInput { selection, edge, anchor: anchor.clone(), scope: self.gesture.scope,
            direction_generation: self.direction_generation, viewport: measured.viewport,
            offset: measured.offset, max_y: measured.max_y })
    }

    pub(super) fn directed_input(&mut self, handle: &ScrollHandle, edge: HistoryEdge, stroke: EdgeStroke) {
        if self.direction != Some(edge) {
            self.retire_edge();
            self.direction = Some(edge);
        }
        if self.edge_latch.enter(edge, stroke) && !self.edge_pending && self.edge_input.is_none() {
            self.edge_pages = 0;
            self.edge_armed = true;
            self.edge_extent = Some(handle.bounds());
        }
        self.measure_edge_input(handle);
    }

    pub(super) fn measure_edge_input(&mut self, handle: &ScrollHandle) {
        if self.edge_pending { self.edge_input = None; self.edge_armed = false; return; }
        if !self.edge_armed { return; }
        // Warmed rows may refine the range during a continuous stroke.
        // Sample the current extent in edge_snapshot; a pane resize retires it.
        if self.edge_extent != Some(handle.bounds()) {
            self.retire_edge();
            return;
        }
        if let Some(edge) = self.direction {
            // A physical stroke can arrive before its scroll settles. A
            // successful extension gets just the first new measured frame.
            self.edge_input = self.edge_snapshot(handle, edge);
            if self.edge_pages > 0 && self.measured.is_some() {
                self.edge_armed = false;
                self.edge_prefetched = false;
                self.edge_input = self.edge_input.take().filter(|input| input.anchor.is_some());
            }
        }
    }

    pub(super) fn take_edge_input(&mut self) -> Option<HistoryEdgeInput> {
        let input = self.edge_input.take()?;
        self.edge_armed = input.prefetch_only();
        self.edge_prefetched = self.edge_armed;
        Some(input)
    }
}
