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
    assert_eq!(rail.active, ActiveEntry::SourcePending);
    assert!(rail.busy, "a retained rail has appearance only");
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
fn same_selection_input_pause_preserves_rail_but_source_invalidation_keeps_it_inert() {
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
fn full_rail_stays_display_only_on_browser_reactivation_without_ui_cache() {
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
    assert!(!guard.complete_jump_current(Some(&full), &target(TAIL)));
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
