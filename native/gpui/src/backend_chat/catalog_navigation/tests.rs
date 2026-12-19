use super::*;
use std::{cell::RefCell, rc::Rc};
use super::super::{BackendEvent, DraftReceipt, Pending, ReadOnlyOwner, SendOutcome};

fn blank() -> BackendChat {
    BackendChat::new(Rc::new(RefCell::new(ReadOnlyOwner::new_interactive(7))), "/start".into()).unwrap()
}

fn target(cwd: &str, id: &str) -> ConversationTarget {
    ConversationTarget {
        cwd: cwd.into(), session_path: Some(format!("/sdk/{id}.jsonl")), session_id: Some(id.into()),
    }
}

fn reserve(chat: &mut BackendChat, target: ConversationTarget, ticket: u64) -> CatalogOpen {
    let source = Source { cwd: chat.cwd.clone(), revision: chat.revision, visibility: chat.visibility,
        selection: chat.selected.clone() };
    let route = chat.catalog_route(&target).unwrap();
    let next = Selection { target, route, revision: chat.advance().unwrap() };
    CatalogOpen { epoch: chat.epoch, ticket, source, next, label: "同名".into(),
        source_was_catalog: false, generation: 19, resume: true, retired: false, source_missing: false }
}

fn receipt(flight: &CatalogOpen) -> Response {
    Response { connection_epoch: flight.epoch, ticket: flight.ticket, id: flight.ticket, method: Method::ConversationSelect,
        result: Ok(json!({"phase":"accepted", "target":flight.next.target.wire(flight.next.revision)})) }
}

#[test]
fn busy_catalog_recovers_only_interrupted_complete_history() {
    super::super::history_load_tests::check_busy_catalog_refresh(|chat| {
        let ticket = chat.next_ticket().unwrap();
        // Mirror the reservation after the Select frame is admitted.
        chat.retire_selected_history();
        let flight = reserve(chat, target("/other", "b"), ticket);
        let mut busy = receipt(&flight);
        busy.result = Err("operation-busy".into());
        chat.catalog_open = Some(flight);
        assert!(matches!(chat.catalog_open_event(&OwnerEvent::Response(busy), false),
            Some(Err("catalog selection not confirmed"))));
    });
}

#[test]
fn blank_source_recovers_without_draft_and_exact_ack_opens_missing_list_row() {
    let mut chat = blank();
    let other = target("/other", "second");
    // An earlier scoped read can already have populated this worktree.
    chat.catalog.replace_sessions("/other", vec![SessionRow {
        route: chat.catalog_route(&other).unwrap(), target: other.clone(), label: "second".into(),
        registered: true, mtime: Some(8.), tokens: None,
    }]);
    let flight = reserve(&mut chat, other.clone(), 1);
    chat.catalog_open = Some(flight);
    chat.accept_list(&json!([{"path":"/sdk/local.jsonl", "id":"local", "projectCwd":"/start", "name":"同名"}])).unwrap();
    assert!(chat.selection().is_none(), "startup list must not steal the reservation");
    let flight = chat.catalog_open.take().unwrap();
    chat.recover_catalog_source(flight, false);
    assert_eq!(chat.revision, 2);
    assert_eq!(chat.cwd(), "/start");
    assert!(chat.selection().is_none() && chat.drafts.is_empty() && chat.explicit_open.is_none());
    chat.accept_list_inner(&json!([{"path":"/sdk/local.jsonl", "id":"local", "projectCwd":"/start", "name":"同名"}]), true).unwrap();
    assert!(chat.selection().is_none(), "passive discovery must preserve the blank source during handoff");
    // Synthetic positive select publication; the owner remains Dormant (no I/O).
    let flight = reserve(&mut chat, other.clone(), 3);
    assert!(chat.owns_catalog_reservation(&flight) && flight.accepted(&receipt(&flight)));
    chat.commit_catalog_open(&flight).unwrap();
    assert_eq!(chat.cwd(), other.cwd.as_str());
    assert_eq!(chat.selection(), Some(&flight.next));
    assert!(chat.history().is_some() && chat.drafts.is_empty());
    assert!(!chat.can_resume());
    chat.accept_list(&json!({"cwd":"/other", "sessions":[]})).unwrap();
    assert_eq!(chat.selection(), Some(&flight.next));
    assert!(chat.registered_session_route(&other).is_none(), "a retained title is display-only until rediscovered");
    assert!(!chat.catalog.rows("/start").is_empty());
    chat.accept_list(&json!([{"path":"/sdk/second.jsonl", "id":"replacement", "projectCwd":"/other", "name":"同名"}])).unwrap();
    assert!(chat.selection().is_none() && chat.explicit_open.is_none());
}

