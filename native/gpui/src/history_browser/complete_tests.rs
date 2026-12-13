use super::*;

fn browser() -> HistoryBrowser {
    HistoryBrowser::new_complete(HistoryTarget { cwd: "/work".into(), session_path: "/sdk/a.jsonl".into(), session_id: "a".into() }, 1, 1).unwrap()
}
fn chunk(request: &HistoryRequest, revision: &str, prefix: u64, offset: u64, next: u64, total: u64) -> Response {
    let rows: Vec<_> = (offset..next).map(|n| json!({"type":"message","id":format!("entry-{n}"),
        "message":{"role":if n % 2 == 0 { "user" } else { "assistant" },"content":format!("row {n}"),"stopReason":"stop"}})).collect();
    Response { connection_epoch: 1, id: request.ticket, ticket: request.ticket, method: request.method,
        result: Ok(json!({"target":request.params["target"],"sourceRevision":revision,
            "transfer":{"snapshotId":"history-11111111-1111-4111-8111-111111111111","baseRevision":request.params["transfer"]["baseRevision"],
                "prefix":prefix,"offset":offset,"next":next,"total":total,"done":next == total},
            "page":{"entries":rows,"toolResults":[],"start":offset,"end":next,"total":total,
                "leafId":if total == 0 { Value::Null } else { json!("leaf") },"mode":"build"}})) }
}
#[test]
fn stages_chunks_and_commits_once_with_local_full_index() {
    let mut browser = browser();
    let first = browser.begin(HistoryAction::Latest, 1).unwrap();
    assert!(first.params["limit"].is_null());
    assert_eq!(first.params["context"], true);
    for mode in [crate::agent_wire::AgentMode::ReadOnly, crate::agent_wire::AgentMode::Interactive] {
        assert!(crate::agent_wire::validate_request(mode, first.method, &first.params).is_ok());
    }
    assert!(!browser.receive(chunk(&first, "r1", 0, 0, 220, 230)));
    assert!(browser.entries().is_empty());
    assert!(browser.pending());
    assert!(browser.has_continuation());
    let next = browser.load_continuation(2).unwrap();
    assert_eq!(next.params["transfer"]["snapshotId"], "history-11111111-1111-4111-8111-111111111111");
    assert_eq!(next.params["transfer"]["offset"], 220);
    assert!(next.params.get("context").is_none());
    for mode in [crate::agent_wire::AgentMode::ReadOnly, crate::agent_wire::AgentMode::Interactive] {
        assert!(crate::agent_wire::validate_request(mode, next.method, &next.params).is_ok());
    }
    assert!(browser.receive(chunk(&next, "r1", 0, 220, 230, 230)));
    assert_eq!(browser.entries().len(), 230);
    assert_eq!(browser.cursor().unwrap().start, 0);
    assert_eq!(browser.cursor().unwrap().end, 230);
    assert_eq!(browser.index().unwrap().landmarks.last().unwrap().entry_index, 228);
    assert_eq!(browser.index().unwrap().landmarks.last().unwrap().ordinal, 115);
    assert!(!browser.needs_index());
    assert!(!browser.pending());
}
fn context(request: &HistoryRequest) -> Response {
    let mut response = chunk(request, "r1", 0, 0, 0, 5);
    let value = response.result.as_mut().unwrap();
    value["context"] = json!(true);
    value["page"]["total"] = json!(2);
    value["page"]["end"] = json!(2);
    value["page"]["entries"] = json!([
        {"type":"compaction","id":"compact","parentId":"entry-0","timestamp":"1970-01-01T00:00:00Z","summary":"Exact SDK summary"},
        {"type":"message","id":"entry-4","message":{"role":"user","content":"preview body"}}
    ]);
    response
}

