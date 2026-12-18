use super::*;

const IMAGE: &str = "attachment-d80d353f-08d4-44f4-9c17-06f376b33c45";
const REFERENCE: &str = "reference-c80d353f-08d4-44f4-9c17-06f376b33c45";
const SECOND_REFERENCE: &str = "reference-d80d353f-08d4-44f4-9c17-06f376b33c45";

fn selection() -> Selection {
    Selection { route: "a".into(), revision: 1, target: ConversationTarget {
        cwd: "/workspace".into(), session_path: Some("/sdk/a.jsonl".into()), session_id: Some("a".into()),
    } }
}

#[test]
fn cold_discard_correlates_actual_receipt_without_selecting_or_retiring_current_draft() {
    let mut drafts = BackendDrafts::new(1);
    let current = selection();
    drafts.set_selection(Some(&current)).unwrap();
    let route = "local-draft:d80d353f-08d4-44f4-9c17-06f376b33c45";
    let tickets = Cell::new(0);
    let mut key = Value::Null;
    drafts.discard_local_via(&tickets, "/workspace", route, Some(7), |method, p, ticket| {
        assert_eq!(method, Method::DraftsDiscardLocal);
        assert_eq!(p["expectedRevision"], 7);
        assert!(p.get("target").is_none());
        assert_eq!(ticket, 1);
        key = p["key"].clone();
        Ok(())
    }).unwrap();
    assert!(drafts.is_pending());
    let response = |connection_epoch, ticket, key| OwnerEvent::Response(Response {
        connection_epoch, ticket, id: ticket, method: Method::DraftsDiscardLocal,
        result: Ok(json!({"key":key,"revision":8,"present":false})),
    });
    assert!(drafts.handle_event(2, &response(1, 1, key.clone())).is_none());
    assert!(drafts.handle_event(1, &response(2, 1, key.clone())).is_none());
    assert!(drafts.handle_event(1, &response(1, 2, key.clone())).is_none());
    assert!(drafts.discarding("/workspace", route));
    assert!(matches!(drafts.handle_event(1, &response(1, 1, key)), Some(DraftEvent::DiscardLocal {
        cwd, route: actual, result: Ok(())
    }) if cwd == "/workspace" && actual == route));
    assert!(!drafts.is_pending());
    assert_eq!(drafts.visible.as_ref(), Some(&current));
    assert!(drafts.source(&current).is_some());
}

fn stage_effect(drafts: &mut BackendDrafts, s: &Selection, editor: &DraftReceipt) -> Response {
    let target = s.target.wire(s.revision);
    let params = json!({"domain":"sessions", "operation":"effect.ack", "intentRevision":20,
        "target":target, "args":{"target":target, "effectId":"fresh-effect", "viewEpoch":1,
            "draftRevision":editor.revision - 1, "appliedReceipt":editor.revision}});
    assert!(drafts.stage_destination(s, editor.clone(), &params, false));
    assert!(!drafts.stage_destination(s, editor.clone(), &params, false));
    drafts.set_selection(Some(s)).unwrap();
    Response { ticket: 20, connection_epoch: 1, id: 20, method: Method::BusinessRequest,
        result: Ok(json!({"domain":"sessions", "operation":"effect.ack", "intentRevision":20,
            "target":target, "payload":{"target":target, "phase":"acknowledged", "effectId":"fresh-effect",
                "appliedReceipt":editor.revision}})) }
}

fn journal_reply(s: &Selection, method: Method, ticket: u64, revision: u64, present: bool) -> OwnerEvent {
    OwnerEvent::Response(Response { ticket, connection_epoch: 1, id: ticket, method,
        result: Ok(json!({"key":key_for(s).unwrap().wire(), "target":s.target.wire(s.revision),
            "revision":revision, "present":present})) })
}

fn staged_bind(drafts: &mut BackendDrafts, tickets: &Cell<u64>, s: &Selection, editor: &DraftReceipt) -> u64 {
    drafts.request_source_via(tickets, s, Some(editor), |method, params, ticket| {
        assert_eq!(method, Method::DraftsBind);
        assert_eq!(params, json!({"key":key_for(s).unwrap().wire(), "target":s.target.wire(s.revision)}));
        assert_eq!(ticket, 21);
        Ok(())
    }).unwrap().unwrap()
}

#[test]
fn staged_draft_transaction_freezes_only_its_original_selection() {
    let source = selection();
    let other = Selection { route: "other".into(), revision: source.revision + 1,
        target: ConversationTarget { cwd: "/other".into(), session_path: Some("/other/b.jsonl".into()),
            session_id: Some("b".into()) } };
    let mut drafts = BackendDrafts::new(1);
    let editor = DraftReceipt { revision: 18, text: "prefill".into(),
        attachment_ids: vec![], reference_ids: vec![] };
    let _ack = stage_effect(&mut drafts, &source, &editor);
    assert!(drafts.transaction_pending());
    assert!(drafts.transaction_pending_for(&source));
    assert!(!drafts.transaction_pending_for(&other));
    assert!(!drafts.editor_ready(&other));
    assert!(!drafts.transaction_pending_for(&other), "first-read readiness alone never freezes input");
}

#[test]
fn staged_bind_predispatch_failure_retires_freeze_without_replay() {
    for busy in [false, true] {
        let s = selection();
        let editor = DraftReceipt { revision: 18, text: "keep staged text".into(),
            attachment_ids: vec![IMAGE.into()], reference_ids: vec![REFERENCE.into()] };
        let mut drafts = BackendDrafts::new(1);
        let ack = stage_effect(&mut drafts, &s, &editor);
        assert!(drafts.finish_destination_ack(&s, Some(&ack)));
        let tickets = Cell::new(20);
        let bind = staged_bind(&mut drafts, &tickets, &s, &editor);
        assert!(drafts.transaction_pending_for(&s));
        let rejected = if busy {
            OwnerEvent::Response(Response { connection_epoch: 1, ticket: bind, id: bind,
                method: Method::DraftsBind, result: Err("operation-busy".into()) })
        } else { OwnerEvent::Rejected { ticket: bind } };
        assert!(drafts.handle_event(1, &rejected).is_none());
        assert!(!drafts.is_pending());
        assert!(!drafts.transaction_pending_for(&s), "settled bind rejection releases its editor");
        assert!(drafts.editor_ready(&s) && drafts.can_send(&s, &editor));
        assert_eq!(drafts.error(&s), Some(NOT_DISPATCHED));
        assert_eq!(drafts.request_source_via(&tickets, &s, Some(&editor), |_, _, _| panic!("no automatic bind replay")), Ok(None));
        assert_eq!(tickets.get(), bind);
        drafts.retry(&s, &editor).unwrap();
        assert!(drafts.request_source_via(&tickets, &s, Some(&editor), |method, params, _| {
            assert_eq!(method, Method::DraftsBind);
            assert_eq!(params["target"], s.target.wire(s.revision));
            Ok(())
        }).unwrap().is_some());
    }
}