#[test]
fn equal_list_receipt_and_rename_preserve_the_selected_route() {
    let mut chat = blank();
    let mut value = json!([
        {"path":"/sdk/a.jsonl", "id":"a", "projectCwd":"/start", "name":"A", "sidebarRevision":1},
        {"path":"/sdk/b.jsonl", "id":"b", "projectCwd":"/start", "name":"B", "sidebarRevision":1}
    ]);
    chat.accept_list(&value).unwrap();
    let revision = chat.catalog.revision();
    chat.accept_list(&value).unwrap();
    assert_eq!(chat.catalog.revision(), revision);
    let original = chat.pending_row("/start", "/sdk/a.jsonl").unwrap().route.clone();
    assert!(chat.pending_row("/other", "/sdk/a.jsonl").is_none());
    let b = chat.ordinary_catalog_route(&target("/start", "b")).unwrap().to_owned();
    let visibility = chat.visibility;
    chat.open_session_row(&b).unwrap();
    assert_eq!(chat.visibility, visibility);
    assert_eq!(chat.route(), Some(b.as_str()));
    assert_eq!(chat.explicit_open, Some(chat.selection_revision()));
    value[0]["name"] = json!("Renamed");
    value[0]["sidebarRevision"] = json!(2);
    value[1]["sidebarRevision"] = json!(2);
    chat.accept_list(&value).unwrap();
    assert_eq!(chat.pending_row("/start", "/sdk/a.jsonl").unwrap().route, original);
    assert_eq!(chat.pending_row("/start", "/sdk/a.jsonl").unwrap().label, "Renamed");
    assert_eq!(chat.list_revisions.get("/start"), Some(&2));
    assert_eq!(chat.route(), Some(b.as_str()));
    value[0]["id"] = json!("replacement");
    value[0]["sidebarRevision"] = json!(3);
    value[1]["sidebarRevision"] = json!(3);
    chat.accept_list(&value).unwrap();
    assert_ne!(chat.pending_row("/start", "/sdk/a.jsonl").unwrap().route, original);
    assert!(chat.ordinary_catalog_route(&target("/start", "a")).is_none());
    assert_eq!(chat.route(), Some(b.as_str()));
}

#[test]
fn explicit_catalog_selection_leaves_runtime_sample_to_resume() {
    let mut chat = blank();
    let wire = super::super::history_load_tests::TestWire::default();
    chat.history_test_wire = Some(wire.clone());
    let flight = reserve(&mut chat, target("/other", "second"), 1);
    chat.commit_catalog_open(&flight).unwrap();
    assert_eq!(chat.explicit_open, Some(flight.next.revision));
    assert!(chat.state_ticket.is_none());
    assert!(wire.borrow().iter().all(|(method, _, _)|
        !matches!(method, Method::State | Method::ConversationResume | Method::ConversationSend)));
}

#[test]
fn row_menu_catalog_selection_keeps_runtime_dormant() {
    let mut chat = blank();
    chat.interactive = true;
    let mut flight = reserve(&mut chat, target("/other", "second"), 1);
    flight.resume = false;
    assert!(flight.accepted(&receipt(&flight)));
    chat.commit_catalog_open(&flight).unwrap();
    assert_eq!(chat.selection(), Some(&flight.next));
    assert!(chat.explicit_open.is_none(), "organizer selection must leave runtime startup unarmed");
}