#[test]
fn context_is_display_only_and_the_original_root_commits_the_same_snapshot() {
    let mut b = browser();
    let root = b.begin(HistoryAction::Latest, 10).unwrap();
    let mut work = b.take_response_work();
    assert!(!work.receive(context(&root)));
    assert!(b.adopt_context_preview(root.ticket, &work));
    assert!(b.accepts_work(root.ticket));
    assert!(b.is_context_preview());
    assert!(b.pending() && !b.navigation_pending());
    assert!(b.context_user_anchor("entry-4"));
    assert!(!b.context_user_anchor("compact"));
    assert!(!b.context_user_anchor("entry-0"));
    assert_eq!(b.entries()[0].role, Role::Compaction);
    assert!(b.entries()[0].text.is_empty(), "the internal compaction boundary has no visible text");
    assert!(b.message_time(&b.entries()[0].id).is_none());
    assert!(b.message_time(&b.entries()[1].id).unwrap().timestamp.is_none());
    assert!(!b.loaded() && !b.has_complete_cache());
    assert!(b.completed_read_ticket().is_none() && b.index().is_none());
    assert_eq!(b.cursor().map(|cursor| (cursor.start, cursor.end, cursor.total)), Some((0, 2, 2)));
    assert_eq!(b.source_revision(), Some("r1"));
    assert_eq!(b.source_total(), Some(5));
    assert!(b.physical_position("entry-4").is_none());

    let first = work.load_continuation(11).unwrap();
    assert_eq!(first.params["sourceRevision"], "r1");
    assert_eq!(first.params["transfer"], json!({"snapshotId":"history-11111111-1111-4111-8111-111111111111",
        "offset":0,"baseRevision":null}));
    assert!(!work.receive(chunk(&first, "r1", 0, 0, 4, 5)));
    assert_eq!(work.entries(), b.entries());
    let last = work.load_continuation(12).unwrap();
    assert!(work.receive(chunk(&last, "r1", 0, 4, 5, 5)));
    assert!(work.loaded() && work.has_complete_cache());
    assert!(!work.is_context_preview());
    assert_eq!(work.source_total(), b.source_total());
    assert_eq!(work.source_revision(), b.source_revision());
    assert_eq!(work.completed_read_ticket(), Some(root.ticket));
    assert_eq!(work.index_ticket(), Some(root.ticket));
    assert_eq!(work.physical_position("entry-4"), Some(4));
    work.set_active(false);
    work.activate(1, 3).unwrap();
    let refresh = work.begin(HistoryAction::Latest, 13).unwrap();
    assert!(refresh.params.get("context").is_none());
    assert_eq!(work.entries().len(), 5);
}

#[test]
fn early_index_adoption_checks_the_exact_context_and_retains_only_its_appearance_on_invalidation() {
    fn index(work: &HistoryBrowser) -> EarlyHistoryIndex {
        let mut read = work.context_index_read(10).unwrap();
        let params = read.params();
        assert_eq!(params["cursor"], 0);
        assert_eq!(params["sourceRevision"], "r1");
        let mut data = json!({"target":params["target"],"sourceRevision":"r1",
            "index":{"sessionPath":"/sdk/a.jsonl","leafId":"leaf","totalEntries":5,"landmarks":[
                {"entryId":"entry-0","entryIndex":0,"ordinal":1,"snippet":"first"},
                {"entryId":"entry-4","entryIndex":4,"ordinal":2,"snippet":"last"}]}});
        assert!(read.append(&data).is_err(), "frozen reads require a page receipt");
        data["indexPage"] = json!({"start":0,"end":2,"total":2});
        read.append(&data).unwrap().unwrap()
    }
    let mut front = browser();
    let root = front.begin(HistoryAction::Latest, 10).unwrap();
    let mut work = front.take_response_work();
    assert!(!work.receive(context(&root)));
    assert!(front.adopt_context_preview(root.ticket, &work));

    // Even matching root/target/revision/total/leaf is insufficient with a
    // publication from another frozen Context.
    let mut other = browser();
    let other_root = other.begin(HistoryAction::Latest, 10).unwrap();
    let mut other_context = context(&other_root);
    other_context.result.as_mut().unwrap()["transfer"]["snapshotId"] =
        json!("history-22222222-2222-4222-8222-222222222222");
    assert!(!other.receive(other_context));
    assert!(front.adopt_context_index(10, 10, index(&other)).is_err());
    assert!(front.adopt_context_index(10, 10, index(&work)).is_ok());
    assert!(front.has_early_index() && front.index_ticket() == Some(10));

    front.invalidate_source();
    assert!(front.index().is_none() && front.index_ticket().is_none());
    assert_eq!(front.retained_index_ticket(), Some(10));
    let next = work.load_continuation(11).unwrap();
    let mut failed = chunk(&next, "r1", 0, 0, 5, 5);
    failed.result = Err("operation-failed".into());
    assert!(!work.receive(failed));
    work.keep_context_index(&mut front);
    assert!(work.index().is_none());
    assert_eq!(work.retained_index_ticket(), Some(10));
    assert!(work.completed_read_ticket().is_none());
    work.set_active(false);
    assert!(work.retained_index_ticket().is_none());
}

