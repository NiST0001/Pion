use super::*;

const OP: &str = "00000000-0000-4000-8000-000000000001";
const CHALLENGE: &str = "00000000-0000-4000-8000-000000000002";

fn adapter() -> BackendAuth {
    let owner = Rc::new(RefCell::new(ReadOnlyOwner::new_interactive(7)));
    let mut auth = BackendAuth::new(owner, Rc::new(Cell::new(0)));
    auth.wire.set_owner(7, true);
    auth.visible = true;
    auth
}

fn state(phase: &str, pending: bool) -> Value {
    json!({"availability":"available","scope":"global","operationId":OP,"authType":"oauth",
        "actualPending":pending,"phase":phase,"message":"","challenge":null,
        "links":[],"openUrlAvailability":"available"})
}

fn event(auth: &mut BackendAuth, epoch: u64, value: Value) {
    auth.owner_event(&OwnerEvent::Domain(Incoming::Event { connection_epoch: epoch,
        sequence: 1, channel: AUTH_EVENT.into(), value }));
}

fn preload(auth: &mut BackendAuth, request: Request, args: Value) -> u64 {
    let (ticket, _) = auth.wire.request(request.operation(), &args).unwrap();
    let reply_request = if request == Request::Reply { args["requestId"].as_str().map(str::to_owned) } else { None };
    auth.record_admission(ticket, request, reply_request);
    ticket
}

fn offered(auth: &BackendAuth, action: AuthAction) -> bool {
    auth.controls().unwrap().1.iter().any(|(_, a, _)| *a == action)
}

fn prepared_state() -> Value {
    let mut idle = state("idle", false);
    idle["operationId"] = Value::Null;
    idle["revision"] = json!(1);
    idle["providersAvailability"] = json!("available");
    idle["providers"] = json!([{"id":"both","oauthInteractive":true,"apiKeyInteractive":true}]);
    idle
}

fn prepare_reply(ticket: u64, payload: Value) -> Response {
    Response { connection_epoch: 7, ticket, id: ticket, method: AgentMethod::BusinessRequest,
        result: Ok(json!({"domain":"models","operation":"prepareAuth","target":null,
            "intentRevision":ticket,"payload":payload})) }
}

#[test]
fn single_login_intent_waits_for_prepare_receipt_then_begins_exact_provider_once() {
    for auth_type in [LoginAuthType::OAuth, LoginAuthType::ApiKey] {
        let mut auth = adapter();
        let mut ticket = 0;
        auth.prepare_login("both".into(), auth_type, |auth| {
            ticket = preload(auth, Request::Prepare, json!({})); Ok(())
        }).unwrap();
        assert!(auth.wire.busy("login"));
        assert!(!auth.controls().unwrap().0.contains("确认登出"));
        // An earlier push grants no continuation until the actual prepare reply.
        event(&mut auth, 7, prepared_state());
        assert!(auth.wire.busy("prepareAuth"));
        let response = prepare_reply(ticket, prepared_state());
        let mut calls = 0;
        auth.receive_with(&response, |auth, provider, kind| {
            calls += 1;
            assert_eq!(provider, "both");
            assert_eq!(kind, auth_type);
            assert!(!auth.wire.busy("prepareAuth"));
            preload(auth, Request::Login, json!({"provider":provider,"authType":kind.as_str()}));
            Ok(())
        });
        assert_eq!(calls, 1);
        assert!(auth.wire.busy("login"));
        auth.receive_with(&response, |_, _, _| panic!("duplicate prepare receipt"));
    }
}

#[test]
fn retired_or_failed_prepare_settles_without_begin_or_resend() {
    for retire in [false, true] {
        let mut auth = adapter();
        let mut ticket = 0;
        auth.prepare_login("both".into(), LoginAuthType::OAuth, |auth| {
            ticket = preload(auth, Request::Prepare, json!({})); Ok(())
        }).unwrap();
        let mut response = prepare_reply(ticket, prepared_state());
        if retire { auth.hide(); } else { response.result = Err("prepare failed".into()); }
        assert!(auth.wire.busy("prepareAuth"));
        auth.receive_with(&response, |_, _, _| panic!("retired or failed prepare"));
        assert!(!auth.wire.busy("login"));
        assert!(auth.flights.is_empty());
    }
}

