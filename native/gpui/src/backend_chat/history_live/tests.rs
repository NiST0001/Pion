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

fn transfer_page(request: &HistoryRequest, start: u64, end: u64, total: u64, evidence: Value) -> Response {
    let mut response = page(request, start, end, total, evidence);
    response.result.as_mut().unwrap()["transfer"] = json!({
        "snapshotId":"history-11111111-1111-4111-8111-111111111111","baseRevision":request.params["transfer"]["baseRevision"],
        "prefix":0,"offset":start,"next":end,"total":total,"done":end == total});
    response
}

fn zero_page(request: &HistoryRequest, revision: &str, total: u64, evidence: Value) -> Response {
    let mut response = transfer_page(request, total, total, total, evidence);
    let value = response.result.as_mut().unwrap();
    value["transfer"]["prefix"] = json!(total);
    value["sourceRevision"] = json!(revision);
    response
}

fn state(revision: u64, events: Value) -> Value {
    json!({"sessionId":"a","sessionFile":"/sdk/a.jsonl","liveState":{
        "revision":revision,"backendId":"live","cwd":"/w","sessionPath":"/sdk/a.jsonl","events":events}})
}

#[test]
fn actual_user_append_joins_history_before_during_and_after_streaming() {
    for history_first in [false, true] {
        let mut h = HistoryLive::new(HistoryTarget {
            cwd: "/w".into(), session_path: "/sdk/a.jsonl".into(), session_id: "a".into(),
        }, 1, 1).unwrap();
        h.domain_state(1, 1, &state(0, json!([]))).unwrap();
        let user = |n| json!({"role":"user","content":"same","timestamp":1000,
            "_pionLiveMessageId":format!("input-{n}"),"_pionNativeEntryId":format!("e{n}")});
        let row = |n| json!({"type":"message","id":format!("e{n}"),
            "message":{"role":"user","content":"same","timestamp":1000}});
        let push = |h: &mut HistoryLive, revision, payload| h.domain_event(1, 1, &event(revision, payload)).unwrap();
        let read = |h: &mut HistoryLive, ticket, revision, entries: Vec<Value>| {
            let req = h.begin(HistoryAction::Latest, ticket).unwrap();
            let mut response = transfer_page(&req, 0, entries.len() as u64, entries.len() as u64, json!([]));
            let value = response.result.as_mut().unwrap();
            value["sourceRevision"] = json!(revision);
            value["page"]["entries"] = json!(entries);
            assert!(h.receive_preserving(response, None));
        };
        let users = |h: &HistoryLive| h.entries().iter().filter(|e| e.role == Role::User)
            .map(|e| (e.id.clone(), h.render_key(&e.id).unwrap())).collect::<Vec<_>>();
        let first = EntryId::Sdk("e0".into());
        push(&mut h, 1, json!({"type":"agent_start"}));
        assert!(users(&h).is_empty()); // No row from send acceptance or agent_start.
        if history_first { read(&mut h, 1, "first", vec![row(0)]); }
        let first_key = h.render_key(&first);
        let append = json!({"type":"message_end","message":user(0)});
        push(&mut h, 2, append.clone());
        let key = h.render_key(&first).unwrap();
        assert_eq!(first_key.unwrap_or(key), key);
        assert_eq!(users(&h), [(first.clone(), key)]);
        assert_eq!(h.domain_event(1, 1, &event(2, append.clone())), Err(LiveError::Stale));
        push(&mut h, 3, append);
        push(&mut h, 4, json!({"type":"message_start","message":{"role":"assistant",
            "content":[],"_pionLiveMessageId":"assistant","_pionNativeEntryId":"e2"}}));
        push(&mut h, 5, json!({"type":"message_update","_pionLiveMessageId":"assistant",
            "assistantMessageEvent":{"type":"text_delta","delta":"live answer"}}));
        if !history_first { read(&mut h, 1, "first", vec![row(0)]); }
        assert_eq!(users(&h), [(first.clone(), key)]);
        assert_eq!(h.entries().last().unwrap().text, "live answer");
        // The same text and SDK clock are a second real user input, even as a steer.
        push(&mut h, 6, json!({"type":"message_end","message":user(1)}));
        let second = EntryId::Sdk("e1".into());
        let second_key = h.render_key(&second).unwrap();
        let expected = [(first, key), (second, second_key)];
        assert_ne!(key, second_key);
        assert_eq!(users(&h), expected);
        push(&mut h, 7, json!({"type":"message_end","message":{"role":"assistant","content":"final live",
            "stopReason":"stop","_pionLiveMessageId":"assistant","_pionNativeEntryId":"e2"}}));
        push(&mut h, 8, json!({"type":"agent_settled"}));
        read(&mut h, 2, "settled", vec![row(0), row(1), json!({"type":"message","id":"e2",
            "message":{"role":"assistant","content":"older body","stopReason":"stop"}})]);
        assert_eq!(users(&h), expected);
        assert_eq!(h.entries().last().unwrap().text, "final live");
        h.domain_state(1, 1, &state(8, json!([{"type":"message_start","message":user(0)},
            {"type":"message_start","message":user(1)}]))).unwrap();
        assert_eq!(users(&h), expected);
        assert_eq!(h.entries().last().unwrap().text, "final live");
    }
}

