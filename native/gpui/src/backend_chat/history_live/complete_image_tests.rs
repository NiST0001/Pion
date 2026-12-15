use super::*;

fn chunk(request: &HistoryRequest, revision: &str, prefix: u64, offset: u64,
    total: u64, entries: Vec<Value>) -> Response {
    let next = offset + entries.len() as u64;
    Response { connection_epoch: 1, ticket: request.ticket, id: request.ticket, method: request.method,
        result: Ok(json!({"target":request.params["target"],"sourceRevision":revision,
            "transfer":{"snapshotId":"history-11111111-1111-4111-8111-111111111111","baseRevision":request.params["transfer"]["baseRevision"],
                "prefix":prefix,"offset":offset,"next":next,"total":total,"done":next == total},
            "page":{"entries":entries,"toolResults":[],"start":offset,"end":next,
                "total":total,"leafId":"leaf","mode":"build"}})) }
}
fn user(id: &str) -> Value {
    json!({"type":"message","id":id,"message":{"role":"user","content":"text"}})
}
fn slots() -> HistoryUserImages {
    HistoryUserImages { page_ticket: 10, items: vec![], omitted: 1 }
}

#[test]
fn preview_tool_groups_use_sdk_context_then_yield_to_the_full_branch() {
    let mut h = HistoryLive::new(HistoryTarget { cwd: "/w".into(),
        session_path: "/sdk/a.jsonl".into(), session_id: "a".into() }, 1, 1).unwrap();
    let root = h.begin(HistoryAction::Latest, 10).unwrap();
    let call = |id, name| json!({"type":"toolCall","id":id,"name":name});
    let assistant = |id, parts| json!({"type":"message","id":id,
        "message":{"role":"assistant","content":parts,"stopReason":"toolUse"}});
    let result = |id, call, name| json!({"type":"message","id":id,
        "message":{"role":"toolResult","toolCallId":call,"toolName":name,"isError":false,
            "_pionToolSummary":"无输出"}});
    let entries = vec![
        result("orphan", "cut-call", "read"),
        json!({"type":"branch_summary","id":"branch-summary","parentId":"earlier",
            "timestamp":"2026-01-01T00:00:00Z","summary":"**Real fixture summary**"}),
        assistant("prefix", vec![call("cut-user", "read")]),
        user("with-tools"),
        assistant("assistant", vec![call("known", "read"), call("ambiguous", "grep"), call("ambiguous", "grep")]),
        result("known-result", "known", "read"),
        user("tool-free"),
    ];
    let total = entries.len() as u64 + 1;
    let mut preview = chunk(&root, "r1", 0, 0, total, entries.clone());
    let value = preview.result.as_mut().unwrap();
    value["context"] = json!(true);
    value["transfer"]["next"] = json!(0);
    value["page"]["total"] = json!(entries.len());
    assert!(h.receive_work(preview, None).1.unwrap().context);
    let summary = &h.entries()[0];
    assert_eq!((summary.role, summary.text.as_str()), (Role::Compaction, ""));
    assert_eq!(summary.id, EntryId::Sdk("branch-summary".into()));
    assert!(h.message_time(&summary.id).is_none());
    let [prefix, known] = h.tool_activity_groups() else { panic!("expected two context groups"); };
    assert!(prefix.user_key.is_none());
    assert_eq!(prefix.calls[0].status, ToolStatus::Unconfirmed);
    assert_eq!(known.calls.len(), 1);
    assert_eq!(known.calls[0].result_entry_id.as_deref(), Some("known-result"));
    assert_eq!(known.calls[0].summary.as_deref(), Some("无输出"));
    assert_eq!(known.calls[0].status, ToolStatus::Succeeded);
    let user_key = h.render_key(&EntryId::Sdk("with-tools".into()));
    let assistant_key = known.assistant_key;
    assert!(user_key.is_some());
    assert_eq!(known.user_key, user_key);
    assert!(h.ambiguous_tool_calls().contains("ambiguous"));
    assert!(h.tool_image_anchor("known", "known-result").is_none());
    assert!(h.index().is_none() && h.completed_read_ticket().is_none() && h.image_page_ticket().is_none());

    let next = h.load_continuation(11).unwrap();
    let rows = std::iter::once(user("earlier")).chain(entries).collect();
    assert!(h.receive_preserving(chunk(&next, "r1", 0, 0, total, rows), None));
    assert_eq!(h.index_ticket(), Some(root.ticket));
    assert_eq!(h.image_page_ticket(), Some(root.ticket));
    assert_eq!(h.tool_activity_groups()[1].user_key, user_key);
    assert_eq!(h.tool_activity_groups()[1].assistant_key, assistant_key);
    assert!(h.tool_image_anchor("known", "known-result").is_some());
}

