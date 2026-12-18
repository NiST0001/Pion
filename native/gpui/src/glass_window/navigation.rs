//! Route tab presses and coordinate the visible workbench, sidebar and settings.

use super::*;

impl RootView {
    pub(super) fn owns_tab_keys(&self, window: &Window, cx: &App) -> bool {
        if self.modal_context() || self.project_modal.is_some() || self.sidebar.read(cx).project_dialog_open() || self.media_dialog_open(cx)
            || self.workbench_child_open(cx) || gpui_base::active_focus_trap(window, cx).is_some() { return false; }
        // The editor is focused during construction. GPUI's context_stack()
        // indexes the last *rendered* dispatch tree; the first layout has none.
        if !self.graphics.borrow().reported_frame {
            return window.focused(cx).is_none() || self.content.read(cx).owns_text_focus(window, cx);
        }
        if window.focused(cx).is_none() { return true; }
        let contexts = window.context_stack();
        contexts.iter().any(|context| context.contains(WORKSPACE_KEYS))
            && (!contexts.iter().any(|context| context.contains("Input"))
                || self.content.read(cx).owns_text_focus(window, cx))
    }

    pub(super) fn workspace_tab_scope(&self, window: &Window, cx: &App) -> bool {
        // Workspace cycling belongs to shell/topbar focus. Page controls keep
        // normal traversal; Tab from Settings enters its page controls.
        let bar = self.topbar.read(cx);
        (window.focused(cx).is_none() || self.panel_focus.is_focused(window) || bar.owns_navigation_focus(window))
            && (!self.settings_open || !(bar.settings_button_focused(window)
                || self.panel_focus.is_focused(window) && self.graphics_settings.read(cx).shortcut_open()))
    }

    pub(super) fn tab_input_blocked(&mut self, window: &mut Window, cx: &mut Context<Self>, admit: bool) -> bool {
        self.graphics.borrow().closing || self.modal_context() || self.archive_composing(window, cx) || !window.is_visible() || !window.is_window_active()
            || self.project_modal.is_some() || self.sidebar.read(cx).project_dialog_open() || self.media_dialog_open(cx)
            || self.workbench_child_open(cx) || cx.has_active_drag() || gpui_base::active_focus_trap(window, cx).is_some()
            || !self.settings_open && self.backend.as_ref().and_then(|backend| backend.workbench()).is_some_and(|view|
                view.read(cx).creation_panes().into_iter().any(|(_, panel)|
                    panel.update(cx, |pane, cx| pane.settings_composing(window, cx))))
            || self.sidebar.update(cx, |v,cx| v.project_composing(window,cx,admit))
            || self.content.update(cx, |v,cx| v.navigation_blocked(window,cx,admit))
    }

    pub(super) fn topbar_navigation_blocked(&mut self, window: &mut Window, cx: &mut Context<Self>, admit: bool) -> bool {
        self.dock.resizing() || self.sidebar.read(cx).row_menu_open()
            || self.graphics.borrow().sidebar.borrow().chat_requested()
            || self.tab_input_blocked(window, cx, admit)
            || self.terminal.update(cx, |pane, cx| gpui::EntityInputHandler::marked_text_range(pane, window, cx).is_some())
    }

