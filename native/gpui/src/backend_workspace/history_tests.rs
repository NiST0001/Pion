use super::*;
use crate::chat_view::ChatView;
use history_rail::ActiveEntry;
use pion_native_dev::{agent_wire::Response, history_browser::{HistoryRequest, HistoryTarget}};
use serde_json::{Value, json};

const SELECTION: u64 = 1;
const ROOT: u64 = 10;
const FIRST: &str = "sdk-first";
const MIDDLE: &str = "sdk-middle";
const TAIL: &str = "sdk-tail";
const SNAPSHOT: &str = "history-11111111-1111-4111-8111-111111111111";

fn browser(session: &str, selection: u64) -> HistoryBrowser {
    HistoryBrowser::new_complete(HistoryTarget { cwd: "/work".into(),
        session_path: format!("/sdk/{session}.jsonl"), session_id: session.into() }, 1, selection).unwrap()
}

fn sdk_user(id: &str) -> Value {
    json!({"type":"message","id":id,"message":{"role":"user","content":format!("Body for {id}")}})
}

fn page(request: &HistoryRequest, context: bool, rows: Vec<Value>) -> Response {
    let count = rows.len();
    let mut data = json!({"target":request.params["target"],"sourceRevision":"frozen",
        "transfer":{"snapshotId":SNAPSHOT,"baseRevision":null,"prefix":0,"offset":0,
            "next":if context { 0 } else { count },"total":4,"done":!context},
        "page":{"entries":rows,"toolResults":[],"start":0,"end":count,
            "total":count,"leafId":TAIL,"mode":"build"}});
    if context { data["context"] = json!(true); }
    Response { connection_epoch: 1, id: request.ticket, ticket: request.ticket, method: request.method, result: Ok(data) }
}

fn early(users: &[(&str, usize)]) -> (HistoryBrowser, HistoryBrowser) {
    let mut front = browser("a", SELECTION);
    let root = front.begin(HistoryAction::Latest, ROOT).unwrap();
    let mut work = front.take_response_work();
    assert!(!work.receive(page(&root, true, vec![sdk_user(TAIL)])));
    assert!(front.adopt_context_preview(ROOT, &work));
    let mut read = work.context_index_read(ROOT).unwrap();
    let params = read.params();
    let landmarks: Vec<_> = users.iter().enumerate().map(|(n, (id, position))|
        json!({"entryId":id,"entryIndex":position,"ordinal":n + 1,"snippet":format!("Early {id}")})).collect();
    let count = landmarks.len();
    let index = read.append(&json!({"target":params["target"],"sourceRevision":"frozen",
        "index":{"sessionPath":"/sdk/a.jsonl","leafId":TAIL,"totalEntries":4,"landmarks":landmarks},
        "indexPage":{"start":0,"end":count,"total":count}})).unwrap().unwrap();
    assert!(front.adopt_context_index(ROOT, ROOT, index).is_ok());
    (front, work)
}

fn finish(mut work: HistoryBrowser, middle_user: bool) -> HistoryBrowser {
    let next = work.load_continuation(ROOT + 1).unwrap();
    let middle = if middle_user { sdk_user(MIDDLE) } else {
        json!({"type":"message","id":MIDDLE,"message":{"role":"assistant","content":"Reply","stopReason":"stop"}})
    };
    assert!(work.receive(page(&next, false, vec![sdk_user(FIRST), middle,
        json!({"type":"compaction","id":"boundary","parentId":MIDDLE,"summary":"SDK summary"}), sdk_user(TAIL)])));
    work
}

fn navigation(selection: u64) -> HistoryNavigation {
    let mut nav = HistoryNavigation::default();
    assert!(nav.synchronize(selection, true));
    nav
}

fn assert_retained(rail: &history_rail::Projection, ticket: u64) {
    assert_eq!(rail.ticket, ticket);
    assert_ne!(rail.active, ActiveEntry::SourcePending);
    assert!(!rail.busy, "the accepted display remains locally readable");
}

