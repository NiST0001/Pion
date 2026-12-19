#[test]
fn actual_tool_ids_join_results_and_keep_call_only_source_row() {
    let value = response(json!([
        {"type":"message","id":"assistant-entry","message":{"role":"assistant","stopReason":"toolUse",
            "content":[{"type":"toolCall","id":"sdk-call","name":"read"}]}},
        {"type":"message","id":"result-entry","message":{"role":"toolResult","toolCallId":"sdk-call",
            "isError":false,"content":[{"type":"text","text":"中文 result"}]}}
    ]));
    let projected = project(&value).unwrap();
    assert_eq!(projected.window.entries.len(), 1);
    assert_eq!(projected.tool_calls[0].entry_id, "assistant-entry");
    assert_eq!(projected.tool_calls[0].call_id, "sdk-call");
    assert_eq!(projected.tool_calls[0].result_entry_id.as_deref(), Some("result-entry"));
    assert_eq!(projected.tool_calls[0].result, None); // no raw output in the generic tool card
}
#[test]
fn tool_projection_skips_duplicate_claims_and_does_not_join_across_boundaries() {
    let value = response(json!([
        {"type":"message","id":"assistant","message":{"role":"assistant","stopReason":"toolUse","content":[
            {"type":"toolCall","id":"duplicate","name":"read"}, {"type":"toolCall","id":"duplicate","name":"read"},
            {"type":"toolCall","id":"cross","name":"grep"}, {"type":"toolCall","id":"conflict","name":"grep"},
            {"type":"toolCall","id":"nested","name":"read","parentToolCallId":"cross"}]}},
        {"type":"message","id":"conflicting-result","message":{"role":"toolResult","toolCallId":"conflict","toolName":"read","isError":false,"content":[]}},
        {"type":"compaction","id":"compaction"},
        {"type":"message","id":"late","message":{"role":"toolResult","toolCallId":"cross","isError":false,"content":[]}},
        {"type":"message","id":"orphan","message":{"role":"toolResult","toolCallId":"unknown","isError":false,"content":[]}}
    ]));
    let history = project(&value).unwrap();
    assert_eq!(history.tool_calls.len(), 1);
    assert_eq!(history.tool_calls[0].call_id, "cross");
    assert_eq!(history.tool_calls[0].result_entry_id, None);
    assert!(history.ambiguous_tool_calls.contains("duplicate"));
    assert!(history.ambiguous_tool_calls.contains("conflict"));
}
#[test]
fn earliest_unused_group_survives_merge_split_and_duplicate_call_ids() {
    let ids = |values: &[&str]| values.iter().map(|value| value.to_string()).collect::<Vec<_>>();
    let old = vec![ids(&["a", "shared"]), ids(&["b", "shared"]), ids(&["c"])];
    let new = vec![ids(&["shared", "c"]), ids(&["a", "b"]), ids(&["shared"]), ids(&["new"])];
    assert_eq!(super::match_tool_groups(&old, &new), vec![Some(0), Some(1), None, None]);
}
#[test]
fn visible_row_clock_keeps_history_and_live_in_one_order() {
    let mut history = super::VisibleRowReveal::pending(false, 0);
    let mut live = super::VisibleRowReveal::pending(true, 0);
    let tail = history.admit(0, 0);
    assert_eq!(tail, 20);
    assert_eq!(live.admit(0, tail), 60);
    assert_eq!(history.opacity(140), 0.5);
    assert_eq!(live.opacity(300), 0.5);
    assert!(!live.retire_finished(579));
    assert!(live.retire_finished(580));
    assert_eq!(live.opacity(0), 1.);
}
#[test]
fn visible_row_waiting_consumes_cap_without_shortening_the_fade() {
    let mut row = super::VisibleRowReveal::pending(false, 0);
    assert!(row.pending_admission());
    assert_eq!(row.opacity(1000), 0.);
    assert_eq!(row.admit(500, 800), 520);
    assert_eq!(row.opacity(640), 0.5);
    assert!(!row.retire_finished(779));
    assert!(row.retire_finished(780));
}
#[test]
fn visible_row_readmission_preserves_existing_start_and_completion() {
    let mut row = super::VisibleRowReveal::pending(false, 10);
    assert_eq!(row.admit(20, 30), 50);
    assert_eq!(row.admit(100, 400), 50);
    assert_eq!(row.opacity(170), 0.5);
    row.finish();
    assert!(!row.pending_admission());
    assert_eq!(row.tail(), None);
}

