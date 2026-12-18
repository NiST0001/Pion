//! Connect workbench projections and composer intents to this window's root.
use super::*;
use crate::business_workbench::BusinessWorkbench;

pub(super) fn workbench(
    view: &Entity<BusinessWorkbench>, sidebar: &Entity<SidebarView>,
    window: &mut Window, cx: &mut Context<RootView>,
) {
    cx.subscribe(sidebar, |this: &mut RootView, _, layout: &crate::sidebar::SidebarLayout, _| {
        this.save_sidebar_layout(layout);
    }).detach();
    cx.subscribe(sidebar, |this: &mut RootView, _, patch: &crate::sidebar::organizer::SidebarPatch, cx| {
        if let Some(backend) = &mut this.backend {
            backend.save_sidebar_patch(patch.clone());
            cx.notify();
        }
    }).detach();
    cx.subscribe_in(sidebar, window, |this: &mut RootView, owner, event: &project_picker::OpenProjectPicker, window, cx| {
        if owner == &this.sidebar { this.open_project_picker(event, window, cx); }
    }).detach();
    cx.subscribe_in(sidebar, window, |this: &mut RootView, sidebar, event: &crate::sidebar::ProjectIntent, window, cx| {
        if *sidebar == this.sidebar { this.open_project_action(event, window, cx); }
    }).detach();
    cx.subscribe_in(sidebar, window, |this: &mut RootView, sidebar, event: &crate::sidebar::organizer::FolderIntent, window, cx| {
        if *sidebar == this.sidebar { this.open_folder_dialog(&event.cwd, Some(&event.id), event.action, window, cx); }
    }).detach();
    cx.subscribe_in(sidebar, window, |this: &mut RootView, sidebar, event: &crate::sidebar::organizer::ArchiveIntent, window, cx| {
        if *sidebar == this.sidebar { this.open_archive(event, window, cx); }
    }).detach();
    cx.subscribe_in(sidebar, window, |this: &mut RootView, sidebar, event: &crate::sidebar::organizer::SessionMenuIntent, window, cx| {
        if *sidebar == this.sidebar { this.start_session_menu(event, window, cx); }
    }).detach();
    cx.subscribe(view, |this: &mut RootView, view, event: &crate::p4_sessions::OrganizerProjection, cx| {
        if let Some(backend) = &mut this.backend && backend.workbench() == Some(&view) {
            backend.project_sidebar_organizer(&this.sidebar, event, cx);
        }
    }).detach();
    cx.subscribe_in(view, window, |this: &mut RootView, view, event: &crate::business_workbench::PreferencesEvent, window, cx| {
        if this.backend.as_ref().and_then(|backend| backend.workbench()) != Some(&view) { return; }
        match event {
            crate::business_workbench::PreferencesEvent::Display { metadata } => {
                this.adopt_settings_metadata(metadata.clone(), cx);
            }
            crate::business_workbench::PreferencesEvent::Navigate { page }
                if this.workbench_input_allowed(window, cx) => {
                let destination = match *page {
                    "notifications" => Destination::Notifications, "usage" => Destination::Usage,
                    "questions" => Destination::Questions, "subagents" => Destination::Subagents,
                    _ => return,
                };
                this.graphics.borrow().sidebar.borrow_mut().settings_section_request =
                    Some(crate::sidebar::destination_section(destination));
            }
            crate::business_workbench::PreferencesEvent::Command { name, scope }
                if this.settings_destination() == Some(Destination::Session)
                    && this.workbench_input_allowed(window, cx) => {
                if let Some(backend) = &mut this.backend {
                    backend.settings_command(scope, name, &this.content, window, cx);
                }
            }
            _ => {},
        }
        cx.notify();
        window.refresh();
    }).detach();
    cx.observe(view, |_: &mut RootView, _, cx| cx.notify()).detach();
    cx.subscribe_in(view, window, |this: &mut RootView, _, link: &crate::business_workbench::CreationLink, window, cx| {
        let from = TabId::Creation(link.from);
        let to = TabId::Creation(link.to);
        if !this.dock_page_exposed(from, window) { return; }
        this.topbar.update(cx, |bar, cx| {
            if !this.dock.pane_visible(to) { bar.select(from, window, cx); }
            bar.select(to, window, cx);
        });
        cx.notify();
    }).detach();
    // GitTree is a second projection of GitPanel, not its Render impl.
    let git = view.read(cx).git();
    cx.observe_in(&git, window, |this: &mut RootView, _, window, cx| {
        if this.dock_page_exposed(TabId::GitTree, window) { cx.notify(); }
    }).detach();
    cx.subscribe_in(view, window, |this: &mut RootView, view, event: &crate::business_wire::BusinessRequest, window, cx| {
        let dock_allowed = match dock_request_tab(event) {
            Some(TabId::Tasks) => this.tasks_exposed(window) && this.workbench_overlay_clear(window, cx),
            Some(tab) => this.dock_page_exposed(tab, window) && this.dock_git_allowed(window, cx),
            None => false,
        };
        let read = crate::business_workbench::settings_read(event)
            || (event.params["domain"] == "tasks" && event.params["operation"] == "snapshot"
                && this.tasks_exposed(window));
        let allowed = if event.params["domain"] == "creation" {
            !this.graphics.borrow().closing && (read || this.settings_destination() == Some(Destination::Creation)
                && this.workbench_input_allowed(window, cx) || this.creation_exposed(window) && this.workbench_overlay_clear(window, cx))
        } else if event.params["domain"] == "bots" {
            this.bot_panes(window, cx).contains(&true) && (read || this.workbench_overlay_clear(window, cx))
        } else if read { this.workbench_presented(window, cx) }
            else { (this.workbench_input_allowed(window, cx) || dock_allowed) && !this.workbench_child_open(cx) };
        if let Some(backend) = &mut this.backend && backend.workbench() == Some(&view)
            && backend.workbench_request(event, allowed, cx)
            && event.params["domain"] == "sessions" && event.params["operation"] == "delete" {
            this.close_session_modal(window, cx);
        }
    }).detach();
    cx.subscribe_in(view, window, |this: &mut RootView, _, event: &crate::p4_capabilities::ModeChanged, window, cx| {
        let allowed = this.workbench_input_allowed(window, cx) && !this.workbench_child_open(cx);
        if let Some(backend) = &mut this.backend { backend.workbench_mode_changed(event, allowed, cx); }
    }).detach();
    cx.subscribe(view, |_: &mut RootView, _, _: &crate::p4_tasks::child_session_view::ChildSurfaceEvent, cx| cx.notify()).detach();
    cx.subscribe_in(view, window, |this: &mut RootView, view, event: &crate::p4_sessions::RewindAction, window, cx| {
        let exposed = this.workbench_input_allowed(window, cx) && !this.workbench_child_open(cx);
        if let Some(backend) = &mut this.backend && backend.workbench() == Some(&view) {
            backend.rewind_action(event, exposed, &this.content, window, cx);
            cx.notify();
        }
    }).detach();
    let sessions = view.read(cx).sessions();
    cx.subscribe_in(&sessions, window, |this: &mut RootView, _, event: &crate::p4_sessions::ActionFinished, window, cx| {
        if this.session_action_scope() == Some(&event.0) { this.close_session_modal(window, cx); }
    }).detach();
    let bots = view.read(cx).bots.clone();
    sidebar.update(cx, |rail, cx| rail.set_bot_panel(bots.clone(), window, cx));
    cx.observe(&bots, |_: &mut RootView, _, cx| cx.notify()).detach();
    cx.subscribe_in(&bots, window, |this: &mut RootView, _, _: &crate::bots::ShowBotPage, window, cx| {
        if this.bot_panes(window, cx)[0] {
            if let Some(backend) = &mut this.backend { backend.cancel_bot_open(); }
            this.topbar.update(cx, |bar, cx| bar.select(TabId::Chat, window, cx));
            cx.notify();
        }
    }).detach();
    cx.subscribe_in(view, window, |this: &mut RootView, view, event: &crate::bots::BotOpen, window, cx| {
        if !this.bot_panes(window, cx)[0] || !this.workbench_overlay_clear(window, cx)
            || this.backend.as_ref().and_then(|b| b.workbench()) != Some(&view) { return; }
        this.topbar.update(cx, |bar, cx| bar.select(TabId::Chat, window, cx));
        if let Some(backend) = &mut this.backend {
            backend.open_bot(event, &this.content, window, cx);
        }
        cx.notify();
    }).detach();
    use crate::business_workbench::{GitWorktreeSwitch, SessionOpenIntent, SessionOperationReceipt};
    cx.subscribe_in(view, window, |this: &mut RootView, view, event: &GitWorktreeSwitch, window, cx| {
        let exposed = this.dock_git_allowed(window, cx) && this.dock_page_exposed(TabId::Review, window);
        let scope = view.read(cx).scope().clone();
        let generation = view.read(cx).navigation_revision();
        let cwd = if exposed && event.confirmed { view.update(cx, |view, cx| view.take_switch(event, cx)) } else { None };
        if let Some(backend) = &mut this.backend {
            backend.workbench_git_switch(event, cwd, &scope, generation, exposed, &this.content, window, cx);
        }
        cx.notify();
    }).detach();
    cx.subscribe_in(view, window, |this: &mut RootView, view, event: &SessionOpenIntent, window, cx| {
        let exposed = this.workbench_input_allowed(window, cx) && !this.workbench_child_open(cx);
        if this.context_page == Some(Destination::Archive) && !this.archive_composing(window, cx)
            && let Some(backend) = &mut this.backend
            && backend.open_workbench_archive(event, &view.read(cx).scope().clone(), exposed, &this.content, window, cx) {
            this.leave_archive(window, cx);
        }
        cx.notify();
    }).detach();
    cx.subscribe_in(view, window, |this: &mut RootView, view, event: &SessionOperationReceipt, window, cx| {
        if !event.is_open_result() { return; }
        let exposed = this.workbench_input_allowed(window, cx) && !this.workbench_child_open(cx);
        let scope = view.read(cx).scope().clone();
        let generation = view.read(cx).navigation_revision();
        if let Some(backend) = &mut this.backend
            && !backend.open_workbench_effect(event, &scope, generation, exposed, &this.content, window, cx)
        {
            view.update(cx, |view, cx| view.open_not_admitted(event, cx));
        }
        cx.notify();
    }).detach();
    view.update(cx, |view, cx| view.set_switch_available(true, cx));
}

