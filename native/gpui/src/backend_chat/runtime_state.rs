//! Adopt scoped runtime samples from State or the verified Resume receipt.
use super::{BackendChat, BackendEvent, Pending, PreDispatchRejection, Response, RuntimeStatus,
    STATE_READ_FAILED, TurnHistoryRefresh, Value, live_source, positive_idle, resume_backend};

#[derive(PartialEq, Eq)]
enum Hydration { Applied, NewerLive, Rejected }

impl BackendChat {
    pub(crate) fn saved_runtime_active(&self) -> bool {
        // A pinned producer may still be in the Bridge's background pool.
        self.expected_resume_backend.is_none() && self.live.as_ref().is_some_and(|source| source.active)
    }

    /// Only the owner-correlated, current State ticket reaches this path.
    pub(super) fn receive_runtime_state(&mut self, runtime_changed: bool, ticket: u64, result: Result<Value, String>) {
        self.state_ticket = None;
        let read_failed = result.is_err();
        if read_failed {
            self.error.get_or_insert(STATE_READ_FAILED);
            // A settled read failure says nothing about the pinned runtime.
            if self.live.as_ref().is_some_and(|source| self.expected_resume_backend.as_deref()
                .is_none_or(|expected| expected == source.backend.as_str())) { return; }
        }
        let valid = result.ok().filter(|value| {
            let backend = value["liveState"]["backendId"].as_str();
            self.expected_resume_backend.as_deref().is_none_or(|expected| backend == Some(expected)
                && self.selected.as_ref().is_some_and(|scope| value["sessionId"].as_str() == scope.target.session_id.as_deref()))
                && (!runtime_changed || self.live.as_ref().is_some_and(|old| backend == Some(old.backend.as_str())))
        });
        self.runtime_absent = self.expected_resume_backend.is_none() && !runtime_changed
            && !self.resume_pending() && valid.as_ref().is_some_and(Value::is_null);
        if !valid.as_ref().is_some_and(|info| self.adopt_runtime_info(info, ticket, !runtime_changed, false)) && !runtime_changed {
            // Only the explicit scoped null above proves runtime absence.
            if self.runtime_absent && self.error == Some(STATE_READ_FAILED) { self.error = None; }
            self.streaming = None;
            self.live = None;
            self.runtime_status = None;
            self.invalidate_idle();
            self.queue.unavailable();
        }
        if !read_failed { self.refresh_settled_history(); }
    }

    /// Correlated Resume outcome. The accepted info is the same SDK sample
    /// prepared and verified by Node for this activation, never a State reply.
    pub(super) fn receive_runtime_resume(&mut self, pending: &Pending, response: &Response,
        pre_dispatch: Option<PreDispatchRejection>) -> Option<BackendEvent>
    {
        let scope = pending.scope.as_ref()?;
        if self.current(pending) {
            let value = response.result.as_ref().ok().filter(|v| v["target"] == scope.target.wire(scope.revision));
            if let Some((value, backend)) = value.and_then(|v| Some((v, resume_backend(scope, v)?))) {
                let info = &value["info"];
                if self.resume_info_complete(info, &backend)
                    && self.adopt_runtime_info(info, response.ticket, true, true)
                {
                    // Retire only State's display permission. Its actual owner
                    // and pending entry still await their original settlement.
                    self.state_ticket = None;
                    self.refresh_settled_history();
                } else {
                    let _ = self.queue.observe_info(&scope.target, &backend, info);
                    self.expected_resume_backend = Some(backend);
                    self.refresh_state_now();
                }
            } else {
                self.error = Some(if pre_dispatch == Some(PreDispatchRejection::Busy) {
                    "resume not submitted: backend busy"
                } else if value.is_some_and(|v| v["phase"] == "not-sent") {
                    "resume rejected before activation"
                } else {
                    "resume outcome unconfirmed"
                });
                // Resample state without replaying activation.
                self.refresh_state_now();
            }
        }
        Some(BackendEvent::Changed)
    }

    fn resume_info_complete(&self, info: &Value, backend: &str) -> bool {
        let Some(source) = live_source(&info["liveState"]) else { return false; };
        let queue = &info["queuedMessages"];
        let queue_scope = &queue["queueScope"];
        let live = &info["liveState"];
        // Compare only real source and revision facts. An independently
        // observed replacement or newer lifecycle keeps the original State path.
        self.expected_resume_backend.as_deref().is_none_or(|expected| expected == backend)
            && self.live.as_ref().is_none_or(|old| old.backend == backend && old.revision <= source.revision)
            && self.early_lifecycle.as_ref().is_none_or(|(path, observed, _)|
                live["sessionPath"].as_str() != Some(path.as_str())
                    || (observed.backend == backend && observed.revision <= source.revision))
            && RuntimeStatus::parse(info).is_some() && live["events"].is_array()
            && info["isCompacting"].is_boolean() && info["pendingMessageCount"].as_u64().is_some()
            && super::queue_projection::summaries(queue).is_some()
            && live_source(queue_scope).is_some_and(|queue| queue.backend == backend)
            && queue_scope["cwd"] == live["cwd"] && queue_scope["sessionPath"] == live["sessionPath"]
    }

    fn adopt_runtime_info(&mut self, info: &Value, ticket: u64, may_confirm_idle: bool, from_resume: bool) -> bool {
        match self.hydrate_runtime_info(info, true, from_resume) {
            Hydration::Applied => {}
            // The current scoped State still owns the controls. A newer text delta
            // keeps its transcript, lifecycle and queue, including just after Send.
            Hydration::NewerLive if !from_resume && !may_confirm_idle => {
                self.adopt_runtime_controls(info, false);
                return true;
            }
            _ => return false,
        }
        self.adopt_runtime_controls(info, from_resume);
        if self.error == Some(STATE_READ_FAILED) { self.error = None; }
        self.runtime_absent = false;
        self.accept_metrics(&info["nativeControls"]["metrics"]);
        if let Some(revision) = self.project_queue_info(info) {
            // Use the actual correlation ticket that sampled SessionInfo.
            self.reconcile_queue_mutation(ticket, revision);
        }
        self.expected_resume_backend = None;
        if may_confirm_idle && self.streaming == Some(false) && positive_idle(info) {
            self.idle_confirmed = true;
        }
        true
    }

    fn adopt_runtime_controls(&mut self, info: &Value, from_resume: bool) {
        // Only these scoped receipts establish activation. A complete accepted
        // Resume also proves the active lease through Bridge's activation path.
        let source = self.live.as_mut().unwrap();
        source.active = from_resume || info["nativeControls"]["active"].as_bool().unwrap_or(source.active);
        if !source.active { self.invalidate_idle(); }
        // Resume bypasses the usual State admission-time idle invalidation.
        if from_resume { self.idle_confirmed = false; }
        self.runtime_status = RuntimeStatus::parse(info);
        if from_resume && let Some((read, _)) = self.mode_ticket.as_ref()
            && let Some(pending) = self.pending.get_mut(read) {
            // Retire the older mode projection, keeping its actual wire flight.
            pending.runtime_changed = true;
        }
        if from_resume && !self.mode_change_pending() {
            // This exact activation receipt carries Node's confirmed branch mode.
            // Drop any former display value before reusing the status parser.
            self.runtime_mode = None;
            self.runtime_mode = self.status_mode();
        }
        if (self.runtime_mode.is_none() || self.runtime_yolo.is_none()) && self.mode_ticket.is_none() {
            // YOLO still uses the existing exact-backend P4 receipt; no SDK read.
            if let Err(error) = self.read_runtime_mode() { self.error.get_or_insert(error); }
        }
    }

    pub(super) fn hydrate(&mut self, value: &Value, observe_streaming: bool) -> bool {
        self.hydrate_runtime_info(value, observe_streaming, false) == Hydration::Applied
    }