    /// Settings is a body projection. All topbar activations commit through
    /// this one action, after the initiating listener releases the strip.
    pub(super) fn navigate_topbar(&mut self, owner: &Entity<TopbarView>, nav: OneironNav, window: &mut Window, cx: &mut Context<Self>) {
        if self.topbar != *owner || self.topbar_navigation_blocked(window, cx, false) { return; }
        let oneiron = self.graphics.borrow().oneiron;
        if !oneiron && matches!(nav, OneironNav::Home | OneironNav::Bot | OneironNav::Creation(_)) { return; }
        if !self.leave_archive(window, cx) { return; }
        if nav == OneironNav::Settings {
            self.set_settings_page(!self.settings_open, window, cx);
        } else {
            let tab = match nav {
                OneironNav::Home | OneironNav::Bot => TabId::Chat,
                OneironNav::Tab(tab) => tab,
                OneironNav::Creation(page) => {
                    if !self.creation_panel(cx).is_some_and(|p| p.read(cx).available()) { return; }
                    TabId::Creation(page)
                }
                OneironNav::Settings => unreachable!(),
            };
            let revisit = tab.creation().filter(|_| self.dock_page_exposed(tab, window));
            if oneiron && matches!(nav, OneironNav::Home | OneironNav::Bot | OneironNav::Tab(TabId::Chat)) {
                if !self.switch_chat_mode(nav == OneironNav::Bot, window, cx) { return; }
            }
            self.set_settings_page(false, window, cx);
            self.dock.set_home(nav == OneironNav::Home);
            self.topbar.update(cx, |view, cx| view.select(tab, window, cx));
            self.sync_chat_page(window, cx);
            if let Some(page) = revisit && let Some(view) = self.backend.as_ref().and_then(|b| b.workbench())
                && let Some((_, panel)) = view.read(cx).creation_panes().into_iter().find(|&(p, _)| p == page) {
                panel.update(cx, |pane, cx| pane.show(page, cx));
            }
        }
        if nav == OneironNav::Tab(TabId::Terminal) && self.dock_page_exposed(TabId::Terminal, window) {
            self.terminal.update(cx, |pane, cx| pane.activate(window, cx));
        } else {
            self.topbar.update(cx, |view, cx| view.focus_navigation(nav, window, cx));
        }
        cx.notify();
        window.refresh();
    }

    pub(super) fn set_settings_page(&mut self, settings: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_open == settings || !self.leave_archive(window, cx) { return; }
        self.settings_open = settings;
        self.sidebar.update(cx, |view, cx| view.set_settings(settings, window, cx));
        if settings { self.graphics.borrow().sidebar.borrow_mut().section = 0; }
        else {
            self.graphics.borrow_mut().cancel_panel();
            let allowed = self.backend_input_allowed(window, cx);
            restore_f12_search_focus(&self.panel_focus, &mut self.panel_search_focus, window, cx,
                |window, cx| allowed.then(|| self.content.read(cx).model_search_focus(window, cx)).flatten());
            if self.panel_focus.contains_focused(window, cx) && !self.topbar.read(cx).owns_navigation_focus(window) { window.blur(cx); }
        }
        cx.notify();
    }

    pub(super) fn pane_visible_under_context(&self, tab: TabId, window: &Window) -> bool {
        let graphics = self.graphics.borrow();
        window.is_visible() && !self.full_page() && !graphics.closing && graphics.renderer.is_some() && graphics.error.is_none()
            && self.dock.pane_visible(tab)
    }

    pub(super) fn chat_pane_visible(&self, window: &Window) -> bool {
        // Context pages still use the underlying Chat selection lease.
        self.pane_visible_under_context(TabId::Chat, window)
    }

    pub(super) fn dock_page_exposed(&self, tab: TabId, window: &Window) -> bool {
        self.context_page.is_none() && self.pane_visible_under_context(tab, window)
    }

    pub(super) fn switch_chat_mode(&mut self, bots: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.sidebar.read(cx).bot_target() == bots { return true; }
        if !self.sidebar.update(cx, |rail, cx| rail.set_navigation_bot_target(bots, window, cx)) { return false; }
        if let Some(backend) = &mut self.backend && backend.workbench().is_some() {
            backend.set_active(true, cx);
            backend.switch_bot_mode(bots, &self.content, window, cx);
        }
        true
    }

    pub(super) fn chat_pane(&self, cx: &App) -> ChatPane {
        if !self.sidebar.read(cx).bot_target() { return ChatPane::Conversation; }
        let backend = self.backend.as_ref();
        let panel = backend.and_then(|b| b.workbench()).map(|w| w.read(cx).bots.read(cx));
        ChatPane::bot(panel, backend.and_then(|b| b.active_bot()).map(|bot| bot.id.as_str()))
    }

