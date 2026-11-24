//! The resident workbench borrows the existing workspace connection. Display
//! retirement never releases an admitted wire ticket.
use gpui::{App, Entity, EntityId, Window};
use serde_json::{Value, json};
use crate::backend_drafts::RewindSettlement;
use pion_native_dev::draft_persistence::{DraftKey, uuid_v4};
use pion_native_dev::{business_wire::{BusinessRequest, BusinessScope}, p4_capabilities::ModeChanged};

use super::{AgentMode, Incoming, MainView, Method, OwnerEvent, OwnerState, Workspace};
use crate::{backend_chat::Selection, business_workbench::{BusinessWorkbench, Destination},
    chat_view::transcript_row_actions::{Confirm, Kind, Request, Source}};
use pion_native_dev::{chat_state::{EntryId, Role}, conversation_state::{ConversationTarget, DraftReceipt}};

#[path = "rewind_recovery.rs"]
mod rewind_recovery;

#[derive(Default)]
pub(super) struct WorkbenchHost {
    view: Option<Entity<BusinessWorkbench>>,
    destination: Option<Destination>,
    presented: bool,
    flights: std::collections::BTreeSet<u64>,
    auth_provider_hint: Option<String>,
    row_token: u64,
    row: Option<RowConfirmation>,
    rewind: Option<RewindFlight>,
    recovery: rewind_recovery::Recovery,
    rewind_completed: bool,
}

struct RewindFlight {
    request: BusinessRequest,
    row: RowConfirmation,
    phase: RewindPhase,
    retired: bool,
}

enum RewindPhase { Prepare, Commit(String) }

fn rewind_payload<'a>(request: &BusinessRequest, response: &'a pion_native_dev::agent_wire::Response) -> Option<&'a Value> {
    let value = response.result.as_ref().ok()?;
    let envelope = value.as_object().filter(|v| v.len() == 5)?;
    let payload = envelope.get("payload")?.as_object()?;
    (value["domain"] == request.params["domain"] && value["operation"] == request.params["operation"]
        && value["target"] == request.params["target"] && value["intentRevision"] == request.params["intentRevision"]
        && !payload.is_empty()).then(|| &value["payload"])
}

fn rewind_settlement(payload: Option<&Value>, ticket: &str, target: &pion_native_dev::conversation_state::ConversationTarget,
    cas: u64) -> RewindSettlement {
    let Some(p) = payload.filter(|p| p["ticket"] == ticket) else { return RewindSettlement::Unknown; };
    match p["phase"].as_str() {
        Some("pre-mutation-rejected") if p.as_object().is_some_and(|o| o.len() == 2) => RewindSettlement::Rejected,
        Some("accepted") if p.as_object().is_some_and(|o| o.len() == 4)
            && p["leafId"].as_str().is_some_and(|s| !s.trim().is_empty() && !s.contains('\0') && s.encode_utf16().count() <= 200)
            && p["draft"].as_object().is_some_and(|o| o.len() == 3) && p["draft"]["present"] == true => {
            let key = DraftKey::parse(&p["draft"]["key"]);
            match p["draft"]["revision"].as_u64() {
                Some(revision) if cas.checked_add(1) == Some(revision) && key.is_some_and(|key|
                    key.cwd == target.cwd && key.session_path == target.session_path && key.session_id == target.session_id
                        && key.local_draft_id.is_none()) => RewindSettlement::Staged(revision),
                _ => RewindSettlement::Unknown,
            }
        }
        _ => RewindSettlement::Unknown,
    }
}

#[cfg(test)]
mod rewind_checks {
    use super::*;
    use pion_native_dev::conversation_state::ConversationTarget;

