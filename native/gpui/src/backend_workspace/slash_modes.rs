//! Shared live mode intents for Composer commands and session controls.
//! Retiring UI authority never drops a wire flight.
use super::{App, DraftReceipt, Entity, MainView, OwnerEvent, Selection, Window, Workspace, WorkspaceAction};
use crate::backend_workspace::slash_business::CommandView;
use gpui::FocusHandle;
use pion_native_dev::{
    business_wire::{BusinessPanelState, BusinessRequest, BusinessScope},
    conversation_state::ConversationMode,
    p4_capabilities::{ModeSnapshot, confirms_mode},
};
use serde_json::json;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind { Plan, Yolo }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Command { kind: Kind, enabled: Option<bool> }
impl Command {
    fn parse(verb: &str, arg: &str) -> Option<Self> {
        let kind = match verb { "plan" => Kind::Plan, "yolo" => Kind::Yolo, _ => return None };
        let enabled = match (kind, arg.to_ascii_lowercase().as_str()) {
            (_, "") => None,
            (_, "start" | "on") => Some(true),
            (_, "exit" | "off") => Some(false),
            _ => return None,
        };
        Some(Self { kind, enabled })
    }
    fn operation(self) -> &'static str { match self.kind { Kind::Plan => "plan.set", Kind::Yolo => "yolo.set" } }
    fn current(self, snapshot: &ModeSnapshot) -> Option<bool> {
        Some(match self.kind { Kind::Plan => snapshot.conversation_mode()? == ConversationMode::Plan, Kind::Yolo => snapshot.yolo })
    }
    fn protected(self, enabled: bool) -> bool { matches!((self.kind, enabled), (Kind::Plan, false) | (Kind::Yolo, true)) }
}

enum Origin {
    Draft { receipt: DraftReceipt, focus: Option<FocusHandle> },
    Status { mode: ConversationMode },
}
struct Intent {
    command: Command,
    selection: Selection,
    origin: Origin,
    view: CommandView,
    scope: BusinessScope,
    backend: (String, u64),
}
enum Phase {
    Read(Option<ModeSnapshot>), // Some: revalidate the exact state shown at confirmation.
    ReadReady { confirmed: Option<ModeSnapshot>, snapshot: ModeSnapshot, ticket: u64 },
    Confirm(u64, ModeSnapshot),
    Set(BusinessRequest),
    SetReady(ModeSnapshot),
}
impl Phase {
    fn setter_admitted(&self) -> bool { matches!(self, Self::Set(_) | Self::SetReady(_)) }
}

fn mode_backend_current(captured: (&str, u64), current: Option<(&str, u64)>, setter_admitted: bool) -> bool {
    current.is_some_and(|(backend, revision)| backend == captured.0
        && (revision == captured.1 || (setter_admitted && revision > captured.1)))
}

struct Operation { intent: Intent, phase: Phase }
pub(super) struct SlashModes {
    state: BusinessPanelState,
    operation: Option<Operation>,
    flight: Option<u64>,
}
impl SlashModes {
    pub(super) fn new(tickets: std::rc::Rc<std::cell::Cell<u64>>) -> Self {
        Self { state: BusinessPanelState::new("capabilities", tickets), operation: None, flight: None }
    }
    pub(super) fn busy(&self) -> bool { self.state.busy() }
    pub(super) fn retire(&mut self) -> bool {
        let had_intent = self.operation.take().is_some();
        let scope = self.state.scope().clone();
        self.state.set_scope(BusinessScope { active: false, ..scope });
        had_intent
    }
    pub(super) fn actions(&self, actions: &mut Vec<(WorkspaceAction, String)>) {
        let Some(Operation { intent, phase: Phase::Confirm(token, _) }) = &self.operation else { return; };
        let label = match intent.command.kind {
            Kind::Plan => "确认退出计划模式",
            Kind::Yolo => "确认开启 YOLO（跳过常规工具确认）",
        };
        actions.push((WorkspaceAction::ConfirmSlashMode(*token), label.into()));
        actions.push((WorkspaceAction::CancelSlashMode(*token), "取消模式切换".into()));
    }
}