#[test]
fn newer_source_retires_navigation_when_the_frozen_body_finishes() {
    let mut front = browser();
    let root = front.begin(HistoryAction::Latest, 10).unwrap();
    let mut work = front.take_response_work();
    assert!(!work.receive(context(&root)));
    assert!(front.adopt_context_preview(10, &work));
    front.invalidate_source();
    let next = work.load_continuation(11).unwrap();
    assert!(work.receive(chunk(&next, "r1", 0, 0, 5, 5)));
    assert_eq!(work.index_ticket(), Some(10));
    work.carry_source_refresh(&front);
    assert!(work.loaded() && work.needs_source_refresh());
    assert_eq!(work.completed_read_ticket(), Some(10));
    assert!(work.index_ticket().is_none() && work.index().is_none());
    assert_eq!(work.retained_index_ticket(), Some(10));
    assert_eq!(work.retained_index().unwrap().landmarks.len(), 3);
}

#[test]
fn context_suffix_failure_keeps_rows_and_allows_a_fresh_read() {
    let mut b = browser();
    let root = b.begin(HistoryAction::Latest, 1).unwrap();
    assert!(!b.receive(context(&root)));
    let next = b.load_continuation(2).unwrap();
    let mut different = chunk(&next, "r1", 0, 0, 5, 5);
    different.result.as_mut().unwrap()["transfer"]["snapshotId"] =
        json!("history-22222222-2222-4222-8222-222222222222");
    assert!(!b.receive(different));
    assert_eq!(b.error(), Some("history snapshot changed"));
    assert!(b.context_user_anchor("entry-4") && !b.pending());
    assert!(b.completed_read_ticket().is_none());
    let retry = b.begin(HistoryAction::Latest, 3).unwrap();
    assert!(retry.params.get("context").is_none());
    assert_eq!(retry.params["transfer"], json!({"snapshotId":null,"offset":0,"baseRevision":null}));
    assert!(b.receive(chunk(&retry, "r2", 0, 0, 5, 5)));
    assert!(!b.is_context_preview());
    assert_eq!(b.completed_read_ticket(), Some(3));
}

#[test]
fn context_rejects_wrong_receipts_and_old_selection_publications() {
    let mut b = browser();
    let root = b.begin(HistoryAction::Latest, 1).unwrap();
    let mut malformed = context(&root);
    malformed.result.as_mut().unwrap()["transfer"]["next"] = json!(2);
    assert!(!b.receive(malformed));
    assert!(!b.is_context_preview() && !b.has_continuation());
    let root = b.begin(HistoryAction::Latest, 2).unwrap();
    let mut work = b.take_response_work();
    assert!(!work.receive(context(&root)));
    b.set_active(false);
    b.activate(1, 3).unwrap();
    assert!(!b.adopt_context_preview(2, &work));
    assert!(!b.is_context_preview());
}