#[test]
fn text_delta_reuses_persisted_bodies_and_only_revises_changed_display() {
    let mut h = HistoryLive::new_windowed(HistoryTarget { cwd: "/w".into(),
        session_path: "/sdk/a.jsonl".into(), session_id: "a".into() }, 1, 1).unwrap();
    h.domain_state(1, 1, &json!({"sessionId":"a","sessionFile":"/sdk/a.jsonl","liveState":{
        "revision":0,"backendId":"live","cwd":"/w","sessionPath":"/sdk/a.jsonl","events":[]}})).unwrap();
    let request = h.begin(HistoryAction::Latest, 1).unwrap();
    let response = Response { connection_epoch: 1, ticket: 1, id: 1, method: request.method,
        result: Ok(json!({"target":request.params["target"],"sourceRevision":"source",
            "page":{"entries":[user("disk")],"toolResults":[],"start":0,"end":1,
                "total":1,"leafId":"leaf","mode":"build"}})) };
    assert!(h.receive_preserving(response, None));
    let event = |revision, mut value: Value| {
        value["_pionLive"] = json!({"revision":revision,"backendId":"live","cwd":"/w","sessionPath":"/sdk/a.jsonl"});
        value
    };
    h.domain_event(1, 1, &event(1, json!({"type":"message_start","message":{
        "role":"assistant","content":[],"_pionLiveMessageId":"actual"}}))).unwrap();
    let persisted = h.entries()[0].text.as_ptr();
    let render_key = h.render_key(&h.entries()[1].id);
    let before = h.display_revision();
    h.domain_event(1, 1, &event(2, json!({"type":"message_update","_pionLiveMessageId":"actual",
        "assistantMessageEvent":{"type":"text_delta","delta":"hello"}}))).unwrap();
    assert_eq!(h.entries()[0].text.as_ptr(), persisted);
    assert_eq!(h.entries()[1].text, "hello");
    assert_eq!(h.render_key(&h.entries()[1].id), render_key);
    assert!(h.display_revision() > before);
    assert_eq!(h.assistant_delta(before), Some((render_key.unwrap(), "hello")));
    let before = h.display_revision();
    h.domain_event(1, 1, &event(3, json!({"type":"message_update","_pionLiveMessageId":"actual",
        "assistantMessageEvent":{"type":"text_delta","delta":""}}))).unwrap();
    assert_eq!(h.display_revision(), before);
    assert_eq!(h.entries()[0].text.as_ptr(), persisted);
    // Unknown producer identity follows structural publication and preserves
    // display revision when that publication has no visible change.
    h.domain_event(1, 1, &event(4, json!({"type":"message_update","_pionLiveMessageId":"unknown",
        "assistantMessageEvent":{"type":"text_delta","delta":"unowned"}}))).unwrap();
    assert_eq!(h.display_revision(), before);
    assert_eq!(h.entries()[1].text, "hello");
}