    pub(super) fn backend_visible(&self, window: &Window, cx: &App) -> bool {
        self.chat_pane_visible(window) && self.chat_pane(cx) == ChatPane::Conversation
    }

    pub(super) fn finish_sidebar_create(&mut self, intent: &crate::sidebar::CreateIntent, window: &mut Window, cx: &mut Context<Self>) {
        use crate::sidebar::CreateKind;
        if intent.kind != CreateKind::Folder && self.backend.as_ref().is_none_or(|b| b.project_cwd() != intent.cwd) { return; }
        match intent.kind {
            CreateKind::Session => { self.sync_chat_page(window, cx); }
            CreateKind::Folder => self.open_folder_dialog(&intent.cwd, None, crate::sidebar::organizer::FolderAction::Create, window, cx),
            CreateKind::Branch => {
                self.navigate_topbar(&self.topbar.clone(), OneironNav::Tab(TabId::Review), window, cx);
                if !self.dock_page_exposed(TabId::Review, window) || !self.dock_git_allowed(window, cx) { return; }
                self.sync_workbench(window, cx);
                if let Some(view) = self.backend.as_ref().and_then(|b| b.workbench()) {
                    view.read(cx).git().update(cx, |git, cx| git.open_branch_creator(&intent.cwd, cx));
                }
            }
        }
    }

    pub(super) fn open_new_draft(&mut self, intent: &NewDraftIntent, window: &mut Window, cx: &mut Context<Self>) {
        if self.full_page() || self.dock.resizing()
            || self.tab_input_blocked(window, cx, false)
            || self.sidebar.read(cx).active_session().as_deref() != Some(intent.route.as_str())
            || !self.leave_archive(window, cx)
            // /new uses the project tree parked behind the Bot rail.
            || !self.switch_chat_mode(false, window, cx)
            || !self.backend.as_ref().is_some_and(|backend| backend.project_cwd() == intent.cwd.as_str())
        { return; }
        self.topbar.update(cx, |view, cx| view.select(TabId::Chat, window, cx));
        let visible = self.backend_visible(window, cx);
        if let Some(backend) = &mut self.backend && visible {
            // Adopt in the input event turn, before paint or owner polling can
            // reconcile the sidebar with startup/list selection. /new has
            // finished its original-editor cleanup by the time this event runs.
            backend.set_active(true, cx);
            backend.request_sidebar_draft(&intent.route, &self.content, window, cx);
            self.dock.set_home(false);
            self.sync_chat_page(window, cx);
            cx.notify();
        }
    }

    // Keep the workspace and its project discovery active for standalone panes.
    // Chat input still follows backend_visible.
    pub(super) fn backend_owner_visible(&self, window: &Window, cx: &App) -> bool {
        window.is_visible() && !self.graphics.borrow().closing
            && (!self.sidebar.read(cx).bot_target() || self.backend.as_ref().and_then(|b| b.workbench()).is_some())
            && (self.chat_pane_visible(window) || self.full_page() || self.bot_panes(window, cx).contains(&true)
                || self.dock_page_exposed(TabId::Status, window) || self.dock_page_exposed(TabId::Tasks, window)
                || self.dock_page_exposed(TabId::Review, window) || self.dock_page_exposed(TabId::GitTree, window)
                || self.dock_page_exposed(TabId::Terminal, window) || self.creation_exposed(window))
    }

    pub(super) fn workbench_overlay_clear(&self, window: &Window, cx: &App) -> bool {
        !self.graphics.borrow().sidebar.borrow().chat_requested() && self.selection_overlay_clear(window, cx)
    }

    // Modal, picker, drag and window ownership gate deferred clicks and ACKs.
    pub(super) fn selection_overlay_clear(&self, window: &Window, cx: &App) -> bool {
        !cx.has_active_drag() && self.overlay_clear_except_drag(window, cx)
    }

