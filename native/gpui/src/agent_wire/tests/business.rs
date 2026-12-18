use super::*;

#[test]
fn project_catalog_has_an_interactive_only_selection_free_cursor() {
    let method = AgentMethod::ProjectCatalog;
    assert_eq!(method.name(), "project.catalog");
    for p in [json!({"generation":19,"offset":0}), json!({"generation":SAFE_INTEGER,"offset":9000})] {
        assert!(validate_request(AgentMode::Interactive, method, &p).is_ok());
        assert!(validate_request(AgentMode::ReadOnly, method, &p).is_err());
    }
    for p in [Value::Null, json!({"generation":null,"offset":0}), json!({"generation":0,"offset":0}),
        json!({"generation":"19","offset":0}), json!({"generation":19,"offset":-1}),
        json!({"generation":19,"offset":1.5}), json!({"generation":19,"offset":SAFE_INTEGER + 1}),
        json!({"generation":SAFE_INTEGER + 1,"offset":0}), json!({"generation":19})] {
        assert!(validate_request(AgentMode::Interactive, method, &p).is_err());
    }
}
#[test]
fn catalog_select_requires_exact_persisted_target_and_newer_revision() {
    let method = AgentMethod::ConversationSelect;
    let valid = |p: &Value| validate_request(AgentMode::Interactive, method, p).is_ok();
    let blank = json!({"target":{"cwd":"/b","sessionPath":"/sdk/b.jsonl","sessionId":"b","selectionRevision":2},
        "viewEpoch":7,"catalogSource":{"cwd":"/a","selectionRevision":0,"target":null,"generation":19}});
    let mut saved = blank.clone();
    saved["catalogSource"]["selectionRevision"] = json!(1);
    saved["catalogSource"]["target"] = json!({"cwd":"/a","sessionPath":"/sdk/a.jsonl","sessionId":"a","selectionRevision":1});
    assert!(valid(&blank) && valid(&saved));
    assert!(validate_request(AgentMode::ReadOnly, method, &blank).is_err());

    for (pointer, value) in [
        ("/viewEpoch", json!(0)), ("/catalogSource", Value::Null),
        ("/catalogSource/generation", json!(0)), ("/catalogSource/generation", json!(SAFE_INTEGER + 1)),
        ("/catalogSource/generation", json!("19")), ("/catalogSource/selectionRevision", json!(3)),
        ("/target/selectionRevision", json!(1)),
        ("/target/sessionPath", Value::Null), ("/catalogSource/target/cwd", json!("/elsewhere")),
        ("/catalogSource/target/selectionRevision", json!(2)), ("/catalogSource/target/sessionId", json!("a\0b")),
    ] {
        let mut bad = saved.clone();
        *bad.pointer_mut(pointer).unwrap() = value;
        assert!(!valid(&bad), "{pointer}");
    }
    let mut bad = blank.clone();
    bad["catalogSource"]["extra"] = json!(true);
    assert!(valid(&bad));
    bad = blank.clone();
    bad["catalogSource"].as_object_mut().unwrap().remove("generation");
    assert!(!valid(&bad));
    bad = blank.clone();
    bad.as_object_mut().unwrap().remove("viewEpoch");
    assert!(!valid(&bad));

    let local = json!({"cwd":"/a","sessionPath":null,"sessionId":null,"selectionRevision":2});
    assert!(valid(&json!({"target":local})) && valid(&json!({"target":local,"viewEpoch":7})));
    bad = blank;
    bad["target"] = local;
    assert!(!valid(&bad));
}
#[test]
fn paged_draft_catalog_keeps_the_readonly_gate() {
    let cursor = "draft-list-d80d353f-08d4-44f4-9c17-06f376b33c45";
    for params in [Value::Null, json!({"cursor":cursor})] {
        assert!(validate_request(AgentMode::Interactive, AgentMethod::DraftsList, &params).is_ok());
        assert!(validate_request(AgentMode::ReadOnly, AgentMethod::DraftsList, &params).is_err());
    }
    for params in [json!({"cursor":null}), json!({"offset":1}), json!({"cursor":cursor,"extra":true})] {
        assert!(validate_request(AgentMode::Interactive, AgentMethod::DraftsList, &params).is_err());
    }
}
#[test]
fn native_reference_and_preview_methods_keep_the_readonly_gate() {
    let target = json!({"cwd":"/p", "sessionPath":null, "sessionId":null,"selectionRevision":1});
    let reference = "reference-00000000-0000-4000-8000-000000000001";
    let attachment = "attachment-00000000-0000-4000-8000-000000000001";
    for (method, params) in [
        (AgentMethod::ReferencesPrepare, json!({"target":target,"path":"src/main.ts"})),
        (AgentMethod::ReferencesRelease, json!({"target":target,"ids":[reference]})),
        (AgentMethod::ReferencesPreview, json!({"target":target,"id":reference})),
        (AgentMethod::AttachmentsPreview, json!({"target":target,"id":attachment})),
        (AgentMethod::ConversationSend, json!({"target":target,"message":"", "kind":"send", "mode":"build",
            "attachmentIds":[attachment], "referenceIds":[reference]})),
    ] {
        assert!(validate_request(AgentMode::Interactive, method, &params).is_ok());
        assert!(validate_request(AgentMode::ReadOnly, method, &params).is_err());
    }
    for path in ["../file.ts", "/file.ts", "src//a.ts"] {
        assert!(validate_request(AgentMode::Interactive, AgentMethod::ReferencesPrepare,
            &json!({"target":target,"path":path})).is_err());
    }
    assert!(validate_request(AgentMode::Interactive, AgentMethod::ConversationSend,
        &json!({"target":target,"message":"", "kind":"send", "mode":"build",
            "referenceIds":[reference, reference]})).is_err());
}
#[test]
fn session_rewind_wire_has_no_legacy_dispatch() {
    let mut p = json!({"domain":"sessions", "operation":"revert.prepare", "intentRevision":9,
        "target":{"cwd":"/work", "sessionPath":"/sdk/a.jsonl", "sessionId":"a", "selectionRevision":4},
        "args":{"entryId":"user", "expectedLeafId":"leaf", "selectionEpoch":1, "selectionIntent":4, "expectedDraftRevision":0}});
    assert!(business_params(&p));
    p["args"]["selectionIntent"] = json!(3);
    assert!(!business_params(&p));
    p["operation"] = json!("revert.commit");
    p["args"] = json!({"ticket":"0e2dbdc5-ce4b-4af9-b94c-fbf240625791", "confirmed":true});
    assert!(business_params(&p));
    p["args"]["confirmed"] = json!(false);
    assert!(!business_params(&p));
    p["operation"] = json!("revert");
    assert!(!business_params(&p));
}

