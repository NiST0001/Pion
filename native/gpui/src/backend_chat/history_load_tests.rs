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
    pion_native_dev::agent_wire::validate_request(AgentMode::Interactive, method, &params).unwrap();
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
#[test]
fn tool_disclosure_reads_one_result_without_replacing_the_window() {
    let (mut chat, wire, scope) = windowed_chat();
    chat.start_initial_history();
    let initial = take_read(&wire);
    let mut result = json!({"type":"message","id":"result","message":{"role":"toolResult","toolName":"read",
        "toolCallId":"call","content":[],"isError":false,"_pionToolSummary":"输出已省略（1 段文本）"}});
    let rows = json!([{"type":"message","id":"user","message":{"role":"user","content":"u"}},
        {"type":"message","id":"assistant","message":{"role":"assistant","content":[
            {"type":"toolCall","id":"call","name":"read","_pionToolInput":{"version":1,"path":"src/main.rs",
                "parameters":"起始行 7 · 上限 20"}}],"stopReason":"toolUse"}},result]);
    chat.handle_event(OwnerEvent::Response(Response { connection_epoch: 1, id: 1, ticket: initial.ticket,
        method: Method::HistoryPage, result: Ok(json!({"target":initial.params["target"],"sourceRevision":"r1",
            "page":{"start":1,"end":4,"total":4,"leafId":"result","entries":rows,"toolResults":[],"mode":"build"}})) }));
    let source = |chat: &BackendChat| {
        let group = &chat.tool_activity_groups()[0];
        assert_eq!(group.calls[0].path.as_deref(), Some("src/main.rs"));
        assert_eq!(group.calls[0].parameters.as_deref(), Some("起始行 7 · 上限 20"));
        assert_eq!(group.summary.read_paths, 1);
        chat.output_detail(group, &group.calls[0]).unwrap()
    };
    let OutputDetail::Deferred(key) = source(&chat) else { panic!() };
    assert!(wire.borrow().is_empty());
    chat.request_output(key.clone());
    chat.request_output(key.clone());
    let request = take_read(&wire);
    assert_eq!(request.params["toolResult"], "result");
    assert_eq!(request.params["sourceRevision"], "r1");
    assert_eq!(request.params["limit"], 1);
    assert!(!chat.history().unwrap().pending());
    result["message"]["_pionToolOutput"] = json!({"version":1,"text":"real output","omitted":false});
    chat.handle_event(OwnerEvent::Response(Response { connection_epoch: 1, id: 2, ticket: request.ticket,
        method: Method::HistoryPage, result: Ok(json!({"sourceRevision":"r1","page":{"entries":[result]}})) }));
    chat.advance_history_load();
    assert!(matches!(source(&chat), OutputDetail::Text(t) if &*t == "real output"));
    assert_eq!(chat.history().unwrap().completed_read_ticket(), Some(initial.ticket));
    chat.request_output(key.clone());
    assert!(wire.borrow().is_empty());
    chat.read_history(HistoryAction::ExtendOlder, Some("user")).unwrap();
    let older = take_read(&wire);
    assert_eq!(older.params["limit"], 1);
    chat.handle_event(OwnerEvent::Response(Response { connection_epoch: 1, id: 3, ticket: older.ticket,
        method: Method::HistoryPage, result: Ok(json!({"target":older.params["target"],"sourceRevision":"r1",
            "page":{"start":0,"end":1,"total":4,"leafId":"result","entries":[
                {"type":"message","id":"earlier","message":{"role":"user","content":"earlier"}}],
                "toolResults":[],"mode":"build"}})) }));
    assert_eq!(chat.history().unwrap().completed_read_ticket(), Some(older.ticket));
    let OutputDetail::Text(original) = source(&chat) else { panic!() };
    assert_eq!(&*original, "real output");
    assert!(wire.borrow().is_empty());

    // B deliberately has the same revision, assistant, call and result IDs.
    let switch = |chat: &mut BackendChat, next: Selection| {
        chat.retire_display();
        chat.revision = next.revision;
        chat.selected = Some(next.clone());
        chat.admission.selected = true;
        chat.activate_history(&next).unwrap();
        chat.start_initial_history();
    };
    let page = |read: &HistoryRequest, revision: &str| OwnerEvent::Response(Response {
        connection_epoch: 1, id: read.ticket, ticket: read.ticket, method: Method::HistoryPage,
        result: Ok(json!({"target":read.params["target"],"sourceRevision":revision,
            "page":{"start":1,"end":4,"total":4,"leafId":"result","entries":rows,"toolResults":[],"mode":"build"}})),
    });
    switch(&mut chat, Selection { route: "b".into(), revision: 2, target: ConversationTarget {
        cwd: "/work".into(), session_path: Some("/sdk/b.jsonl".into()), session_id: Some("b".into()),
    } });
    chat.handle_event(page(&take_read(&wire), "r1"));
    let OutputDetail::Deferred(other) = source(&chat) else { panic!() };
    chat.request_output(other);
    let late = take_read(&wire);

    switch(&mut chat, Selection { revision: 3, ..scope });
    assert!(chat.history().unwrap().showing_retained_page());
    chat.request_output(key.clone());
    assert!(wire.borrow().is_empty());
    let jobs = manual_executor(&mut chat);
    let refresh = |chat: &mut BackendChat| {
        chat.read_history(HistoryAction::RefreshTail { entry_id: "user".into() }, None).unwrap();
        take_read(&wire)
    };
    let back = refresh(&mut chat);
    assert_eq!(back.params["cachedRevision"], "r1");
    chat.handle_event(OwnerEvent::Response(Response { connection_epoch: 1, id: back.ticket, ticket: back.ticket,
        method: Method::HistoryPage, result: Ok(json!({"target":back.params["target"], "sourceRevision":"r1",
            "retainedWindow":{"total":4,"leafId":"result"}})) }));
    drain(&jobs);
    chat.advance_history_load();
    result["message"]["_pionToolOutput"]["text"] = json!("B only");
    chat.handle_event(OwnerEvent::Response(Response { connection_epoch: 1, id: late.ticket, ticket: late.ticket,
        method: Method::HistoryPage, result: Ok(json!({"sourceRevision":"r1","page":{"entries":[result]}})) }));
    drain(&jobs);
    chat.advance_history_load();
    assert!(matches!(source(&chat), OutputDetail::Text(text) if Arc::ptr_eq(&text, &original)));
    assert!(wire.borrow().is_empty());

    let changed = refresh(&mut chat);
    chat.handle_event(page(&changed, "r2"));
    drain(&jobs);
    chat.advance_history_load();
    let OutputDetail::Deferred(updated) = source(&chat) else { panic!() };
    chat.request_output(key);
    assert!(wire.borrow().is_empty());
    chat.request_output(updated);
    assert_eq!(take_read(&wire).params["sourceRevision"], "r2");
}

