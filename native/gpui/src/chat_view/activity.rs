//! Coordinate status drawers, picker focus, current-turn activity and animation.

use super::*;

#[derive(Clone)]
pub(super) struct DrawerControls<S> {
    pub(super) owner: gpui::WeakEntity<crate::composer_view::MainView>,
    pub(super) states: S,
    pub(super) generation: u64,
    pub(super) enabled: bool,
    pub(super) immediate: bool,
    pub(super) forced: bool,
}

impl<S> DrawerControls<S> {
    pub(super) fn disclosure(&self, id: String, label: String, open: bool) -> Button {
        Button::new(SharedString::from(id)).accessibility_label(label).aria_expanded(open)
            .disabled(!self.enabled).tab_stop(self.enabled)
            .min_w_0().h_auto().min_h(px(34.)).text_size(px(18.)).line_height(px(26.))
            .px_2().gap_2().justify_start().border_0().rounded(px(5.))
            .when(self.forced, |button| button.border_1().border_color(rgb(0xffffff)))
            .focus_visible(|style| style.underline())
    }

    pub(super) fn accepts(&self, event: &ClickEvent, window: &Window, cx: &App) -> bool {
        self.enabled && crate::controls::primary_activation(event) && window.is_visible() && window.is_window_active()
            && !cx.has_active_drag() && gpui_base::active_focus_trap(window, cx).is_none()
    }
}

impl ChatView {
    pub(crate) fn observe_session_picker(&mut self, route: &str, (id, phase): PickerStatus) -> bool {
        if self.backend.is_some() { return false; }
        // Deliver to the initiating route even when it is hidden, without taking focus.
        let view = self.route_view(false, route.to_owned());
        let before = view.activity.records().len();
        let changed = view.activity.observe_picker(id, phase);
        if view.activity.records().len() > before && view.detail.offset().y < px(0.)
            && let Some(index) = view.activity.picker_display_index(id) {
            session_activity_view::preserve_after_insert(&view.detail, index);
        }
        let visible = changed && !self.bot_mode && self.route == route;
        if visible { self.suspend_status(); }
        visible
    }

    pub(crate) fn status_space(&self, header: f32, spare: f32) -> StatusSpace {
        if self.bot_mode { StatusSpace::new(header, spare) } else { StatusSpace::session(header, spare) }
    }

    pub(crate) fn drawer_has_room(space: StatusSpace) -> bool { space.detail > CAP_CLEARANCE }

    pub(crate) fn picker_detail(spare: f32, window: &Window) -> f32 {
        let detail = spare.clamp(0., 288.);
        // The same inner clearance and layout prefix are used below. A
        // clipped first card can still take input over its visible pixels.
        if window.pixel_snap(px((detail - CAP_CLEARANCE).max(0.))).as_f32() > PickerSurface::first_control_top(window) {
            detail
        } else { 0. }
    }

    pub(crate) fn picker_has_room(space: StatusSpace) -> bool { space.picker_detail > 0. }

    pub(crate) fn status_action_fits(space: StatusSpace, action: StatusAction) -> bool {
        match action {
            StatusAction::Replay | StatusAction::Session(SessionControl::Project | SessionControl::Build | SessionControl::Plan | SessionControl::Yolo | SessionControl::Subagents, _) => true,
            StatusAction::Session(SessionControl::Model | SessionControl::Thinking, _) => Self::picker_has_room(space),
            StatusAction::Detail | StatusAction::Queue | StatusAction::Record(_) | StatusAction::Records => Self::drawer_has_room(space),
        }
    }

    pub(crate) fn slash_detail_fits(space: StatusSpace) -> bool {
        Self::status_action_fits(space, StatusAction::Detail)
            && space.detail >= CompletionDetail::ROW_HEIGHT + CAP_CLEARANCE
    }

    pub(crate) fn show_record(&mut self, key: Option<RecordKey>) -> bool {
        if self.backend.is_some() || self.bot_mode { return false; }
        let v = self.view();
        if !v.disclosure.open || v.disclosure.amount < 1. || v.selected_record.is_some() == key.is_some()
            || key.is_some_and(|id| v.activity.get(id).is_none()) { return false; }
        v.selected_record = key;
        if key.is_some() { v.record_scroll = ScrollHandle::new(); }
        true
    }

    pub(crate) fn activate_record(&mut self, key: Option<RecordKey>, event: &ClickEvent,
        window: &mut Window, cx: &mut App) -> bool {
        if self.backend.is_some() { return false; }
        let previous = self.view().selected_record;
        if !self.show_record(key) { return false; }
        self.view().focus.navigate(previous, key, event, window, cx);
        true
    }