    fn overlay_clear_except_drag(&self, window: &Window, cx: &App) -> bool {
        window.is_visible() && window.is_window_active() && !self.dock.resizing() && self.project_modal.is_none() && self.session_modal.is_none()
            && !self.sidebar.read(cx).project_dialog_open() && !self.media_dialog_open(cx)
            && gpui_base::active_focus_trap(window, cx).is_none() && {
                let g = self.graphics.borrow();
                let picker = g.picker.borrow();
                !g.closing && !picker.is_busy() && !picker.closing()
            }
    }

    pub(super) fn settings_destination(&self) -> Option<Destination> {
        self.settings_open.then(|| self.graphics.borrow().sidebar.borrow().section)
            .and_then(crate::sidebar::section_destination)
    }

    pub(super) fn creation_panel(&self, cx: &App) -> Option<Entity<CreationPanel>> {
        Some(self.backend.as_ref()?.workbench()?.read(cx).creation.clone())
    }

    pub(super) fn full_page(&self) -> bool { self.settings_open }

    pub(super) fn creation_exposed(&self, window: &Window) -> bool {
        !self.settings_open && self.context_page.is_none() && window.is_visible() && !self.graphics.borrow().closing
            && self.dock.projection().panels().iter().any(|(tab, _)| tab.creation().is_some())
    }

    pub(crate) fn workbench_input_allowed(&self, window: &Window, cx: &App) -> bool {
        self.session_action_allowed(window, cx) || (self.settings_destination().is_some() || self.context_page.is_some() && self.backend_visible(window, cx)
            && self.backend.as_ref().is_some_and(|backend| backend.workbench_scope_matches(self.context_scope.as_ref(), true)))
            && self.workbench_overlay_clear(window, cx)
    }

    pub(super) fn sidebar_child_open(&self) -> bool {
        self.backend.as_ref().is_some_and(|backend| backend.children.selected.is_some())
    }

    pub(super) fn workbench_child_open(&self, cx: &App) -> bool {
        self.backend.as_ref().and_then(|backend| backend.workbench())
            .is_some_and(|view| view.read(cx).child_surface_open(cx))
    }

    pub(super) fn tasks_exposed(&self, window: &Window) -> bool {
        !self.sidebar_child_open() && self.dock_page_exposed(TabId::Tasks, window)
    }

    pub(super) fn dock_git_allowed(&self, window: &Window, cx: &App) -> bool {
        (self.dock_page_exposed(TabId::Review, window) || self.dock_page_exposed(TabId::GitTree, window))
            && !self.sidebar.read(cx).bot_target() && self.workbench_overlay_clear(window, cx)
    }

    pub(super) fn sync_terminal_surface(&self, enabled: bool, window: &mut Window, cx: &mut Context<Self>) {
        let exposed = self.dock_page_exposed(TabId::Terminal, window);
        if !exposed && terminal_has_workspace_focus(&self.panel_focus, window, cx) {
            window.blur(cx);
        }
        // Retire input and geometry only; the terminal owner keeps polling
        // the same entity and holds any existing PTY until actual exit.
        let forced = self.graphics.borrow().preferences.forced_colors;
        self.terminal.update(cx, |pane, cx| pane.set_surface(exposed, enabled, forced, cx));
    }

    pub(super) fn clone_drawer_allowed(&self, window: &Window, cx: &App) -> bool {
        !self.settings_open && self.backend_input_allowed(window, cx) && self.workbench_overlay_clear(window, cx)
            && !self.workbench_child_open(cx)
    }