    fn hydrate_runtime_info(&mut self, value: &Value, observe_streaming: bool, require_projection: bool) -> Hydration {
        if !self.selected_on_host() { return Hydration::Rejected; }
        let scope = self.selected.as_ref().unwrap();
        if !scope.target.matches_snapshot(value) || value["sessionId"].as_str() != scope.target.session_id.as_deref() { return Hydration::Rejected; }
        let Some(mut source) = live_source(&value["liveState"]) else { return Hydration::Rejected; };
        let Some(running) = value["isStreaming"].as_bool() else { return Hydration::Rejected; };
        if let Some(old) = &self.live {
            if old.backend == source.backend && old.revision > source.revision { return Hydration::NewerLive; }
            if old.backend != source.backend && !observe_streaming { return Hydration::Rejected; }
        }
        let Some(browser) = self.history.get_mut(&scope.route) else { return Hydration::Rejected; };
        let projected = browser.project_state(self.epoch, scope.revision, value, self.history_executor.is_some()).is_ok();
        if !projected && (require_projection || !observe_streaming || !value["liveState"]["events"].is_array()) { return Hydration::Rejected; }
        // A scoped State can still report lifecycle when a cached transcript
        // keeps its own HistoryLive producer fence.
        let previous = self.live.as_ref().filter(|old| old.backend == source.backend);
        source.compacting_since = previous.and_then(|old| old.compacting_since);
        if let Some(old) = previous.filter(|old| old.revision == source.revision) {
            // Lifecycle events win over a racing snapshot of the same revision.
            source.lifecycle = old.lifecycle;
        } else if observe_streaming && let Some(compacting) = value["isCompacting"].as_bool() {
            source.set_compacting(compacting);
        }
        if observe_streaming {
            self.streaming = Some(source.lifecycle.unwrap_or(running));
            if running || value["isCompacting"].as_bool() == Some(true) {
                self.turn_history_refresh = TurnHistoryRefresh::Needed;
            }
        }
        if self.early_lifecycle.as_ref().is_some_and(|(path, early, _)|
            Some(path.as_str()) == scope.target.session_path.as_deref() && early.backend == source.backend) {
            let (_, early, running) = self.early_lifecycle.take().unwrap();
            if early.revision >= source.revision {
                source = early;
                self.streaming = Some(running);
            }
        }
        let replaced = self.live.as_ref().is_none_or(|old| old.backend != source.backend);
        let changed = replaced || self.live.as_ref().is_some_and(|old| old.revision != source.revision);
        if replaced || self.streaming == Some(false) { self.last_reply_at = None; }
        if replaced {
            if self.live.is_some() { self.send_previews = Default::default(); }
            self.runtime_status = None;
            self.invalidate_idle();
        }
        else if let Some(old) = &self.live { source.active = old.active; }
        self.live = Some(source);
        if changed { self.mark_runtime_changed(); }
        Hydration::Applied
    }
}

#[cfg(test)]
mod tests {
    use super::super::*;

    fn selected_chat() -> (BackendChat, Selection, history_load_tests::TestWire) {
        let owner = Rc::new(RefCell::new(ReadOnlyOwner::new_interactive(1)));
        let mut chat = BackendChat::new(owner, "/work".into()).unwrap();
        let scope = Selection { route: "a".into(), revision: 1, target: ConversationTarget {
            cwd: "/work".into(), session_path: Some("/sdk/a.jsonl".into()), session_id: Some("a".into()),
        } };
        chat.revision = scope.revision;
        chat.selected = Some(scope.clone());
        chat.admission.selected = true;
        chat.set_trust(TrustStatus::Trusted);
        chat.admission.policy_ready = true;
        let wire = history_load_tests::TestWire::default();
        chat.history_test_wire = Some(wire.clone());
        chat.history.insert(scope.route.clone(), HistoryLive::new(scope.target.history_target().unwrap(), 1, 1).unwrap());
        (chat, scope, wire)
    }

    fn info() -> Value {
        json!({"sessionFile":"/sdk/a.jsonl","sessionId":"a","isStreaming":false,"isCompacting":false,
            "pendingMessageCount":0,"nativeControls":{"active":true,"mode":"build","thinking":"off","levels":["off"],
                "selected":{"provider":"p","id":"m","transport":"api"}},
            "queuedMessages":{"queueScope":{"backendId":"backend-1","cwd":"/work","sessionPath":"/sdk/a.jsonl","revision":4},
                "steering":[],"followUp":[],"nativeFollowUpCount":0},
            "liveState":{"backendId":"backend-1","cwd":"/work","sessionPath":"/sdk/a.jsonl","revision":2,"events":[]}})
    }

    fn reply(ticket: u64, method: Method, value: Value) -> OwnerEvent {
        OwnerEvent::Response(Response { connection_epoch: 1, id: ticket, ticket, method, result: Ok(value) })
    }

    #[test]
    fn explicit_resume_passes_held_state_and_retires_its_runtime_sample() {
        for state_before_resume in [true, false] {
            let (mut chat, scope, wire) = selected_chat();
            let held = chat.refresh_state().unwrap();
            wire.borrow_mut().clear();
            chat.arm_row_open();
            assert!(chat.advance_row_open(), "an accepted row click advances past a held display State");
            let resume = wire.borrow().iter().find(|(method, _, _)| *method == Method::ConversationResume).unwrap().2;
            assert!(!chat.advance_row_open(), "one explicit click submits one Resume");
            assert!(chat.pending.contains_key(&held));
            if state_before_resume { chat.handle_event(reply(held, Method::State, Value::Null)); }
            assert!(!chat.runtime_absent);
            let snapshot = info();
            chat.handle_event(reply(resume, Method::ConversationResume,
                json!({"phase":"accepted","target":scope.target.wire(scope.revision),"info":snapshot})));
            if !state_before_resume { chat.handle_event(reply(held, Method::State, Value::Null)); }
            assert!(chat.saved_runtime_active());
            assert_eq!(chat.current_mode(), Some(ConversationMode::Build));
            assert!(!chat.runtime_absent && chat.idle_confirmed);
            assert!(!chat.pending.contains_key(&held) && !chat.pending.contains_key(&resume));
            assert!(wire.borrow().iter().all(|(method, _, _)| *method != Method::State));
        }
    }

    #[test]
    fn explicit_resume_keeps_real_mutation_and_retired_selection_tickets() {
        for method in [Method::ConversationStart, Method::ConversationSend,
            Method::ConversationResume, Method::ConversationAbort] {
            let (mut chat, scope, wire) = selected_chat();
            let held = chat.refresh_state().unwrap();
            let mutation = chat.next_ticket().unwrap();
            chat.pending.insert(mutation, Pending { method, scope: Some(scope), visibility: chat.visibility,
                anchor: None, explicit_history: false, history_retired: false, runtime_changed: false });
            chat.arm_row_open();
            wire.borrow_mut().clear();
            assert!(!chat.advance_row_open());
            assert!(chat.pending.contains_key(&held) && chat.pending.contains_key(&mutation));
            assert!(wire.borrow().is_empty());
        }

        let (mut chat, scope, wire) = selected_chat();
        let held = chat.refresh_state().unwrap();
        chat.arm_row_open();
        assert!(chat.advance_row_open());
        let resume = wire.borrow().iter().find(|(method, _, _)| *method == Method::ConversationResume).unwrap().2;
        chat.activate(None).unwrap();
        assert!(chat.pending.contains_key(&held) && chat.pending.contains_key(&resume));
        chat.handle_event(reply(resume, Method::ConversationResume,
            json!({"phase":"accepted","target":scope.target.wire(scope.revision),"info":info()})));
        chat.handle_event(reply(held, Method::State, Value::Null));
        assert!(chat.selection().is_none() && chat.live.is_none() && chat.current_mode().is_none());
        assert!(!chat.pending.contains_key(&held) && !chat.pending.contains_key(&resume));
        assert!(!chat.advance_row_open());
    }

    #[test]
    fn resume_adopts_info_without_repeating_state_and_drains_late_state() {
        let (mut chat, scope, wire) = selected_chat();
        let resume = chat.resume().unwrap();
        // A State can really be admitted while Resume is awaiting its receipt.
        let old_rejection = chat.refresh_state().unwrap();
        chat.refresh_state_now();
        let old_state = chat.state_ticket.unwrap();
        assert_eq!(wire.borrow_mut().drain(..).map(|(method, _, ticket)| (method, ticket)).collect::<Vec<_>>(),
            [(Method::ConversationResume, resume), (Method::State, old_rejection), (Method::State, old_state)]);
        let snapshot = info();
        assert!(matches!(chat.handle_event(reply(resume, Method::ConversationResume,
            json!({"phase":"accepted","target":scope.target.wire(scope.revision),"info":snapshot}))), Some(BackendEvent::Changed)));
        assert_eq!(chat.runtime_status, RuntimeStatus::parse(&snapshot));
        assert_eq!(chat.live.as_ref().map(|l| l.backend.as_str()), Some("backend-1"));
        assert_eq!(chat.streaming, Some(false));
        assert!(chat.idle_confirmed && !chat.runtime_absent);
        assert!(chat.expected_resume_backend.is_none() && chat.state_ticket.is_none());
        assert!(wire.borrow().iter().all(|(method, _, _)| *method != Method::State));
        for ticket in [old_rejection, old_state] {
            assert!(chat.pending.get(&ticket).is_some_and(|p| p.method == Method::State));
        }
        assert!(!chat.pending.contains_key(&resume));
        let error = chat.error();
        chat.handle_event(OwnerEvent::Rejected { ticket: old_rejection });
        assert!(!chat.pending.contains_key(&old_rejection));
        assert_eq!(chat.error(), error);

        // Same producer/revision would otherwise pass the runtime-changed fence.
        let mut late = snapshot.clone();
        late["isStreaming"] = json!(true);
        late["nativeControls"]["mode"] = json!("plan");
        assert!(chat.handle_event(reply(old_state, Method::State, late)).is_none());
        assert!(!chat.pending.contains_key(&old_state));
        assert_eq!(chat.streaming, Some(false));
        assert_eq!(chat.runtime_status, RuntimeStatus::parse(&snapshot));
        assert!(chat.idle_confirmed);
        assert!(wire.borrow().iter().all(|(method, _, _)| *method != Method::State));
    }

