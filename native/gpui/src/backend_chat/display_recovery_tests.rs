use super::super::*;

fn fixture() -> (BackendChat, history_load_tests::TestWire) {
    let owner = Rc::new(RefCell::new(ReadOnlyOwner::new_interactive(1)));
    let mut chat = BackendChat::new(owner, "/work".into()).unwrap();
    let wire = history_load_tests::TestWire::default();
    chat.history_test_wire = Some(wire.clone());
    chat.admission.selected = true;
    chat.revision = 1;
    chat.selected = Some(Selection { route: "a".into(), revision: 1,
        target: ConversationTarget { cwd: "/work".into(), session_path: Some("/sdk/a.jsonl".into()), session_id: Some("a".into()) } });
    chat.live = Some(LiveSource { backend: "backend".into(), revision: 3, lifecycle: Some(true), active: true, phase: Default::default(), compacting_since: None });
    chat.idle_confirmed = true;
    (chat, wire)
}
fn hint(chat: &mut BackendChat, epoch: u64) {
    chat.handle_event(OwnerEvent::Domain(Incoming::Event { connection_epoch: epoch, sequence: 1,
        channel: "pion:display-invalidated".into(), value: json!({"domains":1}) }));
}
fn failed(chat: &mut BackendChat, ticket: u64) {
    chat.handle_event(OwnerEvent::Response(Response { connection_epoch: 1, ticket, id: ticket,
        method: Method::State, result: Err("operation-failed".into()) }));
}
#[test]
fn display_history_hint_can_be_peeked_without_consuming_before_body_is_ready() {
    let (mut chat, wire) = fixture();
    assert!(!chat.has_display_history_refresh());
    hint(&mut chat, 1);
    assert_eq!(wire.borrow().len(), 1);
    for _ in 0..100 { assert!(chat.has_display_history_refresh()); }
    assert!(!chat.take_display_history_refresh(), "wait for the original body without consuming its hint");
    assert!(chat.has_display_history_refresh());
    chat.closing = true;
    assert!(!chat.has_display_history_refresh());
    assert_eq!(wire.borrow().len(), 1, "peeking dispatches no reads");
}

#[test]
fn display_recovery_coalesces_actual_state_slot_and_failure_has_no_retry() {
    let (mut chat, wire) = fixture();
    hint(&mut chat, 2);
    assert!(wire.borrow().is_empty());
    hint(&mut chat, 1);
    let (_, _, first) = wire.borrow_mut().pop_front().unwrap();
    assert!(chat.idle_confirmed && chat.live.as_ref().unwrap().active);
    // Retiring the adoption ticket leaves a real old-scope State in flight.
    chat.state_ticket = None;
    for _ in 0..20 { hint(&mut chat, 1); }
    assert!(wire.borrow().is_empty());
    failed(&mut chat, first);
    let (_, _, second) = wire.borrow_mut().pop_front().unwrap();
    failed(&mut chat, second);
    assert!(wire.borrow().is_empty());
    assert!(!chat.display_dirty_again);
    assert!(chat.live.as_ref().unwrap().active);
    assert!(chat.selected.is_some());
}
#[test]
fn display_recovery_of_current_unsaved_selection_reads_only_existing_state() {
    let (mut chat, wire) = fixture();
    let selection=chat.selected.as_mut().unwrap();
    selection.target.session_path=None;selection.target.session_id=None;
    hint(&mut chat,1);
    let (method,params,_)=wire.borrow_mut().pop_front().unwrap();
    assert_eq!(method,Method::State);assert_eq!(params,Value::Null);
    assert!(wire.borrow().is_empty());
}
#[test]
fn display_recovery_metadata_only_does_not_advance_transcript_revision() {
    let (mut chat, wire) = fixture();
    let scope = chat.selected.as_ref().unwrap().clone();
    chat.history.insert(scope.route.clone(), HistoryLive::new(scope.target.history_target().unwrap(), 1, 1).unwrap());
    hint(&mut chat, 1);
    let (_, _, ticket) = wire.borrow_mut().pop_front().unwrap();
    chat.handle_event(OwnerEvent::Response(Response { connection_epoch: 1, ticket, id: ticket,
        method: Method::State, result: Ok(json!({"sessionFile":"/sdk/a.jsonl","sessionId":"a","isStreaming":false,
            "liveState":{"backendId":"backend","cwd":"/work","sessionPath":"/sdk/a.jsonl","revision":4}})) }));
    // No events were hydrated. A complete sample at revision 4 must still be
    // eligible later, rather than inheriting a false already-applied fence.
    assert_eq!(chat.live.as_ref().unwrap().revision, 3);
    assert!(chat.live.as_ref().unwrap().active);
    assert!(chat.state_ticket.is_none());
    assert!(wire.borrow().is_empty());
    assert!(chat.hydrate(&json!({"sessionFile":"/sdk/a.jsonl","sessionId":"a","isStreaming":false,
        "liveState":{"backendId":"backend","cwd":"/work","sessionPath":"/sdk/a.jsonl","revision":4,"events":[]}}), true));
    assert_eq!(chat.live.as_ref().unwrap().revision, 4);
}
#[test]
fn display_recovery_uses_current_scope_after_old_state_drains_and_close_retires_dirty() {
    let (mut chat, wire) = fixture();
    hint(&mut chat, 1);
    let (_, _, first) = wire.borrow_mut().pop_front().unwrap();
    chat.revision = 2;
    let scope = chat.selected.as_mut().unwrap();
    scope.revision = 2;
    scope.route = "b".into();
    scope.target.session_path = Some("/sdk/b.jsonl".into());
    scope.target.session_id = Some("b".into());
    hint(&mut chat, 1);
    failed(&mut chat, first);
    let (_, _, second) = wire.borrow_mut().pop_front().unwrap();
    assert_eq!(chat.pending[&second].scope.as_ref().unwrap().route, "b");
    hint(&mut chat, 1);
    chat.closing = true;
    failed(&mut chat, second);
    assert!(!chat.display_dirty_again);
    assert!(wire.borrow().is_empty());
    hint(&mut chat, 1);
    assert!(wire.borrow().is_empty());
}
