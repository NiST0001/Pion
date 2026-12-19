use super::*;
fn browser() -> HistoryBrowser {
    HistoryBrowser::new(HistoryTarget { cwd: "/work".into(), session_path: "/sdk/a.jsonl".into(), session_id: "a".into() }, 1, 1).unwrap()
}
fn page(request: &HistoryRequest, start: u64, end: u64, total: u64, text: &str) -> Response {
    let entries: Vec<_> = (start..end).map(|n| json!({"type":"message","id":format!("entry-{n}"),
        "message":{"role":"assistant","content":text,"stopReason":"stop"}})).collect();
    Response { connection_epoch: 1, ticket: request.ticket, id: request.ticket, method: request.method,
        result: Ok(json!({"target":request.params["target"],"sourceRevision":"source-a",
            "page":{"entries":entries,"toolResults":[],"start":start,"end":end,"total":total,
            "leafId":if total == 0 { Value::Null } else { json!("leaf") },"mode":"build"}})) }
}
#[test]
fn reselected_window_keeps_its_older_run_and_confirms_only_the_same_branch() {
    let mut b = HistoryBrowser::new_windowed(browser().target().clone(), 1, 1).unwrap();
    let tail = b.begin(HistoryAction::Latest, 1).unwrap();
    assert!(b.receive(page(&tail, 420, 500, 500, "tail")));
    let read = b.begin(HistoryAction::Refresh { entry_id: "entry-80".into() }, 2).unwrap();
    assert!(b.receive_preserving(page(&read, 80, 160, 500, "older"), Some("entry-80")));
    let rows = b.entries().as_ptr();
    for selection in 2..=4 {
        b.set_active(false);
        b.activate(1, selection).unwrap();
        b.invalidate_source();
        if selection == 2 {
            let jump = b.begin(HistoryAction::Latest, 3).unwrap();
            assert!(jump.params.get("cachedRevision").is_none());
            drop(b.abandon_read());
            assert!(b.needs_source_refresh());
        }
        let read = b.begin(HistoryAction::RefreshSpan { entry_id: "entry-90".into(), through: "entry-95".into() }, selection + 2).unwrap();
        assert_eq!(read.params["cachedRevision"], "source-a");
        if selection == 2 {
            drop(b.abandon_read());
            assert!(b.needs_source_refresh());
            assert!(!b.receive_preserving(page(&read, 90, 170, 500, "late"), Some("entry-90")));
            continue;
        }
        let mut receipt = page(&read, 0, 0, 0, "");
        receipt.result = Ok(json!({"target":read.params["target"],"sourceRevision":"source-a",
            "retainedWindow":{"total":500,"leafId":if selection == 3 { "other" } else { "leaf" }}}));
        assert_eq!(b.receive_preserving(receipt, Some("entry-90")), selection == 4);
        assert_eq!(b.entries().as_ptr(), rows);
        assert_eq!(b.cursor().unwrap().start, 80);
        assert!(b.can_newer());
    }
    assert_eq!(b.retained_destination(&HistoryAction::Latest), Some(499));
    let next = b.begin(HistoryAction::ExtendNewer, 7).unwrap();
    assert!(b.receive_preserving(page(&next, 160, 200, 500, "next"), Some("entry-95")));
    assert_eq!(b.entries().len(), 120);
    assert!(!b.last_complete_reused());
}