impl Workspace {
    fn slash_mode_ready(&self, selection: &Selection, origin: &Origin, cx: &App) -> bool {
        self.slash_idle_saved_session(selection, cx) && !self.commands.pending() && !self.models.pending()
            && !self.drafts.transaction_pending() && !self.media_active(cx) && !self.reference_preparing()
            && !self.workbench_preclose_pending() && !self.rewind_holds_selection()
            && match origin {
                Origin::Draft { .. } => true,
                Origin::Status { mode } => self.chat.status_can_mode() && self.chat.current_mode() == Some(*mode),
            }
    }

    pub(super) fn mode_command(&mut self, verb: &str, argument: &str, selection: Selection, draft: &DraftReceipt,
        content: &Entity<MainView>, window: &mut Window, cx: &mut App,
    ) {
        let notice = if draft.text.contains(['\r', '\n', '\u{2028}', '\u{2029}'])
            || !draft.attachment_ids.is_empty() || !draft.reference_ids.is_empty() {
            "模式命令仅接受单行文字，无附件或引用；草稿已保留。"
        } else if let Some(command) = Command::parse(verb, argument) {
            if selection.target.session_path.is_none() && command.kind == Kind::Plan {
                let enabled = command.enabled.unwrap_or(self.chat.current_mode() != Some(ConversationMode::Plan));
                let mode = if enabled { ConversationMode::Plan } else { ConversationMode::Build };
                if self.chat.choose_draft_mode(&selection, mode).is_ok() {
                    content.update(cx, |view, cx| view.clear_backend_command(&selection.route, draft, window, cx));
                    if enabled { "新会话已选计划模式。" } else { "新会话已选构建模式。" }
                } else { "新会话模式暂不可选择，草稿已保留。" }
            } else {
                let origin = Origin::Draft { receipt: draft.clone(), focus: window.focused(cx) };
                self.start_live_mode(command, selection, origin, content, window, cx);
                return;
            }
        } else if verb == "plan" { "用法：/plan [start|on|exit|off]" } else { "用法：/yolo [on|start|off|exit]" };
        self.command_notice = Some(notice.into());
    }

    pub(super) fn status_mode_target(&mut self, selection: Selection, current: ConversationMode,
        target: ConversationMode, content: &Entity<MainView>, window: &mut Window, cx: &mut App,
    ) {
        if current == target || self.chat.current_mode() != Some(current) { return; }
        let command = Command { kind: Kind::Plan, enabled: Some(target == ConversationMode::Plan) };
        self.start_live_mode(command, selection, Origin::Status { mode: current }, content, window, cx);
    }

    fn start_live_mode(&mut self, command: Command, selection: Selection, origin: Origin,
        content: &Entity<MainView>, window: &mut Window, cx: &mut App,
    ) {
        if !self.slash_modes.busy() && self.slash_mode_ready(&selection, &origin, cx)
            && let Some((backend, revision)) = self.chat.slash_mode_backend()
        {
            let intent = Intent { command, selection, origin, view: CommandView::capture(content, window),
                scope: self.workbench_scope(true), backend: (backend.to_owned(), revision) };
            if self.mode_source_current(&intent, false, content, window, cx) {
                self.mode_read(intent, None);
                return;
            }
        }
        self.command_notice = Some("需要已核验的空闲活动会话；请等待准备完成，或从侧栏重新点选会话，草稿已保留。".into());
        self.dirty = true;
    }

    fn mode_read(&mut self, intent: Intent, confirmed: Option<ModeSnapshot>) {
        self.slash_modes.state.set_scope(intent.scope.clone());
        let sent = self.mode_request("mode.get", json!({})).is_some();
        if sent { self.slash_modes.operation = Some(Operation { intent, phase: Phase::Read(confirmed) }); }
        self.command_notice = Some(if sent { "正在核对当前会话模式…" } else { "模式读取未提交，草稿已保留。" }.into());
        self.dirty = true;
    }