#[test]
fn turn_file_key_tracks_receipt_and_settlement_independently_of_display_revision() {
    let mut h = HistoryLive::new(HistoryTarget { cwd: "/w".into(),
        session_path: "/sdk/a.jsonl".into(), session_id: "a".into() }, 1, 1).unwrap();
    assert_eq!(h.turn_file_changes_key(|| panic!("no file receipt")), None);
    h.domain_state(1, 1, &json!({"sessionId":"a","sessionFile":"/sdk/a.jsonl","liveState":{
        "revision":0,"backendId":"live","cwd":"/w","sessionPath":"/sdk/a.jsonl","events":[]}})).unwrap();
    let response = |request: &HistoryRequest, diff: &str| chunk(request, "same-source", 0, 0, 4, vec![
        user("u"),
        json!({"type":"message","id":"assistant","message":{"role":"assistant","stopReason":"toolUse",
            "content":[{"type":"toolCall","id":"call","name":"edit"}]}}),
        json!({"type":"message","id":"result","message":{"role":"toolResult","toolCallId":"call",
            "isError":false,"content":[],"_pionFileChange":{"version":1,"userEntryId":"u","path":"a.txt",
                "kind":"edit","additions":1,"deletions":0,"diff":diff,"omittedLines":0}}}),
        json!({"type":"message","id":"answer","message":{"role":"assistant","content":"Edited.","stopReason":"stop"}}),
    ]);
    let key = |h: &HistoryLive| h.turn_file_changes_key(|| true);
    let request = h.begin(HistoryAction::Latest, 1).unwrap();
    assert!(h.receive_preserving(response(&request, "+1 before"), None));
    assert_eq!(key(&h), Some((1, true)));
    assert_eq!(h.turn_file_changes_key(|| false), Some((1, false)));
    let display = h.display_revision();
    let request = h.begin(HistoryAction::Latest, 2).unwrap();
    assert!(h.receive_preserving(response(&request, "+1 after"), None));
    assert_eq!(h.display_revision(), display);
    assert_eq!(key(&h), Some((2, true)));
    assert_eq!(h.turn_file_changes(true)[0].files[0].operations[0].preview.as_deref(), Some("+1 after"));

    // An empty live assistant changes the exact turn tail even at the same receipt.
    h.domain_event(1, 1, &json!({"type":"message_start","_pionLive":{
        "revision":1,"backendId":"live","cwd":"/w","sessionPath":"/sdk/a.jsonl"},
        "message":{"role":"assistant","content":[],"_pionLiveMessageId":"late"}})).unwrap();
    assert_eq!(key(&h), Some((2, true)));
    assert!(h.display_revision() > display);
    assert!(h.turn_file_changes(true).is_empty());

    let request = h.begin(HistoryAction::Latest, 3).unwrap();
    h.admission_failed(request.ticket);
    assert_eq!(key(&h), Some((2, false)));
    let request = h.begin(HistoryAction::Latest, 4).unwrap();
    assert_eq!(key(&h), Some((2, false)));
    assert!(h.receive_preserving(chunk(&request, "same-source", 4, 4, 4, vec![]), None));
    assert_eq!(h.completed_read_ticket(), Some(4));
    assert_eq!(key(&h), Some((2, true)));
    assert_eq!(h.turn_file_changes_key(|| false), Some((2, false)));
    let request = h.begin(HistoryAction::Latest, 5).unwrap();
    h.invalidate_source();
    assert!(!h.receive_preserving(chunk(&request, "same-source", 4, 4, 4, vec![]), None));
    assert_eq!(h.index_ticket(), None);
    assert_eq!(key(&h), Some((2, false)));
    h.set_active(false);
    assert_eq!(key(&h), None);
    h.activate(1, 3).unwrap();
    let request = h.begin(HistoryAction::Latest, 6).unwrap();
    assert!(request.params["transfer"]["baseRevision"].is_null());
    // The retired request might have replaced the producer's comparison base.
    assert!(h.receive_preserving(response(&request, "+1 after"), None));
    assert!(!h.last_complete_reused());
    assert_eq!(key(&h), Some((6, true)));
}

#[test]
fn transfer_middle_has_no_display_revision() {
    let mut h = HistoryLive::new(HistoryTarget { cwd: "/w".into(),
        session_path: "/sdk/a.jsonl".into(), session_id: "a".into() }, 1, 1).unwrap();
    let request = h.begin(HistoryAction::Latest, 1).unwrap();
    let before = h.display_revision();
    assert!(!h.receive_preserving(chunk(&request, "source", 0, 0, 2, vec![user("one")]), None));
    assert_eq!(h.display_revision(), before);
}

fn image_rows() -> Vec<Value> {
    let mut row = user("u0");
    let thumbnail = json!({"mimeType":"image/png","width":1,"height":1,
        "data":"iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGNIOSH3HwAFKAJKziYU3QAAAABJRU5ErkJggg=="});
    row["message"]["_pionUserImages"] = json!({"version":1,"omitted":0,"items":[
        {"partIndex":1,"thumbnail":thumbnail}]});
    let call = json!({"type":"message","id":"assistant","message":{"role":"assistant",
        "stopReason":"toolUse","content":[{"type":"toolCall","id":"call","name":"read"}]}});
    let result = json!({"type":"message","id":"result","message":{"role":"toolResult",
        "toolCallId":"call","toolName":"read","isError":false,"content":[],"_pionToolImages":{
            "version":1,"kind":"inline","assistantEntryId":"assistant","omitted":0,
            "items":[{"partIndex":0,"thumbnail":thumbnail}]}}});
    vec![row, call, result]
}

