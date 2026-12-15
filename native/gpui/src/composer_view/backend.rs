//! Bridge backend chat, history and draft admission to the persistent editor.

use super::*;

impl MainView {
    pub(crate) fn set_markdown_link_scope(&mut self, scope: Option<crate::chat_view::MarkdownLinkScope>) -> bool {
        self.chat.set_markdown_link_scope(scope)
    }

    pub(crate) fn markdown_click_current(&self, intent: &crate::chat_view::MarkdownLinkIntent) -> bool {
        self.workspace_focus_available() && self.chat.markdown_click_current(intent)
    }

    pub(crate) fn emit_markdown_link(&self, intent: crate::chat_view::MarkdownLinkIntent, cx: &mut Context<Self>) {
        if self.markdown_click_current(&intent) { cx.emit(intent); }
    }

    /// Publish an ordinary session's inline values. A changed projection needs a repaint.
    pub fn set_session_controls(&mut self, route: &str, controls: crate::chat_view::SessionControls) -> bool {
        if !self.chat.set_session_controls(route, controls) { return false; }
        if let Some((_, StatusAction::Session(control, generation), _)) = self.status_press
            && self.chat.session_request(control, generation).is_none() {
            self.status_press = None;
        }
        true
    }

    pub(crate) fn backend_publication(&self, route: &str) -> Option<(std::rc::Weak<crate::chat_view::Transcript>, &crate::chat_view::BackendHistory)> {
        self.chat.backend_publication(route)
    }

    pub(crate) fn patch_assistant_tail(&mut self, key: u64, text: &str) -> bool {
        self.chat.patch_assistant_tail(key, text)
    }

    pub(crate) fn set_backend_status(&mut self, route: &str, label: &str, busy: bool) -> bool {
        self.chat.set_backend_status(route, label, busy)
    }

    pub(crate) fn set_backend_chat(&mut self, route: &str, rows: Vec<crate::chat_view::BackendRow>,
        history: crate::chat_view::BackendHistory, status: String, busy: bool,
        reading: Option<crate::reading_session::ReadingRows>,
    ) -> bool {
        self.chat.publish_backend_chat(false, route, rows, history, status, busy, reading)
    }

    pub(crate) fn set_history_reading_rows(&mut self, route: &str, reading: Option<crate::reading_session::ReadingRows>) -> bool {
        self.chat.set_history_reading_rows(route, reading)
    }

    pub(crate) fn retire_history_images(&mut self, window: &mut Window) {
        self.chat.retire_history_images(window);
    }

    pub(crate) fn history_reading_gesture(&self, route: &str) -> Option<crate::chat_view::HistoryReadingGesture> {
        if !self.chat_visible() || self.panel_open || self.pane_too_short() { return None; }
        self.chat.history_reading_gesture(route)
    }

    pub(crate) fn short_history_tail(&self, route: &str, root: u64) -> bool {
        self.chat.short_history_tail(root) && self.history_layout_measured(route)
    }

    pub(crate) fn history_layout_measured(&self, route: &str) -> bool {
        !self.oneiron_home && self.history_reading_gesture(route).is_some() && self.chat.history_layout_measured(route)
    }

    pub(crate) fn history_reading_measurement(&self, route: &str) -> Option<crate::chat_view::HistoryReadingMeasurement> {
        self.history_reading_gesture(route)?;
        self.chat.history_reading_measurement(route)
    }

    pub(crate) fn history_save_measurement(&self, route: &str, version: crate::reading_session::ReadingRowsVersion)
        -> Option<crate::chat_view::HistoryReadingMeasurement>
    {
        self.history_reading_gesture(route)?;
        self.chat.history_save_measurement(route, version)
    }

    pub(crate) fn history_bottom_clip(&self, route: &str, has_newer: bool)
        -> Option<(Bounds<Pixels>, crate::chat_view::HistoryReadingGesture)>
    {
        self.history_reading_gesture(route)?;
        self.chat.history_bottom_clip(route, has_newer)
    }

    pub(crate) fn queue_history_reading_placement(&mut self, route: &str, token: u64,
        gesture: crate::chat_view::HistoryReadingGesture, placement: crate::chat_view::HistoryPlacement, cx: &mut Context<Self>) -> bool
    {
        if self.history_reading_gesture(route) != Some(gesture) { return false; }
        let accepted = self.chat.queue_history_reading_placement(route, token, gesture, placement);
        if accepted { cx.notify(); }
        accepted
    }

    pub(crate) fn take_history_reading_placement(&mut self, route: &str, token: u64) -> crate::chat_view::HistoryReadingPlacementResult {
        self.chat.take_history_reading_placement(route, token)
    }

    pub(crate) fn set_keyword(&mut self, query: Option<(Rc<str>, isize)>, cx: &mut Context<Self>) {
        if self.chat.set_keyword(query) { cx.notify(); }
    }

    pub(crate) fn set_history_prefs(&mut self, preferences: &pion_native_dev::p7_display::Preferences) -> bool {
        self.chat.set_history_prefs(preferences)
    }

    pub(crate) fn set_history_rail(&mut self, rail: Option<crate::chat_view::history_rail::Projection>) -> bool {
        self.chat.set_history_rail(rail)
    }

    pub(crate) fn set_history_input(&mut self, selection: Option<u64>, pending: bool, cx: &mut Context<Self>) {
        self.chat.set_history_input(selection, pending, cx);
    }

