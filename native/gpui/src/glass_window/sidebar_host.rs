//! Bridge the mounted sidebar to the window's layout, workbench and chat route.
use super::{DockHandle, MainView, OverlayGlass, RootView, RowTaskHistory, SessionCards, SidebarView, TabId};
use crate::business_workbench::BusinessWorkbench;
use gpui::{App, Entity, Window};

impl RootView {
    // Sidebar listeners already hold their own entity. Consult only the
    // workspace and editor owners to avoid reentering the calling sidebar.
    pub(crate) fn project_action_blocked(owner: &Entity<SidebarView>, window: &mut Window, cx: &mut App, admit: bool) -> bool {
        let Some(root) = Self::for_window(window, cx) else { return true; };
        root.update(cx, |root, cx| {
            root.sidebar != *owner || root.full_page() || root.modal_context() || root.archive_composing(window, cx)
                || root.project_modal.is_some() || root.graphics.borrow().closing || root.dock.resizing()
                || cx.has_active_drag() || !window.is_visible() || !window.is_window_active()
                || gpui_base::active_focus_trap(window, cx).is_some()
                || root.content.update(cx, |view, cx| view.navigation_blocked(window, cx, admit))
        })
    }

    pub(crate) fn selected_session_glass(owner: &Entity<SidebarView>, window: &Window, cx: &App) -> Option<OverlayGlass> {
        let root = Self::for_window(window, cx)?;
        let root = root.read(cx);
        (root.sidebar == *owner).then(|| root.graphics.borrow().selected_session_glass.clone())
    }

    pub(crate) fn session_card_glass(owner: &Entity<SidebarView>, window: &Window, cx: &App) -> Option<SessionCards> {
        let root = Self::for_window(window, cx)?;
        let root = root.read(cx);
        (root.sidebar == *owner).then(|| root.graphics.borrow().session_card_glass.clone())
    }

    /// Reads only the adopted catalog and workbench scope. Sidebar input owns
    /// its entity during this call, so do not reenter the sidebar here.
    pub(crate) fn row_task_history(owner: &Entity<SidebarView>, window: &Window, cx: &App, cwd: &str, route: &str) -> Option<RowTaskHistory> {
        let root = Self::for_window(window, cx)?;
        let root = root.read(cx);
        if root.sidebar != *owner || !root.chat_pane_visible(window) || root.modal_context() { return None; }
        root.resolve_row_task_history(cwd, route).map(|(source, _, _)| source)
    }

    pub(super) fn resolve_row_task_history(&self, cwd: &str, route: &str) -> Option<(RowTaskHistory, Entity<BusinessWorkbench>, String)> {
        let backend = self.backend.as_ref()?;
        let scope = backend.workbench_scope(true);
        if !scope.active { return None; }
        let (view, target, title) = backend.sidebar_task_history(cwd, route)?;
        Some((RowTaskHistory { route: route.to_owned(), target, scope }, view, title))
    }

    pub(super) fn save_sidebar_layout(&self, layout: &crate::sidebar::SidebarLayout) {
        if let Err(error) = self.graphics.borrow_mut().ui_store.save_sidebar_layout(layout) {
            eprintln!("[oneiron-native] sidebar layout save failed: {error}");
        }
    }

    pub(super) fn flush_sidebar_folds(&mut self, cx: &mut App) {
        let (layout, patches) = self.sidebar.update(cx, |view, _| view.take_folds());
        if let Some(layout) = layout { self.save_sidebar_layout(&layout); }
        if let Some(backend) = &mut self.backend {
            for patch in patches { backend.save_sidebar_patch(patch); }
        }
    }

    pub(super) fn sync_chat_page(&mut self, window: &mut Window, cx: &mut App) -> ChatPane {
        let pane = self.chat_pane(cx);
        let backend_route = self.backend.as_ref().map(|backend| backend.chat_route().unwrap_or_default());
        if sync_chat_page(&self.content, &self.sidebar, &self.dock, pane, backend_route, window, cx)
            && let Some(backend) = &mut self.backend {
            backend.resume_chat_projection();
        }
        pane
    }
}

// The Dock keeps one Chat leaf even when the Bot directory replaces MainView.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ChatPane { Conversation, BotDirectory, DemoBot }

impl ChatPane {
    pub(super) fn bot(panel: Option<&crate::bots::BotPanel>, active: Option<&str>) -> Self {
        let Some(panel) = panel else { return Self::DemoBot; };
        if active.and_then(|id| panel.chat_name(id)).is_some() { Self::Conversation } else { Self::BotDirectory }
    }
}

pub(super) fn sync_chat_page(content: &Entity<MainView>, sidebar: &Entity<SidebarView>, dock: &DockHandle,
    pane: ChatPane, backend_route: Option<&str>, window: &mut Window, cx: &mut App) -> bool {
    let sidebar = sidebar.read(cx);
    // A catalog Select can reserve the next revision while the source route
    // still owns the editor. Only the backend's adopted route may replace it.
    let (bot, route) = match backend_route.filter(|_| pane != ChatPane::DemoBot) {
        Some(route) => (false, std::borrow::Cow::Borrowed(route)),
        _ => {
            let (bot, route) = sidebar.preview_chat_route();
            (bot, std::borrow::Cow::Owned(route))
        }
    };
    let (tab, height) = dock.chat_context();
    // Park the same SDK editor, but retire the transcript before prepaint:
    // a mounted BotPanel will never publish an empty ChatGlassFrame for it.
    let tab = if pane == ChatPane::BotDirectory && tab == TabId::Chat.title() { "智能体" } else { tab };
    content.update(cx, |view, cx| {
        view.set_pane_height(height, cx);
        view.set_chat_context(bot, &route, tab, window, cx)
    })
}
