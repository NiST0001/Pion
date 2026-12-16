use super::{BackendChat, ConversationTarget, Method, Selection, Value, json};

/// Exact queue row from the display snapshot, shared by remove and send.
/// Clone it when binding the action, then pass it back unchanged on activation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct QueueRemoveTarget {
    pub(super) epoch: u64,
    pub(super) scope: Selection,
    pub(super) backend: String,
    pub(super) revision: u64,
    pub(super) run_id: String,
}

impl QueueRemoveTarget {
    pub(super) fn params(&self) -> Value {
        json!({"target": self.scope.target.wire(self.scope.revision), "queue": {
            "backendId": self.backend, "revision": self.revision, "runId": self.run_id
        }})
    }
}

#[derive(Default)]
pub(super) struct QueueMutation {
    pending: Option<PendingMutation>,
    parked: std::collections::BTreeMap<u64, PendingMutation>,
    pub(super) notice: Option<(&'static str, QueueRemoveTarget)>,
    fences: Vec<MutationFence>,
}

struct PendingMutation {
    ticket: u64,
    method: Method,
    target: QueueRemoveTarget,
}

struct MutationFence {
    target: QueueRemoveTarget,
    after_ticket: u64,
    method: Method,
}

impl MutationFence {
    fn reconciled(&self, target: &ConversationTarget, backend: &str, ticket: u64,
        state_revision: u64, status: Option<(u64, bool)>) -> bool
    {
        self.target.scope.target == *target && self.target.backend == backend
            && ticket > self.after_ticket && state_revision > self.target.revision
            && status.is_some_and(|(revision, present)| {
                // An ahead-of-state push may predate settlement. For a send
                // that might have dispatched, require the scoped read itself.
                if self.method == Method::QueueSend {
                    revision == state_revision && !present
                } else {
                    revision >= state_revision && !present
                }
            })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Outcome { Applied, Rejected, Unknown, NotSubmitted }

impl Outcome {
    fn notice(self, method: Method) -> &'static str {
        if method == Method::QueueMove {
            return if self == Self::Applied { "已调整排队顺序" } else { "队列顺序更新失败" };
        }
        match (method == Method::QueueSend, self) {
            (true, Self::Applied) => "排队消息发送请求已接受",
            (true, Self::Rejected) => "排队消息发送请求被拒绝",
            (true, Self::Unknown) => "排队消息发送结果待核对",
            (true, Self::NotSubmitted) => "排队消息发送请求未提交",
            (false, Self::Applied) => "已确认移除排队消息",
            (false, Self::Rejected) => "排队消息移除请求被拒绝",
            (false, Self::Unknown) => "排队消息移除结果待核对",
            (false, Self::NotSubmitted) => "排队消息移除请求未提交",
        }
    }
}

fn mutation_receipt(method: Method, target: &QueueRemoveTarget, value: Option<&Value>) -> (Outcome, bool) {
    let Some(value) = value else { return (Outcome::Unknown, true); };
    let publishable = value["publishable"].as_bool();
    if publishable.is_none() || value["target"] != target.scope.target.wire(target.scope.revision)
        || value["runId"].as_str() != Some(target.run_id.as_str()) {
        return (Outcome::Unknown, publishable != Some(false));
    }
    let outcome = match (value["phase"].as_str(), value.as_object().map(|v| v.len()), value["errorCode"].as_str()) {
        (Some("moved"), Some(4), None) if method == Method::QueueMove => Outcome::Applied,
        (Some("removed"), Some(4), None) if method == Method::QueueRemove => Outcome::Applied,
        (Some("accepted"), Some(4), None) if method == Method::QueueSend => Outcome::Applied,
        (Some("rejected"), Some(5), Some("scope-unverified" | "stale-owner" | "operation-pending")) => Outcome::Rejected,
        (Some("unknown"), Some(5), Some("operation-unknown")) => Outcome::Unknown,
        _ => Outcome::Unknown,
    };
    (outcome, publishable == Some(true))
}

impl BackendChat {
    pub(super) fn queue_backend(&self) -> Option<&str> {
        self.expected_resume_backend.as_deref().or(self.live.as_ref().map(|source| source.backend.as_str()))
    }

    /// Reading a row remains independent of the mutation and editor gates.
    pub(super) fn queue_row_target(&self, index: usize) -> Option<QueueRemoveTarget> {
        if !self.selected_on_host() { return None; }
        let scope = self.selection()?;
        let backend = self.queue_backend().filter(|id| !id.trim().is_empty())?;
        let (revision, run_id) = self.queue.row_identity(self.session_path()?, backend, index)?;
        Some(QueueRemoveTarget { epoch: self.epoch, scope: scope.clone(), backend: backend.to_owned(),
            revision, run_id: run_id.to_owned() })
    }

