use gpui::{AnyWindowHandle, App, AppContext as _, Context, Entity, EntityInputHandler, Focusable, Window};
use gpui_base::input::InputState;

use pion_native_dev::p4_auth::valid_reply_length;

use crate::backend_auth::TextChallenge;

use super::{AUTH_SUBMIT_ID, Activation, InteractionPanel, WorkspaceAction, WorkspaceRequest};

pub(super) struct AuthEditor {
    pub(super) challenge: TextChallenge,
    pub(super) input: Entity<InputState>,
    window: AnyWindowHandle,
}

impl AuthEditor {
    pub(super) fn new(challenge: TextChallenge, window: &mut Window, cx: &mut Context<InteractionPanel>) -> Self {
        // The provider's `secret` flag does not control local presentation.
        // Keep visible OTPs and secrets on the same password-masked path.
        let input = cx.new(|cx| InputState::new(window, cx).masked(true)
            .placeholder("认证回复（输入内容始终遮罩）"));
        Self { challenge, input, window: window.window_handle() }
    }

    pub(super) fn composing(&self, window: &mut Window, cx: &mut App) -> bool {
        self.input.update(cx, |input, cx| input.marked_text_range(window, cx).is_some())
    }

    fn retire(self, cx: &mut App) {
        // Retire synchronously, including handlers from the last painted frame.
        // set_value needs a live Window; clearing a detached editor must never
        // touch the editor that replaces it.
        self.input.update(cx, |input, cx| input.set_disabled(true, cx));
        cx.defer(move |cx| {
            let _ = self.window.update(cx, |_, window, cx| self.reset(window, cx));
        });
    }

    fn reset(self, window: &mut Window, cx: &mut App) {
        let focus = self.input.focus_handle(cx);
        self.input.update(cx, |input, cx| {
            input.set_disabled(true, cx);
            input.unmark_text(window, cx);
            // Unlike a normal edit, set_value clears both undo and redo.
            input.set_value("", window, cx);
        });
        if focus.is_focused(window) { window.blur(cx); }
    }
}

impl InteractionPanel {
    pub(crate) fn auth_composing(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.window_input_active(window) && self.auth_editor.as_ref().is_some_and(|editor|
            editor.input.focus_handle(cx).is_focused(window) && editor.composing(window, cx))
    }

    pub fn clear_auth_text(&mut self, cx: &mut Context<Self>) {
        if let Some(editor) = self.retire_auth_editor() {
            editor.retire(cx);
            cx.notify();
        }
    }

    fn retire_auth_editor(&mut self) -> Option<AuthEditor> {
        self.auth_submit = None;
        self.auth_pointer_press = None;
        let editor = self.auth_editor.take()?;
        self.workspace_key_press = None;
        self.auth_text_over_limit = false;
        self.auth_input_generation = self.auth_input_generation.saturating_add(1);
        self.hover.retain(|(_, _, id, _), _| *id != AUTH_SUBMIT_ID);
        Some(editor)
    }

    pub(super) fn auth_submit_ready(&self, activation: Activation, request: WorkspaceRequest, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.accepts_workspace(activation, request, window)
            && gpui_base::active_focus_trap(window, cx).is_none()
            && self.auth_editor.as_ref().is_some_and(|editor| !editor.composing(window, cx))
    }

    pub(super) fn emit_auth_submit(&mut self, activation: Activation, request: WorkspaceRequest, cx: &mut Context<Self>) {
        self.auth_submit = Some(activation);
        cx.emit(request);
        // Only a synchronous listener of this marker may consume the field.
        let panel = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = panel.update(cx, |panel, _| {
                if panel.auth_submit == Some(activation) { panel.auth_submit = None; }
            });
        });
    }

    /// Consume the current editor once, from the explicit marker's event Context.
    pub fn take_auth_text(&mut self, expected: &TextChallenge, window: &mut Window, cx: &mut Context<Self>) -> Option<String> {
        let activation = self.auth_submit.take()?;
        let request = WorkspaceRequest { revision: activation.incarnation, action: WorkspaceAction::SubmitAuthText };
        if !self.auth_submit_ready(activation, request, window, cx) { return None; }
        let editor = self.auth_editor.as_ref()?;
        if &editor.challenge != expected || editor.window.window_id() != window.window_handle().window_id() { return None; }
        let value = editor.input.read(cx).text().to_string();
        if !valid_reply_length(&value) {
            self.auth_text_over_limit = true;
            cx.notify();
            return None;
        }
        self.retire_auth_editor()?.reset(window, cx);
        cx.notify();
        Some(value)
    }
}