#[test]
fn cached_window_renews_image_ownership_only_on_current_confirmation() {
    let mut h = HistoryLive::new_windowed(HistoryTarget { cwd: "/w".into(),
        session_path: "/sdk/a.jsonl".into(), session_id: "a".into() }, 1, 1).unwrap();
    let request = h.begin(HistoryAction::Latest, 10).unwrap();
    let mut first = chunk(&request, "r1", 0, 0, 3, image_rows());
    first.result.as_mut().unwrap().as_object_mut().unwrap().remove("transfer");
    assert!(h.receive_preserving(first, None));
    let id = EntryId::Sdk("u0".into());
    let pixels = h.history_user_images(&id).unwrap().items[0].thumbnail.clone().unwrap();
    h.set_active(false);
    h.activate(1, 3).unwrap();
    let request = h.begin(HistoryAction::Latest, 20).unwrap();
    assert!(h.history_user_images(&id).is_none());
    assert!(h.tool_activity_groups().is_empty());
    let mut worker = h.take_response_work();
    assert!(worker.receive_preserving(Response { connection_epoch: 1, ticket: 20, id: 20, method: request.method,
        result: Ok(json!({"target":request.params["target"],"sourceRevision":"r1",
            "retainedWindow":{"total":3,"leafId":"leaf"}})) }, None));
    assert!(h.history_user_images(&id).is_none());
    drop(worker.keep_latest_live(&mut h));
    let images = worker.history_user_images(&id).unwrap();
    assert_eq!(images.page_ticket, 20);
    assert!(Arc::ptr_eq(images.items[0].thumbnail.as_ref().unwrap(), &pixels));
    assert!(worker.tool_activity_groups().iter().any(|g| g.calls.iter()
        .any(|c| worker.history_tool_images(g, c).is_some_and(|i| i.page_ticket == 20))));
}

#[test]
fn zero_delta_reselection_retickets_latent_pixels_only_after_acceptance() {
    let mut h = HistoryLive::new(HistoryTarget { cwd: "/w".into(),
        session_path: "/sdk/a.jsonl".into(), session_id: "a".into() }, 1, 1).unwrap();
    let request = h.begin(HistoryAction::Latest, 10).unwrap();
    assert!(h.receive_preserving(chunk(&request, "r1", 0, 0, 3, image_rows()), None));
    let id = EntryId::Sdk("u0".into());
    let user_thumbnail = |h: &HistoryLive| h.history_user_images(&id).unwrap().items[0].thumbnail.clone().unwrap();
    let tool_thumbnail = |h: &HistoryLive| {
        h.tool_activity_groups().iter().find_map(|group| group.calls.iter()
            .find_map(|call| h.history_tool_images(group, call)))
            .and_then(|images| images.items[0].thumbnail.clone())
    };
    let user_pixels = user_thumbnail(&h);
    let tool_pixels = tool_thumbnail(&h).unwrap();
    let text = h.entries()[0].text.as_ptr();
    let visible_revision = h.display_revision();
    let request = h.begin(HistoryAction::Latest, 11).unwrap();
    assert_eq!(h.history_user_images(&id).unwrap().page_ticket, 10);
    assert!(h.receive_preserving(chunk(&request, "r1", 3, 3, 3, vec![]), None));
    assert_eq!(h.history_user_images(&id).unwrap().page_ticket, 11);
    assert!(Arc::ptr_eq(&user_thumbnail(&h), &user_pixels));
    assert!(Arc::ptr_eq(&tool_thumbnail(&h).unwrap(), &tool_pixels));
    assert_eq!(h.entries()[0].text.as_ptr(), text);
    assert_eq!(h.display_revision(), visible_revision);
    h.set_active(false);
    assert!(h.history_user_images(&id).is_none());
    h.set_active(true);
    assert!(h.history_user_images(&id).is_none());
    h.activate(1, 3).unwrap();
    let request = h.begin(HistoryAction::Latest, 20).unwrap();
    assert_eq!(request.params["transfer"]["baseRevision"], "r1");
    assert!(h.history_user_images(&id).is_none());
    assert!(tool_thumbnail(&h).is_none());
    let hidden_revision = h.display_revision();
    let mut worker = h.take_response_work();
    assert!(worker.receive_preserving(chunk(&request, "r1", 3, 3, 3, vec![]), None));
    assert!(worker.last_complete_reused());
    assert!(h.history_user_images(&id).is_none());
    assert!(tool_thumbnail(&h).is_none());
    drop(worker.keep_latest_live(&mut h));
    h = worker;
    assert_eq!(h.history_user_images(&id).unwrap().page_ticket, 20);
    assert_eq!(h.tool_images["result"].slots.page_ticket, 20);
    assert_eq!(user_thumbnail(&h).as_bytes(0).unwrap().as_ptr(), user_pixels.as_bytes(0).unwrap().as_ptr());
    assert_eq!(tool_thumbnail(&h).unwrap().as_bytes(0).unwrap().as_ptr(), tool_pixels.as_bytes(0).unwrap().as_ptr());
    assert!(h.display_revision() > hidden_revision);
    let request = h.begin(HistoryAction::Latest, 21).unwrap();
    let worker = h.take_response_work();
    let closed = h.take_closed(1);
    assert!(h.user_images.is_empty());
    assert!(h.history_user_images(&id).is_none());
    assert!(h.index().is_none());
    assert!(h.physical_position("u0").is_none());
    assert!(!h.pending());
    assert_eq!(h.entries()[0].text.as_ptr(), text);
    assert!(worker.accepts_work(request.ticket));
    assert_eq!(worker.user_images[&id].page_ticket, 20);
    drop((closed, worker));
}