    #[test]
    fn only_matching_durable_same_session_receipt_arms_reload() {
        let target = ConversationTarget { cwd: "/work".into(), session_path: Some("/sdk/a.jsonl".into()), session_id: Some("a".into()) };
        let mut payload = json!({"phase":"accepted", "ticket":"ours", "leafId":"marker", "draft":{"present":true, "revision":5,
            "key":{"cwd":"/work", "sessionPath":"/sdk/a.jsonl", "sessionId":"a", "localDraftId":null}}});
        assert_eq!(rewind_settlement(Some(&payload), "ours", &target, 4), RewindSettlement::Staged(5));
        assert_eq!(rewind_settlement(Some(&payload), "old", &target, 4), RewindSettlement::Unknown);
        assert_eq!(rewind_settlement(Some(&payload), "ours", &target, 5), RewindSettlement::Unknown);
        payload["draft"]["key"]["sessionId"] = json!("other");
        assert_eq!(rewind_settlement(Some(&payload), "ours", &target, 4), RewindSettlement::Unknown);
        payload["draft"]["key"]["sessionId"] = json!("a");
        payload.as_object_mut().unwrap().remove("leafId");
        assert_eq!(rewind_settlement(Some(&payload), "ours", &target, 4), RewindSettlement::Unknown);
        assert_eq!(rewind_settlement(None, "ours", &target, 4), RewindSettlement::Unknown);
    }
}

struct RowConfirmation {
    confirm: Confirm,
    source: Source,
    draft: DraftReceipt,
    rewind_vacancy: Option<(EntityId, u64)>,
    navigation: u64,
}

// Keep both halves of the display identity on the accepted source while chat
// has reserved the next wire revision. Request admission is checked separately.
pub(super) fn display_scope(selected: Option<&Selection>, epoch: u64, revision: u64, active: bool)
    -> (Option<&ConversationTarget>, u64, u64, bool)
{
    (selected.map(|s| &s.target), epoch, selected.map_or(revision, |s| s.revision), active)
}

impl Workspace {
    pub(crate) fn workbench(&self) -> Option<&Entity<BusinessWorkbench>> { self.workbench.view.as_ref() }

    pub(crate) fn mount_workbench(&mut self, window: &mut Window, cx: &mut App) {
        use gpui::AppContext as _;
        if self.chat.interactive() && self.workbench.view.is_none() {
            let tickets = self.chat.tickets();
            let auth = self.auth_panel.clone();
            self.workbench.view = Some(cx.new(|cx| BusinessWorkbench::new(tickets, auth, window, cx)));
        }
    }

    pub(super) fn admits_verification_slash(&self, route: &str, draft: &super::DraftReceipt, content: &Entity<MainView>,
        window: &mut Window, cx: &mut App,
    ) -> bool {
        let scope = self.workbench_scope(true);
        scope.active && self.workbench().is_some() && self.media_context(content, window, cx).is_some_and(|source| {
            source.selection.route == route && &source.draft == draft
                && scope.selection == source.selection.revision && scope.target.as_ref() == Some(&source.selection.target)
        })
    }

    pub(crate) fn workbench_selection_revision(&self) -> u64 { self.chat.selection_revision() }

    pub(crate) fn sidebar_task_history(&self, cwd: &str, route: &str) -> Option<(Entity<BusinessWorkbench>, ConversationTarget, String)> {
        if self.rewind_pending() || self.workbench_destination_pending() { return None; }
        let (target, title) = self.chat.row_history_source(cwd, route)?;
        Some((self.workbench()?.clone(), target.clone(), title.to_owned()))
    }

    pub(super) fn workbench_scope_parts(&self, presented: bool) -> (Option<&ConversationTarget>, u64, u64, bool) {
        let owner = self.owner.borrow();
        let epoch = self.chat.epoch();
        // Global Settings can remain available from Bot or a non-Chat dock tab.
        // Selection-bound operations still require the exact admitted Chat target.
        let global_settings = matches!(self.workbench.destination, Some(Destination::Providers | Destination::Plugins | Destination::Usage));
        let active = presented && (self.active || global_settings) && owner.state() == OwnerState::Ready
            && owner.mode() == AgentMode::Interactive && owner.connection_epoch() == epoch;
        display_scope(self.chat.workbench_display_selection(), epoch, self.chat.selection_revision(), active)
    }