#[test]
fn cold_window_publishes_before_receipts_and_reuses_wire_rows_on_reselection() {
    let mut chat = BackendChat::new(Rc::new(RefCell::new(ReadOnlyOwner::new_interactive(1))), "/work".into()).unwrap();
    let wire = test_wire(&mut chat);
    let mut scope = Selection { route: "a".into(), revision: 1, target: ConversationTarget {
        cwd: "/work".into(), session_path: Some("/sdk/a.jsonl".into()), session_id: Some("a".into()),
    } };
    chat.revision = 1;
    chat.selected = Some(scope.clone());
    chat.activate_history(&scope).unwrap();
    chat.start_initial_history();
    let request = take_read(&wire);
    let mut response = branch_chunk(&request, "r1", 0, 99, 101, 101);
    let page = response.result.as_mut().unwrap();
    page.as_object_mut().unwrap().remove("transfer");
    page["rowKeys"] = json!(["k99","k100"]);
    let mut enriched = page.clone();
    page["windowPreview"] = json!(true);
    enriched["page"]["entries"] = json!([]);
    let cancel = Arc::new(AtomicBool::new(false));
    let mut driver = start_driver(&mut chat, response, &cancel, |params| {
        assert_eq!(params["windowKeys"], json!(["k100","k99"]));
        assert!(params.get("windowPreview").is_none() && params.get("transfer").is_none());
        ready(Ok(HistoryReadResponse { connection_epoch: 1, id: 22, result: Ok(enriched.clone()) }))
    });
    assert!(driver.as_mut().poll(&mut Context::from_waker(Waker::noop())).is_ready());
    drop(driver);
    chat.advance_history_load();
    assert!(chat.history().unwrap().is_context_preview());
    assert_eq!(chat.history().unwrap().entries()[0].text, "row 99");
    assert_eq!(chat.history().unwrap().completed_read_ticket(), None);
    chat.advance_history_load();
    assert!(!chat.history().unwrap().is_context_preview());
    assert_eq!(chat.history().unwrap().completed_read_ticket(), Some(request.ticket));
    chat.retire_selected_history();
    scope.revision = 2;
    chat.revision = 2;
    chat.selected = Some(scope.clone());
    chat.activate_history(&scope).unwrap();
    chat.start_initial_history();
    assert!(wire.borrow().is_empty(), "the measured viewport chooses the refresh");
    let cached = chat.history().unwrap();
    assert!(cached.showing_retained_page());
    assert_eq!(cached.document_selection, 1);
    assert_eq!(cached.completed_read_ticket(), None);
    chat.read_history(HistoryAction::RefreshTail { entry_id: "entry-99".into() }, None).unwrap();
    let warm = take_read(&wire);
    assert_eq!(warm.params["cachedRevision"], "r1");
    assert_eq!(warm.params["windowKeys"], json!(["k100","k99"]));
    assert_eq!(chat.history().unwrap().entries()[0].text, "row 99");
    let mut delta = branch_chunk(&warm, "r2", 0, 101, 102, 102);
    let value = delta.result.as_mut().unwrap();
    value.as_object_mut().unwrap().remove("transfer");
    value["rowKeys"] = json!(["k99","k100","k101"]);
    value["page"]["start"] = json!(99);
    chat.handle_event(OwnerEvent::Response(delta));
    assert!(!chat.history().unwrap().showing_retained_page());
    assert_eq!(chat.history().unwrap().document_selection, 1);
    assert_eq!(chat.history().unwrap().entries().iter().map(|row| row.text.as_str()).collect::<Vec<_>>(),
        ["row 99","row 100","row 101"]);
}