#[test]
fn missing_opener_keeps_oauth_and_displays_manual_url_without_open_action() {
    let mut auth = adapter();
    let mut snapshot = state("waiting", true);
    snapshot["openUrlAvailability"] = json!("unsupported");
    snapshot["links"] = json!([{"id":CHALLENGE,"label":"https://fixture.invalid/verify"}]);
    event(&mut auth, 7, snapshot);
    assert!(auth.controls().unwrap().0.contains("https://fixture.invalid/verify"));
    assert!(!offered(&auth, AuthAction::OpenLink(0)));
    assert!(auth.flights.is_empty());
}

#[test]
fn ordinary_read_failure_preserves_challenge_and_idle_failure_allows_new_choice() {
    let mut auth = adapter();
    let mut waiting = state("waiting", true);
    waiting["challenge"] = json!({"requestId":CHALLENGE,"method":"input","secret":true,"title":""});
    event(&mut auth, 7, waiting);
    let challenge = auth.text.clone();
    assert!(challenge.is_some());
    let ticket = preload(&mut auth, Request::Read, json!({}));
    auth.receive(&Response { connection_epoch: 7, ticket, id: 1,
        method: AgentMethod::BusinessRequest, result: Err("operation-failed".into()) });
    assert_eq!(auth.operation(), Some(OP));
    assert_eq!(auth.text, challenge);
    assert!(!auth.wire.busy("authState"));
    assert!(!offered(&auth, AuthAction::Prepare));
    let mut idle = state("failed", false);
    idle["providersAvailability"] = json!("available");
    idle["providers"] = json!([{"id":"key","oauthInteractive":false,"apiKeyInteractive":true}]);
    event(&mut auth, 7, idle);
    auth.unconfirmed();
    assert!(offered(&auth, AuthAction::Login(0, LoginAuthType::ApiKey)));
    let ticket = preload(&mut auth, Request::Login, json!({"provider":"key","authType":"api_key"}));
    assert!(!offered(&auth, AuthAction::Login(0, LoginAuthType::ApiKey)), "actual mutation RPC retains its slot");
    auth.receive(&Response { connection_epoch: 7, ticket, id: 2,
        method: AgentMethod::BusinessRequest, result: Err("operation-failed".into()) });
    assert!(offered(&auth, AuthAction::Login(0, LoginAuthType::ApiKey)));
}

#[test]
fn display_recovery_failure_keeps_auth_challenge_and_tokens() {
    let mut auth = adapter();
    event(&mut auth, 7, state("waiting", true));
    let token = auth.token;
    let revision = auth.revision;
    let ticket = preload(&mut auth, Request::Recovery, json!({}));
    assert!(!auth.pending());
    assert!(!auth.busy(Request::Read));
    assert!(auth.wire.busy("authState"));
    assert_eq!(auth.token, token);
    assert_eq!(auth.revision, revision);
    auth.owner_event(&OwnerEvent::Response(Response { connection_epoch: 7, ticket, id: 1,
        method: AgentMethod::BusinessRequest, result: Err("operation-failed".into()) }));
    assert_eq!(auth.token, token);
    assert_eq!(auth.operation(), Some(OP));
    assert_eq!(auth.notice, "");
    assert!(!auth.wire.busy("authState"));
}