#[test]
fn rewind_recovery_wire_requires_saved_target_and_exact_interactive_args() {
    let check = |mode, p: &Value| validate_request(mode, AgentMethod::BusinessRequest, p).is_ok();
    let mut p = json!({"domain":"sessions", "operation":"revert.status", "intentRevision":9,
        "target":{"cwd":"/work", "sessionPath":"/sdk/a.jsonl", "sessionId":"a", "selectionRevision":4},
        "args":{}});
    assert!(check(AgentMode::Interactive, &p));
    assert!(!check(AgentMode::ReadOnly, &p));
    p["args"] = json!({"extra":true});
    assert!(!check(AgentMode::Interactive, &p));
    p["operation"] = json!("revert.recover");
    p["args"] = json!({"ticket":"0e2dbdc5-ce4b-4af9-b94c-fbf240625791", "expectedDraftRevision":0, "confirmed":true});
    assert!(check(AgentMode::Interactive, &p));
    assert!(!check(AgentMode::ReadOnly, &p));
    for (key, bad) in [("ticket", json!("not-a-ticket")), ("expectedDraftRevision", json!(SAFE_INTEGER)),
        ("confirmed", json!(false)), ("extra", json!(true))] {
        let mut invalid = p.clone();
        invalid["args"][key] = bad;
        assert!(!check(AgentMode::Interactive, &invalid));
    }
    p["target"]["sessionPath"] = Value::Null;
    p["target"]["sessionId"] = Value::Null;
    assert!(!check(AgentMode::Interactive, &p));
    p["operation"] = json!("revert.status");
    p["args"] = json!({});
    assert!(!check(AgentMode::Interactive, &p));
}

