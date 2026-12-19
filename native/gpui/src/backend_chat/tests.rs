use super::*;

#[test]
fn pending_target_discovery_keeps_the_bound_draft_route() {
    let (mut chat, _) = p4_plan_chat();
    chat.history_test_wire = Some(history_load_tests::TestWire::default());
    chat.select_pending_target("/work", "/sdk/pending.jsonl", &json!({
        "cwd":"/work", "sessionPath":"/sdk/pending.jsonl", "sessionId":"pending",
    })).unwrap();
    chat.admission.selected = true; // Positive select, before Sessions includes this target.
    assert!(chat.draft_selection_ready());
    let selected = chat.selection().unwrap().clone();
    let mut drafts = crate::backend_drafts::BackendDrafts::new(chat.epoch);
    drafts.set_selection(Some(&selected)).unwrap();
    let editor = DraftReceipt { revision:1, text:"keep my draft".into(), attachment_ids:vec![], reference_ids:vec![] };
    assert!(drafts.can_send(&selected, &editor));
    // An earlier catalog snapshot may still omit the scoped target.
    chat.accept_list(&json!([])).unwrap();
    assert_eq!(chat.selection(), Some(&selected));
    chat.accept_list(&json!([{"path":"/sdk/pending.jsonl", "id":"pending", "projectCwd":"/work", "mtime":7, "totalTokens":12}])).unwrap();
    chat.listed = false; // Returning to this workspace before the new list arrives.
    let retained = chat.catalog.session(&selected.target).unwrap();
    assert_eq!((retained.route.as_str(), retained.mtime, retained.tokens), (selected.route.as_str(), Some(7.), Some(12)));
    assert!(chat.registered_session_targets().next().is_none());
    chat.listed = true;
    let listed = chat.selection().unwrap();
    drafts.set_selection(None).unwrap();
    assert_eq!(drafts.set_selection(Some(listed)), Ok(()), "discovery must reuse the bound editor route");
    assert_eq!(listed, &selected);
    assert!(drafts.can_send(listed, &editor));
    // Once discovered, actual removal still retires the row normally.
    chat.accept_list(&json!([])).unwrap();
    assert!(chat.selection().is_none());
}

#[test]
fn releasing_selection_hold_before_owner_ready_keeps_the_latest_intent() {
    let (mut chat, scope) = p4_plan_chat();
    chat.hold_host_selection = true;
    chat.register_selection().unwrap();
    assert!(chat.deferred_host_selection);
    chat.set_draft_transaction_hold(false);
    assert!(chat.deferred_host_selection);
    assert_eq!(chat.selection(), Some(&scope));
    assert!(chat.pending.is_empty());
    assert!(chat.admission.attempt.is_none());
}

#[test]
fn home_prepares_saved_selection_once_without_sending_or_restarting_a_live_session() {
    let (mut chat, scope) = p4_plan_chat();
    let wire = history_load_tests::TestWire::default();
    chat.history_test_wire = Some(wire.clone());
    chat.set_trust(TrustStatus::Trusted);
    chat.admission.policy_ready = true;
    chat.prepare_selected_session();
    assert!(!chat.advance_row_open() && wire.borrow().is_empty());

    chat.live = None;
    chat.runtime_mode = None;
    chat.prepare_selected_session();
    assert!(chat.advance_row_open());
    assert!(!chat.advance_row_open());
    let (method, params, _) = wire.borrow_mut().pop_front().unwrap();
    assert_eq!(method, Method::ConversationResume);
    assert_eq!(params, json!({"target":scope.target.wire(scope.revision)}));
    assert!(wire.borrow().is_empty());
}

#[test]
fn migrated_destination_is_a_saved_session_in_the_new_project() {
    let (mut chat, source) = p4_plan_chat();
    let wire = history_load_tests::TestWire::default();
    chat.history_test_wire = Some(wire.clone());
    chat.catalog.put_session(SessionRow { route: source.route.clone(), target: source.target.clone(),
        label: "迁移标题".into(), registered: true, mtime: None, tokens: None });
    let target = ConversationTarget { cwd: "/next".into(), session_path: Some("/sdk/moved.jsonl".into()), session_id: Some("a".into()) };
    let route = chat.workbench_session_route(&target).unwrap();
    let next = Selection { route: route.clone(), target: target.clone(), revision: source.revision + 1 };
    assert!(chat.reserve_workbench_selection(&source, next.revision));
    chat.commit_workbench_selection(&source, next).unwrap();
    assert_eq!(chat.cwd(), "/next");
    assert_eq!(chat.sidebar_route_target(&route), Some(&target));
    assert!(chat.catalog.session(&source.target).is_none());
    assert_eq!(chat.catalog.session(&target).unwrap().label, "迁移标题");
    assert!(!chat.drafts.contains_key(&route));
    assert!(!chat.advance_row_open());
    chat.set_trust(TrustStatus::Trusted);
    chat.admission.policy_ready = true;
    assert!(chat.advance_row_open());
    assert!(!chat.advance_row_open());
    let wire = wire.borrow();
    let resumes: Vec<_> = wire.iter().filter(|(method, ..)| *method == Method::ConversationResume).collect();
    assert_eq!(resumes.len(), 1);
    assert_eq!(resumes[0].1["target"], target.wire(source.revision + 1));
    assert!(!wire.iter().any(|(method, ..)| matches!(method, Method::ConversationSelect | Method::ConversationSend)));
}

#[test]
fn explicit_row_open_before_owner_ready_retains_latest_selection_and_intent() {
    let (mut chat, scope) = p4_plan_chat();
    chat.catalog.put_session(SessionRow { route: scope.route.clone(), target: scope.target.clone(), label: "A".into(),
        registered: false, mtime: None, tokens: None });
    chat.admission.selected = false;
    chat.open_session_row(&scope.route).unwrap();
    assert_eq!(chat.route(), Some(scope.route.as_str()));
    assert_eq!(chat.explicit_open, Some(chat.revision));
    assert!(chat.deferred_host_selection);
    assert!(chat.pending.is_empty());
    assert!(chat.admission.attempt.is_none());
    assert!(!chat.advance_row_open());
}

