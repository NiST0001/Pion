//! Pure coordinator receipts; no process, filesystem or GUI.
use super::*;
use pion_native_dev::history_browser::HistoryRequest;
use pion_native_dev::agent_client::HistoryReadResponse;
use std::{cell::Cell, collections::VecDeque, future::{Future, poll_fn, ready}, task::{Context, Poll, Waker}};
use pion_native_dev::chat_state::EntryId;

pub(super) type TestWire = Rc<RefCell<VecDeque<(Method, Value, u64)>>>;
fn test_wire(chat: &mut BackendChat) -> TestWire {
    let wire = TestWire::default();
    chat.history_test_wire = Some(wire.clone());
    chat.admission.selected = true;
    wire
}
fn take_read(wire: &TestWire) -> HistoryRequest {
    let (method, params, ticket) = wire.borrow_mut().pop_front().unwrap();
    assert_eq!(method, Method::HistoryPage);
    HistoryRequest { ticket, method, params }
}
fn drain(jobs: &Rc<RefCell<VecDeque<HistoryJob>>>) {
    while !jobs.borrow().is_empty() { execute(jobs); }
}

fn manual_executor(chat: &mut BackendChat) -> Rc<RefCell<VecDeque<HistoryJob>>> {
    let jobs = Rc::new(RefCell::new(VecDeque::new()));
    let queue = jobs.clone();
    chat.set_history_executor(move |job| queue.borrow_mut().push_back(job));
    jobs
}
fn execute(jobs: &Rc<RefCell<VecDeque<HistoryJob>>>) {
    let job = jobs.borrow_mut().pop_front().unwrap();
    job();
}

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
    branch_chunk(request, "r1", 0, offset, next, 2)
}
fn branch_chunk(request: &HistoryRequest, revision: &str, prefix: u64, offset: u64, next: u64, total: u64) -> Response {
    let entries: Vec<_> = (offset..next).map(|n| json!({"type":"message","id":format!("entry-{n}"),
        "message":{"role":"user","content":format!("row {n}")}})).collect();
    Response { connection_epoch: 1, id: request.ticket, ticket: request.ticket, method: request.method,
        result: Ok(json!({"target":request.params["target"],"sourceRevision":revision,
            "transfer":{"snapshotId":request.params["transfer"]["snapshotId"].as_str().unwrap_or("history-11111111-1111-4111-8111-111111111111"),
                "baseRevision":request.params["transfer"]["baseRevision"],
                "prefix":prefix,"offset":offset,"next":next,"total":total,"done":next == total},
            "page":{"entries":entries,"toolResults":[],"start":offset,"end":next,"total":total,"leafId":"leaf","mode":"build"}})) }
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
fn history_work_keeps_the_original_root_and_only_publishes_after_the_terminal_job() {
    let (mut chat, first) = chat();
    let jobs = manual_executor(&mut chat);
    chat.handle_event(OwnerEvent::Response(chunk(&first, 0, 1)));
    assert!(chat.pending.is_empty(), "the actual wire reply has drained");
    assert!(chat.history().unwrap().pending());
    assert_eq!(chat.unread_history_ticket(0), Ok(10));
    assert!(chat.advance_history_load().is_none());
    execute(&jobs);
    assert!(matches!(chat.advance_history_load(), Some(BackendEvent::Changed)));
    assert!(chat.history().unwrap().entries().is_empty());
    // Runtime State during the idle boundary must not discard the only first read.
    chat.history.get_mut("a").unwrap().invalidate_source();
    let next = admit_next(&mut chat);
    chat.handle_event(OwnerEvent::Response(chunk(&next, 1, 2)));
    // Also exercise invalidation after wire settlement, before local adoption.
    chat.history.get_mut("a").unwrap().invalidate_source();
    execute(&jobs); // first job disposes the prior shallow view
    execute(&jobs); // terminal projection
    assert!(chat.history().unwrap().entries().is_empty());
    assert!(matches!(chat.advance_history_load(),
        Some(BackendEvent::HistoryFinished { ticket: 10, accepted: true, current: true })));
    let view = chat.history().unwrap();
    assert_eq!(view.entries().len(), 2);
    assert!(view.index_ticket().is_none());
    assert_eq!(view.retained_index_ticket(), Some(10));
    assert_eq!(view.retained_index().unwrap().landmarks.len(), 2);
    assert_eq!(view.completed_read_ticket(), Some(10));
    assert!(!view.pending());
    assert!(view.needs_source_refresh());
    assert!(chat.history_work.is_empty() && chat.history_continuations.is_empty() && chat.history_roots.is_empty());
    assert!(matches!(chat.turn_history_refresh, TurnHistoryRefresh::Current));
    while !jobs.borrow().is_empty() { execute(&jobs); }
    assert!(chat.advance_history_load().is_none());
}

#[test]
fn terminal_work_rebases_structure_then_patches_latest_stream_text() {
    let (mut chat, first) = chat();
    let jobs = manual_executor(&mut chat);
    let h = chat.history.get_mut("a").unwrap();
    h.domain_state(1, 1, &json!({"sessionId":"a","sessionFile":"/sdk/a.jsonl","liveState":{
        "revision":0,"backendId":"live","cwd":"/work","sessionPath":"/sdk/a.jsonl","events":[]}})).unwrap();
    let push = |chat: &mut BackendChat, revision, mut event: Value| {
        event["_pionLive"] = json!({"revision":revision,"backendId":"live","cwd":"/work","sessionPath":"/sdk/a.jsonl"});
        chat.history.get_mut("a").unwrap().domain_event(1, 1, &event).unwrap();
    };
    chat.handle_event(OwnerEvent::Response(chunk(&first, 0, 2)));
    execute(&jobs); // disk result ready; changes below have not been seen by the worker
    push(&mut chat, 1, json!({"type":"message_start","message":{"role":"assistant","_pionLiveMessageId":"reply","content":"part"}}));
    let h = chat.history().unwrap();
    let live = h.entries()[0].id.clone();
    let key = h.render_key(&live);
    assert!(matches!(chat.advance_history_load(), Some(BackendEvent::Changed)));
    assert_eq!(chat.unread_history_ticket(0), Ok(10));
    assert!(chat.history().unwrap().pending());
    execute(&jobs); // structural rebase ready
    push(&mut chat, 2, json!({"type":"message_update","_pionLiveMessageId":"reply",
        "assistantMessageEvent":{"type":"text_delta","delta":" + latest"}}));
    assert!(matches!(chat.advance_history_load(),
        Some(BackendEvent::HistoryFinished { ticket: 10, accepted: true, current: true })));
    let h = chat.history().unwrap();
    assert_eq!(h.entries().len(), 3);
    assert_eq!(h.entries()[2].text, "part + latest");
    assert_eq!(h.render_key(&live), key);
    assert_eq!(h.completed_read_ticket(), Some(10));
    assert!(!h.pending());
    assert!(chat.history_work.is_empty());
    execute(&jobs); // only deferred destruction remains
    assert!(jobs.borrow().is_empty());
    assert!(chat.advance_history_load().is_none());
}

fn state(revision: u64, events: Value) -> Value {
    json!({"cwd":"/work","sessionId":"a","sessionFile":"/sdk/a.jsonl","isStreaming":true,"liveState":{
        "revision":revision,"backendId":"live","cwd":"/work","sessionPath":"/sdk/a.jsonl","events":events}})
}
fn start(id: &str, text: &str) -> Value {
    json!({"type":"message_start","message":{"role":"assistant","_pionLiveMessageId":id,"content":text}})
}
fn delta(id: &str, text: &str) -> Value {
    json!({"type":"message_update","_pionLiveMessageId":id,"assistantMessageEvent":{"type":"text_delta","delta":text}})
}
fn push(chat: &mut BackendChat, revision: u64, mut value: Value) {
    value["_pionLive"] = json!({"revision":revision,"backendId":"live","cwd":"/work","sessionPath":"/sdk/a.jsonl"});
    assert!(matches!(chat.handle_event(OwnerEvent::Domain(Incoming::Event { connection_epoch:1,
        channel:"pion:agent-event".into(), sequence:revision, value })), Some(BackendEvent::Changed)));
}

#[test]
fn loaded_branch_publishes_structural_state_and_start_on_worker_with_fast_deltas() {
    const TOTAL: u64 = 2200;
    let (mut chat, mut request) = chat();
    let wire = test_wire(&mut chat);
    for offset in (0..TOTAL).step_by(200) {
        let mut chunk = branch_chunk(&request, "r1", 0, offset, offset + 200, TOTAL);
        if offset == 0 {
            let entries = chunk.result.as_mut().unwrap()["page"]["entries"].as_array_mut().unwrap();
            entries[1]["message"] = json!({"role":"assistant","stopReason":"toolUse","content":[
                {"type":"toolCall","id":"call","name":"read"}]});
            entries[2]["message"] = json!({"role":"toolResult","toolCallId":"call","toolName":"read","content":[]});
        }
        chat.handle_event(OwnerEvent::Response(chunk));
        if offset + 200 != TOTAL {
            assert!(chat.advance_history_load().is_none());
            request = take_read(&wire);
        }
    }
    let jobs = manual_executor(&mut chat);
    let h = chat.history().unwrap();
    assert!(h.loaded());
    let user_key = h.render_key(&EntryId::Sdk("entry-0".into()));
    let raw = h.entries().as_ptr();
    let display = h.display_revision();
    let rows = h.entries().len();
    assert!(chat.hydrate(&state(1, json!([start("first", "head")])), true));
    assert_eq!(chat.history().unwrap().display_revision(), display);
    assert!(chat.advance_history_load().is_none());
    assert_eq!(jobs.borrow().len(), 1);
    assert_eq!(chat.history().unwrap().entries().as_ptr(), raw);
    execute(&jobs);
    assert_eq!(chat.history().unwrap().entries().len(), rows);
    assert!(matches!(chat.advance_history_load(), Some(BackendEvent::Changed)));
    let h = chat.history().unwrap();
    assert_eq!(h.entries().len(), rows + 1);
    let id = h.entries().last().unwrap().id.clone();
    let key = h.render_key(&id);
    let raw = h.entries().as_ptr();
    drain(&jobs);

    push(&mut chat, 2, start("second", "other"));
    assert_eq!(chat.history().unwrap().entries().as_ptr(), raw);
    assert!(chat.advance_history_load().is_none());
    execute(&jobs);
    push(&mut chat, 3, delta("first", " + fast"));
    push(&mut chat, 4, delta("second", " + worker catch-up"));
    let h = chat.history().unwrap();
    assert_eq!(h.entries().as_ptr(), raw, "the admitted delta updates one row in place");
    assert_eq!(h.entries().last().unwrap().text, "head + fast");
    assert!(matches!(chat.advance_history_load(), Some(BackendEvent::Changed)));
    let h = chat.history().unwrap();
    assert_eq!(h.entries().len(), rows + 2);
    assert_eq!(h.entries()[rows].text, "head + fast");
    assert_eq!(h.entries()[rows + 1].text, "other + worker catch-up");
    assert_eq!(h.render_key(&id), key);
    assert_eq!(h.tool_activity_groups()[0].user_key, user_key);
    assert_eq!(h.tool_activity_groups()[0].assistant_id, EntryId::Sdk("entry-1".into()));
    assert_eq!(h.render_key(&EntryId::Sdk("entry-0".into())), user_key);
    assert!(wire.borrow().is_empty(), "live publication allocates no business read");
    assert_eq!(jobs.borrow().len(), 1, "old publication is handed to deferred destruction");
}

#[test]
fn live_worker_rejects_old_selection_on_rapid_b_a_and_adopts_current_text() {
    let (mut chat, first) = chat();
    chat.handle_event(OwnerEvent::Response(chunk(&first, 0, 2)));
    let wire = test_wire(&mut chat);
    let jobs = manual_executor(&mut chat);
    assert!(chat.hydrate(&state(1, json!([start("reply", "before")])), true));
    assert!(chat.advance_history_load().is_none());
    let a = chat.selected.clone().unwrap();
    let b = ConversationTarget { cwd: "/work".into(), session_path: Some("/sdk/b.jsonl".into()), session_id: Some("b".into()) };
    chat.activate(Some(("b".into(), b))).unwrap();
    assert!(chat.history().unwrap().entries().is_empty());
    chat.activate(Some((a.route, a.target))).unwrap();
    assert_eq!(chat.revision, 3);
    chat.admission.selected = true;
    assert!(chat.hydrate(&state(2, json!([start("reply", "current")])), true));
    let display = chat.history().unwrap().display_revision();
    execute(&jobs); // old A result completes after A is current again
    assert!(chat.advance_history_load().is_none());
    assert_eq!(chat.history().unwrap().display_revision(), display);
    assert_eq!(chat.history().unwrap().entries().len(), 2);
    push(&mut chat, 3, delta("reply", " + latest"));
    drain(&jobs); // destruction plus the current A worker
    assert!(matches!(chat.advance_history_load(), Some(BackendEvent::Changed)));
    assert_eq!(chat.history().unwrap().entries().last().unwrap().text, "current + latest");
    assert!(wire.borrow().iter().all(|(method, _, _)| matches!(method, Method::ConversationSelect | Method::HistoryPage)));
}

pub(super) fn check_busy_catalog_refresh(mut reject_catalog_b: impl FnMut(&mut BackendChat)) {
    // Exercise both ownership phases and an idle loaded control.
    for phase in ["worker", "between chunks", "idle"] {
        let (mut chat, first) = chat();
        chat.handle_event(OwnerEvent::Response(chunk(&first, 0, 2)));
        let wire = test_wire(&mut chat);
        let jobs = manual_executor(&mut chat);
        let anchor = EntryId::Sdk("entry-0".into());
        let key = chat.history().unwrap().render_key(&anchor);
        let mut interrupted = None;
        if phase != "idle" {
            chat.history.get_mut("a").unwrap().invalidate_source();
            chat.start_initial_history();
            let old = take_read(&wire);
            assert_eq!(old.params["transfer"]["baseRevision"], "r1");
            assert!(!chat.history().unwrap().needs_source_refresh());
            chat.handle_event(OwnerEvent::Response(branch_chunk(&old, "r2", 2, 2, 3, 4)));
            if phase == "between chunks" {
                execute(&jobs);
                assert!(matches!(chat.advance_history_load(), Some(BackendEvent::Changed)));
                assert_eq!(chat.history().unwrap().continuation_root(), Some(old.ticket));
            } else { assert!(chat.history_work.contains_key(&old.ticket)); }
            interrupted = Some(old.ticket);
        }
        reject_catalog_b(&mut chat);
        assert_eq!(chat.route(), Some("a"));
        assert_eq!(chat.revision, 1);
        let h = chat.history().unwrap();
        assert_eq!(h.completed_read_ticket(), Some(10));
        assert_eq!(h.entries().len(), 2);
        // Recovery may resample ordinary read-only State, never a business mutation.
        wire.borrow_mut().retain(|(method, _, _)| *method != Method::State);
        let Some(interrupted) = interrupted else {
            assert!(wire.borrow().is_empty());
            assert_eq!(h.index_ticket(), Some(10));
            continue;
        };
        assert!(h.index().is_none());
        let fresh = take_read(&wire);
        assert!(fresh.ticket > interrupted);
        assert_eq!(fresh.params["target"], first.params["target"]);
        assert_eq!(fresh.params["transfer"], json!({"snapshotId":null,"offset":0,"baseRevision":null}));
        drain(&jobs);
        assert!(matches!(chat.advance_history_load(), Some(BackendEvent::Changed))); // discard retired worker/gap
        assert!(wire.borrow().is_empty(), "old suffix stays retired");
        let mut fresh_chunk = branch_chunk(&fresh, "r3", 0, 0, 3, 4);
        fresh_chunk.result.as_mut().unwrap()["transfer"]["snapshotId"] = json!("history-22222222-2222-4222-8222-222222222222");
        chat.handle_event(OwnerEvent::Response(fresh_chunk));
        drain(&jobs); // retired result destruction may still be queued ahead of the new root
        assert!(matches!(chat.advance_history_load(), Some(BackendEvent::Changed)));
        assert!(chat.advance_history_load().is_none());
        let next = take_read(&wire);
        assert_eq!(next.params["transfer"]["offset"], 3);
        assert_eq!(next.params["transfer"]["snapshotId"], "history-22222222-2222-4222-8222-222222222222");
        let mut tail = branch_chunk(&next, "r3", 0, 3, 4, 4);
        tail.result.as_mut().unwrap()["page"]["entries"][0]["message"]["content"] = json!("fresh suffix");
        chat.handle_event(OwnerEvent::Response(tail));
        drain(&jobs);
        assert!(matches!(chat.advance_history_load(), Some(BackendEvent::Changed)));
        let h = chat.history().unwrap();
        assert_eq!(h.index_ticket(), Some(fresh.ticket));
        assert_eq!(h.index().unwrap().source_revision, "r3");
        assert_eq!(h.index().unwrap().landmarks.len(), 4);
        assert_eq!(h.entries()[3].text, "fresh suffix");
        assert_eq!(h.render_key(&anchor), key);
        assert!(!h.needs_source_refresh());
        assert!(wire.borrow().is_empty());
    }
}

fn context_chunk(request: &HistoryRequest) -> Response {
    assert_eq!(request.params["context"], true);
    let mut response = chunk(request, 0, 2);
    let result = response.result.as_mut().unwrap();
    result["context"] = json!(true);
    result["transfer"]["next"] = json!(0);
    result["transfer"]["done"] = json!(false);
    result["page"]["entries"].as_array_mut().unwrap().remove(0);
    result["page"]["end"] = json!(1);
    result["page"]["total"] = json!(1);
    response
}

fn start_driver<'a, F: Future<Output = Result<HistoryReadResponse, &'static str>> + 'a>(
    chat: &mut BackendChat, response: Response, cancel: &'a Arc<AtomicBool>, read: impl FnMut(Value) -> F + 'a,
) -> Pin<Box<dyn Future<Output = ()> + 'a>> {
    let ticket = response.ticket;
    let pending = chat.pending.remove(&ticket).unwrap();
    let root = chat.history_roots.remove(&ticket).unwrap();
    let anchor = pending.anchor.clone();
    let browser = chat.history.get_mut("a").unwrap().take_response_work();
    let (send, result) = mpsc::channel();
    chat.history_work.insert(ticket, HistoryWork { root, pending, result, cancel: Some(HistoryCancel(cancel.clone())) });
    Box::pin(history_transport::drive_with(browser, response, anchor, root, cancel, None, send, read))
}