    /// `index` is absolute in `queue_lines()`, including native and steering rows.
    pub fn queue_remove_target(&self, index: usize) -> Option<QueueRemoveTarget> {
        if self.queue_remove_pending() { return None; }
        let target = self.queue_row_target(index)?;
        if self.queue_run_fenced(&target.scope.target, &target.run_id) { return None; }
        (!self.queue_edit.blocks_target(&target)).then_some(target)
    }

    /// Send eligibility is separate from the row capability. Bridge chooses
    /// between idle dispatch and steering an active turn.
    pub fn queue_send_allowed(&self) -> bool {
        self.selected_on_host() && self.queue_send_gates_ready()
    }

    fn queue_send_gates_ready(&self) -> bool {
        self.admission.ready() && self.session_path().is_some()
            && self.queue_backend().is_some_and(|id| !id.trim().is_empty())
            && !self.runtime_rpc_in_flight() && !self.trust_pending_for_project()
    }

    pub fn send_queued(&mut self, target: &QueueRemoveTarget) -> Result<u64, &'static str> {
        self.mutate_queued(Method::QueueSend, target, None)
    }

    pub fn remove_queued(&mut self, target: &QueueRemoveTarget) -> Result<u64, &'static str> {
        self.mutate_queued(Method::QueueRemove, target, None)
    }

