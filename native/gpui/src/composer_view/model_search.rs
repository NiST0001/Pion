//! Model filters occupy the Composer's editing slot. The original draft
//! Textarea stays in its slot with its complete editor state and media.
use super::*;
use crate::{backend_interactions::{InteractionPanel, MODEL_KEYS}, backend_models::{ModelSearch, ModelSearchKind}};
use gpui_base::input::InputAccessibility;
use crate::chat_view::DetailPage;

pub(super) fn search_row_min_height(oneiron: bool) -> Pixels {
    px(if oneiron { oneiron::EDITOR_HEIGHT } else { COMPOSER_MIN_HEIGHT })
}

pub(super) struct SearchEditor {
    pub(super) opening: ModelSearch,
    pub(super) input: Entity<TextareaState>,
    pub(super) revision: u64,
    pub(super) saw_preedit: bool,
    interactive: bool,
    exit_pending: bool,
    draining: bool,
    _events: Subscription,
    _composition: Subscription,
}

impl ComposerView {
    pub(super) fn visible_input(&self) -> &Entity<TextareaState> {
        self.model_search.as_ref().map_or(&self.editor.input, |search| &search.input)
    }

    pub(super) fn start_model_search(&mut self, opening: ModelSearch, panel: &Entity<InteractionPanel>,
        interactive: bool, window: &mut Window, cx: &mut Context<Self>,
    ) {
        // The initiating input already honored the press's IME latch. On
        // mounting, only a real mark in the original editor delays the swap.
        if self.model_search.is_some() || self.editor.has_preedit(window, cx) { return; }
        let label = match opening.kind {
            ModelSearchKind::Model => "搜索模型（提供商、ID 或名称）",
            ModelSearchKind::Thinking => "拖动滑条，或用方向键调整思考等级",
        };
        let forced = self.forced_colors;
        let query = panel.read(cx).model_query(opening).to_owned();
        let input = cx.new(|cx| {
            let mut input = pion_native_dev::scroll::textarea(window, cx).placeholder(label).auto_grow(1, 1).submit_on_enter(true);
            input.set_readonly(opening.kind == ModelSearchKind::Thinking, cx);
            if !query.is_empty() { input.set_value(query, window, cx); }
            input.set_accessibility(InputAccessibility::new(Some(gpui::Role::TextInput)).with_label(Some(label.into())));
            input.set_editor_style(InputEditorStyle {
                foreground: rgb(if forced { 0xffffff } else { 0xe1d7cb }).into(),
                muted_foreground: rgb(if forced { 0xffffff } else { 0xbcb0a3 }).into(),
                selection: rgb(if forced { 0x005fcc } else { 0x766759 }).into(),
                caret: rgb(if forced { 0xffffff } else { 0xe1d7cb }).into(),
                ..Default::default()
            });
            input
        });
        let panel = panel.downgrade();
        let events = cx.subscribe_in(&input, window, move |this, input, event: &InputEvent, _, cx| {
            let Some(search) = this.model_search.as_mut().filter(|search| search.input == *input) else { return; };
            if matches!(event, InputEvent::Change | InputEvent::Blur) {
                search.revision = search.revision.saturating_add(1);
            }
            if !search.draining && !search.exit_pending && opening.kind == ModelSearchKind::Model && matches!(event, InputEvent::Change) {
                let query = input.read(cx).value();
                let _ = panel.update(cx, |panel, cx| panel.set_model_query(opening, &query, cx));
            }
        });
        let composition = cx.observe_in(&input, window, |this, input, window, cx| {
            let Some(search) = this.model_search.as_mut().filter(|search| search.input == input) else { return; };
            let marked = input.update(cx, |input, cx| input.marked_text_range(window, cx).is_some());
            search.saw_preedit = marked;
            if (search.exit_pending || search.draining) && !marked { cx.notify(); }
        });
        self.slash.dismiss();
        self.retire_sender();
        self.retire_backend_media_gesture();
        self.editor.scroll.cancel();
        self.editor.input.read(cx).focus_handle(cx).tab_stop(false);
        self.model_search = Some(SearchEditor { opening, input: input.clone(), revision: 0, saw_preedit: false,
            interactive, exit_pending: false, draining: false, _events: events, _composition: composition });
        input.read(cx).focus_handle(cx).tab_stop(interactive);
        if interactive { input.update(cx, |input, cx| input.focus(window, cx)); }
        cx.notify();
    }