    pub(crate) fn workbench_scope_matches(&self, scope: Option<&BusinessScope>, presented: bool) -> bool {
        scope.is_some_and(|scope| (scope.target.as_ref(), scope.epoch, scope.selection, scope.active)
            == self.workbench_scope_parts(presented))
    }

    pub(crate) fn workbench_scope(&self, presented: bool) -> BusinessScope {
        let (target, epoch, selection, active) = self.workbench_scope_parts(presented);
        BusinessScope { target: target.cloned(), epoch, selection, active }
    }

    pub(crate) fn set_workbench_destination(&mut self, destination: Option<Destination>, cx: &mut App) {
        let Some(view) = self.workbench().cloned() else { return; };
        if self.workbench.destination == destination { return; }
        // The row click is captured before its page opens. Carry only that
        // unpublished receipt across retirement of the prior presentation.
        let incoming_row = if destination == Some(Destination::RowAction) {
            self.workbench.row.take().filter(|row| row.navigation == 0)
        } else { None };
        self.sync_workbench(false, cx);
        self.workbench.destination = destination;
        self.workbench.row = incoming_row;
        view.update(cx, |view, cx| view.set_destination(destination, cx));
    }

    pub(crate) fn sync_workbench(&mut self, presented: bool, cx: &mut App) {
        if !presented && self.workbench.presented {
            self.retire_workbench_navigation();
            self.workbench.row = None;
            self.retire_rewind_confirmation();
            self.retire_recovery_display(cx);
        }
        self.workbench.presented = presented;
        let Some(view) = self.workbench() else { return; };
        if !self.workbench_scope_matches(Some(view.read(cx).scope()), presented) {
            let scope = self.workbench_scope(presented);
            view.update(cx, |workbench, cx| workbench.set_scope(scope, cx));
        }
        if view.read(cx).row_history_target(cx).is_some_and(|target| !self.chat.row_history_current(target)) {
            view.update(cx, |workbench, cx| workbench.retire_row_history(cx));
        }
    }

    fn row_action_draft(&self, row: &Source, content: &Entity<MainView>, window: &mut Window, cx: &mut App) -> Option<DraftReceipt> {
        let source = &row.selection;
        if self.chat.epoch() != row.epoch || !self.chat.can_send()
            || source.target.session_path.is_none() || source.target.session_id.is_none()
            || self.chat.queue_lines().is_none_or(|q| !q.is_empty()) || self.workbench_destination_pending()
            || self.slash_modes.busy() || !self.workbench.flights.is_empty() { return None; }
        let history = self.chat.history().filter(|h| h.loaded() && !h.pending())?;
        if history.source_revision() != Some(row.history_revision.as_str())
            || history.cursor().and_then(|c| c.leaf_id.as_deref()) != Some(row.leaf.as_str()) { return None; }
        let mut matches = history.entries().iter().filter(|entry| matches!(&entry.id, EntryId::Sdk(id) if id == &row.entry));
        if matches.next().is_none_or(|entry| entry.role != Role::User) || matches.next().is_some() { return None; }
        self.workbench_draft(source, source.revision, true, content, window, cx)
    }

    pub(crate) fn capture_row_action(&mut self, event: &Request, content: &Entity<MainView>, window: &mut Window, cx: &mut App) -> bool {
        if self.rewind_pending() { return false; }
        self.workbench.row = None;
        let Some(draft) = self.row_action_draft(&event.source, content, window, cx) else {
            self.notice = Some("消息操作需要当前会话空闲、无排队消息，且输入框、附件和引用为空。");
            self.dirty = true;
            return false;
        };
        let rewind_vacancy = if event.kind == Kind::Revert {
            if self.workbench.recovery.unresolved(&event.source.selection.target) || self.drafts.rewind_unknown(&event.source.selection) {
                self.workbench_notice("此会话的撤销结果待核验；请在会话页查看撤销状态。");
                return false;
            }
            let Some(vacancy) = self.rewind_vacancy(&event.source, &draft, content, cx) else {
                self.workbench_notice("撤销需要原会话已核验的空草稿位置；现有输入和草稿均保留。");
                return false;
            };
            Some(vacancy)
        } else { None };
        let Some(token) = self.workbench.row_token.checked_add(1) else { return false; };
        self.workbench.row_token = token;
        self.workbench.row = Some(RowConfirmation { confirm: Confirm { token, kind: event.kind },
            source: event.source.clone(), draft, rewind_vacancy, navigation: 0 });
        true
    }