    fn mode_request(&mut self, operation: &str, args: serde_json::Value) -> Option<BusinessRequest> {
        let state = &mut self.slash_modes.state;
        let request = state.request(operation, args)?;
        if self.owner.borrow_mut().request(request.method, request.params.clone(), request.ticket).is_err() {
            state.rejected(request.ticket);
            return None;
        }
        self.slash_modes.flight = Some(request.ticket);
        self.chat.workbench_request_admitted(&request);
        self.sync_selection_hold();
        Some(request)
    }

    fn mode_source_current(&self, intent: &Intent, setter_admitted: bool,
        content: &Entity<MainView>, window: &mut Window, cx: &mut App,
    ) -> bool {
        // Before dispatch any live revision change invalidates the idle proof.
        // After dispatch the setter can append its own mode metadata. The
        // matching wire receipt, owner, selection and backend still must agree.
        let backend = (intent.backend.0.as_str(), intent.backend.1);
        if !self.active || !window.is_visible() || !window.is_window_active()
            || CommandView::capture(content, window) != intent.view
            || !intent.scope.active || !self.workbench_scope_matches(Some(&intent.scope), true)
            || self.chat.selection() != Some(&intent.selection) || self.chat.selection_revision() != intent.selection.revision
            || !mode_backend_current(backend, self.chat.slash_mode_backend(), setter_admitted)
            || self.media_active(cx) || self.reference_preparing() || self.rewind_holds_selection()
            || content.read(cx).active_backend_media_route(cx) != Some(intent.selection.route.as_str())
            || content.update(cx, |view, cx| view.navigation_blocked(window, cx, false))
        { return false; }
        match &intent.origin {
            Origin::Draft { receipt, .. } => self.media_context(content, window, cx)
                .is_some_and(|source| source.selection == intent.selection && source.draft == *receipt),
            // A status action has no draft or editor-focus receipt to consume.
            Origin::Status { .. } => true,
        }
    }

    pub(crate) fn retire_slash_mode_display(&mut self) {
        if self.slash_modes.retire() { self.command_notice = None; self.dirty = true; }
    }

    pub(crate) fn recheck_slash_mode(&mut self, allowed: bool, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        let Some(op) = &self.slash_modes.operation else { return; };
        let focus_current = match &op.intent.origin {
            Origin::Draft { focus, .. } => focus.as_ref().map_or_else(|| window.focused(cx).is_none(), |focus| focus.is_focused(window)),
            // The initiating status button may disable itself during the read.
            Origin::Status { .. } => true,
        };
        let ready_to_set = || self.slash_mode_ready(&op.intent.selection, &op.intent.origin, cx);
        let phase_current = match &op.phase {
            Phase::Read(_) | Phase::ReadReady { .. } => focus_current && ready_to_set(),
            Phase::Confirm(..) => ready_to_set(),
            // Our setter itself invalidates the cached idle/mode admission.
            Phase::Set(_) | Phase::SetReady(_) => focus_current && !self.chat.busy() && !self.chat.mutation_pending(),
        };
        let current = allowed && phase_current
            && self.mode_source_current(&op.intent, op.phase.setter_admitted(), content, window, cx);
        if !current { self.retire_slash_mode_display(); }
    }