    #[test]
    fn accepted_resume_mode_survives_the_extra_mode_read_failure() {
        for mode in ["build", "plan"] {
            let (mut chat, scope, wire) = selected_chat();
            let resume = chat.resume().unwrap();
            wire.borrow_mut().clear();
            let mut snapshot = info();
            snapshot["nativeControls"]["mode"] = json!(mode);
            chat.handle_event(reply(resume, Method::ConversationResume,
                json!({"phase":"accepted", "target":scope.target.wire(scope.revision), "info":snapshot})));
            assert!(chat.can_send(), "the accepted Resume already confirms the mode");
            let (method, _, mode_read) = wire.borrow_mut().pop_front().unwrap();
            assert_eq!(method, Method::BusinessRequest);
            assert!(chat.pending.contains_key(&mode_read));
            chat.handle_event(OwnerEvent::Response(Response { connection_epoch:1, id:mode_read,
                ticket:mode_read, method, result:Err("operation-failed".into()) }));
            assert!(chat.can_send() && chat.pending.is_empty());
            assert_eq!(chat.current_mode().unwrap().wire(), mode);
            assert!(chat.runtime_yolo.is_none() && wire.borrow().is_empty());
        }
    }

    #[test]
    fn accepted_resume_mode_survives_a_pre_activation_mode_sample() {
        for (active, mode_before_dispatch) in [(false, false), (true, false), (false, true), (true, true)] {
            let (mut chat, scope, wire) = selected_chat();
            let resume = (!mode_before_dispatch).then(|| chat.resume().unwrap());
            wire.borrow_mut().clear();
            let mut background = info();
            background["nativeControls"]["active"] = json!(false);
            // A real State can sample the background while Resume is in flight.
            let state = chat.refresh_state().unwrap();
            wire.borrow_mut().clear();
            chat.handle_event(reply(state, Method::State, background));
            let (method, params, mode_read) = wire.borrow_mut().pop_front().unwrap();
            let resume = resume.unwrap_or_else(|| chat.resume().unwrap());
            wire.borrow_mut().clear();
            chat.handle_event(reply(resume, Method::ConversationResume,
                json!({"phase":"accepted", "target":scope.target.wire(scope.revision), "info":info()})));
            assert!(chat.can_send() && chat.pending.contains_key(&mode_read));
            chat.handle_event(reply(mode_read, method, json!({"domain":"capabilities", "operation":"mode.get",
                "target":params["target"], "intentRevision":mode_read,
                "payload":{"mode":"plan", "backendId":"backend-1", "active":active, "yolo":false}})));
            assert!(chat.can_send());
            assert_eq!(chat.current_mode(), Some(ConversationMode::Build));
            if mode_before_dispatch {
                // Dispatch retires the former mode ticket through invalidate_idle.
                // Resume may ask for YOLO with its usual new, scoped mode read.
                let (method, _, current) = wire.borrow_mut().pop_front().unwrap();
                assert_ne!(current, mode_read);
                assert!(chat.pending.contains_key(&current) && !chat.pending.contains_key(&mode_read));
                chat.handle_event(OwnerEvent::Response(Response { connection_epoch:1, id:current,
                    ticket:current, method, result:Err("operation-failed".into()) }));
            }
            assert!(chat.pending.is_empty() && chat.can_send());
            assert!(wire.borrow().is_empty());
        }
    }

    #[test]
    fn current_mode_sample_can_update_or_retire_the_activated_runtime() {
        for active in [true, false] {
            let (mut chat, scope, wire) = selected_chat();
            chat.adopt_row(&scope.route, scope.target.clone());
            let resume = chat.resume().unwrap();
            wire.borrow_mut().clear();
            chat.handle_event(reply(resume, Method::ConversationResume,
                json!({"phase":"accepted", "target":scope.target.wire(scope.revision), "info":info()})));
            let (method, params, read) = wire.borrow_mut().pop_front().unwrap();
            chat.handle_event(reply(read, method, json!({"domain":"capabilities", "operation":"mode.get",
                "target":params["target"], "intentRevision":read,
                "payload":{"mode":"plan", "backendId":"backend-1", "active":active, "yolo":false}})));
            if active {
                assert_eq!(chat.current_mode(), Some(ConversationMode::Plan));
                assert!(chat.can_send());
            } else {
                assert!(chat.current_mode().is_none() && !chat.saved_runtime_active() && !chat.can_send());
                assert!(wire.borrow().is_empty(), "inactive metadata never resumes automatically");
                chat.open_session_row(&scope.route).unwrap();
                assert!(chat.advance_row_open());
                assert!(wire.borrow().iter().any(|(method, _, _)| *method == Method::ConversationResume),
                    "a current inactive receipt lets the next explicit row click reactivate");
            }
            assert!(!chat.pending.contains_key(&read));
        }
    }

    #[test]
    fn resume_unknown_mode_and_real_runtime_retirement_stay_unavailable() {
        for retirement in ["unknown", "inactive", "replacement", "scope"] {
            let (mut chat, scope, wire) = selected_chat();
            let resume = chat.resume().unwrap();
            wire.borrow_mut().clear();
            let mut snapshot = info();
            if retirement == "unknown" { snapshot["nativeControls"]["mode"] = Value::Null; }
            chat.handle_event(reply(resume, Method::ConversationResume,
                json!({"phase":"accepted", "target":scope.target.wire(scope.revision), "info":snapshot})));
            let (method, _, read) = wire.borrow_mut().pop_front().unwrap();
            chat.handle_event(OwnerEvent::Response(Response { connection_epoch:1, id:read, ticket:read,
                method, result:Err("operation-failed".into()) }));
            if retirement == "unknown" {
                assert!(chat.current_mode().is_none() && !chat.can_send());
                continue;
            }
            assert!(chat.can_send());
            if retirement == "scope" {
                chat.adopt_row("other", ConversationTarget { cwd:"/work".into(),
                    session_path:Some("/sdk/other.jsonl".into()), session_id:Some("other".into()) });
                chat.open_session_row("other").unwrap();
            } else {
                let state = chat.refresh_state().unwrap();
                let mut retired = info();
                if retirement == "inactive" { retired["nativeControls"]["active"] = json!(false); }
                else {
                    retired["liveState"]["backendId"] = json!("backend-2");
                    retired["queuedMessages"]["queueScope"]["backendId"] = json!("backend-2");
                }
                chat.handle_event(reply(state, Method::State, retired));
            }
            assert!(chat.current_mode().is_none() && !chat.can_send(), "{retirement}");
        }
    }

    #[test]
    fn draft_start_follows_the_latest_uuid_without_borrowing_a_retired_lease() {
        let (mut chat, _, wire) = selected_chat();
        let a = "local-draft:12345678-1234-4abc-8def-1234567890ab";
        let b = "local-draft:12345678-1234-4abc-8def-1234567890cd";
        let open = |chat: &mut BackendChat, route: &str| {
            chat.select_new_draft(route).unwrap();
            let scope = chat.selection().unwrap();
            let target = scope.target.wire(scope.revision);
            let (method, _, ticket) = wire.borrow_mut().pop_back().unwrap();
            assert_eq!(method, Method::ConversationSelect);
            chat.handle_event(reply(ticket, method, json!({"phase":"accepted","target":target})));
            chat.set_trust(TrustStatus::Trusted);
            target
        };
        let start = |chat: &mut BackendChat| {
            assert!(chat.advance_draft_start());
            assert!(!chat.advance_draft_start());
            let (method, _, ticket) = wire.borrow_mut().pop_back().unwrap();
            assert_eq!(method, Method::ConversationStart);
            ticket
        };
        let prepared = |ticket, target: Value| {
            let mut sample = info();
            sample["messageCount"] = json!(0);
            reply(ticket, Method::ConversationStart, json!({"phase":"accepted", "target":target, "info":sample}))
        };
        let first = open(&mut chat, a);
        let old = start(&mut chat);
        let other = open(&mut chat, b);
        let second = start(&mut chat); // A still owns its original ticket.
        let latest = open(&mut chat, a);
        assert!(!chat.advance_draft_start());
        chat.handle_event(prepared(old, first));
        assert!(chat.prepared_backend_id().is_none());
        let current = start(&mut chat);
        chat.handle_event(prepared(second, other));
        assert!(chat.draft_start_pending());
        chat.handle_event(prepared(current, latest));
        chat.select_new_draft(a).unwrap();
        assert_eq!(chat.prepared_backend_id(), Some("backend-1"));
        assert!(!chat.advance_draft_start());
        assert!(wire.borrow().iter().all(|(m, ..)| matches!(m, Method::TrustGet | Method::PolicyGet)));
    }

