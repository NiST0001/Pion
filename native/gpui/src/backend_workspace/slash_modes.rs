//! Shared live mode intents for Composer commands and session controls.
//! Retiring UI authority never drops a wire flight.
use super::{App, DraftReceipt, Entity, MainView, OwnerEvent, Selection, Window, Workspace, WorkspaceAction};
use crate::backend_workspace::slash_business::CommandView;
use gpui::FocusHandle;
use pion_native_dev::{
    business_wire::{BusinessPanelState, BusinessRequest, BusinessScope},
    conversation_state::ConversationMode,
    p4_capabilities::{ModeSnapshot, confirms_mode, yolo_set_args},
};
use serde_json::json;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind { Plan, Yolo, Subagents }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Command { kind: Kind, enabled: Option<bool> }
impl Command {
    fn parse(verb: &str, arg: &str) -> Option<Self> {
        let kind = match verb { "plan" => Kind::Plan, "yolo" => Kind::Yolo, _ => return None };
        let enabled = match arg.to_ascii_lowercase().as_str() {
            "" => None,
            "start" | "on" => Some(true),
            "exit" | "off" => Some(false),
            _ => return None,
        };
        Some(Self { kind, enabled })
    }
    fn operation(self) -> &'static str { match self.kind { Kind::Plan => "plan.set", Kind::Yolo => "yolo.set", Kind::Subagents => "subagents.set" } }
    fn direct_switch_target(self) -> Option<bool> {
        if self.kind != Kind::Plan { self.enabled } else { None }
    }
    fn read_target(self, snapshot: &ModeSnapshot) -> (bool, bool) {
        let current = if self.kind == Kind::Yolo { snapshot.yolo }
            else { snapshot.conversation_mode() == Some(ConversationMode::Plan) };
        (current, self.enabled.unwrap_or(!current))
    }
    fn confirms_plan_exit(self, enabled: bool) -> bool { self.kind == Kind::Plan && !enabled }
    fn args(self, backend_id: &str, enabled: bool) -> serde_json::Value {
        match self.kind {
            Kind::Plan | Kind::Subagents => json!({"expectedBackendId":backend_id,"enabled":enabled}),
            Kind::Yolo => yolo_set_args(backend_id, enabled),
        }
    }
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
    ConfirmPlanExit(u64, ModeSnapshot),
    Set(BusinessRequest),
    SetReady,
}
impl Phase {
    fn setter_admitted(&self) -> bool { matches!(self, Self::Set(_) | Self::SetReady) }
    fn confirmation_token(&self) -> Option<u64> {
        match self { Self::ConfirmPlanExit(token, _) => Some(*token), _ => None }
    }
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
    last_failure: Option<(Selection, &'static str)>,
}
impl SlashModes {
    pub(super) fn new(tickets: std::rc::Rc<std::cell::Cell<u64>>) -> Self {
        Self { state: BusinessPanelState::new("capabilities", tickets), operation: None, flight: None, last_failure: None }
    }
    pub(super) fn failure(&self, selection: &Selection) -> Option<&'static str> {
        self.last_failure.as_ref().filter(|(source, _)| source == selection).map(|(_, reason)| *reason)
    }
    fn fail(&mut self, intent: Intent, reason: &'static str) {
        self.last_failure = Some((intent.selection, reason));
    }
    pub(super) fn busy(&self) -> bool { self.state.busy() }
    pub(super) fn retire(&mut self) -> bool {
        let had_intent = self.operation.take().is_some();
        let scope = self.state.scope().clone();
        self.state.set_scope(BusinessScope { active: false, ..scope });
        had_intent
    }
    pub(super) fn actions(&self, actions: &mut Vec<(WorkspaceAction, String)>) {
        let Some(token) = self.operation.as_ref().and_then(|op| op.phase.confirmation_token()) else { return; };
        actions.push((WorkspaceAction::ConfirmSlashMode(token), "确认退出计划模式".into()));
        actions.push((WorkspaceAction::CancelSlashMode(token), "取消模式切换".into()));
    }
}

