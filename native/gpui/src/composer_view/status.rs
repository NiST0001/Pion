//! Coordinate drawer availability, picker focus and status actions.

use super::*;

impl MainView {
    pub(super) fn composer_hidden(&self) -> bool {
        self.viewing_child() || self.chat_tab != CHAT_TAB || self.progress >= 1. || self.pane_too_short()
    }

    pub(super) fn composer_input_presented(&self, view: &ComposerView) -> bool {
        (self.chat_visible() && !self.composer_hidden()) || view.search_draining()
    }

    pub(super) fn chat_visible(&self) -> bool {
        self.chat_tab == CHAT_TAB && !self.settings && !self.composer_hidden()
    }

    pub(super) fn status_window_visible(&self, window: &Window) -> bool {
        #[cfg(test)]
        if self.headless_picker_input.is_some() { return true; }
        window.is_visible()
    }

    pub(super) fn status_window_active(&self, window: &Window) -> bool {
        #[cfg(test)]
        if let Some(active) = self.headless_picker_input { return active; }
        window.is_window_active()
    }

    pub(super) fn status_header(&self, window: &Window) -> Option<f32> {
        if !self.chat_visible() || !self.status_window_visible(window) { return None; }
        status_header_height(self.content_height(window))
    }

    pub(crate) fn set_run_style(&mut self, style: RunStyle, cx: &mut Context<Self>) {
        self.run_meter.style = style;
        self.wallpaper_editor.update(cx, |editor, cx| {
            editor.run_style = style;
            editor.set_status(None, cx);
        });
        cx.notify();
    }

    pub(crate) fn set_row_limit(&mut self, rows: usize, cx: &mut Context<Self>) {
        self.row_limit = rows;
        self.sizing.editor = None;
        cx.notify();
    }

    pub(super) fn status_space(&self, content_height: f32, header: f32) -> StatusSpace {
        let budget = ComposerBudget::new(content_height, Some(header));
        let editor = self.editor_height.get().as_f32().max(COMPOSER_MIN_HEIGHT);
        let spare = budget.editor - editor;
        let mut space = self.chat.status_space(header, spare);
        space.detail = self.sizing.detail(space.detail, spare);
        space
    }

    pub(super) fn status_space_with_picker(&self, content_height: f32, header: f32, window: &Window, picker: bool) -> (f32, StatusSpace) {
        // Use the measured search row when mounted. Before opening, reserve
        // the same single-line minimum, independent of the parked draft.
        let search_row = self.picker_row_height.get().filter(|(oneiron, _)| *oneiron == self.oneiron)
            .map_or_else(|| model_search::search_row_min_height(self.oneiron), |(_, height)| height);
        let detail = |header| {
            let spare = ComposerBudget::new(content_height, Some(header)).editor - search_row.as_f32();
            self.sizing.detail(ChatView::picker_detail(spare, window), spare)
        };
        // The run grip keeps its slot between turns; short panes keep their original drawer budget.
        let show_run = !self.oneiron_home && self.chat.run_indicator().is_some();
        let header = if header == HEADER_HEIGHT && show_run
            && content_height >= COMPOSER_MIN_HEIGHT + run_indicator::FULL_HEADER + 288. + COMPOSER_BOTTOM_MARGIN {
            run_indicator::FULL_HEADER
        } else { header };
        let full = detail(header);
        // Crossing the full-header breakpoint should never erase a picker
        // that still fits under the existing compact header.
        let (picker_header, detail) = if full == 0. && header == HEADER_HEIGHT {
            let compact = detail(COMPACT_HEADER_HEIGHT);
            if compact > 0. { (COMPACT_HEADER_HEIGHT, compact) } else { (header, full) }
        } else { (header, full) };
        let header = if picker { picker_header } else { header };
        let mut space = self.status_space(content_height, header);
        if show_run { space.run_band = self.run_meter.style.height(header); }
        space.picker_detail = detail;
        (header, space)
    }