    #[test]
    fn prepared_draft_switches_use_start_and_setter_receipts_before_the_first_send() {
        let (mut chat, _, wire) = selected_chat();
        let route = "local-draft:12345678-1234-4abc-8def-1234567890ab";
        chat.select_new_draft(route).unwrap();
        let scope = chat.selection().unwrap().clone();
        let target = scope.target.wire(scope.revision);
        let (method, _, select) = wire.borrow_mut().pop_front().unwrap();
        chat.handle_event(reply(select, method, json!({"phase":"accepted","target":target})));
        chat.set_trust(TrustStatus::Trusted);
        chat.admission.policy_ready = true;
        assert!(chat.advance_draft_start());
        assert!(chat.current_yolo().is_none() && !chat.can_toggle_subagents());
        let (method, _, start) = wire.borrow_mut().pop_back().unwrap();
        assert_eq!(method, Method::ConversationStart);
        let mut sample = info();
        sample["messageCount"] = json!(0);
        sample["yolo"] = json!(false);
        sample["subagentsEnabled"] = json!(false);
        chat.handle_event(reply(start, method, json!({"phase":"accepted","target":target,"info":sample})));
        assert_eq!(chat.slash_mode_backend(), Some(("backend-1", 2)));
        assert_eq!(chat.current_yolo(), Some(false));
        assert!(chat.can_toggle_subagents() && chat.can_send());

        for operation in ["yolo.set", "subagents.set"] {
            let ticket = chat.next_ticket().unwrap();
            let args = if operation == "yolo.set" { pion_native_dev::p4_capabilities::yolo_set_args("backend-1", true) }
                else { json!({"expectedBackendId":"backend-1","enabled":true}) };
            let mut params = json!({"domain":"capabilities","operation":operation,"intentRevision":ticket,"target":target,"args":args});
            assert!(chat.workbench_request_admitted(&BusinessRequest { ticket, method:Method::BusinessRequest, params:params.clone() }));
            assert!(!chat.can_send() && !chat.can_toggle_subagents());
            assert_eq!(chat.switch_preview(), Some(if operation == "yolo.set" {
                SwitchPreview::Yolo(true)
            } else { SwitchPreview::Subagents(true) }));
            assert_eq!(chat.status_mode(), Some(ConversationMode::Build));
            params.as_object_mut().unwrap().remove("args");
            params["payload"] = json!({"backendId":"backend-1","active":true,"mode":null,"yolo":true,
                "subagents":operation == "subagents.set"});
            chat.handle_event(reply(ticket, Method::BusinessRequest, params));
            assert_eq!(chat.switch_preview(), None);
            assert_eq!(chat.current_yolo(), Some(true));
            assert_eq!(chat.status_subagents(), Some(operation == "subagents.set"));
            assert!(chat.can_send());
        }
        assert_eq!(chat.selection(), Some(&scope));
        assert!(chat.session_path().is_none() && chat.live.is_none() && !chat.panel_active());

        chat.choose_draft_mode(&scope, ConversationMode::Plan).unwrap();
        assert_eq!(chat.current_yolo(), Some(true));
        assert!(!chat.can_toggle_subagents());
        assert_eq!(chat.status_subagents(), Some(false));
        let draft = DraftReceipt { revision: 1, text: "first".into(), attachment_ids: vec![], reference_ids: vec![] };
        let send = chat.send(route, draft, ConversationMode::Plan).unwrap();
        chat.handle_event(reply(send, Method::ConversationSend,
            json!({"phase":"not-sent","target":target,"errorCode":"model-unavailable"})));
        assert_eq!(chat.current_yolo(), Some(true));
        chat.choose_draft_mode(&scope, ConversationMode::Build).unwrap();
        assert!(chat.can_toggle_subagents());
        assert_eq!(chat.status_subagents(), Some(true));
    }

    #[test]
    fn stale_state_during_plan_set_keeps_the_actual_mutation_pending() {
        let (mut chat, scope, wire) = selected_chat();
        let resume = chat.resume().unwrap();
        chat.handle_event(reply(resume, Method::ConversationResume,
            json!({"phase":"accepted", "target":scope.target.wire(scope.revision), "info":info()})));
        assert!(chat.can_send());
        let ticket = chat.next_ticket().unwrap();
        let request = BusinessRequest { ticket, method:Method::BusinessRequest, params:json!({
            "domain":"capabilities", "operation":"plan.set", "intentRevision":ticket,
            "target":scope.target.wire(scope.revision), "args":{"expectedBackendId":"backend-1", "enabled":true}}) };
        assert!(chat.workbench_request_admitted(&request));
        let state = chat.refresh_state().unwrap();
        chat.handle_event(reply(state, Method::State, info()));
        assert_eq!(chat.switch_preview(), Some(SwitchPreview::Plan(true)));
        assert_eq!(chat.status_mode(), Some(ConversationMode::Build));
        assert!(chat.workbench_plan.contains_key(&ticket));
        assert!(chat.current_mode().is_none() && !chat.can_send());
        wire.borrow_mut().clear();
        chat.handle_event(reply(ticket, Method::BusinessRequest, json!({"domain":"capabilities", "operation":"plan.set",
            "intentRevision":ticket, "target":request.params["target"],
            "payload":{"mode":"plan", "backendId":"backend-1", "active":true, "yolo":false}})));
        assert!(chat.workbench_plan.is_empty() && chat.can_send());
        assert_eq!(chat.current_mode(), Some(ConversationMode::Plan));
        assert!(wire.borrow().is_empty());
    }

    fn with_metrics() -> (BackendChat, Value, history_load_tests::TestWire) {
        let (mut chat, _, wire) = selected_chat();
        let mut sample = info();
        sample["subagentsEnabled"] = json!(false);
        sample["nativeControls"]["levels"] = json!(["off", "high", "max"]);
        sample["nativeControls"]["capacity"] = json!(1000);
        sample["nativeControls"]["metrics"] = json!({"backendId":"backend-1", "cwd":"/work",
            "sessionPath":"/sdk/a.jsonl", "sessionId":"a", "used":800, "sample":9});
        assert!(chat.adopt_runtime_info(&sample, 1, true, true));
        let (method, params, ticket) = wire.borrow_mut().pop_front().unwrap();
        chat.handle_event(reply(ticket, method, json!({"domain":"capabilities", "operation":"mode.get",
            "intentRevision":ticket, "target":params["target"],
            "payload":{"active":true, "backendId":"backend-1", "mode":"build", "yolo":true}})));
        (chat, sample, wire)
    }

    fn push(sequence: u64, channel: &str, value: Value) -> OwnerEvent {
        OwnerEvent::Domain(Incoming::Event { connection_epoch: 1, sequence, channel: channel.into(), value })
    }

    #[test]
    fn newer_session_push_wins_over_a_pending_list_without_switching_the_active_editor() {
        let mut chat = BackendChat::new(Rc::new(RefCell::new(ReadOnlyOwner::new_interactive(1))), "/work".into()).unwrap();
        let current = |revision, name: &str| json!([{"projectCwd":"/work", "path":"/sdk/a.jsonl",
            "id":"a", "name":name, "sidebarRevision":revision}]);
        chat.accept_list(&current(2, "旧标题")).unwrap();
        let selected = chat.selection().unwrap().clone();
        chat.history_test_wire = Some(history_load_tests::TestWire::default());
        let ticket = chat.refresh_list().unwrap();

        let route = "local-draft:12345678-1234-4abc-8def-1234567890ab";
        let other = ConversationTarget { cwd:"/other".into(), session_path:Some("/sdk/b.jsonl".into()), session_id:Some("b".into()) };
        chat.drafts.insert(route.into(), other.clone());
        chat.adopt_row(route, other.clone());
        let background = |revision, name: &str| json!([{"projectCwd":"/other", "path":"/sdk/b.jsonl",
            "id":"b", "mtime":42, "name":name, "sidebarRevision":revision}]);
        chat.handle_event(push(1, "pion:agent-sessions", background(9, "首发标题")));
        chat.handle_event(push(2, "pion:agent-sessions", background(8, "旧预览")));
        chat.handle_event(push(3, "pion:agent-sessions", current(4, "新标题")));
        assert!(chat.has_current_list_request());
        chat.handle_event(reply(ticket, Method::Sessions, current(3, "迟到的列表")));
        assert_eq!(chat.selection(), Some(&selected));
        assert_eq!(chat.catalog.session(&selected.target).unwrap().label, "新标题");
        let saved = chat.catalog.session(&other).unwrap();
        assert_eq!((saved.route.as_str(), saved.label.as_str(), saved.mtime), (route, "首发标题", Some(42.)));
        assert!(chat.registered_session_route(&other).is_none());
        assert!(!chat.has_current_list_request());
    }