    fn set_model_search_input(&mut self, interactive: bool, cx: &mut Context<Self>) {
        let Some(search) = &mut self.model_search else { return; };
        if std::mem::replace(&mut search.interactive, interactive) != interactive {
            search.input.read(cx).focus_handle(cx).tab_stop(interactive && !search.exit_pending && !search.draining);
            cx.notify();
        }
    }

    fn park_model_choice_focus(&mut self, opening: ModelSearch, window: &mut Window, cx: &mut Context<Self>) {
        let Some(search) = self.model_search.as_ref().filter(|search| search.opening == opening) else { return; };
        // At admitted activation the actual focused row still belongs to this
        // drawer. Park its focus on the surviving editor before pending rows
        // unmount. Pointer choices that leave focus elsewhere leave it alone.
        if window.focused(cx).is_some_and(|focus| focus != search.input.read(cx).focus_handle(cx))
            && window.context_stack().iter().any(|context| context.contains(MODEL_KEYS))
        {
            search.input.update(cx, |input, cx| input.focus(window, cx));
        }
    }

    fn set_model_search_completion(&mut self, completed: Option<ModelSearch>, cx: &mut Context<Self>) {
        let Some(search) = &mut self.model_search else { return; };
        let pending = completed == Some(search.opening);
        if search.exit_pending != pending {
            search.exit_pending = pending;
            search.input.read(cx).focus_handle(cx).tab_stop(search.interactive && !pending && !search.draining);
            cx.notify();
        }
    }

    pub(super) fn search_draining(&self) -> bool {
        self.model_search.as_ref().is_some_and(|search| search.exit_pending || search.draining)
    }

    // A live IME mark owns the original input handler through commit or
    // cancellation, even when the aperture has gone away.
    pub(super) fn defer_model_search_exit(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(search) = &mut self.model_search else { return false; };
        if search.input.update(cx, |input, cx| input.marked_text_range(window, cx).is_none()) { return false; }
        if !search.draining {
            search.draining = true;
            search.input.read(cx).focus_handle(cx).tab_stop(false);
            cx.notify();
        }
        true
    }

    pub(super) fn model_search_exit_ready(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.search_draining() && self.visible_input().update(cx, |input, cx| input.marked_text_range(window, cx).is_none())
    }

    fn finish_completed_model_search(&mut self, restore: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.model_search.as_ref().is_some_and(|search| search.exit_pending)
            || !self.model_search_exit_ready(window, cx) { return false; }
        self.finish_model_search(restore, window, cx);
        true
    }

    pub(super) fn finish_model_search(&mut self, restore: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(search) = self.model_search.take() else { return false; };
        self.retire_sender();
        let focused = search.input.read(cx).focus_handle(cx).is_focused(window);
        self.editor.input.read(cx).focus_handle(cx).tab_stop(!self.blocked);
        if restore && focused {
            self.editor.input.update(cx, |input, cx| input.focus(window, cx));
        } else if focused {
            window.blur(cx);
        }
        cx.notify();
        focused
    }

    pub(super) fn search_composition_blocks(&mut self, _admit: bool, window: &mut Window, cx: &mut Context<Self>) -> Option<bool> {
        let search = self.model_search.as_mut()?;
        let marked = search.input.update(cx, |input, cx| input.marked_text_range(window, cx).is_some());
        search.saw_preedit = marked;
        Some(marked)
    }