#[test]
fn exact_destination_ack_allows_send_while_autosave_is_pending() {
    let s = selection();
    for empty in [false, true] {
        let mut drafts = BackendDrafts::new(1);
        let tickets = Cell::new(20);
        let editor = DraftReceipt { revision: 18, text: if empty { "" } else { "fork prefill" }.into(),
            attachment_ids: if empty { vec![] } else { vec![IMAGE.into()] }, reference_ids: vec![] };
        let ack = stage_effect(&mut drafts, &s, &editor);
        assert_eq!(drafts.request_source_via(&tickets, &s, Some(&editor), |_, _, _| panic!("before ACK")), Ok(None));
        assert!(drafts.transaction_pending());
        assert!(drafts.finish_destination_ack(&s, Some(&ack)));
        assert!(!drafts.finish_destination_ack(&s, Some(&ack)));
        assert_eq!(drafts.request_source_via(&tickets, &s, None, |_, _, _| panic!("IME")), Ok(None));
        let bind = staged_bind(&mut drafts, &tickets, &s, &editor);
        assert!(drafts.transaction_pending());
        let Some(DraftEvent::Restore(update)) = drafts.handle_event(1, &journal_reply(&s, Method::DraftsBind, bind, 0, false))
            else { panic!("expected editor receipt check"); };
        assert!(!drafts.editor_ready(&s));
        assert!(drafts.adopt_editor(&update, Some(&editor), |_, _| panic!("never restore onto a staged slot")).unwrap());
        assert!(!drafts.transaction_pending());
        assert_eq!(drafts.can_send(&s, &editor), !empty);
        let next = if empty {
            assert!(drafts.editor_ready(&s));
            assert!(!drafts.needs_save(&s, &editor));
            DraftReceipt { revision: 19, text: "first edit".into(), ..editor }
        } else { editor };
        assert!(drafts.needs_save(&s, &next));
        let save = drafts.flush_via(&tickets, &s, &next, true, |method, params, _| {
            assert_eq!(method, Method::DraftsSave);
            assert_eq!(params, json!({"key":key_for(&s).unwrap().wire(), "target":s.target.wire(s.revision),
                "expectedRevision":0, "text":next.text, "attachmentIds":next.attachment_ids, "referenceIds":next.reference_ids}));
            Ok(())
        }).unwrap().unwrap();
        assert!(drafts.can_send(&s, &next));
        drafts.handle_event(1, &journal_reply(&s, Method::DraftsSave, save, 1, true));
        assert!(drafts.saved_exact(&s, &next));
        assert_eq!(drafts.send(&s, &next, || Ok(30)), Ok(30));
        let sent = drafts.source(&s).unwrap().sending.as_ref().unwrap();
        assert_eq!(sent.target, s.target);
        assert_eq!(sent.draft, next);
    }
}

#[test]
fn staged_destination_fences_occupied_journal_and_cas_race() {
    let s = selection();
    let editor = DraftReceipt { revision: 18, text: "keep staged text".into(), attachment_ids: vec![], reference_ids: vec![] };
    for (revision, present, error) in [(5, true, OCCUPIED), (5, false, OCCUPIED), (0, false, UNKNOWN)] {
        let mut drafts = BackendDrafts::new(1);
        let tickets = Cell::new(20);
        let ack = stage_effect(&mut drafts, &s, &editor);
        assert!(drafts.finish_destination_ack(&s, Some(&ack)));
        let bind = staged_bind(&mut drafts, &tickets, &s, &editor);
        let event = drafts.handle_event(1, &journal_reply(&s, Method::DraftsBind, bind, revision, present));
        if revision == 0 {
            let Some(DraftEvent::Restore(update)) = event else { panic!("expected new destination"); };
            assert!(drafts.adopt_editor(&update, Some(&editor), |_, _| panic!("no restore")).unwrap());
            let save = drafts.flush_via(&tickets, &s, &editor, true, |_, _, _| Ok(())).unwrap().unwrap();
            drafts.handle_event(1, &OwnerEvent::Response(Response { ticket: save, connection_epoch: 1, id: save,
                method: Method::DraftsSave, result: Err("CAS rejected by host".into()) }));
        } else { assert!(event.is_none()); }
        assert_eq!(drafts.error(&s), Some(error));
        assert!(drafts.can_retry(&s, &editor)); // Explicit reconciliation remains available; no automatic replay.
        assert!(drafts.can_send(&s, &editor));
        assert_eq!(drafts.request_source_via(&tickets, &s, Some(&editor), |_, _, _| panic!("locked")), Ok(None));
        assert_eq!(drafts.flush_via(&tickets, &s, &editor, true, |_, _, _| panic!("locked")), Ok(None));
    }
}