    pub(crate) fn present_row_action(&mut self, opened: bool, cx: &mut App) -> bool {
        let Some(mut row) = self.workbench.row.take() else { return false; };
        let Some(view) = self.workbench().filter(|_| opened).cloned() else { return false; };
        let Some(navigation) = view.update(cx, |view, cx| view.prepare_row_confirmation(row.confirm.clone(), cx)) else { return false; };
        row.navigation = navigation;
        self.workbench.row = Some(row);
        true
    }

    pub(crate) fn confirm_row_action(&mut self, event: &Confirm, exposed: bool, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        if self.workbench.row.as_ref().is_none_or(|row| &row.confirm != event) { return; }
        let Some(row) = self.workbench.row.take() else { return; };
        if !exposed || self.rewind_pending() { return; }
        if event.kind == Kind::Revert {
            self.prepare_rewind(row, content, window, cx);
            return;
        }
        if self.row_action_draft(&row.source, content, window, cx).as_ref() != Some(&row.draft) {
            self.notice = Some("会话分支或输入已变化；分叉未提交。请返回对话重新选择消息。");
            self.dirty = true;
            return;
        }
        let Some(view) = self.workbench() else { return; };
        if let Some(request) = view.update(cx, |view, cx| view.submit_row_fork(&row.source, row.navigation, cx)) {
            self.workbench_request(&request, exposed, cx);
        }
    }

    pub(super) fn rewind_pending(&self) -> bool { self.workbench.rewind.is_some() || self.workbench.recovery.busy() }

    pub(super) fn retire_rewind_confirmation(&mut self) {
        if self.workbench.row.as_ref().is_some_and(|r| r.confirm.kind == Kind::Revert) { self.workbench.row = None; }
        if let Some(flight) = &mut self.workbench.rewind { flight.retired = true; }
    }

    pub(super) fn rewind_holds_selection(&self) -> bool {
        self.workbench.recovery.holds_selection() || self.workbench.rewind.as_ref().is_some_and(|f| matches!(&f.phase, RewindPhase::Commit(_)))
    }

    pub(super) fn preserve_rewind_draft_selection(&self) -> bool {
        self.workbench.recovery.preserves_draft() || self.workbench.presented && (self.workbench.row.as_ref().is_some_and(|r| r.confirm.kind == Kind::Revert)
            || self.workbench.rewind.as_ref().is_some_and(|f| !f.retired && matches!(&f.phase, RewindPhase::Prepare)))
    }

    pub(crate) fn take_rewind_completed(&mut self) -> bool { std::mem::take(&mut self.workbench.rewind_completed) }

    fn rewind_vacancy(&self, source: &Source, draft: &DraftReceipt, content: &Entity<MainView>, cx: &App) -> Option<(EntityId, u64)> {
        if self.rewind_editor_deferred(cx) { return None; }
        Some((content.read(cx).backend_draft_entity(&source.selection.route, cx)?, self.drafts.rewind_vacancy(&source.selection, draft)?))
    }

    fn rewind_current(&self, row: &RowConfirmation, exposed: bool, content: &Entity<MainView>, window: &mut Window, cx: &mut App) -> bool {
        exposed && self.workbench().is_some_and(|v| v.read(cx).navigation_revision() == row.navigation)
            && self.row_action_draft(&row.source, content, window, cx).as_ref() == Some(&row.draft)
            && row.rewind_vacancy.is_some() && self.rewind_vacancy(&row.source, &row.draft, content, cx) == row.rewind_vacancy
    }

    fn rewind_request(&self, source: &Selection, operation: &'static str, args: Value) -> Option<BusinessRequest> {
        let ticket = self.workbench_ticket()?;
        Some(BusinessRequest { ticket, method: Method::BusinessRequest, params: json!({
            "domain":"sessions", "operation":operation, "args":args, "intentRevision":ticket,
            "target":source.target.wire(source.revision),
        }) })
    }