    pub(super) fn render_model_search(&self, search: &SearchEditor) -> gpui::Div {
        div().relative().w_full().min_h(search_row_min_height(self.oneiron))
            .flex().items_center().gap_3().px(if self.oneiron { px(24.) } else { composer_px(24.) })
            .py(if self.oneiron { px(9.) } else { composer_px(COMPOSER_ROW_PADDING) })
            .key_context(match search.opening.kind {
                ModelSearchKind::Model => "PionModelDrawer PionModelGrid",
                ModelSearchKind::Thinking => MODEL_KEYS,
            })
            .text_color(rgb(if self.forced_colors { 0xffffff } else { 0xe1d7cb }))
            .child(div().flex_none().text_size(px(13.)).child(match search.opening.kind {
                ModelSearchKind::Model => "搜索",
                ModelSearchKind::Thinking => "思考强度",
            }))
            .child(div().relative().min_w_0().flex_1().text_size(px(if self.oneiron { 21. } else { 24. }))
                .child(self.editor.scroll.editor_wheel_boundary())
                .child(Textarea::new(&search.input)))
            // Preserve the Textarea and its platform IME handler while its
            // pointer lane is paused or the opening is draining.
            .when(!search.interactive || self.search_draining(), |row| row.child(div().id("search-paused").absolute().inset_0().occlude()
                .on_mouse_down(gpui::MouseButton::Left, |_, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                })
                .on_scroll(|_, _, cx| cx.stop_propagation())))
    }
}

impl MainView {
    pub(crate) fn show_model_picker_page(&mut self, route: &str, cx: &mut Context<Self>) -> bool {
        if self.model_picker_requested(cx)
            && self.composer.read(cx).active_backend_route() == Some(route) {
            // Keep the aperture/scroll handle during horizontal switches.
            self.chat.retire_drawer_actions(cx);
            self.status_press = None;
            cx.notify();
            return true;
        }
        self.open_command_drawer(route, cx)
    }

    fn desired_model_search(&self, cx: &App) -> Option<ModelSearch> {
        if !self.chat.command_page_requested() { return None; }
        let route = self.composer.read(cx).active_backend_route()?;
        self.backend_panel.as_ref()?.read(cx).model_search(route)
    }

    pub(super) fn model_picker_requested(&self, cx: &App) -> bool {
        self.desired_model_search(cx).is_some()
    }

    pub(super) fn model_search_current(&self, cx: &App) -> bool {
        let composer = self.composer.read(cx);
        !composer.search_draining() && composer.model_search.as_ref()
            .is_some_and(|search| self.desired_model_search(cx) == Some(search.opening))
    }

    /// The current mounted input, eligible for a workspace focus handoff.
    pub(crate) fn model_search_focus(&self, window: &Window, cx: &App) -> Option<(ModelSearch, gpui::FocusHandle)> {
        if !self.picker_input_allowed(window, cx) || !self.model_search_current(cx) { return None; }
        let search = self.composer.read(cx).model_search.as_ref()?;
        Some((search.opening, search.input.read(cx).focus_handle(cx)))
    }

    fn picker_presentation_has_room(&self, window: &Window) -> bool {
        let height = self.content_height(window);
        self.chat_visible() && status_header_height(height).is_some_and(|header|
            ChatView::picker_has_room(self.status_space_with_picker(height, header, window, true).1))
    }

    pub(super) fn picker_input_allowed(&self, window: &Window, cx: &App) -> bool {
        self.command_surface_allowed(window, cx) && self.picker_presentation_has_room(window)
    }

    pub(super) fn pause_model_picker_input(&self, cx: &mut App) {
        if let Some(panel) = &self.backend_panel { panel.update(cx, |panel, _| panel.pause_picker_input()); }
    }

    pub(super) fn advance_status_pages(&mut self, window: &Window, cx: &mut Context<Self>) -> (bool, bool) {
        let Some(panel) = &self.backend_panel else { return (false, false); };
        let visible = self.chat.backend_drawer_requested(false) && !self.composer.read(cx).search_draining()
            && self.status_action_fits(StatusAction::Detail, window, cx);
        let page = if visible { self.chat.drawer_page(cx) } else { None };
        let interactive = page.is_some() && if self.model_picker_requested(cx) {
            self.command_drawer_current(window, cx)
        } else { self.status_drawer_current(window, cx) };
        let (now, immediate) = self.picker_frame;
        let immediate = immediate || cx.reduce_motion() || self.forced_colors;
        let (changed, moving) = panel.update(cx, |panel, _| panel.advance_drawer(page, interactive, now, immediate));
        (changed, moving && !self.panel_open && self.status_window_visible(window) && self.status_window_active(window))
    }