#[test]
fn changed_source_rebases_at_the_exact_row_and_new_physical_position() {
    let mut b = browser();
    let latest = b.begin(HistoryAction::Latest, 1).unwrap();
    assert!(b.receive(page(&latest, 120, 200, 200, "old")));
    let older = b.begin(HistoryAction::ScrollOlder, 2).unwrap();
    let mut invalidation = page(&older, 80, 160, 200, "unused");
    invalidation.result = Ok(json!({"target":older.params["target"],"sourceInvalidated":true}));
    assert!(!b.receive_preserving(invalidation, Some("entry-130")));
    assert!(b.needs_source_refresh());
    assert!(b.error().is_none());
    assert_eq!(b.cursor().unwrap().start, 120);
    let refresh = b.begin(HistoryAction::Refresh { entry_id: "entry-130".into() }, 3).unwrap();
    assert!(refresh.params["sourceRevision"].is_null());
    assert_eq!(refresh.params["anchorEntryId"], "entry-130");
    assert!(!b.needs_source_refresh());
    let mut rebased = page(&refresh, 90, 170, 250, "new");
    rebased.result.as_mut().unwrap()["sourceRevision"] = json!("source-b");
    assert!(b.receive_preserving(rebased, Some("entry-130")));
    assert_eq!(b.source_revision(), Some("source-b"));
    assert_eq!(b.cursor().unwrap().start, 90);
    assert_eq!(b.begin(HistoryAction::Older, 4).unwrap().params["sourceRevision"], "source-b");
}
#[test]
fn logical_invalidation_drains_pending_failure_without_latching_an_old_source_error() {
    let mut b = browser();
    let latest = b.begin(HistoryAction::Latest, 1).unwrap();
    assert!(b.receive(page(&latest, 120, 200, 200, "old")));
    let older = b.begin(HistoryAction::Older, 2).unwrap();
    b.invalidate_source();
    assert!(b.pending() && b.navigation_pending());
    assert!(b.begin(HistoryAction::Refresh { entry_id: "entry-130".into() }, 3).is_err());
    let mut failed = page(&older, 40, 120, 200, "unused");
    failed.result = Err("old source read failed".into());
    assert!(!b.receive(failed));
    assert!(!b.pending());
    assert!(b.error().is_none());
    assert!(b.needs_source_refresh());
    assert!(b.begin(HistoryAction::Index, 3).is_err());
    assert!(b.begin(HistoryAction::Older, 3).is_err());
    let refresh = b.begin(HistoryAction::Refresh { entry_id: "entry-130".into() }, 3).unwrap();
    assert!(!b.needs_source_refresh());
    assert!(b.begin(HistoryAction::Latest, 4).is_err());
    let mut fresh = page(&refresh, 90, 170, 250, "fresh");
    fresh.result.as_mut().unwrap()["sourceRevision"] = json!("source-b");
    assert!(b.receive_preserving(fresh, Some("entry-130")));
    assert!(!b.needs_source_refresh());
    assert!(b.error().is_none());
}
#[test]
fn invalidation_retires_a_successful_old_source_response_too() {
    let mut b = browser();
    let latest = b.begin(HistoryAction::Latest, 1).unwrap();
    assert!(b.receive(page(&latest, 120, 200, 200, "old")));
    let older = b.begin(HistoryAction::Older, 2).unwrap();
    b.invalidate_source();
    assert!(!b.receive(page(&older, 40, 120, 200, "retired")));
    assert_eq!(b.cursor().unwrap().start, 120);
    assert_eq!(b.entries()[0].text, "old");
    assert!(b.error().is_none());
    assert!(b.needs_source_refresh());
}
#[test]
fn extended_manual_refresh_matches_both_visible_sdk_entries() {
    let mut b = browser();
    let latest = b.begin(HistoryAction::Latest, 1).unwrap();
    assert!(b.receive(page(&latest, 20, 100, 100, "old")));
    let refresh = HistoryAction::RefreshSpan { entry_id: "entry-25".into(), through: "entry-109".into() };
    for (ticket, start, end) in [(2, 24, 110), (3, 25, 109)] {
        let req = b.begin(refresh.clone(), ticket).unwrap();
        assert!(!b.receive_preserving(page(&req, start, end, 120, "bad range"), Some("entry-25")));
        assert_eq!(b.cursor().unwrap().end, 100);
    }
    let req = b.begin(refresh, 4).unwrap();
    assert!(b.receive_preserving(page(&req, 25, 110, 120, "new"), Some("entry-25")));
    assert!(b.can_newer());
}
#[test]
fn extended_tail_requires_the_visible_entry_and_the_new_end() {
    let mut b = browser();
    let latest = b.begin(HistoryAction::Latest, 1).unwrap();
    assert!(b.receive(page(&latest, 20, 100, 100, "old")));
    let refresh = HistoryAction::RefreshTail { entry_id: "entry-25".into() };
    for (ticket, start, end) in [(2, 24, 120), (3, 25, 119)] {
        let req = b.begin(refresh.clone(), ticket).unwrap();
        assert!(!b.receive(page(&req, start, end, 120, "bad range")));
        assert_eq!(b.cursor().unwrap().end, 100);
        assert_eq!(b.entries()[0].text, "old");
    }
    let req = b.begin(refresh, 4).unwrap();
    assert!(b.receive(page(&req, 40, 120, 120, "new branch")));
    assert_eq!(b.cursor().unwrap().start, 40);
    assert!(!b.can_newer());
}
#[test]
fn unanchored_source_refresh_uses_one_full_latest_and_releases_the_pending_slot() {
    for status_only in [false, true] {
        let mut b = browser();
        let latest = b.begin(HistoryAction::Latest, 1).unwrap();
        let total = if status_only { 4 } else { 0 };
        let mut initial = page(&latest, 0, total, total, "unused");
        if status_only {
            for entry in initial.result.as_mut().unwrap()["page"]["entries"].as_array_mut().unwrap() {
                entry["type"] = json!("custom");
            }
        }
        assert!(b.receive(initial));
        b.invalidate_source();
        let refresh = b.begin(HistoryAction::Latest, 2).unwrap();
        assert!(refresh.params.get("anchorEntryId").is_none());
        assert!(refresh.params["sourceRevision"].is_null());
        assert!(!b.needs_source_refresh());
        assert!(b.begin(HistoryAction::Latest, 3).is_err());
        let mut fresh = page(&refresh, 0, 1, 1, "new");
        fresh.result.as_mut().unwrap()["sourceRevision"] = json!("source-b");
        assert!(b.receive(fresh));
        assert!(!b.pending());
        assert!(!b.needs_source_refresh());
        assert!(b.error().is_none());
    }
}
#[test]
fn initial_source_invalidation_preserves_the_only_initial_read() {
    let mut b = browser();
    let initial = b.begin(HistoryAction::Latest, 1).unwrap();
    b.invalidate_source();
    assert!(b.receive(page(&initial, 0, 1, 1, "initial")));
    assert!(b.loaded());
    assert!(!b.pending());
    assert!(b.needs_source_refresh());
}
#[test]
fn refreshed_branch_missing_the_measured_sdk_row_preserves_the_old_window() {
    let mut b = browser();
    let latest = b.begin(HistoryAction::Latest, 1).unwrap();
    assert!(b.receive(page(&latest, 120, 200, 200, "old")));
    b.invalidate_source();
    let refresh = b.begin(HistoryAction::Refresh { entry_id: "entry-130".into() }, 2).unwrap();
    let mut changed = page(&refresh, 0, 80, 100, "different branch");
    changed.result.as_mut().unwrap()["sourceRevision"] = json!("source-b");
    assert!(!b.receive_preserving(changed, Some("entry-130")));
    assert_eq!(b.source_revision(), Some("source-a"));
    assert_eq!(b.entries()[0].text, "old");
    assert_eq!(b.error(), Some("history anchor unavailable"));
    assert!(!b.needs_source_refresh());
}
#[test]
fn source_refresh_failure_latches_and_owner_mismatch_does_not_invalidate() {
    let mut b = browser();
    let latest = b.begin(HistoryAction::Latest, 1).unwrap();
    assert!(b.receive(page(&latest, 120, 200, 200, "old")));
    let older = b.begin(HistoryAction::Older, 2).unwrap();
    let mut wrong = page(&older, 40, 120, 200, "unused");
    wrong.result = Ok(json!({"target":{},"sourceInvalidated":true}));
    assert!(!b.receive(wrong));
    assert!(!b.needs_source_refresh());
    let refresh = b.begin(HistoryAction::Refresh { entry_id: "entry-130".into() }, 3).unwrap();
    let mut failed = page(&refresh, 120, 200, 200, "unused");
    failed.result = Err("read failed".into());
    assert!(!b.receive_preserving(failed, Some("entry-130")));
    b.invalidate_source();
    assert!(!b.needs_source_refresh());
    assert_eq!(b.error(), Some("history read failed"));
    assert_eq!(b.entries()[0].text, "old");
}
#[test]
fn emitted_history_requests_match_the_guardian_schema() {
    use crate::agent_wire::{validate_request, AgentMode};
    let mut b = browser();
    let latest = b.begin(HistoryAction::Latest, 1).unwrap();
    assert!(b.receive(page(&latest, 0, 80, 80, "body")));
    let index = b.begin(HistoryAction::Index, 2).unwrap();
    for mode in [AgentMode::ReadOnly, AgentMode::Interactive] {
        assert!(validate_request(mode, index.method, &index.params).is_ok());
    }
    b.admission_failed(index.ticket);
    let mut refresh = b.begin(HistoryAction::Refresh { entry_id: "entry-20".into() }, 3).unwrap();
    refresh.params["liveProbes"] = json!(["sdk:entry-20", "input:real-message"]);
    for mode in [AgentMode::ReadOnly, AgentMode::Interactive] {
        assert!(validate_request(mode, refresh.method, &refresh.params).is_ok());
    }
}