#[test]
fn zero_suffix_reuses_published_text_with_known_sdk_and_inflight_hydration() {
    let mut h = HistoryLive::new(HistoryTarget {
        cwd: "/w".into(), session_path: "/sdk/a.jsonl".into(), session_id: "a".into(),
    }, 1, 1).unwrap();
    h.domain_state(1, 1, &state(0, json!([]))).unwrap();
    let message = |kind, body| json!({"type":kind,"message":{"role":"assistant","content":body,
        "_pionLiveMessageId":"reply","_pionNativeEntryId":"e0"}});
    h.domain_event(1, 1, &event(1, message("message_start", "partial"))).unwrap();
    let req = h.begin(HistoryAction::Latest, 1).unwrap();
    assert!(h.receive_preserving(transfer_page(&req, 0, 1, 1, json!([])), None));
    assert_eq!(h.positions.get("e0"), Some(&Some(0)));
    let known = json!([{"entryId":"e0","position":0}]);
    let key = h.render_key(&h.entries()[0].id);
    for (ticket, source) in [(2, "source"), (3, "new-source")] {
        let req = h.begin(HistoryAction::Latest, ticket).unwrap();
        if ticket == 3 {
            // First hydration of the very same producer revision can supply a final.
            h.domain_state(1, 1, &state(1, json!([message("message_end", "final live body")]))).unwrap();
            assert_eq!(h.entries()[0].text, "final live body");
        }
        let text = h.entries()[0].text.as_ptr();
        let display = h.display_revision();
        assert!(h.receive_preserving(zero_page(&req, source, 1, known.clone()), None));
        assert_eq!(h.source_revision(), Some(source));
        assert_eq!(h.render_key(&h.entries()[0].id), key);
        assert_eq!(h.entries()[0].text.as_ptr(), text);
        assert_eq!(h.display_revision(), display);
        assert_eq!(h.index_ticket(), Some(ticket));
        assert_eq!(h.completed_read_ticket(), Some(ticket));
    }
    assert_eq!(h.entries()[0].text, "final live body");
}

#[test]
fn zero_suffix_applies_new_binding_off_branch_and_expired_position() {
    let mut h = HistoryLive::new(HistoryTarget {
        cwd: "/w".into(), session_path: "/sdk/a.jsonl".into(), session_id: "a".into(),
    }, 1, 1).unwrap();
    h.domain_state(1, 1, &state(1, json!([
        {"type":"message_end","message":{"role":"assistant","content":"live final","_pionLiveMessageId":"m","_pionEntryInputId":"join"}},
        {"type":"message_start","message":{"role":"assistant","content":"other","_pionLiveMessageId":"f","_pionNativeEntryId":"fork"}}
    ]))).unwrap();
    let key = h.render_key(&h.entries()[0].id);
    let req = h.begin(HistoryAction::Latest, 1).unwrap();
    assert!(h.receive_preserving(transfer_page(&req, 0, 1, 1, json!([])), None));
    assert_eq!(h.entries().len(), 3);
    let req = h.begin(HistoryAction::Latest, 2).unwrap();
    assert!(h.receive_preserving(zero_page(&req, "source", 1, json!([{"entryId":"e0","position":0,"inputId":"join"}])), None));
    assert_eq!(h.entries().len(), 2);
    assert_eq!(h.render_key(&EntryId::Sdk("e0".into())), key);
    assert_eq!(h.entries()[0].text, "live final");
    let req = h.begin(HistoryAction::Latest, 3).unwrap();
    assert!(h.receive_preserving(zero_page(&req, "source", 1, json!([{"entryId":"fork","position":null}])), None));
    assert_eq!(h.entries().len(), 1);
    let req = h.begin(HistoryAction::Latest, 4).unwrap();
    assert!(h.receive_preserving(zero_page(&req, "new-source", 1, json!([{"entryId":"e0","position":0}])), None));
    assert_eq!(h.entries()[1].id, EntryId::Sdk("fork".into()));
}

