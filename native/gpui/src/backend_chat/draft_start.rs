use super::{BackendChat, ConversationTarget, Method, RuntimeStatus, Selection, Value, json};
use std::path::Path;

pub(super) enum DraftStart {
    Armed(u64),
    Pending(u64),
    // An explicit draft whose old SDK lease was retired on navigation.
    Parked,
    Retry,
    Unknown,
    Prepared(PreparedDraft),
}

pub(super) struct PreparedDraft {
    selection: u64,
    target: ConversationTarget,
    backend: String,
    revision: Option<u64>,
}

impl PreparedDraft {
    fn from_receipt(scope: &Selection, receipt: &Value) -> Option<Self> {
        if scope.target.session_path.is_some() || scope.target.session_id.is_some()
            || receipt["phase"] != "accepted" || receipt["target"] != scope.target.wire(scope.revision) {
            return None;
        }
        let info = &receipt["info"];
        let path = info["sessionFile"].as_str()?.to_owned();
        if !Path::new(&path).is_absolute() || path.contains('\0')
            || info["messageCount"].as_u64() != Some(0) || info["pendingMessageCount"].as_u64() != Some(0)
            || info["isStreaming"].as_bool() != Some(false) || info["isCompacting"].as_bool() != Some(false) {
            return None;
        }
        let prepared = Self {
            selection: scope.revision,
            target: ConversationTarget { cwd: scope.target.cwd.clone(), session_path: Some(path),
                session_id: Some(info["sessionId"].as_str()?.to_owned()) },
            backend: info["liveState"]["backendId"].as_str()?.to_owned(),
            revision: info["liveState"]["revision"].as_u64(),
        };
        prepared.matches(info).then_some(prepared)
    }

    fn matches(&self, info: &Value) -> bool {
        self.target.matches_snapshot(info)
            && info["sessionId"].as_str() == self.target.session_id.as_deref()
            && info["liveState"]["backendId"].as_str() == Some(self.backend.as_str())
    }
}