#[test]
fn private_page_local_failure_settles_projection_and_allows_explicit_retry() {
    for loaded in [false, true] {
        for wrong_epoch in [false, true] {
            let (mut chat, mut request) = chat();
            let wire = test_wire(&mut chat);
            if loaded {
                chat.handle_event(OwnerEvent::Response(chunk(&request, 0, 2)));
                chat.read_history(HistoryAction::Latest, None).unwrap();
                request = take_read(&wire);
            }
            let root = request.ticket;
            let first = if loaded { branch_chunk(&request, "r2", 0, 0, 1, 2) } else { context_chunk(&request) };
            let h = chat.history.get_mut("a").unwrap();
            h.domain_state(1, 1, &state(1, json!([start("reply", "before")]))).unwrap();
            let cancel = Arc::new(AtomicBool::new(false));
            let mut worker = start_driver(&mut chat, first, &cancel, |params| {
                assert_eq!(params["transfer"]["offset"], u64::from(loaded));
                ready(if wrong_epoch {
                    Ok(HistoryReadResponse { connection_epoch: 2, id: 1, result: Ok(Value::Null) })
                } else { Err("history response unverified") })
            });
            assert!(worker.as_mut().poll(&mut Context::from_waker(Waker::noop())).is_ready());
            if !loaded { assert!(matches!(chat.advance_history_load(), Some(BackendEvent::Changed))); }
            let mut latest = delta("reply", " + latest");
            latest["_pionLive"] = json!({"revision":2,"backendId":"live","cwd":"/work","sessionPath":"/sdk/a.jsonl"});
            chat.history.get_mut("a").unwrap().domain_event(1, 1, &latest).unwrap();
            let key = chat.history().unwrap().render_key(&EntryId::Sdk("entry-1".into()));
            assert!(key.is_some());
            assert!(matches!(chat.advance_history_load(), Some(BackendEvent::HistoryFinished {
                ticket, accepted: false, current: true,
            }) if ticket == root));
            let h = chat.history().unwrap();
            assert!(!h.pending());
            assert_eq!(h.error(), Some("history projection failed"));
            assert_eq!(h.is_context_preview(), !loaded);
            assert_eq!(h.completed_read_ticket(), loaded.then_some(10));
            assert_eq!(h.index_ticket(), loaded.then_some(10));
            assert_eq!(h.source_revision(), Some("r1"));
            assert_eq!(h.render_key(&EntryId::Sdk("entry-1".into())), key);
            assert_eq!(h.entries().last().unwrap().text, "before + latest");
            chat.start_initial_history();
            assert!(wire.borrow().is_empty() && chat.history_read_roots().is_empty());
            assert_eq!(chat.read_history(HistoryAction::Latest, None), Ok(root + 2));
        }
    }
}