use super::*;
use serde_json::json;
fn scope() -> ChatScope {
    ChatScope { connection: 1, selection: 2, backend: 3, branch: 4, cwd: "/work".into(), session_path: "/sdk/a.jsonl".into() }
}
fn response(entries: Value) -> Value {
    let count = entries.as_array().unwrap().len();
    json!({"target":{"cwd":"/work","sessionPath":"/sdk/a.jsonl","sessionId":"actual-session","selectionRevision":7},
        "sourceRevision":"opaque:branch-a", "page":{"entries":entries,"toolResults":[],"start":0,"end":count,"total":count,
        "leafId":if count == 0 { Value::Null } else { json!("actual-leaf") },"mode":"build"}})
}
fn project(value: &Value) -> Result<ProjectedHistory> {
    project_history(&scope(), "actual-session", 7, Some("opaque:branch-a"), None, 200, value)
}
#[test]
fn logical_response_keeps_complete_content_above_the_physical_frame_size() {
    let mut value = response(json!([{ "type":"message", "id":"u", "message":{"role":"user","content":"行\n\"\\"} }]));
    value["transfer"] = json!({"snapshotId":"history-11111111-1111-4111-8111-111111111111","baseRevision":"r",
        "prefix":0,"offset":0,"next":1,"total":1,"done":true});
    value["page"]["padding"] = json!("");
    let padding = crate::agent_wire::FRAME_BYTES - serde_json::to_vec(&value).unwrap().len();
    value["page"]["padding"] = Value::String("x".repeat(padding));
    assert_eq!(serde_json::to_vec(&value).unwrap().len(), crate::agent_wire::FRAME_BYTES);
    let (receipt, bounded) = TransferPage::split(value.clone()).unwrap();
    assert_eq!(receipt, value["transfer"]);
    assert_eq!(bounded.page()["entries"], value["page"]["entries"]);
    let page = bounded.project(&ChatScope { selection: 7, ..scope() }, "actual-session", Some("opaque:branch-a"), 1).unwrap();
    assert_eq!(page.window.entries[0].text, "行\n\"\\");
    assert!(!page.notices.iter().any(|n| matches!(n.unsupported, Unsupported::Fields { location: "envelope", .. })));

    value["transfer"]["baseRevision"] = json!("rr");
    assert!(project(&value).is_ok());
    assert!(tool_receipts(&value).is_ok());
    assert!(TransferPage::split(value.clone()).is_ok());
    value.as_object_mut().unwrap().remove("transfer");
    value["page"]["entries"][0]["message"]["content"] = Value::String("x".repeat(2 * crate::agent_wire::FRAME_BYTES));
    assert_eq!(project(&value).unwrap().window.entries[0].text.len(), 2 * crate::agent_wire::FRAME_BYTES);
    value["transfer"] = receipt;
    assert!(TransferPage::split(value).is_ok());
}
#[test]
fn sdk_user_clocks_are_separate_from_entry_and_assistant_clocks() {
    let value = response(json!([
        {"type":"message","id":"user","timestamp":"entry-clock","message":{"role":"user","timestamp":1000,"content":"hello",
            "_pionTurnTiming":{"startedAt":1000,"finishedAt":3000,"durationMs":2000,"outcome":"completed"}}},
        {"type":"message","id":"assistant","message":{"role":"assistant","timestamp":999999,"stopReason":"stop","content":"done"}}
    ]));
    let projected = project(&value).unwrap();
    assert_eq!(projected.times.len(), 1);
    let time = &projected.times[&EntryId::Sdk("user".into())];
    assert_eq!(time.timestamp, Some(1000.));
    assert_eq!(time.turn.as_ref().unwrap().as_ref().unwrap().finished_at, 3000.);
    assert!(!projected.times.contains_key(&EntryId::Sdk("assistant".into())));
}
const THUMB: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGNIOSH3HwAFKAJKziYU3QAAAABJRU5ErkJggg==";