impl BackendChat {
    pub(crate) fn select_new_draft(&mut self, route: &str) -> Result<(), &'static str> {
        if !self.is_unallocated_route(route) {
            return Err("new draft intent unavailable");
        }
        let result = self.select_draft(route);
        if self.route() == Some(route) && matches!(self.draft_start(), None | Some(DraftStart::Retry | DraftStart::Unknown)) {
            if result.is_ok() { return self.arm_draft_start(route.to_owned()); }
            self.draft_starts.insert(route.to_owned(), DraftStart::Retry);
        }
        result
    }

    pub(crate) fn prepare_selected_session(&mut self) {
        let Some(scope) = self.selection().filter(|s| s.revision == self.revision) else { return; };
        if scope.target.session_path.is_some() {
            self.arm_row_open();
        } else if self.draft_start().is_none() {
            let route = scope.route.clone();
            if let Err(error) = self.arm_draft_start(route) { self.error = Some(error); }
        }
    }

    fn draft_start(&self) -> Option<&DraftStart> {
        self.draft_starts.get(self.route()?)
    }

    pub(super) fn prepared_draft(&self) -> Option<&PreparedDraft> {
        match self.draft_start()? {
            DraftStart::Prepared(draft) if draft.selection == self.revision => Some(draft),
            _ => None,
        }
    }

    pub(super) fn draft_start_armed(&self) -> bool {
        match self.draft_start() {
            Some(DraftStart::Armed(revision)) => *revision == self.revision,
            Some(DraftStart::Parked) => self.session_path().is_none(),
            _ => false,
        }
    }

    pub(super) fn draft_start_allows_send(&self) -> bool {
        matches!(self.draft_start(), None | Some(DraftStart::Retry | DraftStart::Unknown))
            || self.prepared_draft().is_some()
    }

    pub(crate) fn draft_start_pending(&self) -> bool {
        matches!(self.draft_start(), Some(DraftStart::Pending(_)))
    }

    // A confirmed Start keeps the unallocated wire target until Send binds it.
    pub(crate) fn prepared_target(&self) -> Option<&ConversationTarget> {
        self.prepared_draft()?;
        Some(&self.selection()?.target)
    }

    pub(crate) fn prepared_backend_id(&self) -> Option<&str> {
        Some(self.prepared_draft()?.backend.as_str())
    }

    pub(super) fn prepared_mode_backend(&self) -> Option<(&str, u64)> {
        let draft = self.prepared_draft()?;
        if !self.runtime_status.as_ref()?.active { return None; }
        Some((&draft.backend, draft.revision?))
    }

    pub(crate) fn can_retry_draft_start(&self) -> bool {
        self.available() && self.interactive && !self.hold_host_selection && !self.runtime_rpc_in_flight()
            && self.admission.attempt.is_none() && matches!(self.draft_start(), Some(DraftStart::Retry | DraftStart::Unknown))
    }

    pub(crate) fn retry_draft_start(&mut self) -> Result<(), &'static str> {
        if !self.can_retry_draft_start() { return Err("draft startup unavailable"); }
        let route = self.route().unwrap().to_owned();
        self.select_new_draft(&route)
    }

    fn arm_draft_start(&mut self, route: String) -> Result<(), &'static str> {
        self.error = None;
        self.draft_starts.insert(route, DraftStart::Armed(self.revision));
        // A new selection reads both gates on its ACK. Start itself needs only
        // Trust; a click on the already selected draft can reread it here.
        if self.selected_on_host() { self.read_missing_trust()?; }
        Ok(())
    }

    // Consume a single explicit intent once the actual selection and trust
    // receipts land. A rejected request returns to a manual, not armed, state.
    pub(crate) fn advance_draft_start(&mut self) -> bool {
        if !self.selected_on_host() || !self.trusted() || self.hold_host_selection
            || self.runtime_rpc_in_flight() || self.trust_pending_for_project() || self.admission.attempt.is_some()
            || !self.draft_start_armed() {
            return false;
        }
        let Some(mode) = self.current_mode() else { return false; };
        let scope = self.selected.clone().unwrap();
        let params = json!({"target": scope.target.wire(scope.revision), "mode": mode.wire()});
        let next = match self.query(Method::ConversationStart, params) {
            Ok(_) => { self.error = None; DraftStart::Pending(scope.revision) }
            Err(error) => { self.error = Some(error); DraftStart::Retry }
        };
        self.draft_starts.insert(scope.route, next);
        true
    }

    pub(super) fn fail_armed_draft_start(&mut self) {
        if self.draft_start_armed() {
            let route = self.route().unwrap().to_owned();
            self.draft_starts.insert(route, DraftStart::Retry);
        }
    }

    pub(super) fn retire_draft_start(&mut self) {
        // A prepared runtime was leased to the old host selection. Drop the
        // visible lease; pending requests still settle on their original route.
        if matches!(self.draft_start(), Some(DraftStart::Armed(_) | DraftStart::Prepared(_))) {
            let route = self.route().unwrap().to_owned();
            self.draft_starts.insert(route, DraftStart::Parked);
        }
    }

    pub(super) fn finish_draft_start(&mut self, scope: &Selection, value: Option<&Value>, current: bool, not_submitted: bool) {
        if !matches!(self.draft_starts.get(&scope.route), Some(DraftStart::Pending(revision)) if *revision == scope.revision) {
            return;
        }
        let next = if !current && !self.closing && self.selection() != Some(scope) {
            // A → B → A may finish the old Start after the new Select. Only
            // the current selection can prepare a lease for the returning draft.
            DraftStart::Parked
        } else if let Some(prepared) = value.and_then(|v| PreparedDraft::from_receipt(scope, v)) {
            if current {
                self.error = None;
                DraftStart::Prepared(prepared)
            } else { DraftStart::Retry }
        } else if not_submitted || value.is_some_and(|v| v["target"] == scope.target.wire(scope.revision) && v["phase"] == "not-sent") {
            if current {
                if value.is_some_and(|v| v["errorCode"] == "project-untrusted") {
                    // The host rechecked trust after the receipt that admitted us.
                    self.set_trust(super::TrustStatus::Unavailable);
                }
                self.error = Some("draft start not completed");
            }
            DraftStart::Retry
        } else {
            if current { self.error = Some("draft start outcome unknown"); }
            DraftStart::Unknown
        };
        self.draft_starts.insert(scope.route.clone(), next);
        if current && self.prepared_draft().is_some() {
            // Status only. No transcript, queue, route or journal promotion.
            self.runtime_status = value.and_then(|v| RuntimeStatus::parse(&v["info"]));
            self.runtime_yolo = value.and_then(|v| v["info"]["yolo"].as_bool());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend_chat::{ReadOnlyOwner, Rc, RefCell};

    #[test]
    fn start_receipt_binds_only_the_current_null_intent_and_projects_status_only() {
        let mut chat = BackendChat::new(Rc::new(RefCell::new(ReadOnlyOwner::new_interactive(1))), "/project".into()).unwrap();
        let route = "local-draft:12345678-1234-4abc-8def-1234567890ab".to_owned();
        let scope = Selection { route: route.clone(), revision: 2, target: ConversationTarget::new_session("/project".into()) };
        chat.revision = scope.revision;
        chat.selected = Some(scope.clone());
        chat.drafts.insert(route.clone(), scope.target.clone());
        let receipt = json!({"phase":"accepted", "target":scope.target.wire(2), "info":{
            "sessionFile":"/sessions/draft.jsonl", "sessionId":"draft-id", "messageCount":0,
            "pendingMessageCount":0, "isStreaming":false, "isCompacting":false,
            "liveState":{"backendId":"backend-a", "sessionPath":"/sessions/draft.jsonl", "cwd":"/project"}}});
        for (pointer, invalid) in [("/target/selectionRevision", json!(1)), ("/target/sessionPath", json!("/sessions/draft.jsonl")),
            ("/info/sessionId", json!("")), ("/info/liveState/backendId", json!("")),
            ("/info/messageCount", json!(1)), ("/info/pendingMessageCount", json!(1)),
            ("/info/isStreaming", json!(true)), ("/info/isCompacting", json!(null)),
            ("/info/liveState/sessionPath", json!("/sessions/other.jsonl")), ("/info/liveState/cwd", json!("/other"))] {
            let mut wrong = receipt.clone();
            *wrong.pointer_mut(pointer).unwrap() = invalid;
            assert!(PreparedDraft::from_receipt(&scope, &wrong).is_none());
        }
        assert!(chat.draft_start_allows_send()); // Cold restored draft has no start intent.
        chat.draft_starts.insert(route.clone(), DraftStart::Pending(2));
        assert!(!chat.draft_start_allows_send());
        assert!(!chat.can_discard_local_draft("/project", &route));
        chat.finish_draft_start(&scope, Some(&receipt), false, false);
        assert_eq!(chat.prepared_backend_id(), None);
        assert!(chat.draft_start_allows_send());
        chat.draft_starts.insert(route.clone(), DraftStart::Pending(2));
        chat.finish_draft_start(&scope, Some(&receipt), true, false);
        assert_eq!(chat.prepared_backend_id(), Some("backend-a"));
        assert_eq!(chat.prepared_target(), Some(&scope.target));
        assert!(chat.draft_start_allows_send());
        assert_eq!(chat.drafts.get(&route), Some(&scope.target));
        assert_eq!(chat.selected.as_ref(), Some(&scope));
        assert!(chat.rows().is_empty());

        chat.draft_starts.insert(route.clone(), DraftStart::Pending(2));
        chat.finish_draft_start(&scope, None, true, true);
        assert!(matches!(chat.draft_starts.get(&route), Some(DraftStart::Retry)));
        assert!(!chat.advance_draft_start());
        chat.draft_starts.insert(route.clone(), DraftStart::Pending(2));
        chat.finish_draft_start(&scope, None, true, false);
        assert!(matches!(chat.draft_starts.get(&route), Some(DraftStart::Unknown)));
        assert!(chat.draft_start_allows_send());
        assert!(chat.can_discard_local_draft("/project", &route));
        assert!(!chat.advance_draft_start(), "a settled failure never arms a replay");
    }

    #[test]
    fn draft_trust_read_failure_allows_explicit_send_after_gate_refresh() {
        use crate::backend_chat::{history_load_tests::TestWire, ConversationMode, DraftReceipt, OwnerEvent, Response};
        let mut chat = BackendChat::new(Rc::new(RefCell::new(ReadOnlyOwner::new_interactive(1))), "/project".into()).unwrap();
        let wire = TestWire::default();
        chat.history_test_wire = Some(wire.clone());
        let route = "local-draft:12345678-1234-4abc-8def-1234567890ab";
        chat.select_new_draft(route).unwrap();
        let scope = chat.selection().unwrap().clone();
        assert!(chat.draft_start_armed());
        assert!(!chat.advance_draft_start());
        let (method, _, select) = wire.borrow_mut().pop_front().unwrap();
        assert_eq!(method, Method::ConversationSelect);
        let reply = |method, ticket, result| OwnerEvent::Response(Response { id: ticket, ticket, method, result, connection_epoch: 1 });
        chat.handle_event(reply(method, select, Ok(json!({"phase":"accepted", "target":scope.target.wire(scope.revision)}))));
        let (trust_method, _, trust) = wire.borrow_mut().pop_front().unwrap();
        let (policy_method, _, policy) = wire.borrow_mut().pop_front().unwrap();
        assert_eq!((trust_method, policy_method), (Method::TrustGet, Method::PolicyGet));
        assert!(!chat.advance_draft_start());
        chat.handle_event(reply(trust_method, trust, Err("operation-failed".into())));
        assert!(chat.can_retry_draft_start() && chat.pending.contains_key(&policy));
        assert_eq!(chat.error(), Some("project trust read failed"));
        assert!(chat.draft_start_allows_send()); // Send keeps its independent admission gates.
        chat.handle_event(reply(policy_method, policy, Ok(json!({"cwd":"/project","source":"default",
            "rules":{"read":"ask","write":"deny","shell":"deny","network":"deny","external":"deny"}}))));
        assert!(chat.pending.is_empty() && !chat.advance_draft_start());
        assert!(wire.borrow().is_empty());

        assert!(chat.gates_need_retry() && !chat.can_send());
        chat.refresh_gates().unwrap();
        let (method, _, retry) = wire.borrow_mut().pop_front().unwrap();
        assert_eq!(method, Method::TrustGet);
        chat.handle_event(reply(method, retry, Ok(json!({"cwd":"/project","requiresTrust":false,"source":"not-required","decision":"trusted"}))));
        assert!(!chat.advance_draft_start() && wire.borrow().is_empty());
        assert!(chat.can_send());
        assert_eq!(chat.selection(), Some(&scope));
        assert_eq!(chat.drafts.get(route), Some(&scope.target));

        let draft = DraftReceipt { revision: 1, text: "keep this draft".into(), attachment_ids: vec![], reference_ids: vec![] };
        let send = chat.send(route, draft.clone(), ConversationMode::Build).unwrap();
        let (method, params, ticket) = wire.borrow_mut().pop_front().unwrap();
        assert_eq!((method, ticket), (Method::ConversationSend, send));
        assert_eq!(params, json!({"target":scope.target.wire(scope.revision), "message":draft.text, "mode":"build", "kind":"send"}));
        assert_eq!(chat.admission.attempt.as_ref().unwrap().draft, draft);
        assert!(!chat.draft_start_pending() && wire.borrow().is_empty());
    }

    #[test]
    fn owner_fault_retains_start_until_join_marks_the_outcome_unknown() {
        use crate::backend_chat::{OwnerEvent, Pending};
        let mut chat = BackendChat::new(Rc::new(RefCell::new(ReadOnlyOwner::new_interactive(1))), "/project".into()).unwrap();
        let route = "local-draft:12345678-1234-4abc-8def-1234567890ab".to_owned();
        let scope = Selection { route: route.clone(), revision: 2, target: ConversationTarget::new_session("/project".into()) };
        chat.draft_starts.insert(route.clone(), DraftStart::Pending(2));
        chat.pending.insert(1, Pending { method: Method::ConversationStart, scope: Some(scope),
            visibility: 0, anchor: None, explicit_history: false, history_retired: false, runtime_changed: false });
        chat.handle_event(OwnerEvent::Fault { epoch: 1, code: "fault" });
        assert!(chat.mutation_pending());
        assert!(matches!(chat.draft_starts.get(&route), Some(DraftStart::Pending(2))));
        chat.handle_event(OwnerEvent::Closed { epoch: 1 });
        assert!(!chat.mutation_pending());
        assert!(matches!(chat.draft_starts.get(&route), Some(DraftStart::Unknown)));
    }
}