#[test]
fn staged_destination_rejects_wrong_ack_and_editor_aba_without_widening_initial_load() {
    let s = selection();
    let editor = DraftReceipt { revision: 18, text: "body".into(), attachment_ids: vec![], reference_ids: vec![] };
    let tickets = Cell::new(20);
    let mut ordinary = BackendDrafts::new(1);
    ordinary.set_selection(Some(&s)).unwrap();
    assert_eq!(ordinary.request_source_via(&tickets, &s, Some(&editor), |_, _, _| panic!("ordinary nonempty editor")), Ok(None));
    let mut drafts = BackendDrafts::new(1);
    let mut ack = stage_effect(&mut drafts, &s, &editor);
    ack.result.as_mut().unwrap()["payload"]["effectId"] = json!("other-effect");
    assert!(!drafts.finish_destination_ack(&s, Some(&ack)));
    assert_eq!(drafts.request_source_via(&tickets, &s, Some(&editor), |_, _, _| panic!("wrong ACK")), Ok(None));

    let mut drafts = BackendDrafts::new(1);
    let ack = stage_effect(&mut drafts, &s, &editor);
    assert!(drafts.finish_destination_ack(&s, Some(&ack)));
    let bind = staged_bind(&mut drafts, &tickets, &s, &editor);
    let Some(DraftEvent::Restore(update)) = drafts.handle_event(1, &journal_reply(&s, Method::DraftsBind, bind, 0, false))
        else { panic!("expected new destination"); };
    let edited = DraftReceipt { revision: editor.revision + 2, ..editor };
    assert_eq!(drafts.adopt_editor(&update, Some(&edited), |_, _| panic!("stale staged draft")), Err(CONFLICT));
    assert_eq!(drafts.flush_via(&tickets, &s, &edited, true, |_, _, _| panic!("locked")), Ok(None));
}

#[test]
fn restore_retired_by_hide_or_ime_leaves_the_editor_sendable() {
    for hidden in [false, true] {
        let s = selection();
        let mut drafts = BackendDrafts::new(1);
        drafts.set_selection(Some(&s)).unwrap();
        let empty = DraftReceipt { revision: 1, text: String::new(), attachment_ids: vec![], reference_ids: vec![] };
        let edited = DraftReceipt { revision: 2, text: "keep current input".into(),
            attachment_ids: vec![IMAGE.into()], reference_ids: vec![REFERENCE.into()] };
        let tickets = Cell::new(0);
        let load = drafts.request_source_via(&tickets, &s, Some(&empty), |_, _, _| Ok(())).unwrap().unwrap();
        let reply = OwnerEvent::Response(Response { ticket: load, connection_epoch: 1, id: load,
            method: Method::DraftsLoad, result: Ok(json!({"key":key_for(&s).unwrap().wire(),
                "target":s.target.wire(s.revision), "revision":4, "present":true,
                "text":"stored draft", "attachments":[], "references":[]})) });
        let Some(DraftEvent::Restore(update)) = drafts.handle_event(1, &reply) else { panic!("restore"); };
        assert!(!drafts.editor_ready(&s));
        if hidden {
            drafts.set_selection(None).unwrap();
            drafts.set_selection(Some(&s)).unwrap();
            assert_eq!(drafts.adopt_editor(&update, Some(&empty), |_, _| panic!("retired restore")), Ok(false));
        } else {
            // Completed receipt is absent while actual markedText is present.
            assert_eq!(drafts.adopt_editor(&update, None, |_, _| panic!("IME owns input")), Err(CONFLICT));
        }
        assert!(drafts.editor_ready(&s) && drafts.can_send(&s, &edited));
        assert!(!drafts.transaction_pending_for(&s));
        assert!(drafts.source(&s).unwrap().editor_update.is_none());
    }
}

#[test]
fn failed_initial_load_can_bind_after_editing_without_restoring_or_replaying() {
    for local in [false, true] {
        let mut s = selection();
        if local {
            s.route = "local-draft:d80d353f-08d4-44f4-9c17-06f376b33c45".into();
            s.target = ConversationTarget::new_session(s.target.cwd.clone());
        }
        let mut drafts = BackendDrafts::new(1);
        drafts.set_selection(Some(&s)).unwrap();
        let tickets = Cell::new(0);
        let empty = DraftReceipt { revision: 1, text: String::new(), attachment_ids: vec![], reference_ids: vec![] };
        let load = drafts.request_source_via(&tickets, &s, Some(&empty), |m, _, _| {
            assert_eq!(m, Method::DraftsLoad); Ok(())
        }).unwrap().unwrap();
        drafts.handle_event(1, &OwnerEvent::Response(Response { ticket: load, connection_epoch: 1, id: load,
            method: Method::DraftsLoad, result: Err("settled read failure".into()) }));
        let edited = DraftReceipt { revision: 2, text: "new user input".into(), ..empty };
        assert!(drafts.can_retry(&s, &edited));
        drafts.retry(&s, &edited).unwrap();
        let bind = drafts.request_source_via(&tickets, &s, Some(&edited), |m, _, _| {
            assert_eq!(m, Method::DraftsBind); Ok(())
        }).unwrap().unwrap();
        assert!(drafts.handle_event(1, &journal_reply(&s, Method::DraftsBind, bind, 4, true)).is_none());
        assert!(drafts.editor_ready(&s));
        assert!(drafts.needs_save(&s, &edited));
        assert_eq!(drafts.source(&s).unwrap().journal.revision, 4);
        assert_eq!(drafts.request_source_via(&tickets, &s, Some(&edited), |_, _, _| panic!("no replay")), Ok(None));
    }
}

#[test]
fn first_send_clear_waits_for_exact_allocated_selection_ack_and_uses_its_revision() {
    first_send_clears_uuid_source(true);
}

#[test]
fn first_send_clear_submitted_before_ack_keeps_original_flight() {
    first_send_clears_uuid_source(false);
}