    pub(super) fn toggle_status_detail(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.request_status_detail(false, window, cx);
    }

    pub(super) fn request_status_detail(&mut self, from_indicator: bool, window: &mut Window, cx: &mut Context<Self>) {
        // Switch other pages to activity; on activity use the chevron's normal fold.
        let show_activity = from_indicator && (!self.chat.backend_drawer_requested(false)
            || self.chat.queue_selected() || self.chat.command_drawer_present(cx));
        self.request_status_page(if show_activity { DetailPage::Activity } else { DetailPage::Auto }, window, cx);
    }

    pub(crate) fn toggle_queue(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.request_status_page(DetailPage::Queue, window, cx);
    }

    fn request_status_page(&mut self, page: DetailPage, window: &mut Window, cx: &mut Context<Self>) {
        // Page switches keep the opening, query and queued choice. A real
        // fold still has the projected Close token until Workspace replies.
        let was_open = self.chat.persistent_detail_requested();
        self.set_status_detail_locally(page, window, cx);
        if was_open && !self.chat.persistent_detail_requested()
            && let Some(route) = self.composer.read(cx).active_backend_route().map(str::to_owned)
            && let Some(panel) = &self.backend_panel {
            panel.update(cx, |panel, cx| panel.emit_picker_close(&route, cx));
        }
    }

    fn set_status_detail_locally(&mut self, page: DetailPage, window: &mut Window, cx: &mut Context<Self>) {
        let completing = self.chat.slash_detail_requested();
        let requested = self.chat.persistent_detail_requested();
        if completing || page == DetailPage::Queue { self.dismiss_slash(window, cx); }
        if self.chat.backend_drawer_requested(false) {
            self.composer.update(cx, |view, cx| {
                if !view.defer_model_search_exit(window, cx) { view.finish_model_search(true, window, cx); }
            });
        }
        self.chat.retire_drawer_focus(false, window, cx);
        match page {
            DetailPage::Queue => self.chat.toggle_queue(),
            DetailPage::Activity => self.chat.set_detail(page),
            DetailPage::Auto if !completing || requested => self.chat.toggle_detail(),
            DetailPage::Auto => {}
        }
        if !self.chat.persistent_detail_requested() && let Some(panel) = &self.backend_panel {
            panel.update(cx, |panel, _| panel.suspend_picker());
        }
        self.status_press = None;
        self.chat_scope = self.chat_scope.wrapping_add(1);
        self.chat_frame.borrow_mut().status_lights.clear();
        cx.notify();
        window.refresh();
    }

    /// Called for the real, admitted candidate activation before controls reproject.
    pub(crate) fn park_model_choice_focus(&mut self, route: &str, opening: ModelSearch, window: &mut Window, cx: &mut Context<Self>) {
        self.composer.update(cx, |view, cx| {
            if view.active_backend_route() == Some(route) { view.park_model_choice_focus(opening, window, cx); }
        });
    }

    /// Publish the confirmed choice's one-shot exit, including `None` on retirement.
    /// A mounted search drains any live IME mark before giving up its focus.
    pub(crate) fn set_model_search_completion(&mut self, route: &str, completed: Option<ModelSearch>, cx: &mut Context<Self>) {
        if self.composer.read(cx).active_backend_route() != Some(route) { return; }
        if self.picker_completion.map(|(search, _)| search) != completed {
            self.picker_completion = completed.map(|search| (search, false));
            cx.notify();
        }
        self.composer.update(cx, |view, cx| view.set_model_search_completion(completed, cx));
    }