#[test]
fn missing_fresh_anchor_keeps_the_page_without_reparsing_invalidation_as_a_page() {
    let mut b = browser();
    let latest = b.begin(HistoryAction::Latest, 1).unwrap();
    assert!(b.receive(page(&latest, 0, 80, 80, "old")));
    let refresh = b.begin(HistoryAction::Refresh { entry_id: "entry-20".into() }, 2).unwrap();
    assert!(!b.receive_preserving(Response { connection_epoch: 1, ticket: refresh.ticket, id: 2,
        method: ReadMethod::HistoryPage,
        result: Ok(json!({"target": refresh.params["target"], "sourceInvalidated": true})) }, Some("entry-20")));
    assert!(b.loaded());
    assert!(!b.pending());
    assert!(!b.needs_source_refresh());
    assert_eq!(b.error(), Some("history anchor unavailable"));
    assert_eq!(b.entries()[0].text, "old");
}

#[test]
fn history_clocks_commit_only_with_the_owning_window() {
    let mut b = browser();
    let request = b.begin(HistoryAction::Latest, 1).unwrap();
    let mut response = page(&request, 0, 2, 2, "answer");
    let value = response.result.as_mut().unwrap();
    value["page"]["entries"][0]["message"] = json!({"role":"user","content":"hello","timestamp":1000,
        "_pionTurnTiming":{"startedAt":1000,"finishedAt":3000,"durationMs":2000,"outcome":"completed"}});
    assert!(b.receive(response));
    let user = EntryId::Sdk("entry-0".into());
    let answer = EntryId::Sdk("entry-1".into());
    assert_eq!(b.message_time(&user).unwrap().timestamp, Some(1000.));
    assert!(b.turn_time(&user).is_none());
    assert_eq!(b.turn_time(&answer).unwrap().finished_at, 3000.);
    let request = b.begin(HistoryAction::Latest, 2).unwrap();
    let mut response = page(&request, 0, 2, 2, "late");
    response.result.as_mut().unwrap()["page"]["entries"][0]["message"] = json!({"role":"user","content":"late","timestamp":9000});
    b.set_active(false);
    assert!(!b.receive(response));
    assert_eq!(b.message_time(&user).unwrap().timestamp, Some(1000.));
    assert_eq!(b.turn_time(&answer).unwrap().finished_at, 3000.);
}
#[test]
fn live_state_hydrates_existing_history_and_explicit_receipt_merges_pair() {
    let mut b = browser(); let latest = b.begin(HistoryAction::Latest, 1).unwrap();
    assert!(b.receive(page(&latest, 0, 1, 1, "persisted")));
    let state = json!({"sessionFile":"/sdk/a.jsonl","sessionId":"a","liveState":{
        "backendId":"real-backend","cwd":"/work","sessionPath":"/sdk/a.jsonl","revision":0,"events":[]}});
    assert!(b.domain_state(1,1,&state).is_ok()); assert_eq!(b.entries()[0].text,"persisted");
    let event = |version, event: Value| {
        let mut event = event;
        event["_pionLive"] = json!({"backendId":"real-backend","cwd":"/work","sessionPath":"/sdk/a.jsonl","revision":version}); event
    };
    assert!(b.domain_event(1,1,&event(1,json!({"type":"message_start","message":{
        "role":"assistant","_pionLiveMessageId":"actual-live","content":"stream"}}))).is_ok());
    let live = b.entries()[1].id.clone(); let key = b.render_key(&live);
    assert!(b.domain_event(1,1,&event(2,json!({"type":"message_end","message":{
        "role":"assistant","_pionLiveMessageId":"actual-live","content":[]}}))).is_ok());
    assert!(b.domain_event(1,1,&event(3,json!({"type":"entry_appended","entry":{
        "type":"message","id":"entry-0","message":{"role":"assistant","_pionLiveMessageId":"actual-live"}}}))).is_ok());
    assert_eq!(b.entries().len(),1); assert_eq!(b.entries()[0].text,"");
    assert!(b.entries()[0].final_body); assert_eq!(b.render_key(&EntryId::Sdk("entry-0".into())),key);
    let mut wrong = state.clone(); wrong["liveState"]["backendId"] = json!("other-backend");
    assert!(b.domain_state(1,1,&wrong).is_err());
    assert!(b.domain_event(2,1,&event(4,json!({"type":"agent_start"}))).is_err());
    b.set_active(false); b.activate(1,3).unwrap();
    assert!(b.domain_state(1,1,&state).is_err());
    assert_eq!(b.entries().len(),1); assert_eq!(b.entries()[0].text,"");
}
#[test]
fn returning_to_cached_history_can_resume_only_the_retired_index() {
    let mut b = browser(); let latest = b.begin(HistoryAction::Latest, 1).unwrap();
    assert!(b.receive(page(&latest, 0, 1, 1, "cached")));
    let key = b.render_key(&EntryId::Sdk("entry-0".into()));
    let index = b.begin(HistoryAction::Index, 2).unwrap();
    b.set_active(false); b.activate(1, 2).unwrap();
    assert!(!b.receive(Response { connection_epoch: 1, ticket: index.ticket, id: 2,
        method: ReadMethod::HistoryIndex, result: Ok(Value::Null) }));
    assert!(b.loaded() && b.needs_index() && !b.pending());
    assert_eq!(b.entries()[0].text, "cached");
    assert_eq!(b.render_key(&EntryId::Sdk("entry-0".into())), key);
    assert_eq!(b.begin(HistoryAction::Index, 3).unwrap().params["target"]["selectionRevision"], 2);
}
#[test]
fn selection_aba_and_hide_retain_actual_pending_and_drain_only_matching_reply() {
    let mut b = browser();
    let first = b.begin(HistoryAction::Latest, 1).unwrap();
    b.set_active(false); b.activate(1, 3).unwrap();
    assert!(b.activate(1, 1).is_err());
    assert!(b.begin(HistoryAction::Latest, 2).is_err());
    let mut wrong = page(&first, 0, 1, 1, "stale"); wrong.method = ReadMethod::HistoryIndex;
    assert!(!b.receive(wrong)); assert!(b.pending());
    assert!(!b.receive(page(&first, 0, 1, 1, "stale"))); assert!(!b.pending()); assert!(!b.loaded());
    let next = b.begin(HistoryAction::Latest, 2).unwrap();
    b.set_active(false); b.set_active(true);
    assert!(!b.receive(page(&next, 0, 1, 1, "hidden"))); assert!(b.entries().is_empty());
    let last = b.begin(HistoryAction::Latest, 3).unwrap(); b.reject(last.ticket);
    assert!(b.pending()); b.closed(2); assert!(b.pending()); b.closed(1); assert!(!b.pending());
    assert!(b.activate(1, 4).is_err()); assert!(b.activate(2, 4).is_ok());
}
#[test]
fn pages_replace_windows_and_jump_uses_real_index_offset() {
    let mut b = browser(); let latest = b.begin(HistoryAction::Latest, 1).unwrap();
    assert!(latest.params["sourceRevision"].is_null());
    assert!(b.receive(page(&latest, 120, 200, 200, "same")));
    let older = b.begin(HistoryAction::Older, 2).unwrap(); assert_eq!(older.params["before"], 120);
    assert_eq!(older.params["sourceRevision"], "source-a");
    assert!(b.receive(page(&older, 40, 120, 200, "same"))); assert_eq!(b.entries().len(), 80);
    let newer = b.begin(HistoryAction::Newer, 3).unwrap(); assert_eq!(newer.params["before"], 200);
    assert!(b.receive(page(&newer, 120, 200, 200, "same")));
    let first_id = b.entries()[0].id.clone(); let key = b.render_key(&first_id);
    let index = b.begin(HistoryAction::Index, 4).unwrap();
    assert!(b.receive(Response { connection_epoch: 1, ticket: 4, id: 4, method: ReadMethod::HistoryIndex,
        result: Ok(json!({"target":index.params["target"],"sourceRevision":"source-a",
            "index":{"sessionPath":"/sdk/a.jsonl","totalEntries":200,"leafId":"leaf",
                "landmarks":[{"entryId":"real-user","entryIndex":5,"ordinal":1,"snippet":"same"}]}})) }));
    assert_eq!(b.entries().len(), 80); assert_eq!(b.render_key(&first_id), key);
    assert!(!b.needs_index());
    assert_eq!(b.index_ticket(), Some(4));
    let refresh = b.begin(HistoryAction::Index, 5).unwrap();
    assert!(!b.receive(Response { connection_epoch: 1, ticket: refresh.ticket, id: 5,
        method: ReadMethod::HistoryIndex, result: Ok(Value::Null) }));
    assert_eq!(b.index_ticket(), Some(4), "a failed index read preserves the accepted controls");
    assert!(b.begin(HistoryAction::Jump { entry_id: "same".into() }, 6).is_err());
    let jump = b.begin(HistoryAction::Jump { entry_id: "real-user".into() }, 6).unwrap();
    assert_eq!(jump.params["before"], 85);
    assert!(!b.receive_preserving(page(&jump, 5, 85, 200, "missing"), Some("real-user")));
    assert_eq!(b.cursor().unwrap().start, 120);
    assert_eq!(b.render_key(&first_id), key);
    assert!(!b.pending());
    let jump = b.begin(HistoryAction::Jump { entry_id: "real-user".into() }, 7).unwrap();
    let mut response = page(&jump, 5, 85, 200, "same");
    response.result.as_mut().unwrap()["page"]["entries"][0] = json!({"type":"message",
        "id":"real-user","message":{"role":"user","content":"same"}});
    assert!(b.receive_preserving(response, Some("real-user")));
    assert_eq!(b.cursor().unwrap().start, 5);
    assert_eq!(b.entries()[0].id, EntryId::Sdk("real-user".into()));
    b.invalidate_source();
    assert!(b.index().is_none());
    assert_eq!(b.navigation_index_ticket(), Some(4));
    let refresh = b.begin(HistoryAction::Latest, 8).unwrap();
    let mut failed = page(&refresh, 120, 200, 200, "unused");
    failed.result = Err("read failed".into());
    assert!(!b.receive(failed));
    assert_eq!(b.navigation_index_ticket(), Some(4));
    assert!(b.begin(HistoryAction::Jump { entry_id: "real-user".into() }, 9).is_err());
    let latest = b.begin(HistoryAction::Latest, 9).unwrap();
    assert!(b.receive(page(&latest, 120, 200, 200, "same")));
    assert_eq!(b.index_ticket(), Some(4));
}
#[test]
fn scroll_pages_overlap_and_missing_measured_anchor_preserves_old_window() {
    let mut b = browser();
    let latest = b.begin(HistoryAction::Latest, 1).unwrap();
    let mut initial = page(&latest, 120, 200, 200, "old");
    initial.result.as_mut().unwrap()["page"]["entries"][0]["type"] = json!("custom");
    assert!(b.receive(initial));
    assert!(!b.can_overlap_history(&HistoryAction::ScrollOlder, "entry-120"));
    assert!(b.can_overlap_history(&HistoryAction::ScrollOlder, "entry-159"));
    assert!(!b.can_overlap_history(&HistoryAction::ScrollOlder, "entry-160"));
    let older = b.begin(HistoryAction::ScrollOlder, 2).unwrap();
    assert_eq!(older.params["before"], 160);
    assert!(b.begin(HistoryAction::ScrollNewer, 3).is_err());
    assert!(b.pending());
    // In-flight movement changed the measured anchor beyond the overlap.
    assert!(!b.receive_preserving(page(&older, 80, 160, 200, "new"), Some("entry-180")));
    assert!(!b.pending());
    assert_eq!(b.cursor().unwrap().start, 120);
    assert_eq!(b.entries()[0].text, "old");
    let retry = b.begin(HistoryAction::ScrollOlder, 3).unwrap();
    assert!(b.receive_preserving(page(&retry, 80, 160, 200, "new"), Some("entry-125")));
    assert!(b.can_overlap_history(&HistoryAction::ScrollNewer, "entry-120"));
    assert!(!b.can_overlap_history(&HistoryAction::ScrollNewer, "entry-119"));
    let newer = b.begin(HistoryAction::ScrollNewer, 4).unwrap();
    assert_eq!(newer.params["before"], 200);
    assert!(b.receive_preserving(page(&newer, 120, 200, 200, "new"), Some("entry-150")));
    assert_eq!(b.cursor().unwrap().start, 120);
}
#[test]
fn reading_restore_can_relay_real_sdk_seams_across_multiple_physical_pages() {
    let mut b = browser();
    let latest = b.begin(HistoryAction::Latest, 1).unwrap();
    assert!(b.receive(page(&latest, 120, 200, 200, "body")));
    let older = b.begin(HistoryAction::Older, 2).unwrap();
    assert!(b.receive(page(&older, 40, 120, 200, "body")));
    let older = b.begin(HistoryAction::Older, 3).unwrap();
    assert!(b.receive(page(&older, 0, 40, 200, "body")));
    // Restoration forwards the actual measured trailing SDK row. The short
    // first window and later 40-slot steps use the pinned physical cursor.
    for (ticket, start, end, seam) in [(4, 0, 80, "entry-39"),
        (5, 40, 120, "entry-79"), (6, 80, 160, "entry-119"), (7, 120, 200, "entry-159")] {
        let key = b.render_key(&EntryId::Sdk(seam.into()));
        let request = b.begin(HistoryAction::ScrollNewer, ticket).unwrap();
        assert_eq!(request.params["before"], end);
        assert_eq!(request.params["sourceRevision"], "source-a");
        assert!(b.begin(HistoryAction::ScrollNewer, ticket + 1).is_err());
        assert!(b.receive_preserving(page(&request, start, end, 200, "body"), Some(seam)));
        assert_eq!(b.render_key(&EntryId::Sdk(seam.into())), key);
    }
    assert!(!b.can_newer());
    assert!(b.entries().iter().all(|entry| entry.id != EntryId::Sdk("entry-0".into())));
}
#[test]
fn automatic_page_requires_anchor_and_failure_only_releases_matching_request() {
    let mut b = browser();
    let latest = b.begin(HistoryAction::Latest, 1).unwrap();
    assert!(b.receive(page(&latest, 120, 200, 200, "old")));
    let retained = EntryId::Sdk("entry-130".into());
    let key = b.render_key(&retained);
    let older = b.begin(HistoryAction::ScrollOlder, 2).unwrap();
    let mut wrong = page(&older, 80, 160, 200, "ignored");
    wrong.connection_epoch = 2;
    assert!(!b.owns_response(&wrong));
    assert!(!b.receive_preserving(wrong, Some("entry-130")));
    assert!(b.pending());
    // A plain receive supplies no measured layout receipt, so it drains
    // the automatic request and preserves all old bodies and render keys.
    assert!(!b.receive(page(&older, 80, 160, 200, "unanchored")));
    assert!(!b.pending()); assert!(b.error().is_some());
    assert_eq!(b.cursor().unwrap().start, 120);
    assert_eq!(b.entries()[0].text, "old");
    assert_eq!(b.render_key(&retained), key);
    let retry = b.begin(HistoryAction::ScrollOlder, 3).unwrap();
    let mut failed = page(&retry, 80, 160, 200, "unused");
    failed.result = Err("read failed".into());
    assert!(!b.receive_preserving(failed, Some("entry-130")));
    assert!(!b.pending()); assert_eq!(b.cursor().unwrap().start, 120);
    // Only an explicit new begin retries; receive has scheduled no read.
    let retry = b.begin(HistoryAction::ScrollOlder, 4).unwrap();
    assert!(b.receive_preserving(page(&retry, 80, 160, 200, "new"), Some("entry-130")));
    assert_eq!(b.render_key(&retained), key);
    assert_eq!(b.cursor().unwrap().start, 80);
}
#[test]
fn retired_automatic_reply_drains_without_replacing_window() {
    let mut b = browser();
    let latest = b.begin(HistoryAction::Latest, 1).unwrap();
    assert!(b.receive(page(&latest, 120, 200, 200, "old")));
    let older = b.begin(HistoryAction::ScrollOlder, 2).unwrap();
    b.reject(older.ticket);
    assert!(b.pending());
    assert!(b.begin(HistoryAction::Latest, 3).is_err());
    assert!(!b.receive_preserving(page(&older, 80, 160, 200, "retired"), Some("entry-130")));
    assert!(!b.pending()); assert_eq!(b.cursor().unwrap().start, 120);
    assert_eq!(b.entries()[0].text, "old");
    assert!(b.begin(HistoryAction::Latest, 3).is_ok());
}
#[test]
fn invalid_page_preserves_window_and_empty_final_reuses_render_key() {
    let mut b = browser(); let first = b.begin(HistoryAction::Latest, 1).unwrap();
    assert!(b.receive(page(&first, 0, 1, 1, "old")));
    let id = EntryId::Sdk("entry-0".into()); let key = b.render_key(&id);
    let bad = b.begin(HistoryAction::Latest, 2).unwrap(); let mut response = page(&bad, 0, 1, 1, "bad");
    response.result.as_mut().unwrap()["target"]["sessionId"] = json!("other");
    assert!(!b.receive(response)); assert_eq!(b.entries()[0].text, "old"); assert!(b.error().is_some());
    let empty = b.begin(HistoryAction::Latest, 3).unwrap();
    assert!(b.receive(page(&empty, 0, 1, 1, ""))); assert_eq!(b.entries()[0].text, "");
    assert!(b.entries()[0].final_body); assert_eq!(b.render_key(&id), key);
    let empty_branch = b.begin(HistoryAction::Latest, 4).unwrap();
    assert!(b.receive(page(&empty_branch, 0, 0, 0, ""))); assert!(b.loaded()); assert!(b.entries().is_empty());
}