    pub fn move_queued(&mut self, source: &QueueRemoveTarget, to: &QueueRemoveTarget) -> Result<u64, &'static str> {
        self.mutate_queued(Method::QueueMove, source, Some(&to.run_id))
    }

    fn mutate_queued(&mut self, method: Method, target: &QueueRemoveTarget, to: Option<&str>) -> Result<u64, &'static str> {
        if self.queue_remove_pending() { return Err("正在处理排队消息"); }
        if self.queue_edit.blocks_target(target) { return Err("请先核对原排队取回结果"); }
        if !self.selected_on_host() || !self.current_queue_scope(target) {
            return Err("排队消息所属会话已变更");
        }
        if method == Method::QueueSend && !self.queue_send_gates_ready() {
            return Err("当前无法发送排队消息");
        }
        let path = self.session_path().ok_or("排队消息所属会话未确认")?;
        if self.queue_run_fenced(&target.scope.target, &target.run_id)
            || self.queue.run_status(path, &target.backend, &target.run_id) != Some((target.revision, true)) {
            return Err("排队消息来源已变更或仍待核对");
        }
        let mut params = target.params();
        if let Some(id) = to { params["toRunId"] = json!(id); }
        let ticket = self.request(method, params, Some(target.scope.clone()))?;
        if let Some(old) = self.queue_remove.pending.take() { self.queue_remove.parked.insert(old.ticket, old); }
        self.queue_remove.pending = Some(PendingMutation { ticket, method, target: target.clone() });
        self.queue_remove.notice = None;
        Ok(ticket)
    }

    /// Owner-wide actual mutation slot, independent of panel visibility.
    pub fn queue_remove_pending(&self) -> bool {
        self.queue_remove.pending.iter().chain(self.queue_remove.parked.values())
            .any(|flight| self.selection().is_some_and(|s| s.target == flight.target.scope.target))
            || self.current_queue_edit_pending()
    }

    pub fn queue_remove_notice(&self) -> Option<&'static str> {
        let (notice, target) = self.queue_remove.notice.as_ref()?;
        (self.selected_on_host() && self.current_queue_scope(target)).then_some(*notice)
    }

    pub(super) fn current_queue_scope(&self, target: &QueueRemoveTarget) -> bool {
        target.epoch == self.epoch && self.selection() == Some(&target.scope)
            && self.queue_backend() == Some(target.backend.as_str())
    }

    pub(super) fn queue_run_fenced(&self, target: &ConversationTarget, run: &str) -> bool {
        self.queue_remove.fences.iter().any(|f| f.target.scope.target == *target && f.target.run_id == run)
    }

    // Called only after the owner, method and ticket have matched. A retired
    // view may settle the slot and install a fence; its notice stays retired.
    pub(super) fn finish_queue_mutation(&mut self, ticket: u64, method: Method, value: Option<&Value>,
        current: bool, not_submitted: bool)
    {
        let pending = if self.queue_remove.pending.as_ref().is_some_and(|p| p.ticket == ticket && p.method == method) {
            self.queue_remove.pending.take()
        } else if self.queue_remove.parked.get(&ticket).is_some_and(|p| p.method == method) {
            self.queue_remove.parked.remove(&ticket)
        } else { None };
        let Some(PendingMutation { target, .. }) = pending else { return; };
        let (outcome, publishable) = if not_submitted { (Outcome::NotSubmitted, true) }
            else { mutation_receipt(method, &target, value) };
        let refresh = self.same_runtime(&target.scope.target)
            && self.queue_backend().is_none_or(|id| id == target.backend.as_str());
        if current && publishable && self.current_queue_scope(&target) {
            self.queue_remove.notice = Some((outcome.notice(method), target.clone()));
        }
        if outcome != Outcome::NotSubmitted {
            // Only a post-settlement scoped metadata read may clear this fence.
            // The mutation receipt itself never updates the queue or retries.
            if outcome == Outcome::Applied && method != Method::QueueMove {
                self.queue_remove.fences.push(MutationFence { target, after_ticket: self.tickets.get(),
                    method });
            }
            if refresh { self.refresh_state_now(); }
        }
    }

    pub(super) fn fence_edited_row(&mut self, target: QueueRemoveTarget) {
        self.queue_remove.fences.push(MutationFence { target, after_ticket: self.tickets.get(),
            method: Method::QueueEdit });
    }

    pub(super) fn reconcile_queue_mutation(&mut self, ticket: u64, state_revision: u64) {
        let (Some(scope), Some(live)) = (&self.selected, &self.live) else { return; };
        let Some(path) = scope.target.session_path.as_deref() else { return; };
        let queue = &self.queue;
        self.queue_remove.fences.retain(|fence| !fence.reconciled(&scope.target, &live.backend, ticket,
            state_revision, queue.run_status(path, &live.backend, &fence.target.run_id)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::{OwnerEvent, Pending, ReadOnlyOwner, Response, Rc, RefCell};

    fn target() -> QueueRemoveTarget {
        QueueRemoveTarget { epoch: 1, scope: Selection { route: "a".into(), revision: 7,
            target: ConversationTarget { cwd: "/work".into(), session_path: Some("/sdk/a.jsonl".into()),
                session_id: Some("a".into()) } }, backend: "backend-a".into(), revision: 2, run_id: "run-a".into() }
    }

    fn arm(chat: &mut BackendChat, ticket: u64, method: Method, target: &QueueRemoveTarget) {
        chat.tickets.set(ticket);
        chat.queue_remove.pending = Some(PendingMutation { ticket, method, target: target.clone() });
        chat.pending.insert(ticket, Pending { method, scope: Some(target.scope.clone()),
            visibility: chat.visibility, anchor: None, explicit_history: false, history_retired: false, runtime_changed: false });
    }

    #[test]
    fn queue_receipts_require_the_matching_action_and_provenance() {
        let target = target();
        let mut receipt = json!({"target":target.scope.target.wire(7), "runId":"run-a",
            "phase":"removed", "publishable":false});
        assert_eq!(mutation_receipt(Method::QueueRemove, &target, Some(&receipt)), (Outcome::Applied, false));
        assert_eq!(mutation_receipt(Method::QueueSend, &target, Some(&receipt)), (Outcome::Unknown, false));
        receipt["publishable"] = json!(true);
        receipt["phase"] = json!("moved");
        assert_eq!(mutation_receipt(Method::QueueMove, &target, Some(&receipt)), (Outcome::Applied, true));
        assert_eq!(mutation_receipt(Method::QueueSend, &target, Some(&receipt)).0, Outcome::Unknown);
        receipt["phase"] = json!("accepted");
        assert_eq!(mutation_receipt(Method::QueueSend, &target, Some(&receipt)), (Outcome::Applied, true));
        assert_eq!(mutation_receipt(Method::QueueRemove, &target, Some(&receipt)).0, Outcome::Unknown);
        receipt["target"] = target.scope.target.wire(8);
        assert_eq!(mutation_receipt(Method::QueueSend, &target, Some(&receipt)).0, Outcome::Unknown);
        receipt["target"] = target.scope.target.wire(7);
        receipt["runId"] = json!("other");
        assert_eq!(mutation_receipt(Method::QueueSend, &target, Some(&receipt)).0, Outcome::Unknown);
    }

    #[test]
    fn only_applied_mutations_require_post_settlement_scoped_absence() {
        let target = target();
        let scope = target.scope.target.clone();
        for method in [Method::QueueRemove, Method::QueueSend, Method::QueueEdit] {
            let fence = MutationFence { target: target.clone(), after_ticket: 12, method };
            assert!(!fence.reconciled(&scope, "backend-a", 12, 3, Some((3, false))));
            assert!(!fence.reconciled(&scope, "backend-b", 13, 3, Some((3, false))));
            assert!(!fence.reconciled(&scope, "backend-a", 13, 2, Some((3, false))));
            assert!(!fence.reconciled(&scope, "backend-a", 13, 3, None));
            assert!(!fence.reconciled(&scope, "backend-a", 13, 3, Some((3, true))));
            assert!(fence.reconciled(&scope, "backend-a", 13, 3, Some((3, false))));
            if method == Method::QueueSend {
                assert!(!fence.reconciled(&scope, "backend-a", 13, 3, Some((4, false))));
            }
        }
    }

    #[test]
    fn queue_send_gates_allow_streaming_with_confirmed_trust_and_policy() {
        let owner = Rc::new(RefCell::new(ReadOnlyOwner::new_interactive(1)));
        let mut chat = BackendChat::new(owner, "/work".into()).unwrap();
        let target = target();
        chat.selected = Some(target.scope.clone());
        chat.expected_resume_backend = Some(target.backend.clone());
        chat.streaming = Some(true);
        assert!(!chat.idle_confirmed);
        chat.admission.selected = true;
        assert!(!chat.queue_send_gates_ready());
        chat.admission.trusted = true;
        assert!(!chat.queue_send_gates_ready());
        chat.admission.policy_ready = true;
        assert!(chat.queue_send_gates_ready());
        for method in [Method::TrustSet, Method::ConversationSend, Method::ConversationResume, Method::ConversationAbort] {
            chat.pending.insert(1, Pending { method, scope: Some(target.scope.clone()), visibility: 0,
                anchor: None, explicit_history: false, history_retired: false, runtime_changed: false });
            assert!(!chat.queue_send_gates_ready());
            chat.pending.clear();
        }
        assert!(chat.queue_send_gates_ready());
    }

    #[test]
    fn queue_mutation_slot_survives_stale_selection_and_fault_until_correlated_drain() {
        let owner = Rc::new(RefCell::new(ReadOnlyOwner::new_interactive(1)));
        let mut chat = BackendChat::new(owner, "/work".into()).unwrap();
        let target = target();
        chat.selected = Some(target.scope.clone());
        chat.expected_resume_backend = Some(target.backend.clone());
        arm(&mut chat, 1, Method::QueueSend, &target);
        assert_eq!(chat.remove_queued(&target), Err("正在处理排队消息"));
        assert_eq!(chat.send_queued(&target), Err("正在处理排队消息"));
        let response = |ticket, method, result: Result<Value, String>| OwnerEvent::Response(Response {
            connection_epoch: 1, ticket, id: ticket, method, result,
        });
        chat.handle_event(response(1, Method::QueueRemove, Err("operation-busy".into())));
        assert!(chat.mutation_pending());
        chat.selected.as_mut().unwrap().revision += 2; // Retired A→B→A action.
        chat.handle_event(response(1, Method::QueueSend, Err("operation-failed".into())));
        assert!(!chat.mutation_pending());
        assert!(chat.queue_remove.notice.is_none());
        assert!(!chat.queue_run_fenced(&target.scope.target, &target.run_id));
        assert_eq!(chat.tickets.get(), 1); // Dormant owner; no follow-up submission.

        arm(&mut chat, 2, Method::QueueSend, &target);
        chat.handle_event(response(2, Method::QueueSend, Err("operation-busy".into())));
        assert!(!chat.mutation_pending());
        assert!(chat.queue_remove.fences.is_empty()); // Settled unknown outcomes leave the next explicit action available.

        arm(&mut chat, 3, Method::QueueRemove, &target);
        assert_eq!(chat.send_queued(&target), Err("正在处理排队消息"));
        chat.handle_event(OwnerEvent::Fault { epoch: 1, code: "fault" });
        assert!(chat.mutation_pending());
        chat.handle_event(OwnerEvent::Closed { epoch: 2 });
        assert!(chat.mutation_pending());
        chat.handle_event(OwnerEvent::Closed { epoch: 1 });
        assert!(!chat.mutation_pending());
        assert!(chat.queue_remove.notice.is_none());
    }
}