    pub(super) fn sync_model_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let panel = self.backend_panel.clone();
        let room = self.picker_presentation_has_room(window);
        let interactive = room && self.command_surface_allowed(window, cx);
        let drawer_requested = self.chat.command_page_requested();
        let requested = self.desired_model_search(cx);
        // Activation and modal changes pause input only. Exit still follows
        // the real opening, workspace page, and resize/IME lifetime.
        let desired = requested.filter(|_| room);
        self.composer.update(cx, |view, cx| view.set_model_search_input(interactive && desired.is_some(), cx));
        let search = self.composer.read(cx).model_search.as_ref();
        let restore_allowed = !self.panel_open && !window.has_active_prompt()
            && gpui_base::active_focus_trap(window, cx).is_none();
        if room && desired.is_none() && let Some((completed, false)) = self.picker_completion
            && search.is_none_or(|search| search.opening == completed) {
            if search.is_none() || self.composer.update(cx, |view, cx| view.finish_completed_model_search(restore_allowed, window, cx)) {
                self.picker_completion = Some((completed, true));
                if drawer_requested { self.set_status_detail_locally(DetailPage::Auto, window, cx); }
            }
            return;
        }
        let previous = search.map(|search| search.opening);
        let draining = search.is_some_and(|search| search.draining || search.exit_pending);
        if previous == desired && !draining { return; }
        if previous.is_some() {
            if self.composer.update(cx, |view, cx| view.defer_model_search_exit(window, cx)) {
                return;
            }
            let restore = desired.is_none() || draining && requested == previous;
            let focused = self.composer.update(cx, |view, cx| view.finish_model_search(restore && restore_allowed && !view.blocked, window, cx));
            if restore && focused && self.pane_too_short() { self.restore_focus = true; }
            if draining && previous == requested {
                // Space may have recovered before the composition ended. Finish
                // this exit once; do not immediately remount the same opening.
                self.set_status_detail_locally(DetailPage::Auto, window, cx);
                return;
            }
        }
        if let (Some(desired), Some(panel)) = (desired, panel) {
            self.composer.update(cx, |view, cx| view.start_model_search(desired, &panel, interactive, window, cx));
        }
    }

    /// Raw workspace key capture, before the slash menu or global tab shortcuts.
    pub(crate) fn model_search_key(&mut self, event: &gpui::KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let draining_ime = self.composer.read(cx).search_draining() && !self.panel_open
            && self.status_window_visible(window) && self.status_window_active(window)
            && !window.has_active_prompt() && gpui_base::active_focus_trap(window, cx).is_none();
        (self.picker_input_allowed(window, cx) && self.model_search_current(cx) || draining_ime)
            && self.model_search_surface_key(event, window, cx)
    }

    pub(super) fn model_search_surface_key(&mut self, event: &gpui::KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let composer = self.composer.read(cx);
        let Some(search) = &composer.model_search else { return false; };
        let opening = search.opening;
        let stroke = &event.keystroke;
        let in_search = search.input.read(cx).focus_handle(cx).is_focused(window);
        let in_drawer = window.context_stack().iter().any(|context| context.contains(MODEL_KEYS));
        let mods = stroke.modifiers;
        // `modified()` includes Shift, which is valid for reverse Tab.
        if !(in_search || in_drawer) || event.prefer_character_input
            || mods.control || mods.alt || mods.platform || mods.function { return false; }
        let escape = stroke.key == "escape" && !mods.shift;
        let grid = opening.kind == ModelSearchKind::Model && !mods.shift &&
            (matches!(stroke.key.as_str(), "up" | "down" | "left" | "right") || in_search && stroke.key == "enter");
        let thinking = opening.kind == ModelSearchKind::Thinking && in_search && !mods.shift
            && matches!(stroke.key.as_str(), "up" | "down" | "left" | "right" | "home" | "end");
        if !escape && !grid && !thinking && stroke.key != "tab" { return false; }
        if self.navigation_blocked(window, cx, !event.is_held) {
            // Leave the active IME its default and suppress workspace navigation.
            cx.stop_propagation();
            return true;
        }
        if thinking {
            if !event.is_held && !self.composer.read(cx).search_draining() && let Some(panel) = &self.backend_panel {
                panel.update(cx, |panel, cx| panel.thinking_key(opening, &stroke.key, window, cx));
            }
        } else if grid {
            // Keep typing in the search editor; a Tab-focused Button still
            // owns its native Enter down/up pair.
            if !(event.is_held && stroke.key == "enter") && !self.composer.read(cx).search_draining()
                && let Some(panel) = &self.backend_panel {
                panel.update(cx, |panel, cx| panel.model_grid_key(opening, &stroke.key, window, cx));
                if !in_search {
                    self.composer.update(cx, |view, cx| view.park_model_choice_focus(opening, window, cx));
                }
            }
        } else if !event.is_held {
            if escape {
                self.fold_model_search(opening, window, cx);
            } else if mods.shift { window.focus_prev(cx); } else { window.focus_next(cx); }
        }
        window.prevent_default();
        cx.stop_propagation();
        true
    }

    fn fold_model_search(&mut self, opening: ModelSearch, window: &mut Window, cx: &mut Context<Self>) {
        if self.model_drawer_can_close(window, cx) && self.composer.read(cx).active_backend_route().is_some_and(|route|
            self.backend_panel.as_ref().is_some_and(|panel| panel.read(cx).model_search(route) == Some(opening))) {
            // Escape inside a candidate explicitly hands off to the search
            // editor; other focus changes win during the normal fold.
            self.composer.update(cx, |view, cx| view.park_model_choice_focus(opening, window, cx));
            self.toggle_status_detail(window, cx);
        }
    }

    /// Close may be requested as soon as the picker opens; mutation buttons
    /// keep the original fully-expanded drawer admission.
    pub(crate) fn model_drawer_can_close(&self, window: &Window, cx: &App) -> bool {
        self.picker_input_allowed(window, cx) && self.model_search_current(cx)
            && self.chat.command_drawer_present(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{AnyWindowHandle, FocusHandle, KeyDownEvent, KeyUpEvent, Keystroke, PlatformInput, WindowOptions};

    const OPENING: ModelSearch = ModelSearch { opening: 1, kind: ModelSearchKind::Model };

    struct Surface {
        composer: Entity<ComposerView>,
        candidate: FocusHandle,
        other: FocusHandle,
        requested: bool,
    }

    impl Render for Surface {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            self.composer.update(cx, |view, cx| view.finish_completed_model_search(true, window, cx));
            div().size_full().flex().flex_col().child(self.composer.clone())
                .child(div().key_context(MODEL_KEYS)
                    .when(!self.requested, |d| d.child(Button::new("candidate").track_focus(&self.candidate)
                        .child("High").on_click(cx.listener(|this, _: &gpui::ClickEvent, window, cx| {
                            assert!(this.candidate.is_focused(window));
                            this.composer.update(cx, |view, cx| view.park_model_choice_focus(OPENING, window, cx));
                            this.requested = true;
                            cx.notify();
                        }))))
                    .child(Button::new("other-control").track_focus(&self.other).child("Other")))
        }
    }

    #[test]
    fn folding_picker_notifies_workspace_once_and_keeps_draft_selection() {
        use crate::{backend_interactions::{WorkspaceAction, WorkspaceControls, WorkspaceRequest}, backend_models::ModelAction};
        use serde_json::json;
        gpui_platform::headless().run(|cx| {
            gpui_base::init(cx);
            const ROUTE: &str = "session:picker-test";
            let requests = Rc::new(Cell::new(0));
            let win = cx.open_window(WindowOptions::default(), |window, cx| {
                let view = cx.new(|cx| MainView::new(window, cx, Default::default(), Default::default(), Picker::default(), false, Default::default()));
                let panel = cx.new(|cx| InteractionPanel::new(window, cx));
                let tally = requests.clone();
                cx.subscribe(&panel, move |_, req: &WorkspaceRequest, _| {
                    assert_eq!(req.revision, 5);
                    assert_eq!(req.action, WorkspaceAction::Model(19, ModelAction::Close));
                    tally.set(tally.get() + 1);
                }).detach();
                view.update(cx, |main, cx| {
                    main.enable_backend_composer(window, cx);
                    main.set_chat_context(false, ROUTE, CHAT_TAB, window, cx);
                    main.set_backend_panel(panel.clone(), cx);
                    panel.update(cx, |panel, cx| {
                        panel.set_model_search(ROUTE, Some(OPENING), cx);
                        panel.set_controls(Some(WorkspaceControls { revision: 5, auth_revision: 0, history_pending: false,
                            model_label: Some("Models".into()), model_actions_enabled: true, model_choices_enabled: true,
                            resume_label: None, auth_label: None, auth_text: None, queue_detail: None,
                            actions: vec![(WorkspaceAction::Model(19, ModelAction::Close), "".into())],
                        }), cx);
                    });
                });
                cx.new(|cx| gpui_base::Root::new(view, window, cx))
            }).unwrap();
            win.update(cx, |root, window, cx| {
                let main = root.view().clone().downcast::<MainView>().unwrap();
                main.update(cx, |main, cx| {
                    let panel = main.backend_panel.clone().unwrap();
                    assert!(main.open_command_drawer(ROUTE, cx));
                    let (draft, receipt, range) = main.composer.update(cx, |view, cx| {
                        let draft = view.editor.input.clone();
                        draft.update(cx, |input, cx| {
                            input.focus(window, cx);
                            input.replace_and_mark_text_in_range(None, "海", None, window, cx);
                        });
                        assert!(view.editor.has_preedit(window, cx));
                        view.start_model_search(OPENING, &panel, true, window, cx);
                        assert_eq!(view.visible_input(), &draft);
                        assert!(view.editor.has_preedit(window, cx));
                        draft.update(cx, |input, cx| input.replace_text_in_range(None, "海风", window, cx));

                        let media = DraftMedia::parse(
                            &json!([{"id":"attachment-00000000-0000-4000-8000-000000000001", "name":"image.png", "mimeType":"image/png", "width":1, "height":1, "byteLength":16}]),
                            &json!([{"id":"reference-00000000-0000-4000-8000-000000000001", "name":"notes.txt", "path":"notes.txt", "mimeType":"text/plain", "byteLength":16}]),
                        ).unwrap();
                        assert!(view.editor.replace_draft("draft: 原稿保留\n第二行", &media, &view.revision_clock, window, cx));
                        draft.update(cx, |input, cx| input.set_selected_range(1..3, cx));
                        let range = draft.read(cx).selected_range();
                        let receipt = view.editor.receipt(cx);
                        view.editor.saw_preedit = true; // a retained latch, no live mark
                        view.start_model_search(OPENING, &panel, true, window, cx);
                        let search = view.visible_input().clone();
                        assert_ne!(search, draft);
                        search.update(cx, |input, cx| input.replace_and_mark_text_in_range(None, "海", None, window, cx));
                        assert_eq!(view.search_composition_blocks(false, window, cx), Some(true));
                        search.update(cx, |input, cx| input.replace_text_in_range(None, "海风", window, cx));
                        (draft, receipt, range)
                    });
                    main.toggle_queue(window, cx);
                    assert!(main.chat.queue_selected() && !main.model_picker_requested(cx));
                    assert_eq!(main.composer.read(cx).visible_input(), &draft);
                    assert!(main.show_model_picker_page(ROUTE, cx));
                    assert!(main.model_picker_requested(cx) && !main.chat.queue_selected());
                    main.toggle_status_detail(window, cx);
                    assert!(!main.chat.backend_drawer_requested(false));
                    assert_eq!(panel.read(cx).model_search(ROUTE), Some(OPENING));
                    assert_eq!(main.composer.read(cx).visible_input(), &draft);
                    assert_eq!(main.composer.read(cx).editor.receipt(cx), receipt);
                    assert_eq!(draft.read(cx).selected_range(), range);

                    // Switching away keeps the picker available. Its late completion
                    // must leave the page the user actually chose in place.
                    assert!(main.open_command_drawer(ROUTE, cx));
                    assert!(main.model_picker_requested(cx));
                    main.request_status_detail(true, window, cx);
                    assert!(!main.chat.command_drawer_present(cx) && !main.model_picker_requested(cx));
                    main.set_model_search_completion(ROUTE, Some(OPENING), cx);
                    main.sync_model_search(window, cx);
                    assert!(main.chat.backend_drawer_requested(false));
                    assert_eq!(main.composer.read(cx).editor.receipt(cx), receipt);
                });
            }).unwrap();
            assert_eq!(requests.get(), 1);
            cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
        });
    }

    #[test]
    fn exact_parameter_success_drains_ime_and_restores_only_the_owned_focus() {
        gpui_platform::headless().run(|cx| {
            gpui_base::init(cx);
            for move_focus in [false, true] {
                let win = cx.open_window(WindowOptions::default(), |window, cx| {
                    let composer = cx.new(|cx| ComposerView::new(window, cx, Default::default(), Picker::default(), false));
                    let panel = cx.new(|cx| InteractionPanel::new(window, cx));
                    composer.update(cx, |view, cx| {
                        assert!(view.editor.replace_draft("原草稿", &DraftMedia::default(), &view.revision_clock, window, cx));
                        view.start_model_search(OPENING, &panel, true, window, cx);
                    });
                    let root = cx.new(|cx| Surface {
                        composer, candidate: cx.focus_handle(), other: cx.focus_handle(), requested: false,
                    });
                    cx.new(|cx| gpui_base::Root::new(root, window, cx))
                }).unwrap();
                AnyWindowHandle::from(win).update(cx, |_, window, cx| {
                    let surface = gpui_base::Root::read(window, cx).view().clone().downcast::<Surface>().unwrap();
                    let composer = surface.read(cx).composer.clone();
                    let other = surface.read(cx).other.clone();
                    let search = composer.read(cx).visible_input().clone();
                    let draft = composer.read(cx).editor.input.clone();
                    let receipt = composer.read(cx).editor.receipt(cx);
                    let draw = |window: &mut Window, cx: &mut App| {
                        window.refresh();
                        window.draw(cx).clear(cx);
                    };
                    window.focus_next(cx);
                    draw(window, cx);
                    assert!(surface.read(cx).candidate.is_focused(window));
                    let keystroke = Keystroke::parse_with_os("enter", cx.platform_info().os).unwrap();
                    window.dispatch_event(PlatformInput::KeyDown(KeyDownEvent {
                        keystroke: keystroke.clone(), is_held: false, prefer_character_input: false,
                    }), cx);
                    window.dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke }), cx);
                    assert!(surface.read(cx).requested);
                    draw(window, cx);
                    assert!(search.read(cx).focus_handle(cx).is_focused(window));
                    if move_focus {
                        other.focus(window, cx);
                        draw(window, cx);
                    } else {
                        search.update(cx, |input, cx| input.replace_and_mark_text_in_range(None, "海", None, window, cx));
                    }
                    composer.update(cx, |view, cx| view.set_model_search_completion(Some(OPENING), cx));
                    draw(window, cx);
                    if !move_focus {
                        assert_eq!(composer.read(cx).visible_input(), &search);
                        assert!(search.read(cx).focus_handle(cx).is_focused(window));
                        search.update(cx, |input, cx| input.replace_text_in_range(None, "海风", window, cx));
                        assert_eq!(search.read(cx).value().as_str(), "海风");
                        draw(window, cx);
                    }
                    assert_eq!(composer.read(cx).visible_input(), &draft);
                    assert_eq!(composer.read(cx).editor.receipt(cx), receipt);
                    assert_eq!(window.focused(cx), Some(if move_focus { other } else { draft.read(cx).focus_handle(cx) }));
                }).unwrap();
            }
            cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
        });
    }
}