    fn prepare_rewind(&mut self, row: RowConfirmation, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        let Some((_, cas)) = row.rewind_vacancy.filter(|_| self.rewind_current(&row, true, content, window, cx)) else {
            self.workbench_notice("撤销确认已失效；原会话与草稿保留。"); return;
        };
        let Some(request) = self.rewind_request(&row.source.selection, "revert.prepare", json!({
            "entryId":row.source.entry, "expectedLeafId":row.source.leaf, "selectionEpoch":row.source.epoch,
            "selectionIntent":row.source.selection.revision, "expectedDraftRevision":cas,
        })) else { return; };
        let admitted = self.owner.borrow_mut().request(request.method, request.params.clone(), request.ticket).is_ok();
        if admitted {
            self.workbench.rewind = Some(RewindFlight { request, row, phase: RewindPhase::Prepare, retired: false });
            self.workbench_notice("正在核验原分支和待恢复草稿…");
        } else { self.workbench_notice("撤销准备未提交；原会话与草稿保留。"); }
    }

    fn rewind_owner_event(&mut self, event: &OwnerEvent, generation: u64, exposed: bool,
        content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        let Some(flight) = &self.workbench.rewind else { return; };
        let source = &flight.row.source;
        let display_current = !flight.retired && generation == flight.row.navigation && exposed
            && window.is_visible() && window.is_window_active() && self.chat.selection() == Some(&source.selection)
            && self.chat.selection_revision() == source.selection.revision;
        let payload = match event {
            OwnerEvent::Response(response) if response.ticket == flight.request.ticket
                && response.method == flight.request.method && response.connection_epoch == source.epoch => rewind_payload(&flight.request, response),
            OwnerEvent::Rejected { ticket } if *ticket == flight.request.ticket => None,
            OwnerEvent::Closed { epoch } if *epoch == source.epoch => None,
            _ => return,
        };
        // Remove before evaluating or dispatching the only allowed successor.
        let RewindFlight { row, phase, .. } = self.workbench.rewind.take().unwrap();
        let source = &row.source;
        let (entity, cas) = row.rewind_vacancy.expect("rewind captures exact vacancy");
        match phase {
            RewindPhase::Prepare => {
                let ticket = payload.filter(|p| p["phase"] == "prepared" && p.as_object().is_some_and(|o| o.len() == 2))
                    .and_then(|p| p["ticket"].as_str()).filter(|t| uuid_v4(t));
                let Some(ticket) = ticket.filter(|_| display_current && self.rewind_current(&row, exposed, content, window, cx)) else {
                    if display_current { self.workbench_notice("撤销准备已拒绝或失效；撤销未提交。"); }
                    return;
                };
                let Some(request) = self.rewind_request(&source.selection, "revert.commit", json!({"ticket":ticket,"confirmed":true})) else { return; };
                if !self.drafts.begin_rewind(&source.selection, entity, row.draft.clone(), cas, ticket) { return; }
                // Disable the actual text input synchronously, before owner admission.
                if !content.update(cx, |view, cx| view.freeze_rewind_editor(&source.selection.route, entity, &row.draft, window, cx)) {
                    self.drafts.settle_rewind(&source.selection, RewindSettlement::Rejected);
                    self.workbench_notice("原输入框已变化；撤销未提交。");
                    return;
                }
                let admitted = self.owner.borrow_mut().request(request.method, request.params.clone(), request.ticket).is_ok();
                if admitted {
                    self.workbench.rewind = Some(RewindFlight { request, row, phase: RewindPhase::Commit(ticket.to_owned()), retired: false });
                    self.sync_selection_hold();
                    self.workbench_notice("正在撤销；请等待原会话和草稿收口…");
                } else {
                    self.drafts.settle_rewind(&source.selection, RewindSettlement::Rejected);
                    self.workbench_notice("撤销未提交；原会话与草稿保留。");
                }
            }
            RewindPhase::Commit(ticket) => {
                let settlement = if matches!(event, OwnerEvent::Rejected { .. }) { RewindSettlement::Rejected }
                    else { rewind_settlement(payload, &ticket, &source.selection.target, cas) };
                let staged = matches!(settlement, RewindSettlement::Staged(_));
                let unknown = matches!(settlement, RewindSettlement::Unknown);
                self.drafts.settle_rewind(&source.selection, settlement);
                if unknown { self.workbench.recovery.remember_unknown(&source.selection.target, &ticket); }
                if staged || unknown {
                    let selected = self.chat.selection().is_some_and(|s| s.route == source.selection.route && s.target == source.selection.target);
                    if selected {
                        self.reading.cancel_restore(&mut self.chat);
                        self.placement = None;
                        self.reset_history_navigation();
                    }
                    // Rebuild only the original branch cache before releasing any deferred selection.
                    self.chat.invalidate_rewound_branch(&source.selection);
                }
                self.sync_selection_hold();
                if !staged && !unknown && matches!(event, OwnerEvent::Response(_))
                    && self.chat.selection() == Some(&source.selection) {
                    // Commit may reject after stopping its writer. Refresh only
                    // runtime state, preserving history and the original editor.
                    self.chat.refresh_state_now();
                }
                if display_current {
                    self.workbench.rewind_completed = staged;
                    self.workbench_notice(if staged { "撤销已完成；草稿已保存，正在恢复输入。" }
                        else if unknown { "撤销结果待核验；请在此会话查看撤销状态，勿重复撤销。" }
                        else { "撤销在变更前拒绝；原会话与草稿保留。" });
                }
            }
        }
    }