impl Workspace {
    fn slash_mode_ready(&self, selection: &Selection, origin: &Origin) -> bool {
        self.chat.selection() == Some(selection) && selection.target.session_path.is_some()
            && self.can_change_mode(selection)
            && match origin {
                Origin::Draft { .. } => true,
                Origin::Status { mode } => self.chat.current_mode() == Some(*mode),
            }
    }

    pub(super) fn mode_command(&mut self, verb: &str, argument: &str, selection: Selection, draft: &DraftReceipt,
        content: &Entity<MainView>, window: &mut Window, cx: &mut App,
    ) {
        let notice = if draft.text.contains(['\r', '\n', '\u{2028}', '\u{2029}'])
            || !draft.attachment_ids.is_empty() || !draft.reference_ids.is_empty() {
            "模式命令仅接受单行文字，无附件或引用。"
        } else if let Some(command) = Command::parse(verb, argument) {
            if selection.target.session_path.is_none() && command.kind == Kind::Plan {
                let enabled = command.enabled.unwrap_or(self.chat.current_mode() != Some(ConversationMode::Plan));
                let mode = if enabled { ConversationMode::Plan } else { ConversationMode::Build };
                if self.chat.choose_draft_mode(&selection, mode).is_ok() {
                    content.update(cx, |view, cx| view.clear_backend_command(&selection.route, draft, window, cx));
                    self.command_notice = None;
                    self.dirty = true;
                    return;
                } else { "新会话模式暂不可选择。" }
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

    pub(super) fn status_switch_target(&mut self, subagents: bool, selection: Selection, mode: ConversationMode, enabled: bool,
        content: &Entity<MainView>, window: &mut Window, cx: &mut App,
    ) {
        let command = Command { kind: if subagents { Kind::Subagents } else { Kind::Yolo }, enabled: Some(enabled) };
        self.start_live_mode(command, selection, Origin::Status { mode }, content, window, cx);
    }

    fn start_live_mode(&mut self, command: Command, selection: Selection, origin: Origin,
        content: &Entity<MainView>, window: &mut Window, cx: &mut App,
    ) {
        if !self.slash_modes.busy() && self.slash_mode_ready(&selection, &origin)
            && let Some((backend, revision)) = self.chat.slash_mode_backend()
        {
            let intent = Intent { command, selection, origin, view: CommandView::capture(content, window),
                scope: self.workbench_scope(true), backend: (backend.to_owned(), revision) };
            if self.mode_source_current(&intent, false, content, window, cx) {
                if let Some(enabled) = command.direct_switch_target() {
                    // The existing setter rechecks the exact active backend at dispatch.
                    self.mode_set(intent, enabled);
                } else { self.mode_read(intent, None); }
                return;
            }
        }
        self.command_notice = None;
        self.dirty = true;
    }

    fn mode_read(&mut self, intent: Intent, confirmed: Option<ModeSnapshot>) {
        self.slash_modes.state.set_scope(intent.scope.clone());
        self.command_notice = None;
        if self.mode_request("mode.get", json!({})).is_some() {
            self.slash_modes.operation = Some(Operation { intent, phase: Phase::Read(confirmed) });
        } else { self.slash_modes.fail(intent, "模式读取未提交"); }
        self.dirty = true;
    }

    fn mode_set(&mut self, intent: Intent, enabled: bool) {
        self.slash_modes.state.set_scope(intent.scope.clone());
        self.command_notice = None;
        let command = intent.command;
        if let Some(request) = self.mode_request(command.operation(), command.args(&intent.backend.0, enabled)) {
            self.slash_modes.operation = Some(Operation { intent, phase: Phase::Set(request) });
        } else { self.slash_modes.fail(intent, "模式变更未提交"); }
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
            || content.read(cx).active_backend_media_route(cx) != Some(intent.selection.route.as_str())
            || content.update(cx, |view, cx| view.navigation_blocked(window, cx, false))
        { return false; }
        match &intent.origin {
            Origin::Draft { receipt, .. } => content.read(cx)
                .backend_draft_receipt(&intent.selection.route, cx).as_ref() == Some(receipt),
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
        let ready_to_set = || self.slash_mode_ready(&op.intent.selection, &op.intent.origin);
        let phase_current = match &op.phase {
            Phase::Read(_) | Phase::ReadReady { .. } => focus_current && ready_to_set(),
            Phase::ConfirmPlanExit(..) => ready_to_set(),
            // The dispatched setter keeps its actual flight independent of the display.
            Phase::Set(_) | Phase::SetReady => focus_current,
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
        if !matches!(&self.slash_modes.operation, Some(Operation { phase: Phase::ConfirmPlanExit(t, _), .. }) if *t == token) { return; }
        let Some(Operation { mut intent, phase: Phase::ConfirmPlanExit(_, snapshot) }) = self.slash_modes.operation.take() else { return; };
        if confirm {
            if let Origin::Draft { focus, .. } = &mut intent.origin {
                // The one-shot button will unmount. Only the draft command
                // hands focus back to its original editor for the reread.
                if !content.update(cx, |view, cx| view.focus_slash_mode_editor(&intent.selection.route, window, cx)) {
                    self.command_notice = None;
                    self.dirty = true;
                    return;
                }
                *focus = window.focused(cx);
            }
            self.mode_read(intent, Some(snapshot));
        } else {
            self.command_notice = None;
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
                if let Some(Operation { intent, .. }) = self.slash_modes.operation.take() {
                    self.slash_modes.fail(intent, "模式请求未提交");
                }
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
        if matches!(phase, Phase::Set(_)) && reply.operation_completed() {
            self.slash_modes.last_failure = None;
            self.dirty = true;
            return;
        }
        let snapshot = (!reply.error).then(|| ModeSnapshot::parse(&reply.payload)).flatten()
            .filter(|mode| mode.active && mode.backend_id == intent.backend.0 && mode.conversation_mode().is_some());
        let Some(snapshot) = snapshot else {
            self.slash_modes.fail(intent, "模式请求失败或响应无效");
            return;
        };
        match phase {
            Phase::Read(confirmed) => {
                self.slash_modes.operation = Some(Operation { intent, phase: Phase::ReadReady { confirmed, snapshot, ticket } });
            }
            Phase::Set(request) if confirms_mode(&reply.operation, &request.params["args"], &snapshot) => {
                self.slash_modes.operation = Some(Operation { intent, phase: Phase::SetReady });
            }
            _ => self.slash_modes.fail(intent, "模式响应与请求不符"),
        }
    }

    pub(super) fn advance_slash_mode(&mut self, allowed: bool, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        self.recheck_slash_mode(allowed, content, window, cx);
        // Consume the command draft only after processing the owner's batch:
        // a later lifecycle event may retire the editor source.
        if !matches!(&self.slash_modes.operation, Some(Operation { phase: Phase::ReadReady { .. } | Phase::SetReady, .. })) { return; }
        let Some(Operation { intent, phase }) = self.slash_modes.operation.take() else { return; };
        let (confirmed, snapshot, ticket) = match phase {
            Phase::ReadReady { confirmed, snapshot, ticket } => (confirmed, snapshot, ticket),
            Phase::SetReady => {
                self.finish_slash_mode(intent, content, window, cx);
                return;
            }
            _ => return,
        };
        let command = intent.command;
        if confirmed.as_ref().is_some_and(|before| *before != snapshot)
            || snapshot.conversation_mode() != self.chat.current_mode() {
            // A changed source retires the intent; it cannot authorize a write.
            self.chat.adopt_mode_snapshot(&snapshot);
            self.slash_modes.fail(intent, "模式来源已变化");
            return;
        }
        let (current, enabled) = command.read_target(&snapshot);
        if enabled == current {
            self.chat.adopt_mode_snapshot(&snapshot);
            self.finish_slash_mode(intent, content, window, cx);
            return;
        }
        if command.confirms_plan_exit(enabled) && confirmed.is_none() {
            self.command_notice = Some(if snapshot.yolo {
                "退出计划模式将恢复可用构建工具；当前 YOLO 已开启。请在操作区确认。"
            } else { "退出计划模式将恢复可用构建工具；请在操作区确认。" }.into());
            // Open only on entry to the receipt-bound confirmation, so the user can fold it.
            content.update(cx, |view, cx| { view.open_command_drawer(&intent.selection.route, cx); });
            self.slash_modes.operation = Some(Operation { intent, phase: Phase::ConfirmPlanExit(ticket, snapshot) });
            self.dirty = true;
            return;
        }
        self.mode_set(intent, enabled);
    }

    fn finish_slash_mode(&mut self, intent: Intent, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        if let Origin::Draft { receipt, .. } = intent.origin {
            content.update(cx, |view, cx| view.clear_backend_command(&intent.selection.route, &receipt, window, cx));
        }
        self.slash_modes.last_failure = None;
        self.dirty = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draft_source_checks_the_parked_receipt_without_reentering_its_own_lane() {
        let source = include_str!("slash_modes.rs");
        let source = source.split_once("fn mode_source_current(").unwrap().1
            .split_once("pub(crate) fn retire_slash_mode_display").unwrap().0;
        assert!(source.contains("backend_draft_receipt(&intent.selection.route, cx)"));
        assert!(!source.contains("self.media_context("));
    }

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
    fn yolo_enables_directly_without_a_confirmation_action() {
        let toggle = Command::parse("yolo", "").unwrap();
        assert_eq!(toggle.direct_switch_target(), None);
        for current in [false, true] {
            let snapshot = ModeSnapshot::parse(&json!({"backendId":"live","mode":"plan","yolo":current,"active":true})).unwrap();
            assert_eq!(toggle.read_target(&snapshot), (current, !current));
            assert_eq!(toggle.args("live", !current), yolo_set_args("live", !current));
        }
        for arg in ["start", "on"] {
            let command = Command::parse("yolo", arg).unwrap();
            let enabled = command.direct_switch_target().unwrap();
            assert!(enabled);
            assert!(!command.confirms_plan_exit(enabled));
            assert_eq!(command.operation(), "yolo.set");
            assert_eq!(command.args("live", enabled), json!({"expectedBackendId":"live","enabled":true,"confirmed":true}));
        }
    }

    #[test]
    fn confirmation_row_is_only_available_for_plan_exit() {
        use pion_native_dev::agent_wire::AgentMethod;
        let command = Command::parse("yolo", "on").unwrap();
        let phase = Phase::Set(BusinessRequest { ticket: 1, method: AgentMethod::BusinessRequest,
            params: json!({"operation":command.operation(),"args":command.args("live", true)}) });
        assert_eq!(phase.confirmation_token(), None);
        assert_eq!(Phase::SetReady.confirmation_token(), None);
        let snapshot = ModeSnapshot::parse(&json!({"backendId":"live","mode":"plan","yolo":true,"active":true})).unwrap();
        assert_eq!(Phase::ConfirmPlanExit(2, snapshot).confirmation_token(), Some(2));
    }

    #[test]
    fn mode_aliases_and_plan_exit_protection() {
        assert_eq!(Command::parse("plan", "").unwrap().enabled, None);
        for verb in ["plan", "yolo"] {
            for arg in ["ON", "start"] { assert_eq!(Command::parse(verb, arg).unwrap().enabled, Some(true)); }
            for arg in ["off", "EXIT"] { assert_eq!(Command::parse(verb, arg).unwrap().enabled, Some(false)); }
            for arg in ["start\n", "on off", "confirm"] { assert!(Command::parse(verb, arg).is_none()); }
        }
        assert_eq!(Command::parse("plan", "off").unwrap().direct_switch_target(), None);
        assert!(Command::parse("plan", "").unwrap().confirms_plan_exit(false));
        assert!(!Command::parse("plan", "").unwrap().confirms_plan_exit(true));
        assert!(!Command::parse("yolo", "off").unwrap().confirms_plan_exit(false));
    }
}