    pub(super) fn adopt_settings_metadata(&mut self, metadata: pion_native_dev::p7_display::Metadata, cx: &mut App) {
        if self.graphics.borrow().closing || !metadata.ready || self.settings_metadata.as_ref().is_some_and(|old|
            old.theme_id == metadata.theme_id && old.preferences == metadata.preferences) { return; }
        let forced = self.graphics.borrow().preferences.forced_colors;
        let palette = if forced { crate::theme::NativePalette::Contrast } else {
            metadata.palette().unwrap_or_default()
        };
        if let Some(backend) = &mut self.backend {
            backend.adopt_settings_metadata(&metadata, &self.content, &self.sidebar, cx);
            if let Some(view) = backend.workbench() { view.update(cx, |view, cx| view.set_palette(palette, cx)); }
        }
        self.settings_metadata = Some(metadata);
    }

    pub(super) fn bot_panes(&self, window: &Window, cx: &App) -> [bool; 3] {
        [self.sidebar.read(cx).bot_target() && !self.dock.home() && !self.full_page()
            && self.context_page.is_none() && window.is_visible(),
         self.dock_page_exposed(TabId::Memory, window), self.dock_page_exposed(TabId::BotStatus, window)]
    }

    pub(super) fn workbench_presented(&self, window: &Window, cx: &App) -> bool {
        window.is_visible() && !self.graphics.borrow().closing && (self.settings_destination().is_some() || self.creation_exposed(window)
            || self.context_page.is_some() || self.session_action_scope().is_some() || self.dock.pane_visible(TabId::Tasks) || self.bot_panes(window, cx).contains(&true)
            || (self.global_stats && self.dock.pane_visible(TabId::Status))
            || self.dock.pane_visible(TabId::Review) || self.dock.pane_visible(TabId::GitTree))
    }

    pub(super) fn sync_workbench(&mut self, window: &Window, cx: &mut App) {
        if let Some(metadata) = self.backend.as_ref().and_then(|backend| backend.display_metadata()) {
            self.adopt_settings_metadata(metadata, cx);
        }
        if self.context_page.is_some() && self.backend.as_ref().is_none_or(|backend| {
            !backend.workbench_scope_matches(self.context_scope.as_ref(), true)
        }) {
            self.context_page = None;
            self.context_scope = None;
        }
        self.retire_stale_session_modal(window);
        let clone = self.clone_drawer_allowed(window, cx)
            && self.backend.as_ref().is_some_and(|backend| backend.clone_drawer_current(cx));
        let bots = self.bot_panes(window, cx);
        let creation: Vec<_> = if self.creation_exposed(window) {
            self.dock.projection().panels().iter().filter_map(|(tab, _)| tab.creation()).collect()
        } else { Vec::new() };
        let allowed = clone || self.workbench_input_allowed(window, cx) || self.dock_git_allowed(window, cx)
            || (bots.contains(&true) || !creation.is_empty()) && self.workbench_overlay_clear(window, cx);
        #[cfg(feature = "creation")]
        let asset_drag = !creation.is_empty() && crate::creation::dragging_asset(window, cx)
            && !self.graphics.borrow().sidebar.borrow().chat_requested() && self.overlay_clear_except_drag(window, cx);
        let presented = clone || self.workbench_presented(window, cx);
        let destination = self.context_page.or_else(|| self.settings_destination())
            .or(self.session_action_scope().map(|_| Destination::SessionAction))
            .or(clone.then_some(Destination::Clone));
        let review = self.dock_page_exposed(TabId::Review, window);
        let history = self.dock_page_exposed(TabId::GitTree, window);
        let dock = (review || history).then_some((review, history));
        let tasks = self.tasks_exposed(window);
        let usage = !self.sidebar_child_open() && self.global_stats && self.dock_page_exposed(TabId::Status, window);
        let refresh_git = dock.is_some() && allowed && !self.workbench_child_open(cx);
        if let Some(backend) = &mut self.backend {
            if !clone { backend.retire_clone_drawer(cx); }
            backend.set_workbench_destination(destination, cx);
            backend.sync_workbench_dock(dock, tasks, usage, bots, cx);
            if allowed { backend.set_workbench_input_enabled(true, cx); }
            if let Some(view) = backend.workbench() {
                view.update(cx, |view, cx| {
                    #[cfg(feature = "creation")]
                    view.set_asset_drag(asset_drag, cx);
                    view.set_creation_pages(&creation, cx);
                });
            }
            if !allowed { backend.set_workbench_input_enabled(false, cx); }
            backend.sync_workbench(presented, cx);
            if bots[2] && allowed && let Some(view) = backend.workbench() {
                view.read(cx).bot_status.clone().update(cx, |pane, cx| pane.refresh_status(Instant::now(), cx));
            }
            if dock.is_some() && let Some(view) = backend.workbench() {
                view.read(cx).git().update(cx, |pane, cx| pane.refresh_visible(refresh_git, Instant::now(), cx));
            }
        }
    }