#[test]
fn short_window_fill_requires_new_physical_progress_and_stops_at_the_first_entry() {
    let mut b = HistoryBrowser::new_windowed(browser("a", SELECTION).target().clone(), 1, SELECTION).unwrap();
    let reply = |read: &HistoryRequest, start, end, entries: Vec<Value>| Response {
        connection_epoch: 1, id: read.ticket, ticket: read.ticket, method: read.method,
        result: Ok(json!({"target":read.params["target"], "sourceRevision":"frozen",
            "page":{"start":start,"end":end,"total":121,"leafId":TAIL,"mode":"build","entries":entries,"toolResults":[]}})),
    };
    let first = b.begin(HistoryAction::Latest, ROOT).unwrap();
    assert!(b.receive(reply(&first, 120, 121, vec![sdk_user(TAIL)])));
    for (ticket, start) in [(11, 80), (12, 40), (13, 0)] {
        let input = HistoryEdgeInput::measured_top_for_test(TAIL);
        let step = PageStep { edge: input.edge, from: b.cursor().unwrap().clone() };
        let guard = PageGuard::Edge(input, step);
        assert!(guard.fill_edge(&b).is_none(), "old measurements alone cannot advance the branch");
        let read = b.begin(HistoryAction::ExtendOlder, ticket).unwrap();
        let entries = (start..start + 40).map(|i| if i == 41 { sdk_user(MIDDLE) }
            else { json!({"type":"custom","id":format!("activity-{i}")}) }).collect();
        assert!(b.receive_preserving(reply(&read, start, start + 40, entries), Some(TAIL)));
        assert_eq!(b.entries().len(), if start == 80 { 1 } else { 2 });
        assert_eq!(guard.fill_edge(&b).is_some(), start > 0);
    }
}

#[test]
fn cold_context_projects_the_whole_early_index_then_adopts_full_data_under_the_same_display_ticket() {
    let (front, work) = early(&[(FIRST, 0), (MIDDLE, 1), (TAIL, 3)]);
    let nav = navigation(SELECTION);
    assert!(front.is_context_preview() && front.pending() && !front.loaded());
    assert!(front.context_user_anchor(TAIL) && !front.context_user_anchor(FIRST));
    let early = nav.rail(&front, SELECTION).unwrap();
    assert!(!early.busy);
    assert_eq!(early.active, ActiveEntry::Pending);
    assert_eq!(early.ticket, ROOT);
    assert_eq!(early.index.total, 4);
    assert!(early.index.landmarks.iter().map(|mark| mark.entry_id.as_str()).eq([FIRST, MIDDLE, TAIL]));
    let mut view = ChatView::default();
    assert!(view.set_history_rail(Some(early.clone())));

    let full = finish(work, true);
    assert!(full.loaded() && !full.is_context_preview());
    assert_eq!(full.completed_read_ticket(), Some(ROOT));
    let final_rail = nav.rail(&full, SELECTION).unwrap();
    assert_eq!(final_rail.ticket, ROOT);
    assert_eq!(final_rail.display_ticket, early.display_ticket);
    assert_eq!(final_rail.active, early.active);
    assert_eq!(final_rail.busy, early.busy);
    assert!(Rc::ptr_eq(&final_rail.jump, &early.jump));
    assert!(Arc::ptr_eq(&final_rail.index.landmarks, &full.index().unwrap().landmarks));
    assert_eq!(final_rail.index.landmarks[0].snippet, format!("Body for {FIRST}"));
    assert!(view.set_history_rail(Some(final_rail)), "the same root must still publish changed index data");
    assert!(!view.set_history_rail(nav.rail(&full, SELECTION)), "no repeated index publication");
}

#[test]
fn same_selection_input_pause_preserves_rail_and_source_invalidation_preserves_local_reading() {
    let (mut front, _) = early(&[(FIRST, 0), (TAIL, 3)]);
    let mut nav = navigation(SELECTION);
    let current = nav.rail(&front, SELECTION).unwrap();
    nav.active = Some((ROOT, ActiveEntry::Measured(Some(TAIL.into()))));
    *current.jump.borrow_mut() = Some(history_rail::Jump { selection: SELECTION, ticket: ROOT,
        entry_id: FIRST.into(), gesture: HistoryReadingGesture { scope: 1, generation: 2 } });
    assert!(nav.synchronize(SELECTION, false));
    assert!(nav.active.is_none() && current.jump.borrow().is_none());
    assert!(!nav.synchronize(SELECTION, false), "no repeated retirement notification");
    let paused = nav.rail(&front, SELECTION).unwrap();
    assert!(Arc::ptr_eq(&paused.index, &current.index));

    front.invalidate_source();
    assert!(front.index_ticket().is_none());
    assert!(!nav.synchronize(SELECTION, true));
    let resumed = nav.rail(&front, SELECTION).unwrap();
    assert_retained(&resumed, ROOT);
    assert_eq!(resumed.display_ticket, current.display_ticket);
    assert!(Arc::ptr_eq(&resumed.index, &current.index));
    let guard = PageGuard::CompleteJump { gesture: HistoryReadingGesture { scope: 1, generation: 2 }, ticket: ROOT };
    assert!(guard.complete_jump_current(Some(&front), &HistoryPlacement::Jump { entry_id: TAIL.into() }));
    assert!(!guard.complete_jump_current(Some(&front), &HistoryPlacement::Jump { entry_id: FIRST.into() }));
}

