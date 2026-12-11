//! Local-only page reads, independent lanes and exact pagination. No GUI or SDK.
use super::*;
use pion_native_dev::agent_wire::{AgentMethod, Response};

fn active() -> BusinessScope { BusinessScope { target: None, selection: 1, active: true, epoch: 7 } }
fn take(state: &mut PluginState, op: &str) -> BusinessRequest {
    let index = state.outgoing.iter().position(|r| r.params["operation"] == op).expect(op);
    state.outgoing.remove(index)
}
fn snapshot() -> Value {
    json!({"kind":"snapshot","scope":null,"catalogState":{"state":"ready","id":"catalog-1"},
        "installedState":{"state":"ready","id":"installed-1"},"mutationState":"idle","mutationOperationId":null,
        "available":{"catalog":true,"installed":true,"mutation":true,"open":false}})
}
fn reply(state: &mut PluginState, request: BusinessRequest, payload: Value) {
    let mut envelope = request.params.clone();
    envelope.as_object_mut().unwrap().remove("args");
    envelope["payload"] = payload;
    state.receive(&Response { id: request.ticket, ticket: request.ticket, connection_epoch: 7,
        method: AgentMethod::BusinessRequest, result: Ok(envelope) });
}
fn installed(state: &mut PluginState) {
    let request = take(state, "installed");
    reply(state, request, json!({"kind":"page","collection":"installed","snapshotId":"installed-1",
        "offset":0,"total":0,"items":[]}));
}

#[test]
fn entry_and_tab_changes_only_read_local_state() {
    let mut state = PluginState::new(Rc::new(Cell::new(40)));
    state.set_scope(active());
    assert_eq!(state.outgoing.len(), 2);
    assert!(state.busy(Lane::Status) && state.busy(Lane::Installed));
    installed(&mut state);
    let cached = take(&mut state, "catalog");
    assert_eq!(cached.params["args"]["refresh"], false);
    assert!(cached.params["args"]["snapshotId"].is_null());
    let read = take(&mut state, "snapshot");
    reply(&mut state, read, snapshot());
    reply(&mut state, cached, json!({"kind":"page","collection":"catalog","snapshotId":"catalog-1",
        "offset":0,"total":0,"items":[]}));
    // Flush the queued status capture following the successful local installed read.
    let read = take(&mut state, "snapshot");
    reply(&mut state, read, snapshot());
    state.switch_view(View::Installed);
    assert!(state.busy(Lane::Installed));
    assert!(state.outgoing.iter().all(|r| r.params["operation"] != "apply" && r.params["args"]["refresh"] != true));
}

#[test]
fn installed_paging_carries_frozen_receipt_even_back_to_zero() {
    let mut state = PluginState::new(Rc::new(Cell::new(40)));
    state.scope = active();
    for port in &mut state.ports { port.wire.set_scope(state.scope.clone()); }
    for offset in [8, 0] {
        state.installed_page_request(offset, Some("installed-1".into()));
        let request = take(&mut state, "installed");
        assert_eq!(request.params["args"]["snapshotId"], "installed-1");
        reply(&mut state, request, json!({"kind":"page","collection":"installed","snapshotId":"wrong-snapshot",
            "offset":offset,"total":0,"items":[]}));
        assert!(state.installed.is_none());
        assert!(state.installed_error);
        assert!(state.outgoing.is_empty());
    }
}

#[test]
fn empty_catalog_filter_and_explicit_network_action_stay_distinct() {
    let mut state = PluginState::new(Rc::new(Cell::new(40)));
    state.scope = active();
    for port in &mut state.ports { port.wire.set_scope(state.scope.clone()); }
    state.catalog_request(false, 0, 7, "npm:fixture".into());
    let request = take(&mut state, "catalog");
    assert_eq!(request.params["args"]["filter"], "not-installed");
    assert_eq!(request.params["args"]["refresh"], false);
    reply(&mut state, request, snapshot());
    state.catalog_request(true, 0, 0, String::new());
    let request = take(&mut state, "catalog");
    assert_eq!(request.params["args"]["refresh"], true);
    assert!(request.params["args"]["snapshotId"].is_null());
}