#[test]
fn saved_source_stays_current_until_exact_cross_project_ack() {
    let mut chat = blank();
    let local = target("/start", "first");
    chat.accept_list(&json!([{"path":"/sdk/first.jsonl", "id":"first", "projectCwd":"/start", "name":"同名"}])).unwrap();
    let route = chat.ordinary_catalog_route(&local).unwrap().to_owned();
    chat.open_session_row(&route).unwrap();
    let first = chat.selection().unwrap().clone();
    assert_eq!(chat.ordinary_catalog_route(&local), Some(first.route.as_str()));
    let visibility = chat.visibility;
    chat.pending.insert(1, Pending { method: Method::ConversationResume, scope: Some(first.clone()), visibility,
        anchor: None, explicit_history: false, history_retired: false, runtime_changed: false });
    // A dormant synthetic owner has a deferred ordinary registration.
    assert!(chat.catalog_host_selection_pending());
    chat.deferred_host_selection = false;
    chat.streaming = Some(true);
    chat.expected_resume_backend = Some("source-backend".into());
    assert!(chat.mutation_pending());
    assert!(!chat.catalog_host_selection_pending(), "the mapped Resume and background run have no selection authority");
    let mut alias = local.clone();
    alias.session_id = Some("other-id".into());
    assert!(chat.ordinary_catalog_route(&alias).is_none() && chat.catalog_route(&alias).is_none());

    let other = target("/other", "second");
    let flight = reserve(&mut chat, other.clone(), 2);
    assert_eq!(flight.source(), Some(&first));
    assert_eq!(chat.selection(), Some(&first));
    assert_eq!(chat.cwd(), "/start");
    let ack = receipt(&flight);
    chat.catalog_open = Some(flight);
    // A pump turn without the ACK keeps the source editor bound without granting draft authority.
    assert!(chat.preserves_catalog_draft());
    assert!(!chat.draft_selection_ready());
    let flight = chat.catalog_open.take().unwrap();
    assert!(chat.owns_catalog_reservation(&flight) && flight.accepted(&ack));
    chat.commit_catalog_open(&flight).unwrap();
    assert!(!chat.preserves_catalog_draft());
    assert_eq!(chat.selection(), Some(&flight.next));
    assert_eq!(chat.cwd(), "/other");
    assert!(chat.ordinary_catalog_route(&local).is_none());
    let old = chat.pending.get(&1).unwrap();
    assert_eq!(old.method, Method::ConversationResume);
    assert_eq!(old.scope.as_ref(), Some(&first));
}

fn first_send_source() -> (BackendChat, Selection, ConversationTarget, OwnerEvent) {
    let mut chat = blank();
    let source = Selection { route: "local-draft:12345678-1234-4abc-8def-1234567890ab".into(),
        target: ConversationTarget::new_session(chat.cwd.clone()), revision: chat.advance().unwrap() };
    chat.drafts.insert(source.route.clone(), source.target.clone());
    chat.selected = Some(source.clone());
    chat.admission.selected = true;
    let ticket = chat.next_ticket().unwrap();
    chat.admission.attempt = Some(SendReceipt { ticket, epoch: chat.epoch, selection: source.revision,
        target: source.target.clone(), draft: DraftReceipt { revision: 1, text: "first".into(),
            attachment_ids: vec![], reference_ids: vec![] } });
    chat.sending_route = Some(source.route.clone());
    chat.pending.insert(ticket, Pending { method: Method::ConversationSend, scope: Some(source.clone()),
        visibility: chat.visibility, anchor: None, explicit_history: false, history_retired: false, runtime_changed: false });
    let bound = target("/start", "allocated");
    let reply = OwnerEvent::Response(Response { connection_epoch: chat.epoch, ticket, id: ticket,
        method: Method::ConversationSend, result: Ok(json!({"phase":"accepted", "target":bound.wire(source.revision),
            "info":{"sessionId":"allocated", "sessionFile":"/sdk/allocated.jsonl",
                "liveState":{"cwd":"/start", "sessionPath":"/sdk/allocated.jsonl", "backendId":"source-backend"}}})) });
    (chat, source, bound, reply)
}

#[test]
fn first_send_binding_keeps_catalog_click_and_recovers_allocated_source_on_failure() {
    for (destination, succeeds) in [("a", true), ("b", true), ("b", false)] {
        let (mut chat, original, bound, send_reply) = first_send_source();
        let ticket = chat.next_ticket().unwrap();
        let flight = reserve(&mut chat, target("/other", destination), ticket);
        let visibility = chat.visibility;
        let next = flight.next.clone();
        let ack = receipt(&flight);
        chat.catalog_open = Some(flight);
        assert!(chat.waiting_send() && chat.mutation_pending());

        assert!(matches!(chat.handle_event(send_reply), Some(BackendEvent::SendFinished {
            current: true, outcome: SendOutcome::Accepted(Some(target)), ..
        }) if target == bound));
        let source = Selection { target: bound.clone(), ..original };
        assert_eq!(chat.selection(), Some(&source));
        assert!(!chat.mutation_pending());
        chat.renew_allocated_draft_authority(&source.route, &bound).unwrap();
        assert_eq!(chat.tickets.get(), ticket);
        assert_eq!(chat.selection_revision(), next.revision);
        assert_eq!(chat.visibility, visibility);
        assert!(!chat.draft_selection_ready());

        // As in the other dormant-owner tests, exercise the exact publication
        // checks and adoption/recovery without sending anything over transport.
        let flight = chat.catalog_open.take().unwrap();
        assert_eq!(flight.source(), Some(&source));
        assert_eq!(flight.next, next);
        assert!(chat.owns_catalog_reservation(&flight) && !chat.catalog_selection_busy());
        assert!(flight.accepted(&ack));
        if succeeds {
            chat.commit_catalog_open(&flight).unwrap();
            assert_eq!(chat.selection(), Some(&next));
        } else {
            let failed = Response { result: Err("operation-failed".into()), ..ack };
            assert!(flight.owns(&failed) && !flight.accepted(&failed));
            chat.recover_catalog_source(flight, false);
            assert_eq!(chat.cwd(), "/start");
            assert_eq!(chat.selection(), Some(&Selection { revision: next.revision + 1, ..source }));
            assert!(chat.deferred_host_selection, "recovery must register the bound source");
        }
    }
}