#[test]
fn selection_admission_retains_only_undispatched_registration() {
    let (mut chat, scope) = p4_plan_chat();
    for reason in ["owner not ready", "owner request admission", "agent command admission failed"] {
        chat.finish_selection_registration(Err(reason)).unwrap();
        assert!(chat.deferred_host_selection);
        assert_eq!(chat.selection(), Some(&scope));
        assert!(chat.pending.is_empty());
        assert!(chat.admission.attempt.is_none());
    }
    chat.finish_selection_registration(Ok(10)).unwrap();
    assert!(!chat.deferred_host_selection);
    assert_eq!(chat.finish_selection_registration(Err("invalid selection")), Err("invalid selection"));
    assert!(!chat.deferred_host_selection);
}

#[test]
fn ordinary_select_retains_only_exact_predispatch_busy() {
    for (reason, retired, expected) in [("operation-busy", false, true),
        ("operation-busy", true, false), ("operation-failed", false, false)] {
        let (mut chat, scope) = p4_plan_chat();
        chat.admission.selected = false;
        chat.pending.insert(10, Pending { method: Method::ConversationSelect, scope: Some(scope),
            visibility: chat.visibility, anchor: None, explicit_history: false, history_retired: false, runtime_changed: false });
        if retired { chat.activate(None).unwrap(); chat.deferred_host_selection = false; }
        chat.handle_event(OwnerEvent::Response(Response { connection_epoch: chat.epoch, ticket: 10,
            id: 10, method: Method::ConversationSelect, result: Err(reason.into()) }));
        assert_eq!(chat.deferred_host_selection, expected);
        assert!(chat.pending.is_empty());
    }
}

#[test]
fn visibility_restore_before_owner_ready_restores_cold_history_without_row_open() {
    let (mut chat, scope) = p4_plan_chat();
    chat.set_active(false).unwrap();
    chat.set_active(true).unwrap();
    assert_eq!(chat.route(), Some(scope.route.as_str()));
    assert!(chat.deferred_host_selection);
    assert!(chat.history().is_some());
    assert!(chat.explicit_open.is_none());
    assert!(chat.pending.is_empty());
}

#[test]
fn session_list_labels_prefer_saved_names_then_scalar_safe_user_previews() {
    let mut value = json!([
        {"id":"named", "path":"/sdk/named.jsonl", "projectCwd":"/work", "name":" BlenderMCP 中文🙂 ", "preview":"请检查这个场景🙂"},
        {"id":"unnamed", "path":"/sdk/unnamed.jsonl", "projectCwd":"/work", "preview":"请检查这个场景🙂"},
        {"id":"cleared", "path":"/sdk/cleared.jsonl", "projectCwd":"/work", "name":"  ", "preview":"  中文🙂\n检查 "},
        {"id":"empty", "path":"/sdk/empty.jsonl", "projectCwd":"/work", "preview":"(no messages)", "firstMessage":"ignored"}
    ]);
    let rows = session_rows(&value, "/work").unwrap();
    assert_eq!(rows.iter().map(|row| row.label.as_str()).collect::<Vec<_>>(),
        ["BlenderMCP 中文🙂", "请检查这个场景🙂", "中文🙂 检查", "未命名会话"]);
    let prefix = format!("{}🙂", "中".repeat(159));
    value[1]["name"] = json!(format!("{prefix}尾"));
    let renamed = session_rows(&value, "/work").unwrap();
    assert_eq!(renamed[1].label, prefix);
    assert_eq!(renamed[1].route, rows[1].route);
}

fn p4_plan_chat() -> (BackendChat, Selection) {
    let owner = Rc::new(RefCell::new(ReadOnlyOwner::new_interactive(1)));
    let mut chat = BackendChat::new(owner, "/work".into()).unwrap();
    let scope = Selection { route: "a".into(), revision: 3, target: ConversationTarget {
        cwd: "/work".into(), session_path: Some("/sdk/a.jsonl".into()), session_id: Some("a".into()),
    } };
    chat.revision = scope.revision;
    chat.selected = Some(scope.clone());
    chat.admission.selected = true;
    chat.live = Some(LiveSource { backend: "backend-1".into(), revision: 1, lifecycle: None, active: true, phase: Default::default(), compacting_since: None });
    chat.runtime_mode = Some(ConversationMode::Build);
    chat.idle_confirmed = true;
    (chat, scope)
}

#[test]
fn project_cleanup_preserves_unchecked_selection_and_retires_old_list() {
    let (mut chat, old) = p4_plan_chat();
    let wire = history_load_tests::TestWire::default();
    chat.history_test_wire = Some(wire.clone());
    chat.adopt_row(&old.route, old.target.clone());
    let ticket = chat.refresh_list().unwrap();
    chat.reopen_retained_project();
    let renewed = chat.selection().unwrap().clone();
    assert_eq!((&renewed.target, &renewed.route), (&old.target, &old.route));
    assert!(renewed.revision > old.revision);
    let pending = chat.pending.remove(&ticket).unwrap();
    let stale = Response { connection_epoch: 1, ticket, id: 1, method: Method::Sessions, result: Ok(json!([])) };
    chat.receive(pending, stale, false);
    assert_eq!(chat.selection(), Some(&renewed));
    assert!(!chat.listed() && chat.has_current_list_request());
    chat.leave_removed_project();
    assert!(!chat.has_workspace() && chat.selection().is_none());
    assert_eq!(wire.borrow().back().unwrap().0, Method::Status);
}

#[test]
fn project_rename_reselects_an_exact_session_and_preserves_local_draft_identity() {
    let (mut chat, old) = p4_plan_chat();
    let wire = history_load_tests::TestWire::default();
    chat.history_test_wire = Some(wire.clone());
    chat.adopt_row(&old.route, old.target.clone());
    let draft = "local-draft:d80d353f-08d4-44f4-9c17-06f376b33c45";
    chat.drafts.insert(draft.into(), ConversationTarget::new_session("/work".into()));
    assert!(!chat.apply_project_rename("/other", &[("/other".into(), "/elsewhere".into())].into(), &BTreeMap::new()));
    assert_eq!(chat.selection(), Some(&old));
    assert!(wire.borrow().is_empty());
    let paths = [("/sdk/a.jsonl".into(), "/new-sdk/a.jsonl".into())].into();
    assert!(chat.apply_project_rename("/work", &[("/work".into(), "/new".into())].into(), &paths));
    let current = chat.selection().unwrap();
    assert_eq!(current.target.cwd, "/new");
    assert_eq!(current.target.session_id, old.target.session_id);
    assert_eq!(current.route, session_route("/new-sdk/a.jsonl", "a"));
    assert!(current.revision > old.revision);
    assert_eq!(wire.borrow().front().unwrap().0, Method::ConversationSelect);
    assert_eq!(wire.borrow().front().unwrap().1["target"], current.target.wire(current.revision));
    assert_eq!(chat.workbench_local_drafts().collect::<Vec<_>>(), [draft]);
    assert!(chat.catalog.session(&old.target).is_none());
    assert!(chat.catalog.session(&current.target).is_some());
}

