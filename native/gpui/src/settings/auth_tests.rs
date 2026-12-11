use super::*;
use serde_json::json;
fn transport() -> Transport {
    let mut state = Transport::new(Rc::new(Cell::new(0)));
    state.epoch = 9; state.connected = true; state
}
fn envelope(operation: &str, revision: u64, args: Value) -> Value {
    json!({"domain":"models","operation":operation,"target":null,"args":args,"intentRevision":revision})
}
fn response(ticket: u64, epoch: u64, result: Value) -> Response {
    Response { ticket, connection_epoch: epoch, id: 1, method: AgentMethod::BusinessRequest, result: Ok(result) }
}
#[test]
fn device_reveal_keeps_exact_identity_and_actual_code() {
    let reveal = |value: &str| json!({"operationId":"original","deviceCodeId":"device","userCode":value});
    let identity = ("original", "device");
    assert_eq!(DeviceCodeReveal::accept(reveal("Ab12-234"), identity).as_deref(), Some("Ab12-234"));
    assert!(DeviceCodeReveal::accept(reveal(""), identity).is_none());
    for code in ["ABC\n", "ＡB", "ABC--D", "SECRET://A", "123456789012345678901234567890123"] {
        assert_eq!(DeviceCodeReveal::accept(reveal(code), identity).as_deref(), Some(code));
    }
    assert!(DeviceCodeReveal::accept(reveal("AB12"), ("same", "replacement")).is_none());
    let mut extra = reveal("AB12");
    extra["verificationUri"] = json!("https://example.invalid/private");
    assert!(DeviceCodeReveal::accept(extra, identity).is_none());
}
#[test]
fn constructor_is_idle_and_global_requests_use_current_owner() {
    let tickets = Rc::new(Cell::new(10));
    let mut state = Transport::new(tickets.clone());
    assert_eq!(tickets.get(), 10);
    assert!(state.reserve("authState", &json!({})).is_none());
    state.epoch = 9; state.connected = true;
    let (ticket, revision) = state.reserve("authState", &json!({})).unwrap();
    let params = envelope("authState", ticket, json!({}));
    assert_ne!(ticket, revision); // shared frame ticket is independent of local ABA revision
    assert!(state.can_dispatch(ticket, 9, &params));
    assert!(!state.can_dispatch(ticket, 8, &params));
    assert!(params["target"].is_null());
    assert!(state.reserve("authState", &json!({})).is_none());
    assert!(state.reserve("login", &json!({"provider":"exact","authType":"oauth"})).is_some());
    assert!(state.can_dispatch(ticket, 9, &params)); // other lane keeps original read authority
}
#[test]
fn pending_reply_retains_metadata_only_and_exact_request_identity() {
    let mut state = transport();
    let args = json!({"operationId":"original","requestId":"challenge","value":"LOCAL-SECRET"});
    let (ticket, _revision) = state.reserve("replyAuth", &args).unwrap();
    let pending = state.pending.get(&ticket).unwrap();
    assert_eq!(pending.operation_id.as_deref(), Some("original"));
    assert_eq!(pending.request_id.as_deref(), Some("challenge"));
    assert!(pending.public_args.is_none());
    assert!(state.can_dispatch(ticket, 9, &envelope("replyAuth", ticket, args)));
    assert!(!state.can_dispatch(ticket, 9, &envelope("replyAuth", ticket, json!({"operationId":"original","requestId":"replaced"}))));
    // The sole payload owns the value. Pending's concrete fields contain no
    // args/value clone; transport holds only ids, epoch, operation and revision.
}
#[test]
fn reply_text_uses_original_operation_without_a_second_length_policy() {
    let mut state = transport();
    let args = |value: String| json!({"operationId":"op","requestId":"request","value":value});
    let (ticket, _) = state.reserve("replyAuth", &args(String::new())).unwrap();
    let accepted = envelope("replyAuth", ticket, args("🙂".repeat(8_000)));
    let longer = envelope("replyAuth", ticket, args("🙂".repeat(8_001)));
    assert!(state.can_dispatch(ticket, 9, &accepted));
    assert!(state.can_dispatch(ticket, 9, &longer));
}
#[test]
fn closed_owner_does_not_release_unknown_transport_or_operation() {
    let mut state = transport();
    let (ticket, _revision) = state.reserve("login", &json!({"provider":"exact","authType":"oauth"})).unwrap();
    state.connected = false; state.held_epochs.insert(9);
    assert!(!state.pending.is_empty());
    let reply = envelope("login", ticket, json!({}));
    assert!(state.receive(&response(ticket, 8, reply.clone())).is_none());
    assert!(!state.pending.is_empty());
    state.epoch = 10; state.connected = true;
    assert!(state.receive(&response(ticket, 9, reply)).is_none());
    assert!(state.pending.is_empty());
    assert!(state.reserve("authState", &json!({})).is_none());
    // Only original operation completion or the parent's positive drain receipt
    // retires this old epoch, even after a transport reply has been consumed.
    state.held_epochs.remove(&9);
    assert!(state.reserve("authState", &json!({})).is_some());
}
#[test]
fn stale_echo_never_publishes_and_valid_response_has_no_reply_text() {
    let mut state = transport();
    let (ticket, _revision) = state.reserve("replyAuth", &json!({"operationId":"op","requestId":"r","value":"secret"})).unwrap();
    let mut value = envelope("replyAuth", ticket, json!({}));
    value["payload"] = json!({"scope":"global","actualPending":true});
    let received = state.receive(&response(ticket, 9, value)).unwrap().unwrap();
    assert!(!received.to_string().contains("secret"));
    let (ticket, _revision) = state.reserve("authState", &json!({})).unwrap();
    assert!(state.receive(&response(ticket, 9, envelope("authState", ticket + 1, json!({})))).unwrap().is_err());
}
#[test]
fn auth_frame_highwater_uses_shared_ticket_after_other_panels() {
    let mut state = transport();
    state.tickets.set(40); state.revision = 7;
    let (ticket, revision) = state.reserve("prepareAuth", &json!({})).unwrap();
    assert_eq!((ticket, revision), (41, 8));
    assert!(!state.can_dispatch(ticket, 9, &envelope("prepareAuth", revision, json!({}))));
    assert!(state.can_dispatch(ticket, 9, &envelope("prepareAuth", ticket, json!({}))));
    assert!(state.receive(&response(ticket, 9, envelope("prepareAuth", ticket, json!({})))).unwrap().is_ok());
}
#[test]
fn opener_pending_allows_read_cancel_and_reply_without_releasing_original_transport() {
    let mut state = transport();
    let args = json!({"operationId":"op","linkId":"link"});
    let (opener, _) = state.reserve("openAuthUrl", &args).unwrap();
    assert!(state.reserve("openAuthUrl", &args).is_none());
    let (read, _) = state.reserve("authState", &json!({})).unwrap();
    let (cancel, _) = state.reserve("cancelAuth", &json!({"operationId":"op"})).unwrap();
    let (reply, _) = state.reserve("replyAuth", &json!({"operationId":"op","requestId":"request","value":"private"})).unwrap();
    assert!(state.can_dispatch(opener, 9, &envelope("openAuthUrl", opener, args)));
    assert!(state.receive(&response(read, 9, envelope("authState", read, json!({})))).unwrap().is_ok());
    assert!(state.receive(&response(cancel, 9, envelope("cancelAuth", cancel, json!({})))).unwrap().is_ok());
    assert!(state.receive(&response(reply, 9, envelope("replyAuth", reply, json!({})))).unwrap().is_ok());
    assert!(state.busy("openAuthUrl"));
    assert!(state.receive(&response(opener, 8, envelope("openAuthUrl", opener, json!({})))).is_none());
    assert!(state.busy("openAuthUrl"));
    assert!(state.receive(&response(opener, 9, envelope("openAuthUrl", opener, json!({})))).unwrap().is_ok());
    assert!(!state.busy("openAuthUrl"));
}
#[test]
fn owner_incarnation_retirement_invalidates_every_lane_without_dropping_pending() {
    let mut state = transport();
    let (opener, _) = state.reserve("openAuthUrl", &json!({"operationId":"op","linkId":"link"})).unwrap();
    state.owner_closed(9);
    assert!(state.busy("openAuthUrl"));
    assert!(!state.can_dispatch(opener, 9, &envelope("openAuthUrl", opener, json!({"operationId":"op","linkId":"link"}))));
    assert!(state.receive(&response(opener, 9, envelope("openAuthUrl", opener, json!({})))).is_none());
    assert!(!state.busy("openAuthUrl"));
}
#[test]
fn provider_snapshot_keeps_exact_catalogue_and_unknown_availability() {
    let snapshot: Snapshot = serde_json::from_value(json!({
        "availability":"available","scope":"global","operationId":null,"actualPending":false,
        "phase":"idle","message":"","challenge":null,"links":[],"openUrlAvailability":"unsupported",
        "providers":[{"id":"Exact.Provider","oauthInteractive":true}],"providersAvailability":"available"
    })).unwrap();
    assert_eq!(snapshot.providers_availability, "available");
    assert_eq!(snapshot.providers[0].id, "Exact.Provider");
    assert!(snapshot.providers[0].oauth_interactive);
    assert!(!snapshot.providers[0].api_key_interactive);
}
#[test]
fn api_key_login_keeps_selected_type_and_original_reply_transport() {
    let snapshot = Snapshot::decode(json!({
        "availability":"available","scope":"global","operationId":"op","actualPending":true,
        "authType":"api_key","phase":"waiting","message":"","challenge":{
            "requestId":"request","method":"input","title":"Fixture prompt","secret":true
        },"links":[],"openUrlAvailability":"unsupported",
        "providers":[{"id":"exact","oauthInteractive":false,"apiKeyInteractive":true}]
    })).unwrap();
    assert!(snapshot.providers[0].api_key_interactive);
    assert_eq!(snapshot.auth_type.as_deref(), Some("api_key"));
    assert!(snapshot.challenge.unwrap().secret);
    let mut state = transport();
    let args = json!({"provider":"exact","authType":"api_key"});
    let (ticket, _) = state.reserve("login", &args).unwrap();
    assert!(state.can_dispatch(ticket, 9, &envelope("login", ticket, args)));
    assert!(!state.can_dispatch(ticket, 9, &envelope("login", ticket,
        json!({"provider":"exact","authType":"oauth"}))));
}
#[test]
fn owner_snapshot_and_operation_hold_follow_real_receipts() {
    let mut state = transport();
    let (ticket, _) = state.request("login", &json!({"provider":"exact","authType":"oauth"})).unwrap();
    state.set_owner(10, true);
    assert!(state.reserve("authState", &json!({})).is_none());
    state.rejected(ticket);
    assert!(state.reserve("authState", &json!({})).is_some());
    let payload = json!({"availability":"available","scope":"global","operationId":"op","actualPending":true,
        "phase":"active","message":"","challenge":null,"links":[],"openUrlAvailability":"unsupported"});
    assert!(state.observe(9, payload.clone()).is_none());
    assert!(state.observe(10, payload).is_some());
    state.set_owner(11, true);
    assert!(state.reserve("authState", &json!({})).is_none());
    state.owner_drained(10);
    assert!(state.reserve("authState", &json!({})).is_some());
}