fn windowed_chat() -> (BackendChat, TestWire, Selection) {
    let owner = Rc::new(RefCell::new(ReadOnlyOwner::new_interactive(1)));
    let mut chat = BackendChat::new(owner, "/work".into()).unwrap();
    let wire = test_wire(&mut chat);
    let scope = Selection { route: "a".into(), revision: 1, target: ConversationTarget {
        cwd: "/work".into(), session_path: Some("/sdk/a.jsonl".into()), session_id: Some("a".into()),
    } };
    chat.revision = 1;
    chat.selected = Some(scope.clone());
    chat.activate_history(&scope).unwrap();
    (chat, wire, scope)
}

#[test]
fn keyword_pages_cover_the_branch_from_a_short_tail() {
    let (mut chat, wire, _) = windowed_chat();
    let jobs = manual_executor(&mut chat);
    chat.start_initial_history();
    for (start, end) in [(161, 170), (81, 161), (1, 81), (0, 1)] {
        if start != 161 { chat.read_history(HistoryAction::Older, None).unwrap(); }
        let request = take_read(&wire);
        let mut response = branch_chunk(&request, "r1", 0, start, end, 170);
        response.result.as_mut().unwrap().as_object_mut().unwrap().remove("transfer");
        chat.handle_event(OwnerEvent::Response(response));
        drain(&jobs);
        chat.advance_history_load();
        let h = chat.history().unwrap();
        assert_eq!(h.entries().len() as u64, 170 - start);
        assert_eq!(h.can_older(), start > 0);
    }
    assert_eq!(chat.history().unwrap().entries()[0].text, "row 0");
}