#[test]
fn tool_images_use_sdk_result_and_owner_ids_without_page_decode_quota() {
    let thumb = json!({"mimeType":"image/png","width":1,"height":1,"data":THUMB});
    let slots = json!([{ "partIndex":1, "thumbnail":thumb }, { "partIndex":3, "thumbnail":null },
        { "partIndex":8, "thumbnail":null }, { "partIndex":12, "thumbnail":null }]);
    let mut value = response(json!([
        {"type":"message","id":"assistant","message":{"role":"assistant","stopReason":"toolUse",
            "content":[{"type":"toolCall","id":"sdk-call","name":"mcp_images"}]}},
        {"type":"message","id":"result","message":{"role":"toolResult","toolCallId":"sdk-call","isError":false,"content":[],
            "_pionToolImages":{"version":1,"kind":"inline","assistantEntryId":"assistant","items":slots,"omitted":2}}}
    ]));
    let projected = project(&value).unwrap();
    let receipt = &projected.tool_images["result"];
    assert_eq!(receipt.assistant_entry_id, "assistant");
    assert_eq!(receipt.call_id, "sdk-call");
    assert_eq!(receipt.images.omitted, 2);
    assert_eq!(receipt.images.items.iter().map(|slot| slot.part_index).collect::<Vec<_>>(), [1, 3, 8, 12]);
    assert_eq!(receipt.images.items[0].thumbnail.as_ref().unwrap().rgba, [100, 200, 30, 255]);
    assert!(receipt.images.items[1].thumbnail.is_none());
    let mut wrong_owner = value.clone();
    wrong_owner["page"]["entries"][1]["message"]["_pionToolImages"]["assistantEntryId"] = json!("other");
    assert!(project(&wrong_owner).unwrap().tool_images.is_empty());
    let mut generated = value.clone();
    generated["page"]["entries"][1]["message"]["_pionToolImages"] = json!({"version":1,"kind":"generated-unavailable","assistantEntryId":"assistant"});
    assert!(project(&generated).unwrap().tool_images.is_empty());

    // An actual leading result may have no toolName or local assistant. The
    // DTO remains evidence only; it supplies no projected tool call.
    let mut leading = value.clone();
    leading["page"]["entries"].as_array_mut().unwrap().remove(0);
    leading["page"]["start"] = json!(1);
    let projected = project(&leading).unwrap();
    assert!(projected.tool_images.contains_key("result"));
    assert!(projected.tool_calls.is_empty());

    let entries = value["page"]["entries"].as_array_mut().unwrap();
    for n in 0..8 {
        entries.insert(0, json!({"type":"message","id":format!("user-{n}"),"message":{"role":"user","content":[],
            "_pionUserImages":{"version":1,"omitted":0,"items":[
                {"partIndex":0,"thumbnail":thumb},{"partIndex":1,"thumbnail":thumb},
                {"partIndex":2,"thumbnail":thumb},{"partIndex":3,"thumbnail":thumb}]}}}));
    }
    let projected = project(&response(Value::Array(entries.clone()))).unwrap();
    assert_eq!(projected.user_images.values().flat_map(|row| &row.items).filter(|slot| slot.thumbnail.is_some()).count(), 32);
    assert!(projected.tool_images["result"].images.items[0].thumbnail.is_some());
    assert!(projected.tool_images["result"].images.items[1..].iter().all(|slot| slot.thumbnail.is_none()));
}

