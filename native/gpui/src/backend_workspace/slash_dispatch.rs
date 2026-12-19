//! Route Composer commands and apply their results to the originating surface.
use super::{
    App, CommandIntent, CommandNavigation, CommandView, DraftReceipt, Entity, MainView, SidebarView,
    Window, Workspace, WorkspaceAction, command_reading, desktop_command_name, slash_business,
};
use crate::backend_commands::{CommandOutcome, CommandSubmission};
use pion_native_dev::conversation_state::{retired_slash_command, RETIRED_SLASH_NOTICE};

impl Workspace {
    pub(crate) fn retire_command_display(&mut self) {
        self.retire_model_display();
        self.retire_other_command_display();
    }

    pub(super) fn retire_other_command_display(&mut self) {
        self.desktop_review = None;
        self.retire_resume_drawer();
        self.retire_slash_mode_display();
        if let Some(ticket) = self.command_draft.take() {
            self.commands.retire_display_for(ticket);
        }
        self.command_reading_visibility = None;
        self.pending_command_pane = None;
        self.command_draft = None;
        self.command_notice = None;
    }

    pub(super) fn command(&mut self, route: &str, draft: &DraftReceipt, content: &Entity<MainView>, sidebar: &Entity<SidebarView>,
        window: &mut Window, cx: &mut App,
    ) {
        if !window.is_visible() || !window.is_window_active() { return; }
        let Some(context) = self.media_context(content, window, cx)
            .filter(|c| c.selection.route == route && &c.draft == draft) else { return; };
        if retired_slash_command(&draft.text) {
            self.command_notice = Some(RETIRED_SLASH_NOTICE.into());
            return;
        }
        let Some(verb) = desktop_command_name(&draft.text) else { return; };
        let space = |c: char| c == '\u{feff}' || (c != '\u{85}' && c.is_whitespace());
        let body = draft.text.trim_start_matches(space).strip_prefix('/').unwrap_or_default();
        let argument = body.trim_end_matches(space).find(space).map_or("", |i| body[i..].trim_matches(space));
        self.retire_resume_drawer();
        self.desktop_review = None;
        if verb == "resume" {
            self.command_notice = if !argument.is_empty() || !draft.attachment_ids.is_empty() || !draft.reference_ids.is_empty() {
                Some("用法：/resume（无需参数或附件）。草稿已保留。".into())
            } else {
                self.open_resume(context, content, window, cx).err().map(str::to_owned)
            };
            return;
        }
        self.pending_command_pane = None;
        self.retire_slash_mode_display();
        self.retire_inline_references(cx);
        let local = match verb {
            "queue" if argument.is_empty() && draft.attachment_ids.is_empty() && draft.reference_ids.is_empty() => {
                content.update(cx, |view, cx| view.toggle_queue(window, cx));
                Ok("")
            }
            "queue" => Err("用法：/queue（无需参数或附件）。草稿已保留。"),
            "keyword" => self.start_keyword(argument, draft),
            "new" if argument.is_empty() => {
                if sidebar.update(cx, |view, cx| view.create_project_draft(window, cx)) { Ok("") }
                else { Err("当前项目暂不可新建会话。") }
            }
            "plan" | "yolo" => {
                self.mode_command(verb, argument, context.selection, draft, content, window, cx);
                return;
            }
            "new" => Err("此命令无需参数，草稿已保留。"),
            _ => {
                if let Some((token, warning)) = self.commands.review(&draft.text) {
                    self.desktop_review = Some((token, warning, CommandIntent {
                        selection: context.selection, draft: draft.clone(), view: CommandView::capture(content, window),
                        origin: slash_business::CommandOrigin::Composer,
                    }));
                    content.update(cx, |view, cx| view.open_command_drawer(route, cx));
                    self.dirty = true;
                    return;
                }
                match self.submit_slash_business(&draft.text, context.selection,
                    CommandView::capture(content, window), draft.clone(), cx) {
                    CommandSubmission::Pending(_) if matches!(verb, "changelog" | "debug" | "session" | "hotkeys" | "tree" | "scoped-models") => {
                        self.command_reading_visibility = Some(self.media_dialog.read(cx).reading_generation());
                    }
                    CommandSubmission::Pending(_) => {}
                    CommandSubmission::Blocked(notice) => self.command_notice = Some(notice.into()),
                    CommandSubmission::NotCommand => {}, // Never falls through to chat.
                }
                return;
            }
        };
        match local {
            Ok(text) => {
                content.update(cx, |view, cx| view.clear_backend_command(route, draft, window, cx));
                self.command_notice = (!text.is_empty()).then(|| text.to_owned());
            }
            Err(text) => self.command_notice = Some(text.into()),
        }
    }