#[test]
fn business_request_has_exact_bounded_envelope_and_stays_interactive() {
    let validate = |p: &Value| validate_request(AgentMode::Interactive, AgentMethod::BusinessRequest, p);
    let base = json!({"domain":"models", "operation":"snapshot", "target":null, "args":{}, "intentRevision":1});
    assert_eq!(AgentMethod::BusinessRequest.name(), "business.request");
    let mut layout = json!({"domain":"sessions","operation":"sidebar.patch","target":null,"intentRevision":2,
        "args":{"cwd":"/other","expectedRevision":3,"change":{"type":"setFolderCollapsed","id":"f","collapsed":true}}});
    assert!(validate(&layout).is_ok());
    layout["args"]["change"]["type"] = json!("deleteFolder");
    assert!(validate(&layout).is_err());
    for change in [
        json!({"type":"createFolder","cwd":"/other","id":"f","name":"资料"}),
        json!({"type":"createFolder","cwd":"/other","id":"child","name":"草稿","parentId":"f"}),
        json!({"type":"renameFolder","id":"child","name":"归类"}),
        json!({"type":"moveFolder","id":"child"}),
        json!({"type":"deleteFolder","id":"child"}),
    ] {
        layout["args"]["change"] = change;
        assert!(validate(&layout).is_ok(), "{layout}");
    }
    layout["args"]["change"] = json!({"type":"archiveSession","path":"/saved.jsonl","sessionId":"id"});
    assert!(validate(&layout).is_ok());
    layout["args"]["change"]["archived"] = json!(false);
    assert!(validate(&layout).is_err());
    for domain in ["models", "capabilities", "tasks", "git", "sessions", "usage", "commands", "preferences"] {
        let mut p = base.clone(); p["domain"] = json!(domain); assert!(validate(&p).is_ok());
        assert!(validate_request(AgentMode::ReadOnly, AgentMethod::BusinessRequest, &p).is_err());
    }
    for (key, bad) in [("domain", json!("ipc")), ("operation", json!("Snapshot")), ("operation", json!("a/b")),
        ("intentRevision", json!(0)), ("intentRevision", json!(9_007_199_254_740_992u64)),
        ("intentRevision", json!(1.5)), ("target", json!({"cwd":"/project"})), ("extra", Value::Null),
        ("args", json!({"nested":{"route":"arbitrary"}})),
        ("args", json!({"callback":1}))] {
        let mut p = base.clone(); p[key] = bad; assert!(validate(&p).is_err(), "{key}");
    }
    for key in ["domain", "operation", "target", "args", "intentRevision"] {
        let mut p = base.clone(); p.as_object_mut().unwrap().remove(key); assert!(validate(&p).is_err());
    }
    let mut p = base.clone();
    p["target"] = json!({"cwd":"/project", "sessionPath":null, "sessionId":null, "selectionRevision":2});
    assert!(validate(&p).is_ok());
    let mut creation = json!({"domain":"creation", "operation":"settings", "target":null, "args":{}, "intentRevision":1});
    assert!(validate(&creation).is_ok());
    assert!(validate_request(AgentMode::ReadOnly, AgentMethod::BusinessRequest, &creation).is_err());
    creation["target"] = p["target"].clone();
    assert!(validate(&creation).is_err());
    p["target"]["sessionId"] = json!("partial"); assert!(validate(&p).is_err());
    p = base.clone(); p["args"] = json!(vec![0; 4096]); assert!(validate(&p).is_ok());
    p = base.clone(); p["args"] = json!("x".repeat(96 * 1024)); assert!(validate(&p).is_ok());
    p = base.clone(); p["operation"] = json!("setSubagentDefaults");
    p["args"] = json!({"maxParallel":101,"timeoutMinutes":35791,"maxTurns":1001,"maxResultChars":100000});
    assert!(validate(&p).is_ok());
    p = base.clone(); p["domain"] = json!("terminal"); p["operation"] = json!("resize");
    p["args"] = json!({"terminalId":"actual-terminal","cols":1001,"rows":501});
    assert!(validate(&p).is_ok());
    p = base.clone(); p["args"] = json!({"a":{"b":{"c":{"d":{"e":{"f":{"g":0}}}}}}}); assert!(validate(&p).is_ok());
    let mut session = ready();
    let (_, frame) = session.request(AgentMethod::BusinessRequest, base, 88).unwrap();
    assert_eq!(parse_json(&frame[4..]).unwrap()["method"], "business.request");
}
#[test]
fn git_conflict_wire_binds_the_project_and_admits_only_exact_confirmed_intents() {
    let source = json!({"root":"/project", "stamp":"stamp", "revision":"revision", "snapshotId":"snapshot"});
    let mut read = source.clone();
    read["path"] = json!("src/冲突.txt");
    let mut write = source;
    write["confirmed"] = json!(true);
    write["sideEffectsConfirmed"] = json!(true);
    let mut resolve = write.clone();
    resolve["path"] = read["path"].clone();
    resolve["strategy"] = json!("content");
    resolve["content"] = json!("");
    resolve["reviewReceipt"] = json!("review-receipt");
    let request = |operation, args: Value| json!({"domain":"git", "operation":operation, "args":args,
        "target":{"cwd":"/project", "sessionPath":null, "sessionId":null, "selectionRevision":1}, "intentRevision":2});
    let check = |p: &Value| validate_request(AgentMode::Interactive, AgentMethod::BusinessRequest, p).is_ok();
    let mut session = ready();
    for (operation, args) in [("readConflict", &read), ("resolveConflict", &resolve),
        ("continueOperation", &write), ("abortOperation", &write)] {
        let p = request(operation, args.clone());
        assert!(check(&p), "{operation}");
        assert!(validate_request(AgentMode::ReadOnly, AgentMethod::BusinessRequest, &p).is_err());
        let (_, frame) = session.request(AgentMethod::BusinessRequest, p.clone(), 88).unwrap();
        assert_eq!(parse_json(&frame[4..]).unwrap()["params"], p);
        let mut invalid = p.clone(); invalid["target"]["cwd"] = json!("/other");
        assert!(!check(&invalid));
        invalid["target"] = Value::Null;
        assert!(!check(&invalid));
        let mut invalid = p.clone(); invalid["args"]["extra"] = Value::Null;
        assert!(check(&invalid));
        for key in args.as_object().unwrap().keys() {
            let mut missing = p.clone(); missing["args"].as_object_mut().unwrap().remove(key);
            assert!(!check(&missing), "{operation} missing {key}");
        }
    }
    for path in ["/src/a", "..", "src/../a", "src//a", "src\\a", "C:src/a", "é:src/a", "src/a\0"] {
        let mut args = read.clone(); args["path"] = json!(path);
        assert!(!check(&request("readConflict", args)), "{path:?}");
    }
    for key in ["confirmed", "sideEffectsConfirmed"] {
        let mut args = write.clone(); args[key] = json!(false);
        assert!(!check(&request("abortOperation", args)));
    }
    for (strategy, content, valid) in [("ours", Value::Null, true), ("theirs", Value::Null, true),
        ("theirs", json!(""), false), ("content", Value::Null, false), ("invalid", Value::Null, false),
        ("content", json!("é".repeat(GIT_CONFLICT_TEXT_BYTES / 2)), true),
        ("content", json!("é".repeat(GIT_CONFLICT_TEXT_BYTES / 2 + 1)), true),
        ("content", json!("a\0b"), true), ("content", json!("\u{1}".repeat(GIT_CONFLICT_TEXT_BYTES)), true)] {
        let mut args = resolve.clone(); args["strategy"] = json!(strategy); args["content"] = content;
        assert_eq!(check(&request("resolveConflict", args)), valid, "{strategy}");
    }
}

