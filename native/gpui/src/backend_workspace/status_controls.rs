//! Status-bar actions carry a selection receipt, never editor input.
use super::{App, Entity, MainView, Selection, Window, Workspace};
use crate::{backend_commands::CommandNavigation, chat_view::{SessionControl, SessionControlRequest}};
use pion_native_dev::conversation_state::ConversationMode;

fn mode_change(shown: Option<ConversationMode>, current: Option<ConversationMode>, target: ConversationMode) -> bool {
    shown == current && current != Some(target)
}

impl Workspace {
    fn status_selection(&self, content: &Entity<MainView>, cx: &App) -> Option<&Selection> {
        self.model_read_selection(cx).filter(|selection| {
            selection.revision == self.chat.selection_revision()
                && content.read(cx).active_backend_media_route(cx) == Some(selection.route.as_str())
                && !self.slash_modes.busy() && !self.workbench_preclose_pending()
                && !self.rewind_holds_selection() && self.removed.is_none()
        })
    }

    pub(crate) fn session_control(&mut self, request: &SessionControlRequest, content: &Entity<MainView>,
        window: &mut Window, cx: &mut App,
    ) {
        if !window.is_visible() || !window.is_window_active() { return; }
        let Some(selection) = self.status_selection(content, cx).filter(|selection| {
            selection.route == request.route && selection.revision == request.revision
        }).cloned() else { return; };
        let navigation = match request.control {
            SessionControl::Model => CommandNavigation::Model { provider_id: None },
            SessionControl::Thinking if self.can_choose_thinking(&selection) => CommandNavigation::Thinking { level: None },
            SessionControl::Thinking => return,
            SessionControl::Build | SessionControl::Plan => {
                let target = if request.control == SessionControl::Plan { ConversationMode::Plan } else { ConversationMode::Build };
                let current = self.chat.current_mode();
                if !self.chat.status_can_mode() || !mode_change(request.mode, current, target) { return; }
                let live = if selection.target.session_path.is_some() {
                    let Some(current) = current.filter(|_| self.slash_idle_saved_session(&selection, cx)) else { return; };
                    Some(current)
                } else { None };
                if content.update(cx, |view, cx| view.navigation_blocked(window, cx, true)) { return; }

                self.retire_command_display();
                self.retire_inline_references(cx);
                if let Some(current) = live {
                    self.status_mode_target(selection, current, target, content, window, cx);
                } else {
                    self.command_notice = self.chat.choose_draft_mode(&selection, target).err()
                        .map(|_| "新会话模式暂不可选择，草稿已保留。".into());
                    self.dirty = true;
                }
                return;
            }
        };
        if content.update(cx, |view, cx| view.navigation_blocked(window, cx, true)) { return; }
        self.retire_command_display();
        self.retire_inline_references(cx);
        // The shared picker admits this explicit start/resume intent without
        // submitting editor input; cold reads alone keep their existing lifecycle.
        self.command_notice = self.open_picker(navigation, &selection.route, content, cx).err().map(str::to_owned);
        self.dirty = true;
    }

}

#[cfg(test)]
mod tests {
    use super::{mode_change, ConversationMode::{Build, Plan}};

    #[test]
    fn mode_change_requires_a_current_receipt_and_a_distinct_target() {
        assert!(mode_change(Some(Build), Some(Build), Plan));
        assert!(mode_change(Some(Plan), Some(Plan), Build));
        assert!(!mode_change(Some(Build), Some(Build), Build));
        assert!(!mode_change(Some(Plan), Some(Plan), Plan));
        assert!(!mode_change(Some(Build), Some(Plan), Build));
        assert!(!mode_change(None, Some(Plan), Build));
    }
}
