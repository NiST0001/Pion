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

fn context_page(request: &HistoryRequest) -> Response {
    let mut response = transfer_page(request, 2, 4, 4, json!([]));
    let value = response.result.as_mut().unwrap();
    value["context"] = json!(true);
    value["transfer"]["offset"] = json!(0);
    value["transfer"]["next"] = json!(0);
    value["transfer"]["done"] = json!(false);
    value["page"]["entries"][0]["message"] = json!({"role":"user","content":"context user","timestamp":1000});
    value["page"]["entries"][1]["message"]["stopReason"] = json!("pending");
    response
}

#[test]
fn first_live_binding_merges_without_restarting_the_current_history_root() {
    // Bind at each point around a real, single logical complete read.
    for bind_at in 0..=3 {
        let mut h = HistoryLive::new(HistoryTarget {
            cwd: "/w".into(), session_path: "/sdk/a.jsonl".into(), session_id: "a".into(),
        }, 1, 1).unwrap();
        let snapshot = state(1, json!([{"type":"message_start","message":{
            "role":"assistant","content":"live tail","_pionLiveMessageId":"tail"}}]));
        let bind = |h: &mut HistoryLive| {
            h.domain_state(1, 1, &snapshot).unwrap();
            assert_eq!(h.source_backend.as_deref(), Some("live"));
            assert!(!h.needs_source_refresh());
            assert_eq!(h.entries().last().unwrap().text, "live tail");
        };
        let root = h.begin(HistoryAction::Latest, 20).unwrap();
        if bind_at == 0 { bind(&mut h); }
        assert!(h.receive_work(context_page(&root), None).1.unwrap().context);
        assert_eq!(h.continuation_root(), Some(20));
        if bind_at == 1 { bind(&mut h); }
        let next = h.load_continuation(21).unwrap();
        assert!(h.is_context_preview() && h.accepts_work(21));
        if bind_at == 2 { bind(&mut h); }
        let mut response = transfer_page(&next, 0, 4, 4, json!([]));
        let entries = &mut response.result.as_mut().unwrap()["page"]["entries"];
        for n in [2, 3] {
            entries[n] = context_page(&root).result.unwrap()["page"]["entries"][n - 2].clone();
        }
        assert!(h.receive_preserving(response, None));
        if bind_at == 3 { bind(&mut h); }
        assert_eq!(h.entries().last().unwrap().text, "live tail");
        assert_eq!(h.completed_read_ticket(), Some(20));
        assert_eq!(h.index_ticket(), Some(20));
        assert_eq!(h.transport_ticket(), 21);
        assert!(!h.pending() && !h.needs_source_refresh());
    }
}

#[test]
fn plan_metadata_keeps_the_current_history_and_publication() {
    let mut h = HistoryLive::new(HistoryTarget {
        cwd: "/w".into(), session_path: "/sdk/a.jsonl".into(), session_id: "a".into(),
    }, 1, 1).unwrap();
    let root = h.begin(HistoryAction::Latest, 1).unwrap();
    assert!(h.receive_preserving(transfer_page(&root, 0, 1, 1, json!([])), None));
    h.domain_state(1, 1, &state(0, json!([]))).unwrap();
    let stamp = (h.live_stamp, h.display_revision);
    for revision in 1..=2 {
        h.domain_event(1, 1, &event(revision, json!({"type":"entry_appended","entry":{
            "id":"meta","type":"custom","customType":"plan-mode-state"}}))).unwrap();
        h.project_state(1, 1, &state(revision, json!([])), true).unwrap();
        assert!(!h.needs_source_refresh());
        assert_eq!(stamp, (h.live_stamp, h.display_revision));
    }
}