#[test]
fn first_send_binding_leaves_retired_or_reselected_catalog_source_stale() {
    for reselect in [false, true] {
        let (mut chat, original, bound, send_reply) = first_send_source();
        let ticket = chat.next_ticket().unwrap();
        let flight = reserve(&mut chat, target("/other", "b"), ticket);
        let ack = receipt(&flight);
        chat.catalog_open = Some(flight);
        if reselect {
            chat.activate(Some(("different-route".into(), target("/start", "different")))).unwrap();
            chat.activate(Some((original.route.clone(), original.target.clone()))).unwrap();
        } else {
            chat.retire_catalog_open(false);
        }
        assert!(chat.mutation_pending());
        chat.handle_event(send_reply);
        let flight = chat.catalog_open.as_ref().unwrap();
        assert_eq!(flight.source(), Some(&original));
        assert!(!chat.owns_catalog_reservation(flight) && !flight.accepted(&ack));
        assert_eq!(chat.selection().unwrap().target, bound);
        assert!(chat.catalog_open_event(&OwnerEvent::Response(ack), false).unwrap().is_err());
    }
}

#[test]
fn only_the_live_same_target_coalesces_and_unrelated_rejection_keeps_the_slot() {
    let mut chat = blank();
    let a = target("/other", "a");
    chat.catalog_open = Some(reserve(&mut chat, a.clone(), 1));
    assert!(chat.coalesces_catalog_click(&a));
    assert!(!chat.coalesces_catalog_click(&target("/third", "b")));
    assert!(chat.catalog_open_event(&OwnerEvent::Rejected { ticket: 9 }, true).is_none());
    assert_eq!(chat.catalog_open.as_ref().unwrap().ticket, 1);
    chat.retire_catalog_open(false);
    assert!(!chat.coalesces_catalog_click(&a));
    assert!(chat.catalog_open_event(&OwnerEvent::Rejected { ticket: 1 }, true).unwrap().is_err());
    assert!(chat.catalog_open.is_none());
}

#[test]
fn stale_or_wrong_ack_cannot_reacquire_equal_catalog_target() {
    let mut chat = blank();
    let a = target("/another", "a");
    let old = reserve(&mut chat, a.clone(), 1);
    let old_receipt = receipt(&old);
    let b = reserve(&mut chat, target("/third", "b"), 2);
    assert_ne!(b.next.route, old.next.route);
    let mut new = reserve(&mut chat, a, 3);
    assert_ne!(new.next.revision, old.next.revision);
    assert!(!new.accepted(&old_receipt));
    let mut wrong = receipt(&new);
    wrong.connection_epoch += 1;
    assert!(!new.accepted(&wrong));
    let mut wrong = receipt(&new);
    wrong.result.as_mut().unwrap()["target"]["sessionId"] = json!("replaced");
    assert!(!new.accepted(&wrong));
    let accepted = receipt(&new);
    assert!(new.accepted(&accepted));
    new.retired = true;
    assert!(!new.accepted(&accepted));
    assert_eq!(chat.cwd(), "/start");
    assert!(chat.selection().is_none());
}

#[test]
fn explicit_selection_can_leave_a_foreign_read_only_projection() {
    let mut chat = blank();
    chat.accept_list(&json!([{"path":"/sdk/local.jsonl","id":"local","projectCwd":"/start","name":"local"}])).unwrap();
    let local = chat.route().unwrap().to_owned();
    let foreign = target("/other", "pending");
    chat.activate(Some(("pending:foreign".into(), foreign.clone()))).unwrap();
    assert!(!chat.draft_selection_ready());
    assert_eq!(chat.cwd(), "/start");
    assert_ne!(chat.catalog_route(&foreign).as_deref(), Some("pending:foreign"));
    chat.open_session_row(&local).unwrap();
    assert_eq!(chat.route(), Some(local.as_str()));
    assert_eq!(chat.explicit_open, Some(chat.revision));
}
