use super::*;
const GIT_CONFLICT_TEXT_BYTES: usize = FRAME_BYTES;
#[test]
fn string_prefix_matches_serde_at_every_escape_and_utf8_boundary() {
    let text = (0u8..=127).map(char::from).collect::<String>() + "汉字🙂\u{2028}";
    let mut used = 0;
    for (offset, ch) in text.char_indices() {
        let next = serde_json::to_vec(&text[..offset + ch.len_utf8()]).unwrap().len() - 2;
        for budget in used..next { assert_eq!(json_string_prefix(&text, budget), offset); }
        used = next;
    }
    assert_eq!(json_string_prefix(&text, used), text.len());
}
#[test]
fn large_response_chunks_preserve_pending_identity_and_full_body() {
    let mut wire = Session::new(17).unwrap();
    wire.phase = Phase::Ready;
    let (id, _) = wire.request(AgentMethod::Status, Value::Null, 91).unwrap();
    let text = "正文\\\"\n🙂".repeat(800_000);
    assert!(text.len() > 8 * 1024 * 1024);
    let response = serde_json::to_string(&json!({"kind":"response","id":id,"ok":true,"value":text})).unwrap();
    let mut offset = 0;
    let mut sequence = 0;
    while offset < response.len() {
        let mut end = (offset + 100_000).min(response.len());
        while !response.is_char_boundary(end) { end -= 1; }
        let done = end == response.len();
        let chunk = serde_json::to_vec(&json!({"kind":"response-chunk","id":id,"sequence":sequence,
            "done":done,"data":&response[offset..end]})).unwrap();
        assert!(chunk.len() <= FRAME_BYTES);
        let incoming = wire.receive(&chunk).unwrap();
        if done {
            let Incoming::Response(reply) = incoming else { panic!("missing final response"); };
            assert_eq!((reply.connection_epoch, reply.id, reply.ticket), (17, id, 91));
            assert_eq!(reply.result.unwrap(), json!(text));
            assert_eq!(wire.pending_len(), 0);
        } else {
            assert_eq!(incoming, Incoming::ResponseChunk);
            assert_eq!(wire.pending_len(), 1);
        }
        offset = end; sequence += 1;
    }
}
#[test]
fn large_event_chunks_restore_clipboard_once_without_releasing_requests() {
    let mut wire = Session::new(17).unwrap();
    wire.phase = Phase::Ready;
    let (id, _) = wire.request(AgentMethod::Status, Value::Null, 91).unwrap();
    let text = "a".repeat(2 * 1024 * 1024);
    let event = json!({"kind":"event","sequence":1,"channel":"pion:native-clipboard","value":{
        "version":1,"id":"00000000-0000-4000-8000-000000000001","ownerEpoch":17,
        "documentId":"00000000-0000-4000-8000-000000000002","requestId":id,
        "contextDigest":"0".repeat(64),"textBytes":text.len(),
        "textSha256":"5256ec18f11624025905d057d6befb03d77b243511ac5f77ed5e0221ce6d84b5","text":text}});
    let encoded = serde_json::to_string(&event).unwrap();
    let mut last = None;
    for (sequence, data) in encoded.as_bytes().chunks(100_000).enumerate() {
        let done = (sequence + 1) * 100_000 >= encoded.len();
        let chunk = serde_json::to_vec(&json!({"kind":"event-chunk","eventSequence":1,
            "sequence":sequence,"done":done,"data":std::str::from_utf8(data).unwrap()})).unwrap();
        assert!(chunk.len() <= FRAME_BYTES);
        let incoming = wire.receive(&chunk).unwrap();
        assert_eq!(wire.pending_len(), 1);
        if done { last = Some(incoming); }
        else { assert_eq!(incoming, Incoming::EventChunk); assert_eq!(wire.sequence, 0); }
    }
    assert_eq!(last.unwrap(), Incoming::Event { connection_epoch:17, sequence:1,
        channel:"pion:native-clipboard".into(), value:event["value"].clone() });
    assert!(wire.event_chunks.is_empty());
    assert_eq!(wire.pending.get(&id), Some(&(AgentMethod::Status, 91)));
    assert_eq!(wire.receive(&serde_json::to_vec(&json!({"kind":"event","sequence":1,
        "channel":"pion:agent-status","value":null})).unwrap()), Err("stale event"));
}
#[test]
fn reference_paths_and_opaque_lists_follow_native_rules() {
    for path in [".git/config", "目录/带:冒号\\反斜杠\n.txt", &"长".repeat(5000)] {
        assert!(reference_path(&json!(path)));
    }
    for path in ["", "/absolute", "a/../b", "a/./b", "a//b", "a\0b"] {
        assert!(!reference_path(&json!(path)));
    }
    #[cfg(windows)]
    {
        assert!(reference_path(&json!(r"目录\正文.md")));
        for path in [r"C:\project\file", "C:relative", r"\root", r"\\server\share", r"a\..\b", r"a\\b"] {
            assert!(!reference_path(&json!(path)));
        }
    }
    let ids: Vec<String> = (0..64).map(|n| format!("reference-00000000-0000-4000-8000-{n:012x}")).collect();
    assert!(reference_ids(&json!(ids)));
    assert!(!reference_ids(&json!([ids[0], ids[0]])));
    assert!(!attachment_ids(&json!([ids[0]])));
}
#[test]
fn rewind_accepts_absolute_native_worktrees_and_session_files() {
    let (cwd, path) = if cfg!(windows) { (r"\\server\share\项目", r"D:\sdk\session.jsonl") }
        else { ("/work", "/sdk/session.jsonl") };
    let mut p = json!({"domain":"sessions","operation":"revert.status","intentRevision":2,"args":{},
        "target":{"cwd":cwd,"sessionPath":path,"sessionId":"a","selectionRevision":1}});
    assert!(validate_request(AgentMode::Interactive, AgentMethod::BusinessRequest, &p).is_ok());
    for key in ["cwd", "sessionPath"] {
        let original = p["target"][key].take();
        p["target"][key] = json!("relative");
        assert!(validate_request(AgentMode::Interactive, AgentMethod::BusinessRequest, &p).is_err());
        p["target"][key] = original;
    }
}
#[test]
fn retired_image_reply_discards_only_its_partial_body() {
    let mut wire = Session::new(17).unwrap();
    wire.phase = Phase::Ready;
    let (id, _) = wire.request(AgentMethod::Status, Value::Null, 91).unwrap();
    let (other, _) = wire.request(AgentMethod::Status, Value::Null, 92).unwrap();
    let chunk = |id| serde_json::to_vec(&json!({"kind":"response-chunk","id":id,"sequence":0,
        "done":false,"data":"{"})).unwrap();
    for id in [id, other] { assert_eq!(wire.receive(&chunk(id)).unwrap(), Incoming::ResponseChunk); }
    let failure = json!({"kind":"response","id":id,"ok":false,"error":"operation-failed"});
    let Incoming::Response(reply) = wire.receive(&serde_json::to_vec(&failure).unwrap()).unwrap() else { panic!(); };
    assert_eq!((reply.ticket, reply.result), (91, Err("operation-failed".into())));
    assert!(!wire.response_chunks.contains_key(&id));
    let success = json!({"kind":"response","id":other,"ok":true,"value":42}).to_string();
    let last = json!({"kind":"response-chunk","id":other,"sequence":1,"done":true,"data":&success[1..]});
    let Incoming::Response(reply) = wire.receive(&serde_json::to_vec(&last).unwrap()).unwrap() else { panic!(); };
    assert_eq!((reply.ticket, reply.result), (92, Ok(json!(42))));
    assert_eq!(wire.pending_len(), 0);
    assert!(wire.response_chunks.is_empty());
}