#[test]
fn real_append_and_producer_replacement_still_require_a_history_refresh() {
    let mut h = HistoryLive::new(HistoryTarget {
        cwd: "/w".into(), session_path: "/sdk/a.jsonl".into(), session_id: "a".into(),
    }, 1, 1).unwrap();
    let read = |h: &mut HistoryLive, ticket| {
        let root = h.begin(HistoryAction::Latest, ticket).unwrap();
        assert!(h.receive_preserving(transfer_page(&root, 0, 1, 1, json!([])), None));
    };
    read(&mut h, 1);
    h.domain_state(1, 1, &state(0, json!([]))).unwrap();
    assert!(!h.needs_source_refresh());
    h.domain_event(1, 1, &event(1, json!({"type":"entry_appended","entry":{
        "id":"meta","type":"custom","customType":"pion-turn-timing"}}))).unwrap();
    assert!(h.needs_source_refresh());
    read(&mut h, 2);
    assert!(!h.needs_source_refresh());
    h.domain_event(1, 1, &event(2, json!({"type":"message_end","message":{
        "role":"assistant","content":"final","stopReason":"stop","_pionLiveMessageId":"final"}}))).unwrap();
    assert!(h.needs_source_refresh());
    read(&mut h, 3);
    assert!(!h.needs_source_refresh());
    let mut replacement = state(0, json!([]));
    replacement["liveState"]["backendId"] = json!("new");
    h.domain_state(1, 1, &replacement).unwrap();
    assert_eq!(h.source_backend.as_deref(), Some("new"));
    assert!(h.needs_source_refresh());
}

#[test]
fn context_publication_keeps_root_live_text_and_render_keys_through_final() {
    let mut front = HistoryLive::new(HistoryTarget {
        cwd: "/w".into(), session_path: "/sdk/a.jsonl".into(), session_id: "a".into(),
    }, 1, 1).unwrap();
    front.domain_state(1, 1, &state(0, json!([]))).unwrap();
    front.domain_event(1, 1, &event(1, json!({"type":"message_start","message":{"role":"assistant",
        "content":[],"_pionLiveMessageId":"assistant","_pionNativeEntryId":"e3"}}))).unwrap();
    let append = |front: &mut HistoryLive, revision, delta| {
        front.project_event(1, 1, &event(revision, json!({"type":"message_update","_pionLiveMessageId":"assistant",
            "assistantMessageEvent":{"type":"text_delta","delta":delta}})), true).unwrap();
    };
    let root = front.begin(HistoryAction::Latest, 20).unwrap();
    let mut work = front.take_response_work();
    let (accepted, commit) = work.receive_work(context_page(&root), None);
    assert!(!accepted && commit.unwrap().context);
    let mut preview = work.context_publication();
    append(&mut front, 2, "live start");
    assert!(front.adopt_context_work(20, &mut preview));
    assert!(front.accepts_work(20) && front.pending());
    assert!(front.context_user_anchor("e2"));
    assert_eq!(front.entries().last().unwrap().text, "live start");
    let user = EntryId::Sdk("e2".into());
    let assistant = EntryId::Sdk("e3".into());
    let keys = (front.render_key(&user), front.render_key(&assistant));
    assert!(keys.0.is_some() && keys.1.is_some());
    assert_eq!(front.message_time(&user).unwrap().timestamp, Some(1000.));
    assert!(front.index().is_none() && front.image_page_ticket().is_none());

    append(&mut front, 3, " already newer");
    let next = work.load_continuation(21).unwrap();
    let mut response = transfer_page(&next, 0, 4, 4, json!([]));
    let value = response.result.as_mut().unwrap();
    let context = context_page(&root).result.unwrap();
    value["page"]["entries"][2] = context["page"]["entries"][0].clone();
    value["page"]["entries"][3] = context["page"]["entries"][1].clone();
    let (accepted, commit) = work.receive_work(response, None);
    assert!(accepted && !commit.unwrap().context);
    assert!(!work.live_changed_since(&front));
    drop(work.keep_latest_live(&mut front));
    assert_eq!(work.entries().last().unwrap().text, "live start already newer");
    assert_eq!((work.render_key(&user), work.render_key(&assistant)), keys);
    assert_eq!(work.completed_read_ticket(), Some(20));
    assert_eq!(work.index_ticket(), Some(20));
    assert!(!work.is_context_preview());
}

