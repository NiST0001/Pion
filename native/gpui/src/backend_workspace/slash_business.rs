//! Command admission and one-shot navigation for the glass root.
use super::{App, DraftReceipt, Entity, MainView, OwnerEvent, Window, Workspace};
use crate::backend_chat::Selection;
use crate::backend_commands::{CommandAdmission, CommandOutcome, CommandPane, CommandSubmission};
use pion_native_dev::{conversation_state::desktop_command_name, read_only_owner::OwnerState};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::backend_workspace) struct CommandView(pub gpui::WindowId, pub gpui::EntityId);
impl CommandView {
    pub(super) fn capture(content: &Entity<MainView>, window: &Window) -> Self {
        Self(window.window_handle().window_id(), content.entity_id())
    }
}

pub(super) enum CommandOrigin {
    Composer,
    Settings(pion_native_dev::business_wire::BusinessScope),
}

pub(super) struct CommandIntent {
    pub(super) selection: Selection,
    pub(super) draft: DraftReceipt,
    pub(super) origin: CommandOrigin,
    pub(super) view: CommandView,
}

/// Display selection and actual root lifetime are independent. Taking one
/// completion leaves every other source's captured callback untouched.
fn take_command_root(intents: &mut std::collections::BTreeMap<u64, CommandIntent>,
    displayed: &mut Option<u64>, ticket: u64,
) -> Option<(CommandIntent, bool)> {
    let intent = intents.remove(&ticket)?;
    let current = *displayed == Some(ticket);
    if current { *displayed = None; }
    Some((intent, current))
}

impl Workspace {
    /// Synchronous, local navigation from the original Composer event. A
    /// recognized command remains consumed even when its source is stale.
    pub(crate) fn verification_slash(&mut self, route: &str, draft: &DraftReceipt, content: &Entity<MainView>,
        window: &mut Window, cx: &mut App,
    ) -> Option<bool> {
        if desktop_command_name(&draft.text) != Some("verify") { return None; }
        if !window.is_visible() || !window.is_window_active() || !self.admits_verification_slash(route, draft, content, window, cx) {
            return Some(false);
        }
        let space = |c: char| c == '\u{feff}' || (c != '\u{85}' && c.is_whitespace());
        let notice = if draft.text.trim_matches(space).contains(space) {
            Some("此命令无需参数，草稿已保留。")
        } else if !draft.attachment_ids.is_empty() || !draft.reference_ids.is_empty() {
            Some("此命令无需附件或引用，草稿已保留。")
        } else { None };
        self.command_notice = notice.map(str::to_owned);
        self.dirty = true;
        Some(notice.is_none())
    }

    pub(super) fn slash_saved_source_current(&self, selection: &Selection) -> bool {
        self.active && self.chat.draft_selection_ready()
            && self.chat.selection() == Some(selection) && selection.target.session_path.is_some()
    }

    pub(super) fn submit_slash_business(&mut self, text: &str, selection: Selection, view: CommandView,
        draft: DraftReceipt, _cx: &App,
    ) -> CommandSubmission {
        self.dispatch_command(text, selection, view, draft, false)
    }

    pub(super) fn desktop_decision(&mut self, token: u64, accept: bool, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        if self.desktop_review.as_ref().is_none_or(|(id, ..)| *id != token) { return; }
        let Some((_, _, intent)) = self.desktop_review.take() else { return; };
        self.dirty = true;
        if !accept || !self.slash_intent_current(&intent, true, content, window, cx) { return; }
        match self.dispatch_command(&intent.draft.text, intent.selection, intent.view, intent.draft.clone(), true) {
            CommandSubmission::Pending(_) => self.command_reading_visibility = Some(self.media_dialog.read(cx).reading_generation()),
            CommandSubmission::Blocked(notice) => self.command_notice = Some(notice.into()),
            CommandSubmission::NotCommand => {}
        }
    }

    fn dispatch_command(&mut self, text: &str, selection: Selection, view: CommandView,
        draft: DraftReceipt, confirmed: bool,
    ) -> CommandSubmission {
        self.pending_command_pane = None;
        let saved_selection_current = self.slash_saved_source_current(&selection);
        // draft_selection_ready is the accepted conversation.select receipt;
        // BackendChat sent its own epoch as that request's viewEpoch.
        let submission = self.commands.submit(text, Some(CommandAdmission {
            selection: &selection, saved_selection_current, confirmed, trusted: self.chat.trusted(),
            view: (view.0, view.1), view_epoch: self.chat.epoch(),
        }));
        if let CommandSubmission::Pending(ticket) = submission {
            self.retire_model_display();
            self.command_notice = None;
            self.command_reading_visibility = None;
            self.command_draft = Some(ticket);
            self.command_intents.insert(ticket, CommandIntent { selection, draft, view, origin: CommandOrigin::Composer });
            self.sync_selection_hold();
        }
        submission
    }