#[test]
fn a_cold_ui_recovers_retained_early_and_full_rails_from_the_browser() {
    let (mut front, work) = early(&[(FIRST, 0), (TAIL, 3)]);
    let mut full = finish(work, false);
    for retained in [&mut front, &mut full] {
        retained.invalidate_source();
        assert!(retained.index().is_none());
        let nav = navigation(SELECTION);
        assert!(nav.cache.borrow().is_none());
        let rail = nav.rail(retained, SELECTION).unwrap();
        assert_retained(&rail, ROOT);
        assert!(rail.index.landmarks.iter().map(|mark| mark.entry_id.as_str()).eq([FIRST, TAIL]));
    }
}

#[test]
fn full_rail_keeps_local_reading_on_browser_reactivation_without_ui_cache() {
    let (_, work) = early(&[(FIRST, 0), (TAIL, 3)]);
    let mut full = finish(work, false);
    full.set_active(false);
    full.activate(1, 2).unwrap();
    assert!(full.loaded() && full.needs_source_refresh());
    assert!(full.index_ticket().is_none() && full.completed_read_ticket().is_none());
    let nav = navigation(2);
    let rail = nav.rail(&full, 2).expect("the complete body's appearance survives image/read ticket retirement");
    assert_retained(&rail, ROOT);
}

#[test]
fn reselected_window_paints_its_own_rail_until_the_new_read_confirms_it() {
    let mut b = HistoryBrowser::new_windowed(browser("a", 1).target().clone(), 1, 1).unwrap();
    let initial = b.begin(HistoryAction::Latest, 1).unwrap();
    let mut body = page(&initial, false, vec![sdk_user(FIRST), sdk_user(TAIL)]);
    body.result.as_mut().unwrap().as_object_mut().unwrap().remove("transfer");
    assert!(b.receive(body));
    let index = b.begin(HistoryAction::Index, 2).unwrap();
    assert!(b.receive(Response { connection_epoch: 1, id: 2, ticket: 2, method: index.method,
        result: Ok(json!({"target":index.params["target"],"sourceRevision":"frozen",
            "index":{"sessionPath":"/sdk/a.jsonl","totalEntries":2,"leafId":TAIL,"landmarks":[
                {"entryId":FIRST,"entryIndex":0,"ordinal":1,"snippet":"first"},
                {"entryId":TAIL,"entryIndex":1,"ordinal":2,"snippet":"tail"}]}})) }));
    b.set_active(false);
    b.activate(1, 3).unwrap();
    b.invalidate_source();
    let nav = navigation(3);
    let waiting = nav.rail(&b, 3).unwrap();
    assert!(waiting.busy && waiting.active == ActiveEntry::SourcePending);
    assert!(b.index_ticket().is_none() && b.completed_read_ticket().is_none());
    let check = b.begin(HistoryAction::RefreshTail { entry_id: FIRST.into() }, 3).unwrap();
    assert!(b.receive(Response { connection_epoch: 1, id: 3, ticket: 3, method: check.method,
        result: Ok(json!({"target":check.params["target"],"sourceRevision":"frozen",
            "retainedWindow":{"total":2,"leafId":TAIL}})) }));
    let confirmed = nav.rail(&b, 3).unwrap();
    assert_retained(&confirmed, 3);
    assert!(Arc::ptr_eq(&waiting.index.landmarks, &confirmed.index.landmarks));
    assert_eq!(waiting.display_ticket, confirmed.display_ticket);
}

#[test]
fn true_reselection_drops_the_previous_rail_before_b_has_any_history() {
    let (a, _) = early(&[(FIRST, 0), (TAIL, 3)]);
    let mut nav = navigation(SELECTION);
    assert!(nav.rail(&a, SELECTION).is_some());
    let b = browser("b", 2);
    assert!(nav.rail(&b, 2).is_none());
    assert!(nav.synchronize(2, true));
    assert!(nav.cache.borrow().is_none());
    assert!(nav.rail(&a, SELECTION).is_none());
    assert!(nav.rail(&b, 2).is_none());
}