#[test]
fn device_code_is_revealed_only_by_its_live_visible_reply() {
    const DEVICE: &str = "00000000-0000-4000-8000-000000000003";
    const CODE: &str = "Ab12-Cd34";
    let mut auth = adapter();
    let mut waiting = state("waiting", true);
    waiting["revision"] = json!(1);
    waiting["deviceCodeId"] = json!(DEVICE);
    waiting["userCode"] = json!("IGNORED");
    event(&mut auth, 7, waiting.clone());
    assert!(offered(&auth, AuthAction::RevealDeviceCode));
    assert!(!auth.controls().unwrap().0.contains("IGNORED"));
    let args = json!({"operationId":OP,"deviceCodeId":DEVICE});
    let reply = |ticket| Response { connection_epoch: 7, ticket, id: 1,
        method: AgentMethod::BusinessRequest, result: Ok(json!({"domain":"models",
            "operation":"authState","intentRevision":ticket,"target":null,
            "payload":{"operationId":OP,"deviceCodeId":DEVICE,"userCode":CODE}})) };
    let ticket = preload(&mut auth, Request::Reveal, args.clone());
    auth.hide();
    auth.show();
    auth.receive(&reply(ticket));
    assert!(!auth.controls().unwrap().0.contains(CODE));
    let ticket = preload(&mut auth, Request::Reveal, args.clone());
    auth.receive(&reply(ticket));
    assert_eq!(auth.revealed_device_code(), Some(CODE));
    assert!(!auth.controls().unwrap().0.contains(CODE));
    assert!(offered(&auth, AuthAction::HideDeviceCode));
    auth.conceal_device_code();
    assert!(auth.revealed_device_code().is_none());
    assert!(offered(&auth, AuthAction::RevealDeviceCode));
    let ticket = preload(&mut auth, Request::Reveal, args);
    auth.receive(&reply(ticket));
    assert_eq!(auth.revealed_device_code(), Some(CODE));
    waiting["revision"] = json!(2);
    waiting["deviceCodeId"] = json!(CHALLENGE);
    event(&mut auth, 7, waiting);
    assert!(!auth.controls().unwrap().0.contains(CODE));
    assert!(auth.revealed_device_code.is_none());
    let ticket = preload(&mut auth, Request::Reveal, json!({"operationId":OP,"deviceCodeId":CHALLENGE}));
    let mut ended = state("completed", false);
    ended["revision"] = json!(3);
    event(&mut auth, 7, ended);
    auth.receive(&reply(ticket));
    assert!(!offered(&auth, AuthAction::RevealDeviceCode));
    assert!(auth.revealed_device_code.is_none());
}

#[test]
fn hidden_progress_wins_over_inflight_read_and_old_controls() {
    let mut auth = adapter();
    event(&mut auth, 7, state("waiting", true));
    let old = auth.token;
    assert!(offered(&auth, AuthAction::Cancel));
    let ticket = preload(&mut auth, Request::Read, json!({}));
    auth.hide();
    event(&mut auth, 8, state("completed", false));
    assert!(auth.snapshot.as_ref().unwrap().actual_pending);
    event(&mut auth, 7, state("completed", false));
    auth.owner_event(&OwnerEvent::Response(Response { connection_epoch: 7, ticket, id: 1,
        method: AgentMethod::BusinessRequest, result: Ok(json!({"domain":"models",
            "operation":"authState","intentRevision":ticket,"target":null,"payload":state("waiting", true)})) }));
    assert!(!auth.pending());
    assert!(!auth.visible());
    assert_eq!(auth.snapshot.as_ref().unwrap().phase, "completed");
    auth.visible = true;
    assert!(auth.controls().unwrap().0.contains("\n认证操作已完成。"));
    assert_eq!(auth.act(old, AuthAction::Cancel), Err(STALE));
}