#[test]
fn verification_business_wire_admits_only_exact_scoped_routes() {
    let check = |mode, p: &Value| validate_request(mode, AgentMethod::BusinessRequest, p).is_ok();
    let project = json!({"cwd":"/project", "sessionPath":null, "sessionId":null, "selectionRevision":1});
    let saved = json!({"cwd":"/project", "sessionPath":"/sdk/session.jsonl", "sessionId":"session", "selectionRevision":2});
    let run = json!({"id":"run", "expectedRevision":SAFE_INTEGER, "confirmedCwd":"/project", "confirmedTargetId":"run"});
    let request = |op: &str, target: &Value, args: Value| json!({
        "domain":"workflows", "operation":op, "target":target, "args":args, "intentRevision":3
    });
    let mut session = ready();
    for (op, target, args) in [
        ("verification.discover", &project, json!({})),
        ("verification.list", &project, json!({})),
        ("verification.detail", &project, json!({"id":"run", "expectedRevision":0})),
        ("verification.start", &project, json!({"confirmedCwd":"/project", "kinds":["test"]})),
        ("verification.cancel", &project, run.clone()),
        ("verification.policy.get", &project, json!({})),
        ("verification.policy.set", &project, json!({"confirmedCwd":"/project", "autoRun":false})),
        ("verification.policy.set", &saved, json!({"confirmedCwd":"/project", "autoRepair":true,
            "maxRepairAttempts":3, "selectedKinds":["typecheck", "lint", "test", "build"]})),
        ("verification.repair", &saved, run.clone()),
    ] {
        let p = request(op, target, args);
        assert!(check(AgentMode::Interactive, &p), "{op}");
        assert!(!check(AgentMode::ReadOnly, &p), "{op}");
        let (_, frame) = session.request(AgentMethod::BusinessRequest, p.clone(), 88).unwrap();
        let decoded = parse_json(&frame[4..]).unwrap();
        assert_eq!(decoded["method"], "business.request");
        assert_eq!(decoded["params"], p);
        let mut invalid = p.clone();
        invalid["args"]["extra"] = Value::Null;
        assert!(!check(AgentMode::Interactive, &invalid), "{op} extra arg");
        invalid = p;
        invalid["target"] = Value::Null;
        assert!(!check(AgentMode::Interactive, &invalid), "{op} missing scope");
    }
    for op in ["snapshot", "verification.policy", "workflow.list", "workflow.detail", "workflow.create",
        "workflow.start", "workflow.cancel", "workflow.cleanup", "workflow.recreateRole", "workflow.approvePlan",
        "workflow.repair", "workflow.waiveTests", "workflow.resume", "workflow.merge"] {
        assert!(!check(AgentMode::Interactive, &request(op, &saved, json!({}))), "{op}");
        assert!(!check(AgentMode::Interactive, &request(op, &saved, run.clone())), "{op}");
    }
    for args in [json!({}), json!({"confirmedCwd":"/project"}), json!({"autoRun":true}),
        json!({"confirmedCwd":"/other", "autoRun":true}), json!({"confirmedCwd":"/project", "autoRun":"true"}),
        json!({"confirmedCwd":"/project", "autoRepair":null}), json!({"confirmedCwd":"/project", "maxRepairAttempts":SAFE_INTEGER + 1}),
        json!({"confirmedCwd":"/project", "selectedKinds":[]}), json!({"confirmedCwd":"/project", "selectedKinds":["test", "test"]}),
        json!({"confirmedCwd":"/project", "selectedKinds":["deploy"]})] {
        assert!(!check(AgentMode::Interactive, &request("verification.policy.set", &project, args)));
    }
    assert!(!check(AgentMode::Interactive, &request("verification.policy.get", &project, Value::Null)));
    assert!(!check(AgentMode::Interactive, &request("verification.repair", &project, run.clone())));
    for key in ["id", "expectedRevision", "confirmedCwd", "confirmedTargetId"] {
        let mut args = run.clone();
        args.as_object_mut().unwrap().remove(key);
        assert!(!check(AgentMode::Interactive, &request("verification.repair", &saved, args)), "missing {key}");
    }
    for (key, bad) in [("id", json!(" \u{feff}")), ("expectedRevision", json!(SAFE_INTEGER + 1)),
        ("expectedRevision", json!(1.5)), ("confirmedCwd", json!("/other")), ("confirmedTargetId", json!("other"))] {
        let mut args = run.clone();
        args[key] = bad;
        if key == "id" { args["confirmedTargetId"] = args["id"].clone(); }
        assert!(!check(AgentMode::Interactive, &request("verification.repair", &saved, args)), "invalid {key}");
    }
}
#[test]
fn retired_slash_admission() {
    let validate = |method, p: &Value| validate_request(AgentMode::Interactive, method, p);
    let target = json!({"cwd":"/project", "sessionPath":null, "sessionId":null, "selectionRevision":1});
    let stale = " \u{feff}/AGENTS\nold goal";
    for kind in ["send", "queue"] {
        let mut params = json!({"target":target, "message":stale, "kind":kind, "mode":"build"});
        assert!(validate(AgentMethod::ConversationSend, &params).is_err());
        params["message"] = json!("/agents-extra");
        assert!(validate(AgentMethod::ConversationSend, &params).is_ok());
    }
    assert!(validate(AgentMethod::Send, &json!({"message":stale})).is_err());
    assert!(validate(AgentMethod::BusinessRequest, &json!({"domain":"commands", "operation":"execute",
        "target":target, "args":{"rawSlash":stale}, "intentRevision":1})).is_err());
}
#[test]
#[ignore = "requires explicit PION_WIRE_TEST_NODE; uses a stdio-only peer"]
fn global_domains_and_system_link_cross_real_owner_wire() {
    use crate::{agent_client::ReadOnlyPaths, read_only_owner::{OwnerEvent, OwnerState, ReadOnlyOwner}};
    use std::{fs, path::PathBuf, thread, time::{Duration, Instant, SystemTime}};

    // The peer echoes decoded frames. It has no plugin/terminal/notification/opener ports.
    let node = PathBuf::from(std::env::var_os("PION_WIRE_TEST_NODE").expect("explicit Node"));
    let root = std::env::temp_dir().join(format!("pion-wire-{}-{}", std::process::id(),
        SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos()));
    fs::create_dir(&root).unwrap();
    let entry = root.join("peer.cjs");
    fs::write(&entry, r#"
const fs = require('node:fs');
function read(n) {
  const buf = Buffer.alloc(n);
  for (let i = 0; i < n;) {
const count = fs.readSync(0, buf, i, n - i);
if (!count) process.exit(1);
i += count;
  }
  return buf;
}
function write(value) {
  const body = Buffer.from(JSON.stringify(value)), head = Buffer.alloc(4);
  head.writeUInt32BE(body.length);
  fs.writeSync(1, head); fs.writeSync(1, body);
}
const readOnly = process.argv.includes('--read-only');
for (;;) {
  const frame = JSON.parse(read(read(4).readUInt32BE()));
  switch (frame.kind) {
case 'desktop-hello':
  write(frame);
  write({kind:'desktop-selected',major:1,minor:0,families:['agent','control']}); break;
case 'desktop-accept':
  write(readOnly ? {kind:'ready',agentEnabled:false,readOnly:true} : {kind:'ready',agentEnabled:true}); break;
case 'request': write({kind:'response',id:frame.id,ok:true,value:frame}); break;
case 'shutdown': write({kind:'stopped'}); process.exit(0);
default: process.exit(1);
  }
}
"#).unwrap();
    let paths = ReadOnlyPaths { node, entry: entry.clone(), user_data: root.clone(), sdk_agent_dir: root.clone(),
        runtime_entry: entry, catalog_coding_root: None, catalog_ai_root: None, preview_executable: None,
        external_opener: None, node_pty_root: None, notification_executable: None };
    let target = json!({"cwd":"/project","sessionPath":"/project/s.jsonl","sessionId":"s","selectionRevision":1});
    let cases = [
        (AgentMethod::BusinessRequest, json!({"domain":"plugins","operation":"snapshot","target":null,"args":{},"intentRevision":1})),
        (AgentMethod::BusinessRequest, json!({"domain":"terminal","operation":"open","target":null,"args":{"cwd":"/project","cols":80,"rows":24},"intentRevision":2})),
        (AgentMethod::BusinessRequest, json!({"domain":"notifications","operation":"settings","target":null,"args":{},"intentRevision":3})),
        (AgentMethod::BusinessRequest, json!({"domain":"notifications","operation":"completion.set","target":null,"args":{"enabled":true},"intentRevision":4})),
        (AgentMethod::RemoteOpen, json!({"target":target,"url":"https://example.invalid/docs"})),
    ];
    for read_only in [false, true] {
        let mut owner = if read_only { ReadOnlyOwner::new(7) } else { ReadOnlyOwner::new_interactive(7) };
        owner.connect(paths.clone()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let wait = |owner: &mut ReadOnlyOwner, predicate: &dyn Fn(&OwnerEvent) -> bool| {
            loop {
                let events = owner.poll();
                assert_ne!(owner.state(), OwnerState::Failed, "{events:?}");
                if let Some(event) = events.into_iter().find(predicate) { break event; }
                assert!(Instant::now() < deadline, "owner wait exhausted");
                thread::sleep(Duration::from_millis(5));
            }
        };
        wait(&mut owner, &|e| matches!(e, OwnerEvent::Ready { epoch: 7 }));
        let mut next_id = 1;
        for (method, params) in cases.iter().cloned().chain([(AgentMethod::Status, Value::Null)]) {
            let ticket = 90 + next_id;
            if method == AgentMethod::BusinessRequest {
                let mut bad = params.clone(); bad["target"] = target.clone();
                assert!(owner.request(method, bad.clone(), ticket).is_err());
                bad.as_object_mut().unwrap().remove("target");
                assert!(owner.request(method, bad, ticket).is_err());
                let mut bad = params.clone(); bad["operation"] = json!("unknown");
                assert!(owner.request(method, bad, ticket).is_err());
            } else if method == AgentMethod::RemoteOpen {
                let mut bad = params.clone(); bad["url"] = json!("file:///tmp/local");
                assert!(owner.request(method, bad, ticket).is_err());
            }
            let result = owner.request(method, params.clone(), ticket);
            if read_only && method != AgentMethod::Status { assert!(result.is_err()); continue; }
            result.unwrap();
            let OwnerEvent::Response(response) = wait(&mut owner, &|e| matches!(e, OwnerEvent::Response(_))) else { unreachable!() };
            assert_eq!((response.connection_epoch, response.ticket, response.method), (7, ticket, method));
            assert_eq!(response.result.unwrap(), json!({"kind":"request","id":next_id,"method":method.name(),"params":params}));
            next_id += 1;
        }
        owner.finish_blocking().unwrap();
    }
    fs::remove_dir_all(root).unwrap();
}