#[test]
fn pinned_mode_receipt_admits_active_input_independently_of_idle() {
    let (mut chat, scope) = p4_plan_chat();
    chat.active = true;
    chat.idle_confirmed = false;
    chat.streaming = Some(true);
    chat.runtime_mode = None;
    let ticket = chat.next_ticket().unwrap();
    chat.mode_ticket = Some((ticket, "backend-1".into()));
    chat.pending.insert(ticket, Pending { method: Method::BusinessRequest, scope: Some(scope.clone()), visibility: chat.visibility,
        anchor: None, explicit_history: false, history_retired: false, runtime_changed: false });
    let response = Response { connection_epoch: chat.epoch, ticket, id: ticket, method: Method::BusinessRequest, result: Ok(json!({
        "domain":"capabilities", "operation":"mode.get", "intentRevision":ticket, "target":scope.target.wire(scope.revision),
        "payload":{"mode":"build", "backendId":"backend-1", "active":true, "yolo":false},
    })) };
    chat.handle_event(OwnerEvent::Response(response));
    assert_eq!(chat.verified_runtime_mode(), Some(ConversationMode::Build));
    assert!(!chat.idle_confirmed);
}

#[test]
fn failed_state_read_keeps_the_selected_run_and_never_dispatches_the_queue() {
    let (mut chat, scope) = p4_plan_chat();
    chat.streaming = Some(true);
    chat.idle_confirmed = false;
    chat.turn_history_refresh = TurnHistoryRefresh::Needed;
    let status = json!({"nativeControls":{"active":true,"mode":"build"}});
    chat.runtime_status = RuntimeStatus::parse(&status);
    let queue = json!({"queuedMessages":{"queueScope":{"backendId":"backend-1","revision":4,
        "cwd":"/work","sessionPath":"/sdk/a.jsonl"}, "steering":[], "followUp":["queued"],
        "nativeFollowUpCount":0, "followUpRunIds":["run-1"]}});
    assert_eq!(chat.project_queue_info(&queue), Some(4));
    let pending = |visibility| Pending { method: Method::State, scope: Some(scope.clone()), visibility,
        anchor: None, explicit_history: false, history_retired: false, runtime_changed: false };
    let reply = |ticket, result| OwnerEvent::Response(Response { connection_epoch: 1, ticket,
        id: ticket, method: Method::State, result });

    let retired = chat.next_ticket().unwrap();
    let current = chat.next_ticket().unwrap();
    chat.state_ticket = Some(current);
    for ticket in [retired, current] { chat.pending.insert(ticket, pending(chat.visibility)); }
    assert!(chat.handle_event(reply(retired, Err("operation-failed".into()))).is_none());
    assert_eq!(chat.state_ticket, Some(current));
    assert!(chat.error().is_none());
    assert!(matches!(chat.handle_event(reply(current, Err("operation-failed".into()))), Some(BackendEvent::Changed)));
    assert_eq!(chat.error(), Some("session state read failed"));
    assert!(chat.state_ticket.is_none() && chat.pending.is_empty());
    // The dormant fixture exercises the same stop rule used after the host-selection gate.
    assert!(chat.stop_for_selection());
    assert_eq!(chat.live.as_ref().map(|source| (source.backend.as_str(), source.revision)), Some(("backend-1", 1)));
    assert_eq!(chat.runtime_status, RuntimeStatus::parse(&status));
    assert!(!chat.idle_confirmed && !chat.runtime_absent && !chat.turn_runtime_settled());
    assert!(matches!(chat.turn_history_refresh, TurnHistoryRefresh::Needed));
    assert_eq!(chat.queue.run_status("/sdk/a.jsonl", "backend-1", "run-1"), Some((4, true)));
    assert_eq!(chat.tickets.get(), current); // No retry, Send or QueueSend admission.
    assert!(!chat.mutation_pending());

    let next = chat.next_ticket().unwrap();
    chat.state_ticket = Some(next);
    chat.pending.insert(next, pending(chat.visibility));
    assert!(matches!(chat.handle_event(reply(next, Ok(Value::Null))), Some(BackendEvent::Changed)));
    assert!(chat.runtime_absent);
    assert!(chat.live.is_none() && chat.runtime_status.is_none());
    assert!(!chat.stop_for_selection());
    assert!(chat.error().is_none());
    assert_eq!(chat.tickets.get(), next);
}

#[test]
fn failed_state_read_does_not_keep_running_flags_from_a_retired_backend() {
    for replacement in [None, Some("backend-2")] {
        let (mut chat, scope) = p4_plan_chat();
        chat.streaming = Some(true);
        chat.idle_confirmed = false;
        if let Some(backend) = replacement {
            chat.expected_resume_backend = Some(backend.into());
        } else {
            chat.live = None; // Runtime retirement can precede the scoped read.
        }
        let ticket = chat.next_ticket().unwrap();
        chat.state_ticket = Some(ticket);
        chat.pending.insert(ticket, Pending { method: Method::State, scope: Some(scope), visibility: chat.visibility,
            anchor: None, explicit_history: false, history_retired: false, runtime_changed: false });
        assert!(matches!(chat.handle_event(OwnerEvent::Response(Response { connection_epoch: 1, ticket,
            id: ticket, method: Method::State, result: Err("operation-failed".into()) })), Some(BackendEvent::Changed)));
        assert_eq!(chat.error(), Some(STATE_READ_FAILED));
        assert!(chat.state_ticket.is_none() && chat.pending.is_empty());
        assert_eq!(chat.expected_resume_backend.as_deref(), replacement);
        assert!(!chat.stop_for_selection() && !chat.runtime_absent && !chat.idle_confirmed);
        assert_eq!(chat.tickets.get(), ticket);
    }
}

