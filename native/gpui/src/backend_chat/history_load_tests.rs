//! Pure coordinator receipts; no process, filesystem or GUI.
use super::*;
use pion_native_dev::history_browser::HistoryRequest;

fn chat() -> (BackendChat, HistoryRequest) {
    let owner = Rc::new(RefCell::new(ReadOnlyOwner::new_interactive(1)));
    let mut chat = BackendChat::new(owner, "/work".into()).unwrap();
    let scope = Selection { route: "a".into(), revision: 1, target: ConversationTarget {
        cwd: "/work".into(), session_path: Some("/sdk/a.jsonl".into()), session_id: Some("a".into()),
    } };
    chat.revision = 1;
    chat.selected = Some(scope.clone());
    chat.idle_confirmed = true;
    let mut history = HistoryLive::new(scope.target.history_target().unwrap(), 1, 1).unwrap();
    let request = history.begin(HistoryAction::Latest, 10).unwrap();
    chat.history.insert(scope.route.clone(), history);
    chat.pending.insert(10, Pending { method: Method::HistoryPage, scope: Some(scope), visibility: 0,
        anchor: Some("entry-0".into()), explicit_history: true, history_retired: false, runtime_changed: false });
    chat.history_roots.insert(10, 10);
    chat.tickets.set(10);
    chat.turn_history_refresh = TurnHistoryRefresh::Reading(10);
    (chat, request)
}
fn chunk(request: &HistoryRequest, offset: u64, next: u64) -> Response {
    let entries: Vec<_> = (offset..next).map(|n| json!({"type":"message","id":format!("entry-{n}"),
        "message":{"role":"user","content":format!("row {n}")}})).collect();
    Response { connection_epoch: 1, id: request.ticket, ticket: request.ticket, method: request.method,
        result: Ok(json!({"target":request.params["target"],"sourceRevision":"r1",
            "transfer":{"snapshotId":"history-11111111-1111-4111-8111-111111111111","baseRevision":request.params["transfer"]["baseRevision"],
                "prefix":0,"offset":offset,"next":next,"total":2,"done":next == 2},
            "page":{"entries":entries,"toolResults":[],"start":offset,"end":next,"total":2,"leafId":"leaf","mode":"build"}})) }
}
/// Mirror only successful wire admission; production pump uses the actual owner.
fn admit_next(chat: &mut BackendChat) -> HistoryRequest {
    let pending = chat.history_continuations.remove(&10).unwrap();
    let ticket = chat.next_ticket().unwrap();
    let request = chat.history.get_mut("a").unwrap().load_continuation(ticket).unwrap();
    assert_eq!(pending.anchor.as_deref(), Some("entry-0"));
    chat.history_roots.insert(ticket, 10);
    chat.pending.insert(ticket, pending);
    request
}

#[test]
fn intermediate_chunks_keep_one_logical_receipt_and_unread_ticket() {
    let (mut chat, first) = chat();
    assert!(matches!(chat.handle_event(OwnerEvent::Response(chunk(&first, 0, 1))), Some(BackendEvent::Changed)));
    assert!(chat.pending.is_empty());
    assert!(chat.history().unwrap().pending());
    assert!(chat.history().unwrap().entries().is_empty());
    assert!(matches!(chat.turn_history_refresh, TurnHistoryRefresh::Reading(10)));
    assert_eq!(chat.unread_history_ticket(0), Ok(10));
    let next = admit_next(&mut chat);
    assert_eq!(chat.unread_history_ticket(0), Ok(10));
    assert!(matches!(chat.handle_event(OwnerEvent::Response(chunk(&next, 1, 2))),
        Some(BackendEvent::HistoryFinished { ticket: 10, accepted: true, current: true })));
    assert_eq!(chat.history().unwrap().entries().len(), 2);
    assert!(!chat.history().unwrap().pending());
    assert!(matches!(chat.turn_history_refresh, TurnHistoryRefresh::Current));
    assert!(chat.history_roots.is_empty());
    assert!(chat.history_continuations.is_empty());
    assert!(chat.advance_history_load().is_none());
}

#[test]
fn settled_turn_change_waits_for_the_complete_transfer() {
    let (mut chat, first) = chat();
    chat.handle_event(OwnerEvent::Response(chunk(&first, 0, 1)));
    chat.turn_history_refresh = TurnHistoryRefresh::Needed;
    chat.refresh_settled_history();
    assert!(matches!(chat.turn_history_refresh, TurnHistoryRefresh::Needed));
    let next = admit_next(&mut chat);
    chat.refresh_settled_history();
    assert!(matches!(chat.turn_history_refresh, TurnHistoryRefresh::Needed));
    assert!(matches!(chat.handle_event(OwnerEvent::Response(chunk(&next, 1, 2))),
        Some(BackendEvent::HistoryFinished { ticket: 10, accepted: true, current: true })));
    assert!(matches!(chat.turn_history_refresh, TurnHistoryRefresh::Current));
    assert!(chat.history().unwrap().needs_source_refresh());
}

#[test]
fn retiring_root_keeps_its_actual_continuation_slot_until_reply() {
    let (mut chat, first) = chat();
    chat.handle_event(OwnerEvent::Response(chunk(&first, 0, 1)));
    let next = admit_next(&mut chat);
    chat.retire_history_page(10);
    assert!(chat.pending.contains_key(&next.ticket));
    assert_eq!(chat.history_roots.get(&next.ticket), Some(&10));
    assert!(matches!(chat.handle_event(OwnerEvent::Response(chunk(&next, 1, 2))),
        Some(BackendEvent::HistoryFinished { ticket: 10, accepted: false, current: false })));
    assert!(chat.pending.is_empty());
    assert!(chat.history_roots.is_empty());
    assert!(chat.advance_history_load().is_none());
}

#[test]
fn hidden_idle_transfer_finishes_root_without_dispatch_or_retry() {
    let (mut chat, first) = chat();
    chat.handle_event(OwnerEvent::Response(chunk(&first, 0, 1)));
    chat.set_active(false).unwrap();
    assert!(matches!(chat.advance_history_load(),
        Some(BackendEvent::HistoryFinished { ticket: 10, accepted: false, current: false })));
    assert!(chat.pending.is_empty());
    assert!(chat.history_continuations.is_empty());
    assert!(chat.advance_history_load().is_none());
}

#[test]
fn continuation_rejection_reports_only_root_and_stops() {
    let (mut chat, first) = chat();
    chat.handle_event(OwnerEvent::Response(chunk(&first, 0, 1)));
    let next = admit_next(&mut chat);
    assert!(matches!(chat.handle_event(OwnerEvent::Rejected { ticket: next.ticket }),
        Some(BackendEvent::HistoryFinished { ticket: 10, accepted: false, current: true })));
    assert!(chat.pending.is_empty());
    assert!(chat.history_roots.is_empty());
    assert!(chat.history_continuations.is_empty());
    assert!(chat.advance_history_load().is_none());
}
