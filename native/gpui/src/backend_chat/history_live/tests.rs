use super::*;

fn event(revision: u64, mut event: Value) -> Value {
    event["_pionLive"] =
        json!({"revision":revision,"backendId":"live","cwd":"/w","sessionPath":"/sdk/a.jsonl"});
    event
}
fn page(request: &HistoryRequest, start: u64, end: u64, total: u64, evidence: Value) -> Response {
    let entries: Vec<_> = (start..end)
        .map(|n| {
            json!({"type":"message","id":format!("e{n}"),
        "message":{"role":"assistant","content":"disk","stopReason":"stop"}})
        })
        .collect();
    Response {
        connection_epoch: 1,
        ticket: request.ticket,
        id: request.ticket,
        method: request.method,
        result: Ok(json!({
        "target":request.params["target"],"sourceRevision":"source","liveMatches":evidence,
        "page":{"entries":entries,"toolResults":[],"start":start,"end":end,"total":total,"leafId":"leaf","mode":"build"}})),
    }
}

#[test]
fn complete_transfer_keeps_live_output_arriving_between_chunks() {
    let mut h = HistoryLive::new(HistoryTarget {
        cwd: "/w".into(), session_path: "/sdk/a.jsonl".into(), session_id: "a".into(),
    }, 1, 1).unwrap();
    h.domain_state(1, 1, &json!({"sessionId":"a","sessionFile":"/sdk/a.jsonl","liveState":{
        "revision":0,"backendId":"live","cwd":"/w","sessionPath":"/sdk/a.jsonl","events":[]}})).unwrap();
    let req = h.begin(HistoryAction::Latest, 1).unwrap();
    let mut first = page(&req, 0, 1, 2, json!([]));
    first.result.as_mut().unwrap()["transfer"] = json!({"snapshotId":"history-11111111-1111-4111-8111-111111111111","baseRevision":null,
        "prefix":0,"offset":0,"next":1,"total":2,"done":false});
    assert!(!h.receive_preserving(first, None));
    assert!(h.has_continuation());
    h.domain_event(1, 1, &event(1, json!({"type":"message_end","message":{
        "role":"assistant","content":"arrived live","stopReason":"stop","_pionLiveMessageId":"m"}}))).unwrap();
    let live_id = h.entries()[0].id.clone();
    let live_key = h.render_key(&live_id);
    let req = h.load_continuation(2).unwrap();
    let mut last = page(&req, 1, 2, 2, json!([]));
    last.result.as_mut().unwrap()["transfer"] = json!({"snapshotId":"history-11111111-1111-4111-8111-111111111111","baseRevision":null,
        "prefix":0,"offset":1,"next":2,"total":2,"done":true});
    assert!(h.receive_preserving(last, None));
    assert_eq!(h.entries().len(), 3);
    assert_eq!(h.render_key(&live_id), live_key);
    assert_eq!(h.entries().last().unwrap().text, "arrived live");
    assert!(!h.needs_index());
}

#[test]
fn older_window_stays_fixed_then_latest_rejoins_by_source_with_same_key() {
    let mut h = HistoryLive::new_legacy(
        HistoryTarget {
            cwd: "/w".into(),
            session_path: "/sdk/a.jsonl".into(),
            session_id: "a".into(),
        },
        1,
        1,
    )
    .unwrap();
    h.domain_state(
        1,
        1,
        &json!({"sessionId":"a","sessionFile":"/sdk/a.jsonl","liveState":{
        "revision":0,"backendId":"live","cwd":"/w","sessionPath":"/sdk/a.jsonl","events":[]}}),
    )
    .unwrap();
    h.domain_event(1, 1, &event(1, json!({"type":"message_start","message":{
        "role":"assistant","content":"disk","_pionLiveMessageId":"m","_pionEntryInputId":"token","_pionLiveEntryId":"e0"}}))).unwrap();
    let local = h.entries()[0].id.clone();
    assert!(matches!(local, EntryId::Live(_))); // deliberately untrusted legacy hint
    let key = h.render_key(&local);
    let req = h.begin(HistoryAction::Latest, 1).unwrap();
    assert_eq!(req.params["liveProbes"], json!(["input:token"]));
    let receipt = json!([{"entryId":"e100","position":100,"inputId":"token"}]);
    let mut response = page(&req, 80, 160, 160, receipt);
    response.result.as_mut().unwrap()["page"]["entries"][20]["message"]["_pionThinkingSummary"] =
        json!({"source":"openai-codex-responses","text":"complete disk summary","partial":false});
    assert!(h.receive_preserving(response, None));
    assert_eq!(h.entries().len(), 80); // equal text in every disk row is irrelevant
    let joined = EntryId::Sdk("e100".into());
    assert_eq!(h.render_key(&joined), key);
    assert_eq!(h.thinking_summary(&joined).unwrap().text, "complete disk summary");
    assert!(!h.thinking_summary(&joined).unwrap().partial);
    assert!(h.thinking_summary(&local).is_none());
    let req = h.begin(HistoryAction::Older, 2).unwrap();
    assert!(h.receive_preserving(
        page(&req, 0, 80, 160, json!([{"entryId":"e100","position":100}])),
        None
    ));
    let old = h.entries().to_vec();
    h.domain_event(
        1,
        1,
        &event(
            2,
            json!({"type":"message_end","message":{
        "role":"assistant","content":"","stopReason":"stop","_pionLiveMessageId":"m",
        "_pionThinkingSummary":{"source":"openai-codex-responses","text":"","partial":false}}}),
        ),
    )
    .unwrap();
    assert_eq!(h.entries(), old);
    let req = h.begin(HistoryAction::Newer, 3).unwrap();
    assert!(h.receive_preserving(page(&req, 80, 160, 160, json!([])), None));
    assert_eq!(h.entries()[20].text, ""); // complete empty final survives paging
    assert_eq!(h.entries().len(), 80);
    assert_eq!(h.render_key(&joined), key);
    let summary = h.thinking_summary(&joined).unwrap();
    assert!(summary.text.is_empty());
    assert!(!summary.partial);
}