#[test]
fn startup_project_receipt_sets_first_workspace_without_opening_a_runtime() {
    let owner = Rc::new(RefCell::new(ReadOnlyOwner::new_interactive(1)));
    assert!(BackendChat::new(owner.clone(), "relative".into()).is_err());
    let mut chat = BackendChat::discovering(owner).unwrap();
    assert!(chat.cwd().is_empty());
    assert!(!chat.has_workspace());
    assert_eq!(chat.terminal_scope(), None);
    let pending = Pending { method: Method::Status, scope: None, visibility: 0, anchor: None,
        explicit_history: false, history_retired: false, runtime_changed: false };
    let cwd = if cfg!(windows) { r"\\server\share\real-worktree" } else { "/fixture/real-worktree" };
    let response = Response { connection_epoch: 1, ticket: 1, id: 1, method: Method::Status,
        result: Ok(json!({"startupCwd": cwd})) };
    assert!(matches!(chat.receive(pending, response, false), Some(BackendEvent::Changed)));
    assert!(chat.has_workspace());
    assert_eq!(chat.cwd(), cwd);
    assert_eq!(chat.terminal_scope(), Some((0, cwd)));
    assert!(!chat.advance_row_open());
    assert!(chat.selection().is_none());
}

#[test]
fn p4_hidden_plan_receipt_adopts_mode_and_fences_old_samples_without_extra_state() {
    use pion_native_dev::business_wire::{BusinessPanelState, BusinessScope};
    let (mut chat, scope) = p4_plan_chat();
    let mut panel = BusinessPanelState::new("capabilities", chat.tickets());
    let view = BusinessScope { target: Some(scope.target.clone()), epoch: 1, selection: scope.revision, active: true };
    panel.set_scope(view.clone());
    let request = panel.request("plan.set", json!({"expectedBackendId":"backend-1","enabled":true})).unwrap();
    assert_eq!(chat.verified_runtime_mode(), Some(ConversationMode::Build));
    assert!(chat.workbench_request_admitted(&request));
    chat.state_ticket = Some(chat.next_ticket().unwrap());
    chat.mode_ticket = Some((chat.next_ticket().unwrap(), "backend-1".into()));
    for (ticket, method) in [(chat.state_ticket.unwrap(), Method::State), (chat.mode_ticket.as_ref().unwrap().0, Method::BusinessRequest)] {
        chat.pending.insert(ticket, Pending { method, scope: Some(scope.clone()), visibility: 0,
            anchor: None, explicit_history: false, history_retired: false, runtime_changed: false });
    }
    panel.set_scope(BusinessScope { active: false, ..view });
    assert_eq!(chat.verified_runtime_mode(), None);
    let ticket = request.ticket;
    let reply = Response { connection_epoch: 1, ticket, id: ticket, method: Method::BusinessRequest, result: Ok(json!({
        "domain":"capabilities", "operation":"plan.set", "intentRevision":ticket, "target":request.params["target"],
        "payload":{"mode":"plan","backendId":"backend-1","active":true,"yolo":false},
    })) };
    let display = panel.receive(&reply).unwrap();
    assert!(!display.current && !display.error);
    let issued = chat.tickets.get();
    assert!(matches!(chat.handle_event(OwnerEvent::Response(reply)), Some(BackendEvent::Changed)));
    assert_eq!(chat.tickets.get(), issued);
    assert!(chat.workbench_plan.is_empty());
    assert!(chat.idle_confirmed && chat.state_ticket.is_none() && chat.mode_ticket.is_none());
    assert_eq!(chat.runtime_mode, Some(ConversationMode::Plan));
    assert_eq!(chat.runtime_yolo, Some(false));
    for ticket in [issued - 1, issued] {
        let method = chat.pending[&ticket].method;
        let response = Response { connection_epoch: 1, ticket, id: ticket, method, result: Ok(json!({
            "domain":"capabilities", "operation":"mode.get", "intentRevision":ticket,
            "target":scope.target.wire(scope.revision), "payload":{"mode":"build","backendId":"backend-1"},
        })) };
        assert!(chat.handle_event(OwnerEvent::Response(response)).is_none());
    }
    assert_eq!(chat.verified_runtime_mode(), Some(ConversationMode::Plan));
    assert!(chat.pending.is_empty());
}

#[test]
fn p4_plan_receipt_is_fenced_by_epoch_selection_and_backend() {
    for replacement in [false, true] {
        let (mut chat, scope) = p4_plan_chat();
        let ticket = chat.next_ticket().unwrap();
        let request = BusinessRequest { ticket, method: Method::BusinessRequest, params: json!({
            "domain":"capabilities", "operation":"plan.set", "intentRevision":ticket, "target":scope.target.wire(scope.revision),
            "args":{"expectedBackendId":"backend-1","enabled":true},
        }) };
        let reply = |connection_epoch, method| OwnerEvent::Response(Response { connection_epoch, ticket, id: ticket, method,
            result: Err("operation-failed".into()) });
        assert!(chat.workbench_request_admitted(&request));
        chat.handle_event(reply(2, Method::BusinessRequest));
        chat.handle_event(reply(1, Method::State));
        assert_eq!(chat.verified_runtime_mode(), None);
        if replacement {
            chat.live.as_mut().unwrap().backend = "backend-2".into();
            chat.mark_runtime_changed();
        } else {
            chat.revision = 5;
            chat.selected.as_mut().unwrap().revision = 5; // A → B → A, same target and backend.
        }
        assert_eq!(chat.verified_runtime_mode(), Some(ConversationMode::Build));
        assert!(chat.handle_event(reply(1, Method::BusinessRequest)).is_none());
        assert!(chat.workbench_plan.is_empty());
        assert_eq!(chat.tickets.get(), ticket);
        assert_eq!(chat.verified_runtime_mode(), Some(ConversationMode::Build));
        assert!(chat.idle_confirmed);
    }
}