#[test]
fn complete_jump_keeps_context_target_through_full_but_retires_changed_root_or_sdk_target() {
    let (front, work) = early(&[(FIRST, 0), (MIDDLE, 1), (TAIL, 3)]);
    let gesture = HistoryReadingGesture { scope: 7, generation: 2 };
    let guard = PageGuard::CompleteJump { gesture, ticket: ROOT };
    let target = |id: &str| HistoryPlacement::Jump { entry_id: id.into() };
    assert!(front.completed_read_ticket().is_none());
    assert!(guard.complete_jump_current(Some(&front), &target(TAIL)), "first Context click is deliverable");
    assert!(!guard.complete_jump_current(Some(&front), &target(FIRST)), "unloaded target stays in the rail's last-click slot");
    let mut full = finish(work, true);
    assert!(guard.complete_jump_current(Some(&full), &target(TAIL)));
    assert!(guard.complete_jump_current(Some(&full), &target(FIRST)));
    assert!(!guard.complete_jump_current(Some(&full), &target("missing")));
    assert!(!guard.complete_jump_current(Some(&full), &HistoryPlacement::Bottom));
    let changed_root = PageGuard::CompleteJump { gesture, ticket: ROOT + 1 };
    assert!(!changed_root.complete_jump_current(Some(&full), &target(TAIL)));
    full.invalidate_source();
    assert!(guard.complete_jump_current(Some(&full), &target(TAIL)), "source invalidation preserves a local SDK target");
    assert!(!guard.complete_jump_current(None, &target(TAIL)));

    let (_, work) = early(&[(FIRST, 0), (MIDDLE, 1), (TAIL, 3)]);
    let full = finish(work, false);
    assert!(!guard.complete_jump_current(Some(&full), &target(MIDDLE)), "Full proves this is an assistant");
}

#[test]
fn complete_jump_rechecks_real_reading_gesture_and_only_supersedes_local_jump() {
    let gesture = HistoryReadingGesture { scope: 7, generation: 2 };
    let guard = PageGuard::CompleteJump { gesture, ticket: ROOT };
    assert!(guard.reading_current(Some(gesture)));
    assert!(!guard.reading_current(None), "hidden or unavailable view retires movement");
    assert!(!guard.reading_current(Some(HistoryReadingGesture { generation: 3, ..gesture })));
    assert!(!guard.reading_current(Some(HistoryReadingGesture { scope: 8, ..gesture })));
    assert!(guard.accepts_jump(true), "new click replaces a local jump even before its first delivery");
    assert!(!guard.accepts_jump(false));
    for guard in [PageGuard::Jump(gesture), PageGuard::Bottom(gesture), PageGuard::Explicit] {
        assert!(!guard.accepts_jump(true), "paged Jump, Preserve and Bottom keep their existing admission");
    }
}

#[test]
fn retained_full_source_refresh_pending_and_failure_preserve_local_navigation_without_new_read() {
    let (_, work) = early(&[(FIRST, 0), (TAIL, 3)]);
    let mut full = finish(work, false);
    let nav = navigation(SELECTION);
    full.invalidate_source();
    let refresh = full.begin(HistoryAction::Refresh { entry_id: TAIL.into() }, ROOT + 2).unwrap();
    assert!(full.pending() && !full.navigation_pending());
    assert_retained(&nav.rail(&full, SELECTION).unwrap(), ROOT);
    let guard = PageGuard::CompleteJump { gesture: HistoryReadingGesture { scope: 7, generation: 2 }, ticket: ROOT };
    let placement = HistoryPlacement::Jump { entry_id: FIRST.into() };
    assert!(guard.complete_jump_current(Some(&full), &placement));
    assert!(full.pending(), "local reading keeps the real source request owner");
    let response = Response { connection_epoch: 1, id: refresh.ticket, ticket: refresh.ticket,
        method: refresh.method, result: Err("ordinary full read failure".into()) };
    assert!(!full.receive(response));
    assert!(!full.pending() && full.error().is_some() && !full.needs_source_refresh());
    assert!(full.index_ticket().is_none(), "read/save authority remains retired");
    assert_retained(&nav.rail(&full, SELECTION).unwrap(), ROOT);
    assert!(guard.complete_jump_current(Some(&full), &placement));
    assert!(!full.pending(), "no retry or replacement ticket is manufactured");
    full.set_active(false);
    assert!(full.navigation_index_ticket().is_none());
    assert!(!guard.complete_jump_current(Some(&full), &placement));
}

