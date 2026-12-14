//! Status-bar actions carry a selection receipt, never editor input.
use super::{App, Entity, MainView, Selection, Window, Workspace};
use crate::{backend_commands::CommandNavigation, chat_view::{SessionControl, SessionControlRequest}};
use pion_native_dev::conversation_state::ConversationMode;

fn mode_change(shown: Option<ConversationMode>, current: Option<ConversationMode>, target: ConversationMode) -> bool {
    shown == current && current != Some(target)
}

fn switch_target(shown: Option<bool>, current: Option<bool>) -> Option<bool> {
    shown.filter(|value| Some(*value) == current).map(|enabled| !enabled)
}

enum PickerAdmission { Reuse, Open }

fn picker_navigation(control: SessionControl) -> CommandNavigation {
    match control {
        SessionControl::Model => CommandNavigation::Model { provider_id: None },
        SessionControl::Thinking => CommandNavigation::Thinking { level: None },
        _ => unreachable!("only Model and Thinking have picker pages"),
    }
}

impl Workspace {
    fn status_selection(&self, route: &str) -> Option<&Selection> {
        self.model_selection().filter(|selection| {
            selection.route == route && selection.revision == self.chat.selection_revision()
        })
    }

    pub(super) fn can_change_mode(&self, selection: &Selection) -> bool {
        self.chat.status_can_mode() && !(self.models.apply_pending() && self.models.pending_at(selection.revision))
    }

    fn status_picker_admission(&self, selection: &Selection, navigation: &CommandNavigation) -> Option<PickerAdmission> {
        if self.model_scope.as_ref() == Some(selection)
            && self.models.can_reuse_picker(selection, navigation) {
            // Reopen the same page without reading or interrupting its flight.
            Some(PickerAdmission::Reuse)
        } else if matches!(navigation, CommandNavigation::Model { .. }) || self.can_choose_thinking(selection) {
            Some(PickerAdmission::Open)
        } else { None }
    }

    pub(super) fn status_control_admission(&self, route: &str) -> (bool, bool, bool, bool) {
        let Some(selection) = self.status_selection(route) else {
            return (false, false, false, false);
        };
        let can_mode = self.can_change_mode(selection);
        let can_model = self.status_picker_admission(selection, &picker_navigation(SessionControl::Model)).is_some();
        let can_think = self.status_picker_admission(selection, &picker_navigation(SessionControl::Thinking)).is_some();
        let can_yolo = can_mode && self.chat.current_yolo().is_some();
        (can_mode, can_model, can_think, can_yolo)
    }

    pub(crate) fn session_control(&mut self, request: &SessionControlRequest, content: &Entity<MainView>,
        window: &mut Window, cx: &mut App,
    ) {
        if !window.is_visible() || !window.is_window_active() { return; }
        self.handle_session_control(request, content, window, cx);
    }

    fn handle_session_control(&mut self, request: &SessionControlRequest, content: &Entity<MainView>,
        window: &mut Window, cx: &mut App,
    ) {
        let Some(selection) = self.status_selection(&request.route).filter(|selection| {
            selection.revision == request.revision
                && content.read(cx).active_backend_media_route(cx) == Some(selection.route.as_str())
        }).cloned() else { return; };
        let navigation = match request.control {
            SessionControl::Project => return, // The window owns the project chooser.
            SessionControl::Model | SessionControl::Thinking => picker_navigation(request.control),
            SessionControl::Yolo | SessionControl::Subagents => {
                let subagents = request.control == SessionControl::Subagents;
                let Some(mode) = request.mode.filter(|mode| self.chat.current_mode() == Some(*mode)) else { return; };
                let target = if subagents {
                    if !self.chat.can_toggle_subagents() { return; }
                    switch_target(request.subagents, self.chat.status_subagents())
                } else { switch_target(request.yolo, self.chat.current_yolo()) };
                let Some(enabled) = target else { return; };
                if !self.can_change_mode(&selection) || selection.target.session_path.is_none()
                    || content.update(cx, |view, cx| view.navigation_blocked(window, cx, true)) { return; }
                self.retire_other_command_display();
                self.retire_inline_references(cx);
                self.status_switch_target(subagents, selection, mode, enabled, content, window, cx);
                return;
            }
            SessionControl::Build | SessionControl::Plan => {
                let target = if request.control == SessionControl::Plan { ConversationMode::Plan } else { ConversationMode::Build };
                let current = self.chat.current_mode();
                if !self.can_change_mode(&selection) || !mode_change(request.mode, current, target) { return; }
                let live = if selection.target.session_path.is_some() {
                    let Some(current) = current else { return; };
                    Some(current)
                } else { None };
                if content.update(cx, |view, cx| view.navigation_blocked(window, cx, true)) { return; }

                self.retire_other_command_display();
                self.retire_inline_references(cx);
                if let Some(current) = live {
                    self.status_mode_target(selection, current, target, content, window, cx);
                } else {
                    self.command_notice = self.chat.choose_draft_mode(&selection, target).err()
                        .map(|_| "新会话模式暂不可选择。".into());
                    self.dirty = true;
                }
                return;
            }
        };
        let Some(admission) = self.status_picker_admission(&selection, &navigation) else { return; };
        if content.update(cx, |view, cx| view.navigation_blocked(window, cx, true)) { return; }
        if let PickerAdmission::Reuse = admission {
            if self.models.reuse_picker(&selection, &navigation) {
                content.update(cx, |view, cx| { view.show_model_picker_page(&selection.route, cx); });
                self.dirty = true;
            }
            return;
        }
        self.retire_other_command_display();
        self.retire_inline_references(cx);
        // Existing runtime metadata or the cold directory supplies the picker.
        self.command_notice = self.open_picker(navigation, &selection.route, content, cx).err().map(str::to_owned);
        self.dirty = true;
    }

}

#[cfg(test)]
#[path = "status_controls_tests.rs"]
mod tests;