    pub(super) fn slash_mode_action(&mut self, action: WorkspaceAction, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        let (confirm, token) = match action {
            WorkspaceAction::ConfirmSlashMode(token) => (true, token),
            WorkspaceAction::CancelSlashMode(token) => (false, token),
            _ => return,
        };
        self.recheck_slash_mode(true, content, window, cx);
        if !matches!(&self.slash_modes.operation, Some(Operation { phase: Phase::Confirm(t, _), .. }) if *t == token) { return; }
        let Some(Operation { mut intent, phase: Phase::Confirm(_, snapshot) }) = self.slash_modes.operation.take() else { return; };
        if confirm {
            if let Origin::Draft { focus, .. } = &mut intent.origin {
                // The one-shot button will unmount. Only the draft command
                // hands focus back to its original editor for the reread.
                if !content.update(cx, |view, cx| view.focus_slash_mode_editor(&intent.selection.route, window, cx)) {
                    self.command_notice = Some("输入焦点已变化，草稿已保留。".into());
                    self.dirty = true;
                    return;
                }
                *focus = window.focused(cx);
            }
            self.mode_read(intent, Some(snapshot));
        } else {
            self.command_notice = Some("已取消模式切换，草稿已保留。".into());
            self.dirty = true;
        }
    }

    pub(super) fn slash_mode_event(&mut self, event: &OwnerEvent, allowed: bool, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        self.recheck_slash_mode(allowed, content, window, cx);
        let (reply, ticket) = match event {
            OwnerEvent::Response(response) => {
                let Some(reply) = self.slash_modes.state.receive(response) else { return; };
                self.sync_selection_hold();
                (reply, response.ticket)
            }
            OwnerEvent::Rejected { ticket } if self.slash_modes.flight == Some(*ticket) => {
                self.slash_modes.state.rejected(*ticket);
                self.slash_modes.flight = None;
                self.sync_selection_hold();
                if self.slash_modes.operation.take().is_some() { self.command_notice = Some("模式请求未提交，草稿已保留。".into()); }
                return;
            }
            OwnerEvent::Closed { epoch } => {
                self.slash_modes.state.owner_closed(*epoch);
                if !self.slash_modes.busy() { self.slash_modes.flight = None; }
                self.retire_slash_mode_display();
                self.sync_selection_hold();
                return;
            }
            _ => return,
        };
        self.slash_modes.flight = None;
        let Some(Operation { intent, phase }) = self.slash_modes.operation.take() else { return; };
        if !reply.current { return; }
        let snapshot = (!reply.error).then(|| ModeSnapshot::parse(&reply.payload)).flatten()
            .filter(|mode| mode.active && mode.backend_id == intent.backend.0 && mode.conversation_mode().is_some());
        let Some(snapshot) = snapshot else {
            self.command_notice = Some("模式结果未获核验；草稿已保留，请核对运行状态。".into());
            return;
        };
        match phase {
            Phase::Read(confirmed) => {
                self.slash_modes.operation = Some(Operation { intent, phase: Phase::ReadReady { confirmed, snapshot, ticket } });
            }
            Phase::Set(request) if confirms_mode(&reply.operation, &request.params["args"], &snapshot) => {
                self.slash_modes.operation = Some(Operation { intent, phase: Phase::SetReady(snapshot) });
            }
            _ => self.command_notice = Some("模式变更未获核验，草稿已保留。".into()),
        }
    }