    #[test]
    fn session_names_follow_their_own_rows_without_navigating() {
        let (mut chat, _, wire) = with_metrics();
        let selected = chat.selection().unwrap().clone();
        chat.adopt_row(&selected.route, selected.target.clone());
        let name = |sequence, cwd: &str, path: &str, backend: &str| push(sequence, "pion:agent-event",
            json!({"type":"session_info_changed","name":"自动标题","_pionLive":{
                "backendId":backend,"cwd":cwd,"sessionPath":path,"revision":sequence}}));
        chat.handle_event(name(3, "/work", "/sdk/a.jsonl", "backend-1"));
        assert_eq!(chat.catalog.session(&selected.target).unwrap().label, "自动标题");
        chat.handle_event(name(4, "/other", "/sdk/b.jsonl", "backend-2"));
        assert!(wire.borrow().is_empty());
        chat.handle_event(name(5, "/work", "/sdk/b.jsonl", "backend-2"));
        assert_eq!(wire.borrow_mut().pop_front().unwrap().0, Method::Sessions);
        assert_eq!(chat.selection(), Some(&selected));
        assert_eq!(chat.catalog.session(&selected.target).unwrap().label, "自动标题");
    }

    #[test]
    fn send_preview_yields_to_sdk_publication_on_either_side_of_ack() {
        for early in [true, false] {
            let (mut chat, sample, _) = with_metrics();
            let draft = DraftReceipt { revision: 1, text: "hello".into(), attachment_ids: vec![], reference_ids: vec![] };
            let ticket = chat.send("a", draft, ConversationMode::Build).unwrap();
            assert_eq!(chat.send_previews(), &[(ticket, "hello".to_owned())]);
            let ack = reply(ticket, Method::ConversationSend, json!({"phase":"accepted",
                "target":chat.selection().unwrap().target.wire(chat.selection_revision()), "info":sample}));
            let append = push(3, "pion:agent-event", json!({"type":"message_end", "_pionLive":{
                "backendId":"backend-1","cwd":"/work","sessionPath":"/sdk/a.jsonl","revision":3},
                "message":{"role":"user","content":"SDK text","_pionLiveMessageId":"u","_pionNativeEntryId":"sdk-u"}}));
            let events = if early { [append, ack] } else { [ack, append] };
            for (i, event) in events.into_iter().enumerate() {
                chat.handle_event(event);
                chat.reconcile_send_previews();
                assert_eq!(chat.send_previews().is_empty(), early || i == 1);
            }
            let rows = chat.history().unwrap().entries();
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].text, "SDK text");
        }
    }

    #[test]
    fn send_preview_retires_when_live_confirms_a_cold_history_row_in_place() {
        let (mut chat, sample, _) = with_metrics();
        let target = chat.selection().unwrap().target.history_target().unwrap();
        let mut history = HistoryLive::new_windowed(target, 1, 1).unwrap();
        history.domain_state(1, 1, &sample).unwrap();
        let read = history.begin(HistoryAction::Latest, 10).unwrap();
        chat.history.insert("a".into(), history);
        let draft = DraftReceipt { revision: 1, text: "same".into(), attachment_ids: vec![], reference_ids: vec![] };
        chat.send("a", draft, ConversationMode::Build).unwrap();
        let page = |target: &Value| json!({"target":target,"sourceRevision":"r1",
            "page":{"start":0,"end":2,"total":2,"leafId":"new","mode":"build","toolResults":[],
                "entries":[{"type":"message","id":"old","message":{"role":"user","content":"same"}},
                    {"type":"message","id":"new","message":{"role":"user","content":"same"}}]}});
        let history = chat.history.get_mut("a").unwrap();
        assert!(history.receive_preserving(Response { connection_epoch: 1, id: read.ticket, ticket: read.ticket,
            method: read.method, result: Ok(page(&read.params["target"])) }, None));
        let keys = |chat: &BackendChat| {
            let h = chat.history().unwrap();
            h.entries().iter().map(|row| h.render_key(&row.id).unwrap()).collect::<Vec<_>>()
        };
        let before = keys(&chat);
        assert_eq!(before.len(), 2);
        chat.reconcile_send_previews();
        // With no pre-send disk total, a cold page alone cannot identify the new input.
        assert_eq!(chat.send_previews().len(), 1);
        chat.handle_event(push(3, "pion:agent-event", json!({"type":"message_end","_pionLive":{
            "backendId":"backend-1","cwd":"/work","sessionPath":"/sdk/a.jsonl","revision":3},
            "message":{"role":"user","content":"same","_pionLiveMessageId":"u","_pionNativeEntryId":"new"}})));
        chat.reconcile_send_previews();
        assert!(chat.send_previews().is_empty());
        assert_eq!(keys(&chat), before);
        let history = chat.history.get_mut("a").unwrap();
        let refresh = history.begin(HistoryAction::Latest, 11).unwrap();
        assert!(history.receive_preserving(Response { connection_epoch: 1, id: refresh.ticket, ticket: refresh.ticket,
            method: refresh.method, result: Ok(page(&refresh.params["target"])) }, None));
        assert_eq!(keys(&chat), before);
    }

    #[test]
    fn send_previews_count_each_sdk_entry_once_during_identical_sends() {
        let (mut chat, _) = streaming_after_send("same");
        let draft = DraftReceipt { revision: 2, text: "same".into(), attachment_ids: vec![], reference_ids: vec![] };
        let second = chat.send("a", draft, ConversationMode::Build).unwrap();
        assert_eq!(chat.send_previews().len(), 2);
        for (revision, id) in [(4, "one"), (5, "one"), (6, "two")] {
            chat.handle_event(push(revision, "pion:agent-event", json!({"type":"message_end","_pionLive":{
                "backendId":"backend-1","cwd":"/work","sessionPath":"/sdk/a.jsonl","revision":revision},
                "message":{"role":"user","content":"same","timestamp":(revision > 4).then_some(1000),
                    "_pionLiveMessageId":id,"_pionNativeEntryId":id}})));
            chat.reconcile_send_previews();
            assert_eq!(chat.history().unwrap().entries().len() + chat.send_previews().len(), 2);
            if id == "one" { assert_eq!(chat.send_previews(), &[(second, "same".to_owned())]); }
        }
        assert!(chat.send_previews().is_empty());
    }

    #[test]
    fn send_preview_retires_on_failure_diversion_and_switch_and_skips_tab() {
        for (phase, diverted) in [("unknown", ""), ("not-sent", ""), ("accepted", "queued"), ("accepted", "handled")] {
            let (mut chat, sample, _) = with_metrics();
            let draft = DraftReceipt { revision: 1, text: "hello".into(), attachment_ids: vec![], reference_ids: vec![] };
            let ticket = chat.send("a", draft, ConversationMode::Build).unwrap();
            let target = chat.selection().unwrap().target.wire(chat.selection_revision());
            chat.handle_event(reply(ticket, Method::ConversationSend,
                json!({"phase":phase,"target":target,"info":sample,"diverted":diverted})));
            assert!(chat.send_previews().is_empty());
        }
        for queue in [true, false] {
            let (mut chat, _, _) = with_metrics();
            let draft = DraftReceipt { revision: 1, text: "hello".into(), attachment_ids: vec![], reference_ids: vec![] };
            chat.submit("a", draft, ConversationMode::Build, queue).unwrap();
            assert_eq!(chat.send_previews().is_empty(), queue);
            chat.retire_display();
            assert!(chat.send_previews().is_empty());
        }
    }

    fn streaming_after_send(text: &str) -> (BackendChat, history_load_tests::TestWire) {
        let (mut chat, sample, wire) = with_metrics();
        let draft = DraftReceipt { revision: 1, text: text.into(), attachment_ids: vec![], reference_ids: vec![] };
        let send = chat.send("a", draft, ConversationMode::Build).unwrap();
        let (method, params, _) = wire.borrow_mut().pop_front().unwrap();
        chat.handle_event(reply(send, method, json!({"phase":"accepted","target":params["target"],"info":sample})));
        let (method, _, state) = wire.borrow_mut().pop_front().unwrap();
        assert_eq!(method, Method::State);
        chat.handle_event(push(3, "pion:agent-event", json!({"type":"agent_start", "_pionLive":{
            "backendId":"backend-1","cwd":"/work","sessionPath":"/sdk/a.jsonl","revision":3}})));
        chat.handle_event(reply(state, method, sample));
        let (method, params, ticket) = wire.borrow_mut().pop_front().unwrap();
        assert_eq!(params["operation"], "mode.get");
        chat.handle_event(reply(ticket, method, json!({"domain":"capabilities","operation":"mode.get",
            "intentRevision":ticket,"target":params["target"],
            "payload":{"active":true,"backendId":"backend-1","mode":"build","yolo":false}})));
        (chat, wire)
    }

    #[test]
    fn streaming_before_the_post_send_state_keeps_switches_and_thinking_available() {
        let (chat, wire) = streaming_after_send("hello");
        assert_eq!(chat.slash_mode_backend(), Some(("backend-1", 3)));
        assert!(chat.can_stop() && !chat.idle_confirmed);
        assert_eq!(chat.current_yolo(), Some(false));
        assert_eq!(chat.status_subagents(), Some(false));
        assert!(chat.status_can_mode() && chat.can_toggle_subagents() && chat.status_can_think());
        assert!(wire.borrow().is_empty());
    }

    #[test]
    fn context_compaction_follows_the_selected_producer_not_telemetry_or_busy_state() {
        let (mut chat, mut sample, wire) = with_metrics();
        let event = |rev, kind, path: &str| push(rev, "pion:agent-event", json!({
            "type":kind, "_pionLive":{"backendId":"backend-1","cwd":"/work","sessionPath":path,"revision":rev}
        }));
        let path = "/sdk/a.jsonl";
        let normal = chat.occupancy();
        chat.handle_event(event(3, "agent_start", path));
        chat.handle_event(event(4, "compaction_start", "/sdk/b.jsonl"));
        assert_eq!(chat.occupancy(), normal);
        chat.handle_event(event(4, "compaction_start", path));
        let started = chat.occupancy().compacting_since.unwrap();
        assert!(wire.borrow().is_empty());
        sample["liveState"]["revision"] = json!(4);
        sample["isStreaming"] = json!(true);
        chat.handle_event(push(5, "pion:agent-state", sample.clone()));
        chat.handle_event(event(6, "agent_end", path));
        assert_eq!(chat.occupancy().compacting_since, Some(started));
        sample["liveState"]["revision"] = json!(7);
        sample["isCompacting"] = json!(true);
        assert!(chat.hydrate(&sample, true));
        assert_eq!(chat.occupancy().compacting_since, Some(started));
        chat.handle_event(event(8, "compaction_end", path));
        chat.handle_event(event(4, "compaction_start", path));
        assert_eq!(chat.occupancy(), normal);
        let (method, _, ticket) = wire.borrow_mut().pop_front().unwrap();
        assert_eq!(method, Method::State);
        sample["liveState"]["revision"] = json!(8);
        assert!(chat.hydrate(&sample, true));
        assert!(chat.occupancy().compacting_since.is_none());
        sample["isCompacting"] = json!(false);
        sample["nativeControls"]["metrics"]["pending"] = json!(true);
        sample["nativeControls"]["metrics"]["sample"] = json!(10);
        chat.handle_event(reply(ticket, method, sample.clone()));
        assert_eq!(chat.metrics().unwrap()["pending"], true);
        assert!(chat.occupancy().compacting_since.is_none());

        // Returning mid-compaction can deliver a snapshot without the start event.
        sample["liveState"]["revision"] = json!(9);
        sample["isCompacting"] = json!(true);
        assert!(chat.hydrate(&sample, true));
        assert!(chat.occupancy().compacting_since.is_some());
        sample["liveState"]["backendId"] = json!("replacement");
        sample["isCompacting"] = json!(false);
        assert!(chat.hydrate(&sample, true));
        assert!(chat.occupancy().compacting_since.is_none());
    }

    #[test]
    fn switch_preview_reverts_on_failure_and_never_follows_a_new_owner() {
        for (operation, enabled, target) in [
            ("yolo.set", false, SwitchPreview::Yolo(false)),
            ("subagents.set", true, SwitchPreview::Subagents(true)),
        ] {
            let (mut chat, _, _) = with_metrics();
            let scope = chat.selection().unwrap().clone();
            let begin = |chat: &mut BackendChat| {
                let ticket = chat.next_ticket().unwrap();
                assert!(chat.workbench_request_admitted(&BusinessRequest { ticket, method: Method::BusinessRequest, params: json!({
                    "domain":"capabilities", "operation":operation, "intentRevision":ticket,
                    "target":scope.target.wire(scope.revision), "args":{"expectedBackendId":"backend-1","enabled":enabled}
                }) }));
                assert_eq!(chat.switch_preview(), Some(target));
                assert_eq!((chat.status_yolo(), chat.status_subagents()), (Some(true), Some(false)));
                assert!(!chat.can_send());
                ticket
            };
            let ticket = begin(&mut chat);
            chat.handle_event(OwnerEvent::Rejected { ticket });
            assert!(chat.switch_preview().is_none() && chat.can_send());
            let ticket = begin(&mut chat);
            chat.handle_event(OwnerEvent::Response(Response { connection_epoch: 1, id: ticket, ticket,
                method: Method::BusinessRequest, result: Err("failed".into()) }));
            assert!(chat.switch_preview().is_none() && chat.can_send());
            assert_eq!((chat.current_yolo(), chat.status_subagents()), (Some(true), Some(false)));

            let ticket = begin(&mut chat);
            chat.live.as_mut().unwrap().backend = "other".into();
            chat.mark_runtime_changed();
            assert_eq!(chat.switch_preview(), None);
            chat.handle_event(reply(ticket, Method::BusinessRequest, json!({"domain":"capabilities",
                "operation":operation,"intentRevision":ticket,"target":scope.target.wire(scope.revision),
                "payload":{"backendId":"backend-1","active":true,"mode":"build","yolo":false,"subagents":true}})));
            assert_eq!((chat.status_yolo(), chat.status_subagents()), (Some(true), Some(false)));
        }
    }

    #[test]
    fn switch_preview_leaves_with_the_session_even_if_success_arrives_late() {
        let (mut chat, _, _) = with_metrics();
        let scope = chat.selection().unwrap();
        let target = scope.target.wire(scope.revision);
        let ticket = chat.next_ticket().unwrap();
        let mut params = json!({"domain":"capabilities", "operation":"yolo.set", "intentRevision":ticket,
            "target":target, "args":{"expectedBackendId":"backend-1","enabled":false}});
        assert!(chat.workbench_request_admitted(&BusinessRequest { ticket, method:Method::BusinessRequest, params:params.clone() }));
        assert_eq!(chat.switch_preview(), Some(SwitchPreview::Yolo(false)));
        let next = "local-draft:12345678-1234-4abc-8def-1234567890cd";
        chat.select_new_draft(next).unwrap();
        assert!(chat.switch_preview().is_none() && chat.workbench_plan.contains_key(&ticket));
        params.as_object_mut().unwrap().remove("args");
        params["payload"] = json!({"backendId":"backend-1","active":true,"mode":"build","yolo":false});
        chat.handle_event(reply(ticket, Method::BusinessRequest, params));
        assert_eq!(chat.route(), Some(next));
        assert!(chat.workbench_plan.is_empty() && chat.status_yolo().is_none());
    }

    #[test]
    fn switch_hint_keeps_the_confirmed_picker_and_meter_until_state_arrives() {
        let (mut chat, mut sample, wire) = with_metrics();
        let model = chat.status_model().unwrap().to_owned();
        let usage = chat.occupancy();
        sample["liveState"]["revision"] = json!(3);
        sample["nativeControls"]["mode"] = json!("plan");
        sample["subagentsEnabled"] = json!(true);
        chat.handle_event(push(3, "pion:agent-state", sample));
        assert_eq!(chat.status_model(), Some(model.as_str()));
        assert_eq!(chat.status_thinking(), Some("off"));
        assert_eq!(chat.occupancy(), usage);
        assert_eq!(wire.borrow_mut().pop_front().unwrap().0, Method::State);
    }

    #[test]
    fn model_hints_keep_mode_switches_and_metrics_until_the_latest_sample() {
        let (mut chat, mut sample, wire) = with_metrics();
        let context = chat.occupancy();
        let hint = |revision, kind| push(revision, "pion:agent-event", json!({"type":"entry_appended",
            "entry":{"type":kind}, "_pionLive":{"backendId":"backend-1", "cwd":"/work",
                "sessionPath":"/sdk/a.jsonl", "revision":revision}}));
        let check = |chat: &BackendChat| {
            assert_eq!(chat.status_mode(), Some(ConversationMode::Build));
            assert_eq!(chat.status_yolo(), Some(true));
            assert_eq!(chat.status_subagents(), Some(false));
            assert!(chat.status_can_mode() && chat.can_toggle_subagents() && chat.can_send());
            assert_eq!(chat.metrics().unwrap()["sample"], 9);
            assert_eq!(chat.occupancy(), context);
        };
        check(&chat);
        chat.handle_event(hint(3, "thinking_level_change"));
        check(&chat);
        let (method, _, first) = wire.borrow_mut().pop_front().unwrap();
        assert_eq!(method, Method::State);
        chat.handle_event(hint(4, "model_change"));
        chat.handle_event(hint(5, "thinking_level_change"));
        assert!(wire.borrow().is_empty(), "coalesce while the first read drains");
        sample["liveState"]["revision"] = json!(3);
        sample["nativeControls"]["thinking"] = json!("high");
        chat.handle_event(reply(first, method, sample.clone()));
        check(&chat);
        let (method, _, last) = wire.borrow_mut().pop_front().unwrap();
        assert_eq!(chat.status_thinking(), Some("off"));
        sample["liveState"]["revision"] = json!(5);
        sample["nativeControls"]["thinking"] = json!("max");
        chat.handle_event(reply(last, method, sample.clone()));
        check(&chat);
        assert_eq!(chat.status_thinking(), Some("max"));
        chat.handle_event(hint(5, "thinking_level_change"));
        assert!(wire.borrow().is_empty(), "no duplicate hint or extra mode.get");
        assert!(!chat.has_display_history_refresh());
        sample["liveState"]["revision"] = json!(6);
        sample["nativeControls"]["thinking"] = json!("high");
        chat.handle_event(push(6, "pion:agent-state", sample));
        check(&chat);
        let (method, _, ticket) = wire.borrow_mut().pop_front().unwrap();
        assert_eq!(method, Method::State);
        chat.handle_event(OwnerEvent::Rejected { ticket });
        check(&chat);
        assert!(wire.borrow().is_empty());
    }

    #[test]
    fn leaving_the_running_list_keeps_metrics_until_scoped_runtime_retirement() {
        let (mut chat, mut sample, wire) = with_metrics();
        let channel = "pion:agent-running-sessions";
        chat.handle_event(push(1, channel, json!(["/sdk/a.jsonl"])));
        chat.handle_event(push(2, channel, json!([])));
        assert_eq!(chat.metrics(), Some(&sample["nativeControls"]["metrics"]));
        assert_eq!(chat.status_yolo(), Some(true));
        let (method, _, ticket) = wire.borrow_mut().pop_front().unwrap();
        assert_eq!(method, Method::State);
        let mut newer = sample["nativeControls"]["metrics"].clone();
        newer["sample"] = json!(10);
        chat.handle_event(push(3, "pion:agent-run-telemetry", newer.clone()));
        chat.handle_event(reply(ticket, method, sample.clone()));
        assert_eq!(chat.metrics(), Some(&newer));
        assert!(wire.borrow().is_empty());
        let next = chat.refresh_state().unwrap();
        sample["liveState"]["backendId"] = json!("replacement");
        chat.handle_event(reply(next, Method::State, sample));
        assert!(chat.metrics().is_none() && chat.status_yolo().is_none());
    }

    #[test]
    fn settled_state_read_failure_keeps_confirmed_mode_and_input() {
        for running in [false, true] {
            for rejected in [false, true] {
                let (mut chat, _, wire) = selected_chat();
                let mut snapshot = info();
                snapshot["isStreaming"] = json!(running);
                assert!(chat.adopt_runtime_info(&snapshot, 1, true, false));
                let (method, params, mode) = wire.borrow_mut().pop_front().unwrap();
                assert_eq!(method, Method::BusinessRequest);
                chat.handle_event(reply(mode, method, json!({"domain":"capabilities", "operation":"mode.get",
                    "target":params["target"], "intentRevision":mode,
                    "payload":{"mode":"build", "backendId":"backend-1", "active":true, "yolo":false}})));
                assert!(chat.can_send());
                let ticket = chat.refresh_state().unwrap();
                assert!(chat.can_send(), "display sampling keeps the exact producer's mode");
                assert!(!chat.idle_confirmed);
                let issued = chat.tickets.get();
                let response = if rejected { OwnerEvent::Rejected { ticket } } else {
                    OwnerEvent::Response(Response { connection_epoch: 1, id: ticket, ticket,
                        method: Method::State, result: Err("operation-failed".into()) })
                };
                chat.handle_event(response);
                assert!(chat.state_ticket.is_none() && chat.pending.is_empty());
                assert_eq!(chat.tickets.get(), issued, "settled failure never retries");
                assert_eq!(wire.borrow().len(), 1);
                assert!(chat.can_send() && chat.saved_runtime_active());
                assert_eq!(chat.can_stop(), running);
                assert_eq!(chat.runtime_yolo, Some(false));
                assert!(!chat.idle_confirmed && !chat.runtime_absent);

                // An actual lease change still retires the formerly confirmed mode.
                let next = chat.refresh_state().unwrap();
                snapshot["nativeControls"]["active"] = json!(false);
                chat.handle_event(reply(next, Method::State, snapshot));
                assert!(!chat.saved_runtime_active() && !chat.can_send());
                assert!(chat.runtime_mode.is_none() && chat.runtime_yolo.is_none());
                assert_eq!(chat.can_stop(), running);
            }
        }
    }

    #[test]
    fn explicit_row_click_does_not_wait_for_cached_mode_read() {
        let (mut chat, scope, wire) = selected_chat();
        chat.adopt_row(&scope.route, scope.target.clone());
        assert!(chat.adopt_runtime_info(&info(), 1, true, false));
        let (read_method, _, old_read) = wire.borrow_mut().pop_front().unwrap();
        assert_eq!(read_method, Method::BusinessRequest);
        chat.open_session_row(&scope.route).unwrap();
        assert!(chat.advance_row_open(), "an explicit click proceeds while the cache read is in flight");
        let (method, params, resume) = wire.borrow_mut().pop_front().unwrap();
        assert_eq!(method, Method::ConversationResume);
        assert!(chat.pending.contains_key(&old_read), "the actual cache request retains ownership");
        chat.handle_event(reply(resume, method, json!({"phase":"accepted",
            "target":params["target"], "info":info()})));
        assert!(chat.can_send());
        chat.handle_event(reply(old_read, read_method, json!({"domain":"capabilities", "operation":"mode.get",
            "target":scope.target.wire(scope.revision), "intentRevision":old_read,
            "payload":{"mode":"plan", "backendId":"backend-1", "active":true, "yolo":false}})));
        assert!(!chat.pending.contains_key(&old_read));
        assert_eq!(chat.current_mode(), Some(ConversationMode::Build));
        assert!(chat.can_send());
        let (method, params, current_read) = wire.borrow_mut().pop_front().unwrap();
        chat.handle_event(reply(current_read, method, json!({"domain":"capabilities", "operation":"mode.get",
            "target":params["target"], "intentRevision":current_read,
            "payload":{"mode":"build", "backendId":"backend-1", "active":true, "yolo":false}})));
        assert!(chat.pending.is_empty());
    }

    #[test]
    fn explicit_row_click_reobserves_missing_mode_on_the_same_runtime() {
        for empty_cache in [false, true] {
        let (mut chat, scope, wire) = selected_chat();
        chat.adopt_row(&scope.route, scope.target.clone());
        assert!(chat.adopt_runtime_info(&info(), 1, true, false));
        let (method, _, failed) = wire.borrow_mut().pop_front().unwrap();
        assert_eq!(method, Method::BusinessRequest);
        assert!(!chat.can_send() && chat.saved_runtime_active());
        assert!(wire.borrow().is_empty(), "passive state adoption leaves the original mode read in flight");
        if empty_cache {
            chat.handle_event(reply(failed, method, json!({"domain":"capabilities", "operation":"mode.get",
                "target":scope.target.wire(scope.revision), "intentRevision":failed,
                "payload":{"mode":null, "backendId":"backend-1", "active":true, "yolo":false}})));
        } else {
            chat.handle_event(OwnerEvent::Response(Response { connection_epoch: 1, id: failed, ticket: failed,
                method, result: Err("operation-failed".into()) }));
        }
        assert!(chat.mode_ticket.is_none() && chat.pending.is_empty());
        assert!(!chat.can_send() && !chat.advance_row_open() && wire.borrow().is_empty());
        chat.open_session_row(&scope.route).unwrap();
        assert!(chat.advance_row_open(), "an explicit reselect must reobserve SDK mode, beyond its empty cache");
        let (method, params, retry) = wire.borrow_mut().pop_front().unwrap();
        assert_eq!(method, Method::ConversationResume);
        assert_eq!(params["target"], scope.target.wire(scope.revision));
        assert!(wire.borrow().is_empty() && chat.resume_pending());
        chat.handle_event(reply(retry, method, json!({"phase":"accepted",
            "target":params["target"], "info":info()})));
        assert!(chat.can_send());
        // The accepted Resume's optional YOLO read retains its original slot.
        let (method, params, read) = wire.borrow_mut().pop_front().unwrap();
        chat.handle_event(reply(read, method, json!({"domain":"capabilities", "operation":"mode.get",
            "target":params["target"], "intentRevision":read,
            "payload":{"mode":"build", "backendId":"backend-1", "active":true, "yolo":false}})));
        assert!(chat.pending.is_empty());
        chat.open_session_row(&scope.route).unwrap();
        assert!(!chat.advance_row_open() && wire.borrow().is_empty());
        }
    }

    #[test]
    fn explicit_row_open_only_resumes_the_background_backend() {
        for active in [false, true] {
            let (mut chat, scope, wire) = selected_chat();
            chat.adopt_row(&scope.route, scope.target.clone());
            let ticket = chat.refresh_state().unwrap();
            let mut snapshot = info();
            snapshot["nativeControls"]["active"] = json!(active);
            chat.handle_event(reply(ticket, Method::State, snapshot.clone()));
            assert_eq!(chat.live.as_ref().unwrap().backend, "backend-1");
            assert!(!chat.advance_row_open(), "a passive State read leaves the background alone");
            if active {
                // State remains in the wire fixture alongside any history work;
                // only the actual mode.get ticket can confirm the cached mode.
                let read = chat.mode_ticket.as_ref().unwrap().0;
                let position = wire.borrow().iter().position(|(_, _, ticket)| *ticket == read).unwrap();
                let (method, params, ticket) = wire.borrow_mut().remove(position).unwrap();
                assert_eq!(method, Method::BusinessRequest);
                assert_eq!(params["operation"], "mode.get");
                assert!(!chat.pending[&ticket].runtime_changed);
                chat.handle_event(reply(ticket, method, json!({"domain":"capabilities", "operation":"mode.get",
                    "target":params["target"], "intentRevision":ticket,
                    "payload":{"mode":"build", "backendId":"backend-1", "active":true, "yolo":false}})));
                assert_eq!(chat.current_mode(), Some(ConversationMode::Build));
                assert!(chat.mode_ticket.is_none() && !chat.pending.contains_key(&ticket));
            }
            wire.borrow_mut().clear();

            chat.open_session_row(&scope.route).unwrap();
            assert_eq!(chat.advance_row_open(), !active);
            if !active {
                let (method, params, resume) = wire.borrow_mut().pop_front().unwrap();
                assert_eq!((method, params), (Method::ConversationResume, json!({"target": scope.target.wire(scope.revision)})));
                assert!(chat.resume_pending());
                chat.open_session_row(&scope.route).unwrap(); // The real Resume owns the slot.
                assert!(!chat.advance_row_open() && wire.borrow().is_empty());
                let late = chat.refresh_state().unwrap();
                let (late_method, _, late_ticket) = wire.borrow_mut().pop_front().unwrap();
                assert_eq!((late_method, late_ticket), (Method::State, late));
                chat.handle_event(reply(resume, method, json!({"phase":"accepted", "target":scope.target.wire(scope.revision), "info":info()})));
                assert!(chat.saved_runtime_active());
                assert_eq!(chat.pending[&late].scope.as_ref(), Some(&scope));
                // A valid snapshot for the same saved session can still describe the retired producer.
                snapshot["liveState"]["backendId"] = json!("retired-backend");
                snapshot["queuedMessages"]["queueScope"]["backendId"] = json!("retired-backend");
                assert!(chat.handle_event(reply(late, Method::State, snapshot)).is_none());
                assert!(!chat.pending.contains_key(&late));
                assert_eq!(chat.live.as_ref().unwrap().backend, "backend-1");
                assert!(chat.saved_runtime_active());
                chat.open_session_row(&scope.route).unwrap();
                assert!(!chat.advance_row_open());
            }
            assert_eq!(chat.selection(), Some(&scope));
            assert!(!chat.waiting_send());
            assert!(wire.borrow().iter().all(|(method, _, _)| *method == Method::BusinessRequest));
        }
    }

    #[test]
    fn saved_row_open_retries_only_the_gate_that_settled_unsuccessfully() {
        let trust = json!({"cwd":"/work","requiresTrust":false,"source":"not-required","decision":"trusted"});
        let policy = json!({"cwd":"/work","source":"default",
            "rules":{"read":"ask","write":"deny","shell":"deny","network":"deny","external":"deny"}});
        for (gate, accepted, rejected, error) in [
            (Method::TrustGet, &trust, false, "project trust read failed"),
            (Method::PolicyGet, &policy, false, "project policy read failed"),
            (Method::PolicyGet, &policy, true, "project policy read rejected"),
        ] {
            let (mut chat, scope, wire) = selected_chat();
            chat.adopt_row(&scope.route, scope.target.clone());
            if gate == Method::TrustGet { chat.set_trust(TrustStatus::Unavailable); }
            chat.admission.policy_ready = gate != Method::PolicyGet;
            chat.open_session_row(&scope.route).unwrap();
            assert!(!chat.advance_row_open());
            let (method, _, ticket) = wire.borrow_mut().pop_front().unwrap();
            assert_eq!(method, gate);
            let failure = if rejected { OwnerEvent::Rejected { ticket } } else {
                OwnerEvent::Response(Response { id: ticket, ticket, connection_epoch: 1, method,
                    result: Err("operation-failed".into()) })
            };
            chat.handle_event(failure);
            assert!(chat.pending.is_empty() && chat.explicit_open.is_none());
            assert!(!chat.advance_row_open());
            assert_eq!(chat.error(), Some(error));
            assert!(wire.borrow().is_empty());

            chat.open_session_row(&scope.route).unwrap();
            let (method, _, retry) = wire.borrow_mut().pop_front().unwrap();
            assert_eq!(method, gate);
            assert_ne!(retry, ticket);
            chat.handle_event(reply(retry, gate, accepted.clone()));
            assert!(chat.advance_row_open());
            assert!(!chat.advance_row_open());
            let (method, params, _) = wire.borrow_mut().pop_front().unwrap();
            assert_eq!((method, params), (Method::ConversationResume, json!({"target":scope.target.wire(scope.revision)})));
            assert!(wire.borrow().is_empty());
        }
    }

    #[test]
    fn incomplete_or_foreign_resume_info_uses_the_real_state_fallback() {
        for field in ["nativeControls", "events", "sessionId", "queueScope", "nativeFollowUpCount", "followUp"] {
            let (mut chat, scope, wire) = selected_chat();
            chat.adopt_row(&scope.route, scope.target.clone());
            chat.open_session_row(&scope.route).unwrap();
            assert!(chat.advance_row_open());
            let (method, _, resume) = wire.borrow_mut().pop_front().unwrap();
            assert_eq!(method, Method::ConversationResume);
            let mut snapshot = info();
            match field {
                "events" => snapshot["liveState"][field] = Value::Null,
                "queueScope" => snapshot["queuedMessages"][field]["backendId"] = json!("other"),
                "sessionId" => snapshot[field] = json!("other"),
                "nativeFollowUpCount" => snapshot["queuedMessages"][field] = json!(1),
                "followUp" => snapshot["queuedMessages"][field] = json!([42]),
                _ => snapshot[field] = Value::Null,
            }
            chat.handle_event(reply(resume, Method::ConversationResume,
                json!({"phase":"accepted","target":scope.target.wire(scope.revision),"info":snapshot})));
            assert!(chat.live.is_none() && chat.runtime_status.is_none());
            let fallback = chat.state_ticket.unwrap();
            let (method, _, ticket) = wire.borrow_mut().pop_front().unwrap();
            assert_eq!((method, ticket), (Method::State, fallback));
            assert!(wire.borrow().is_empty());
            assert_eq!(chat.pending[&fallback].scope.as_ref(), Some(&scope));
            assert!(!chat.resume_pending());
            chat.handle_event(reply(fallback, Method::State, info()));
            assert!(chat.saved_runtime_active() && chat.idle_confirmed);
        }
    }
}