fn clip(field: &str) -> Value {
    json!({"version":1,"displayOnly":true,"truncated":true,"fields":[field]})
}
#[test]
fn sdk_context_boundaries_keep_their_slots_without_projecting_summary_text() {
    let scope = ChatScope { selection: 7, ..scope() };
    for kind in ["compaction", "branch_summary"] {
        let mut value = response(json!([
            {"type":"message","id":"user","message":{"role":"user","content":"上下文摘要"}},
            {"type":"message","id":"caller","message":{"role":"assistant","stopReason":"toolUse","content":[
                {"type":"toolCall","id":"kept","name":"read"},{"type":"toolCall","id":"cut","name":"read"}]}},
            {"type":"message","id":"kept-result","message":{"role":"toolResult","toolCallId":"kept","isError":false}},
            {"type":kind,"id":"boundary","parentId":"kept-result","timestamp":"1970-01-01T00:00:00Z",
                "summary":"**真实回复**","_pionDisplayTruncation":clip("summary")},
            {"type":"message","id":"cut-result","message":{"role":"toolResult","toolCallId":"cut","isError":false}},
            {"type":"message","id":"reply","message":{"role":"assistant","stopReason":"stop","content":"**真实回复**"}}
        ]));
        value["transfer"] = json!({});
        let (_, full) = TransferPage::split(value.clone()).unwrap();
        value["context"] = json!(true);
        let (_, context) = TransferPage::split(value).unwrap();
        let full_page = full.project(&scope, "actual-session", Some("opaque:branch-a"), 6).unwrap();
        let context_page = context.project_context(&scope, "actual-session").unwrap();
        for page in [&full_page, &context_page] {
            assert_eq!((page.cursor.start, page.cursor.end, page.cursor.total, page.input_entries), (0, 6, 6, 6));
            let [user, caller, boundary, reply] = page.window.entries.as_slice() else { panic!("unexpected timeline"); };
            assert_eq!((user.role, user.text.as_str()), (Role::User, "上下文摘要"));
            assert_eq!((caller.role, caller.text.as_str()), (Role::Assistant, ""));
            assert_eq!((boundary.role, boundary.text.as_str(), boundary.truncated), (Role::Compaction, "", false));
            assert_eq!(boundary.id, EntryId::Sdk("boundary".into()));
            assert_eq!((reply.role, reply.text.as_str()), (Role::Assistant, "**真实回复**"));
        }
        let (full_calls, _) = collect_complete_tool_receipts(full.page()["entries"].as_array().unwrap().iter()).unwrap();
        for calls in [&full_calls, &context_page.tool_calls] {
            assert_eq!(calls.iter().map(|call| (call.call_id.as_str(), call.result_entry_id.as_deref())).collect::<Vec<_>>(),
                [("kept", Some("kept-result")), ("cut", None)]);
        }
    }
}
#[test]
fn display_clips_preserve_finality_and_user_time_without_authoritative_shortening() {
    for blocks in [false, true] {
        let mut message = json!({"role":"user","timestamp":1000,"content":"prefix",
            "_pionTurnTiming":{"startedAt":1000,"finishedAt":3000,"durationMs":2000,"outcome":"completed"}});
        if blocks { message["content"] = json!([{"type":"text","text":"prefix","_pionDisplayTruncation":clip("text")}]); }
        else { message["_pionDisplayTruncation"] = clip("content"); }
        let value = response(json!([{"type":"message","id":"user","message":message}]));
        let result = project(&value).unwrap();
        let row = &result.window.entries[0];
        assert_eq!(row.text, "prefix"); assert!(row.truncated); assert!(row.final_body);
        let time = &result.times[&row.id];
        assert_eq!(time.timestamp, Some(1000.));
        assert_eq!(time.turn.as_ref().unwrap().as_ref().unwrap().finished_at, 3000.);
        assert!(!result.notices.iter().any(|n| matches!(n.unsupported, Unsupported::Fields { .. })));
    }
}
#[test]
fn main_display_loss_marks_text_only_and_preserves_actual_empty_finals() {
    for fields in [json!(["text", "error", "diff", "outputText", "subagentBatch"]),
        json!(["thinking"]), json!(["error", "diff", "outputText", "subagentBatch"]), json!([])] {
        let value = response(json!([{"type":"message","id":"assistant","message":{
            "role":"assistant","stopReason":"stop","content":[],"_pionLiveTruncatedFields":fields}}]));
        let projected = project(&value).unwrap();
        let entry = &projected.window.entries[0];
        assert!(entry.text.is_empty()); assert!(entry.final_body);
        assert_eq!(entry.truncated, fields.as_array().unwrap().iter().any(|field| field.as_str() == Some("text")));
        assert!(!projected.notices.iter().any(|notice| matches!(notice.unsupported, Unsupported::Fields { .. })));
    }
    let value = response(json!([{"type":"message","id":"assistant","message":{
        "role":"assistant","stopReason":"stop","content":[{"type":"text","text":"complete"},
            {"type":"thinking","thinking":"prefix","_pionDisplayTruncation":clip("thinking")}],
        "_pionLiveTruncatedFields":["thinking"]}}]));
    let projected = project(&value).unwrap();
    assert_eq!(projected.window.entries[0].text, "complete");
    assert!(!projected.window.entries[0].truncated);
}
#[test]
fn malformed_display_receipts_reject_the_whole_page() {
    for marker in [Value::Null, json!({"version":2,"displayOnly":true,"truncated":true,"fields":["text"]}),
        json!({"version":1,"displayOnly":false,"truncated":true,"fields":["text"]}),
        json!({"version":1,"displayOnly":true,"truncated":false,"fields":["text"]}),
        json!({"version":1,"displayOnly":true,"truncated":true,"fields":["text","text"]}),
        json!({"version":1,"displayOnly":true,"truncated":true,"fields":["unknown"]}),
        json!({"version":1,"displayOnly":true,"truncated":true,"fields":[]}), clip("content")] {
        let value = response(json!([
            {"type":"message","id":"first","message":{"role":"user","content":"valid"}},
            {"type":"message","id":"bad","message":{"role":"assistant","stopReason":"stop","content":[
                {"type":"text","text":"prefix","_pionDisplayTruncation":marker}]}}
        ]));
        assert_eq!(project(&value).unwrap_err(), ProjectionError::InvalidDisplayReceipt);
    }
    // A message-level receipt naming its array content lacks an actual string clip.
    let value = response(json!([{"type":"message","id":"bad","message":{"role":"user","content":[],
        "_pionDisplayTruncation":clip("content")}}]));
    assert_eq!(project(&value).unwrap_err(), ProjectionError::InvalidDisplayReceipt);
}
#[test]
fn exact_target_revision_and_cursor_are_required() {
    let mut value = response(json!([]));
    value["target"]["selectionRevision"] = json!(6);
    assert_eq!(project(&value).unwrap_err(), ProjectionError::TargetMismatch);
    value["target"]["selectionRevision"] = json!(7);
    value.as_object_mut().unwrap().remove("sourceRevision");
    assert_eq!(project(&value).unwrap_err(), ProjectionError::MissingSourceRevision);
    value["sourceRevision"] = json!("different");
    assert_eq!(project(&value).unwrap_err(), ProjectionError::SourceRevisionMismatch);
    value["sourceRevision"] = json!("opaque:branch-a");
    assert_eq!(project_history(&scope(), "actual-session", 7, None, Some(1), 200, &value).unwrap_err(), ProjectionError::CursorMismatch);
}
#[test]
fn source_revision_keeps_exact_identity_without_a_second_length_cap() {
    let mut value = response(json!([]));
    let revision = "😀".repeat(256);
    value["sourceRevision"] = json!(revision);
    assert!(project_history(&scope(), "actual-session", 7, Some(&revision), None, 1, &value).is_ok());
    let oversized = format!("{revision}x");
    value["sourceRevision"] = json!(oversized);
    assert!(project_history(&scope(), "actual-session", 7, None, None, 1, &value).is_ok());
    assert!(project_history(&scope(), "actual-session", 7, Some(&oversized), None, 1, &value).is_ok());
}
#[test]
fn frozen_limit_bounds_physical_window_and_entries() {
    let mut value = response(json!([{ "type":"custom", "id":"metadata" }]));
    assert_eq!(project_history(&scope(), "actual-session", 7, None, None, 0, &value).unwrap_err(), ProjectionError::InvalidExpectation);
    assert!(project_history(&scope(), "actual-session", 7, None, None, 201, &value).is_ok());
    assert!(project_history(&scope(), "actual-session", 7, None, Some(1), 1, &value).is_ok());
    value["page"]["end"] = json!(2);
    value["page"]["total"] = json!(2);
    assert_eq!(project_history(&scope(), "actual-session", 7, None, None, 1, &value).unwrap_err(), ProjectionError::InvalidPage);
    value["page"]["entries"] = json!([{ "type":"custom", "id":"a" }, { "type":"custom", "id":"b" }]);
    assert_eq!(project_history(&scope(), "actual-session", 7, None, Some(2), 1, &value).unwrap_err(), ProjectionError::InvalidPage);
}
#[test]
fn opaque_thinking_preserves_authoritative_empty_text_but_unknown_blocks_clip() {
    let value = response(json!([
        {"type":"message","id":"known","message":{"role":"assistant","stopReason":"stop","content":[
            {"type":"text","text":"","textSignature":"opaque"},
            {"type":"thinking","thinking":"hidden"},
            {"type":"toolCall","id":"call","name":"read","arguments":{}},
            {"type":"image","data":"hidden","mimeType":"image/png"}
        ]}},
        {"type":"message","id":"unknown","message":{"role":"assistant","stopReason":"stop","content":[
            {"type":"text","text":""},{"type":"future"}
        ]}},
        {"type":"message","id":"bad","message":{"role":"assistant","stopReason":"stop","content":[
            {"type":"text","text":""},{"type":"thinking","thinking":42}
        ]}}
    ]));
    let result = project(&value).unwrap();
    assert_eq!(result.window.entries.len(), 3);
    let known = &result.window.entries[0];
    assert!(known.final_body); assert!(known.text.is_empty()); assert!(!known.truncated);
    assert!(result.window.entries[1].truncated); assert!(!result.window.entries[2].truncated);
    assert_eq!(result.notices.iter().filter(|n| n.entry_index == Some(0)
        && n.unsupported == Unsupported::ContentBlock).count(), 3);
    assert!(!result.notices.iter().any(|n| n.entry_index == Some(0)
        && matches!(n.unsupported, Unsupported::Fields { location: "text block", .. })));
}
#[test]
fn history_projects_only_explicit_assistant_summaries() {
    let value = response(json!([
        {"type":"message","id":"a","message":{"role":"assistant",
            "content":[{"type":"thinking","thinking":"private","thinkingSignature":"opaque"}],
            "_pionThinkingSummary":{"source":"openai-codex-responses","text":"Old public summary","partial":false}}},
        {"type":"message","id":"b","message":{"role":"assistant","stopReason":"stop","content":[],
            "_pionThinkingSummary":{"source":"openai-responses","text":"界".repeat(2731),"partial":false}}},
        {"type":"message","id":"c","message":{"role":"user","content":"ask",
            "_pionThinkingSummary":{"source":"openai-responses","text":"ignored","partial":true}}},
        {"type":"message","id":"d","message":{"role":"assistant","stopReason":"stop","content":[],
            "_pionThinkingSummary":{"source":"unsupported-alias","text":"ignored","partial":false}}}
    ]));
    let result = project(&value).unwrap();
    assert_eq!(result.thinking_summaries.len(), 3);
    assert_eq!(result.thinking_summaries[&EntryId::Sdk("b".into())].text, "界".repeat(2731));
    assert!(!result.thinking_summaries.contains_key(&EntryId::Sdk("c".into())));
    let summary = &result.thinking_summaries[&EntryId::Sdk("a".into())];
    assert_eq!(summary.text, "Old public summary");
    assert!(!summary.partial);
    assert_eq!(result.window.entries.len(), 4);
    assert!(result.window.entries[0].text.is_empty());
}
#[test]
fn actual_ids_preserve_equal_text_empty_final_and_unknown_finality() {
    let value = response(json!([
        {"type":"message","id":"u","message":{"role":"user","content":"same"}},
        {"type":"message","id":"a","message":{"role":"assistant","content":[{"type":"text","text":"same"}]}},
        {"type":"message","id":"empty","message":{"role":"assistant","content":[],"stopReason":"stop"}}
    ]));
    let result = project(&value).unwrap();
    assert_eq!(result.window.entries.len(), 3);
    assert_eq!(result.window.entries[0].id, EntryId::Sdk("u".into()));
    assert_eq!(result.window.entries[1].id, EntryId::Sdk("a".into()));
    assert!(!result.window.entries[1].final_body);
    assert!(result.window.entries[2].final_body);
    assert_eq!(result.window.entries[2].text, "");
}
#[test]
fn unsupported_pages_are_visible_and_partial_text_is_clipped() {
    let value = response(json!([
        {"type":"custom","id":"widget","customType":"private","data":{"secret":"hidden"}},
        {"type":"message","id":"tool","message":{"role":"toolResult","content":"hidden"}},
        {"type":"message","message":{"role":"user","content":"missing id"}},
        {"type":"message","id":"image","message":{"role":"user","content":[{"type":"image","data":"hidden"}]}}
    ]));
    let result = project(&value).unwrap();
    assert!(result.window.entries.is_empty()); assert!(!result.is_empty_history());
    assert_eq!(result.skipped_entries, 4);
    assert!(result.notices.iter().any(|n| n.unsupported == Unsupported::MissingEntryId));
    let mixed = response(json!([{"type":"message","id":"a","message":{"role":"assistant","stopReason":"stop",
        "content":[{"type":"text","text":"visible"},{"type":"toolCall","name":"never execute"}]}}]));
    let result = project(&mixed).unwrap();
    assert_eq!(result.window.entries[0].text, "visible"); assert!(result.window.entries[0].truncated);
}
#[test]
fn duplicate_ids_fail_atomically_and_latest_metadata_suffix_keeps_physical_cursor() {
    let duplicate = response(json!([
        {"type":"message","id":"a","message":{"role":"user","content":"first"}},
        {"type":"custom","id":"a"}
    ]));
    assert_eq!(project(&duplicate).unwrap_err(), ProjectionError::DuplicateEntryId);
    let mut suffix = response(json!([]));
    suffix["page"]["end"] = json!(2); suffix["page"]["total"] = json!(2); suffix["page"]["leafId"] = json!("metadata");
    let result = project(&suffix).unwrap();
    assert!(!result.is_empty_history()); assert!(!result.window.has_newer);
    assert_eq!(result.cursor.end, 2);
    assert_eq!(project_history(&scope(), "actual-session", 7, None, Some(2), 200, &suffix).unwrap_err(), ProjectionError::CursorMismatch);
}