    pub(super) fn modal_context(&self) -> bool {
        self.session_modal.is_some() || self.context_page.is_some_and(|page| page != Destination::Archive)
    }

    pub(super) fn archive_composing(&self, window: &mut Window, cx: &mut App) -> bool {
        self.context_page == Some(Destination::Archive) && self.backend.as_ref().and_then(|b| b.workbench())
            .is_some_and(|view| view.update(cx, |view, cx| view.settings_composing(window, cx)))
    }

    pub(super) fn leave_archive(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.context_page != Some(Destination::Archive) || self.set_context_page(None, window, cx)
    }

    pub(crate) fn return_from_archive(window: &mut Window, cx: &mut App) {
        if let Some(root) = Self::for_window(window, cx) {
            root.update(cx, |root, cx| root.leave_archive(window, cx));
        }
    }

    pub(super) fn set_context_page(&mut self, page: Option<Destination>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if page == self.context_page || self.archive_composing(window, cx) || !self.workbench_overlay_clear(window, cx) || self.workbench_child_open(cx)
            || (page.is_some() && (self.modal_context() || !self.backend_visible(window, cx)
                || self.backend.as_ref().is_none_or(|b| b.workbench().is_none() || !b.workbench_scope(true).active)
                || self.sidebar.update(cx, |view, cx| view.project_composing(window, cx, true))
                || !self.content.update(cx, |view, cx| view.can_open_settings(window, cx))))
        { return false; }
        self.context_page = page;
        self.context_scope = page.and_then(|_| self.backend.as_ref().map(|b| b.workbench_scope(true)));
        window.focus(&self.panel_focus, cx);
        self.sync_workbench(window, cx);
        if page.is_some() && let Some(view) = self.backend.as_ref().and_then(|backend| backend.workbench()) {
            view.update(cx, |view, cx| view.focus_page(window, cx));
        }
        self.sync_inline_references(false, window, cx);
        let auth_visible = self.auth_surface_visible(window, cx);
        if let Some(backend) = &mut self.backend { backend.set_auth_surface(auth_visible, cx); }
        cx.notify();
        true
    }

    pub(super) fn open_archive(&mut self, intent: &crate::sidebar::organizer::ArchiveIntent, window: &mut Window, cx: &mut Context<Self>) {
        if self.context_page == Some(Destination::Archive) {
            self.leave_archive(window, cx);
            return;
        }
        if self.topbar.read(cx).selected_tab() != TabId::Chat {
            self.navigate_topbar(&self.topbar.clone(), OneironNav::Tab(TabId::Chat), window, cx);
            if !self.backend_visible(window, cx) { return; }
            if let Some(backend) = &mut self.backend { backend.set_active(true, cx); }
        }
        if self.backend.as_ref().is_some_and(|b| b.admits_archive(intent)) {
            self.set_context_page(Some(Destination::Archive), window, cx);
        }
    }