    pub(super) fn advance_slash_mode(&mut self, allowed: bool, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        self.recheck_slash_mode(allowed, content, window, cx);
        // Adopt only after processing the owner's entire event batch. A later
        // lifecycle event may retire the source even when the receipt was valid.
        if !matches!(&self.slash_modes.operation, Some(Operation { phase: Phase::ReadReady { .. } | Phase::SetReady(_), .. })) { return; }
        let Some(Operation { intent, phase }) = self.slash_modes.operation.take() else { return; };
        let (confirmed, snapshot, ticket) = match phase {
            Phase::ReadReady { confirmed, snapshot, ticket } => (confirmed, snapshot, ticket),
            Phase::SetReady(snapshot) => {
                self.finish_slash_mode(intent, snapshot, content, window, cx);
                return;
            }
            _ => return,
        };
        let command = intent.command;
        if confirmed.as_ref().is_some_and(|before| *before != snapshot)
            || snapshot.conversation_mode() != self.chat.current_mode() {
            // This consumed, receipt-bound command is one causal refresh hint.
            // A failed State read remains a notice until another explicit intent.
            self.chat.refresh_state_now();
            self.command_notice = Some("当前模式已变化；已请求更新运行状态，草稿已保留。确认状态后可重新执行命令。".into());
            return;
        }
        let Some(current) = command.current(&snapshot) else { return; };
        let enabled = command.enabled.unwrap_or(!current);
        if enabled == current { self.finish_slash_mode(intent, snapshot, content, window, cx); return; }
        if command.protected(enabled) && confirmed.is_none() {
            self.command_notice = Some(match command.kind {
                Kind::Plan if snapshot.yolo => "退出计划模式将恢复可用构建工具；当前 YOLO 已开启。请在操作区确认。",
                Kind::Plan => "退出计划模式将恢复可用构建工具；请在操作区确认。",
                Kind::Yolo => "YOLO 将跳过常规工具确认；deny 与其他安全门继续生效。请在操作区确认。",
            }.into());
            // Open only on entry to the receipt-bound confirmation, so the user can fold it.
            content.update(cx, |view, cx| { view.open_command_drawer(&intent.selection.route, cx); });
            self.slash_modes.operation = Some(Operation { intent, phase: Phase::Confirm(ticket, snapshot) });
            self.dirty = true;
            return;
        }
        let mut args = json!({"expectedBackendId":snapshot.backend_id,"enabled":enabled});
        if command.kind == Kind::Yolo && enabled { args["confirmed"] = json!(true); }
        if let Some(request) = self.mode_request(command.operation(), args) {
            self.slash_modes.operation = Some(Operation { intent, phase: Phase::Set(request) });
            self.command_notice = Some("正在应用模式…".into());
        } else { self.command_notice = Some("模式变更未提交，草稿已保留。".into()); }
    }

    fn finish_slash_mode(&mut self, intent: Intent, snapshot: ModeSnapshot, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        let cleared = match intent.origin {
            Origin::Draft { receipt, .. } => content.update(cx, |view, cx| view.clear_backend_command(&intent.selection.route, &receipt, window, cx)),
            Origin::Status { .. } => false,
        };
        let mode = if snapshot.conversation_mode() == Some(ConversationMode::Plan) { "计划模式" } else { "构建模式" };
        let yolo = if snapshot.yolo { "开启" } else { "关闭" };
        let draft = if cleared { "" } else { " · 草稿已保留" };
        self.command_notice = Some(format!("模式回执：{mode} · YOLO {yolo}{draft}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setter_receipt_tolerates_forward_revision_only_on_its_backend() {
        let captured = ("live", 7);
        assert!(mode_backend_current(captured, Some(captured), false));
        assert!(!mode_backend_current(captured, Some(("live", 8)), false));
        assert!(mode_backend_current(captured, Some(("live", 8)), true));
        assert!(!mode_backend_current(captured, Some(("live", 6)), true));
        assert!(!mode_backend_current(captured, Some(("replacement", 8)), true));
        assert!(!mode_backend_current(captured, None, true));
    }

    #[test]
    fn mode_aliases_and_protection() {
        for verb in ["plan", "yolo"] {
            assert_eq!(Command::parse(verb, "").unwrap().enabled, None);
            for arg in ["ON", "start"] { assert_eq!(Command::parse(verb, arg).unwrap().enabled, Some(true)); }
            for arg in ["off", "EXIT"] { assert_eq!(Command::parse(verb, arg).unwrap().enabled, Some(false)); }
            for arg in ["start\n", "on off", "confirm"] { assert!(Command::parse(verb, arg).is_none()); }
        }
        assert!(Command::parse("plan", "").unwrap().protected(false));
        assert!(Command::parse("yolo", "").unwrap().protected(true));
        assert!(!Command::parse("plan", "").unwrap().protected(true));
        assert!(!Command::parse("yolo", "").unwrap().protected(false));
    }
}