#[test]
fn deferred_sdk_intent_survives_same_selection_input_pause_until_full_is_deliverable() {
    let (front, work) = early(&[(FIRST, 0), (TAIL, 3)]);
    let gesture = HistoryReadingGesture { scope: 7, generation: 2 };
    let mut nav = navigation(SELECTION);
    nav.deferred_jump = Some(history_rail::Jump { selection: SELECTION, ticket: ROOT, entry_id: FIRST.into(), gesture });
    assert!(nav.resume_deferred_jump(Some(&front), SELECTION, Some(gesture)).is_none());
    nav.synchronize(SELECTION, false);
    assert!(nav.deferred_jump.is_some(), "temporary inactive/allowed=false keeps the explicit SDK target");
    let full = finish(work, false);
    nav.synchronize(SELECTION, false);
    let mut placement = None;
    for current in [Some(gesture), None] {
        assert!(nav.take_rail_jump(Some(&full), SELECTION, current, false, &mut placement).1.is_none());
        assert!(nav.deferred_jump.is_some(), "ready Full and hidden/IME-paused input keep the intent");
    }
    nav.synchronize(SELECTION, true);
    let resumed = nav.take_rail_jump(Some(&full), SELECTION, Some(gesture), true, &mut placement).1.unwrap();
    assert_eq!((resumed.ticket, resumed.entry_id.as_str(), resumed.gesture), (ROOT, FIRST, gesture));
    assert_eq!(full.physical_position(FIRST), Some(0));
    assert!(!full.pending());
}

#[test]
fn paused_complete_placement_resumes_at_the_adopted_root_and_retires_real_gesture_changes() {
    let (_, work) = early(&[(FIRST, 0), (TAIL, 3)]);
    let mut full = finish(work, false);
    let gesture = HistoryReadingGesture { scope: 7, generation: 2 };
    let mut nav = navigation(SELECTION);
    let mut placement = Some(PageFlight { route: "session".into(), selection: SELECTION, viewport: None,
        placement: HistoryPlacement::Jump { entry_id: FIRST.into() },
        guard: PageGuard::CompleteJump { gesture, ticket: ROOT } });
    assert!(nav.take_rail_jump(Some(&full), SELECTION, None, false, &mut placement).0);
    assert!(placement.is_none() && nav.deferred_jump.is_some());
    let refresh = full.begin(HistoryAction::Latest, ROOT + 2).unwrap();
    assert!(full.receive(page(&refresh, false, vec![sdk_user(FIRST),
        json!({"type":"message","id":MIDDLE,"message":{"role":"assistant","content":"Reply","stopReason":"stop"}}),
        json!({"type":"compaction","id":"boundary","parentId":MIDDLE,"summary":"SDK summary"}), sdk_user(TAIL)])));
    let resumed = nav.take_rail_jump(Some(&full), SELECTION, Some(gesture), true, &mut placement).1.unwrap();
    assert_eq!((resumed.ticket, resumed.entry_id.as_str()), (ROOT + 2, FIRST));
    let guard = PageGuard::CompleteJump { gesture, ticket: resumed.ticket };
    assert!(guard.complete_jump_current(Some(&full), &HistoryPlacement::Jump { entry_id: resumed.entry_id.clone() }));
    for current in [HistoryReadingGesture { generation: gesture.generation + 1, ..gesture },
        HistoryReadingGesture { scope: gesture.scope + 1, ..gesture }] {
        nav.deferred_jump = Some(history_rail::Jump { selection: SELECTION, ticket: resumed.ticket,
            entry_id: resumed.entry_id.clone(), gesture });
        assert!(nav.take_rail_jump(Some(&full), SELECTION, Some(current), false, &mut placement).0);
        assert!(nav.deferred_jump.is_none(), "real gesture/scope changes retire even while paused");
    }
    nav.deferred_jump = Some(resumed);
    nav.synchronize(SELECTION + 1, false);
    assert!(nav.deferred_jump.is_none(), "a new selection retires the old intent");
    assert!(!full.pending());
}