#[test]
fn complete_transfer_keeps_live_output_arriving_between_chunks() {
    let mut h = HistoryLive::new(HistoryTarget {
        cwd: "/w".into(), session_path: "/sdk/a.jsonl".into(), session_id: "a".into(),
    }, 1, 1).unwrap();
    h.domain_state(1, 1, &json!({"sessionId":"a","sessionFile":"/sdk/a.jsonl","liveState":{
        "revision":0,"backendId":"live","cwd":"/w","sessionPath":"/sdk/a.jsonl","events":[]}})).unwrap();
    let req = h.begin(HistoryAction::Latest, 1).unwrap();
    assert!(!h.receive_preserving(transfer_page(&req, 0, 1, 2, json!([])), None));
    assert!(h.has_continuation());
    let req = h.load_continuation(2).unwrap();
    // This SDK identity arrives after its disk chunk and after the next probe.
    h.domain_event(1, 1, &event(1, json!({"type":"message_start","message":{
        "role":"assistant","content":"draft","_pionLiveMessageId":"known","_pionNativeEntryId":"e0"}}))).unwrap();
    let sdk = EntryId::Sdk("e0".into());
    let sdk_key = h.render_key(&sdk);
    assert!(!h.positions.contains_key("e0") && h.disk.physical_position("e0").is_none());
    h.domain_event(1, 1, &event(2, json!({"type":"message_end","message":{
        "role":"assistant","content":"arrived live","stopReason":"stop","_pionLiveMessageId":"m"}}))).unwrap();
    let live_id = h.entries().last().unwrap().id.clone();
    let live_key = h.render_key(&live_id);
    assert!(h.receive_preserving(transfer_page(&req, 1, 2, 2, json!([])), None));
    assert_eq!(h.entries().len(), 3);
    assert_eq!(h.positions.get("e0"), Some(&Some(0)));
    assert_eq!(h.render_key(&sdk), sdk_key);
    assert_eq!(h.render_key(&live_id), live_key);
    assert_eq!(h.entries().last().unwrap().text, "arrived live");
    assert!(!h.needs_index());
}

#[test]
fn complete_evidence_keeps_each_pages_probes_and_checks_current_claims() {
    let mut h = HistoryLive::new(HistoryTarget {
        cwd: "/w".into(), session_path: "/sdk/a.jsonl".into(), session_id: "a".into(),
    }, 1, 1).unwrap();
    h.domain_state(1, 1, &json!({"sessionId":"a","sessionFile":"/sdk/a.jsonl","liveState":{
        "revision":0,"backendId":"live","cwd":"/w","sessionPath":"/sdk/a.jsonl","events":[]}})).unwrap();
    let start = |h: &mut HistoryLive, revision, token: &str, sdk: Option<&str>| {
        h.domain_event(1, 1, &event(revision, json!({"type":"message_start","message":{
            "role":"assistant","content":token,"_pionLiveMessageId":token,
            "_pionEntryInputId":token,"_pionNativeEntryId":sdk}}))).unwrap();
    };
    start(&mut h, 1, "join", None);
    let joined_key = h.render_key(&h.entries()[0].id).unwrap();
    start(&mut h, 2, "ambiguous", None);
    start(&mut h, 3, "native", None);
    let req = h.begin(HistoryAction::Latest, 1).unwrap();
    assert!(!h.receive_preserving(transfer_page(&req, 0, 2, 5, json!([
        {"entryId":"e0","position":0,"inputId":"join"},
        {"entryId":"e1","position":1,"inputId":"native"},
        {"entryId":"e2","position":2,"inputId":"ambiguous"},
        {"entryId":"e4","position":4,"inputId":"late"}
    ])), None));
    assert!(h.bindings.is_empty());
    start(&mut h, 4, "late", None);
    start(&mut h, 5, "native", Some("actual"));
    let req = h.load_continuation(2).unwrap();
    assert!(req.params["liveProbes"].as_array().unwrap().contains(&json!("input:late")));
    assert!(h.receive_preserving(transfer_page(&req, 2, 5, 5, json!([
        {"entryId":"e3","position":3,"inputId":"ambiguous"}
    ])), None));
    assert_eq!(h.bindings.values().map(String::as_str).collect::<Vec<_>>(), ["e0"]);
    assert_eq!(h.render_key(&EntryId::Sdk("e0".into())), Some(joined_key));
    assert!(h.render_key(&EntryId::Sdk("actual".into())).is_some());
}