#[test]
fn confirmed_unsent_root_preserves_the_verified_prefix() {
    let mut browser = browser();
    let first = browser.begin(HistoryAction::Latest, 1).unwrap();
    assert!(browser.receive(chunk(&first, "r1", 0, 0, 20, 20)));
    let old_key = browser.render_key(&EntryId::Sdk("entry-0".into()));
    let refresh = browser.begin(HistoryAction::Refresh { entry_id: "entry-0".into() }, 2).unwrap();
    assert_eq!(refresh.params["transfer"]["baseRevision"], "r1");
    browser.admission_failed(refresh.ticket);
    assert_eq!(browser.source_revision(), Some("r1"));
    assert_eq!(browser.entries().len(), 20);
    let retry = browser.begin(HistoryAction::Latest, 3).unwrap();
    assert_eq!(retry.params["transfer"]["baseRevision"], "r1");
    assert!(browser.receive(chunk(&retry, "r3", 20, 20, 22, 22)));
    assert_eq!(browser.entries().len(), 22);
    assert_eq!(browser.render_key(&EntryId::Sdk("entry-0".into())), old_key);
    assert_eq!(browser.accepted_prefix(), 20);
}
#[test]
fn refreshed_index_uses_physical_prefix_across_skipped_slots() {
    let mut b = browser();
    let first = b.begin(HistoryAction::Latest, 1).unwrap();
    let mut initial = chunk(&first, "r1", 0, 0, 6, 6);
    let rows = &mut initial.result.as_mut().unwrap()["page"]["entries"];
    rows[0]["message"]["timestamp"] = json!(1234);
    rows[1] = json!({"type":"custom","id":"metadata"});
    assert!(b.receive(initial));
    let old = b.index().unwrap().clone();
    let refresh = b.begin(HistoryAction::Latest, 2).unwrap();
    assert!(!b.receive(chunk(&refresh, "r2", 4, 4, 5, 7)));
    assert!(std::sync::Arc::ptr_eq(&b.index().unwrap().landmarks, &old.landmarks));
    let next = b.load_continuation(3).unwrap();
    assert_eq!(b.physical_position("entry-6"), None);
    assert!(b.receive(chunk(&next, "r2", 4, 5, 7, 7)));
    let index = b.index().unwrap();
    assert_eq!(index.landmarks.iter().map(|row| (row.entry_index, row.ordinal)).collect::<Vec<_>>(),
        [(0, 1), (2, 2), (4, 3), (6, 4)]);
    assert_eq!(index.landmarks[0].message_timestamp, Some(1234.));
    assert_eq!(b.physical_position("metadata"), Some(1));
    assert_eq!(b.physical_position("entry-6"), Some(6));
    assert_eq!(b.index_ticket(), Some(2));
}