#[test]
fn new_direct_rail_click_precedes_the_deferred_target() {
    let (_, work) = early(&[(FIRST, 0), (TAIL, 3)]);
    let full = finish(work, false);
    let gesture = HistoryReadingGesture { scope: 7, generation: 2 };
    let mut nav = navigation(SELECTION);
    nav.deferred_jump = Some(history_rail::Jump { selection: SELECTION, ticket: ROOT, entry_id: FIRST.into(), gesture });
    *nav.jump.borrow_mut() = Some(history_rail::Jump { selection: SELECTION, ticket: ROOT, entry_id: TAIL.into(), gesture });
    let mut placement = None;
    let direct = nav.take_rail_jump(Some(&full), SELECTION, Some(gesture), true, &mut placement).1.unwrap();
    assert_eq!(direct.entry_id, TAIL);
    assert!(nav.jump.borrow().is_none());
    // jump_from_rail replaces the deferred slot only after validating this click.
    assert_eq!(nav.deferred_jump.as_ref().unwrap().entry_id, FIRST);
}

#[test]
fn deferred_sdk_intent_survives_failed_preview_and_uses_only_a_real_adopted_full_root() {
    let (mut front, work) = early(&[(FIRST, 0), (TAIL, 3)]);
    let gesture = HistoryReadingGesture { scope: 7, generation: 2 };
    let intent = || history_rail::Jump { selection: SELECTION, ticket: ROOT, entry_id: FIRST.into(), gesture };
    let mut nav = navigation(SELECTION);
    nav.deferred_jump = Some(intent());
    front.invalidate_source();
    front.fail_work(ROOT);
    assert!(!front.pending());
    assert!(nav.resume_deferred_jump(Some(&front), SELECTION, Some(gesture)).is_none());
    assert!(nav.deferred_jump.is_some(), "a failed Full keeps the last explicit SDK intent without retry");
    let mut full = finish(work, false);
    let refresh = full.begin(HistoryAction::Latest, ROOT + 2).unwrap();
    assert!(full.receive(page(&refresh, false, vec![sdk_user(FIRST),
        json!({"type":"message","id":MIDDLE,"message":{"role":"assistant","content":"Reply","stopReason":"stop"}}),
        json!({"type":"compaction","id":"boundary","parentId":MIDDLE,"summary":"SDK summary"}), sdk_user(TAIL)])));
    let resumed = nav.resume_deferred_jump(Some(&full), SELECTION, Some(gesture)).unwrap();
    assert_eq!(resumed.ticket, ROOT + 2);
    assert_eq!(full.index_ticket(), Some(resumed.ticket));
    assert_eq!(resumed.entry_id, FIRST);
    assert!(nav.deferred_jump.is_none() && !full.pending());
    for (selection, current) in [(SELECTION + 1, gesture),
        (SELECTION, HistoryReadingGesture { generation: gesture.generation + 1, ..gesture }),
        (SELECTION, HistoryReadingGesture { scope: gesture.scope + 1, ..gesture })] {
        nav.deferred_jump = Some(intent());
        assert!(nav.resume_deferred_jump(Some(&full), selection, Some(current)).is_none());
        assert!(nav.deferred_jump.is_none());
    }
    nav.deferred_jump = Some(history_rail::Jump { entry_id: MIDDLE.into(), ..intent() });
    assert!(nav.resume_deferred_jump(Some(&full), SELECTION, Some(gesture)).is_none(), "assistant target retires");
    assert!(nav.deferred_jump.is_none());
}

#[test]
fn assistant_and_compaction_do_not_supply_the_second_sdk_user_landmark() {
    let (front, mut work) = early(&[(TAIL, 3)]);
    let nav = navigation(SELECTION);
    assert_eq!(front.index().unwrap().landmarks.len(), 1);
    assert!(nav.rail(&front, SELECTION).is_none());
    let continuation = work.load_continuation(ROOT + 1).unwrap();
    assert!(work.receive(page(&continuation, false, vec![
        json!({"type":"message","id":FIRST,"message":{"role":"assistant","content":"Earlier reply","stopReason":"stop"}}),
        json!({"type":"custom","id":MIDDLE}),
        json!({"type":"compaction","id":"boundary","parentId":MIDDLE,"summary":"SDK summary"}), sdk_user(TAIL),
    ])));
    assert!(work.loaded());
    assert_eq!(work.index().unwrap().landmarks.len(), 1);
    assert!(nav.rail(&work, SELECTION).is_none());
}