#[test]
fn changed_source_cancels_loaded_worker_but_allows_first_body_to_finish() {
    for loaded in [false, true] {
        let (mut chat, mut request) = chat();
        let wire = test_wire(&mut chat);
        if loaded {
            chat.handle_event(OwnerEvent::Response(chunk(&request, 0, 2)));
            chat.read_history(HistoryAction::Latest, None).unwrap();
            request = take_read(&wire);
        }
        let root = request.ticket;
        let revision = if loaded { "r2" } else { "r1" };
        let first = branch_chunk(&request, revision, 0, 0, 1, 3);
        let release = &Cell::new(false);
        let calls = Cell::new(0);
        let mut cx = Context::from_waker(Waker::noop());
        let cancel = Arc::new(AtomicBool::new(false));
        let mut worker = start_driver(&mut chat, first, &cancel, |params| {
            calls.set(calls.get() + 1);
            let offset = params["transfer"]["offset"].as_u64().unwrap();
            assert_eq!(offset, calls.get());
            let request = HistoryRequest { ticket: root + offset, method: Method::HistoryPage, params };
            let mut response = Some(branch_chunk(&request, revision, 0, offset, offset + 1, 3));
            poll_fn(move |_| {
                if !release.get() { return Poll::Pending; }
                let response = response.take().unwrap();
                Poll::Ready(Ok(HistoryReadResponse { connection_epoch: 1, id: offset, result: response.result }))
            })
        });
        assert!(worker.as_mut().poll(&mut cx).is_pending());
        chat.history.get_mut("a").unwrap().invalidate_source();
        assert!(chat.advance_history_load().is_none());
        assert_eq!(cancel.load(Ordering::Acquire), loaded);
        assert!(chat.history().unwrap().pending());
        assert!(worker.as_mut().poll(&mut cx).is_pending(), "the original page still owns its await");
        release.set(true);
        assert!(worker.as_mut().poll(&mut cx).is_ready());
        assert_eq!(calls.get(), if loaded { 1 } else { 2 });
        assert!(matches!(chat.advance_history_load(), Some(BackendEvent::HistoryFinished {
            ticket, accepted, current: true,
        }) if ticket == root && accepted != loaded));
        let h = chat.history().unwrap();
        assert!(h.loaded() && !h.pending() && h.needs_source_refresh() && h.error().is_none());
        assert_eq!(h.completed_read_ticket(), Some(10));
        assert_eq!(h.entries().len(), if loaded { 2 } else { 3 });
        assert!(chat.history_read_roots().is_empty() && wire.borrow().is_empty());
    }
}