#[test]
fn a_pending_page_keeps_disk_but_retires_evidence_on_live_producer_replacement() {
    let mut h = HistoryLive::new(HistoryTarget {
        cwd: "/w".into(), session_path: "/sdk/a.jsonl".into(), session_id: "a".into(),
    }, 1, 1).unwrap();
    let state = |backend| json!({"sessionId":"a","sessionFile":"/sdk/a.jsonl","liveState":{
        "revision":1,"backendId":backend,"cwd":"/w","sessionPath":"/sdk/a.jsonl","events":[
            {"type":"message_start","message":{"role":"assistant","content":backend,
                "_pionLiveMessageId":"local","_pionEntryInputId":"reused"}}
        ]}});
    h.domain_state(1, 1, &state("old")).unwrap();
    let req = h.begin(HistoryAction::Latest, 1).unwrap();
    h.domain_state(1, 1, &state("new")).unwrap();
    let receipt = json!([{"entryId":"e0","position":0,"inputId":"reused"}]);
    assert!(h.receive_preserving(transfer_page(&req, 0, 1, 1, receipt), None));
    assert!(h.bindings.is_empty());
    assert_eq!(h.entries().len(), 2);
}

#[test]
fn complete_branch_refresh_keeps_live_final_and_verified_render_key() {
    let mut h = HistoryLive::new(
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
    let receipt = json!([{"entryId":"e1","position":1,"inputId":"token"}]);
    let mut response = transfer_page(&req, 0, 2, 2, receipt);
    response.result.as_mut().unwrap()["page"]["entries"][1]["message"]["_pionThinkingSummary"] =
        json!({"source":"openai-codex-responses","text":"complete disk summary","partial":false});
    assert!(h.receive_preserving(response, None));
    assert_eq!(h.entries().len(), 2); // Identical disk bodies do not establish identity.
    let joined = EntryId::Sdk("e1".into());
    assert_eq!(h.entries()[1].id, joined);
    assert_eq!(h.render_key(&joined), key);
    assert_ne!(h.render_key(&EntryId::Sdk("e0".into())), key);
    assert_eq!(h.thinking_summary(&joined).unwrap().text, "complete disk summary");
    assert!(!h.thinking_summary(&joined).unwrap().partial);
    assert!(h.thinking_summary(&local).is_none());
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
    assert!(h.needs_source_refresh());
    assert!(h.entries()[1].text.is_empty());
    let old = h.entries().to_vec();
    let root = h.begin(HistoryAction::Latest, 2).unwrap();
    assert_eq!(root.params["liveProbes"], json!(["sdk:e1"]));
    assert_eq!(root.params["transfer"]["baseRevision"], "source");
    let mut response = transfer_page(&root, 2, 3, 4, json!([{"entryId":"e1","position":1}]));
    let value = response.result.as_mut().unwrap();
    value["sourceRevision"] = json!("new-source");
    value["transfer"]["prefix"] = json!(2);
    value["page"]["entries"][0]["message"] = json!({"role":"user","content":"next question"});
    assert!(!h.receive_preserving(response, None));
    assert_eq!(h.entries(), old);
    assert_eq!(h.completed_read_ticket(), Some(1));
    assert!(h.index().is_none());

    let continuation = h.load_continuation(3).unwrap();
    let mut response = transfer_page(&continuation, 3, 4, 4, json!([]));
    let value = response.result.as_mut().unwrap();
    value["sourceRevision"] = json!("new-source");
    value["transfer"]["prefix"] = json!(2);
    assert!(h.receive_preserving(response, None));
    assert_eq!(h.entries().len(), 4);
    assert_eq!(&h.entries()[..2], old.as_slice()); // The newer empty final beats the disk prefix.
    assert_eq!(h.entries()[0].text, "disk");
    assert_eq!(h.render_key(&joined), key);
    assert_eq!(h.completed_read_ticket(), Some(root.ticket));
    assert_eq!(h.index_ticket(), Some(root.ticket));
    assert_eq!(h.index().unwrap().landmarks[0].entry_id, "e2");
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
    let entries = ["old", "p", "anchor", "fork", "tail"].map(|name| entry(EntryId::Live(name.into())));
    let live: Vec<_> = entries.iter().zip([Some("old"), None, Some("anchor"), Some("fork"), None])
        .enumerate().map(|(index, (entry, sdk))| LiveRow { key: index as u64 + 1, entry, sdk }).collect();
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