    pub(super) fn status_action_fits(&self, action: StatusAction, window: &Window, cx: &App) -> bool {
        self.status_header(window).is_some_and(|header| {
            let height = self.content_height(window);
            let picker = self.model_picker_requested(cx);
            let (_, mut space) = self.status_space_with_picker(height, header, window, picker);
            if action == StatusAction::Detail && picker {
                space.detail = space.picker_detail;
            }
            ChatView::status_action_fits(space, action)
        })
    }

    /// One-shot presentation intent. Backend projection updates must not call this.
    pub(crate) fn open_command_drawer(&mut self, route: &str, cx: &mut Context<Self>) -> bool {
        if !self.chat_visible() || self.panel_open || self.pane_too_short()
            || self.composer.read(cx).active_backend_route() != Some(route)
            || !self.chat.open_command_drawer(route, cx) { return false; }
        if let Some(panel) = &self.backend_panel {
            let scroll = self.chat.command_scroll();
            panel.update(cx, |panel, _| panel.bind_picker_scroll(scroll));
        }
        // Transfer the slash completion's ownership without moving editor focus.
        self.composer.update(cx, |view, cx| { if view.slash.dismiss() { cx.notify(); } });
        self.status_press = None;
        self.chat_scope = self.chat_scope.wrapping_add(1);
        cx.notify();
        true
    }

    pub(crate) fn toggle_queue(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_slash(window, cx);
        self.chat.retire_drawer_focus(false, window, cx);
        self.chat.toggle_queue();
        self.status_press = None;
        self.chat_scope = self.chat_scope.wrapping_add(1);
        cx.notify();
    }

    pub(crate) fn queue_drawer_current(&self, window: &Window, cx: &App) -> bool {
        self.chat.queue_selected() && self.status_drawer_current(window, cx)
    }

    pub(crate) fn status_drawer_current(&self, window: &Window, cx: &App) -> bool {
        self.workspace_focus_available() && self.status_effects(window, cx)
            && self.status_action_fits(StatusAction::Detail, window, cx) && self.chat.backend_drawer_open()
            && !self.chat.command_drawer_present(cx)
    }

    pub(super) fn command_surface_allowed(&self, window: &Window, cx: &App) -> bool {
        self.command_input_ready(cx) && self.status_effects(window, cx)
            && !window.has_active_prompt() && gpui_base::active_focus_trap(window, cx).is_none()
    }

    pub(super) fn command_input_allowed(&self, window: &Window, cx: &App) -> bool {
        if self.composer.read(cx).search_draining() { return false; }
        if self.model_picker_requested(cx) {
            self.picker_input_allowed(window, cx) && self.model_search_current(cx)
        } else {
            self.command_surface_allowed(window, cx) && self.status_action_fits(StatusAction::Detail, window, cx)
        }
    }

    pub(super) fn command_input_ready(&self, cx: &App) -> bool {
        let composer = self.composer.read(cx);
        // Presentation is independent of the parked draft's latch. Actual
        // presses and Root dispatch still check composition on the visible input.
        self.workspace_focus_available() && !self.chat.slash_detail_requested() && !composer.blocked
            && composer.active_backend_route().is_some() && !cx.has_active_drag()
    }

    pub(crate) fn command_drawer_current(&self, window: &Window, cx: &App) -> bool {
        self.command_input_allowed(window, cx) && self.chat.backend_drawer_open()
            && self.chat.command_drawer_present(cx)
    }

    pub(crate) fn command_drawer_press(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // Read only the drawer pose here; the mounted buttons own their panel
        // revision, and root rechecks the projection before dispatch.
        self.chat.backend_drawer_open() && !self.navigation_blocked(window, cx, true)
            && self.command_input_allowed(window, cx)
    }

