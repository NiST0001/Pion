//! In-memory panel and interactive wire only; no app loop, sidecar, or package manager.
use super::*;
use pion_native_dev::{
    agent_wire::{AgentMethod, FrameDecoder, Incoming, Session, encode, parse_json},
    conversation_state::ConversationTarget,
};

const EPOCH: u64 = 7;
const SOURCE: &str = "npm:@mock/plugin@1.2.3";

fn frame_body(frame: Vec<u8>) -> Vec<u8> {
    let mut decoder = FrameDecoder::default();
    let mut bodies = decoder.push(&frame).unwrap();
    decoder.finish().unwrap();
    assert_eq!(bodies.len(), 1);
    bodies.pop().unwrap()
}

fn interactive_wire() -> Session {
    let mut wire = Session::new_interactive(EPOCH).unwrap();
    let hello = frame_body(wire.hello().unwrap());
    assert!(matches!(wire.receive(&hello).unwrap(), Incoming::Hello));
    assert!(matches!(wire.receive(br#"{"kind":"desktop-selected","major":1,"minor":0,"families":["agent","control"]}"#).unwrap(), Incoming::Selected));
    wire.accept().unwrap();
    assert!(matches!(wire.receive(br#"{"kind":"ready","agentEnabled":true}"#).unwrap(), Incoming::Ready));
    wire
}

fn take_request(panel: &mut PluginState, operation: &str) -> BusinessRequest {
    assert_eq!(panel.outgoing.len(), 1, "expected only {operation}");
    let request = panel.outgoing.pop().unwrap();
    assert!(panel.can_dispatch(&request));
    assert_eq!(request.method, AgentMethod::BusinessRequest);
    assert_eq!(request.params["operation"], operation);
    assert_eq!(request.params["domain"], "plugins");
    assert_eq!(request.params.get("target"), Some(&Value::Null));
    assert_eq!(request.params["intentRevision"], request.ticket);
    request
}

fn dispatch(wire: &mut Session, request: &BusinessRequest) -> u64 {
    let (id, frame) = wire.request(request.method, request.params.clone(), request.ticket).unwrap();
    let message = parse_json(&frame_body(frame)).unwrap();
    assert_eq!(message, json!({"kind":"request","id":id,"method":"business.request","params":request.params}));
    assert_ne!(id, request.ticket, "wire ID and shared panel ticket must be distinct in this fixture");
    id
}

fn deliver(panel: &mut PluginState, wire: &mut Session, request: &BusinessRequest, id: u64, payload: Value) {
    let mut envelope = request.params.clone();
    envelope.as_object_mut().unwrap().remove("args");
    envelope["payload"] = payload;
    let frame = encode(&json!({"kind":"response","id":id,"ok":true,"value":envelope})).unwrap();
    let Incoming::Response(receipt) = wire.receive(&frame_body(frame)).unwrap() else { panic!("expected response"); };
    assert_eq!(receipt.id, id);
    assert_eq!(receipt.ticket, request.ticket);
    assert_eq!(receipt.connection_epoch, EPOCH);
    panel.receive(&receipt);
}

fn exchange(panel: &mut PluginState, wire: &mut Session, request: &BusinessRequest, payload: Value) {
    let id = dispatch(wire, request);
    deliver(panel, wire, request, id, payload);
}

fn scope() -> BusinessScope {
    BusinessScope { target: None, selection: 0, active: true, epoch: EPOCH }
}

fn summary() -> Value {
    json!({"kind":"snapshot", "scope":null, "catalogState":{"state":"ready","id":"catalog-1"},
        "installedState":{"state":"unknown","id":null}, "mutationState":"idle", "mutationOperationId":null,
        "available":{"catalog":true,"installed":true,"mutation":true,"open":false}})
}

fn prepared(action: &str, source: &str) -> Value {
    json!({"kind":"confirmation","ticket":"one-use","action":action,"source":source,
        "scope":{"kind":"agent-user","id":"user-1","label":"mock user"},"risk":"Third-party code"})
}

#[test]
fn global_reads_and_retired_confirmation_use_real_panel_state() {
    let mut panel = PluginState::new(Rc::new(Cell::new(40)));
    let mut wire = interactive_wire();
    assert!(panel.outgoing.is_empty());
    assert!(Lane::ALL.into_iter().all(|lane| !panel.busy(lane)));
    panel.set_scope(scope());
    let read = take_request(&mut panel, "snapshot");
    assert_eq!(read.ticket, 41);
    let selected = BusinessScope { target: Some(ConversationTarget::new_session("/another-project".into())), selection: 12, ..scope() };
    panel.set_scope(selected.clone());
    assert!(panel.outgoing.is_empty() && panel.can_dispatch(&read));
    exchange(&mut panel, &mut wire, &read, summary());

    panel.catalog_request(false, 0, 0, String::new());
    let catalog = take_request(&mut panel, "catalog");
    assert_eq!(catalog.params["args"]["snapshotId"], "catalog-1");
    assert_eq!(catalog.params["args"]["refresh"], false);
    let catalog_id = dispatch(&mut wire, &catalog);
    panel.installed_request(0);
    let installed = take_request(&mut panel, "installed");
    let mut failed = summary();
    failed["installedState"]["state"] = json!("error");
    exchange(&mut panel, &mut wire, &installed, failed);
    assert!(!panel.installed_verified && panel.installed_error);
    deliver(&mut panel, &mut wire, &catalog, catalog_id, json!({"kind":"page","collection":"catalog","snapshotId":"catalog-1",
        "offset":0,"total":0,"items":[]}));
    assert!(panel.catalog.is_some());

    panel.prepare(Action::Install, SOURCE.into());
    let stale = take_request(&mut panel, "prepare");
    let stale_id = dispatch(&mut wire, &stale);
    panel.set_scope(BusinessScope { active: false, ..selected.clone() });
    panel.set_scope(selected);
    let read = take_request(&mut panel, "snapshot");
    assert!(panel.busy(Lane::Mutation) && !panel.can_dispatch(&stale));
    deliver(&mut panel, &mut wire, &stale, stale_id, prepared("install", SOURCE));
    assert!(!panel.busy(Lane::Mutation) && panel.confirmation.is_none());
    exchange(&mut panel, &mut wire, &read, summary());
    assert!(panel.mutation_allowed());
    assert!(panel.outgoing.is_empty());
}

#[test]
fn exact_source_install_and_remove_require_one_use_confirmation_and_retain_unknown() {
    for (action, verb) in [(Action::Install, "install"), (Action::Uninstall, "uninstall")] {
        let mut panel = PluginState::new(Rc::new(Cell::new(40)));
        let mut wire = interactive_wire();
        panel.set_scope(scope());
        let read = take_request(&mut panel, "snapshot");
        exchange(&mut panel, &mut wire, &read, summary());
        panel.confirm();
        assert!(panel.outgoing.is_empty());

        panel.prepare(action, SOURCE.into());
        let prepare = take_request(&mut panel, "prepare");
        assert_eq!(prepare.params["args"], json!({"action":verb,"source":SOURCE}));
        exchange(&mut panel, &mut wire, &prepare, prepared(verb, "npm:@mock/plugin@2"));
        assert!(panel.confirmation.is_none());
        panel.confirm();
        assert!(panel.outgoing.is_empty());

        panel.prepare(action, SOURCE.into());
        let prepare = take_request(&mut panel, "prepare");
        assert_eq!(prepare.params["args"], json!({"action":verb,"source":SOURCE}));
        exchange(&mut panel, &mut wire, &prepare, prepared(verb, SOURCE));
        let confirmation = panel.confirmation.as_ref().unwrap();
        assert_eq!(confirmation.action, action);
        assert_eq!(confirmation.source, SOURCE);
        assert_eq!(confirmation.scope.id, "user-1");
        assert_eq!(confirmation.risk, "Third-party code");
        assert!(panel.outgoing.is_empty());
        panel.confirm();
        let apply = take_request(&mut panel, "apply");
        assert_eq!(apply.params["args"], json!({"ticket":"one-use","confirmed":true}));
        assert_eq!(apply.ticket, prepare.ticket + 1);
        assert!(panel.confirmation.is_none());
        let apply_id = dispatch(&mut wire, &apply);
        panel.confirm();
        assert!(panel.outgoing.is_empty());
        panel.set_scope(BusinessScope { active: false, ..scope() });
        assert!(panel.busy(Lane::Mutation));
        let unknown = json!({"kind":"mutation","operationId":"op-1","action":verb,"state":"unknown","source":SOURCE});
        deliver(&mut panel, &mut wire, &apply, apply_id, unknown.clone());
        assert!(!panel.busy(Lane::Mutation));
        assert!(panel.outgoing.is_empty());

        panel.set_scope(scope());
        let read = take_request(&mut panel, "snapshot");
        exchange(&mut panel, &mut wire, &read, summary());
        let original = panel.operation.as_ref().unwrap();
        assert_eq!(original.action, action);
        assert_eq!(original.source, SOURCE);
        assert!(matches!(original.state, Outcome::Unknown));
        assert_eq!(panel.operation_id(), Some("op-1"));
        assert!(!panel.mutation_allowed());
        panel.prepare(action, SOURCE.into());
        panel.confirm();
        assert!(panel.outgoing.is_empty());
        panel.query_operation("op-1");
        let query = take_request(&mut panel, "operation");
        assert_eq!(query.params["args"], json!({"operationId":"op-1"}));
        exchange(&mut panel, &mut wire, &query, unknown);
        assert_eq!(panel.operation_id(), Some("op-1"));
        assert!(!panel.mutation_allowed());
        assert!(panel.outgoing.is_empty());
    }
}
