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
            "page":{"entries":rows,"toolResults":[],"start":offset,"end":next,"total":total,"leafId":"leaf","mode":"build"}})) }
}
#[test]
fn stages_chunks_and_commits_once_with_local_full_index() {
    let mut browser = browser();
    let first = browser.begin(HistoryAction::Latest, 1).unwrap();
    assert_eq!(first.params["limit"], 200);
    for mode in [crate::agent_wire::AgentMode::ReadOnly, crate::agent_wire::AgentMode::Interactive] {
        assert!(crate::agent_wire::validate_request(mode, first.method, &first.params).is_ok());
    }
    assert!(!browser.receive(chunk(&first, "r1", 0, 0, 200, 230)));
    assert!(browser.entries().is_empty());
    assert!(browser.pending());
    assert!(browser.has_continuation());
    let next = browser.load_continuation(2).unwrap();
    assert_eq!(next.params["transfer"]["snapshotId"], "history-11111111-1111-4111-8111-111111111111");
    assert_eq!(next.params["transfer"]["offset"], 200);
    for mode in [crate::agent_wire::AgentMode::ReadOnly, crate::agent_wire::AgentMode::Interactive] {
        assert!(crate::agent_wire::validate_request(mode, next.method, &next.params).is_ok());
    }
    assert!(browser.receive(chunk(&next, "r1", 0, 200, 230, 230)));
    assert_eq!(browser.entries().len(), 230);
    assert_eq!(browser.cursor().unwrap().start, 0);
    assert_eq!(browser.cursor().unwrap().end, 230);
    assert_eq!(browser.index().unwrap().landmarks.last().unwrap().entry_index, 228);
    assert_eq!(browser.index().unwrap().landmarks.last().unwrap().ordinal, 115);
    assert!(!browser.needs_index());
    assert!(!browser.pending());
}
#[test]
fn failed_suffix_keeps_full_cache_then_refresh_reuses_verified_prefix() {
    let mut browser = browser();
    let first = browser.begin(HistoryAction::Latest, 1).unwrap();
    assert!(browser.receive(chunk(&first, "r1", 0, 0, 20, 20)));
    let old_key = browser.render_key(&EntryId::Sdk("entry-0".into()));
    let refresh = browser.begin(HistoryAction::Refresh { entry_id: "entry-0".into() }, 2).unwrap();
    assert_eq!(refresh.params["transfer"]["baseRevision"], "r1");
    assert!(!browser.receive(chunk(&refresh, "r2", 20, 20, 21, 22)));
    assert_eq!(browser.entries().len(), 20);
    let next = browser.load_continuation(3).unwrap();
    let mut failure = chunk(&next, "r2", 20, 21, 22, 22);
    failure.result = Err("fixture failure".into());
    assert!(!browser.receive(failure));
    assert_eq!(browser.source_revision(), Some("r1"));
    assert_eq!(browser.entries().len(), 20);
    let retry = browser.begin(HistoryAction::Latest, 4).unwrap();
    assert_eq!(retry.params["transfer"]["baseRevision"], "r1");
    assert!(browser.receive(chunk(&retry, "r3", 20, 20, 22, 22)));
    assert_eq!(browser.entries().len(), 22);
    assert_eq!(browser.render_key(&EntryId::Sdk("entry-0".into())), old_key);
    assert_eq!(browser.accepted_prefix(), 20);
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
    assert!(!browser.receive(chunk(&refresh, "r2", 2, 2, 3, 4)));
    assert_eq!(browser.completed_read_ticket(), None);
    assert_eq!(browser.entries().len(), 2);
    let next = browser.load_continuation(4).unwrap();
    assert!(browser.receive(chunk(&next, "r2", 2, 3, 4, 4)));
    assert_eq!(browser.completed_read_ticket(), Some(3));
    assert_eq!(browser.entries().len(), 4);
    assert!(!browser.needs_source_refresh());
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
        "message":{"role":"toolResult","toolCallId":"call","toolName":"read","isError":false,"content":[]}});
    assert!(browser.receive(response));
    assert_eq!(browser.history_tool_calls()[0].result_entry_id.as_deref(), Some("result-entry"));
}