#[test]
fn retired_send_settlement_preserves_new_source_attempt_and_scoped_stop() {
    let mut chat = BackendChat::new(Rc::new(RefCell::new(ReadOnlyOwner::new_interactive(1))), "/work".into()).unwrap();
    let target = ConversationTarget { cwd: "/work".into(), session_path: Some("/sdk/a".into()), session_id: Some("a".into()) };
    let draft = DraftReceipt { revision: 1, text: "a".into(), attachment_ids: vec![], reference_ids: vec![] };
    let old = SendReceipt { ticket: 1, epoch: 1, selection: 1, target: target.clone(), draft: draft.clone() };
    chat.admission.attempt = Some(old);
    chat.sending_route = Some("a".into());
    chat.retire_display();
    let fresh = SendReceipt { ticket: 2, epoch: 1, selection: 2,
        target: ConversationTarget { session_path: Some("/sdk/b".into()), session_id: Some("b".into()), ..target.clone() }, draft };
    chat.selected = Some(Selection { route: "b".into(), revision: 2, target: fresh.target.clone() });
    chat.admission.attempt = Some(fresh.clone());
    chat.sending_route = Some("b".into());
    chat.streaming = Some(true);
    chat.pending.insert(3, Pending { method: Method::ConversationAbort,
        scope: Some(Selection { route: "a".into(), revision: 1, target }), visibility: 0,
        anchor: None, explicit_history: false, history_retired: false, runtime_changed: false });
    assert!(chat.stop_for_selection());
    assert!(chat.finish_send(1, None, false, None).is_some());
    assert_eq!(chat.admission.attempt.as_ref(), Some(&fresh));
    assert_eq!(chat.sending_route.as_deref(), Some("b"));
    assert!(chat.parked_sends.is_empty());
}

#[test]
fn retired_allocation_remaps_list_without_navigating_or_clearing_other_drafts() {
    let owner = Rc::new(RefCell::new(ReadOnlyOwner::new_interactive(1)));
    let mut chat = BackendChat::new(owner, "/work".into()).unwrap();
    let route = "local-draft:1";
    let logical = ConversationTarget::new_session("/work".into());
    let actual = ConversationTarget { cwd: "/work".into(), session_path: Some("/sdk/a.jsonl".into()), session_id: Some("a".into()) };
    let draft = DraftReceipt { revision: 2, text: "hi".into(), attachment_ids: vec![], reference_ids: vec![] };
    let receipt = SendReceipt { ticket: 1, epoch: 1, selection: 1, target: logical.clone(), draft: draft.clone() };
    chat.drafts.insert(route.into(), logical.clone());
    chat.sending_route = Some(route.into());
    chat.admission.attempt = Some(receipt);
    chat.active = false;
    let other = Selection { route: "local-draft:2".into(), target: logical.clone(), revision: 2 };
    chat.drafts.insert(other.route.clone(), logical);
    chat.selected = Some(other.clone());
    let event = chat.finish_send(1, Some(json!({"phase":"accepted", "target":actual.wire(1), "info": {
        "sessionId":"a", "sessionFile":"/sdk/a.jsonl", "liveState":{"cwd":"/work", "sessionPath":"/sdk/a.jsonl", "backendId":"owned"}
    }})), false, None).unwrap();
    assert!(matches!(&event, BackendEvent::SendFinished { failure: None, .. }));
    assert!(event.accepts_draft(route, &draft));
    assert!(!event.accepts_draft(&other.route, &draft));
    assert!(!event.accepts_draft(route, &DraftReceipt { revision: 3, ..draft }));
    chat.accept_list(&json!([{"projectCwd":"/work", "path":"/sdk/a.jsonl", "id":"a",
        "messageCount":1, "timestamp":"2026-01-01", "name":"Actual"}])).unwrap();
    assert_eq!(chat.selection(), Some(&other));
    assert_eq!(chat.rows()[0].route, route);
    assert_eq!(chat.rows()[0].label, "Actual");
    assert_eq!(chat.rows().len(), 1);
    chat.accept_list(&json!([])).unwrap();
    assert!(chat.rows().is_empty());
    assert!(!chat.drafts.contains_key(route));
}