#[test]
fn versioned_reply_beats_idle_push_and_older_or_equal_pushes_cannot_regress_it() {
    let mut auth = adapter();
    let mut idle = state("idle", false);
    idle["operationId"] = Value::Null;
    idle["authType"] = Value::Null;
    idle["revision"] = json!(1);
    event(&mut auth, 7, idle.clone());
    assert!(offered(&auth, AuthAction::Prepare));
    let ticket = preload(&mut auth, Request::Logout, json!({"provider":"provider"}));
    idle["revision"] = json!(2);
    event(&mut auth, 7, idle.clone());
    assert!(auth.pending());
    assert!(!offered(&auth, AuthAction::Prepare));

    let mut waiting = state("waiting", true);
    waiting["authType"] = Value::Null;
    waiting["revision"] = json!(3);
    auth.owner_event(&OwnerEvent::Response(Response { connection_epoch: 7, ticket, id: 1,
        method: AgentMethod::BusinessRequest, result: Ok(json!({"domain":"models",
            "operation":"logout","intentRevision":ticket,"target":null,"payload":waiting})) }));
    assert!(!auth.pending());
    assert!(!offered(&auth, AuthAction::Cancel));
    let token = auth.token;
    event(&mut auth, 7, idle.clone());
    idle["revision"] = json!(3);
    event(&mut auth, 7, idle);
    assert_eq!(auth.token, token);
    assert!(auth.snapshot.as_ref().unwrap().actual_pending);

    let ticket = preload(&mut auth, Request::Read, json!({}));
    let mut progress = state("waiting", true);
    progress["authType"] = Value::Null;
    progress["revision"] = json!(4);
    event(&mut auth, 7, progress);
    let mut completed = state("completed", false);
    completed["authType"] = Value::Null;
    completed["revision"] = json!(5);
    auth.owner_event(&OwnerEvent::Response(Response { connection_epoch: 7, ticket, id: 2,
        method: AgentMethod::BusinessRequest, result: Ok(json!({"domain":"models",
            "operation":"authState","intentRevision":ticket,"target":null,"payload":completed})) }));
    assert_eq!(auth.snapshot.as_ref().unwrap().phase, "completed");
}

fn text_state(revision: u64, id: &str, secret: bool) -> Value {
    let mut snapshot = state("waiting", true);
    snapshot["revision"] = json!(revision);
    snapshot["challenge"] = json!({"requestId":id,"method":"input","secret":secret,
        "title":"PRIVATE-PROMPT","placeholder":"PRIVATE-HINT"});
    snapshot
}

#[test]
fn provider_login_choice_keeps_the_selected_auth_type_without_requiring_api_key_links() {
    let mut auth = adapter();
    let mut idle = state("idle", false);
    idle["operationId"] = Value::Null;
    idle["authType"] = Value::Null;
    idle["providersAvailability"] = json!("available");
    idle["providers"] = json!([
        {"id":"both","oauthInteractive":true,"apiKeyInteractive":true},
        {"id":"key-only","oauthInteractive":false,"apiKeyInteractive":true},
        {"id":"oauth-only","oauthInteractive":true,"apiKeyInteractive":false}
    ]);
    event(&mut auth, 7, idle.clone());
    let rows = auth.controls().unwrap().1;
    assert_eq!(rows.iter().filter(|(_, action, name)| matches!(action, AuthAction::Login(0, _) | AuthAction::Logout(0))
        && name == "both").count(), 3);
    assert!(offered(&auth, AuthAction::Login(0, LoginAuthType::OAuth)));
    assert!(offered(&auth, AuthAction::Login(0, LoginAuthType::ApiKey)));
    assert!(offered(&auth, AuthAction::Login(1, LoginAuthType::ApiKey)));
    assert!(!offered(&auth, AuthAction::Login(1, LoginAuthType::OAuth)));
    assert!(!offered(&auth, AuthAction::Login(2, LoginAuthType::ApiKey)));
    idle["openUrlAvailability"] = json!("unsupported");
    event(&mut auth, 7, idle);
    assert!(offered(&auth, AuthAction::Login(0, LoginAuthType::ApiKey)));
    assert!(offered(&auth, AuthAction::Login(1, LoginAuthType::ApiKey)));
    assert!(offered(&auth, AuthAction::Login(0, LoginAuthType::OAuth)));
    assert_eq!(LoginAuthType::OAuth.as_str(), "oauth");
    assert_eq!(LoginAuthType::ApiKey.as_str(), "api_key");
}

