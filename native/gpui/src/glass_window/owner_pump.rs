//! History wakeups and regular owner updates share the window's existing timer.
use super::*;

pub(super) fn start(
    mut history_wake: Option<HistoryWakeReceiver>, window: &mut Window, cx: &mut Context<RootView>,
) {
    cx.spawn_in(window, async move |this, cx| {
        let interval = Duration::from_millis(25);
        let mut last_run_second = None;
        let mut timer = cx.background_executor().timer(interval);
        loop {
            let timer_due = wait_for_owner_pump(Pin::new(&mut timer), &mut history_wake).await;
            let keep = this.update_in(cx, |this: &mut RootView, window, cx| {
                {
                    let mut graphics = this.graphics.borrow_mut();
                    if graphics.closing { return false; }
                    if !graphics.reported_frame { return true; }
                    if let Some(error) = graphics.observe_startup_error() { graphics.fail(error); }
                    if graphics.error.is_some() {
                        drop(graphics);
                        shutdown::request(&this.graphics, &cx.to_async());
                        return false;
                    }
                }
                // Share the owner tick even when the sidebar is hidden or idle.
                if timer_due && this.sidebar.read(cx).folds_due(Instant::now()) {
                    this.flush_sidebar_folds(cx);
                }
                if timer_due && !this.global_stats && !this.sidebar_child_open() && this.dock_page_exposed(TabId::Status, window) {
                    let second = this.backend.as_ref().and_then(|b| b.run_clock_second());
                    if second.is_some() && second != last_run_second { cx.notify(); }
                    last_run_second = second;
                }
                this.sync_project_picker(window, cx);
                let visible = this.backend_visible(window, cx);
                let owner_visible = this.backend_owner_visible(window, cx);
                let (submitted, chat_requested) = {
                    let graphics = this.graphics.borrow();
                    let requested = graphics.sidebar.borrow().chat_requested();
                    (graphics.reported_frame && !graphics.closing, requested)
                };
                // Unadmitted sidebar clicks and F12 only pause input.
                // The adopted page and backend selection own the picker lifetime.
                let model_visible = visible && this.context_page.is_none() && !this.sidebar_child_open();
                let history_visible = model_visible && !chat_requested;
                let sessions_visible = window.is_visible() && !this.full_page() && !this.dock.home() && !this.dock.creation_only()
                    && this.sidebar.read(cx).show_sessions();
                let media_visible = this.backend_media_visible(window, cx);
                let clipboard_visible = this.clipboard_surface_visible(window, cx) && !this.workbench_child_open(cx);
                let references_allowed = this.inline_references_allowed(window, cx);
                let history_input_allowed = history_visible && references_allowed;
                let catalog_input_allowed = visible && this.context_page.is_none() && this.selection_overlay_clear(window, cx);
                // Capture the latest actual row click before an older ACK.
                // Leave the shared intent untouched if render must first expose Chat,
                // or when the click fails the current input/admission gates.
                let queued_sidebar = catalog_input_allowed
                    && this.backend.as_ref().is_some_and(|b| b.sidebar_open_needs_handoff())
                    && chat_requested && !this.tab_input_blocked(window, cx, false);
                let bottom_allowed = history_input_allowed && !this.workbench_child_open(cx);
                let tool_images_visible = bottom_allowed && this.content.read(cx).status_drawer_current(window, cx);
                let auth_visible = this.auth_surface_visible(window, cx);
                let menu_exposed = this.session_menu_exposed(window, cx)
                    && (this.backend.as_ref().is_none_or(|backend| !backend.session_menu_pending())
                        || !this.content.update(cx, |view, cx| view.navigation_blocked(window, cx, false)));
                let Some(backend) = &mut this.backend else { return false; };
                if !menu_exposed { backend.retire_session_menu(); }
                // Hiding the window suspends presentation; keep the current SDK selection.
                let visibility_changed = window.is_visible() && backend.set_active(owner_visible, cx);
                this.sync_workbench(window, cx);
                let workbench_presented = this.workbench_presented(window, cx) || (this.clone_drawer_allowed(window, cx)
                    && this.backend.as_ref().is_some_and(|backend| backend.clone_drawer_current(cx)));
                let Some(backend) = &mut this.backend else { return false; };
                let mut sidebar_admitted = false;
                if queued_sidebar {
                    let sidebar = this.graphics.borrow().sidebar.clone();
                    let request = sidebar.borrow().request_chat.clone();
                    if let Some(request) = request {
                        sidebar_admitted = backend.defer_sidebar_session(request.catalog, request.route.as_deref(), false,
                            catalog_input_allowed, &this.content, window, cx).unwrap_or(false);
                        if sidebar_admitted {
                            sidebar.borrow_mut().request_chat = None;
                            backend.children.select(None);
                            this.dock.set_home(false);
                            this.topbar.update(cx, |view, cx| view.select(TabId::Chat, window, cx));
                        }
                    }
                }
                let auth_changed = backend.set_auth_surface(auth_visible, cx);
                backend.sync_workbench(workbench_presented, cx);
                backend.retire_history_bottom(bottom_allowed, &this.content, cx);
                let (keep, changed) = backend.poll(submitted, history_visible, model_visible, history_input_allowed, catalog_input_allowed, sessions_visible, tool_images_visible, media_visible, references_allowed, clipboard_visible, &this.content, window, cx);
                backend.sync_workbench(workbench_presented, cx);
                let project_done = std::mem::take(&mut backend.project_picker.action_done);
                let created = backend.project_picker.created.take();
                let destination_committed = backend.take_workbench_destination_committed();
                if destination_committed && this.context_page.is_some() {
                    this.context_page = None;
                    this.context_scope = None;
                    this.sync_workbench(window, cx);
                    cx.notify();
                }
                if project_done { this.finish_project_action(window, cx); }
                if let Some(intent) = created { this.finish_sidebar_create(&intent, window, cx); }
                this.take_command_pane(history_input_allowed, window, cx);
                let menu_exposed = menu_exposed && this.session_menu_exposed(window, cx);
                this.finish_session_menu(menu_exposed, window, cx);
                if changed || visibility_changed || auth_changed || sidebar_admitted {
                    this.sync_chat_page(window, cx);
                    cx.notify();
                }
                keep
            });
            if !matches!(keep, Ok(true)) { break; }
            if timer_due { timer = cx.background_executor().timer(interval); }
        }
    }).detach();
}

/// `true` means the original timer fired and should be rearmed after the pump.
/// Receipt wakes keep that timer alive; an already-due timer retains priority.
pub(super) async fn wait_for_owner_pump(mut timer: Pin<&mut impl Future<Output = ()>>,
    history_wake: &mut Option<HistoryWakeReceiver>) -> bool {
    if let Some(wake) = history_wake.as_ref() {
        let signal = {
            let mut recv = pin!(wake.recv());
            poll_fn(|cx| {
                if timer.as_mut().poll(cx).is_ready() { return Poll::Ready(None); }
                recv.as_mut().poll(cx).map(Some)
            }).await
        };
        match signal {
            Some(true) => return false,
            Some(false) => { *history_wake = None; timer.await; }
            None => {}
        }
    } else {
        timer.await;
    }
    // The upcoming normal pass also covers any hint already buffered.
    if let Some(wake) = history_wake { let _ = wake.try_recv(); }
    true
}
