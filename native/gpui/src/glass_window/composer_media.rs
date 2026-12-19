//! Route media dialog, file picker and clipboard results to the active composer.
use super::{MainView, MediaDialog, RootView, Selection, clipboard_attachment};
#[cfg(not(target_os = "linux"))]
use super::desktop_keys;
use crate::composer_view::{BackendPasteTarget, BackendPickedFiles, MediaClick};
use crate::media_dialog::MediaDialogRequest;
use gpui::{App, Context, Entity, Window};

pub(super) fn subscribe(
    dialog: &Entity<MediaDialog<Selection>>, content: &Entity<MainView>,
    window: &mut Window, cx: &mut Context<RootView>,
) {
    cx.observe(dialog, |_, _, cx| cx.notify()).detach();
    cx.subscribe_in(dialog, window, |this, _, event: &MediaDialogRequest<Selection>, window, cx| {
        let allowed = this.backend_media_visible(window, cx) && window.is_window_active();
        if let Some(backend) = &mut this.backend { backend.media_action(event, allowed, &this.content, window, cx); cx.notify(); }
    }).detach();
    cx.subscribe_in(content, window, |this, _, event: &MediaClick, window, cx| {
        if !this.inline_references_allowed(window, cx) { return; }
        if let Some(backend) = &mut this.backend {
            backend.inline_media_action(event, &this.content, window, cx);
            cx.notify();
        }
    }).detach();
    cx.subscribe_in(content, window, |this, _, event: &BackendPickedFiles, window, cx| {
        if !this.backend_media_visible(window, cx) || this.media_dialog_open(cx)
            || gpui_base::active_focus_trap(window, cx).is_some()
            || (event.dropped && !window.is_window_active()) { return; }
        if let Some(backend) = &mut this.backend { backend.picked_files(event, &this.content, window, cx); cx.notify(); }
    }).detach();
}

impl RootView {
    pub(super) fn media_dialog_open(&self, cx: &App) -> bool {
        self.media_dialog.as_ref().is_some_and(|dialog| dialog.read(cx).is_open())
    }

    pub(super) fn backend_media_visible(&self, window: &Window, cx: &App) -> bool {
        !self.sidebar_child_open() && self.context_page.is_none() && self.backend_visible(window, cx)
            && !self.dock.resizing() && !cx.has_active_drag() && !self.sidebar.read(cx).project_dialog_open()
            && !self.graphics.borrow().sidebar.borrow().chat_requested()
    }

    pub(super) fn clipboard_surface_visible(&self, window: &Window, cx: &App) -> bool {
        self.backend_media_visible(window, cx) && !self.media_dialog_open(cx)
            && gpui_base::active_focus_trap(window, cx).is_none() && {
                let graphics = self.graphics.borrow();
                let picker = graphics.picker.borrow();
                !graphics.closing && !picker.is_busy() && !picker.closing()
            }
    }

    #[cfg(target_os = "linux")]
    pub(super) fn composer_paste(&mut self, _: &gpui_base::input::Paste, window: &mut Window, cx: &mut Context<Self>) {
        if !gpui_linux::is_composer_paste_key() || self.backend.is_none()
            || !self.content.read(cx).owns_text_focus(window, cx) { return; }
        // Empty, failed, and repeated pastes must not reach the stock blocking read.
        cx.stop_propagation();
        if self.clipboard_read.is_some() || !self.clipboard_paste_allowed(window, cx)
            || self.content.update(cx, |view, cx| view.clipboard_paste_input_blocked(window, cx)) { return; }
        let Some(editor) = self.content.read(cx).clipboard_text_target(window, cx) else { return; };
        let target = self.content.update(cx, |view, cx| view.clipboard_paste_target(window, cx));
        let Some(read) = gpui_linux::request_composer_paste(target.is_some()) else { return; };
        self.clipboard_read = Some(cx.spawn_in(window, async move |this, cx| {
            let paste = read.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.clipboard_read = None;
                let Some(paste) = paste else { return; };
                if !this.clipboard_paste_allowed(window, cx) { return; }
                if let gpui_linux::ComposerPaste::Text(text) = paste {
                    this.content.update(cx, |view, cx| view.apply_clipboard_text(&editor, &text, window, cx));
                } else if let (Some(target), Some(payload)) = (target, clipboard_attachment::media_payload(paste)) {
                    this.paste_attachment(&target, payload, window, cx);
                }
            });
        }));
    }

    #[cfg(not(target_os = "linux"))]
    pub(super) fn desktop_paste(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use gpui::EntityInputHandler;
        if self.clipboard_read.is_some() || !self.clipboard_paste_allowed(window, cx)
            || !self.content.read(cx).owns_text_focus(window, cx)
            || self.content.update(cx, |view, cx| view.clipboard_paste_input_blocked(window, cx)) { return; }
        let target = self.content.update(cx, |view, cx| view.clipboard_paste_target(window, cx));
        let Some(item) = cx.read_from_clipboard() else { return; };
        let Some(entry) = clipboard_attachment::desktop_entry(item, target.is_some()) else { return; };
        if let gpui::ClipboardEntry::String(text) = entry {
            if let Some(input) = desktop_keys::editor(window, cx) {
                input.update(cx, |input, cx| input.replace_text_in_range(None, &text.text, window, cx));
            }
            return;
        }
        let Some(target) = target else { return; };
        let read = cx.background_executor().spawn(async move { clipboard_attachment::desktop_media(entry) });
        self.clipboard_read = Some(cx.spawn_in(window, async move |this, cx| {
            let payload = read.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.clipboard_read = None;
                if let Some(payload) = payload && this.clipboard_paste_allowed(window, cx) {
                    this.paste_attachment(&target, payload, window, cx);
                }
            });
        }));
    }

    fn paste_attachment(&mut self, target: &BackendPasteTarget,
        payload: clipboard_attachment::PastePayload, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.content.update(cx, |view, cx| view.clipboard_paste_target(window, cx));
        if current.as_ref() == Some(target) && let Some(backend) = &mut self.backend {
            backend.paste_clipboard(target, payload, &self.content, window, cx);
            cx.notify();
        }
    }

    fn clipboard_paste_allowed(&self, window: &Window, cx: &App) -> bool {
        if !self.sidebar.read(cx).bot_target() || self.backend.as_ref().and_then(|b| b.workbench()).is_some() {
            return self.backend_input_allowed(window, cx) && self.clipboard_surface_visible(window, cx)
                && !self.workbench_child_open(cx);
        }
        // Only the local preview editor lacks a backend clipboard/media target.
        if !self.chat_pane_visible(window) || !window.is_window_active() || self.context_page.is_some()
            || self.project_modal.is_some() || self.dock.resizing() || cx.has_active_drag()
            || gpui_base::active_focus_trap(window, cx).is_some() { return false; }
        let graphics = self.graphics.borrow();
        let picker = graphics.picker.borrow();
        !picker.is_busy() && !picker.closing()
    }
}