fn first_send_clears_uuid_source(ack_first: bool) {
    let allocated = selection().target;
    let local = Selection { route: "local-draft:d80d353f-08d4-44f4-9c17-06f376b33c45".into(),
        revision: 1, target: ConversationTarget::new_session(allocated.cwd.clone()) };
    let other = Selection { route: "local-draft:c80d353f-08d4-44f4-9c17-06f376b33c45".into(),
        revision: 2, ..local.clone() };
    let persisted = Selection { revision: 3, target: allocated.clone(), ..local.clone() };
    assert_eq!(BackendDrafts::scope(&local), Some(DraftScope::Local));
    assert_eq!(BackendDrafts::scope(&persisted), Some(DraftScope::Persisted));
    assert_eq!(BackendDrafts::scope(&Selection { route: "local-draft:1".into(), ..local.clone() }), None);
    let draft = DraftReceipt { revision: 42, text: String::new(), attachment_ids: vec![IMAGE.into()],
        reference_ids: vec![REFERENCE.into(), SECOND_REFERENCE.into()] };
    let mut drafts = BackendDrafts::new(1);
    drafts.set_selection(Some(&local)).unwrap();
    let tickets = Cell::new(7);
    let empty = DraftReceipt { revision: 41, attachment_ids: vec![], reference_ids: vec![], ..draft.clone() };
    let load = drafts.request_source_via(&tickets, &local, Some(&empty), |method, params, _| {
        assert_eq!(method, Method::DraftsLoad);
        assert_eq!(params["target"], local.target.wire(local.revision));
        Ok(())
    }).unwrap().unwrap();
    let event = OwnerEvent::Response(Response { ticket: load, connection_epoch: 1, id: load,
        method: Method::DraftsLoad, result: Ok(json!({"key":key_for(&local).unwrap().wire(),
            "target":local.target.wire(local.revision), "revision":0, "present":false,
            "text":"", "attachments":[], "references":[]})) });
    let Some(DraftEvent::Restore(update)) = drafts.handle_event(1, &event) else { panic!("expected restore") };
    assert!(drafts.adopt_editor(&update, Some(&empty), |_, _| Some(empty.clone())).unwrap());
    assert!(drafts.can_send(&local, &draft));
    let save = drafts.flush_via(&tickets, &local, &draft, true, |method, params, _| {
        assert_eq!(method, Method::DraftsSave);
        assert_eq!(params["expectedRevision"], 0);
        Ok(())
    }).unwrap().unwrap();
    assert!(drafts.can_send(&local, &draft));
    assert!(drafts.handle_event(1, &journal_reply(&local, Method::DraftsSave, save, 1, true)).is_none());
    assert!(drafts.saved_exact(&local, &draft));
    drafts.send(&local, &draft, || Ok(10)).unwrap();
    let sent = drafts.source(&local).unwrap().sending.clone().unwrap();
    assert_eq!(drafts.acknowledge_send(&local.route, &sent, &SendOutcome::NotSent, Some(&draft)), SendAck::NotSent);
    drafts.send(&local, &draft, || Ok(11)).unwrap();
    let sent = drafts.source(&local).unwrap().sending.clone().unwrap();
    tickets.set(sent.ticket);
    drafts.set_selection(Some(&other)).unwrap();
    assert_eq!(drafts.acknowledge_send(&local.route, &sent, &SendOutcome::Accepted(Some(allocated.clone())), Some(&draft)), SendAck::ClearPending);
    assert!(!drafts.transaction_pending());
    assert_eq!(drafts.pending_clears(), vec![local.clone()]);

    let key = key_for(&local).unwrap();
    let target = allocated.wire(if ack_first { persisted.revision } else { local.revision });
    let selection = if ack_first {
        assert_eq!(drafts.flush_clear_via(&tickets, &local, Some((&persisted, false)), |_, _, _| panic!("no selection ACK")), Ok(None));
        assert!(!drafts.is_pending());
        drafts.set_selection(Some(&persisted)).unwrap();
        &persisted
    } else { &other };
    let clear = drafts.flush_clear_via(&tickets, &local, Some((selection, true)), |method, params, _| {
        assert_eq!(method, Method::DraftsClear);
        assert_eq!(params, json!({"key": key.wire(), "target": target, "expectedRevision": 1}));
        Ok(())
    }).unwrap().unwrap();
    drafts.set_selection(Some(&persisted)).unwrap();
    assert!(drafts.is_pending());
    assert!(drafts.handle_event(1, &OwnerEvent::Rejected { ticket: clear - 1 }).is_none());
    assert_eq!(drafts.flush_clear_via(&tickets, &local, Some((&persisted, true)), |_, _, _| panic!("clear still pending")), Ok(None));
    let reply = OwnerEvent::Response(Response { ticket: clear, connection_epoch: 1, id: clear, method: Method::DraftsClear,
        result: Ok(json!({"key": key.wire(), "target": target, "revision": 2, "present": false})) });
    assert!(drafts.handle_event(1, &reply).is_none());
    assert!(!drafts.is_pending());
    assert!(drafts.pending_clears().is_empty());
    let original = drafts.source(&local).unwrap();
    assert_eq!(original.journal.revision, 2);
    assert!(!original.present && original.error.is_none());
    assert!(drafts.source(&other).is_some());
    assert!(drafts.editor_ready(&persisted));
}

#[test]
fn bind_failure_stays_on_its_source_and_leaves_another_restored_draft_ready() {
    let a = selection();
    let b = Selection { route: "b".into(), revision: 2, target: ConversationTarget {
        cwd: a.target.cwd.clone(), session_path: Some("/sdk/b.jsonl".into()), session_id: Some("b".into()),
    } };
    let restored = DraftReceipt { revision: 17, text: "restored draft".into(),
        attachment_ids: vec![], reference_ids: vec![] };
    let mut drafts = BackendDrafts::new(1);
    drafts.set_selection(Some(&b)).unwrap();
    let b_source = drafts.sources.get_mut(&source_id(&b).unwrap()).unwrap();
    b_source.present = true;
    b_source.journal.loaded = true;
    b_source.journal.revision = 9;
    b_source.journal.loaded_target = Some(b.target.wire(b.revision));
    b_source.journal.saved = Some(content(&restored));

    let a = Selection { revision: 3, ..a };
    drafts.set_selection(Some(&a)).unwrap();
    let id = source_id(&a).unwrap();
    let a_source = drafts.sources.get_mut(&id).unwrap();
    a_source.present = true;
    a_source.journal.loaded = true;
    a_source.journal.needs_bind = true;
    a_source.journal.revision = 4;
    a_source.journal.saved = Some(content(&restored));
    let key = key_for(&a).unwrap();
    let target = a.target.wire(a.revision);
    a_source.journal.flight = Some(Flight { ticket: 11, epoch: 1, selection: a.revision,
        method: Method::DraftsBind, key: key.clone(), target: target.clone(),
        expected_revision: 4, captured: content(&restored) });
    drafts.pending = Some(Pending { source: id, selection: a.clone(), view: drafts.view });
    drafts.set_selection(None).unwrap();
    let reply = OwnerEvent::Response(Response { ticket: 11, connection_epoch: 1, id: 11,
        method: Method::DraftsBind, result: Ok(json!({"key": key.wire(), "target": target,
            "revision": 5, "present": true})) });
    assert!(drafts.handle_event(1, &reply).is_none()); // No workspace-wide notice.
    assert!(!drafts.is_pending());
    assert_eq!(drafts.error(&a), Some(INVALID));
    let journal = &drafts.source(&a).unwrap().journal;
    assert_eq!(journal.revision, 4);
    assert_eq!(journal.saved.as_ref(), Some(&content(&restored)));
    assert!(drafts.editor_ready(&a));
    drafts.set_selection(Some(&a)).unwrap();
    let mut owner = ReadOnlyOwner::new_interactive(1);
    let tickets = Cell::new(11);
    assert_eq!(drafts.request_source(&mut owner, &tickets, &a, Some(&restored)), Ok(None));
    assert_eq!(tickets.get(), 11);
    let b = Selection { revision: 4, ..b };
    drafts.set_selection(Some(&b)).unwrap();
    assert_eq!(drafts.error(&b), None);
    assert!(drafts.editor_ready(&b));
    assert!(drafts.saved_exact(&b, &restored));
}