    pub(crate) fn workbench_request(&mut self, request: &BusinessRequest, allowed: bool, cx: &mut App) {
        let Some(view) = self.workbench().cloned() else { return; };
        let scope = self.workbench_scope(allowed);
        let same_scope = view.read(cx).scope() == &scope;
        let target_ok = match request.params["domain"].as_str() {
            Some("usage" | "notifications" | "plugins") => request.params.get("target") == Some(&serde_json::Value::Null),
            Some("models") if self.workbench.destination == Some(Destination::Providers) => {
                request.params.get("target") == Some(&serde_json::Value::Null)
            }
            Some("models" | "capabilities" | "tasks" | "git" | "workflows" | "sessions") => {
                scope.target.as_ref().is_some_and(|target| request.params["target"] == target.wire(scope.selection))
            }
            // The terminal has its own dock owner and dispatch path.
            _ => false,
        };
        let row_history_ok = request.params["domain"] != "tasks" || request.params["operation"] != "history.read"
            || view.read(cx).row_history_target(cx).is_some_and(|target| self.chat.row_history_current(target)
                && request.params["args"]["historyTarget"] == target.wire(scope.selection));
        if self.workbench.flights.contains(&request.ticket) { return; }
        // Rewind authorization lives exclusively in the captured row and recovery lanes.
        let rewind = request.params["domain"] == "sessions" && request.params["operation"].as_str()
            .is_some_and(|op| op == "revert" || op.starts_with("revert."));
        if allowed && !rewind && !self.rewind_pending() && scope.active && same_scope && target_ok && row_history_ok && request.method == Method::BusinessRequest
            && !self.workbench_destination_pending()
            && view.read(cx).accepts(request, cx)
            && self.owner.borrow_mut().request(request.method, request.params.clone(), request.ticket).is_ok()
        {
            self.workbench.flights.insert(request.ticket);
            self.dirty |= self.chat.workbench_request_admitted(request);
        } else {
            view.update(cx, |workbench, cx| workbench.rejected(request.ticket, cx));
        }
    }

    fn workbench_navigation_context(&self, view: &Entity<BusinessWorkbench>, cx: &App) -> (u64, bool) {
        let view = view.read(cx);
        (view.navigation_revision(), self.workbench.presented && view.scope().active && !view.child_surface_open(cx))
    }