pub(super) fn interactions(
    panel: &Entity<InteractionPanel>, sidebar: &Entity<SidebarView>, content: &Entity<MainView>,
    backend: Option<&backend_workspace::Workspace>, request_close: Rc<dyn Fn(&mut App)>,
    window: &mut Window, cx: &mut Context<RootView>,
) {
    cx.subscribe_in(sidebar, window, |this: &mut RootView, owner, intent: &crate::sidebar::CreateIntent, window, cx| {
        if owner != &this.sidebar || this.topbar_navigation_blocked(window, cx, false) { return; }
        if intent.kind == crate::sidebar::CreateKind::Folder {
            this.finish_sidebar_create(intent, window, cx);
            return;
        }
        this.navigate_topbar(&this.topbar.clone(), OneironNav::Tab(TabId::Chat), window, cx);
        if !this.backend_visible(window, cx) { return; }
        if let Some(backend) = &mut this.backend {
            backend.set_active(true, cx);
            backend.children.select(None);
            if backend.project_cwd() != intent.cwd {
                backend.switch_project(intent.cwd.clone(), Some(intent.kind), &this.content, window, cx);
            } else {
                this.finish_sidebar_create(intent, window, cx);
            }
        }
    }).detach();
    cx.subscribe_in(sidebar, window, |this: &mut RootView, owner, intent: &NewDraftIntent, window, cx| {
        if owner == &this.sidebar { this.open_new_draft(intent, window, cx); }
    }).detach();
    cx.observe_window_visibility(window, |this: &mut RootView, _, window, cx| {
        if !window.is_visible() && let Some(backend) = &mut this.backend {
            backend.retire_resume_drawer();
            backend.retire_media_input(true, window, cx);
            backend.sync_workbench(false, cx);
            backend.set_auth_surface(false, cx);
            backend.retire_inline_references(cx);
            backend.retire_slash_mode_display();
        }
    }).detach();
    cx.observe_in(content, window, |this: &mut RootView, _, window, cx| {
        // IME commits and native paste can edit without a key event.
        if let Some(backend) = this.backend.as_ref().filter(|b| b.searching())
            && let Some(route) = backend.chat_route()
            && this.content.read(cx).backend_draft_receipt(route, cx).is_some_and(|d| !d.text.is_empty()) {
            this.cancel_keyword(cx);
        }
        // Tab commits can hide a page ahead of the next root render.
        if !this.dock_page_exposed(TabId::Terminal, window) {
            this.sync_terminal_surface(false, window, cx);
        }
        if !this.auth_surface_visible(window, cx) && let Some(backend) = &mut this.backend {
            if backend.set_auth_surface(false, cx) { cx.notify(); }
        }
        this.sync_inline_references(true, window, cx);
    }).detach();
    cx.observe_keystrokes(|this: &mut RootView, _, window, cx| {
        this.sync_inline_references(true, window, cx);
    }).detach();
    cx.subscribe_in(panel, window, |this: &mut RootView, _, event: &InlineReferenceRequest, window, cx| {
        if !this.inline_references_allowed(window, cx) || this.content.update(cx, |view, cx| view.navigation_blocked(window, cx, true)) { return; }
        if let Some(backend) = &mut this.backend {
            backend.inline_reference_action(event, &this.content, window, cx);
            cx.notify();
        }
    }).detach();
    cx.subscribe_in(content, window, |this: &mut RootView, owner, event: &crate::chat_view::MarkdownLinkIntent, window, cx| {
        if owner != &this.content || !this.inline_references_allowed(window, cx)
            || this.content.update(cx, |view, cx| view.navigation_blocked(window, cx, false)) { return; }
        if let Some(backend) = &mut this.backend {
            if event.code().is_some() {
                if !this.graphics.borrow().closing {
                    backend.copy_markdown_code(event, &owner, window, cx);
                }
            } else {
                backend.open_markdown_link(event, &owner, window, cx);
                cx.notify();
            }
        }
    }).detach();
    cx.subscribe_in(content, window, |this: &mut RootView, owner, event: &crate::chat_view::SessionControlRequest, window, cx| {
        if owner != &this.content || !this.history_bottom_allowed(window, cx)
            || this.graphics.borrow().closing { return; }
        if event.control == crate::chat_view::SessionControl::Project {
            this.open_composer_project(event, window, cx);
        } else if let Some(backend) = &mut this.backend {
            backend.session_control(event, &owner, window, cx);
            cx.notify();
        }
    }).detach();
    cx.subscribe_in(content, window, move |this: &mut RootView, owner, event: &crate::composer_view::BackendComposerEvent, window, cx| {
        if owner != &this.content || !this.backend_input_allowed(window, cx) { return; }
        if let crate::composer_view::BackendComposerEvent::Command { route, draft } = event
            && pion_native_dev::conversation_state::desktop_command_name(&draft.text) == Some("clone")
        {
            if this.clone_drawer_allowed(window, cx)
                && !this.sidebar.update(cx, |view, cx| view.project_composing(window, cx, true))
            {
                this.sync_workbench(window, cx);
                if let Some(backend) = &mut this.backend {
                    backend.clone_slash(route, draft, &this.content, window, cx);
                }
                cx.notify();
            }
            return;
        }
        if let crate::composer_view::BackendComposerEvent::Command { route, draft } = event
            && let Some(admitted) = this.backend.as_mut().and_then(|backend| backend.verification_slash(route, draft, &this.content, window, cx))
        {
            if admitted && this.set_context_page(Some(Destination::Verification), window, cx) {
                this.content.update(cx, |view, cx| view.clear_backend_command(route, draft, window, cx));
            }
            cx.notify();
            return;
        }
        if let crate::composer_view::BackendComposerEvent::Command { draft, .. } = event
            && pion_native_dev::conversation_state::desktop_command_name(&draft.text) == Some("resume")
            && !this.resume_drawer_allowed(window, cx) { return; }
        if matches!(event, crate::composer_view::BackendComposerEvent::Command { draft, .. }
            if matches!(pion_native_dev::conversation_state::desktop_command_name(&draft.text), Some("plan" | "yolo")))
            && !this.inline_references_allowed(window, cx) { return; }
        let Some(backend) = &mut this.backend else { return; };
        let close = backend.composer(event, &this.content, &this.sidebar, window, cx);
        // Show the existing chat and status after an explicit Send;
        // the backend still owns admission, the draft and any error.
        if backend.searching() || matches!(event, crate::composer_view::BackendComposerEvent::Send { .. }) {
            this.dock.set_home(false);
        }
        cx.notify();
        if close.is_some() {
            let root_id = cx.entity_id();
            let request_close = request_close.clone();
            window.defer(cx, move |window, cx| {
                if RootView::for_window(window, cx).is_some_and(|root| root.entity_id() == root_id) {
                    request_close(cx);
                }
            });
        }
    }).detach();
    cx.subscribe_in(panel, window, |this: &mut RootView, _, event: &InteractionRequest, window, cx| {
        let allowed = this.backend_input_allowed(window, cx);
        if let Some(backend) = &mut this.backend { backend.interaction(event, allowed, cx); }
    }).detach();
    cx.subscribe_in(panel, window, |this: &mut RootView, _, event: &WorkspaceRequest, window, cx| {
        // The emitter has already admitted the fold and hidden the drawer.
        // Its display token still goes through Workspace's ownership checks.
        if matches!(event.action, WorkspaceAction::Model(_, ModelAction::Close)) {
            if let Some(backend) = &mut this.backend {
                backend.action(event, &this.content, window, cx);
                cx.notify();
            }
            return;
        }
        if event.action.is_queue() && !this.content.read(cx).queue_drawer_current(window, cx) { return; }
        if !this.backend_input_allowed(window, cx) || this.content.update(cx, |view, cx| view.navigation_blocked(window, cx, true)) { return; }
        if matches!(event.action, WorkspaceAction::CloneSession(..)) {
            if this.clone_drawer_allowed(window, cx) && this.content.read(cx).command_drawer_current(window, cx)
                && !this.sidebar.update(cx, |view, cx| view.project_composing(window, cx, true))
                && let Some(backend) = &mut this.backend
            {
                backend.clone_drawer_action(event, &this.content, window, cx);
                cx.notify();
            }
            return;
        }
        if event.action.is_resume() && !this.resume_drawer_allowed(window, cx) { return; }
        let desktop_choice = event.action.is_desktop_decision();
        let model_choice = matches!(event.action, WorkspaceAction::Model(..));
        if (desktop_choice || model_choice) && !this.content.read(cx).command_drawer_current(window, cx) { return; }
        if desktop_choice && !this.inline_references_allowed(window, cx) { return; }
        if (model_choice || event.action == WorkspaceAction::OpenModels)
            && (!this.history_bottom_allowed(window, cx) || this.graphics.borrow().closing) { return; }
        if let Some(backend) = &mut this.backend {
            backend.action(event, &this.content, window, cx);
            cx.notify();
        }
    }).detach();
    if let Some(auth) = backend.map(backend_workspace::Workspace::auth_panel) {
        cx.subscribe_in(auth, window, |this: &mut RootView, _, event: &WorkspaceRequest, window, cx| {
            let visible = this.auth_surface_visible(window, cx);
            if let Some(backend) = &mut this.backend {
                backend.set_auth_surface(visible, cx);
                if visible && event.action.is_auth() { backend.action(event, &this.content, window, cx); }
                cx.notify();
            }
        }).detach();
    }
}