#[test]
fn tool_groups_follow_the_assistant_through_live_history_and_empty_final() {
    use pion_native_dev::tool_activity::ToolStatus;

    let mut h = HistoryLive::new_legacy(HistoryTarget {
        cwd: "/w".into(), session_path: "/sdk/a.jsonl".into(), session_id: "a".into(),
    }, 1, 1).unwrap();
    h.domain_state(1, 1, &json!({"sessionId":"a","sessionFile":"/sdk/a.jsonl","liveState":{
        "revision":0,"backendId":"live","cwd":"/w","sessionPath":"/sdk/a.jsonl","events":[]}})).unwrap();
    let user = json!({"role":"user","content":"question","_pionLiveMessageId":"user","_pionNativeEntryId":"u"});
    let calls = json!([{"type":"toolCall","id":"read","name":"read"},{"type":"toolCall","id":"search","name":"grep"}]);
    let assistant = json!({"role":"assistant","content":calls,"_pionLiveMessageId":"message","_pionEntryInputId":"input"});
    let mut deliver = |revision, payload| h.domain_event(1, 1, &event(revision, payload)).unwrap();
    deliver(1, json!({"type":"message_start","message":user}));
    deliver(2, json!({"type":"message_end","message":assistant}));
    deliver(3, json!({"type":"tool_execution_start","toolCallId":"search","toolName":"grep"}));
    let group = &h.tool_activity_groups()[0];
    assert_eq!(group.user_id, Some(EntryId::Sdk("u".into())));
    let key = group.assistant_key;
    assert_eq!(group.calls[0].status, ToolStatus::Unconfirmed);
    assert_eq!(group.calls[1].status, ToolStatus::Running);
    h.domain_event(1, 1, &event(4, json!({"type":"agent_settled"}))).unwrap();
    assert_eq!(h.tool_activity_groups()[0].calls[0].status, ToolStatus::Unconfirmed);
    h.domain_event(1, 1, &event(5, json!({"type":"tool_execution_end","toolCallId":"search","toolName":"grep",
        "isError":true,"_pionToolSummary":"输出已省略（1 段文本）"}))).unwrap();
    assert_eq!(h.tool_activity_groups()[0].calls[1].status, ToolStatus::Failed);
    let req = h.begin(HistoryAction::Latest, 1).unwrap();
    let mut response = page(&req, 0, 3, 3, json!([{"position":1,"entryId":"a","inputId":"input"}]));
    response.result.as_mut().unwrap()["page"]["entries"] = json!([
        {"type":"message","id":"u","message":{"role":"user","content":"question"}},
        {"type":"message","id":"a","message":{"role":"assistant","stopReason":"toolUse","content":calls}},
        {"type":"message","id":"r","message":{"role":"toolResult","toolCallId":"search","toolName":"grep",
            "isError":true,"_pionToolSummary":"无输出","content":[]}}
    ]);
    assert!(h.receive_preserving(response, None));
    let group = &h.tool_activity_groups()[0];
    assert_eq!(group.assistant_key, key);
    assert_eq!(group.assistant_id, EntryId::Sdk("a".into()));
    assert_eq!(group.calls[1].summary.as_deref(), Some("无输出"));
    assert_eq!(group.calls[1].result_entry_id.as_deref(), Some("r"));

    let req = h.begin(HistoryAction::Latest, 2).unwrap();
    let mut response = page(&req, 0, 2, 2, json!([]));
    response.result.as_mut().unwrap()["page"]["entries"] = json!([
        {"type":"message","id":"u","message":{"role":"user","content":"question"}},
        {"type":"message","id":"a","message":{"role":"assistant","content":[],"stopReason":"stop"}}
    ]);
    assert!(h.receive_preserving(response, None));
    assert!(h.tool_activity_groups().is_empty());
}