    pub(super) fn workbench_navigation_tick(&mut self, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        if let Some(view) = self.workbench() {
            let (generation, exposed) = self.workbench_navigation_context(view, cx);
            self.recheck_workbench_navigation(generation, exposed, content, window, cx);
            self.recovery_tick(exposed, window, cx);
            let current = |row: &RowConfirmation| generation == row.navigation && self.chat.selection() == Some(&row.source.selection);
            if !exposed || !window.is_visible() || !window.is_window_active() || cx.has_active_drag()
                || self.workbench.row.as_ref().is_some_and(|r| r.confirm.kind == Kind::Revert && !current(r))
                || self.workbench.rewind.as_ref().is_some_and(|f| !current(&f.row)) {
                self.retire_rewind_confirmation();
            }
        }
    }

    pub(super) fn workbench_owner_event(&mut self, event: &OwnerEvent, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        self.sync_workbench(self.workbench.presented, cx);
        let Some(view) = self.workbench().cloned() else { return; };
        let (generation, exposed) = self.workbench_navigation_context(&view, cx);
        if let Some(event) = self.workbench_navigation_event(event, generation, exposed, content, window, cx) {
            view.update(cx, |view, cx| view.open_not_admitted(&event, cx));
        }
        self.rewind_owner_event(event, generation, exposed, content, window, cx);
        self.recovery_owner_event(event, exposed, content, window, cx);
        match event {
            OwnerEvent::Domain(Incoming::Event { connection_epoch, channel, value, .. })
                if *connection_epoch == self.chat.epoch() && channel == "pion:verification-runs" =>
            {
                view.update(cx, |workbench, cx| workbench.verification_runs(*connection_epoch, value, cx));
            }
            OwnerEvent::Response(response) if response.connection_epoch == self.chat.epoch()
                && response.method == Method::BusinessRequest && self.workbench.flights.remove(&response.ticket) =>
            {
                view.update(cx, |workbench, cx| workbench.receive(response, cx));
            }
            OwnerEvent::Rejected { ticket } if self.workbench.flights.remove(ticket) => {
                view.update(cx, |workbench, cx| workbench.rejected(*ticket, cx));
            }
            OwnerEvent::Closed { epoch } if *epoch == self.chat.epoch() => {
                self.workbench.flights.clear();
                view.update(cx, |workbench, cx| workbench.owner_closed(*epoch, cx));
            }
            _ => {}
        }
    }

    pub(super) fn workbench_preclose_pending(&self) -> bool {
        (self.rewind_pending() || !self.workbench.flights.is_empty() || self.workbench_destination_pending()) && !self.owner.borrow().close_observed()
    }

    pub(crate) fn workbench_mode_changed(&mut self, _: &ModeChanged, _: bool, _: &mut App) {
        // Display-only event. BackendChat handles settlement from the owner stream,
        // including when Capabilities has retired this receipt's display scope.
    }

    pub(crate) fn open_slash_trust(&mut self) {
        if !self.active || !self.auth_ready() { return; }
        // Use the existing chat controls; the slash route never approves trust.
        self.notice = Some(match self.chat.trust_status() {
            super::TrustStatus::Trusted => "当前目录已获得信任。",
            super::TrustStatus::Untrusted => "当前目录尚未获得信任；请在对话操作区核对目录后确认。",
            _ => "当前目录信任状态待核验；可在对话操作区显式重读。",
        });
        self.dirty = true;
    }

    pub(super) fn auth_provider_hint(&self) -> Option<&str> { self.workbench.auth_provider_hint.as_deref() }
    pub(super) fn clear_auth_provider_hint(&mut self) { self.workbench.auth_provider_hint = None; }

    pub(crate) fn open_slash_auth(&mut self, provider: Option<&str>, cx: &mut App) {
        if !self.auth_surface || !self.auth_ready() { return; }
        self.retire_auth_display(cx);
        self.auth_notice = if !self.auth.visible() && self.auth.open().is_err() {
            Some("暂时无法打开提供商登录管理。")
        } else { None };
        // A provider argument is advisory; this route never calls login.
        self.workbench.auth_provider_hint = provider.map(str::to_owned);
        self.dirty = true;
    }
}