#[test]
fn send_failure_requires_exact_negative_receipt_or_local_rejection() {
    let owner = Rc::new(RefCell::new(ReadOnlyOwner::new_interactive(1)));
    let mut chat = BackendChat::new(owner, "/work".into()).unwrap();
    let scope = Selection { route: "draft".into(), target: ConversationTarget::new_session("/work".into()), revision: 2 };
    let receipt = SendReceipt { ticket: 1, epoch: 1, selection: 2, target: scope.target.clone(),
        draft: DraftReceipt { revision: 1, text: "hi".into(), attachment_ids: vec![], reference_ids: vec![] } };
    let target = scope.target.wire(2);
    let cases = [
        (Ok(json!({"target":target, "phase":"not-sent", "errorCode":"preparation-failed"})), Some(SendFailure::PreparationFailed)),
        (Ok(json!({"target":target, "phase":"not-sent", "errorCode":"project-untrusted"})), Some(SendFailure::ProjectUntrusted)),
        (Ok(json!({"target":target, "phase":"not-sent", "errorCode":"model-unavailable"})), Some(SendFailure::ModelUnavailable)),
        (Ok(json!({"target":target, "phase":"not-sent", "errorCode":"sdk-host-patch-required"})), Some(SendFailure::SdkHostPatchRequired)),
        (Ok(json!({"target":target, "phase":"not-sent", "errorCode":"scope-unverified"})), Some(SendFailure::ScopeUnverified)),
        (Ok(json!({"target":target, "phase":"not-sent", "errorCode":"operation-pending"})), Some(SendFailure::OperationPending)),
        (Ok(json!({"target":scope.target.wire(1), "phase":"not-sent", "errorCode":"project-untrusted"})), None),
        (Ok(json!({"target":null, "phase":"not-sent", "errorCode":"preparation-failed"})), None),
        (Ok(json!({"target":target, "phase":"not-sent", "errorCode":"project-untrusted", "command":null})), None),
        (Ok(json!({"target":target, "phase":"not-sent"})), None),
        (Ok(json!({"target":target, "phase":"not-sent", "errorCode":"native-command"})), None),
        (Ok(json!({"target":target, "phase":"not-sent", "errorCode":"dispatch-unknown"})), None),
        (Ok(json!({"target":target, "phase":"unknown", "errorCode":"model-unavailable"})), None),
        (Err("model-unavailable"), None),
        (Err("operation-failed"), None),
        (Err("operation-read-only"), None),
        (Err("operation-busy "), None),
        (Err("operation-busy"), Some(SendFailure::OperationPending)),
    ];
    let arm = |chat: &mut BackendChat| {
        chat.admission.attempt = Some(receipt.clone());
        chat.sending_route = Some(scope.route.clone());
        chat.pending.insert(1, Pending { method: Method::ConversationSend, scope: Some(scope.clone()),
            visibility: 0, anchor: None, explicit_history: false, history_retired: false, runtime_changed: false });
    };
    let mut wire = pion_native_dev::agent_wire::Session::new_interactive(1).unwrap();
    let hello = wire.hello().unwrap();
    wire.receive(&hello[4..]).unwrap();
    wire.receive(br#"{"kind":"desktop-selected","major":1,"minor":0,"families":["agent","control"]}"#).unwrap();
    wire.accept().unwrap();
    wire.receive(br#"{"kind":"ready","agentEnabled":true}"#).unwrap();
    for (result, expected) in cases {
        arm(&mut chat);
        let (id, _) = wire.request(Method::ConversationSend, json!({"target":target, "message":receipt.draft.text,
            "kind":"send", "mode":"build"}), receipt.ticket).unwrap();
        let frame = match result {
            Ok(value) => json!({"kind":"response", "id":id, "ok":true, "value":value}),
            Err(error) => json!({"kind":"response", "id":id, "ok":false, "error":error}),
        };
        let Incoming::Response(response) = wire.receive(&serde_json::to_vec(&frame).unwrap()).unwrap()
            else { panic!("expected G1 response") };
        let event = chat.handle_event(OwnerEvent::Response(response)).unwrap();
        assert!(!event.accepts_draft(&scope.route, &receipt.draft));
        let BackendEvent::SendFinished { outcome, failure, .. } = event else { panic!("expected send settlement"); };
        assert_eq!(failure, expected);
        assert_eq!(outcome, if expected.is_some() { SendOutcome::NotSent } else { SendOutcome::Unknown });
        assert!(chat.admission.attempt.is_none());
        assert!(chat.sending_route.is_none());
        assert!(!chat.mutation_pending());
    }
    arm(&mut chat);
    let busy = |connection_epoch, ticket, method| OwnerEvent::Response(Response { connection_epoch, ticket,
        id: 1, method, result: Err("operation-busy".into()) });
    assert!(chat.handle_event(busy(2, 1, Method::ConversationSend)).is_none());
    assert!(matches!(chat.handle_event(busy(1, 1, Method::ConversationAbort)), Some(BackendEvent::Owner(_))));
    assert!(matches!(chat.handle_event(busy(1, 2, Method::ConversationSend)), Some(BackendEvent::Owner(_))));
    assert!(chat.pending.contains_key(&1));
    assert!(matches!(chat.handle_event(OwnerEvent::Rejected { ticket: 2 }), Some(BackendEvent::Owner(_))));
    assert!(matches!(chat.handle_event(OwnerEvent::Rejected { ticket: 1 }), Some(BackendEvent::SendFinished {
        outcome: SendOutcome::NotSent, failure: Some(SendFailure::ClientRejected), ..
    })));
}

#[test]
fn settled_stop_and_resume_failures_release_their_slots() {
    let scope = Selection { route: "a".into(), revision: 3, target: ConversationTarget {
        cwd: "/work".into(), session_path: Some("/sdk/a.jsonl".into()), session_id: Some("a".into()),
    } };
    for (code, unknown) in [("operation-busy", false), ("operation-failed", true)] {
        let owner = Rc::new(RefCell::new(ReadOnlyOwner::new_interactive(1)));
        let mut chat = BackendChat::new(owner, "/work".into()).unwrap();
        chat.selected = Some(scope.clone());
        chat.revision = scope.revision;
        chat.streaming = Some(true);
        for (ticket, method) in [(1, Method::ConversationAbort), (2, Method::ConversationResume)] {
            chat.pending.insert(ticket, Pending { method, scope: Some(scope.clone()), visibility: 0,
                anchor: None, explicit_history: false, history_retired: false, runtime_changed: false });
            assert!(chat.mutation_pending());
            if method == Method::ConversationResume {
                chat.arm_row_open();
                assert!(chat.explicit_open.is_none(), "a repeat click while pending does not queue another Resume");
            }
            let event = chat.handle_event(OwnerEvent::Response(Response { connection_epoch: 1, ticket,
                id: ticket, method, result: Err(code.into()) }));
            match method {
                Method::ConversationAbort => {
                    let Some(BackendEvent::StopFinished { outcome, current: true }) = event else { panic!("expected stop settlement"); };
                    assert_eq!(outcome, if unknown { StopOutcome::Unknown } else { StopOutcome::NotSent });
                    assert_eq!(chat.streaming, Some(true)); // The reply makes no idle claim.
                }
                Method::ConversationResume => {
                    assert!(matches!(event, Some(BackendEvent::Changed)));
                    assert_eq!(chat.error(), Some(if unknown { "resume outcome unconfirmed" } else { "resume not submitted: backend busy" }));
                    assert!(!chat.runtime_absent);
                    assert!(chat.expected_resume_backend.is_none());
                    assert!(chat.explicit_open.is_none());
                    chat.arm_row_open();
                    assert_eq!(chat.explicit_open, Some(scope.revision));
                }
                _ => unreachable!(),
            }
            assert!(!chat.mutation_pending());
        }
        assert_eq!(chat.tickets.get(), 0); // Dormant owner: no follow-up request.
    }
}

#[test]
fn gate_retry_respects_current_scope_and_preserves_confirmed_trust() {
    let owner = Rc::new(RefCell::new(ReadOnlyOwner::new_interactive(1)));
    let mut chat = BackendChat::new(owner, "/work".into()).unwrap();
    let scope = Selection { route: "draft".into(), target: ConversationTarget::new_session("/work".into()), revision: 2 };
    chat.selected = Some(scope.clone());
    chat.set_trust(TrustStatus::Untrusted);
    chat.admission.policy_ready = true;
    assert!(!chat.gates_retryable());
    chat.admission.policy_ready = false;
    assert!(chat.gates_retryable());
    assert!(!chat.gates_need_retry()); // Dormant owner has no confirmed host selection.
    let pending = |method, scope, visibility| Pending { method, scope, visibility,
        anchor: None, explicit_history: false, history_retired: false, runtime_changed: false };
    chat.pending.insert(1, pending(Method::PolicyGet, Some(Selection { revision: 1, ..scope.clone() }), 0));
    chat.pending.insert(2, pending(Method::PolicyGet, Some(scope.clone()), 1));
    assert!(chat.gates_retryable());
    chat.pending.insert(3, pending(Method::PolicyGet, Some(scope.clone()), 0));
    assert!(!chat.gates_retryable());
    assert_eq!(chat.read_missing_gates(), Ok(())); // Neither confirmed Trust nor pending Policy is reread.
    assert_eq!(chat.tickets.get(), 0);
    chat.pending.remove(&3);
    // Approval always captures a Selection. The write still owns its cwd
    // after that row/visibility retires, but an unrelated cwd has its own gates.
    let old_row = Selection { route: "previous".into(), revision: 1, ..scope.clone() };
    chat.pending.insert(4, pending(Method::TrustSet, Some(old_row), 1));
    assert!(!chat.gates_retryable());
    let other_project = Selection { target: ConversationTarget::new_session("/other".into()), ..scope };
    chat.pending.insert(4, pending(Method::TrustSet, Some(other_project), 0));
    assert!(chat.mutation_pending()); // The original writer still holds its lifecycle slot.
    assert!(chat.gates_retryable());
    assert!(chat.read_missing_gates().is_err()); // Only the missing Policy read reaches dormant admission.
    assert_eq!(chat.tickets.get(), 1);
    assert_eq!(chat.trust_status(), TrustStatus::Untrusted);
    assert!(!chat.policy_ready());
}

#[test]
fn queue_resume_receipt_respects_epoch_and_selection_incarnation() {
    let owner = Rc::new(RefCell::new(ReadOnlyOwner::new_interactive(1)));
    let mut chat = BackendChat::new(owner, "/work".into()).unwrap();
    let scope = Selection { route: "a".into(), revision: 3, target: ConversationTarget {
        cwd: "/work".into(), session_path: Some("/sdk/a.jsonl".into()), session_id: Some("a".into()),
    } };
    let path = scope.target.session_path.as_deref().unwrap();
    let method = Method::ConversationResume;
    let reply = |epoch, ticket| OwnerEvent::Response(Response { connection_epoch: epoch, ticket,
        id: ticket, method, result: Ok(json!({"phase":"accepted", "target":scope.target.wire(scope.revision),
            "info":{"sessionFile":path, "sessionId":"a",
                "liveState":{"cwd":"/work", "sessionPath":path, "backendId":"a", "revision":0},
                "queuedMessages":{"queueScope":{"cwd":"/work", "sessionPath":path, "backendId":"a", "revision":1},
                    "steering":[], "followUp":[], "nativeFollowUpCount":0}}})) });
    let pending = || Pending { method, scope: Some(scope.clone()), visibility: 0,
        anchor: None, explicit_history: false, history_retired: false, runtime_changed: false };
    chat.selected = Some(scope.clone());
    chat.pending.insert(1, pending());
    assert!(chat.handle_event(reply(2, 1)).is_none());
    assert_eq!(chat.queue.lines(path, "a"), None);
    assert!(matches!(chat.handle_event(reply(1, 1)), Some(BackendEvent::Changed)));
    assert_eq!(chat.queue.lines(path, "a").unwrap().len(), 0);
    assert_eq!(chat.queue_lines(), None); // The dormant owner cannot publish.
    chat.retire_display();
    chat.selected = Some(Selection { revision: 5, ..scope.clone() }); // A → B → A
    chat.pending.insert(2, pending());
    chat.handle_event(reply(1, 2));
    assert_eq!(chat.queue.lines(path, "a"), None);
    assert_eq!(chat.tickets.get(), 0);
}

#[test]
fn resume_receipt_must_match_identity_and_selection_before_pinning_backend() {
    let target = ConversationTarget { cwd: "/work".into(), session_path: Some("/sdk/a.jsonl".into()), session_id: Some("a".into()) };
    let scope = Selection { route: "a".into(), target, revision: 3 };
    let mut receipt = json!({"target": scope.target.wire(3), "phase":"accepted", "info": {
        "sessionId":"a", "sessionFile":"/sdk/a.jsonl",
        "liveState":{"cwd":"/work","sessionPath":"/sdk/a.jsonl","backendId":"instance","revision":1}
    }});
    assert_eq!(resume_backend(&scope, &receipt).as_deref(), Some("instance"));
    assert_eq!(resume_backend(&Selection { revision: 4, ..scope.clone() }, &receipt), None);
    receipt["info"]["sessionId"] = json!("different");
    assert_eq!(resume_backend(&scope, &receipt), None);
}

#[test]
fn idle_requires_explicit_runtime_and_queue_flags() {
    let mut state = json!({"isStreaming":false,"isCompacting":false,"pendingMessageCount":0,
        "queuedMessages":{"steering":[],"followUp":[],"nativeFollowUpCount":0}});
    assert!(positive_idle(&state));
    assert!(!positive_idle(&Value::Null));
    assert!(!positive_idle(&json!({"isStreaming":false})));
    state["queuedMessages"]["followUp"] = json!(["pending"]);
    assert!(!positive_idle(&state));
}

#[test]
fn transport_fault_retains_send_ticket_and_draft_until_actual_close() {
    let owner = Rc::new(RefCell::new(ReadOnlyOwner::new_interactive(1)));
    let mut chat = BackendChat::new(owner, "/work".into()).unwrap();
    let pending = |method| Pending { method, scope: None, visibility: 0, anchor: None,
        explicit_history: false, history_retired: false, runtime_changed: false };
    chat.pending.insert(1, pending(Method::State));
    assert!(!chat.mutation_pending());
    let receipt = SendReceipt { ticket: 2, epoch: 1, selection: 1,
        target: ConversationTarget::new_session("/work".into()), draft: DraftReceipt {
            revision: 5, text: "unsent or delivered".into(), attachment_ids: vec![], reference_ids: vec![],
        } };
    chat.admission.attempt = Some(receipt.clone());
    chat.sending_route = Some("draft".into());
    chat.pending.insert(receipt.ticket, pending(Method::ConversationSend));
    chat.handle_event(OwnerEvent::Fault { epoch: 1, code: "fault" });
    chat.handle_event(OwnerEvent::Closed { epoch: 2 });
    assert!(chat.mutation_pending());
    // Fault retires display ownership; the actual request and draft stay parked.
    assert!(chat.admission.attempt.is_none() && chat.sending_route.is_none());
    assert_eq!(chat.parked_sends.get(&receipt.ticket), Some(&("draft".into(), receipt.clone())));
    chat.handle_event(OwnerEvent::Closed { epoch: 1 });
    assert!(!chat.mutation_pending());
    assert!(chat.admission.attempt.is_none() && chat.sending_route.is_none() && chat.parked_sends.is_empty());
}

#[test]
fn retiring_parked_local_route_preserves_current_selection_and_saved_routes() {
    let mut chat = BackendChat::new(Rc::new(RefCell::new(ReadOnlyOwner::new_interactive(1))), "/work".into()).unwrap();
    let route = "local-draft:12345678-1234-4abc-8def-1234567890ab";
    let current = Selection { route: "saved".into(), revision: 2, target: ConversationTarget {
        cwd: "/work".into(), session_path: Some("/sdk/saved.jsonl".into()), session_id: Some("saved".into()),
    }};
    chat.selected = Some(current.clone());
    chat.revision = current.revision;
    chat.drafts.insert(route.into(), ConversationTarget::new_session("/work".into()));
    chat.draft_modes.insert(route.into(), ConversationMode::Plan);
    assert!(!chat.retire_local_draft("/other", route));
    assert!(chat.retire_local_draft("/work", route));
    assert_eq!(chat.selection(), Some(&current));
    assert_eq!(chat.selection_revision(), current.revision);
    assert!(!chat.drafts.contains_key(route));
    assert!(!chat.draft_modes.contains_key(route));
    chat.drafts.insert(route.into(), current.target.clone());
    assert!(!chat.retire_local_draft("/work", route));
}

#[test]
fn new_and_restored_drafts_seed_mode_before_selection_ack_and_keep_plan_on_return() {
    let owner = Rc::new(RefCell::new(ReadOnlyOwner::new_interactive(1)));
    let mut chat = BackendChat::new(owner, "/work".into()).unwrap();
    let fresh = "local-draft:00000000-0000-4000-8000-000000000001";
    let restored = "local-draft:00000000-0000-4000-8000-000000000002";
    let draft = ConversationTarget::new_session("/work".into());
    // Exercise the common activation path with host registration deferred.
    chat.set_draft_transaction_hold(true);
    chat.drafts.insert(fresh.into(), draft.clone());
    chat.activate(Some((fresh.into(), draft.clone()))).unwrap();
    assert_eq!(chat.current_mode(), Some(ConversationMode::Build));
    // Simulate the local result of an explicit /plan choice.
    chat.draft_modes.insert(fresh.into(), ConversationMode::Plan);
    chat.drafts.insert(restored.into(), draft.clone());
    chat.activate(Some((restored.into(), draft.clone()))).unwrap();
    assert_eq!(chat.current_mode(), Some(ConversationMode::Build));
    chat.activate(Some((fresh.into(), draft))).unwrap();
    assert_eq!(chat.current_mode(), Some(ConversationMode::Plan));
    assert!(!chat.can_send());
    assert_eq!(chat.tickets.get(), 0);
}

#[test]
fn saved_session_never_uses_draft_mode_even_on_the_original_draft_route() {
    let owner = Rc::new(RefCell::new(ReadOnlyOwner::new_interactive(1)));
    let mut chat = BackendChat::new(owner, "/work".into()).unwrap();
    let route = "local-draft:00000000-0000-4000-8000-000000000001";
    let saved = ConversationTarget { cwd: "/work".into(), session_path: Some("/sdk/saved.jsonl".into()), session_id: Some("saved".into()) };
    chat.drafts.insert(route.into(), saved.clone());
    chat.draft_modes.insert(route.into(), ConversationMode::Build);
    chat.set_draft_transaction_hold(true);
    chat.activate(Some((route.into(), saved))).unwrap();
    assert_eq!(chat.current_mode(), None);
    assert!(!chat.can_send());
}

#[test]
fn approval_requires_a_positive_untrusted_read() {
    let ask = json!({"cwd":"/work", "requiresTrust":true, "source":"default", "decision":"ask"});
    assert_eq!(trust_status(&ask, "/work"), TrustStatus::Untrusted);
    assert_eq!(trust_status(&ask, "/other"), TrustStatus::Unavailable);
    let mut failed = ask;
    failed["error"] = json!("read failed");
    assert_eq!(trust_status(&failed, "/work"), TrustStatus::Unavailable);
}

#[test]
fn discovery_keeps_unseen_allocation_and_retires_a_replaced_identity() {
    let owner = Rc::new(RefCell::new(ReadOnlyOwner::new_interactive(1)));
    let mut chat = BackendChat::new(owner, "/work".into()).unwrap();
    let route = "local-draft:1";
    let target = ConversationTarget { cwd: "/work".into(), session_path: Some("/sdk/a.jsonl".into()), session_id: Some("a".into()) };
    chat.drafts.insert(route.into(), target.clone());
    chat.adopt_row(route, target.clone());
    chat.history.insert(route.into(), HistoryLive::new(target.history_target().unwrap(), 1, 1).unwrap());
    chat.selected = Some(Selection { route: route.into(), target, revision: 1 });
    chat.revision = 1;
    chat.accept_list(&json!([])).unwrap();
    assert!(chat.history().is_some());
    // The new row remains valid even if host registration/read admission fails.
    let _ = chat.accept_list(&json!({"cwd":"/work", "sessions":[{"path":"/sdk/a.jsonl", "id":"b"}]}));
    assert_eq!(chat.history().unwrap().target().session_id, "b");
    assert!(!chat.history.contains_key(route));
    assert!(!chat.drafts.contains_key(route));
}