#[test]
fn disconnected_worker_releases_root_and_allows_explicit_retry() {
    let (mut chat, first) = chat();
    let jobs = manual_executor(&mut chat);
    chat.handle_event(OwnerEvent::Response(chunk(&first, 0, 2)));
    drop(jobs.borrow_mut().pop_front().unwrap());
    assert!(matches!(chat.advance_history_load(),
        Some(BackendEvent::HistoryFinished { ticket: 10, accepted: false, current: true })));
    let h = chat.history().unwrap();
    assert!(!h.pending() && !h.loaded());
    assert_eq!(h.completed_read_ticket(), None);
    assert_eq!(h.error(), Some("history projection failed"));
    assert!(matches!(chat.turn_history_refresh, TurnHistoryRefresh::Failed));
    assert!(chat.history_work.is_empty() && chat.history_roots.is_empty() && chat.history_continuations.is_empty());
    assert!(chat.advance_history_load().is_none());
    // Positive local admission; transport remains a pure manual fixture.
    let retry = chat.history.get_mut("a").unwrap().begin(HistoryAction::Latest, 11).unwrap();
    assert_eq!(retry.ticket, 11);
    assert_eq!(chat.history().unwrap().error(), None);
}

#[test]
fn reserved_catalog_revision_retires_old_history_but_not_current_send_identity() {
    let (mut chat, first) = chat();
    let jobs = manual_executor(&mut chat);
    chat.handle_event(OwnerEvent::Response(chunk(&first, 0, 2)));
    execute(&jobs); // a done result is already parked at the receiver
    let old_scope = chat.selected.clone();
    let send = Pending { method: Method::ConversationSend, scope: old_scope, visibility: 0,
        anchor: None, explicit_history: false, history_retired: false, runtime_changed: false };
    // begin_catalog_open reserves this way after the actual owner admits Select.
    chat.retire_selected_history();
    chat.advance().unwrap();
    assert!(chat.current(&send));
    assert!(matches!(chat.advance_history_load(),
        Some(BackendEvent::HistoryFinished { ticket: 10, accepted: false, current: false })));
    assert!(chat.history().unwrap().entries().is_empty());
    assert!(chat.history().unwrap().index().is_none());
    assert!(!chat.history().unwrap().pending());
}

#[test]
fn reserved_revision_does_not_continue_a_staged_root() {
    let (mut chat, first) = chat();
    chat.handle_event(OwnerEvent::Response(chunk(&first, 0, 1)));
    // A workbench reservation advances without marking old history pending.
    chat.advance().unwrap();
    assert!(matches!(chat.advance_history_load(),
        Some(BackendEvent::HistoryFinished { ticket: 10, accepted: false, current: false })));
    assert_eq!(chat.tickets.get(), 10);
    assert!(chat.pending.is_empty());
    assert!(!chat.history().unwrap().pending());
    assert!(matches!(chat.turn_history_refresh, TurnHistoryRefresh::Failed));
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
