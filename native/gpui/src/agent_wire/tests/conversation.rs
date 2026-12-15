use super::*;

#[test]
fn interactive_methods_are_strict_and_read_only_admission_is_unchanged() {
    let mut interactive=ready();
    let mut readonly=Session::new_read_only(8).unwrap();readonly.hello().unwrap();
    readonly.receive(HELLO.as_bytes()).unwrap();
    readonly.receive(br#"{"kind":"desktop-selected","major":1,"minor":0,"families":["agent","control"]}"#).unwrap();
    readonly.accept().unwrap();readonly.receive(br#"{"kind":"ready","agentEnabled":false,"readOnly":true}"#).unwrap();
    for (index,(method,params)) in business_cases().into_iter().enumerate() {
        let ticket=index as u64+1;
        assert!(readonly.request(method,params.clone(),ticket).is_err());
        assert!(interactive.request(method,params.clone(),ticket).is_ok(),"{method:?}");
        let bad=if let Value::Object(mut map)=params.clone() {map.insert("extra".into(),Value::Null);Value::Object(map)} else {json!({})};
        assert_eq!(validate_request(AgentMode::Interactive,method,&bad).is_ok(), params.is_object(), "{method:?}");
    }
    assert_eq!(readonly.pending_len(),0);
    assert!(readonly.read(ReadMethod::Status,Value::Null,99).is_ok());
}
#[test]
fn interactive_parameter_limits_follow_utf16_and_closed_nested_schemas() {
    let validate=|method,p|validate_request(AgentMode::Interactive,method,&p);
    assert!(validate(AgentMethod::Send,json!({"message":"🙂".repeat(6001)})).is_ok());
    assert!(validate(AgentMethod::Send,json!({"message":"bad\u{0000}text"})).is_ok());
    assert!(validate(AgentMethod::PolicySet,json!({"cwd":"/p","updates":{"unknown":"allow"}})).is_err());
    assert!(validate(AgentMethod::PermissionResolve,json!({"requestId":"r","resolution":"always"})).is_err());
    assert!(validate(AgentMethod::QuestionResolve,json!({"requestId":"r","response":{"confirmed":true,"cancelled":true}})).is_ok());
    assert!(validate(AgentMethod::QuestionResolve,json!({"requestId":"r","response":{"customAnswer":"  "}})).is_err());
    let answer = "🙂".repeat(6000);
    for field in ["value", "customAnswer"] {
        let question = |text: &str| json!({"requestId":"r","response":{(field):text}});
        assert_eq!(validate(AgentMethod::QuestionResolve, question(&answer)), Ok(()), "{field}: 12000 UTF-16 units");
        assert_eq!(validate(AgentMethod::QuestionResolve, question(&format!("{answer}x"))),
            Ok(()), "{field}: formerly capped at 12000 UTF-16 units");
    }
    assert!(validate(AgentMethod::CapabilityUpdate,json!({"expectedRevision":9007199254740992u64,
        "catalogueRevision":"r","change":{"type":"preset","preset":"standard"}})).is_err());
    let mut s=Session::new_interactive(3).unwrap();s.hello().unwrap();s.receive(HELLO.as_bytes()).unwrap();
    s.receive(br#"{"kind":"desktop-selected","major":1,"minor":0,"families":["agent","control"]}"#).unwrap();s.accept().unwrap();
    assert!(s.receive(br#"{"kind":"ready","agentEnabled":false,"readOnly":true}"#).is_err());
}
#[test]
fn long_interactive_text_respects_chunk_and_frame_byte_budgets() {
    let mut s = ready();
    let method = AgentMethod::Send;
    let send = |message: &str| json!({"message":message});
    let overhead = serde_json::to_vec(&json!({"kind":"request","id":1,"method":method.name(),"params":send("")})).unwrap().len();
    let message = format!("{}🙂", "x".repeat(FRAME_BYTES - overhead - '🙂'.len_utf8()));
    let over_frame = send(&format!("{message}x"));
    assert_eq!(validate_request(AgentMode::Interactive, method, &over_frame), Ok(()));
    assert_eq!(s.request(method, over_frame, 1), Err("frame budget"));
    let (id, frame) = s.request(method, send(&message), 1).unwrap();
    assert_eq!(id, 1);
    assert_eq!(frame.len(), FRAME_BYTES + 4);
    assert!(parse_json(&frame[4..]).unwrap()["params"]["message"].as_str() == Some(message.as_str()),
        "the frame must preserve the whole message");

    let method = AgentMethod::TextAppend;
    let append = |text: &str| json!({"target":{"cwd":"/p","sessionPath":null,"sessionId":null,"selectionRevision":1},
        "id":"text-11111111-1111-4111-8111-111111111111","sequence":0,"text":text});
    let chunk = "🙂".repeat(8192); // Exactly 32 KiB of UTF-8, before the envelope.
    assert!(s.request(method, append(&format!("{chunk}x")), 2).is_ok());
    let (_, frame) = s.request(method, append(&chunk), 2).unwrap();
    assert_eq!(parse_json(&frame[4..]).unwrap()["params"], append(&chunk));
}
#[test]
fn conversation_start_admits_only_explicit_draft_mode_and_preserves_the_reply() {
    let method = AgentMethod::ConversationStart;
    let target = json!({"cwd":"/p","sessionPath":null,"sessionId":null,"selectionRevision":1});
    let mut wire = ready();
    for mode in ["build", "plan"] {
        let params = json!({"target":target,"mode":mode});
        assert_eq!(validate_request(AgentMode::ReadOnly, method, &params), Err("read-only method rejected"));
        let (id, bytes) = wire.request(method, params.clone(), 7).unwrap();
        assert_eq!(parse_json(&bytes[4..]).unwrap(), json!({"kind":"request","id":id,"method":"conversation.start","params":params}));
        let value = json!({"phase":"accepted","target":target,"info":{
            "sessionId":"new","isStreaming":false,"messageCount":0
        }});
        let response = json!({"kind":"response","id":id,"ok":true,"value":value});
        let Incoming::Response(reply) = wire.receive(&serde_json::to_vec(&response).unwrap()).unwrap() else {
            panic!("expected conversation.start response");
        };
        assert_eq!((reply.method, reply.ticket, reply.result), (method, 7, Ok(value)));
    }
    let saved = json!({"cwd":"/p","sessionPath":"/s","sessionId":"s","selectionRevision":1});
    for bad in [json!({"target":target}), json!({"target":target,"mode":"auto"}),
        json!({"target":saved,"mode":"plan"}),
        json!({"target":{"cwd":"/p","sessionPath":null,"sessionId":"s","selectionRevision":1},"mode":"build"})] {
        assert!(validate_request(AgentMode::Interactive, method, &bad).is_err(), "accepted {bad}");
    }
}
#[test]
fn conversation_resume_requires_exact_existing_target_and_interactive_mode() {
    let method = AgentMethod::ConversationResume;
    let p = json!({"target":{"cwd":"/p","sessionPath":"/p/./s","sessionId":"s","selectionRevision":1}});
    assert_eq!(method.name(), "conversation.resume");
    let validate = |p: &Value| validate_request(AgentMode::Interactive, method, p);
    assert!(validate(&p).is_ok());
    assert_eq!(validate_request(AgentMode::ReadOnly, method, &p), Err("read-only method rejected"));
    assert!(validate(&p["target"]).is_err());
    let mut extra = p.clone();
    extra["viewEpoch"] = json!(1);
    assert!(validate(&extra).is_ok());
    let mut extra = p.clone();
    extra["target"]["mode"] = json!("build");
    assert!(validate(&extra).is_ok());
    for (key, value) in [("sessionPath", Value::Null), ("sessionId", Value::Null),
        ("sessionId", json!("")), ("selectionRevision", json!(0))] {
        let mut bad = p.clone();
        bad["target"][key] = value;
        assert!(validate(&bad).is_err(), "accepted invalid {key}");
    }
    let mut fresh = p;
    fresh["target"]["sessionPath"] = Value::Null;
    fresh["target"]["sessionId"] = Value::Null;
    assert!(validate(&fresh).is_err());
}
#[test]
fn remote_preview_requires_exact_interactive_target_and_http_url() {
    let p = json!({"target":{"cwd":"/p","sessionPath":"/s","sessionId":"s","selectionRevision":1},
        "url":"https://example.test/a.png"});
    assert!(validate_request(AgentMode::Interactive, AgentMethod::RemotePreview, &p).is_ok());
    assert!(validate_request(AgentMode::ReadOnly, AgentMethod::RemotePreview, &p).is_err());
    for url in ["file:///tmp/a.png", "data:image/png;base64,AAAA"] {
        let mut bad = p.clone(); bad["url"] = json!(url);
        assert!(validate_request(AgentMode::Interactive, AgentMethod::RemotePreview, &bad).is_err());
    }
    let mut bad = p.clone(); bad["projectPath"] = json!("/tmp/a");
    assert!(validate_request(AgentMode::Interactive, AgentMethod::RemotePreview, &bad).is_ok());
    let mut bad = p; bad["target"]["sessionId"] = Value::Null;
    assert!(validate_request(AgentMode::Interactive, AgentMethod::RemotePreview, &bad).is_err());
}
#[test]
fn remote_open_uses_its_own_typed_method_and_exact_target() {
    let p = json!({"target":{"cwd":"/p","sessionPath":"/s","sessionId":"s","selectionRevision":1},
        "url":"https://example.test/page"});
    assert_eq!(AgentMethod::RemoteOpen.name(), "resources.open");
    assert!(validate_request(AgentMode::Interactive, AgentMethod::RemoteOpen, &p).is_ok());
    assert!(validate_request(AgentMode::ReadOnly, AgentMethod::RemoteOpen, &p).is_err());
    let mut credentials = p.clone(); credentials["url"] = json!("https://name:secret@host/page");
    assert!(validate_request(AgentMode::Interactive, AgentMethod::RemoteOpen, &credentials).is_ok());
    let mut bad = p; bad["target"]["sessionId"] = Value::Null;
    assert!(validate_request(AgentMode::Interactive, AgentMethod::RemoteOpen, &bad).is_err());
}
#[test]
fn generated_images_require_real_target_and_opaque_id_and_interactive_mode() {
    let target = json!({"cwd":"/p","sessionPath":"/s","sessionId":"s","selectionRevision":1});
    for method in [AgentMethod::GeneratedList, AgentMethod::GeneratedPreview, AgentMethod::GeneratedReference] {
        let mut p = json!({"target":target});
        if method != AgentMethod::GeneratedList { p["id"] = json!("12345678-1234-4234-8234-123456789abc"); }
        assert!(validate_request(AgentMode::Interactive, method, &p).is_ok());
        assert!(validate_request(AgentMode::ReadOnly, method, &p).is_err());
        let mut extra = p.clone(); extra["path"] = json!("out.png");
        assert!(validate_request(AgentMode::Interactive, method, &extra).is_ok());
        p["target"]["sessionPath"] = Value::Null; p["target"]["sessionId"] = Value::Null;
        assert!(validate_request(AgentMode::Interactive, method, &p).is_err());
    }
    assert!(!generated_image_id("out.png")); assert!(!generated_image_id("12345678-1234-1234-8234-123456789abc"));
}
#[test]
fn generated_tool_bindings_are_exact_and_only_supported_by_list_and_preview() {
    let target = json!({"cwd":"/p","sessionPath":"/s","sessionId":"s","selectionRevision":1});
    let id = "12345678-1234-4234-8234-123456789abc";
    let binding = json!({"toolCallId":"call","resultEntryId":"result","assistantEntryId":"assistant"});
    let partial = json!({"toolCallId":"call","resultEntryId":"result"});
    let validate = |method, p: &Value| validate_request(AgentMode::Interactive, method, p);
    for method in [AgentMethod::GeneratedList, AgentMethod::GeneratedPreview] {
        let mut p = json!({"target":target,"binding":binding});
        if method == AgentMethod::GeneratedPreview { p["id"] = json!(id); }
        assert!(validate(method, &p).is_ok());
        assert!(validate_request(AgentMode::ReadOnly, method, &p).is_err());
        p["binding"] = partial.clone();
        assert!(validate(method, &p).is_ok());
        for bad in [Value::Null, json!({"toolCallId":"call"}),
            json!({"toolCallId":"call","resultEntryId":"result","assistantEntryId":null}),
            json!({"toolCallId":"call","resultEntryId":"result","assistantEntryId":"result"}),
            json!({"toolCallId":"call","resultEntryId":"result","source":{}}),
            json!({"toolCallId":"with space","resultEntryId":"result"}),
            json!({"toolCallId":"call","resultEntryId":"é"})] {
            p["binding"] = bad;
            assert!(validate(method, &p).is_err());
        }
    }
    assert!(validate(AgentMethod::GeneratedReference, &json!({"target":target,"id":id,"binding":binding})).is_err());
}
#[test]
fn reading_metadata_budget_schema_and_readonly_gate_are_closed() {
    let get = json!({"target":{"cwd":"/p","sessionPath":"/s","selectionRevision":1}});
    let mut set = get.clone();
    set["position"] = json!({"entryId":"user-1","offset":10_000_000.,"follow":false});
    assert!(validate_request(AgentMode::Interactive, AgentMethod::ReadingGet, &get).is_ok());
    assert!(validate_request(AgentMode::Interactive, AgentMethod::ReadingSet, &set).is_ok());
    for (method, params) in [(AgentMethod::ReadingGet, &get), (AgentMethod::ReadingSet, &set)] {
        assert!(validate_request(AgentMode::ReadOnly, method, params).is_err());
    }
    for offset in [10_000_001., -10_000_001., -0.] {
        let mut bad = set.clone(); bad["position"]["offset"] = json!(offset);
        assert_eq!(validate_request(AgentMode::Interactive, AgentMethod::ReadingSet, &bad).is_ok(), offset != 0.);
    }
    let mut bad = set.clone(); bad["position"]["entryId"] = json!("🙂".repeat(257));
    assert!(validate_request(AgentMode::Interactive, AgentMethod::ReadingSet, &bad).is_ok());
    let mut bad = set.clone(); bad["position"]["entryId"] = Value::Null;
    assert!(validate_request(AgentMode::Interactive, AgentMethod::ReadingSet, &bad).is_err());
    bad["position"]["follow"] = json!(true);
    assert!(validate_request(AgentMode::Interactive, AgentMethod::ReadingSet, &bad).is_ok());
    bad["position"]["body"] = json!("excluded");
    assert!(validate_request(AgentMode::Interactive, AgentMethod::ReadingSet, &bad).is_ok());
    let mut bad = get; bad["target"]["selectionRevision"] = json!(0);
    assert!(validate_request(AgentMode::Interactive, AgentMethod::ReadingGet, &bad).is_err());
}
#[test]
fn conversation_send_and_queue_keep_explicit_build_and_plan_modes() {
    for kind in ["send", "queue"] {
        for mode in ["build", "plan"] {
            let params = json!({"target":{"cwd":"/p","sessionPath":null,"sessionId":null,
                "selectionRevision":1},"message":"hello","kind":kind,"mode":mode});
            assert!(validate_request(AgentMode::Interactive, AgentMethod::ConversationSend, &params).is_ok());
            assert!(validate_request(AgentMode::ReadOnly, AgentMethod::ConversationSend, &params).is_err());
            let mut bad = params.clone(); bad["mode"] = json!("unknown");
            assert!(validate_request(AgentMode::Interactive, AgentMethod::ConversationSend, &bad).is_err());
            let mut bad = params; bad["kind"] = json!("steer");
            assert!(validate_request(AgentMode::Interactive, AgentMethod::ConversationSend, &bad).is_err());
        }
    }
}