    pub(crate) fn activity_drawer_current(&mut self, generation: u64, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.workspace_focus_available() && window.is_visible() && self.status_effects(window, cx)
            && self.status_action_fits(StatusAction::Detail, window, cx) && self.chat.activity_drawer_current(generation)
            && !self.chat.command_drawer_present(cx) && self.can_open_settings(window, cx)
    }

    pub(crate) fn tool_drawer_current(&mut self, user_key: Option<u64>, generation: u64, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.chat.tool_turn_current(user_key, generation) && self.activity_drawer_current(generation, window, cx)
    }

    pub(crate) fn advance_activity_turn(&mut self, generation: u64, cx: &mut Context<Self>) {
        self.chat.advance_activity_turn(generation, cx);
    }

    pub(super) fn picker_status(&self, cx: &App) -> Option<PickerStatus> {
        let composer = self.composer.read(cx);
        if composer.editor_backend().is_some() { return None; }
        let (route, id) = composer.picker_route.as_ref()?;
        if composer.route.as_ref() != Some(route) { return None; }
        composer.picker.borrow().phase(*id).map(|phase| (*id, phase))
    }

    pub(super) fn picker_blocks_status(&self, cx: &App) -> bool {
        let picker = self.composer.read(cx).picker.borrow();
        picker.is_busy() || picker.closing()
    }

    pub(super) fn status_header_ready(&self, window: &Window, cx: &App) -> bool {
        !self.panel_open && !self.picker_blocks_status(cx) && self.status_header(window).is_some()
    }

    pub(super) fn status_effects(&self, window: &Window, cx: &App) -> bool {
        self.status_window_active(window) && self.status_header_ready(window, cx)
    }

    pub(super) fn status_action_live(&self, scope: u64, action: StatusAction, window: &Window, cx: &App) -> bool {
        // Button supplies the clipped hitbox on both mouse events; recheck the
        // live host and available layout in case the painted tree is stale.
        self.chat_scope == scope && self.status_window_active(window) && !self.panel_open
            && self.status_action_fits(action, window, cx) && !cx.has_active_drag()
            && gpui_base::active_focus_trap(window, cx).is_none()
    }

    pub(super) fn press_status(&mut self, scope: u64, action: StatusAction, event: &gpui::MouseDownEvent,
        window: &mut Window, cx: &mut Context<Self>) -> bool {
        // Retain editor focus. Wayland can end preedit before delivering mouse-down.
        window.prevent_default();
        let current = match action {
            StatusAction::Session(control, generation) => self.chat.session_request(control, generation).is_some(),
            _ => true,
        };
        let armed = event.button == gpui::MouseButton::Left && current
            && self.status_action_live(scope, action, window, cx) && self.can_open_settings(window, cx);
        self.status_press = armed.then_some((scope, action, event.position));
        armed
    }

    pub(super) fn take_status_press(&mut self, scope: u64, action: StatusAction, event: &gpui::ClickEvent,
        window: &mut Window, cx: &mut Context<Self>) -> bool {
        let press = self.status_press.take();
        if let gpui::ClickEvent::Mouse(click) = event
            && press != Some((scope, action, click.down.position)) { return false; }
        primary_activation(event) && self.status_action_live(scope, action, window, cx) && self.can_open_settings(window, cx)
    }

    pub(crate) fn status_control_hover(&mut self, action: StatusAction, over: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.status_effects(window, cx) || gpui_base::active_focus_trap(window, cx).is_some() {
            return;
        }
        let over = over && window.is_window_hovered() && !cx.has_active_drag()
            && !window.last_input_was_keyboard() && !window.last_input_was_touch();
        if self.chat.session_hover(action, over, self.started.elapsed().as_secs_f64()) {
            cx.notify();
            window.refresh();
        }
    }

    pub(super) fn retire_status(&mut self) {
        self.chat.suspend_status();
        self.status_press = None;
        self.chat_frame.borrow_mut().status_lights.clear();
    }
}