#[test]
fn api_key_and_oauth_inputs_share_private_challenge_lifecycle() {
    for auth_type in ["api_key", "oauth"] {
        let mut auth = adapter();
        let mut waiting = text_state(1, CHALLENGE, true);
        waiting["authType"] = json!(auth_type);
        waiting["openUrlAvailability"] = json!("unsupported");
        event(&mut auth, 7, waiting.clone());
        let challenge = auth.text.clone().unwrap();
        assert!(offered(&auth, AuthAction::Cancel));
        assert!(!auth.controls().unwrap().0.contains("PRIVATE-"));
        auth.submit_text_with(&challenge, "LOCAL-KEY-OR-CODE".into(), |auth, args| {
            assert_eq!(args, json!({"operationId":OP,"requestId":CHALLENGE,"value":"LOCAL-KEY-OR-CODE"}));
            preload(auth, Request::Reply, args);
            Ok(())
        }).unwrap();
        assert!(auth.text.is_none());
        assert!(!auth.controls().unwrap().0.contains("LOCAL-KEY-OR-CODE"));
        waiting["revision"] = json!(2);
        event(&mut auth, 7, waiting);
        assert!(auth.text.is_none());
        auth.hide();
        auth.show();
        assert!(auth.text.is_none());
    }
}

#[test]
fn text_challenge_survives_refresh_but_not_reopen_replacement_or_cancel() {
    let mut auth = adapter();
    event(&mut auth, 7, text_state(1, CHALLENGE, false));
    let first = auth.text.clone().unwrap();
    let ticket = preload(&mut auth, Request::Read, json!({}));
    assert!(auth.controls().unwrap().0.is_empty());
    assert!(!offered(&auth, AuthAction::Refresh));
    assert_eq!(auth.text.as_ref(), Some(&first));
    assert_eq!(auth.submit_text_with(&first, String::new(), |_, _| Ok(())), Ok(()));
    auth.receive(&Response { connection_epoch: 7, ticket, id: 1,
        method: AgentMethod::BusinessRequest, result: Ok(json!({"domain":"models",
            "operation":"authState","intentRevision":ticket,"target":null,"payload":text_state(2, CHALLENGE, false)})) });
    assert_eq!(auth.text.as_ref(), Some(&first));
    let display = auth.controls().unwrap().0;
    assert!(!display.contains("PRIVATE-"));
    assert!(!display.contains("专用认证输入界面"));
    assert!(!format!("{first:?}").contains("PRIVATE-"));

    auth.hide();
    assert!(auth.text.is_none());
    auth.show();
    let reopened = auth.text.clone().unwrap();
    assert_ne!(first, reopened);
    assert_eq!(auth.submit_text_with(&first, String::new(), |_, _| panic!("stale dispatch")), Err(STALE));
    event(&mut auth, 7, text_state(3, CHALLENGE, true));
    let replacement = auth.text.clone().unwrap();
    assert_ne!(replacement, reopened);
    assert_eq!(auth.submit_text_with(&reopened, String::new(), |_, _| panic!("stale dispatch")), Err(STALE));

    let cancel = preload(&mut auth, Request::Cancel, json!({"operationId":OP}));
    event(&mut auth, 7, text_state(4, CHALLENGE, true));
    assert!(auth.text.is_none());
    assert_eq!(auth.submit_text_with(&replacement, String::new(), |_, _| panic!("cancelled dispatch")), Err(STALE));
    auth.owner_event(&OwnerEvent::Rejected { ticket: cancel });
    assert_ne!(auth.text.as_ref().unwrap(), &replacement);
    let mut cancelled = state("cancelled", false);
    cancelled["revision"] = json!(5);
    event(&mut auth, 7, cancelled);
    assert!(auth.controls().unwrap().0.contains("凭据状态请手动刷新确认。"));
}