#[test]
fn cross_project_selection_keeps_pending_save_on_the_original_journal() {
    let source = selection();
    let other = Selection { route: "b".into(), revision: 2, target: ConversationTarget {
        cwd: "/other".into(), session_path: Some("/sdk/b.jsonl".into()), session_id: Some("b".into()),
    } };
    let empty = DraftReceipt { revision: 1, text: String::new(), attachment_ids: vec![], reference_ids: vec![] };
    let edited = DraftReceipt { revision: 2, text: "keep this".into(), attachment_ids: vec![IMAGE.into()],
        reference_ids: vec![REFERENCE.into()] };
    let mut drafts = loaded_journal(&source, &empty);
    let tickets = Cell::new(0);
    let save = drafts.flush_via(&tickets, &source, &edited, true, |method, params, _| {
        assert_eq!(method, Method::DraftsSave);
        assert_eq!(params["key"], key_for(&source).unwrap().wire());
        Ok(())
    }).unwrap().unwrap();

    drafts.set_selection(Some(&other)).unwrap();
    assert!(drafts.is_pending());
    assert_eq!(drafts.request_source_via(&tickets, &other, Some(&empty), |_, _, _| unreachable!()), Ok(None));
    let reply = |ticket| OwnerEvent::Response(Response { ticket, connection_epoch: 1, id: ticket,
        method: Method::DraftsSave, result: Err("write outcome unknown".into()) });
    assert!(drafts.handle_event(1, &reply(save + 1)).is_none());
    assert!(drafts.is_pending());
    assert!(drafts.handle_event(1, &reply(save)).is_none());
    assert!(!drafts.is_pending());
    assert_eq!(drafts.error(&other), None);

    let source = Selection { revision: 3, ..source };
    drafts.set_selection(Some(&source)).unwrap();
    assert_eq!(drafts.error(&source), Some(UNKNOWN));
    assert!(drafts.editor_ready(&source));
    assert_eq!(drafts.source(&source).unwrap().journal.uncertain.as_ref().unwrap().captured, content(&edited));
    assert_eq!(drafts.request_source_via(&tickets, &source, Some(&edited), |_, _, _| unreachable!()), Ok(None));
    assert_eq!(drafts.flush_via(&tickets, &source, &edited, true, |_, _, _| unreachable!()), Ok(None));
    assert_eq!(tickets.get(), save);
}

#[test]
fn retry_reopens_only_known_journal_failures_for_the_active_editor() {
    let s = selection();
    let mut drafts = BackendDrafts::new(1);
    drafts.set_selection(Some(&s)).unwrap();
    let tickets = Cell::new(0);
    let empty = DraftReceipt { revision: 1, text: String::new(), attachment_ids: vec![], reference_ids: vec![] };
    let edited = DraftReceipt { revision: 2, text: "keep this".into(), ..empty.clone() };
    let load = drafts.request_source_via(&tickets, &s, Some(&empty), |method, _, _| {
        assert_eq!(method, Method::DraftsLoad); Ok(())
    }).unwrap().unwrap();
    assert!(drafts.is_pending());
    drafts.handle_event(1, &OwnerEvent::Response(Response { ticket: load, connection_epoch: 1, id: load,
        method: Method::DraftsLoad, result: Err("settled read failure".into()) }));
    assert_eq!(drafts.error(&s), Some(READ_FAILED));
    drafts.set_selection(None).unwrap();
    assert!(!drafts.can_retry(&s, &edited));
    drafts.set_selection(Some(&s)).unwrap();
    assert!(drafts.can_retry(&s, &empty));
    assert_eq!(drafts.recovery_action(&s, &empty), None);
    drafts.retry(&s, &edited).unwrap();
    assert_eq!(tickets.get(), load); // Retry only reopens the lane; the next cycle checks the editor.
    let bind = drafts.request_source_via(&tickets, &s, Some(&edited), |method, _, _| {
        assert_eq!(method, Method::DraftsBind); Ok(())
    }).unwrap().unwrap();
    assert!(drafts.is_pending());
    assert!(drafts.handle_event(1, &journal_reply(&s, Method::DraftsBind, bind, 4, true)).is_none());
    assert!(drafts.editor_ready(&s) && drafts.needs_save(&s, &edited));

    // Exercise save retry on an already adopted journal with a known editor baseline.
    let mut drafts = loaded_journal(&s, &empty);
    let save = drafts.flush_via(&tickets, &s, &edited, true, |_, _, _| Ok(())).unwrap().unwrap();
    drafts.handle_event(1, &OwnerEvent::Rejected { ticket: save });
    assert_eq!(drafts.error(&s), Some(NOT_DISPATCHED));
    assert_eq!(drafts.recovery_action(&s, &edited), None);
    drafts.retry(&s, &edited).unwrap();
    let save = drafts.flush_via(&tickets, &s, &edited, true, |_, _, _| Ok(())).unwrap().unwrap();
    drafts.handle_event(1, &OwnerEvent::Rejected { ticket: save - 1 });
    assert!(drafts.is_pending());
    assert!(drafts.retry(&s, &edited).is_err());
    drafts.handle_event(1, &OwnerEvent::Response(Response { ticket: save, connection_epoch: 1, id: save,
        method: Method::DraftsSave, result: Err("write outcome unknown".into()) }));
    assert!(!drafts.is_pending());
    assert!(drafts.can_retry(&s, &edited));
    assert_eq!(drafts.error(&s), Some(UNKNOWN));
    let uncertain = drafts.source(&s).unwrap().journal.uncertain.as_ref().unwrap();
    assert_eq!((uncertain.ticket, uncertain.expected_revision), (save, 4));
    assert_eq!(uncertain.captured, content(&edited));
    drafts.retry(&s, &edited).unwrap();
    let bind = drafts.request_source_via(&tickets, &s, Some(&edited), |method, _, _| {
        assert_eq!(method, Method::DraftsBind); Ok(())
    }).unwrap().unwrap();
    assert!(drafts.handle_event(1, &journal_reply(&s, Method::DraftsBind, bind, 5, true)).is_none());
    assert!(drafts.error(&s).is_none() && drafts.editor_ready(&s));
    assert!(drafts.source(&s).unwrap().journal.uncertain.is_none());
    assert!(drafts.flush_via(&tickets, &s, &edited, true, |method, params, _| {
        assert_eq!(method, Method::DraftsSave);
        assert_eq!(params["expectedRevision"], 5);
        Ok(())
    }).unwrap().is_some());
}

