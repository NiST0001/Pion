use super::*;
use serde_json::json;
#[test]
fn consumers_final_live_receipts_follow_actual_arrays_and_text() {
    let info = json!({"sessionFile":"/sdk/a.jsonl", "liveState":{"backendId":"actual-backend", "revision":0,
        "cwd":"/work", "sessionPath":"/sdk/a.jsonl", "events":vec![json!({"type":"notice"}); 2100]}});
    let mut tools = LiveToolReceipts::from_state(1, 2, "/work", "/sdk/a.jsonl", &info).unwrap();
    let parts: Vec<_> = (0..2100).map(|i| json!({"type":"toolCall","id":format!("call-{i}"),"name":"read"})).collect();
    let receipt = json!({"type":"entry_appended",
        "entry":{"type":"custom","customType":"pion-message-identity","data":{"entryId":"assistant-sdk"}},
        "_pionSdkToolEntry":{"id":"assistant-sdk","message":{"role":"assistant","content":parts}}});
    tools.accept_event(1, 2, &event(1, receipt)).unwrap();
    assert_eq!(tools.receipts().unwrap().len(), 2100);
    let message = json!({"content":vec![json!({"type":"text","text":"x".repeat(128)}); 3000]});
    assert_eq!(body(&message).unwrap().0.len(), 384000);
}
#[test]
fn tools_wait_for_sdk_append_receipts_and_reject_stale_or_foreign_sources() {
    let info = json!({"sessionFile":"/sdk/a.jsonl", "liveState":{"backendId":"actual-backend", "revision":0,
        "cwd":"/work", "sessionPath":"/sdk/a.jsonl", "events":[]}});
    let mut tools = LiveToolReceipts::from_state(1, 2, "/work", "/sdk/a.jsonl", &info).unwrap();
    tools.accept_event(1, 2, &event(1, json!({"type":"message_end", "message":{"role":"assistant",
        "_pionLiveEntryId":"legacy-display-id", "content":[{"type":"toolCall","id":"call","name":"write"}]}}))).unwrap();
    assert!(tools.receipts().unwrap().is_empty());
    let receipt = |id: &str, message: Value| json!({"type":"entry_appended",
        "entry":{"type":"custom","customType":"pion-message-identity","data":{"entryId":id,"inputId":"input"}},
        "_pionSdkToolEntry":{"id":id,"message":message}});
    tools.accept_event(1, 2, &event(2, receipt("assistant-sdk", json!({"role":"assistant",
        "content":[{"type":"toolCall","id":"call","name":"write"}]})))).unwrap();
    assert_eq!(tools.receipts().unwrap()[0].entry_id, "assistant-sdk");
    assert_eq!(tools.receipts().unwrap()[0].result_entry_id, None);
    let result = event(3, receipt("result-sdk", json!({"role":"toolResult","toolCallId":"call","isError":true,
        "content":[{"type":"text","text":"original error"}]})));
    assert_eq!(tools.accept_event(1, 1, &result), Err(LiveError::InvalidSource));
    let mut foreign = result.clone(); foreign["_pionLive"]["backendId"] = json!("other");
    assert_eq!(tools.accept_event(1, 2, &foreign), Err(LiveError::InvalidSource));
    tools.accept_event(1, 2, &result).unwrap();
    let calls = tools.receipts().unwrap();
    assert_eq!(calls[0].result_entry_id.as_deref(), Some("result-sdk"));
    assert_eq!(calls[0].result, None); // generic activity uses host summary metadata only
    assert_eq!(calls[0].is_error, Some(true));
    assert_eq!(tools.accept_event(1, 2, &result), Err(LiveError::Stale));
    let (mut display, mut chat) = setup();
    accept(&mut display, &mut chat, 1, json!({"type":"message_end","message":{"role":"assistant",
        "_pionLiveMessageId":"row", "_pionEntryInputId":"input", "content":[]}})).unwrap();
    accept(&mut display, &mut chat, 2, receipt("assistant-sdk", json!({"role":"assistant",
        "content":[{"type":"toolCall","id":"call","name":"write"}]}))).unwrap();
    assert_eq!(chat.entries()[0].id, EntryId::Sdk("assistant-sdk".into()));
    let execution = |kind| json!({"type":kind,"toolName":"write","toolCallId":"call"});
    let mut start = execution("tool_execution_start");
    start["_pionToolInput"] = json!({"version":1,"path":"notes.md","parameters":"写入字节 63"});
    display.observe_execution(&start, false);
    let running = display.display_tool_call(&display.tool_calls().0[0].1).unwrap();
    assert_eq!(running.path.as_deref(), Some("notes.md"));
    assert_eq!(running.status, ToolStatus::Running);
    display.observe_execution(&execution("tool_execution_update"), false);
    display.observe_execution(&execution("tool_execution_update"), true);
    assert_eq!(display.execution["call"].as_ref().unwrap().updates, 1);
    accept(&mut display, &mut chat, 3, json!({"type":"tool_execution_end","toolCallId":"call","toolName":"write",
        "result":{"content":[]},"isError":true,"_pionToolOutput":{"version":1,"text":"write failed","omitted":false}})).unwrap();
    accept(&mut display, &mut chat, 4, json!({"type":"message_end","message":{"role":"toolResult",
        "toolCallId":"call","content":[{"type":"text","text":"original error"}]}})).unwrap();
    accept(&mut display, &mut chat, 5, receipt("result-sdk", json!({"role":"toolResult",
        "toolCallId":"call","isError":true,"content":[]}))).unwrap();
    let done = display.display_tool_call(&display.tool_calls().0[0].1).unwrap();
    assert_eq!(done.path.as_deref(), Some("notes.md"));
    assert_eq!(done.parameters.as_deref(), Some("写入字节 63"));
    assert_eq!(done.summary.as_deref(), Some("write failed"));
    assert_eq!(done.result_entry_id.as_deref(), Some("result-sdk"));
    let mut persisted = display.tool_calls().0.remove(0).1;
    persisted.result = Some("输出已省略（1 段文本）".into());
    persisted.result_truncated = true;
    assert_eq!(display.display_tool_call(&persisted).unwrap().summary, done.summary);
    persisted.result = Some("无输出".into());
    persisted.result_truncated = false;
    assert_eq!(display.display_tool_call(&persisted).unwrap().summary.as_deref(), Some("无输出"));
    assert_eq!(chat.entries().len(), 1);
}
fn setup() -> (LiveProjection, ChatState) {
    let scope = ChatScope { connection: 1, selection: 2, backend: 3, branch: 4,
        cwd: "/work".into(), session_path: "/sdk/a.jsonl".into() };
    (LiveProjection::new(scope.clone(), "actual-backend".into()).unwrap(), ChatState::new(scope).unwrap())
}
fn event(version: u64, mut event: Value) -> Value {
    event["_pionLive"] = json!({"backendId":"actual-backend","revision":version,"cwd":"/work","sessionPath":"/sdk/a.jsonl"}); event
}
fn accept(projection: &mut LiveProjection, chat: &mut ChatState, version: u64, value: Value) -> Result<LiveOutcome> {
    projection.accept_event(&chat.scope().clone(), chat, &event(version, value))
}
#[test]
fn snapshot_shares_rows_and_tool_tables_until_the_changed_row_is_written() {
    let (mut p, mut chat) = setup();
    accept(&mut p, &mut chat, 1, json!({"type":"message_end","message":{"role":"assistant",
        "_pionLiveMessageId":"prior","content":[{"type":"text","text":"retained"},
            {"type":"toolCall","id":"call","name":"write"}]}})).unwrap();
    accept(&mut p, &mut chat, 2, json!({"type":"message_start","message":{"role":"assistant",
        "_pionLiveMessageId":"current","content":"partial"}})).unwrap();
    let snapshot = p.clone();
    let prior = RowKey::Message("prior".into());
    let current = RowKey::Message("current".into());
    assert!(std::ptr::eq(&*p.rows, &*snapshot.rows));
    assert_eq!(snapshot.tool_calls().0.len(), 1);
    accept(&mut p, &mut chat, 3, json!({"type":"message_update","_pionLiveMessageId":"current",
        "assistantMessageEvent":{"type":"text_delta","delta":" answer"}})).unwrap();
    assert!(std::ptr::eq(&*p.rows[&prior], &*snapshot.rows[&prior]));
    assert!(std::ptr::eq(&*p.tool_claims, &*snapshot.tool_claims));
    assert!(std::ptr::eq(&*p.tools.calls, &*snapshot.tools.calls));
    assert!(std::ptr::eq(&*p.execution, &*snapshot.execution));
    assert_eq!(snapshot.rows[&current].text, "partial");
    assert_eq!(p.rows[&current].text, "partial answer");
}
fn clip(field: &str) -> Value {
    json!({"version":1,"displayOnly":true,"truncated":true,"fields":[field]})
}
#[test]
fn display_receipts_cover_message_parts_and_deltas_without_creating_identity_or_time() {
    for part in [false, true] {
        let (mut p, mut chat) = setup();
        accept(&mut p, &mut chat, 1, json!({"type":"message_start","message":{"role":"assistant","_pionLiveMessageId":"a","content":"complete body"}})).unwrap();
        let mut message = json!({"role":"assistant","_pionLiveMessageId":"a","content":"prefix"});
        if part {
            message["content"] = json!([{"type":"text","text":"prefix","_pionDisplayTruncation":clip("text")}]);
        } else {
            message["content"] = json!("");
            message["_pionDisplayTruncation"] = clip("content");
        }
        accept(&mut p, &mut chat, 2, json!({"type":"message_end","message":message})).unwrap();
        assert_eq!(chat.entries()[0].text, "complete body");
        assert!(chat.entries()[0].final_body);
        assert!(chat.message_time(&chat.entries()[0].id).is_none());
        assert!(p.identities().all(|id| id.sdk_entry_id.is_none()));
        // Unmarked empty final remains authoritative after a clipped final.
        accept(&mut p, &mut chat, 3, json!({"type":"message_end","message":{"role":"assistant","_pionLiveMessageId":"a","content":[]}})).unwrap();
        assert!(chat.entries()[0].text.is_empty());
    }
    let (mut p, mut chat) = setup();
    accept(&mut p, &mut chat, 1, json!({"type":"message_start","message":{"role":"assistant","_pionLiveMessageId":"a","content":[]}})).unwrap();
    accept(&mut p, &mut chat, 2, json!({"type":"message_update","_pionLiveMessageId":"a","assistantMessageEvent":{"type":"text_delta","delta":"prefix","_pionDisplayTruncation":clip("delta")}})).unwrap();
    assert_eq!(chat.entries()[0].text, "prefix");
    assert!(chat.entries()[0].truncated);
}
#[test]
fn main_loss_markers_protect_only_the_named_body_field_and_keep_empty_finals() {
    for fields in [json!(["text"]), json!(["thinking"]), json!(["error", "diff", "outputText", "subagentBatch"]), json!([])] {
        let (mut p, mut chat) = setup();
        accept(&mut p, &mut chat, 1, json!({"type":"message_start","message":{"role":"assistant",
            "_pionLiveMessageId":"a","content":[{"type":"text","text":"draft"},{"type":"thinking","thinking":"reasoning"}]}})).unwrap();
        accept(&mut p, &mut chat, 2, json!({"type":"message_end","message":{"role":"assistant",
            "_pionLiveMessageId":"a","stopReason":"stop","content":[],"_pionLiveTruncatedFields":fields}})).unwrap();
        assert_eq!(chat.entries().len(), 1);
        let entry = &chat.entries()[0];
        let clipped = fields.as_array().unwrap().iter().any(|field| field.as_str() == Some("text"));
        assert_eq!(entry.text, if clipped { "draft" } else { "" });
        assert_eq!(entry.truncated, clipped);
        assert!(entry.final_body);
        assert!(chat.thinking_summary(&entry.id).is_none());
        accept(&mut p, &mut chat, 3, json!({"type":"message_end","message":{"role":"assistant",
            "_pionLiveMessageId":"a","content":[]}})).unwrap();
        assert!(chat.entries().iter().all(|entry| entry.text.is_empty() && !entry.truncated));
    }
}
#[test]
fn main_auxiliary_error_marker_without_an_error_body_keeps_empty_final_authoritative() {
    let (mut p, mut chat) = setup();
    accept(&mut p, &mut chat, 1, json!({"type":"message_start","message":{"role":"assistant",
        "_pionLiveMessageId":"a","content":[{"type":"text","text":"draft"}]}})).unwrap();
    accept(&mut p, &mut chat, 2, json!({"type":"message_end","message":{"role":"assistant",
        "_pionLiveMessageId":"a","stopReason":"error","content":[],
        "_pionLiveTruncatedFields":["thinking","error","diff","outputText","subagentBatch"]}})).unwrap();
    assert!(chat.entries()[0].text.is_empty());
    assert!(chat.entries()[0].final_body); assert!(!chat.entries()[0].truncated);
}
#[test]
fn main_clipped_snapshot_rebuilds_text_deltas_once_without_projecting_raw_thinking() {
    let (mut p, mut chat) = setup();
    accept(&mut p, &mut chat, 1, json!({"type":"message_start","message":{"role":"assistant",
        "_pionLiveMessageId":"a","content":[{"type":"text","text":"complete draft"},{"type":"thinking","thinking":"old thinking"}]}})).unwrap();
    let info = json!({"sessionFile":"/sdk/a.jsonl","liveState":{"backendId":"actual-backend","revision":2,
        "cwd":"/work","sessionPath":"/sdk/a.jsonl","events":[
            {"type":"message_start","message":{"role":"assistant","_pionLiveMessageId":"a","content":[],"_pionLiveTruncatedFields":["text"]}},
            {"type":"message_update","assistantMessageEvent":{"type":"text_delta","delta":"prefix"}}
        ]}});
    p.accept_session_state(&chat.scope().clone(), &mut chat, &info).unwrap();
    let body = chat.entries().iter().find(|entry| entry.role == Role::Assistant).unwrap();
    assert_eq!(body.text, "complete draft"); assert!(body.truncated);
    assert!(chat.thinking_summary(&body.id).is_none());
    assert_eq!(chat.entries().len(), 1);
    accept(&mut p, &mut chat, 3, json!({"type":"message_update","_pionLiveMessageId":"a",
        "assistantMessageEvent":{"type":"text_delta","delta":" suffix"}})).unwrap();
    let body = chat.entries().iter().find(|entry| entry.role == Role::Assistant).unwrap();
    assert_eq!(body.text, "complete draft suffix"); assert!(body.truncated);
}
#[test]
fn native_thinking_clip_leaves_actual_empty_text_final_authoritative() {
    let (mut p, mut chat) = setup();
    accept(&mut p, &mut chat, 1, json!({"type":"message_start","message":{"role":"assistant",
        "_pionLiveMessageId":"a","content":[{"type":"text","text":"draft"},{"type":"thinking","thinking":"complete reasoning"}]}})).unwrap();
    accept(&mut p, &mut chat, 2, json!({"type":"message_end","message":{"role":"assistant",
        "_pionLiveMessageId":"a","content":[{"type":"thinking","thinking":"prefix","_pionDisplayTruncation":clip("thinking")}]}})).unwrap();
    let body = chat.entries().iter().find(|entry| entry.role == Role::Assistant).unwrap();
    assert!(body.text.is_empty()); assert!(!body.truncated);
    assert!(chat.thinking_summary(&body.id).is_none());
    assert_eq!(chat.entries().len(), 1);
}
#[test]
fn public_summary_tracks_the_assistant_key_and_preserves_explicit_empty_final() {
    let (mut p, mut chat) = setup();
    accept(&mut p, &mut chat, 1, json!({"type":"message_start","message":{"role":"assistant",
        "_pionLiveMessageId":"a","content":[],"_pionThinkingSummary":{"source":"openai-responses","text":"visible draft","partial":false}}})).unwrap();
    let id = chat.entries()[0].id.clone();
    let key = chat.render_key(&id);
    assert!(chat.thinking_summary(&id).is_none());
    accept(&mut p, &mut chat, 2, json!({"type":"message_update","_pionLiveMessageId":"a",
        "message":{"role":"assistant","_pionThinkingSummary":{"source":"openai-responses","text":"draft update","partial":false}},
        "assistantMessageEvent":{"type":"thinking_delta","delta":"private"}})).unwrap();
    assert!(chat.thinking_summary(&id).is_none());
    accept(&mut p, &mut chat, 3, json!({"type":"message_end","message":{"role":"assistant",
        "_pionLiveMessageId":"a","content":[],"_pionThinkingSummary":{"source":"openai-responses","text":"visible","partial":true}}})).unwrap();
    let partial = chat.thinking_summary(&id).unwrap();
    assert_eq!(partial.text, "visible");
    assert!(partial.partial);
    accept(&mut p, &mut chat, 4, json!({"type":"message_end","message":{"role":"assistant",
        "_pionLiveMessageId":"a","_pionLiveEntryId":"verified","content":[],
        "_pionThinkingSummary":{"source":"openai-responses","text":"","partial":false}}})).unwrap();
    let sdk = EntryId::Sdk("verified".into());
    assert_eq!(chat.render_key(&sdk), key);
    assert!(chat.thinking_summary(&id).is_none());
    let final_summary = chat.thinking_summary(&sdk).unwrap();
    assert!(final_summary.text.is_empty());
    assert!(!final_summary.partial);
}
#[test]
fn malformed_display_receipts_fail_atomically() {
    for marker in [json!(true), json!({"version":1,"displayOnly":false,"truncated":true,"fields":["content"]}),
        json!({"version":1,"displayOnly":true,"truncated":true,"fields":["_pionLiveEntryId"]}),
        json!({"version":1,"displayOnly":true,"truncated":true,"fields":["content","content"]})] {
        let (mut p, mut chat) = setup();
        assert_eq!(accept(&mut p, &mut chat, 1, json!({"type":"message_start","message":{"role":"user","_pionLiveMessageId":"a","content":"x","timestamp":1000,"_pionDisplayTruncation":marker}})), Err(LiveError::InvalidEvent));
        assert!(chat.entries().is_empty()); assert_eq!(p.revision(), 0);
    }
}
#[test]
fn clipped_snapshot_replay_keeps_longer_body_and_source_revision_barriers() {
    let (mut p, mut chat) = setup();
    accept(&mut p, &mut chat, 1, json!({"type":"message_start","message":{"role":"assistant","_pionLiveMessageId":"a","content":"complete body"}})).unwrap();
    let info = json!({"sessionFile":"/sdk/a.jsonl","liveState":{"backendId":"actual-backend","revision":2,"cwd":"/work","sessionPath":"/sdk/a.jsonl","events":[
        {"type":"message_start","message":{"role":"assistant","_pionLiveMessageId":"a","content":[]}},
        {"type":"message_update","assistantMessageEvent":{"type":"text_delta","delta":"prefix","_pionDisplayTruncation":clip("delta")}}
    ]}});
    let scope = chat.scope().clone();
    p.accept_session_state(&scope, &mut chat, &info).unwrap();
    assert_eq!(chat.entries()[0].text, "complete body");
    accept(&mut p, &mut chat, 3, json!({"type":"message_update","_pionLiveMessageId":"a","assistantMessageEvent":{"type":"text_delta","delta":" suffix"}})).unwrap();
    assert_eq!(chat.entries()[0].text, "complete body suffix");
    assert_eq!(p.accept_session_state(&scope, &mut chat, &info), Err(LiveError::Stale));
    let mut retired_scope = scope.clone(); retired_scope.selection += 1;
    assert_eq!(p.accept_session_state(&retired_scope, &mut chat, &info), Err(LiveError::Stale));
}
#[test]
fn user_clock_and_actual_annotated_turn_append_share_the_existing_row() {
    let (mut p, mut chat) = setup();
    accept(&mut p, &mut chat, 1, json!({"type":"message_start","message":{"role":"user","_pionLiveMessageId":"user-live","timestamp":1000,"content":"hello","_pionDisplayTruncation":clip("content")}})).unwrap();
    let key = chat.render_key(&chat.entries()[0].id);
    assert_eq!(chat.message_time(&chat.entries()[0].id).unwrap().timestamp, Some(1000.));
    assert!(matches!(&chat.entries()[0].id, EntryId::Live(_)));
    let id = EntryId::Sdk("user-entry".into());
    let receipt = json!({"type":"entry_appended","entry":{"type":"custom","id":"turn-receipt","customType":"pion-turn-timing","_pionLiveMessageId":"user-live",
        "data":{"version":1,"inputId":"runtime:1","userEntryId":"user-entry","startedAt":1000,"finishedAt":3000,"durationMs":2000,"outcome":"completed"}}});
    accept(&mut p, &mut chat, 3, receipt).unwrap();
    assert_eq!(chat.render_key(&id), key);
    assert_eq!(chat.turn_time(&id).unwrap().duration_ms, Some(2000.));
    assert_eq!(chat.entries().len(), 1);
    // Missing timing in an older-shaped snapshot never erases a known ending.
    let info = json!({"sessionFile":"/sdk/a.jsonl","liveState":{"backendId":"actual-backend","cwd":"/work","sessionPath":"/sdk/a.jsonl","revision":3,
        "events":[{"type":"message_end","message":{"role":"user","_pionLiveMessageId":"user-live","_pionLiveEntryId":"user-entry","timestamp":1000,"content":"hello"}}]}});
    p.accept_session_state(&chat.scope().clone(), &mut chat, &info).unwrap();
    assert_eq!(chat.turn_time(&id).unwrap().finished_at, 3000.);
    let retracted = json!({"sessionFile":"/sdk/a.jsonl","liveState":{"backendId":"actual-backend","cwd":"/work","sessionPath":"/sdk/a.jsonl","revision":4,
        "events":[{"type":"message_start","message":{"role":"user","_pionLiveMessageId":"user-live","timestamp":1000,"_pionTurnTiming":null,"content":"old snapshot body"}}]}});
    p.accept_session_state(&chat.scope().clone(), &mut chat, &retracted).unwrap();
    assert!(chat.turn_time(&id).is_none());
    assert_eq!(chat.entries()[0].text, "hello");
    assert_eq!(chat.render_key(&id), key);
}
#[test]
fn actual_receipt_keeps_key_and_empty_final_clears_text_and_thinking() {
    let (mut p, mut chat) = setup();
    accept(&mut p, &mut chat, 1, json!({"type":"message_start","message":{"role":"assistant","_pionLiveMessageId":"actual-live","content":[]}})).unwrap();
    let live = chat.entries()[0].id.clone(); let key = chat.render_key(&live);
    accept(&mut p, &mut chat, 2, json!({"type":"message_update","_pionLiveMessageId":"actual-live","assistantMessageEvent":{"type":"text_delta","delta":"draft"}})).unwrap();
    accept(&mut p, &mut chat, 3, json!({"type":"entry_appended","entry":{"type":"message","id":"actual-entry","message":{"role":"assistant","_pionLiveMessageId":"actual-live"}}})).unwrap();
    assert_eq!(chat.render_key(&EntryId::Sdk("actual-entry".into())), key);
    accept(&mut p, &mut chat, 4, json!({"type":"message_end","message":{"role":"assistant","_pionLiveMessageId":"actual-live","content":[]}})).unwrap();
    assert!(chat.entries()[0].text.is_empty()); assert!(chat.entries()[0].final_body);
}
#[test]
fn stale_backend_selection_and_disconnect_never_publish() {
    let (mut p, mut chat) = setup();
    let mut value = event(1, json!({"type":"agent_start"}));
    value["_pionLive"]["backendId"] = json!("old");
    assert_eq!(p.accept_event(&chat.scope().clone(), &mut chat, &value), Err(LiveError::InvalidSource));
    let mut old = chat.scope().clone(); old.selection += 1;
    assert_eq!(p.accept_event(&old, &mut chat, &event(1, json!({"type":"agent_start"}))), Err(LiveError::Stale));
    p.retire(); assert_eq!(accept(&mut p, &mut chat, 1, json!({"type":"agent_start"})), Err(LiveError::Retired));
}
#[test]
fn snapshot_identity_deltas_hydrate_once_and_old_state_cannot_rewind() {
    let (mut p, mut chat) = setup();
    let info = json!({"sessionFile":"/sdk/a.jsonl", "liveState":{
        "backendId":"actual-backend","revision":3,"cwd":"/work","sessionPath":"/sdk/a.jsonl",
        "events":[
            {"type":"message_start","message":{"role":"assistant","_pionLiveMessageId":"actual-live","content":[]}},
            {"type":"message_update","assistantMessageEvent":{"type":"text_delta","delta":"snapshot"}},
            {"type":"entry_appended","entry":{"type":"message","id":"actual-entry","message":{"role":"assistant","_pionLiveMessageId":"actual-live"}}}
        ]}});
    let scope = chat.scope().clone();
    p.accept_session_state(&scope, &mut chat, &info).unwrap();
    assert_eq!(chat.entries()[0].text, "snapshot");
    assert_eq!(chat.entries()[0].id, EntryId::Sdk("actual-entry".into()));
    assert_eq!(p.accept_session_state(&scope, &mut chat, &info).unwrap().projected, 0);
    p.retire();
    let mut scope = scope;
    scope.selection += 2;
    chat.rebind(scope.clone()).unwrap();
    assert_eq!(p.rebind_session_state(&scope, &mut chat, &info).unwrap(), LiveOutcome::default());
    assert_eq!(p.scope(), &scope);
    accept(&mut p, &mut chat, 4, json!({"type":"message_update","_pionLiveMessageId":"actual-live","assistantMessageEvent":{"type":"text_delta","delta":" suffix"}})).unwrap();
    assert_eq!(p.accept_session_state(&scope, &mut chat, &info), Err(LiveError::Stale));
    assert_eq!(chat.entries()[0].text, "snapshot suffix");
}
#[test]
fn metadata_only_state_can_be_followed_by_same_revision_replay_once() {
    let (mut p, mut chat) = setup();
    let scope = chat.scope().clone();
    let start = json!({"type":"message_start","message":{"role":"assistant","_pionLiveMessageId":"a","content":[]}});
    let delta = json!({"type":"message_update","_pionLiveMessageId":"a","assistantMessageEvent":{"type":"text_delta","delta":"draft"}});
    accept(&mut p, &mut chat, 1, start.clone()).unwrap();
    accept(&mut p, &mut chat, 2, delta.clone()).unwrap();
    let key = chat.render_key(&chat.entries()[0].id).unwrap();
    let metadata = json!({"sessionFile":"/sdk/a.jsonl", "liveState":{
        "backendId":"actual-backend","revision":3,"cwd":"/work","sessionPath":"/sdk/a.jsonl",
        "events":[],"truncated":true,"_pionReplayOmitted":true}});
    assert_eq!(p.accept_session_state(&scope, &mut chat, &metadata).unwrap(),
        LiveOutcome { truncated: true, ..Default::default() });
    assert_eq!(p.revision(), 3);
    assert_eq!(chat.entries().len(), 1);
    assert_eq!(chat.entries()[0].text, "draft");
    assert_eq!(accept(&mut p, &mut chat, 2, delta.clone()), Err(LiveError::Stale));

    let mut full = metadata.clone();
    full["liveState"].as_object_mut().unwrap().remove("_pionReplayOmitted");
    full["liveState"]["truncated"] = json!(false);
    full["liveState"]["events"] = json!([start, delta,
        {"type":"entry_appended","entry":{"type":"message","id":"sdk-a","message":{"role":"assistant","_pionLiveMessageId":"a"}}}
    ]);
    p.retire();
    let mut scope = scope;
    scope.selection += 2;
    chat.rebind(scope.clone()).unwrap();
    assert!(p.rebind_session_state(&scope, &mut chat, &full).unwrap().projected > 0);
    p.accept_session_state(&scope, &mut chat, &metadata).unwrap();
    assert_eq!(p.accept_session_state(&scope, &mut chat, &full).unwrap(), LiveOutcome::default());
    assert_eq!(chat.entries().len(), 1);
    assert_eq!(chat.entries()[0].text, "draft");
    assert_eq!(chat.entries()[0].id, EntryId::Sdk("sdk-a".into()));
    assert_eq!(chat.render_key(&chat.entries()[0].id), Some(key));
}
#[test]
fn reselected_same_backend_retains_actual_message_association_and_key() {
    let (mut p, mut chat) = setup();
    accept(&mut p,&mut chat,1,json!({"type":"message_start","message":{
        "role":"assistant","_pionLiveMessageId":"actual-live","content":"draft"}})).unwrap();
    let id = chat.entries()[0].id.clone(); let key = chat.render_key(&id);
    p.retire(); let mut next = chat.scope().clone(); next.selection += 2;
    chat.rebind(next.clone()).unwrap();
    let info = json!({"sessionFile":"/sdk/a.jsonl","liveState":{
        "backendId":"actual-backend","cwd":"/work","sessionPath":"/sdk/a.jsonl","revision":2,
        "events":[{"type":"message_start","message":{"role":"assistant","_pionLiveMessageId":"actual-live","content":"resumed"}}]}});
    p.rebind_session_state(&next,&mut chat,&info).unwrap();
    assert_eq!(chat.entries().len(),1); assert_eq!(chat.entries()[0].text,"resumed");
    assert_eq!(chat.render_key(&id),key);
    p.retire(); assert_eq!(p.rebind_session_state(&next,&mut chat,&info),Err(LiveError::Stale));
}
#[test]
fn clipped_final_preserves_body_and_unknown_live_delta_never_selects_last_row() {
    let (mut p, mut chat) = setup();
    accept(&mut p, &mut chat, 1, json!({"type":"message_start","message":{"role":"assistant","_pionLiveMessageId":"actual-live","content":[]}})).unwrap();
    accept(&mut p, &mut chat, 2, json!({"type":"message_update","_pionLiveMessageId":"actual-live","assistantMessageEvent":{"type":"text_delta","delta":"complete draft"}})).unwrap();
    let out = accept(&mut p, &mut chat, 3, json!({"type":"message_update","assistantMessageEvent":{"type":"text_delta","delta":"unowned"}})).unwrap();
    assert_eq!(out.unsupported, 1);
    accept(&mut p, &mut chat, 4, json!({"type":"message_end","message":{"role":"assistant","_pionLiveMessageId":"actual-live","content":[],"_pionLiveTruncatedFields":["text"]}})).unwrap();
    assert_eq!(chat.entries()[0].text, "complete draft");
    assert!(chat.entries()[0].final_body);
    assert!(p.identities().all(|id| id.sdk_entry_id.is_none()));
}
#[test]
fn equal_text_is_distinct_private_and_images_stay_opaque() {
    let (mut p, mut chat) = setup();
    for (version, id) in [(1, "one"), (2, "two")] {
        accept(&mut p, &mut chat, version, json!({"type":"message_start","message":{"role":"user","_pionLiveMessageId":id,"content":[{"type":"text","text":"same"},{"type":"image","data":"secret"}]}})).unwrap();
    }
    let out = accept(&mut p, &mut chat, 3, json!({"type":"message_end","widgetKey":"private","message":{"content":"secret"}})).unwrap();
    assert_eq!(out.consumed_private, 1); assert_eq!(chat.entries().len(), 2);
    assert!(chat.entries().iter().all(|e| e.text == "same" && matches!(e.id, EntryId::Live(_))));
}
