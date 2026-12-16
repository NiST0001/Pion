use super::*;

impl RootView {
    pub(super) fn cancel_keyword(&mut self, cx: &mut Context<Self>) {
        if self.backend.as_mut().is_some_and(|b| b.cancel_keyword()) {
            self.content.update(cx, |view, cx| view.set_keyword(None, cx));
            cx.notify();
        }
    }

    pub(super) fn keyword_key(&mut self, key: &gpui::Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let escape = key.key == "escape" && !key.modifiers.modified();
        let step = keyword_step(key);
        if (escape || step.is_some()) && self.history_bottom_allowed(window, cx)
            && !self.content.update(cx, |view, cx| view.backend_draft_has_preedit(window, cx)) {
            if let Some(previous) = step {
                if let Some(backend) = &mut self.backend { backend.step_keyword(previous); }
                cx.notify();
            } else {
                self.cancel_keyword(cx);
            }
            return true;
        }
        self.cancel_keyword(cx);
        false
    }

    pub(super) fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.graphics.borrow().picker.borrow().pending().is_some() { return; }
        if event.keystroke.key == "escape" && !event.keystroke.modifiers.modified()
            && self.sidebar.update(cx, |view, cx| view.exit_sorting(cx)) {
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        if self.sidebar.read(cx).row_menu_open()
            && let Some(consume) = self.sidebar.update(cx, |view, cx| view.row_menu_key(event, window, cx)) {
            if consume {
                window.prevent_default();
                cx.stop_propagation();
            }
            return;
        }
        let key = event.keystroke.key.as_str(); let mods = event.keystroke.modifiers;
        let f12 = key == "f12" && !mods.modified() && !mods.shift && !mods.function;
        if self.sidebar.read(cx).project_dialog_open() || self.media_dialog_open(cx) || self.workbench_child_open(cx) {
            if f12 { cx.stop_propagation(); }
            return; // Dialog or child viewer owns its own key path.
        }
        if f12 {
            cx.stop_propagation();
            if event.is_held || self.topbar_navigation_blocked(window, cx, true) { return; }
            let appearance = crate::sidebar::destination_section(Destination::Appearance);
            if self.settings_open && self.graphics.borrow().sidebar.borrow().section == appearance && self.graphics_settings.read(cx).shortcut_open() {
                self.set_settings_page(false, window, cx);
            } else {
                self.panel_search_focus = self.content.read(cx).model_search_focus(window, cx)
                    .filter(|(_, focus)| focus.is_focused(window));
                self.set_settings_page(true, window, cx);
                self.graphics.borrow().sidebar.borrow_mut().section = appearance;
                self.graphics_settings.update(cx, |view, cx| view.reveal(cx));
                window.focus(&self.panel_focus, cx);
            }
            window.refresh();
            return;
        }
        if self.opening_editor.read(cx).dragging() {
            if key == "escape" || key == "tab" { self.cancel_opening_drag(cx); }
            if key != "tab" { cx.stop_propagation(); return; }
        }
        if self.graphics.borrow().slider.is_some() {
            if key == "escape" || key == "tab" {
                self.graphics.borrow_mut().cancel_panel();
                window.refresh();
            }
            if key != "tab" { cx.stop_propagation(); return; }
        }
        if gpui_base::active_focus_trap(window, cx).is_some() { return; }
        if key == "escape" && self.graphics_settings.read(cx).picking() { return; }
        if key == "tab" && !mods.modified() && !mods.shift && !mods.function && self.panel_focus.is_focused(window)
            && self.settings_open && self.graphics_settings.read(cx).shortcut_open() {
            let focus = self.graphics_settings.read(cx).target_focus().clone();
            window.focus(&focus, cx);
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        if self.settings_open && key == "escape" && !mods.modified() && !mods.shift && !mods.function && !event.prefer_character_input {
            if !self.topbar_navigation_blocked(window, cx, !event.is_held) {
                window.prevent_default();
                cx.stop_propagation();
                if !event.is_held { self.set_settings_page(false, window, cx); }
            }
            return;
        }
        if self.context_page.is_some() {
            if self.context_page == Some(Destination::Archive) && key != "escape" {
                self.workspace_shortcut(event, window, cx);
                return;
            }
            if key == "escape" && !mods.modified() && !mods.shift && !mods.function && !event.is_held && !event.prefer_character_input
                && self.set_context_page(None, window, cx)
            { cx.stop_propagation(); }
            return;
        }
        if self.dock.resizing() {
            if key=="escape" { self.cancel_divider(); cx.notify(); window.refresh(); }
            cx.stop_propagation(); return;
        }
        if !self.settings_open && self.topbar.read(cx).selected_tab().creation().is_some() {
            self.workspace_shortcut(event, window, cx);
            return;
        }
        if self.sidebar_child_open() && !self.settings_open {
            if key == "escape" && !mods.modified() && !mods.shift && !mods.function && !event.is_held
                && !event.prefer_character_input && !self.sidebar.read(cx).project_input_focused(window, cx)
            {
                if let Some(backend) = &mut self.backend { backend.children.select(None); }
                window.prevent_default();
                cx.stop_propagation();
                cx.notify();
                return;
            }
            self.workspace_shortcut(event, window, cx);
            return;
        }
        if self.content.update(cx, |view, cx| view.model_search_key(event, window, cx)) { return; }
        if matches!(key, "up" | "down" | "enter" | "tab" | "escape")
            && self.content.update(cx, |view, cx| view.slash_key(event, window, cx)) { return; }
        if key == "escape" && !mods.modified() && !mods.shift && !mods.function && !event.prefer_character_input
            && !event.is_held && self.resume_drawer_allowed(window, cx)
            && (self.content.read(cx).owns_text_focus(window, cx)
                || window.context_stack().iter().any(|context| context.contains(crate::backend_interactions::RESUME_KEYS)))
            && self.content.read(cx).command_drawer_current(window, cx)
            && !self.content.update(cx, |view, cx| view.navigation_blocked(window, cx, false))
            && self.backend.as_mut().is_some_and(|backend| backend.cancel_resume_drawer(&self.content, window, cx)) {
            window.prevent_default();
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if is_chat_mode_chord(&event.keystroke) {
            self.chat_mode_key(event, window, cx);
            return;
        }
        if self.sidebar.read(cx).project_input_focused(window,cx) { return; }
        if window.focused(cx).is_some() && window.context_stack().iter().any(|c| c.contains(dock_view::DOCK_CONTROL_KEYS)) && key=="tab" {
            if !mods.modified() && !mods.function { if mods.shift { window.focus_prev(cx); } else { window.focus_next(cx); } cx.stop_propagation(); }
            return;
        }
        if mods.alt && mods.shift && !mods.platform && !mods.control && !mods.function && !event.is_held && !event.prefer_character_input {
            let edge=match key { "left"=>Some(Edge::Left), "right"=>Some(Edge::Right), "up"=>Some(Edge::Top), "down"=>Some(Edge::Bottom), _=>None };
            if let Some(edge)=edge && !self.content.read(cx).owns_text_focus(window,cx) && self.can_dock(window,cx,true)
                && self.dock.split_selected(edge) {
                self.sync_chat_page(window, cx);
                cx.stop_propagation(); cx.notify(); window.refresh(); return;
            }
        }
        self.workspace_shortcut(event, window, cx);
    }

    pub(super) fn workspace_shortcut(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let mods = event.keystroke.modifiers;
        if event.prefer_character_input || !self.owns_tab_keys(window, cx) { return; }
        let tab = workspace_tab_press(&event.keystroke, window)
            && !self.content.read(cx).owns_text_focus(window, cx)
            && self.workspace_tab_scope(window, cx);
        let digit = mods.control && !mods.shift && !mods.alt && !mods.platform && !mods.function
            && matches!(key.as_bytes(), [b'1'..=b'9']);
        let escape = key == "escape" && !mods.modified() && !mods.shift && !mods.function;
        if !(tab || digit || escape) { return; }
        // Check the live marked range and latched preedit before any
        // shortcut can cancel a press, switch pages, or move focus.
        let blocked = self.topbar_navigation_blocked(window, cx, !event.is_held);
        dispatch_topbar_shortcut(&self.topbar, event, tab, blocked, window, cx);
    }
}