fn loaded_journal(s: &Selection, saved: &DraftReceipt) -> BackendDrafts {
    let mut drafts = BackendDrafts::new(1);
    drafts.set_selection(Some(s)).unwrap();
    let a = drafts.sources.get_mut(&source_id(s).unwrap()).unwrap();
    a.present = !content(saved).empty();
    a.journal.revision = 4;
    a.journal.loaded = true;
    a.journal.loaded_target = Some(s.target.wire(s.revision));
    a.journal.saved = Some(content(saved));
    drafts
}

#[test]
fn rewind_vacancy_requires_exact_empty_editor_and_known_absent_journal() {
    let s = selection();
    let empty = DraftReceipt { revision: 3, text: String::new(), attachment_ids: vec![], reference_ids: vec![] };
    let mut drafts = loaded_journal(&s, &empty);
    assert_eq!(drafts.rewind_vacancy(&s, &empty), Some(4));
    for occupied in [
        DraftReceipt { text: " \n\t".into(), ..empty.clone() },
        DraftReceipt { attachment_ids: vec![IMAGE.into()], ..empty.clone() },
        DraftReceipt { reference_ids: vec![REFERENCE.into()], ..empty.clone() },
        DraftReceipt { revision: 4, ..empty.clone() },
    ] {
        assert_eq!(drafts.rewind_vacancy(&s, &occupied), None);
    }
    let a = drafts.sources.get_mut(&source_id(&s).unwrap()).unwrap();
    a.present = true;
    assert_eq!(drafts.rewind_vacancy(&s, &empty), None);
    let a = drafts.sources.get_mut(&source_id(&s).unwrap()).unwrap();
    a.present = false;
    a.journal.needs_bind = true;
    assert_eq!(drafts.rewind_vacancy(&s, &empty), None);
    let mut unverified = BackendDrafts::new(1);
    unverified.set_selection(Some(&s)).unwrap();
    assert_eq!(unverified.rewind_vacancy(&s, &empty), None);
}