    pub(super) fn finish_command(&mut self, intent: CommandIntent, displayed: bool, outcome: CommandOutcome, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        if !displayed {
            if matches!(&intent.origin, slash_business::CommandOrigin::Composer)
                && matches!(&outcome, CommandOutcome::Name(_) | CommandOutcome::Renamed) {
                content.update(cx, |view, cx| view.clear_backend_command(&intent.selection.route, &intent.draft, window, cx));
            }
            if matches!(&outcome, CommandOutcome::Renamed) {
                let _ = self.chat.refresh_list();
                self.refresh_workbench(cx);
            }
            return;
        }
        let original = Some(intent);
        if original.as_ref().is_some_and(|intent| matches!(&intent.origin, slash_business::CommandOrigin::Settings(_))) {
            self.command_reading_visibility = None;
            if matches!(&outcome, CommandOutcome::Renamed) {
                let _ = self.chat.refresh_list();
                self.refresh_workbench(cx);
            }
            self.command_notice = command_reading::outcome_notice(&outcome);
            return;
        }
        let reading_current = self.command_reading_visibility.take() == Some(self.media_dialog.read(cx).reading_generation());
        let outcome = match outcome {
            outcome @ (CommandOutcome::Desktop(..) | CommandOutcome::Debug(_) | CommandOutcome::Hotkeys | CommandOutcome::Session(_)) => {
                self.command_notice = None;
                if let Some(intent) = original.filter(|_| reading_current) {
                    let (title, text) = match outcome {
                        CommandOutcome::Desktop(verb, text) => {
                            if verb == "import" {
                                self.refresh_project_catalog();
                                let _ = self.chat.refresh_list();
                            }
                            if verb == "tree" && intent.draft.text.split_whitespace().nth(1).is_some() {
                                let _ = self.page_history(WorkspaceAction::RetryHistory, content, cx);
                            }
                            (verb, text)
                        }
                        CommandOutcome::Debug(report) => ("Oneiron 诊断", self.command_diagnostics(&intent.selection, report.as_deref())),
                        CommandOutcome::Hotkeys => ("Oneiron 快捷键", command_reading::HOTKEYS.to_owned()),
                        CommandOutcome::Session(stats) => ("Pi 会话信息", command_reading::session_text(&intent.selection, &stats)),
                        _ => unreachable!(),
                    };
                    let opened = self.media_dialog.update(cx, |view, cx| view.open_reading(
                        intent.selection.clone(), title.into(), text, false, window, cx));
                    if opened {
                        content.update(cx, |view, cx| view.clear_backend_command(&intent.selection.route, &intent.draft, window, cx));
                    } else {
                        self.command_notice = Some("命令窗口暂不可用，草稿已保留。".into());
                    }
                }
                return;
            }
            CommandOutcome::Changelog(log) => {
                if let Some(intent) = original.filter(|_| reading_current)
                {
                    let opened = self.media_dialog.update(cx, |view, cx| view.open_changelog(
                        intent.selection.clone(), log.version, log.markdown, log.truncated, window, cx));
                    if opened {
                        content.update(cx, |view, cx| view.clear_backend_command(&intent.selection.route, &intent.draft, window, cx));
                    }
                    self.command_notice = (!opened).then(|| "更新日志窗口暂不可用，草稿已保留。".into());
                }
                return;
            }
            CommandOutcome::OpenPane(pane) => {
                self.pending_command_pane = original.map(|intent| (intent, pane));
                self.command_notice = None;
                return;
            }
            CommandOutcome::Navigate(navigation) => {
                let Some(intent) = original.filter(|intent| self.chat.selection() == Some(&intent.selection)) else { return; };
                let exact_parameter = matches!(&navigation,
                    CommandNavigation::Model { provider_id: Some(value) } | CommandNavigation::Thinking { level: Some(value) }
                        if !value.is_empty());
                let result = self.open_picker(navigation, &intent.selection.route, content, cx);
                if result.is_ok() {
                    if exact_parameter { self.model_command = Some(intent); }
                    else { content.update(cx, |view, cx| view.clear_backend_command(&intent.selection.route, &intent.draft, window, cx)); }
                }
                self.command_notice = (result.is_err() && self.model_scope.is_none())
                    .then(|| "无法打开选择器。".into());
                return;
            }
            other => other,
        };
        if matches!(&outcome, CommandOutcome::Name(_) | CommandOutcome::Renamed | CommandOutcome::Copied
            | CommandOutcome::Exported(_) | CommandOutcome::Compacted | CommandOutcome::NoReply)
            && let Some(CommandIntent { selection, draft, .. }) = original
        {
            content.update(cx, |view, cx| view.clear_backend_command(&selection.route, &draft, window, cx));
        }
        if matches!(&outcome, CommandOutcome::Renamed) { let _ = self.chat.refresh_list(); }
        self.command_notice = command_reading::outcome_notice(&outcome);
    }
}