#[test]
fn context_full_failure_leaves_the_front_publication_and_allows_retry() {
    let mut front = HistoryLive::new(HistoryTarget {
        cwd: "/w".into(), session_path: "/sdk/a.jsonl".into(), session_id: "a".into(),
    }, 1, 1).unwrap();
    let root = front.begin(HistoryAction::Latest, 20).unwrap();
    let mut work = front.take_response_work();
    assert!(work.receive_work(context_page(&root), None).1.unwrap().context);
    assert!(front.adopt_context_work(20, &mut work.context_publication()));
    let next = work.load_continuation(21).unwrap();
    let mut failure = transfer_page(&next, 0, 4, 4, json!([]));
    failure.result = Err("failed fixture".into());
    assert!(matches!(work.receive_work(failure, None), (false, None)));
    drop(work.keep_latest_live(&mut front));
    assert_eq!(work.entries()[0].text, "context user");
    assert_eq!(work.error(), Some("history read failed"));
    assert!(!work.pending() && work.completed_read_ticket().is_none());
    let retry = work.begin(HistoryAction::Latest, 22).unwrap();
    assert!(retry.params.get("context").is_none());
    assert!(retry.params["transfer"]["snapshotId"].is_null());
}

#[test]
fn assistant_finals_merge_before_settlement_without_coalescing_identical_replies() {
    let mut h = HistoryLive::new(HistoryTarget {
        cwd: "/w".into(), session_path: "/sdk/a.jsonl".into(), session_id: "a".into(),
    }, 1, 1).unwrap();
    h.domain_state(1, 1, &state(0, json!([]))).unwrap();
    let mut rows = Vec::new();
    let mut replay = Vec::new();
    for (n, text) in ["A", "B", "B"].into_iter().enumerate() {
        let start = json!({"type":"message_start","message":{"role":"assistant","content":[],
            "_pionLiveMessageId":format!("live:{n}"),"_pionEntryInputId":format!("start:{n}")}});
        let end = json!({"type":"message_end","message":{"role":"assistant","content":text,
            "stopReason":"toolUse","_pionLiveMessageId":format!("live:{n}"),"_pionNativeEntryId":format!("e{n}")}});
        for mut push in [start, end] {
            h.domain_event(1, 1, &event(replay.len() as u64 + 1, push.clone())).unwrap();
            // STATE annotates both events with the persisted ID instead of the provisional token.
            let message = push["message"].as_object_mut().unwrap();
            message.remove("_pionEntryInputId");
            message.insert("_pionNativeEntryId".into(), json!(format!("e{n}")));
            replay.push(push);
        }
        rows.push(json!({"type":"message","id":format!("e{n}"),
            "message":{"role":"assistant","content":text,"stopReason":"toolUse"}}));
    }
    let keys = |h: &HistoryLive| h.entries().iter().map(|row| h.render_key(&row.id).unwrap()).collect::<Vec<_>>();
    let live = keys(&h);
    assert_eq!(live.len(), 3);
    let read = |h: &mut HistoryLive| {
        let req = h.begin(HistoryAction::Latest, 1).unwrap();
        let mut response = transfer_page(&req, 0, 3, 3, json!([]));
        response.result.as_mut().unwrap()["page"]["entries"] = json!(rows);
        assert!(h.receive_preserving(response, None));
    };
    read(&mut h);
    assert_eq!(keys(&h), live);
    let snapshot = state(7, json!(replay));
    h.domain_state(1, 1, &snapshot).unwrap();
    assert_eq!(keys(&h), live);
    assert_eq!(h.entries().iter().map(|row| row.text.as_str()).collect::<Vec<_>>(), ["A", "B", "B"]);

    // Switching back can load history before the first live snapshot.
    let mut reopened = HistoryLive::new(HistoryTarget {
        cwd: "/w".into(), session_path: "/sdk/a.jsonl".into(), session_id: "a".into(),
    }, 1, 2).unwrap();
    read(&mut reopened);
    let disk = keys(&reopened);
    assert_eq!(disk.len(), 3);
    reopened.domain_state(1, 2, &snapshot).unwrap();
    assert_eq!(keys(&reopened), disk);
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
        let before_append = h.publication_watermark();
        if history_first { assert_eq!(h.new_user_publications((0, Some(0))).collect::<Vec<_>>(), ["e0"]); }
        let append = json!({"type":"message_end","message":user(0)});
        push(&mut h, 2, append.clone());
        let key = h.render_key(&first).unwrap();
        assert_eq!(h.new_user_publications(before_append).count(), usize::from(!history_first));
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
fn reselect_rebinds_an_applied_replay_without_rebuilding_the_window() {
    let mut h = HistoryLive::new_windowed(HistoryTarget {
        cwd: "/w".into(), session_path: "/sdk/a.jsonl".into(), session_id: "a".into(),
    }, 1, 1).unwrap();
    let snapshot = state(1, json!([{"type":"message_start","message":{
        "role":"assistant","content":"draft","_pionLiveMessageId":"reply"}}]));
    h.domain_state(1, 1, &snapshot).unwrap();
    let read = h.begin(HistoryAction::Latest, 1).unwrap();
    assert!(h.receive_preserving(page(&read, 0, 1, 1, json!([])), None));
    let rows = h.entries().as_ptr();
    h.set_active(false);
    h.activate(1, 3).unwrap();
    let back = h.begin(HistoryAction::RefreshTail { entry_id: "e0".into() }, 2).unwrap();
    let mut work = h.take_response_work();
    assert_eq!(h.domain_state(1, 3, &snapshot).unwrap(), LiveOutcome::default());
    assert!(h.showing_retained_page());
    assert_eq!(h.entries().as_ptr(), rows);
    let mut receipt = page(&back, 0, 0, 1, json!([]));
    receipt.result = Ok(json!({"target":back.params["target"],"sourceRevision":"source",
        "retainedWindow":{"total":1,"leafId":"leaf"}}));
    let (accepted, commit) = work.receive_work(receipt, None);
    assert!(accepted && work.live_changed_since(&h));
    h.take_rebase_work()(&mut work, &commit.unwrap());
    drop(work.keep_latest_live(&mut h));
    assert_eq!(work.entries().as_ptr(), rows);
    assert_eq!(work.completed_read_ticket(), Some(back.ticket));
    let delta = event(2, json!({"type":"message_update","_pionLiveMessageId":"reply",
        "assistantMessageEvent":{"type":"text_delta","delta":" continued"}}));
    assert!(work.domain_event(1, 1, &delta).is_err());
    work.domain_event(1, 3, &delta).unwrap();
    assert_eq!(work.entries().last().unwrap().text, "draft continued");
}

#[test]
fn reselect_confirms_the_cached_branch_and_joins_current_live_rows() {
    let mut h = HistoryLive::new_windowed(HistoryTarget {
        cwd: "/w".into(), session_path: "/sdk/a.jsonl".into(), session_id: "a".into(),
    }, 1, 1).unwrap();
    let read = h.begin(HistoryAction::Latest, 1).unwrap();
    assert!(h.receive_preserving(page(&read, 0, 1, 1, json!([])), None));
    let key = h.render_key(&EntryId::Sdk("e0".into()));
    h.set_active(false);
    h.activate(1, 3).unwrap();
    h.domain_state(1, 3, &state(1, json!([
        {"type":"message_end","message":{"role":"assistant","content":"live final","_pionLiveMessageId":"m","_pionEntryInputId":"join"}}
    ]))).unwrap();
    let req = h.begin(HistoryAction::RefreshTail { entry_id: "e0".into() }, 2).unwrap();
    assert_eq!(req.params["liveProbes"], json!(["input:join"]));
    let mut receipt = page(&req, 0, 0, 1, json!([]));
    receipt.result = Ok(json!({"target":req.params["target"],"sourceRevision":"source",
        "retainedWindow":{"total":1,"leafId":"leaf"},"liveMatches":[{"entryId":"e0","position":0,"inputId":"join"}]}));
    assert!(h.receive_preserving(receipt, None));
    assert_eq!(h.entries().len(), 1);
    assert_eq!(h.entries()[0].text, "live final");
    assert_eq!(h.render_key(&EntryId::Sdk("e0".into())), key);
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
fn a_large_window_key_offer_yields_to_live_identity_and_rebuilds_from_full_rows() {
    let mut held = window_rows::WindowRows::default();
    let key = "a".repeat(43);
    held.accept(Arc::new(BTreeMap::from([(key.clone(), Arc::new(json!({"id":"e0"})))])));
    let mut params = json!({"windowed":true,"windowKeys":[],"liveProbes":["sdk:x"]});
    let room = request_headroom(ReadMethod::HistoryPage, &params);
    params["liveProbes"][0] = json!(format!("sdk:{}", "x".repeat(room)));
    held.offer(&mut params);
    assert_eq!(params["windowKeys"], json!([]));
    assert_eq!(request_headroom(ReadMethod::HistoryPage, &params), 1);
    let mut reply = json!({"rowKeys":[key],"page":{"entries":[{"id":"e0"}]}});
    let next = held.expand(&mut reply).unwrap().unwrap();
    held.accept(next);
    params["liveProbes"] = json!([]);
    held.offer(&mut params);
    assert_eq!(params["windowKeys"], json!([key]));
}

#[test]
fn live_probes_pack_by_wire_bytes_and_skip_only_the_oversized_id() {
    let mut h = HistoryLive::new(HistoryTarget {
        cwd: "/w".into(), session_path: "/sdk/a.jsonl".into(), session_id: "a".into(),
    }, 1, 1).unwrap();
    let events = (0..=300).map(|i| {
        let token = if i == 300 { "\n".repeat(530_000) } else { format!("{i}:{}", "界".repeat(100)) };
        json!({"type":"message_start","message":{"role":"assistant","content":"live",
            "_pionLiveMessageId":format!("m{i}"),"_pionEntryInputId":token}})
    }).collect();
    h.domain_state(1, 1, &state(1, Value::Array(events))).unwrap();
    let request = h.begin(HistoryAction::Latest, 1).unwrap();
    let probes = request.params["liveProbes"].as_array().unwrap();
    assert_eq!(probes.len(), 300);
    assert_eq!(probes[0], format!("input:299:{}", "界".repeat(100)));
    assert_eq!(h.pending_probes.as_ref().unwrap().inputs.len(), 300);
    assert!(request_headroom(request.method, &request.params) > 0);
    assert!(!h.receive_preserving(transfer_page(&request, 0, 1, 2, json!([])), None));
    let next = h.load_continuation(2).unwrap();
    assert_eq!(next.params["liveProbes"], json!([]));
}

#[test]
fn frozen_transfer_packs_remaining_probes_on_the_next_page() {
    let mut h = HistoryLive::new(HistoryTarget {
        cwd: "/w".into(), session_path: "/sdk/a.jsonl".into(), session_id: "a".into(),
    }, 1, 1).unwrap();
    let events = ["a", "b"].map(|token| json!({"type":"message_start","message":{"role":"assistant",
        "content":"live","_pionLiveMessageId":token,"_pionEntryInputId":token.repeat(600_000)}}));
    h.domain_state(1, 1, &state(1, json!(events))).unwrap();
    let mut request = h.begin(HistoryAction::Latest, 1).unwrap();
    for (i, token) in ["b", "a"].into_iter().enumerate() {
        let probes = request.params["liveProbes"].as_array().unwrap();
        assert_eq!(probes.len(), 1);
        assert_eq!(probes[0].as_str().unwrap(), format!("input:{}", token.repeat(600_000)));
        let offset = i as u64;
        assert!(!h.receive_preserving(transfer_page(&request, offset, offset + 1, 3, json!([])), None));
        request = h.load_continuation(offset + 2).unwrap();
    }
    assert_eq!(request.params["liveProbes"], json!([]));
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

    let mut h = HistoryLive::new_windowed(HistoryTarget {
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
fn ask_user_keeps_one_pair_across_tool_start_final_and_history_refresh() {
    let mut h = HistoryLive::new_windowed(HistoryTarget {
        cwd: "/w".into(), session_path: "/sdk/a.jsonl".into(), session_id: "a".into(),
    }, 1, 1).unwrap();
    h.domain_state(1, 1, &state(0, json!([]))).unwrap();
    let input = json!({"version":1,"parameters":"选哪个平台？"});
    let output = json!({"version":1,"text":"Linux\n和 macOS","omitted":false});
    let mut call = json!({"type":"toolCall","id":"q","name":"oneiron_ask_user"});
    h.domain_event(1, 1, &event(1, json!({"type":"message_end","message":{
        "role":"assistant","_pionLiveMessageId":"message","_pionEntryInputId":"input","content":[call]}}))).unwrap();
    h.domain_event(1, 1, &event(2, json!({"type":"tool_execution_start","toolCallId":"q",
        "toolName":"oneiron_ask_user","_pionToolInput":input}))).unwrap();
    let group = &h.tool_activity_groups()[0];
    let key = group.assistant_key;
    assert_eq!(group.calls[0].parameters.as_deref(), Some("选哪个平台？"));
    assert!(group.calls[0].summary.is_none());
    h.domain_event(1, 1, &event(3, json!({"type":"tool_execution_end","toolCallId":"q","toolName":"oneiron_ask_user",
        "isError":false,"_pionToolSummary":"已回答","_pionToolOutput":output}))).unwrap();
    let check = |h: &HistoryLive| {
        let [group] = h.tool_activity_groups() else { panic!("one assistant") };
        let [call] = group.calls.as_slice() else { panic!("one question") };
        assert_eq!(group.assistant_key, key);
        assert_eq!(call.parameters.as_deref(), Some("选哪个平台？"));
        assert_eq!(call.summary.as_deref(), Some("Linux\n和 macOS"));
    };
    check(&h);
    call["_pionToolInput"] = input;
    let req = h.begin(HistoryAction::Latest, 1).unwrap();
    let mut response = page(&req, 0, 2, 2, json!([{"position":0,"entryId":"a","inputId":"input"}]));
    response.result.as_mut().unwrap()["page"]["entries"] = json!([
        {"type":"message","id":"a","message":{"role":"assistant","stopReason":"toolUse","content":[call]}},
        {"type":"message","id":"r","message":{"role":"toolResult","toolCallId":"q","toolName":"oneiron_ask_user",
            "content":[],"isError":false,"_pionToolSummary":"已回答","_pionToolOutput":output}}
    ]);
    assert!(h.receive_preserving(response, None));
    check(&h);
    assert_eq!(h.tool_activity_groups()[0].calls[0].result_entry_id.as_deref(), Some("r"));
}

#[test]
fn waiting_tail_refresh_keeps_visible_keys_and_accepts_the_next_delta() {
    use pion_native_dev::agent_wire::{validate_request, AgentMode};
    let mut h = HistoryLive::new_windowed(HistoryTarget {
        cwd: "/w".into(), session_path: "/sdk/a.jsonl".into(), session_id: "a".into(),
    }, 1, 1).unwrap();
    h.domain_state(1, 1, &state(0, json!([]))).unwrap();
    let first = h.begin(HistoryAction::Latest, 1).unwrap();
    let mut initial = page(&first, 0, 2, 2, json!([]));
    let value = initial.result.as_mut().unwrap();
    value["rowKeys"] = json!(["k0", "k1"]);
    value["page"]["entries"][0]["message"] = json!({"role":"user","content":"Question"});
    assert!(h.receive_preserving(initial, None));
    let ids = [EntryId::Sdk("e0".into()), EntryId::Sdk("e1".into())];
    let keys = ids.each_ref().map(|id| h.render_key(id).unwrap());
    h.domain_event(1, 1, &event(1, json!({"type":"message_end","message":{
        "role":"assistant","_pionLiveMessageId":"last-call","_pionNativeEntryId":"e82","stopReason":"toolUse",
        "content":[{"type":"toolCall","id":"c82","name":"read"}]}}))).unwrap();
    assert!(h.needs_source_refresh());
    let req = h.begin(HistoryAction::RefreshTail { entry_id: "e0".into() }, 2).unwrap();
    assert_eq!(req.params["tailFromEntryId"], "e0");
    assert_eq!(req.params["windowKeys"], json!(["k0", "k1"]));
    assert!(validate_request(AgentMode::Interactive, req.method, &req.params).is_ok());
    // Only the newly appended tools travel on the wire. Validate the extent
    // against the first visible SDK ID after reconstructing the full page.
    let mut response = page(&req, 2, 84, 84, json!([]));
    let value = response.result.as_mut().unwrap();
    value["sourceRevision"] = json!("new");
    value["page"]["start"] = json!(0);
    value["rowKeys"] = json!((0..84).map(|i| format!("k{i}")).collect::<Vec<_>>());
    for i in (2..84).step_by(2) {
        value["page"]["entries"][i - 2]["message"] = json!({"role":"assistant","stopReason":"toolUse",
            "content":[{"type":"toolCall","id":format!("c{i}"),"name":"read"}]});
        value["page"]["entries"][i - 1]["message"] = json!({"role":"toolResult","toolCallId":format!("c{i}"),
            "toolName":"read","isError":false,"content":[]});
    }
    assert!(h.receive_preserving(response, None), "{:?}", h.error());
    assert!(!h.can_newer());
    assert_eq!(ids.each_ref().map(|id| h.render_key(id).unwrap()), keys);
    assert_eq!(h.entries().iter().filter(|row| !row.text.is_empty()).count(), 2);
    h.domain_event(1, 1, &event(2, json!({"type":"message_start","message":{
        "role":"assistant","_pionLiveMessageId":"next","content":[]}}))).unwrap();
    h.domain_event(1, 1, &event(3, json!({"type":"message_update","_pionLiveMessageId":"next",
        "assistantMessageEvent":{"type":"text_delta","delta":"First"}}))).unwrap();
    assert_eq!(h.entries().last().unwrap().text, "First");

    // The reader scrolls up. Keep both visible replies, not the newer tail.
    let last = h.render_key(&h.entries().last().unwrap().id);
    h.domain_event(1, 1, &event(4, json!({"type":"message_end","message":{
        "role":"assistant","_pionLiveMessageId":"next","_pionNativeEntryId":"e84",
        "stopReason":"stop","content":"First"}}))).unwrap();
    let req = h.begin(HistoryAction::RefreshSpan { entry_id: "e1".into(), through: "e84".into() }, 3).unwrap();
    assert_eq!(req.params["anchorEntryId"], "e1");
    assert_eq!(req.params["throughEntryId"], "e84");
    assert!(validate_request(AgentMode::Interactive, req.method, &req.params).is_ok());
    let mut response = page(&req, 84, 85, 86, json!([]));
    let value = response.result.as_mut().unwrap();
    value["sourceRevision"] = json!("manual");
    value["page"]["start"] = json!(1);
    value["rowKeys"] = json!((1..85).map(|i| format!("k{i}")).collect::<Vec<_>>());
    value["page"]["entries"][0]["message"]["content"] = json!("First");
    assert!(h.receive_preserving(response, Some("e1")), "{:?}", h.error());
    assert!(h.can_newer());
    assert_eq!(h.render_key(&ids[1]), Some(keys[1]));
    assert_eq!(h.render_key(&EntryId::Sdk("e84".into())), last);
    assert_eq!(h.entries().last().unwrap().text, "First");
}

#[test]
fn live_tools_leave_an_older_window_untouched() {
    let mut h = HistoryLive::new_windowed(HistoryTarget {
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
    let mut h = HistoryLive::new_windowed(HistoryTarget {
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