#[test]
fn failed_atomic_commit_preserves_old_display_but_loses_the_comparison_base() {
    let mut b = browser();
    let first = b.begin(HistoryAction::Latest, 1).unwrap();
    assert!(b.receive(chunk(&first, "r", 0, 0, 2, 2)));
    let refresh = b.begin(HistoryAction::Latest, 2).unwrap();
    let mut conflict = chunk(&refresh, "r", 1, 1, 2, 2);
    // Valid page; ChatState rejects the changed role for an already displayed ID.
    conflict.result.as_mut().unwrap()["page"]["entries"][0]["message"]["role"] = json!("user");
    assert!(!b.receive(conflict));
    assert_eq!(b.error(), Some("invalid complete history"));
    assert_eq!(b.index_ticket(), Some(1));
    assert_eq!(b.completed_read_ticket(), Some(1));
    assert_eq!(b.entries()[1].role, Role::Assistant);
    let full = b.begin(HistoryAction::Latest, 3).unwrap();
    assert!(full.params["transfer"]["baseRevision"].is_null());
}
#[test]
fn cached_activation_requires_new_logical_source_receipt_and_clears_prior_error() {
    let mut browser = browser();
    let first = browser.begin(HistoryAction::Latest, 1).unwrap();
    assert!(browser.receive(chunk(&first, "r1", 0, 0, 2, 2)));
    browser.set_active(false);
    browser.activate(1, 3).unwrap();
    assert!(browser.loaded());
    assert_eq!(browser.entries().len(), 2);
    assert!(browser.needs_source_refresh());
    assert_eq!(browser.completed_read_ticket(), None);
    let refresh = browser.begin(HistoryAction::Latest, 2).unwrap();
    assert_eq!(refresh.params["transfer"]["baseRevision"], "r1");
    let mut failure = chunk(&refresh, "r2", 2, 2, 3, 3);
    failure.result = Err("source read failed".into());
    assert!(!browser.receive(failure));
    assert!(browser.error().is_some());
    assert!(!browser.needs_source_refresh());
    assert_eq!(browser.completed_read_ticket(), None);
    assert_eq!(browser.entries().len(), 2);
    browser.activate(1, 5).unwrap();
    assert!(browser.error().is_none());
    assert!(browser.needs_source_refresh());
    let refresh = browser.begin(HistoryAction::Latest, 3).unwrap();
    assert!(refresh.params["transfer"]["baseRevision"].is_null());
    assert!(!browser.receive(chunk(&refresh, "r2", 0, 0, 3, 4)));
    assert_eq!(browser.completed_read_ticket(), None);
    assert_eq!(browser.entries().len(), 2);
    let next = browser.load_continuation(4).unwrap();
    assert!(browser.receive(chunk(&next, "r2", 0, 3, 4, 4)));
    assert_eq!(browser.completed_read_ticket(), Some(3));
    assert_eq!(browser.entries().len(), 4);
    assert!(!browser.needs_source_refresh());
}
#[test]
fn certified_whole_branch_retickets_existing_rows_and_landmarks_including_loaded_empty() {
    for total in [0, 4] {
        let mut b = browser();
        let first = b.begin(HistoryAction::Latest, 1).unwrap();
        assert!(b.receive(chunk(&first, "r1", 0, 0, total, total)));
        assert!(b.loaded() && !b.last_complete_reused());
        let rows = b.entries().as_ptr();
        let previous = b.index().unwrap().clone();
        let anchor = b.entries().first().map(|row| crate::chat_state::ReadAnchor { entry: row.id.clone(), offset: 7. });
        b.chat.user_reading(anchor.clone(), false).unwrap();
        let restore = b.chat.begin_restore().unwrap();
        b.invalidate_source();
        assert!(b.needs_source_refresh() && b.index().is_none());
        assert_eq!(b.index_ticket(), None);
        for (ticket, revision) in [(2, "r2"), (3, "r2")] {
            let refresh = b.begin(HistoryAction::Latest, ticket).unwrap();
            assert!(b.receive(chunk(&refresh, revision, total, total, total, total)));
            assert!(b.last_complete_reused());
            assert_eq!(b.chat.pending_history(), 0);
            assert_eq!(b.chat.history_error(), None);
            assert_eq!(restore.as_ref().and_then(|ticket| b.chat.restore_target(ticket)), anchor.as_ref());
            assert!(!b.chat.follows_end() && !b.needs_source_refresh());
            assert_eq!(b.entries().as_ptr(), rows);
            let index = b.index().unwrap();
            assert!(std::sync::Arc::ptr_eq(&index.landmarks, &previous.landmarks));
            assert_eq!(previous.source_revision, "r1");
            assert_eq!(b.source_revision(), Some(revision));
            assert_eq!(index.source_revision, revision);
            assert_eq!(b.index_ticket(), Some(ticket));
            assert_eq!(b.image_page_ticket(), Some(ticket));
            assert_eq!(b.accepted_prefix(), total);
        }
    }
}
#[test]
fn zero_suffix_validates_page_and_does_not_hide_physical_truncation_or_dependencies() {
    let mut b = browser();
    let first = b.begin(HistoryAction::Latest, 1).unwrap();
    let mut resp = chunk(&first, "r1", 0, 0, 3, 3);
    resp.result.as_mut().unwrap()["page"]["entries"][2] = json!({"type":"custom","id":"metadata"});
    assert!(b.receive(resp));
    let refresh = b.begin(HistoryAction::Latest, 2).unwrap();
    let mut deps = chunk(&refresh, "r1", 3, 3, 3, 3);
    deps.result.as_mut().unwrap()["page"]["toolResults"] = json!([{}]);
    assert!(b.receive(deps)); // normal page semantics: unsupported sidecar
    assert!(!b.last_complete_reused());
    assert_eq!(b.entries().len(), 2);
    let shorter = b.begin(HistoryAction::Latest, 3).unwrap();
    assert!(b.receive(chunk(&shorter, "r2", 2, 2, 2, 2)));
    assert!(!b.last_complete_reused());
    assert_eq!(b.entries().len(), 2);
    assert_eq!(b.physical_position("metadata"), None);
    assert_eq!(b.index().unwrap().total, 2);
    let refresh = b.begin(HistoryAction::Latest, 4).unwrap();
    let mut malformed = chunk(&refresh, "r2", 2, 2, 2, 2);
    malformed.result.as_mut().unwrap()["page"]["entries"] = json!([{"type":"custom"}]);
    assert!(!b.receive(malformed));
    assert!(!b.last_complete_reused());
    assert_eq!(b.completed_read_ticket(), Some(3));
    let full = b.begin(HistoryAction::Latest, 5).unwrap();
    assert!(full.params["transfer"]["baseRevision"].is_null());
}
#[test]
fn retired_same_revision_final_requires_full_contents_before_comparing_again() {
    let mut b = browser();
    let first = b.begin(HistoryAction::Latest, 1).unwrap();
    assert!(b.receive(chunk(&first, "r", 0, 0, 2, 2)));
    let changed = |req: &HistoryRequest| {
        let mut reply = chunk(req, "r", 0, 0, 2, 2);
        reply.result.as_mut().unwrap()["page"]["entries"][0]["message"]["content"] = json!("changed");
        reply
    };
    let old = b.begin(HistoryAction::Latest, 2).unwrap();
    b.invalidate_source(); // Runtime event after dispatch; Node may already have completed.
    assert!(b.pending());
    assert!(!b.receive(changed(&old)));
    assert!(b.needs_source_refresh());
    assert_eq!(b.entries()[0].text, "row 0");
    assert_eq!(b.completed_read_ticket(), Some(1));
    assert_eq!(b.index_ticket(), None);
    for (ticket, claimed) in [(3, json!("r")), (4, Value::Null)] {
        let req = b.begin(HistoryAction::Latest, ticket).unwrap();
        assert!(req.params["transfer"]["baseRevision"].is_null());
        let mut fake = chunk(&req, "r", 2, 2, 2, 2);
        fake.result.as_mut().unwrap()["transfer"]["baseRevision"] = claimed;
        assert!(!b.receive(fake));
        assert!(!b.pending() && !b.last_complete_reused());
        assert_eq!(b.completed_read_ticket(), Some(1));
        assert_eq!(b.entries()[0].text, "row 0");
    }
    let full = b.begin(HistoryAction::Latest, 5).unwrap();
    assert!(full.params["transfer"]["baseRevision"].is_null());
    assert!(b.receive(changed(&full)));
    assert_eq!(b.entries()[0].text, "changed");
    assert_eq!(b.index().unwrap().landmarks[0].snippet, "changed");
    assert_eq!(b.index_ticket(), Some(5));
    let comparable = b.begin(HistoryAction::Latest, 6).unwrap();
    assert_eq!(comparable.params["transfer"]["baseRevision"], "r");
    assert!(b.receive(chunk(&comparable, "r", 2, 2, 2, 2)) && b.last_complete_reused());
}
#[test]
fn retired_selection_and_inflight_live_edit_cannot_shortcut_on_matching_revision_and_length() {
    let mut b = browser();
    let first = b.begin(HistoryAction::Latest, 1).unwrap();
    assert!(b.receive(chunk(&first, "r", 0, 0, 2, 2)));
    let old = b.begin(HistoryAction::Latest, 2).unwrap();
    b.activate(1, 2).unwrap();
    assert!(!b.receive(chunk(&old, "r", 2, 2, 2, 2)));
    assert_eq!(b.completed_read_ticket(), None);
    let fresh = b.begin(HistoryAction::Latest, 3).unwrap();
    assert!(fresh.params["transfer"]["baseRevision"].is_null());
    assert!(b.receive(chunk(&fresh, "r", 0, 0, 2, 2)));
    assert!(!b.last_complete_reused());
    let refresh = b.begin(HistoryAction::Latest, 4).unwrap();
    let scope = b.chat.scope().clone();
    let mut live = b.entries()[1].clone();
    live.text = "new live final".into();
    assert!(b.chat.apply_live(&scope, 1, live).unwrap());
    assert!(b.receive(chunk(&refresh, "r", 2, 2, 2, 2)));
    assert!(!b.last_complete_reused());
    assert_eq!(b.entries()[1].text, "new live final");
}
#[test]
fn complete_history_has_no_whole_collection_row_limit() {
    let mut browser = browser();
    let mut offset = 0;
    let mut ticket = 1;
    while offset < 2200 {
        let request = if offset == 0 { browser.begin(HistoryAction::Latest, ticket).unwrap() }
            else { browser.load_continuation(ticket).unwrap() };
        let next = (offset + 200).min(2200);
        assert_eq!(browser.receive(chunk(&request, "r1", 0, offset, next, 2200)), next == 2200);
        offset = next;
        ticket += 1;
    }
    assert_eq!(browser.entries().len(), 2200);
}
#[test]
fn hiding_between_chunks_retires_one_logical_ticket() {
    let mut browser = browser();
    let request = browser.begin(HistoryAction::Latest, 1).unwrap();
    assert!(!browser.receive(chunk(&request, "r1", 0, 0, 200, 201)));
    assert_eq!(browser.chat.pending_history(), 1);
    browser.set_active(false);
    assert_eq!(browser.chat.pending_history(), 0);
    assert!(!browser.pending());
    assert!(!browser.has_continuation());
}
#[test]
fn cross_chunk_tools_join_exact_call_and_result_ids() {
    let mut browser = browser();
    let first = browser.begin(HistoryAction::Latest, 1).unwrap();
    let mut response = chunk(&first, "r1", 0, 0, 1, 2);
    response.result.as_mut().unwrap()["page"]["entries"][0] = json!({"type":"message","id":"call-entry",
        "message":{"role":"assistant","content":[{"type":"toolCall","id":"call","name":"read"}],"stopReason":"toolUse"}});
    assert!(!browser.receive(response));
    let next = browser.load_continuation(2).unwrap();
    let mut response = chunk(&next, "r1", 0, 1, 2, 2);
    response.result.as_mut().unwrap()["page"]["entries"][0] = json!({"type":"message","id":"result-entry",
        "message":{"role":"toolResult","toolCallId":"call","toolName":"read","isError":false,"content":[],
            "_pionToolSummary":"输出已省略（1 段文本）",
            "_pionToolOutput":{"version":1,"text":"saved preview","omitted":false}}});
    assert!(browser.receive(response));
    let tool = &browser.history_tool_calls()[0];
    assert_eq!(tool.result_entry_id.as_deref(), Some("result-entry"));
    assert_eq!(tool.result.as_deref(), Some("saved preview"));
}