    pub(crate) fn step_record(&mut self, key: &str, window: &mut Window, cx: &mut App) -> bool {
        if self.backend.is_some() || self.bot_mode { return false; }
        let v = self.view();
        !v.slash_detail && v.disclosure.open && v.disclosure.amount == 1. && v.selected_record.is_none()
            && v.focus.step(key, v.toggle_focus.as_ref().is_some_and(|h| h.is_focused(window)), &v.activity, window, cx)
    }

    pub(crate) fn retire_drawer_focus(&mut self, header: bool, window: &mut Window, cx: &mut App) {
        self.retire_drawer_actions(cx);
        let view = self.view();
        view.focus.retire(window, cx);
        if header && view.toggle_focus.as_ref().is_some_and(|f| f.is_focused(window)) {
            window.blur(cx);
        }
    }

    pub(crate) fn set_activity_owner(&mut self, owner: gpui::WeakEntity<crate::composer_view::MainView>) {
        self.activity_owner = Some(owner);
    }

    pub(crate) fn activity_drawer_current(&mut self, generation: u64) -> bool {
        self.activity_generation == generation && self.backend.is_some()
            && self.view().disclosure.open && self.view().disclosure.amount == 1.
    }

    pub(super) fn candidate_activity_turn(&self) -> Option<u64> {
        let backend = self.backend.as_ref()?;
        let scroll = self.backend_scroll.get(&(self.bot_mode, self.route.clone()))?;
        self.history_viewport.borrow().candidate_user(&scroll.handle)
            .filter(|&key| backend.merge_index.unique_render_user(&backend.rows.base, key).is_some())
    }

    pub(crate) fn tool_turn_current(&self, user_key: Option<u64>, generation: u64) -> bool {
        generation == self.activity_generation && user_key.is_some()
            && self.history_viewport.borrow().displayed_user() == user_key
            && self.candidate_activity_turn() == user_key
    }

    pub(super) fn set_activity_turn(&mut self, user_key: Option<u64>) -> bool {
        let mut viewport = self.history_viewport.borrow_mut();
        let next = user_key.map(|key| (viewport.gesture.scope, key));
        if viewport.activity_turn == next { return false; }
        let previous = std::mem::replace(&mut viewport.activity_turn, next).map(|(_, key)| key);
        drop(viewport);
        if let (Some(backend), Some(previous)) = (&self.backend, previous) {
            for group in backend.activities.iter().filter_map(|row| row.tool_group.as_deref())
                .filter(|group| group.user_key() == Some(previous))
            { group.retire_turn(&self.tool_groups); }
        }
        self.activity_generation = self.activity_generation.wrapping_add(1);
        true
    }

    pub(super) fn apply_activity_turn_sample(&mut self, generation: u64) -> bool {
        if self.history_viewport.borrow().generation != generation { return false; }
        self.set_activity_turn(self.candidate_activity_turn())
    }

    /// Consume the existing paint receipt, outside paint. A turn-only update
    /// dirties the drawer body, leaving the transcript publication untouched.
    pub(crate) fn advance_activity_turn(&mut self, generation: u64, cx: &mut App) {
        let prior_generation = self.activity_generation;
        if self.apply_activity_turn_sample(generation) && let Some(body) = &self.activity_body {
            let next = self.history_viewport.borrow().displayed_user();
            body.update(cx, |body, cx| {
                // A publication or disclosure change already queued its own
                // render. Do not give its old button snapshot a new generation.
                if body.generation != prior_generation { return; }
                body.user_key = next;
                body.generation = self.activity_generation;
                if body.activities.is_some() { cx.notify(); }
            });
        }
    }

    pub(crate) fn set_slash_detail(&mut self, open: bool) -> bool {
        let immediate = self.status_immediate;
        let view = self.view();
        if view.slash_detail == open { return false; }
        view.slash_detail = open;
        let target = open || view.detail_requested;
        if view.disclosure.open != target {
            view.disclosure.set_open(target, immediate);
            self.status_anchor = None;
        }
        self.activity_generation = self.activity_generation.wrapping_add(1);
        true
    }

    pub(crate) fn toggle_queue(&mut self) {
        let immediate = self.status_immediate;
        let view = self.view();
        view.detail_requested = !(view.detail_page == DetailPage::Queue && view.detail_requested);
        view.detail_page = if view.detail_requested { DetailPage::Queue } else { DetailPage::Auto };
        view.slash_detail = false;
        view.disclosure.set_open(view.detail_requested, immediate);
        view.detail.set_offset(gpui::point(px(0.), px(0.)));
        self.activity_generation = self.activity_generation.wrapping_add(1);
        self.suspend_status();
    }