#[test]
fn drained_prefix_images_survive_refresh_with_logical_origin_ticket() {
    let mut h = HistoryLive::new(HistoryTarget { cwd: "/w".into(),
        session_path: "/sdk/a.jsonl".into(), session_id: "a".into() }, 1, 1).unwrap();
    let request = h.begin(HistoryAction::Latest, 10).unwrap();
    let call = json!({"type":"message","id":"assistant","message":{"role":"assistant",
        "stopReason":"toolUse","content":[{"type":"toolCall","id":"call","name":"read"}]}});
    let result = json!({"type":"message","id":"result","message":{"role":"toolResult",
        "toolCallId":"call","toolName":"read","isError":false,"content":[]}});
    assert!(h.receive_preserving(chunk(&request, "r1", 0, 0, 4,
        vec![user("u0"), call, result, user("replaced")]), None));
    // Simulate the already-drained, atlas-owned slots. The browser's raw
    // metadata cache holds no pixels and its image maps have been consumed.
    h.user_images.insert(EntryId::Sdk("u0".into()), slots());
    h.user_images.insert(EntryId::Sdk("replaced".into()), slots());
    h.tool_images.insert("result".into(), HistoryToolImages { assistant: EntryId::Sdk("assistant".into()),
        call_id: "call".into(), tool_name: Some("read".into()), slots: slots() });
    assert!(h.tool_activity_groups().iter().any(|group| group.calls.iter()
        .any(|call| h.history_tool_images(group, call).is_some())));
    let assistant = EntryId::Sdk("assistant".into());
    assert_eq!(h.tool_image_anchor("call", "result"), h.render_key(&assistant).map(|key| (key, assistant)));
    assert!(h.tool_image_anchor("call", "other").is_none());
    assert!(h.tool_image_anchor("other", "result").is_none());
    h.set_active(false);
    assert!(h.tool_image_anchor("call", "result").is_none());
    assert!(h.tool_activity_groups().iter().all(|group| group.calls.iter()
        .all(|call| h.history_tool_images(group, call).is_none())));
    assert!(h.history_user_images(&EntryId::Sdk("u0".into())).is_none());
    assert_eq!(h.user_images.len(), 2);
    assert_eq!(h.tool_images.len(), 1);
    h.activate(1, 3).unwrap();
    assert!(h.history_user_images(&EntryId::Sdk("u0".into())).is_none());
    assert_eq!(h.completed_read_ticket(), None);
    assert!(h.tool_activity_groups().iter().all(|group| group.calls.iter()
        .all(|call| h.history_tool_images(group, call).is_none())));
    let request = h.begin(HistoryAction::Latest, 20).unwrap();
    assert!(!h.receive_preserving(chunk(&request, "r2", 3, 3, 5, vec![user("u3")]), None));
    assert!(h.history_user_images(&EntryId::Sdk("u0".into())).is_none());
    assert_eq!(h.user_images[&EntryId::Sdk("u0".into())].page_ticket, 10);
    let request = h.load_continuation(21).unwrap();
    assert!(h.receive_preserving(chunk(&request, "r2", 3, 4, 5, vec![user("u4")]), None));
    assert_eq!(h.completed_read_ticket(), Some(20));
    assert_eq!(h.history_user_images(&EntryId::Sdk("u0".into())).unwrap().page_ticket, 20);
    assert!(!h.user_images.contains_key(&EntryId::Sdk("replaced".into())));
    assert_eq!(h.tool_images["result"].slots.page_ticket, 20);
    assert_eq!(h.tool_images["result"].assistant, EntryId::Sdk("assistant".into()));
    assert!(h.tool_activity_groups().iter().any(|group| group.calls.iter()
        .any(|call| h.history_tool_images(group, call).is_some())));
}