    pub(super) fn session_menu_exposed(&self, window: &Window, cx: &App) -> bool {
        !self.full_page() && self.context_page.is_none() && self.backend_owner_visible(window, cx)
            && self.sidebar.read(cx).show_sessions() && !self.sidebar_child_open()
            && self.workbench_overlay_clear(window, cx) && !self.workbench_child_open(cx)
            && !self.sidebar.read(cx).row_menu_open()
    }

    pub(super) fn start_session_menu(&mut self, intent: &crate::sidebar::organizer::SessionMenuIntent, window: &mut Window, cx: &mut Context<Self>) {
        use crate::sidebar::organizer::SessionMenuOperation;
        let in_place = intent.operation.in_place();
        if !in_place && !self.leave_archive(window, cx) { return; }
        let background_discard = intent.operation == SessionMenuOperation::DiscardLocalDraft
            && self.backend.as_ref().is_some_and(|backend| backend.is_background_draft_discard(intent));
        let exposed = if in_place {
            let visible = match self.context_page {
                Some(Destination::Archive) => self.workbench_input_allowed(window, cx),
                None => !self.full_page() && self.sidebar.read(cx).show_sessions() && self.workbench_overlay_clear(window, cx),
                _ => false,
            };
            visible && !self.workbench_child_open(cx) && !self.sidebar.read(cx).row_menu_open()
        } else {
            self.session_menu_exposed(window, cx)
                && (background_discard || (!self.sidebar.update(cx, |view, cx| view.project_composing(window, cx, true))
                    && self.content.update(cx, |view, cx| view.can_open_settings(window, cx))))
        };
        if let Some(backend) = &mut self.backend {
            backend.start_session_menu(intent, exposed, &self.content, window, cx);
        }
        self.finish_session_menu(exposed, window, cx);
        cx.notify();
    }

    pub(super) fn finish_session_menu(&mut self, exposed: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(backend) = &mut self.backend else { return; };
        let pending = backend.session_menu_pending();
        let action = backend.take_session_action(exposed);
        if pending && !backend.session_menu_pending() { cx.notify(); }
        if let Some((action, label, folder)) = action && !self.open_session_action(action, label, folder, window, cx) {
            if let Some(backend) = &mut self.backend { backend.session_menu_not_sent(); }
        }
    }

    pub(super) fn take_command_pane(&mut self, allowed: bool, window: &mut Window, cx: &mut Context<Self>) {
        use crate::backend_commands::CommandPane;
        let Some(pane) = self.backend.as_mut().and_then(|backend| backend.take_command_pane(allowed, &self.content, window, cx)) else { return; };
        if !allowed || !self.workbench_overlay_clear(window, cx) || self.context_page.is_some() { return; }
        match pane {
            CommandPane::Settings | CommandPane::Usage => {
                let page = if matches!(pane, CommandPane::Settings) { Destination::Capabilities } else { Destination::Usage };
                let sidebar = self.graphics.borrow().sidebar.clone();
                let mut sidebar = sidebar.borrow_mut();
                sidebar.settings_request = Some(true);
                sidebar.settings_section_request = Some(crate::sidebar::destination_section(page));
                window.refresh();
            }
            CommandPane::Fork(path) => {
                if self.backend.as_ref().and_then(|b| b.workbench_scope(true).target)
                    .is_some_and(|t| t.session_path.as_ref() == Some(&path)) {
                    self.open_session_action(crate::sidebar::organizer::RowOrganizerAction::Fork, String::new(), None, window, cx);
                }
            }
            CommandPane::Trust => {
                // The existing chat panel owns trust display and approval.
                if let Some(backend) = &mut self.backend { backend.open_slash_trust(); }
            }
            CommandPane::Auth { provider } => {
                self.slash_auth_provider = Some(provider);
                let sidebar = self.graphics.borrow().sidebar.clone();
                let mut sidebar = sidebar.borrow_mut();
                sidebar.settings_request = Some(true);
                sidebar.settings_section_request = Some(crate::sidebar::destination_section(Destination::Providers));
                window.refresh();
            }
        }
        cx.notify();
    }
}