    pub fn toggle_detail(&mut self) { self.set_detail(false); }

    /// An explicit activity choice takes the shared slot without consuming
    /// pending commands. The chevron retains its usual toggle behavior.
    pub(crate) fn set_detail(&mut self, show_activity: bool) {
        self.activity_generation = self.activity_generation.wrapping_add(1);
        let immediate = self.status_immediate;
        let view = self.view();
        let fresh = !view.disclosure.open && view.disclosure.amount == 0.;
        view.detail_requested = show_activity || !view.disclosure.open;
        if view.detail_requested {
            view.detail_page = if show_activity { DetailPage::Activity } else { DetailPage::Auto };
        }
        view.slash_detail = false;
        view.disclosure.set_open(view.detail_requested, immediate);
        if fresh { view.selected_record = None; }
        // The first frame presents the current height; hidden time and time
        // before the click never become a jump in the new transition.
        self.suspend_status();
    }

    pub(crate) fn suspend_activity(&mut self) {
        self.tool_anchor = None;
        if let Some(backend) = &self.backend {
            for group in backend.activities.iter().filter_map(|row| row.tool_group.as_deref()) {
                group.hide_previews(&self.tool_groups);
            }
        }
        for state in self.tool_groups.borrow_mut().values_mut() { state.suspend(); }
        for (_, fold) in self.reasoning_summaries.borrow().values() { fold.borrow_mut().suspend(); }
    }

    pub fn suspend_status(&mut self) {
        self.history_viewport.borrow_mut().cancel_jump_motion();
        if let Some(scroll) = self.backend_scroll.get(&(self.bot_mode, self.route.clone())) {
            scroll.smooth.set_animation_enabled(false);
        }
        self.session_feedback.clear();
        self.status_anchor.take();
        self.suspend_activity();
        self.hover.retire();
        self.retire_markdown_motion();
    }

    pub(crate) fn status_pointer(&mut self, event: &StatusPointer, admitted: bool) -> bool {
        if self.backend.is_some() || !self.ui_lights_enabled() { return false; }
        let bot = self.bot_mode;
        if !admitted || !self.view().wave_active(bot) {
            return self.hover.retire();
        }
        self.hover.pointer(event, self.status_immediate)
    }