#[test]
fn live_tools_leave_an_older_window_untouched() {
    let mut h = HistoryLive::new_legacy(HistoryTarget {
        cwd: "/w".into(), session_path: "/sdk/a.jsonl".into(), session_id: "a".into(),
    }, 1, 1).unwrap();
    let req = h.begin(HistoryAction::Latest, 1).unwrap();
    assert!(h.receive_preserving(page(&req, 1, 81, 81, json!([])), None));
    let req = h.begin(HistoryAction::Older, 2).unwrap();
    let mut response = page(&req, 0, 1, 81, json!([]));
    response.result.as_mut().unwrap()["page"]["entries"][0] = json!({"type":"message","id":"e0",
        "message":{"role":"assistant","stopReason":"toolUse","content":[{"type":"toolCall","id":"old","name":"read"}]}});
    assert!(h.receive_preserving(response, None));
    let older = h.tool_activity_groups().to_vec();
    assert_eq!(older.len(), 1);
    assert_eq!(older[0].user_key, None);
    h.domain_state(1, 1, &json!({"sessionId":"a","sessionFile":"/sdk/a.jsonl","liveState":{
        "revision":0,"backendId":"live","cwd":"/w","sessionPath":"/sdk/a.jsonl","events":[]}})).unwrap();
    h.domain_event(1, 1, &event(1, json!({"type":"message_end","message":{
        "role":"assistant","_pionLiveMessageId":"live-a","_pionNativeEntryId":"e0",
        "content":[{"type":"toolCall","id":"new","name":"grep"}]}}))).unwrap();
    assert_eq!(h.tool_activity_groups(), older.as_slice());
}

#[test]
fn settled_file_card_uses_last_visible_row_before_hidden_turn_tail() {
    let mut h = HistoryLive::new_legacy(HistoryTarget {
        cwd: "/w".into(), session_path: "/sdk/a.jsonl".into(), session_id: "a".into(),
    }, 1, 1).unwrap();
    let req = h.begin(HistoryAction::Latest, 1).unwrap();
    let mut response = page(&req, 0, 6, 6, json!([]));
    response.result.as_mut().unwrap()["page"]["entries"] = json!([
        {"type":"message","id":"u","message":{"role":"user","content":"edit a.txt"}},
        {"type":"message","id":"parent","message":{"role":"assistant","stopReason":"toolUse",
            "content":[{"type":"toolCall","id":"edit-call","name":"edit"}]}},
        {"type":"message","id":"result","message":{"role":"toolResult","toolCallId":"edit-call",
            "isError":false,"content":[],"_pionFileChange":{"version":1,"userEntryId":"u","path":"a.txt",
                "kind":"edit","additions":1,"deletions":0,"diff":"+1 value","omittedLines":0}}},
        {"type":"message","id":"answer","message":{"role":"assistant","content":"Edited.","stopReason":"stop"}},
        {"type":"message","id":"tail","message":{"role":"assistant","stopReason":"toolUse",
            "content":[{"type":"toolCall","id":"read-call","name":"read"}]}},
        {"type":"message","id":"leaf","message":{"role":"toolResult","toolCallId":"read-call",
            "isError":false,"content":[]}}
    ]);
    assert!(h.receive_preserving(response, None));
    assert_eq!(h.entries().last().unwrap().id, EntryId::Sdk("tail".into()));
    assert!(h.turn_file_changes(false).is_empty());
    let cards = h.turn_file_changes(true);
    assert_eq!(cards.len(), 1);
    assert_eq!(Some(cards[0].tail_key), h.render_key(&EntryId::Sdk("answer".into())));
}

#[test]
fn latest_omits_confirmed_old_and_abandoned_rows_but_keeps_unpersisted_order() {
    let sdk = |s: &str| EntryId::Sdk(s.into());
    let entry = |id| Entry {
        id,
        role: Role::Assistant,
        text: "body".into(),
        final_body: true,
        truncated: false,
    };
    let disk = vec![entry(sdk("anchor"))];
    let row = |key, name: &str, bound: Option<&str>| LiveRow {
        key,
        entry: entry(EntryId::Live(name.into())),
        input: None,
        sdk: bound.map(str::to_owned),
    };
    let live = [
        row(1, "old", Some("old")),
        row(2, "p", None),
        row(3, "anchor", Some("anchor")),
        row(4, "fork", Some("fork")),
        row(5, "tail", None),
    ];
    let positions = BTreeMap::from([("old".into(), Some(10)), ("fork".into(), None)]);
    let ids: Vec<_> = merge(
        &disk,
        &BTreeMap::from([("anchor", 0)]),
        &live,
        &positions,
        20..30,
        false,
    )
    .into_iter()
    .map(|(entry, _)| entry.id)
    .collect();
    assert_eq!(
        ids,
        [
            EntryId::Live("p".into()),
            sdk("anchor"),
            EntryId::Live("tail".into())
        ]
    );
}
