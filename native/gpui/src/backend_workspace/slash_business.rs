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

pub(super) struct CommandIntent {
    pub(super) selection: Selection,
    pub(super) draft: DraftReceipt,
    view: CommandView,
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
        } else if self.commands.pending() || self.models.pending() || self.chat.mutation_pending()
            || self.media.is_busy() || self.reference_preparing() || self.removed.is_some()
        {
            Some("正在等待已有操作收口，命令草稿已保留。")
        } else { None };
        self.command_notice = notice.map(str::to_owned);
        self.dirty = true;
        Some(notice.is_none())
    }

    pub(super) fn slash_idle_saved_session(&self, selection: &Selection, cx: &App) -> bool {
        self.chat.selection() == Some(selection) && selection.target.session_path.is_some()
            && self.chat.can_send() && !self.chat.send_unknown() && !self.chat.mutation_pending()
            && !self.panel.read(cx).resolution_pending()
            && self.chat.queue_lines().is_some_and(|items| items.is_empty())
    }

    pub(super) fn submit_slash_business(&mut self, text: &str, selection: Selection, view: CommandView,
        draft: DraftReceipt, cx: &App,
    ) -> CommandSubmission {
        self.pending_command_pane = None;
        let idle_saved_session = self.slash_idle_saved_session(&selection, cx);
        // draft_selection_ready is the accepted conversation.select receipt;
        // BackendChat sent its own epoch as that request's viewEpoch.
        let submission = self.commands.submit(text, Some(CommandAdmission {
            selection: &selection, idle_saved_session, trusted: self.chat.trusted(),
            view: (view.0, view.1), view_epoch: self.chat.epoch(),
        }));
        if matches!(submission, CommandSubmission::Pending(_)) {
            self.retire_model_display();
            self.command_notice = Some("正在执行斜杠命令…".into());
            self.command_draft = Some(CommandIntent { selection, draft, view });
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
        composer_input_allowed && self.media_context(content, window, cx)
            .is_some_and(|ctx| ctx.draft == intent.draft && ctx.selection == intent.selection)
    }

    pub(super) fn recheck_slash_intent(&mut self, composer_input_allowed: bool,
        content: &Entity<MainView>, window: &mut Window, cx: &mut App,
    ) -> bool {
        let intent = self.command_draft.as_ref().or_else(|| self.pending_command_pane.as_ref().map(|(intent, _)| intent));
        if let Some(intent) = intent
            && !self.slash_intent_current(intent, composer_input_allowed, content, window, cx)
        {
            self.retire_command_display();
            return true;
        }
        false
    }

    pub(super) fn slash_owner_event(&mut self, event: &OwnerEvent, composer_input_allowed: bool,
        content: &Entity<MainView>, window: &mut Window, cx: &mut App,
    ) -> Option<CommandOutcome> {
        if !self.commands.pending() { return None; }
        self.recheck_slash_intent(composer_input_allowed, content, window, cx);
        let current = self.command_draft.as_ref().map(|intent| &intent.selection);
        let idle = current.is_some_and(|selection| self.slash_idle_saved_session(selection, cx));
        let outcome = self.commands.owner_event(event, current, idle, cx);
        if !self.commands.pending() {
            self.sync_selection_hold();
            if outcome.is_none() && self.command_draft.take().is_some() { self.command_notice = None; }
        }
        outcome
    }

    /// Consume immediately after polling, before any competing root navigation.
    /// Auth's provider is a display/filter hint; approval/login/logout are separate clicks.
    pub(crate) fn take_command_pane(&mut self, composer_input_allowed: bool, content: &Entity<MainView>,
        window: &mut Window, cx: &mut App,
    ) -> Option<CommandPane> {
        let (intent, pane) = self.pending_command_pane.take()?;
        self.slash_intent_current(&intent, composer_input_allowed, content, window, cx).then_some(pane)
    }
}