    /// Returns (status frame changed, keep the host present clock awake).
    pub fn advance_status(&mut self, now: f64, motion: bool, immediate: bool, picker: Option<PickerStatus>) -> (bool, bool) {
        if self.backend.is_some() {
            let (scroll_changed, scroll_ticking) = self.backend_scroll.get(&(self.bot_mode, self.route.clone()))
                .map_or((false, false), |scroll| {
                    let animate = motion && !immediate && now.is_finite();
                    scroll.smooth.set_animation_enabled(animate);
                    let mut state = self.history_viewport.borrow_mut();
                    // Prepaint will translate both the position and the wheel
                    // target. Never tick against the previous page's bounds.
                    if animate && matches!(state.placement, Some(HistoryPlacement::Preserve { .. } | HistoryPlacement::Extend { .. })) {
                        return (false, false);
                    }
                    let (changed, mut ticking) = scroll.smooth.advance_host(animate && state.wheel_owns_scroll());
                    if changed {
                        state.scroll_pending = true;
                        let handle = &scroll.handle;
                        state.measure_edge_input(handle);
                        let toward_bottom = state.wheel_to_bottom;
                        if state.follow_from_input(toward_bottom, handle.offset().y, handle.max_offset().y) {
                            scroll.smooth.cancel();
                            ticking = false;
                        }
                    }
                    if !ticking { state.wheel_to_bottom = false; }
                    (changed, ticking)
                });
            let mode_changed = self.status_immediate != immediate;
            self.status_immediate = immediate;
            let fold_immediate = immediate || !now.is_finite();
            let dt = if motion && !fold_immediate { status_delta(self.status_anchor, now) } else { 0. };
            let fold = &mut self.view().disclosure;
            let fold_changed = fold.advance(dt, fold_immediate);
            let fold_ticking = motion && !fold_immediate && fold.moving();
            self.status_anchor = fold_ticking.then_some(now);
            let immediate_card = fold_immediate;
            let dt = if motion && !immediate_card { status_delta(self.turn_card_anchor, now) } else { 0. };
            let mut card_changed = false;
            let mut card_moving = false;
            for (_, state) in self.turn_cards.borrow().values() {
                let (changed, moving) = state.borrow_mut().advance(dt, immediate_card);
                card_changed |= changed;
                card_moving |= moving;
            }
            let card_ticking = motion && !immediate_card && card_moving;
            self.turn_card_anchor = card_ticking.then_some(now);
            let tool_immediate = immediate_card || !motion;
            let dt = if tool_immediate { 0. } else { status_delta(self.tool_anchor, now) };
            let mut tool_changed = false;
            let mut tool_moving = false;
            for state in self.tool_groups.borrow_mut().values_mut() {
                let (changed, moving) = state.advance(dt, tool_immediate);
                tool_changed |= changed;
                tool_moving |= moving;
            }
            for (_, fold) in self.reasoning_summaries.borrow().values() {
                let (changed, moving) = fold.borrow_mut().advance(dt, tool_immediate);
                tool_changed |= changed;
                tool_moving |= moving;
            }
            let tool_ticking = !tool_immediate && tool_moving;
            self.tool_anchor = tool_ticking.then_some(now);
            let was_enabled = self.markdown_motion;
            if !motion || immediate || !now.is_finite() {
                self.retire_markdown_motion();
                return (scroll_changed || mode_changed || fold_changed || was_enabled || card_changed || tool_changed, false);
            }
            self.markdown_motion = true;
            let pending = self.markdown_receipts.pending();
            if pending {
                self.markdown_now += status_delta(self.markdown_anchor, now);
                self.markdown_receipts.advance(self.markdown_now);
            }
            self.markdown_anchor = pending.then_some(now);
            self.markdown_ticking = pending;
            return (scroll_changed || mode_changed || fold_changed || !was_enabled || pending || card_changed || tool_changed,
                scroll_ticking || fold_ticking || pending || card_ticking || tool_ticking);
        }
        let mode_changed = self.status_immediate != immediate;
        self.status_immediate = immediate;
        let bot = self.bot_mode;
        let count = if bot { BOT_STAGES.len() } else { 1 };
        let previous = self.status_anchor;
        let decorative_wave = !self.quiet_status && self.ui_lights_enabled();
        let hover = self.hover.clone();
        let view = self.view();
        let receipt_changed = if bot {
            let changed = view.status.picker != picker;
            view.status.sync_picker(picker);
            changed
        } else { false }; // Session picker events arrive once, tagged with their issuing route.
        let wave_visible = decorative_wave && view.wave_active(bot);
        let replay_visible = !decorative_wave && bot && view.status.replay.is_some();
        let RouteView { status, disclosure, .. } = view;
        let hover_changed = (mode_changed || receipt_changed || !wave_visible) && hover.retire();
        // A picker change supersedes replay before the frame can spend time.
        // The first ordinary frame after any pause only reanchors the clock.
        let previous = if receipt_changed { None } else { previous };
        let next_anchor = (motion && !immediate && now.is_finite() && (wave_visible || replay_visible || disclosure.moving()))
            .then(|| previous.map_or(now, |last| last.max(now)));
        let dt = next_anchor.map_or(0., |now| status_delta(previous, now));
        let fold_changed = disclosure.advance(dt, immediate);
        let settle_wave = wave_visible && immediate && status.wave.moving();
        if settle_wave {
            status.wave.aim(status.stage, count, true);
        } else if wave_visible && dt > 0. {
            hover.advance(dt);
            status.wave.advance(dt);
            if bot && status.advance_replay(dt, count) {
                status.wave.aim(status.stage, count, false);
            }
        } else if wave_visible && previous.is_none() && next_anchor.is_some() {
            status.wave.aim(status.stage, count, false);
        }
        // Quiet stages retain explicit local replay without advancing
        // decorative wave or hover clocks. Disclosure keeps its host timing.
        let replay_changed = replay_visible && dt > 0. && status.advance_replay(dt, count);
        self.status_anchor = next_anchor.filter(|_| wave_visible || (replay_visible && status.replay.is_some()) || disclosure.moving());
        (receipt_changed || hover_changed || settle_wave || fold_changed || replay_changed || (wave_visible && dt > 0.), self.status_anchor.is_some())
    }

    pub fn replay_status(&mut self, picker: Option<PickerStatus>) {
        if self.backend.is_some() || !self.bot_mode { return; }
        self.suspend_status();
        let immediate = self.status_immediate;
        let count = BOT_STAGES.len();
        let status = &mut self.view().status;
        status.sync_picker(picker);
        status.replay(count, immediate);
    }
}
