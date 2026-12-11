//! Explicit session settings actions share the original command owner while
//! the persistent Composer editor and its media stay parked untouched.
use super::{App, DraftReceipt, Entity, MainView, Window, Workspace};
use super::slash_business::{CommandOrigin, CommandView};
use crate::backend_chat::Selection;
use crate::backend_commands::CommandSubmission;
use pion_native_dev::{business_wire::BusinessScope, conversation_state::desktop_command_name};

fn source_matches(source: &BusinessScope, epoch: u64, selection: &Selection) -> bool {
    source.active && source.epoch == epoch && source.selection == selection.revision
        && source.target.as_ref() == Some(&selection.target)
}

fn settings_command_name(text: &str) -> bool {
    matches!(desktop_command_name(text), Some("name" | "compact" | "export"))
}

impl Workspace {
    pub(super) fn settings_command_source_current(&self, source: &BusinessScope, cx: &App) -> bool {
        self.workbench_scope_matches(Some(source), true)
            && self.workbench().is_some_and(|view| view.read(cx).scope() == source)
            && self.chat.selection().is_some_and(|selection| source_matches(source, self.chat.epoch(), selection))
    }

    /// `name` is the complete command emitted by Preferences (`/name …`,
    /// `/compact`, `/export`). It is never installed in the real editor.
    /// Returns true only after the existing command owner accepts the request.
    pub(crate) fn settings_command(&mut self, source: &BusinessScope, name: &str,
        content: &Entity<MainView>, window: &mut Window, cx: &mut App,
    ) -> bool {
        if !settings_command_name(name) || !window.is_visible() || !window.is_window_active()
            || !self.settings_command_source_current(source, cx)
        { return false; }
        let Some(selection) = self.chat.selection().cloned() else { return false; };
        // This receipt belongs only to the command intent, never to BackendDrafts
        // or MainView. Settings-origin settlement has no editor cleanup path.
        let draft = DraftReceipt { revision: 0, text: name.to_owned(), attachment_ids: vec![], reference_ids: vec![] };
        let submission = self.submit_slash_business(name, selection, CommandView::capture(content, window), draft, cx);
        self.dirty = true;
        match submission {
            CommandSubmission::Pending(ticket) => {
                if let Some(intent) = self.command_intents.get_mut(&ticket) {
                    intent.origin = CommandOrigin::Settings(source.clone());
                }
                true
            }
            CommandSubmission::Blocked(notice) => {
                self.command_notice = Some(notice.into());
                false
            }
            CommandSubmission::NotCommand => false,
        }
    }
}

#[cfg(test)]
#[path = "settings_commands_tests.rs"]
mod tests;