    fn slash_intent_current(&self, intent: &CommandIntent, composer_input_allowed: bool,
        content: &Entity<MainView>, window: &mut Window, cx: &mut App,
    ) -> bool {
        if !self.active || !window.is_visible() || !window.is_window_active()
            || intent.view != CommandView::capture(content, window)
            || self.owner.borrow().state() != OwnerState::Ready || !self.chat.draft_selection_ready()
            || self.chat.selection() != Some(&intent.selection)
        { return false; }
        if let CommandOrigin::Settings(source) = &intent.origin {
            return self.settings_command_source_current(source, cx);
        }
        composer_input_allowed && self.media_context(content, window, cx)
            .is_some_and(|ctx| ctx.draft == intent.draft && ctx.selection == intent.selection)
    }

    pub(super) fn recheck_slash_intent(&mut self, composer_input_allowed: bool,
        content: &Entity<MainView>, window: &mut Window, cx: &mut App,
    ) -> bool {
        let retired: Vec<_> = self.command_intents.iter().filter_map(|(ticket, intent)|
            (!self.slash_intent_current(intent, composer_input_allowed, content, window, cx)).then_some(*ticket)
        ).collect();
        let mut changed = false;
        if self.desktop_review.as_ref().is_some_and(|(_, _, intent)|
            !self.slash_intent_current(intent, composer_input_allowed, content, window, cx)) {
            self.desktop_review = None;
            changed = true;
        }
        for ticket in retired {
            self.commands.retire_display_for(ticket);
            if self.command_draft == Some(ticket) {
                self.command_draft = None;
                self.command_reading_visibility = None;
                self.command_notice = None;
                changed = true;
            }
        }
        if self.pending_command_pane.as_ref().is_some_and(|(intent, _)|
            !self.slash_intent_current(intent, composer_input_allowed, content, window, cx)) {
            self.pending_command_pane = None;
            changed = true;
        }
        changed
    }

    pub(super) fn slash_owner_event(&mut self, event: &OwnerEvent, composer_input_allowed: bool,
        content: &Entity<MainView>, window: &mut Window, cx: &mut App,
    ) -> Vec<(CommandIntent, bool, CommandOutcome)> {
        self.recheck_slash_intent(composer_input_allowed, content, window, cx);
        let tickets: Vec<_> = self.command_intents.keys().copied().collect();
        let mut outcomes = Vec::new();
        for ticket in tickets {
            let intent = &self.command_intents[&ticket];
            let current = self.slash_intent_current(intent, composer_input_allowed, content, window, cx)
                .then_some(&intent.selection);
            let saved_selection_current = current.is_some_and(|selection| self.slash_saved_source_current(selection));
            let outcome = self.commands.owner_event_for(ticket, event, current, saved_selection_current, cx);
            if !self.commands.ticket_pending(ticket) {
                let (intent, displayed) = take_command_root(&mut self.command_intents, &mut self.command_draft, ticket)
                    .expect("captured command root");
                if let Some(outcome) = outcome {
                    outcomes.push((intent, displayed, outcome));
                } else if displayed {
                    self.command_reading_visibility = None;
                    self.command_notice = None;
                }
            }
        }
        self.sync_selection_hold();
        outcomes
    }

    /// Consume immediately after polling, before any competing root navigation.
    /// Auth's provider is a display/filter hint; approval/login/logout are separate clicks.
    pub(crate) fn take_command_pane(&mut self, composer_input_allowed: bool, content: &Entity<MainView>,
        window: &mut Window, cx: &mut App,
    ) -> Option<CommandPane> {
        let (intent, pane) = self.pending_command_pane.take()?;
        if !self.slash_intent_current(&intent, composer_input_allowed, content, window, cx) { return None; }
        content.update(cx, |view, cx| view.clear_backend_command(&intent.selection.route, &intent.draft, window, cx));
        Some(pane)
    }
}

#[cfg(test)]
#[path = "command_roots_tests.rs"]
mod tests;