#[test]
fn persisted_rewind_status_recovers_media_through_the_original_journal() {
    use gpui::AppContext;

    gpui_platform::headless().run(|cx| {
        let input = cx.new(|_| ());
        let entity = input.entity_id();
        let s = selection();
        let empty = DraftReceipt { revision: 3, text: String::new(), attachment_ids: vec![], reference_ids: vec![] };
        let mut drafts = loaded_journal(&s, &empty);
        let ticket = "d80d353f-08d4-44f4-9c17-06f376b33c45";
        let vacant = drafts.rewind_status_guard(&s, Some(entity), Some(&empty)).unwrap();
        let pending = json!({"phase":"unknown", "ticket":ticket, "recoveryAvailable":true});
        assert_eq!(drafts.finish_rewind_status(&vacant, Some(&pending), Some(entity), Some(&empty)), RewindStatus::Available);
        assert!(!drafts.rewind_frozen(&s));
        assert!(drafts.editor_ready(&s));
        let guard = drafts.rewind_status_guard(&s, Some(entity), Some(&empty)).unwrap();
        assert!(drafts.rewind_recovery_args(&vacant, Some(entity), Some(&empty)).is_none());
        let edited = DraftReceipt { revision: 4, text: "preserve edit".into(), ..empty.clone() };
        assert!(drafts.rewind_recovery_args(&guard, Some(entity), Some(&edited)).is_none());
        assert_eq!(drafts.rewind_recovery_args(&guard, Some(entity), Some(&empty)),
            Some(json!({"ticket":ticket, "expectedDraftRevision":4, "confirmed":true})));
        let recovered = json!({"phase":"recovered", "ticket":ticket,
            "draft":{"key":key_for(&s).unwrap().wire(), "revision":5, "present":true}});
        assert_eq!(drafts.finish_rewind_recovery(&guard, Some(&recovered), Some(entity), Some(&empty)), RewindStatus::Staged);
        assert!(!drafts.transaction_pending());
        assert!(drafts.editor_ready(&s));
        let tickets = Cell::new(0);
        assert_eq!(drafts.request_source_via(&tickets, &s, Some(&empty), |_, _, _| panic!("editor recheck required")), Ok(None));
        drafts.check_rewind_editor(&s, Some(entity), Some(&empty));
        let load = drafts.request_source_via(&tickets, &s, Some(&empty), |method, _, _| {
            assert_eq!(method, Method::DraftsLoad);
            Ok(())
        }).unwrap().unwrap();
        let event = OwnerEvent::Response(Response { ticket:load, connection_epoch:1, id:load, method:Method::DraftsLoad,
            result:Ok(json!({"key":key_for(&s).unwrap().wire(), "target":s.target.wire(s.revision),
                "revision":5, "present":true, "text":"recovered text",
                "attachments":[{"id":IMAGE, "name":"image.png", "mimeType":"image/png", "width":1, "height":1, "byteLength":4}],
                "references":[{"id":REFERENCE, "name":"note.txt", "path":"note.txt", "mimeType":"text/plain", "byteLength":4}]})) });
        let Some(DraftEvent::Restore(update)) = drafts.handle_event(1, &event) else { panic!("recovery restore"); };
        let restored = DraftReceipt { revision:4, text:"recovered text".into(),
            attachment_ids:vec![IMAGE.into()], reference_ids:vec![REFERENCE.into()] };
        assert!(drafts.adopt_editor(&update, Some(&empty), |text, media| {
            assert_eq!(text, restored.text);
            assert_eq!(media.attachment_ids(), restored.attachment_ids);
            assert_eq!(media.reference_ids(), restored.reference_ids);
            Some(restored.clone())
        }).unwrap());
        assert!(!drafts.rewind_frozen(&s));
        assert!(!drafts.transaction_pending());
        assert!(drafts.saved_exact(&s, &restored));

        // Closing retains recovery evidence with the original owner.
        let mut drafts = loaded_journal(&s, &empty);
        let guard = drafts.rewind_status_guard(&s, Some(entity), Some(&empty)).unwrap();
        assert_eq!(drafts.finish_rewind_status(&guard, Some(&pending), Some(entity), Some(&empty)), RewindStatus::Available);
        drafts.handle_event(1, &OwnerEvent::Closed { epoch:1 });
        assert!(!drafts.rewind_frozen(&s));
        assert_eq!(drafts.error(&s), Some(REWIND_UNKNOWN));
        assert!(drafts.rewind_status_guard(&s, Some(entity), Some(&empty)).is_none());
        // Quit once the event loop is running; a launch-time quit is reset on entry.
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}

#[test]
fn sdk_text_with_nul_remains_available_to_explicit_send() {
    let s = selection();
    let editor = DraftReceipt { revision: 3, text: "before\0after".into(), attachment_ids: vec![], reference_ids: vec![] };
    let mut drafts = loaded_journal(&s, &editor);
    let edited = DraftReceipt { revision: 4, text: "new\0message".into(), ..editor.clone() };
    assert!(drafts.can_send(&s, &edited));
    assert_eq!(drafts.send(&s, &edited, || Ok(30)), Ok(30));
}

#[test]
fn matched_unknown_send_keeps_the_full_draft_and_releases_the_slot() {
    let s = selection();
    let editor = DraftReceipt { revision: 3, text: "saved".into(), attachment_ids: vec![IMAGE.into()],
        reference_ids: vec![REFERENCE.into()] };
    let mut drafts = loaded_journal(&s, &editor);
    let ticket = drafts.send(&s, &editor, || Ok(8)).unwrap();
    let sent = drafts.source(&s).unwrap().sending.clone().unwrap();
    assert_eq!(sent.ticket, ticket);
    let stale = SendReceipt { epoch: sent.epoch + 1, ..sent.clone() };
    assert_eq!(drafts.acknowledge_send(&s.route, &stale, &SendOutcome::Unknown, Some(&editor)), SendAck::NotOurs);
    assert!(!drafts.can_send(&s, &editor));
    assert_eq!(drafts.acknowledge_send(&s.route, &sent, &SendOutcome::Unknown, Some(&editor)), SendAck::Unknown);
    assert!(drafts.send_unconfirmed(&s));
    assert!(drafts.can_send(&s, &editor) && drafts.editor_ready(&s));
    assert!(!drafts.source(&s).unwrap().journal.failed);
    assert!(drafts.pending_clears().is_empty());
    assert_eq!(drafts.source(&s).unwrap().journal.revision, 4);
    assert_eq!(drafts.source(&s).unwrap().journal.saved.as_ref(), Some(&content(&editor)));
}

#[test]
fn accepted_send_during_save_keeps_new_text_and_media_usable() {
    let s = selection();
    let saved = DraftReceipt { revision: 1, text: "saved".into(), attachment_ids: vec![], reference_ids: vec![] };
    let sent_draft = DraftReceipt { revision: 2, text: "send now".into(), ..saved.clone() };
    let newer = DraftReceipt { revision: 3, text: "next message".into(), attachment_ids: vec![IMAGE.into()],
        reference_ids: vec![REFERENCE.into()] };
    let mut drafts = loaded_journal(&s, &saved);
    let tickets = Cell::new(20);
    let save = drafts.flush_via(&tickets, &s, &sent_draft, true, |_, _, _| Ok(())).unwrap().unwrap();
    assert!(drafts.is_pending());
    assert_eq!(drafts.send(&s, &sent_draft, || Ok(30)), Ok(30));
    let sent = drafts.source(&s).unwrap().sending.clone().unwrap();
    assert_eq!(drafts.acknowledge_send(&s.route, &sent, &SendOutcome::Accepted(None), Some(&newer)), SendAck::ClearPending);
    assert!(!drafts.transaction_pending());
    assert!(drafts.can_send(&s, &newer));
    assert!(drafts.editor_ready(&s));
    assert_eq!(drafts.error(&s), None);
    assert!(drafts.handle_event(1, &journal_reply(&s, Method::DraftsSave, save, 5, true)).is_none());
    assert_eq!(drafts.source(&s).unwrap().journal.clear.as_ref().unwrap().1, 5);
    assert!(drafts.can_send(&s, &newer));
}

#[test]
fn unknown_send_preserves_an_independent_journal_failure() {
    let s = selection();
    let editor = DraftReceipt { revision: 1, text: "message".into(), attachment_ids: vec![], reference_ids: vec![] };
    let mut drafts = loaded_journal(&s, &editor);
    drafts.lock_source(&s, UNKNOWN);
    drafts.send(&s, &editor, || Ok(9)).unwrap();
    let sent = drafts.source(&s).unwrap().sending.clone().unwrap();
    assert_eq!(drafts.acknowledge_send(&s.route, &sent, &SendOutcome::Unknown, Some(&editor)), SendAck::Unknown);
    assert!(drafts.send_unconfirmed(&s));
    assert_eq!(drafts.error(&s), Some(UNKNOWN));
    assert!(drafts.can_send(&s, &editor));
}

#[test]
fn journal_failures_preserve_editor_and_allow_explicit_send() {
    let s = selection();
    let saved = DraftReceipt { revision: 1, text: "saved".into(), attachment_ids: vec![], reference_ids: vec![] };
    let editor = DraftReceipt { revision: 2, text: "edited".into(), attachment_ids: vec![IMAGE.into()],
        reference_ids: vec![REFERENCE.into(), SECOND_REFERENCE.into()] };
    for reason in [NOT_DISPATCHED, READ_FAILED, CONFLICT, OCCUPIED, UNKNOWN] {
        let mut drafts = loaded_journal(&s, &saved);
        drafts.lock_source(&s, reason);
        assert!(drafts.editor_ready(&s));
        assert!(!drafts.transaction_pending());
        assert!(drafts.can_send(&s, &editor));
        assert_eq!(drafts.source(&s).unwrap().journal.saved.as_ref(), Some(&content(&saved)));
        assert!(drafts.issue_notice(&s).is_some());
        assert_eq!(drafts.send(&s, &editor, || Ok(9)), Ok(9));
        let sent = drafts.source(&s).unwrap().sending.clone().unwrap();
        assert_eq!(sent.draft, editor);
        let newer = DraftReceipt { revision: 3, text: "next message".into(),
            attachment_ids: vec![], reference_ids: vec![SECOND_REFERENCE.into()] };
        assert_eq!(drafts.acknowledge_send(&s.route, &sent, &SendOutcome::Accepted(None), Some(&newer)), SendAck::ClearPending);
        assert!(drafts.editor_ready(&s));
        assert!(drafts.can_send(&s, &newer));
        assert_eq!(drafts.error(&s), Some(reason));
    }
}

#[test]
fn journal_load_validates_and_adopts_media_with_unchanged_text() {
    let s = selection();
    let mut f = Flight { epoch: 1, ticket: 11, selection: s.revision, method: Method::DraftsLoad,
        key: key_for(&s).unwrap(), target: s.target.wire(s.revision), expected_revision: 4,
        captured: Content { revision: 42, text: String::new(), attachments: vec![], references: vec![] } };
    let load = json!({"key": f.key.wire(), "target": f.target, "revision": 4, "present": true,
        "text": "", "attachments": [{"id": IMAGE, "name": "one.png", "mimeType": "image/png",
            "width": 1, "height": 1, "byteLength": 100}],
        "references": [{"id": REFERENCE, "name": "one.txt", "path": "one.txt",
            "mimeType": "text/plain", "byteLength": 1}, {"id": SECOND_REFERENCE, "name": "two.txt",
            "path": "two.txt", "mimeType": "text/plain", "byteLength": 1}]});
    let mut invalid = load.clone();
    invalid["references"][0] = json!({});
    assert_eq!(parse_reply(&f, &invalid).err(), Some(INVALID_MEDIA));
    invalid = load.clone();
    invalid["present"] = json!(false);
    assert_eq!(parse_reply(&f, &invalid).err(), Some(INVALID));
    invalid["attachments"] = json!([]);
    invalid["references"] = json!([]);
    assert!(parse_reply(&f, &invalid).is_ok());
    invalid["text"] = json!("stray");
    assert_eq!(parse_reply(&f, &invalid).err(), Some(INVALID));

    let mut drafts = BackendDrafts::new(1);
    drafts.set_selection(Some(&s)).unwrap();
    let id = source_id(&s).unwrap();
    drafts.sources.get_mut(&id).unwrap().journal.flight = Some(f.clone());
    drafts.pending = Some(Pending { source: id, selection: s.clone(), view: drafts.view });
    let reply = OwnerEvent::Response(Response { ticket: f.ticket, connection_epoch: f.epoch,
        id: f.ticket, method: f.method, result: Ok(load) });
    let Some(DraftEvent::Restore(update)) = drafts.handle_event(1, &reply) else { panic!("expected restore") };
    let restored = DraftReceipt { revision: 43, text: String::new(), attachment_ids: vec![IMAGE.into()],
        reference_ids: vec![REFERENCE.into(), SECOND_REFERENCE.into()] };
    assert!(!drafts.editor_ready(&s));
    assert!(drafts.adopt_editor(&update, Some(&update.captured), |text, media| {
        assert!(text.is_empty());
        assert_eq!(media.attachment_ids(), restored.attachment_ids);
        assert_eq!(media.reference_ids(), restored.reference_ids);
        Some(restored.clone())
    }).unwrap());
    assert!(drafts.editor_ready(&s));
    assert!(drafts.can_send(&s, &restored));
    assert!(!drafts.needs_save(&s, &restored));
    let mut reordered = restored;
    reordered.reference_ids.reverse();
    assert!(drafts.needs_save(&s, &reordered));
    assert!(drafts.can_send(&s, &reordered));
    let removed = DraftReceipt { revision: reordered.revision + 1, text: String::new(),
        attachment_ids: Vec::new(), reference_ids: Vec::new() };
    assert!(drafts.needs_save(&s, &removed));

    // Strict write replies still reject an incorrect CAS or extra fields.
    f.method = Method::DraftsClear;
    let mut clear = json!({"key": f.key.wire(), "target": f.target, "revision": 5, "present": false});
    assert!(parse_reply(&f, &clear).is_ok());
    clear["revision"] = json!(4);
    assert_eq!(parse_reply(&f, &clear).err(), Some(INVALID));
    clear["revision"] = json!(5);
    clear["text"] = json!("");
    assert_eq!(parse_reply(&f, &clear).err(), Some(INVALID));
}