#[test]
fn malformed_chunk_sequence_finishes_only_its_original_ticket() {
    let mut wire = Session::new(17).unwrap();
    wire.phase = Phase::Ready;
    let (id, _) = wire.request(AgentMethod::Status, Value::Null, 91).unwrap();
    let (other, _) = wire.request(AgentMethod::Status, Value::Null, 92).unwrap();
    let chunk = |id, sequence| serde_json::to_vec(&json!({"kind":"response-chunk","id":id,"sequence":sequence,
        "done":false,"data":"{"})).unwrap();
    assert_eq!(wire.receive(&chunk(other + 1, 0)), Err("unknown response chunk"));
    assert_eq!(wire.receive(&chunk(id, 0)).unwrap(), Incoming::ResponseChunk);
    let Incoming::Response(reply) = wire.receive(&chunk(id, 2)).unwrap() else { panic!(); };
    assert_eq!((reply.id, reply.ticket, reply.result), (id, 91, Err("invalid-response".into())));
    assert!(wire.pending.contains_key(&other));
    assert!(wire.response_chunks.is_empty());
}
#[test]
fn display_read_is_the_ninth_readonly_method_with_exact_empty_params() {
    assert_eq!(AgentMethod::DisplayRead.name(), "display.read");
    assert_eq!(AgentMethod::DisplayCollections.name(), "display.collections");
    assert!(validate_request(AgentMode::ReadOnly, AgentMethod::DisplayCollections, &json!({"kind":"snapshot"})).is_ok());
    assert!(validate_request(AgentMode::ReadOnly, AgentMethod::DisplayCollections, &json!({"kind":"sort", "snapshotId":"00000000-0000-0000-0000-000000000000", "offset":0, "limit":64})).is_ok());
    assert!(validate_request(AgentMode::ReadOnly, AgentMethod::DisplayCollections, &json!({"kind":"snapshot", "cwd":"/x"})).is_ok());
    assert!(validate_request(AgentMode::ReadOnly, AgentMethod::DisplayRead, &json!({})).is_ok());
    for p in [Value::Null, json!([])] {
        assert!(validate_request(AgentMode::ReadOnly, AgentMethod::DisplayRead, &p).is_err());
    }
    assert!(validate_request(AgentMode::ReadOnly, AgentMethod::BusinessRequest, &json!({})).is_err());
    let mut session = Session::new_read_only(7).unwrap();
    session.hello().unwrap(); session.receive(HELLO.as_bytes()).unwrap();
    session.receive(br#"{"kind":"desktop-selected","major":1,"minor":0,"families":["agent","control"]}"#).unwrap();
    session.accept().unwrap(); session.receive(br#"{"kind":"ready","agentEnabled":false,"readOnly":true}"#).unwrap();
    let (id, _) = session.request(AgentMethod::DisplayRead, json!({}), 9).unwrap();
    let oversized = json!({"kind":"response","id":id,"ok":true,"value":{"metadata":"x".repeat(65536)}});
    assert!(matches!(session.receive(&serde_json::to_vec(&oversized).unwrap()),
        Ok(Incoming::Response(Response { result: Ok(_), .. }))));
    assert!(session.request(AgentMethod::DisplayRead, json!({}), 10).is_ok());
}
#[test]
fn creation_change_preserves_connection_epoch_and_pending_request() {
    let mut session = ready();
    session.request(AgentMethod::Status, Value::Null, 91).unwrap();
    let frame = br#"{"kind":"event","sequence":1,"channel":"pion:creation-project-changed","value":{"projectId":"movie","revision":8}}"#;
    assert_eq!(session.receive(frame).unwrap(), Incoming::Event { connection_epoch: 7, sequence: 1,
        channel: CREATION_PROJECT_CHANGED.into(), value: json!({"projectId":"movie","revision":8}) });
    assert_eq!(session.pending_len(), 1);
}
#[test]
fn display_recovery_hint_keeps_domain_bits_and_ignores_extensions() {
    for domains in 1..=255 {
        let mut session = ready();
        let frame = json!({"kind":"event","sequence":1,"channel":"pion:display-invalidated","value":{"domains":domains}});
        assert!(session.receive(&serde_json::to_vec(&frame).unwrap()).is_ok());
        assert_eq!(session.receive(&serde_json::to_vec(&frame).unwrap()).unwrap_err(), "stale event");
    }
    for value in [json!({"domains":0}), json!({"domains":256}), json!({"domains":-1}),
        json!({"domains":1.5}), json!({"domains":"1"}), json!({})] {
        let mut session = ready();
        let frame = json!({"kind":"event","sequence":1,"channel":"pion:display-invalidated","value":value});
        assert_eq!(session.receive(&serde_json::to_vec(&frame).unwrap()).unwrap_err(), "invalid display invalidation");
    }
}

#[test]
fn clipboard_binding_is_optional_explicit_exact_and_readonly_closed() {
    let mut p = json!({"target":{"cwd":"/p","sessionPath":"/s","sessionId":"s","selectionRevision":1},
        "message":" /copy ","kind":"send","mode":"build",
        "clipboard":{"ownerEpoch":7,"documentId":"11234567-89ab-4def-8123-456789abcdef","requestId":42}});
    assert!(validate_request(AgentMode::Interactive, AgentMethod::ConversationSend, &p).is_ok());
    assert!(validate_request(AgentMode::ReadOnly, AgentMethod::ConversationSend, &p).is_err());
    for message in ["/copy later", "/copy\nwrong", "copy"] {
        p["message"] = json!(message);
        assert!(validate_request(AgentMode::Interactive, AgentMethod::ConversationSend, &p).is_err());
    }
    p["message"] = json!("/copy"); p["kind"] = json!("queue");
    assert!(validate_request(AgentMode::Interactive, AgentMethod::ConversationSend, &p).is_err());
    p["kind"] = json!("send"); p["clipboard"]["current"] = json!(true);
    assert!(validate_request(AgentMode::Interactive, AgentMethod::ConversationSend, &p).is_ok());
}
#[test]
fn clipboard_ack_is_narrow_during_stopping_and_has_its_own_ticket() {
    let mut s = ready();
    let (_, _) = s.read(AgentMethod::State, Value::Null, 40).unwrap();
    s.shutdown().unwrap();
    assert!(s.read(AgentMethod::State, Value::Null, 41).is_err());
    let ack = json!({"version":1,"id":"01234567-89ab-4def-8123-456789abcdef","ownerEpoch":7,
        "documentId":"11234567-89ab-4def-8123-456789abcdef","requestId":40,"contextDigest":"0".repeat(64),
        "textBytes":3,"textSha256":"0".repeat(64),"outcome":"not-dispatched"});
    assert!(validate_request(AgentMode::ReadOnly, AgentMethod::ClipboardAck, &ack).is_err());
    let (id, _) = s.read(AgentMethod::ClipboardAck, ack, 42).unwrap();
    let incoming = s.receive(&serde_json::to_vec(&json!({"kind":"response","id":id,"ok":true,"value":{"acknowledged":true}})).unwrap()).unwrap();
    assert!(matches!(incoming, Incoming::Response(Response { ticket:42, method:AgentMethod::ClipboardAck, .. })));
    assert_eq!(s.pending_len(), 1);
    assert!(channel_allowed("pion:native-clipboard"));
    let mut s = ready();
    assert!(s.receive(br#"{"kind":"event","sequence":1,"channel":"pion:native-clipboard","value":{"current":true}}"#).is_err());
}
fn ready() -> Session {
    let mut s = Session::new(7).unwrap(); s.hello().unwrap();
    s.receive(HELLO.as_bytes()).unwrap();
    s.receive(br#"{"kind":"desktop-selected","major":1,"minor":0,"families":["agent","control"]}"#).unwrap();
    s.accept().unwrap(); s.receive(br#"{"kind":"ready","agentEnabled":true}"#).unwrap(); s
}
fn business_cases() -> Vec<(AgentMethod, Value)> {
    vec![(AgentMethod::Start,json!({"cwd":"/project"})),(AgentMethod::Stop,Value::Null),
        (AgentMethod::Send,json!({"message":"hello🙂"})),(AgentMethod::Abort,Value::Null),
        (AgentMethod::SwitchSession,json!({"sessionPath":"/project/session.jsonl"})),(AgentMethod::NewSession,Value::Null),
        (AgentMethod::TrustGet,json!({"cwd":"/project"})),(AgentMethod::TrustSet,json!({"cwd":"/project","trusted":null})),
        (AgentMethod::PolicyGet,json!({"cwd":"/project"})),(AgentMethod::PolicySet,json!({"cwd":"/project","updates":{"write":"deny"}})),
        (AgentMethod::PermissionResolve,json!({"requestId":"actual-id","resolution":"allow-once"})),
        (AgentMethod::QuestionResolve,json!({"requestId":"actual-id","response":{"value":""}})),
        (AgentMethod::CapabilityGet,Value::Null),(AgentMethod::CapabilityUpdate,json!({"expectedRevision":0,
            "catalogueRevision":"actual-revision","change":{"type":"toggle","id":"tool:read","enabled":false}}))]
}
mod business;
mod conversation;
#[test]
fn many_complete_frames_share_a_read_without_a_batch_count_gate() {
    let frame = encode(&json!({"value":1})).unwrap();
    let bytes = frame.repeat(300);
    let mut decoder = FrameDecoder::default();
    assert_eq!(decoder.push(&bytes).unwrap().len(), 300);
    decoder.finish().unwrap();
    let mut decoder = FrameDecoder::default();
    assert_eq!(decoder.push(&((FRAME_BYTES as u32 + 1).to_be_bytes())), Err("frame budget"));
}
#[test]
fn split_frames_and_nested_duplicate_keys() {
    let frame = encode(&json!({"text":"中文🙂"})).unwrap();
    let mut decoder = FrameDecoder::default(); let mut frames = Vec::new();
    for byte in frame { frames.extend(decoder.push(&[byte]).unwrap()); }
    assert_eq!(frames.len(), 1); decoder.finish().unwrap();
    assert!(parse_json(br#"{"value":{"x":1,"\u0078":2}}"#).is_err());
    assert!(parse_json(br#"{"cost":0.25}"#).is_ok());
    let mut truncated = FrameDecoder::default(); truncated.push(&[0,0]).unwrap(); assert!(truncated.finish().is_err());
}
#[test]
fn history_requests_are_strict_and_capture_the_original_ticket() {
    let mut s = ready();
    let p = json!({"target":{"cwd":"/fixture","sessionPath":"/private/session.jsonl","sessionId":"actual-id",
        "selectionRevision":2},"before":null,"limit":40,"sourceRevision":null});
    let (id, _) = s.read(ReadMethod::HistoryPage, p.clone(), 91).unwrap();
    let payload = json!({"sourceRevision":"actual-byte-snapshot","page":{"entries":[{"content":"中文🙂"}]}});
    let Incoming::Response(response) = s.receive(&serde_json::to_vec(&json!({"kind":"response","id":id,
        "ok":true,"value":payload})).unwrap()).unwrap() else { panic!() };
    assert_eq!((response.ticket, response.method, response.result), (91, ReadMethod::HistoryPage, Ok(payload)));
    let mut bad = p.clone(); bad["limit"] = json!(201);
    assert!(s.read(ReadMethod::HistoryPage, bad, 92).is_ok());
    let mut bad = p; bad["target"]["selectionRevision"] = json!(0);
    assert!(s.read(ReadMethod::HistoryPage, bad, 92).is_err());
    assert!(s.read(ReadMethod::HistoryIndex, Value::Null, 92).is_err());
}
#[test]
fn future_messages_bad_events_and_extensions_keep_original_pending() {
    let mut s=ready();
    for ticket in 1..=100 {s.read(ReadMethod::Status,Value::Null,ticket).unwrap();}
    for frame in [json!({"kind":"response","id":9000,"ok":true,"value":null}),
        json!({"kind":"future","extension":true}),
        json!({"kind":"event","sequence":1,"channel":"future","value":{}}),
        json!({"kind":"event","sequence":2,"channel":"pion:display-invalidated","value":{"domains":0}})] {
        assert!(s.receive(&serde_json::to_vec(&frame).unwrap()).is_err());
        assert!(s.accepting_messages());assert_eq!(s.pending_len(),100);
    }
    let frame=json!({"kind":"event","sequence":3,"channel":"pion:display-invalidated","value":{"domains":127,"future":true},"future":true});
    assert!(s.receive(&serde_json::to_vec(&frame).unwrap()).is_ok());
    assert_eq!(s.pending_len(),100);
    let frame=json!({"kind":"response","id":1,"ok":"bad","future":true});
    assert!(matches!(s.receive(&serde_json::to_vec(&frame).unwrap()),
        Ok(Incoming::Response(Response {ticket:1,result:Err(_),..}))));
    assert_eq!(s.pending_len(),99);
}
#[test]
fn handshake_extensions_and_payload_utf8_errors_are_local() {
    let mut s=Session::new(7).unwrap();let hello=s.hello().unwrap();
    let mut value=parse_json(&hello[4..]).unwrap();value["future"]=json!(true);
    assert_eq!(s.receive(&serde_json::to_vec(&value).unwrap()).unwrap(),Incoming::Hello);
    s.receive(br#"{"kind":"desktop-selected","major":1,"minor":0,"families":["agent","control"],"future":1}"#).unwrap();
    s.accept().unwrap();s.receive(br#"{"kind":"ready","agentEnabled":true,"future":1}"#).unwrap();
    let mut decoder=FrameDecoder::default();
    let frames=decoder.push(&[0,0,0,1,255]).unwrap();
    assert!(s.receive(&frames[0]).is_err());assert!(s.accepting_messages());
    assert!(decoder.finish().is_ok());
}
#[test]
fn success_requires_an_explicit_value_even_when_null_is_valid() {
    let mut s = ready();
    let (id, _) = s.read(ReadMethod::State, Value::Null, 1).unwrap();
    let reply = |value: Value| serde_json::to_vec(&value).unwrap();
    assert!(matches!(s.receive(&reply(json!({"kind":"response","id":id,"ok":true,"value":null}))),
        Ok(Incoming::Response(Response { result: Ok(Value::Null), .. }))));
    let (id, _) = s.read(ReadMethod::State, Value::Null, 2).unwrap();
    assert!(matches!(s.receive(&reply(json!({"kind":"response","id":id,"ok":true}))),
        Ok(Incoming::Response(Response { result: Err(error), .. })) if error == "invalid-response"));
    assert_eq!(s.receive(&reply(json!({"kind":"response","id":id,"ok":true,"value":null}))), Err("stale response"));
    let (next, _) = s.read(ReadMethod::State, Value::Null, 3).unwrap();
    assert!(matches!(s.receive(&reply(json!({"kind":"response","id":next,"ok":true,"value":null,"extra":true}))),
        Ok(Incoming::Response(Response { ticket:3, result: Ok(Value::Null), .. }))));
}
#[test]
fn browser_history_index_and_anchor_refresh_fixtures_reach_wire_encoding() {
    let target = json!({"cwd":"/fixture","sessionPath":"/private/session.jsonl",
        "sessionId":"actual-id","selectionRevision":2});
    // Match HistoryBrowser::begin Index first/continued and Refresh, including
    // the live probes attached before admission. Keep the legacy index shape.
    let fixtures = [
        (ReadMethod::HistoryIndex, json!({"target":target,"sourceRevision":"snapshot","cursor":0,"limit":4096})),
        (ReadMethod::HistoryIndex, json!({"target":target,"sourceRevision":"snapshot","cursor":0,
            "snapshotId":"history-11111111-1111-4111-8111-111111111111"})),
        (ReadMethod::HistoryIndex, json!({"target":target,"sourceRevision":"snapshot","cursor":4096,"limit":4096})),
        (ReadMethod::HistoryIndex, json!({"target":target,"sourceRevision":null,"cursor":0,"limit":4096})),
        (ReadMethod::HistoryIndex, json!({"target":target,"sourceRevision":null})),
        (ReadMethod::HistoryIndex, json!({"target":target,"sourceRevision":"snapshot"})),
        (ReadMethod::HistoryIndex, json!({"target":target,"sourceRevision":"snapshot","cursor":SAFE_INTEGER})),
        (ReadMethod::HistoryIndex, json!({"target":target,"sourceRevision":null,"limit":1})),
        (ReadMethod::HistoryPage, json!({"target":target,"sourceRevision":null,"before":null,"limit":80,
            "anchorEntryId":"user-entry"})),
        (ReadMethod::HistoryPage, json!({"target":target,"sourceRevision":null,"before":null,"limit":80,
            "anchorEntryId":"user-entry","liveProbes":["sdk:user-entry","input:pending-input"]})),
        (ReadMethod::HistoryPage, json!({"target":target,"sourceRevision":"snapshot","before":SAFE_INTEGER,"limit":200,
            "liveProbes":[]})),
    ];
    for (method, params) in fixtures {
        for mode in [AgentMode::ReadOnly, AgentMode::Interactive] {
            assert!(validate_request(mode, method, &params).is_ok(), "{method:?}: {params}");
        }
        let mut session = ready();
        let (_, frame) = session.read(method, params.clone(), 91).unwrap();
        let request = parse_json(&frame[4..]).unwrap();
        assert_eq!(request["params"], params);
        assert_eq!(request["method"], method.name());
    }
}
#[test]
fn history_optional_fields_follow_shared_schema_and_reject_illegal_combinations() {
    let target = json!({"cwd":"/fixture","sessionPath":"/private/session.jsonl",
        "sessionId":"actual-id","selectionRevision":2});
    let index = json!({"target":target,"sourceRevision":null,"cursor":0,"limit":4096});
    let refresh = json!({"target":target,"sourceRevision":null,"before":null,"limit":80,
        "anchorEntryId":"user-entry","liveProbes":["sdk:user-entry","input:pending-input"]});
    for (method, base, key, value) in [
        (ReadMethod::HistoryIndex, &index, "cursor", json!(1)),
        (ReadMethod::HistoryIndex, &index, "cursor", json!(-1)),
        (ReadMethod::HistoryIndex, &index, "cursor", json!(0.5)),
        (ReadMethod::HistoryIndex, &index, "cursor", json!(SAFE_INTEGER + 1)),
        (ReadMethod::HistoryIndex, &index, "cursor", Value::Null),
        (ReadMethod::HistoryIndex, &index, "limit", json!(0)),
        (ReadMethod::HistoryIndex, &index, "limit", Value::Null),
        (ReadMethod::HistoryIndex, &index, "sourceRevision", json!("")),
        (ReadMethod::HistoryIndex, &index, "snapshotId", json!("history-11111111-1111-4111-8111-111111111111")),
        (ReadMethod::HistoryIndex, &index, "snapshotId", Value::Null),
        (ReadMethod::HistoryPage, &refresh, "limit", json!(0)),
        (ReadMethod::HistoryPage, &refresh, "before", json!(1)),
        (ReadMethod::HistoryPage, &refresh, "sourceRevision", json!("snapshot")),
        (ReadMethod::HistoryPage, &refresh, "anchorEntryId", Value::Null),
        (ReadMethod::HistoryPage, &refresh, "anchorEntryId", json!("")),
        (ReadMethod::HistoryPage, &refresh, "anchorEntryId", json!("bad\0id")),
        (ReadMethod::HistoryPage, &refresh, "liveProbes", json!(["sdk:same","sdk:same"])),
        (ReadMethod::HistoryPage, &refresh, "liveProbes", json!(["sdk:"])),
        (ReadMethod::HistoryPage, &refresh, "liveProbes", json!(["unknown:id"])),
        (ReadMethod::HistoryPage, &refresh, "liveProbes", json!(["input:bad\0id"])),
        (ReadMethod::HistoryPage, &refresh, "liveProbes", Value::Null),
    ] {
        let mut params = base.clone(); params[key] = value;
        assert!(validate_request(AgentMode::Interactive, method, &params).is_err(), "{method:?}: {params}");
    }
    let mut cached = refresh.clone();
    cached["windowed"] = json!(true);
    cached["cachedRevision"] = json!("branch");
    assert!(validate_request(AgentMode::Interactive, ReadMethod::HistoryPage, &cached).is_ok());
    for (key, value) in [("windowed", json!(false)), ("cachedRevision", json!("")),
        ("windowPreview", json!(true)), ("before", json!(20)), ("sourceRevision", json!("branch"))] {
        let mut bad = cached.clone();
        bad[key] = value;
        assert!(validate_request(AgentMode::Interactive, ReadMethod::HistoryPage, &bad).is_err());
    }
    let mut max_anchor = refresh.clone(); max_anchor["anchorEntryId"] = json!("🙂".repeat(256));
    assert!(validate_request(AgentMode::Interactive, ReadMethod::HistoryPage, &max_anchor).is_ok());
    for probes in [
        json!((0..257).map(|n| format!("sdk:{n}")).collect::<Vec<_>>()),
        json!([format!("input:{}", "🙂".repeat(257))]),
        json!((0..64).map(|n| format!("sdk:{n}{}", "x".repeat(500))).collect::<Vec<_>>()),
    ] {
        let mut params = refresh.clone(); params["liveProbes"] = probes;
        assert!(validate_request(AgentMode::Interactive, ReadMethod::HistoryPage, &params).is_ok());
    }
    for (method, mut params) in [(ReadMethod::HistoryIndex, index), (ReadMethod::HistoryPage, refresh)] {
        params.as_object_mut().unwrap().remove("sourceRevision");
        assert!(validate_request(AgentMode::Interactive, method, &params).is_err());
    }
}
#[test]
fn request_validators_admit_values_past_all_former_soft_quotas() {
    let target = json!({"cwd":format!("/{}", "界".repeat(5000)),
        "sessionPath":format!("/{}", "s".repeat(5000)),"sessionId":"🙂".repeat(600),"selectionRevision":1});
    let validate = |method, p: Value| {
        assert!(validate_request(AgentMode::Interactive, method, &p).is_ok(), "{method:?}");
        assert!(validate_request(AgentMode::ReadOnly, method, &p).is_err(), "{method:?}");
    };
    validate(AgentMethod::ConversationSend, json!({"target":target,"message":"正文\0🙂".repeat(15000),
        "kind":"send","mode":"build","extension":true}));
    validate(AgentMethod::QuestionResolve, json!({"requestId":"r".repeat(1024),
        "response":{"value":"正文\0🙂".repeat(15000),"extension":true}}));
    validate(AgentMethod::ReferencesList, json!({"target":target,"query":"查找\0\n🙂".repeat(300),"limit":10000}));
    validate(AgentMethod::AttachmentsPrepare, json!({"target":target,"path":format!("/{}\n.png", "图".repeat(5000))}));
    validate(AgentMethod::ReadingSet, json!({"target":{"cwd":target["cwd"],"sessionPath":target["sessionPath"],"selectionRevision":1},
        "position":{"entryId":"u".repeat(2000),"offset":50_000_000.,"follow":false}}));
    assert!(validate_request(AgentMode::ReadOnly, AgentMethod::DisplayCollections,
        &json!({"kind":"sort","snapshotId":"00000000-0000-0000-0000-000000000000","offset":0,"limit":10000})).is_ok());
    for method in [AgentMethod::HistoryPage, AgentMethod::HistoryIndex] {
        let mut p = json!({"target":target,"sourceRevision":null,"limit":10000,"extension":true});
        if method == AgentMethod::HistoryPage {
            p["before"] = Value::Null;
            p["anchorEntryId"] = json!("锚".repeat(2000));
            p["liveProbes"] = json!((0..300).map(|i| format!("sdk:{i}{}", "🙂".repeat(600))).collect::<Vec<_>>());
        }
        assert!(validate_request(AgentMode::ReadOnly, method, &p).is_ok(), "{method:?}");
    }
    validate(AgentMethod::BusinessRequest, json!({"domain":"git","operation":"history","target":target,
        "intentRevision":1,"args":{"cursor":{"revision":"a".repeat(64),"offset":3_000_000_000u64}}}));
    validate(AgentMethod::BusinessRequest, json!({"domain":"models","operation":format!("a{}", "b".repeat(100)),
        "target":null,"intentRevision":1,"args":{"temperature":0.5,"offset":-1}}));
    validate(AgentMethod::BusinessRequest, json!({"domain":"workflows","operation":"verification.policy.set","target":target,
        "intentRevision":1,"args":{"confirmedCwd":target["cwd"],"maxRepairAttempts":1000}}));
    assert!(GeneratedImageBinding::new(None, &"c".repeat(1000), &"r".repeat(1000)).is_some());
    for resolution in ["deny", "allow-once", "allow-session", "allow-project"] {
        validate(AgentMethod::PermissionResolve, json!({"requestId":"r","resolution":resolution,"extension":true}));
    }
    assert!(validate_request(AgentMode::Interactive, AgentMethod::PermissionResolve,
        &json!({"requestId":"r","resolution":"grant"})).is_err());
}
#[test]
fn requests_capture_ticket_and_retirement_keeps_unknown_pending() {
    let mut s = ready(); let (request_id, _) = s.read(ReadMethod::Entries, Value::Null, 23).unwrap();
    let reply = json!({"kind":"response","id":request_id,"ok":true,"value":[]});
    let Incoming::Response(response) = s.receive(&serde_json::to_vec(&reply).unwrap()).unwrap() else { panic!() };
    assert_eq!((response.connection_epoch,response.ticket),(7,23));
    s.read(ReadMethod::State, Value::Null, 24).unwrap(); s.retire(); assert_eq!(s.pending_len(),1);
    assert!(s.read(ReadMethod::State,Value::Null,25).is_err());
}
#[test]
fn explicit_read_only_mode_refuses_legacy_ready() {
    let mut s=Session::new_read_only(1).unwrap(); s.hello().unwrap();
    s.receive(HELLO.as_bytes()).unwrap();
    s.receive(br#"{"kind":"desktop-selected","major":1,"minor":0,"families":["agent","control"]}"#).unwrap();
    s.accept().unwrap();
    assert!(s.receive(br#"{"kind":"ready","agentEnabled":true}"#).is_err());
}
#[test]
fn shutdown_accepts_already_queued_responses_and_events_without_new_admission() {
    let mut s=ready(); let (id,_)=s.read(ReadMethod::Status,Value::Null,3).unwrap(); s.shutdown().unwrap();
    assert!(s.read(ReadMethod::State,Value::Null,4).is_err());
    s.receive(&serde_json::to_vec(&json!({"kind":"response","id":id,"ok":true,"value":null})).unwrap()).unwrap();
    s.receive(br#"{"kind":"event","sequence":1,"channel":"pion:agent-status","value":{}}"#).unwrap();
    assert_eq!(s.receive(br#"{"kind":"stopped"}"#).unwrap(),Incoming::Stopped);
    assert_eq!(s.pending_len(),0);
}
#[test]
fn early_ready_retires_but_sequence_gaps_keep_the_connection_ready() {
    let mut s = Session::new(1).unwrap(); s.hello().unwrap();
    assert!(s.receive(br#"{"kind":"ready","agentEnabled":true}"#).is_err());
    let mut s = ready();
    assert!(s.receive(br#"{"kind":"event","sequence":2,"channel":"pion:agent-state","value":{}}"#).is_ok());
    assert!(s.read(ReadMethod::State,Value::Null,1).is_ok());
}