    pub(crate) fn take_history_edge(&self) -> Option<crate::chat_view::HistoryEdgeInput> {
        self.chat.take_history_edge()
    }

    pub(crate) fn continue_history_edge(&self, route: &str, input: &crate::chat_view::HistoryEdgeInput) {
        self.chat.continue_history_edge(route, input);
    }

    pub(crate) fn history_edge_current(&self, route: &str, input: &crate::chat_view::HistoryEdgeInput) -> bool {
        self.chat.history_edge_current(route, input)
    }

    pub(crate) fn history_active_entry(&self, route: &str, latest: bool) -> crate::chat_view::history_rail::ActiveEntry {
        if self.history_reading_gesture(route).is_none() { return crate::chat_view::history_rail::ActiveEntry::Retired; }
        self.chat.history_active_entry(route, latest)
    }

    pub(crate) fn history_anchor(&self, route: &str, edge: crate::chat_view::HistoryEdge) -> Option<(String, Pixels)> {
        if !self.chat_visible() || self.panel_open || self.pane_too_short() { return None; }
        self.chat.history_anchor(route, edge)
    }

    pub(crate) fn history_viewport(&self, route: &str) -> Option<(Bounds<Pixels>, gpui::Point<Pixels>)> {
        if !self.chat_visible() || self.panel_open || self.pane_too_short() { return None; }
        self.chat.history_viewport(route)
    }

    pub(crate) fn queue_history_placement(&mut self, route: &str, placement: crate::chat_view::HistoryPlacement, cx: &mut Context<Self>) {
        if self.chat_visible() && !self.panel_open && !self.pane_too_short() {
            self.chat.queue_history_placement(route, placement);
            cx.notify();
        }
    }

    /// Opt in once on the configured backend path, normally during construction.
    /// Backend editors have their own route-keyed slots, separate from preview drafts.
    pub fn enable_backend_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.composer.read(cx).backend.is_some() { return; }
        self.retire_corner_focus();
        // A configured workspace starts empty while its catalog connects. Enter
        // the real transcript projection even if its initial route is unchanged.
        self.chat.use_backend();
        self.dismiss_slash(window, cx);
        let rows = self.editor_rows;
        self.restore_focus |= self.composer.update(cx, |view, cx| {
            view.backend = Some(BackendComposerAdmission::Unavailable);
            view.retire_sender();
            view.attachment_press = None;
            {
                let mut attachment = view.attachment.borrow_mut();
                attachment.geometry = None;
                attachment.hover(false);
            }
            if matches!(view.editor_key, EditorKey::Bot(_)) { return false; }
            let key = EditorKey::Backend(view.selected_backend_route.clone());
            view.select_editor(key, rows, window, cx)
        });
        self.update_composer(window, cx);
        cx.notify();
    }

    /// Project Root's current admission after syncing `set_chat_context`.
    /// Updates for other routes are ignored; a changed selection starts unavailable.
    pub fn set_backend_composer_admission(&mut self, route: &str, admission: BackendComposerAdmission, cx: &mut Context<Self>) {
        let view = self.composer.read(cx);
        if view.backend.is_none() || view.backend == Some(admission) || view.selected_backend_route.as_deref() != Some(route) { return; }
        self.composer.update(cx, |view, cx| {
            view.backend = Some(admission);
            view.retire_sender();
            cx.notify();
        });
    }

    /// Project permission to forward desktop command intents, independently of normal send.
    /// Workspace still checks command-specific admission and owns feedback.
    pub fn set_backend_command_admission(&mut self, route: &str, allowed: bool, levels: &[&'static str], cx: &mut Context<Self>) {
        self.composer.update(cx, |view, cx| {
            if view.active_backend_route() != Some(route) { return; }
            if view.slash.set_levels(levels) { cx.notify(); }
            if view.backend_command_admitted == allowed { return; }
            view.backend_command_admitted = allowed;
            view.retire_sender();
            cx.notify();
        });
    }

    /// For synchronous operations on the active backend draft only. Deferred
    /// results must use the route and editor entity captured by their owner.
    pub fn set_backend_draft_frozen(&mut self, frozen: bool, cx: &mut Context<Self>) {
        let view = self.composer.read(cx);
        let Some(route) = view.active_backend_route().map(str::to_owned) else { return; };
        let entity = view.editor.input.entity_id();
        self.set_backend_draft_frozen_for(&route, entity, frozen, cx);
    }

    /// Project the owner's actual draft transaction onto its exact editor. A
    /// parked editor stays disabled until selected, regardless of this bit.
    /// The owner still correlates its transaction before publishing changes.
    pub fn set_backend_draft_frozen_for(&mut self, route: &str, entity: gpui::EntityId, frozen: bool, cx: &mut Context<Self>) {
        let froze_visible_draft = self.composer.update(cx, |view, cx| {
            let active = view.editor.input.entity_id() == entity;
            let Some(slot) = view.backend_slot_mut(route).filter(|slot| slot.input.entity_id() == entity) else { return false; };
            if slot.frozen == frozen { return false; }
            slot.frozen = frozen;
            if frozen { slot.clipboard_revision = slot.clipboard_revision.saturating_add(1); }
            if !active { return false; }
            view.retire_sender();
            if frozen { view.retire_backend_media_gesture(); }
            let disabled = view.blocked || frozen;
            view.editor.input.update(cx, |input, cx| input.set_disabled(disabled, cx));
            cx.notify();
            frozen && view.model_search.is_none()
        });
        if froze_visible_draft { self.retire_corner_focus(); }
    }
}