#[test]
fn text_reply_is_private_once_only_and_new_challenge_recovers_after_unknown() {
    const NEXT: &str = "00000000-0000-4000-8000-000000000003";
    let mut auth = adapter();
    event(&mut auth, 7, text_state(1, CHALLENGE, true));
    let challenge = auth.text.clone().unwrap();
    // The real owner is dormant: public submission must reject before dispatch.
    assert!(auth.text_challenge().is_none());
    assert_eq!(auth.submit_text(&challenge, "private".into()), Err(OFFLINE));
    auth.wire.set_owner(7, true); // Resume the in-memory transport fixture.
    event(&mut auth, 7, text_state(2, CHALLENGE, true));
    let challenge = auth.text.clone().unwrap();
    assert_eq!(auth.submit_text_with(&challenge, "🙂".repeat(8_001), |_, args| {
        assert_eq!(args["value"].as_str().unwrap().chars().count(), 8_001);
        Ok(())
    }), Ok(()));
    assert_eq!(auth.text.as_ref(), Some(&challenge));
    let mut ticket = 0;
    auth.submit_text_with(&challenge, " PRIVATE-REPLY ".into(), |auth, args| {
        assert_eq!(args, json!({"operationId":OP,"requestId":CHALLENGE,"value":" PRIVATE-REPLY "}));
        ticket = preload(auth, Request::Reply, args);
        Ok(())
    }).unwrap();
    assert!(auth.text.is_none());
    assert!(auth.pending());
    assert!(!auth.controls().unwrap().0.contains("PRIVATE-"));
    event(&mut auth, 7, text_state(3, CHALLENGE, true));
    auth.receive(&Response { connection_epoch: 7, ticket, id: 1,
        method: AgentMethod::BusinessRequest, result: Ok(Value::Null) });
    assert_eq!(auth.notice, UNKNOWN);
    assert!(!auth.pending());
    event(&mut auth, 7, text_state(4, CHALLENGE, true));
    assert!(auth.text.is_none());
    event(&mut auth, 7, text_state(5, NEXT, false));
    assert_ne!(auth.text.as_ref().unwrap(), &challenge);
    assert_eq!(auth.submit_text_with(&challenge, String::new(), |_, _| panic!("duplicate dispatch")), Err(STALE));
    event(&mut auth, 7, text_state(6, CHALLENGE, true));
    assert!(auth.text.is_none());
}

#[test]
fn challenges_allow_exact_select_only_and_opener_never_blocks_preclose() {
    let mut auth = adapter();
    let mut waiting = state("waiting", true);
    waiting["challenge"] = json!({"requestId":CHALLENGE,"method":"select","secret":false,
        "title":"Confirm account","options":["Continue","Go back"]});
    event(&mut auth, 7, waiting.clone());
    assert!(offered(&auth, AuthAction::ReplyOption(0)));
    assert!(!auth.controls().unwrap().0.contains("Confirm account"));
    assert!(auth.text.is_none());
    waiting["challenge"]["method"] = json!("secret"); // Host uses method=input + secret=true.
    event(&mut auth, 7, waiting.clone());
    assert!(auth.text.is_none());
    waiting["challenge"]["method"] = json!("select");
    waiting["challenge"]["secret"] = json!(true);
    event(&mut auth, 7, waiting);
    assert!(!offered(&auth, AuthAction::ReplyOption(0)));
    assert!(offered(&auth, AuthAction::Cancel));
    assert!(!auth.controls().unwrap().0.contains("Confirm account"));

    preload(&mut auth, Request::OpenLink, json!({"operationId":OP,"linkId":CHALLENGE}));
    assert!(auth.busy(Request::OpenLink));
    assert!(!auth.pending());
    auth.owner_joined();
    assert!(!auth.busy(Request::OpenLink));
    assert!(!auth.visible());
}