#[test]
fn interactive_history_loads_only_the_tail_and_requested_windows() {
    let (mut chat, wire, mut scope) = windowed_chat();
    let jobs = manual_executor(&mut chat);
    let accept = |chat: &mut BackendChat, request: HistoryRequest, start, end, display: std::ops::Range<u64>| {
        let mut response = branch_chunk(&request, "r1", 0, start, end, 500);
        response.result.as_mut().unwrap().as_object_mut().unwrap().remove("transfer");
        chat.handle_event(OwnerEvent::Response(response));
        drain(&jobs);
        chat.advance_history_load();
        let h = chat.history().unwrap();
        assert_eq!(h.completed_read_ticket(), Some(request.ticket), "{:?}", h.error());
        let cursor = h.cursor().unwrap();
        assert_eq!(cursor.start..cursor.end, display);
        assert_eq!(h.entries().len() as u64, display.end - display.start);
        assert_eq!(h.entries()[0].text, format!("row {}", display.start));
        assert!(!h.pending() && !h.has_continuation());
        assert!(wire.borrow().is_empty());
    };
    chat.start_initial_history();
    let tail = take_read(&wire);
    assert_eq!(tail.params["windowed"], true);
    assert!(tail.params["before"].is_null() && tail.params.get("transfer").is_none());
    assert_eq!(tail.params["limit"], 80);
    // A large last entry can leave a short page. No gap before it.
    accept(&mut chat, tail, 495, 500, 495..500);
    chat.start_initial_history();
    assert!(wire.borrow().is_empty());
    chat.read_history(HistoryAction::Index, None).unwrap();
    let (method, params, ticket) = wire.borrow_mut().pop_front().unwrap();
    assert_eq!(method, Method::HistoryIndex);
    assert_eq!(params["windowed"], true);
    assert_eq!(params["sourceRevision"], "r1");
    chat.handle_event(OwnerEvent::Response(Response { connection_epoch: 1, id: ticket, ticket, method,
        result: Ok(json!({"target":params["target"],"sourceRevision":"r1",
            "index":{"sessionPath":"/sdk/a.jsonl","totalEntries":500,"leafId":"leaf",
                "landmarks":[{"entryId":"entry-35","entryIndex":35,"ordinal":1,"snippet":"jump"}]}})) }));
    drain(&jobs);
    chat.advance_history_load();
    assert_eq!(chat.history().unwrap().entries().len(), 5);
    assert!(chat.can_overlap_history(&HistoryAction::ScrollOlder, "entry-495"));
    chat.prefetch_history(HistoryAction::ScrollOlder);
    let earlier = take_read(&wire);
    assert_eq!(earlier.params["before"], 495);
    assert_eq!(earlier.params["limit"], 40);
    let mut ready = branch_chunk(&earlier, "r1", 0, 455, 495, 500);
    ready.result.as_mut().unwrap().as_object_mut().unwrap().remove("transfer");
    chat.handle_event(OwnerEvent::Response(ready));
    assert_eq!(chat.history().unwrap().entries().len(), 5);
    assert!(!chat.history().unwrap().pending());
    assert_eq!(chat.read_history(HistoryAction::ScrollOlder, Some("entry-495")).unwrap(), earlier.ticket);
    assert!(wire.borrow().is_empty());
    drain(&jobs);
    chat.advance_history_load();
    assert_eq!(chat.history().unwrap().entries()[0].text, "row 455");
    chat.read_history(HistoryAction::Jump { entry_id: "entry-35".into() }, Some("entry-35")).unwrap();
    let jump = take_read(&wire);
    assert_eq!(jump.params["before"], 115);
    accept(&mut chat, jump, 35, 115, 35..115);
    assert_eq!(chat.history().unwrap().navigation_index_ticket(), Some(ticket));
    let anchor = EntryId::Sdk("entry-105".into());
    let key = chat.history().unwrap().render_key(&anchor).unwrap();
    for (action, start, end, display) in [
        (HistoryAction::ExtendNewer, 115, 155, 35..155),
        (HistoryAction::ExtendNewer, 155, 195, 35..195),
        (HistoryAction::ExtendNewer, 195, 235, 35..235),
        (HistoryAction::ExtendOlder, 0, 35, 0..235),
    ] {
        chat.prefetch_history(action.clone());
        let next = take_read(&wire);
        assert_eq!(next.params["before"], end);
        assert_eq!(next.params["limit"], end - start);
        assert_eq!(chat.read_history(action, Some("entry-105")).unwrap(), next.ticket);
        assert!(wire.borrow().is_empty());
        accept(&mut chat, next, start, end, display);
        assert_eq!(chat.history().unwrap().render_key(&anchor), Some(key));
    }
    for (action, anchor, display) in [
        (HistoryAction::Latest, None, 455..500),
        (HistoryAction::Jump { entry_id: "entry-35".into() }, Some("entry-35"), 0..235),
    ] {
        let ticket = chat.read_history(action, anchor).unwrap();
        assert!(wire.borrow().is_empty(), "retained destination was read again");
        drain(&jobs);
        chat.advance_history_load();
        let h = chat.history().unwrap();
        assert_eq!(h.completed_read_ticket(), Some(ticket));
        let cursor = h.cursor().unwrap();
        assert_eq!(cursor.start..cursor.end, display);
    }
    for start in (235..455).step_by(40) {
        chat.read_history(HistoryAction::ExtendNewer, Some("entry-35")).unwrap();
        let read = take_read(&wire);
        let end = (start + 40).min(455);
        assert_eq!(read.params["before"], end);
        assert_eq!(read.params["limit"], end - start);
        accept(&mut chat, read, start, end, 0..if end == 455 { 500 } else { end });
    }
    assert!(!chat.history().unwrap().can_newer());
    assert!(!chat.history().unwrap().can_older());
    let before_reselect = chat.history().unwrap().render_key(&anchor).unwrap();
    chat.retire_selected_history();
    scope.revision = 2;
    chat.revision = 2;
    chat.selected = Some(scope.clone());
    chat.activate_history(&scope).unwrap();
    chat.start_initial_history();
    assert_eq!(chat.unread_history_ticket(0), Ok(None));
    assert!(wire.borrow().is_empty());
    chat.read_history(HistoryAction::RefreshTail { entry_id: "entry-495".into() }, None).unwrap();
    let reopened = take_read(&wire);
    assert_eq!(reopened.params["target"]["selectionRevision"], 2);
    assert_eq!(reopened.params["cachedRevision"], "r1");
    let rows = chat.history().unwrap().entries().as_ptr();
    let displayed = chat.history().unwrap().display_revision();
    chat.handle_event(OwnerEvent::Response(Response { connection_epoch: 1, id: reopened.ticket,
        ticket: reopened.ticket, method: Method::HistoryPage,
        result: Ok(json!({"target":reopened.params["target"],"sourceRevision":"r1",
            "retainedWindow":{"total":500,"leafId":"leaf"}})) }));
    drain(&jobs);
    chat.advance_history_load();
    let h = chat.history().unwrap();
    assert_eq!(h.entries().as_ptr(), rows);
    assert_eq!(h.display_revision(), displayed);
    assert_eq!(h.entries().len(), 500);
    assert_eq!(h.completed_read_ticket(), Some(reopened.ticket));
    assert_eq!(h.index_ticket(), Some(reopened.ticket));
    assert_eq!(h.render_key(&anchor), Some(before_reselect));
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
    assert_eq!(chat.unread_history_ticket(0), Ok(Some(10)));
    let next = admit_next(&mut chat);
    assert_eq!(chat.unread_history_ticket(0), Ok(Some(10)));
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
    assert_eq!(chat.unread_history_ticket(0), Ok(Some(10)));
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
    assert_eq!(chat.unread_history_ticket(0), Ok(Some(10)));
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
fn run_phase_follows_the_selected_live_revision_and_restores_without_replaying_speech() {
    let (mut chat, first) = chat();
    chat.handle_event(OwnerEvent::Response(chunk(&first, 0, 2)));
    test_wire(&mut chat);
    let mut snapshot = state(3, json!([start("reply", "")]));
    snapshot["liveState"]["activity"] = json!({"kind":"thinking"});
    assert!(chat.hydrate(&snapshot, true));
    assert_eq!(chat.run_phase(), RunPhase::Thinking);
    let mut tool = json!({"type":"tool_execution_start","toolName":"read","toolCallId":"call",
        "_pionLive":{"revision":4,"backendId":"live","cwd":"/work","sessionPath":"/sdk/other.jsonl",
            "activity":{"kind":"tool","name":"read","count":1}}});
    assert!(!chat.live_event(&tool));
    assert_eq!(chat.run_phase(), RunPhase::Thinking);
    tool["_pionLive"]["sessionPath"] = json!("/sdk/a.jsonl");
    assert!(chat.live_event(&tool));
    assert!(!chat.hydrate(&snapshot, true));
    assert_eq!(chat.run_phase(), RunPhase::Tool { name: "read".into(), count: 1 });
    assert!(chat.last_reply_at().is_none());
    push(&mut chat, 5, json!({"type":"agent_settled"}));
    assert_eq!(chat.run_phase(), RunPhase::Working);
}

#[test]
fn reply_meter_uses_only_accepted_live_text_from_the_selected_run() {
    let (mut chat, first) = chat();
    chat.handle_event(OwnerEvent::Response(chunk(&first, 0, 2)));
    test_wire(&mut chat);
    assert!(chat.hydrate(&state(1, json!([start("reply", "snapshot")])), true));
    push(&mut chat, 2, delta("reply", ""));
    push(&mut chat, 3, delta("unowned", "wrong"));
    push(&mut chat, 4, json!({"type":"message_update", "_pionLiveMessageId":"reply",
        "assistantMessageEvent":{"type":"thinking_delta", "delta":"thinking"}}));
    assert!(chat.last_reply_at().is_none());
    push(&mut chat, 5, delta("reply", "正文"));
    assert!(chat.last_reply_at().is_some());
    push(&mut chat, 6, json!({"type":"agent_settled"}));
    assert!(chat.last_reply_at().is_none());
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
    let before_catch_up = h.display_revision();
    assert!(matches!(chat.advance_history_load(), Some(BackendEvent::Changed)));
    let h = chat.history().unwrap();
    assert_eq!(h.entries().len(), rows + 2);
    assert_eq!(h.entries()[rows].text, "head + fast");
    assert_eq!(h.entries()[rows + 1].text, "other + worker catch-up");
    assert!(h.assistant_delta(before_catch_up).is_none(), "structural worker needs full projection");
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
