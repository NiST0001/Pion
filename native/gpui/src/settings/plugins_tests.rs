//! In-memory plugin state only; no GUI, sidecar, SDK or package manager.
use super::*;
use pion_native_dev::agent_wire::{AgentMethod, Response};

const SOURCE: &str = "npm:@mock/plugin@1.2.3";
fn state() -> PluginState {
    let mut state = PluginState::new(Rc::new(Cell::new(40)));
    state.scope = BusinessScope { target: None, selection: 1, active: true, epoch: 7 };
    for port in &mut state.ports { port.wire.set_scope(state.scope.clone()); }
    state.accept_snapshot(serde_json::from_value(json!({"scope":null,"catalogState":{"state":"ready","id":"catalog-1"},
        "installedState":{"state":"unknown","id":null},"mutationState":"idle","mutationOperationId":null,
        "available":{"catalog":true,"installed":true,"mutation":true,"open":false}})).unwrap());
    state
}
fn take(state: &mut PluginState, operation: &str) -> BusinessRequest {
    assert_eq!(state.outgoing.len(), 1);
    let request = state.outgoing.pop().unwrap();
    assert!(state.can_dispatch(&request));
    assert_eq!(request.params["operation"], operation);
    assert_eq!(request.params["target"], Value::Null);
    request
}
fn reply(state: &mut PluginState, request: BusinessRequest, payload: Value) {
    let mut value = request.params.clone();
    value.as_object_mut().unwrap().remove("args");
    value["payload"] = payload;
    state.receive(&Response { id: request.ticket, ticket: request.ticket, connection_epoch: 7,
        method: AgentMethod::BusinessRequest, result: Ok(value) });
}
fn mutation(source: &str, outcome: &str) -> Value {
    json!({"kind":"mutation","operationId":"op-1","state":outcome,"action":"install","source":source})
}

#[test]
fn prepare_executes_once_and_keeps_original_pending_until_mutation_reply() {
    let mut state = state();
    state.prepare(Action::Install, SOURCE.into());
    let request = take(&mut state, "prepare");
    assert_eq!(request.params["args"], json!({"action":"install","source":SOURCE}));
    state.prepare(Action::Uninstall, SOURCE.into());
    assert!(state.outgoing.is_empty());
    state.set_scope(BusinessScope { active: false, ..state.scope.clone() });
    assert!(state.busy(Lane::Mutation));
    reply(&mut state, request, mutation(SOURCE, "succeeded"));
    assert!(!state.busy(Lane::Mutation));
    assert!(matches!(state.operation.as_ref().unwrap().state, Outcome::Succeeded));
    assert!(state.outgoing.is_empty());
}

#[test]
fn hidden_page_keeps_mutation_receipt_drafts_and_filter() {
    let mut state = state();
    state.applied_query = "npm:fixture".into();
    state.filter = 6;
    state.prepare(Action::Install, SOURCE.into());
    let request = take(&mut state, "prepare");
    state.set_scope(BusinessScope { active: false, ..state.scope.clone() });
    reply(&mut state, request, mutation(SOURCE, "failed"));
    assert!(matches!(state.operation.as_ref().unwrap().state, Outcome::Failed));
    assert_eq!(state.applied_query, "npm:fixture");
    assert_eq!(state.filter, 6);
    assert!(state.outgoing.is_empty());
}

#[test]
fn mismatched_mutation_preserves_exact_original_intent_without_resend() {
    let mut state = state();
    state.prepare(Action::Install, SOURCE.into());
    let request = take(&mut state, "prepare");
    state.set_scope(BusinessScope { active: false, ..state.scope.clone() });
    reply(&mut state, request, mutation("npm:other", "succeeded"));
    assert!(state.operation.is_none());
    assert_eq!(state.unresolved.as_ref().unwrap().0.source, SOURCE);
    assert!(state.outgoing.is_empty());
}

#[test]
fn page_validation_and_offsets_keep_exact_collection_identity() {
    let mut page: Page = serde_json::from_value(json!({"collection":"catalog","snapshotId":"catalog-1",
        "offset":8,"total":8,"items":[]})).unwrap();
    assert!(page.matches(Collection::Catalog, 8, Some("catalog-1")));
    assert!(!page.matches(Collection::Catalog, 8, Some("catalog-2")));
    assert!(!page.matches(Collection::Installed, 8, Some("catalog-1")));
    let old: Page = serde_json::from_value(json!({"collection":"catalog","snapshotId":"catalog-1",
        "offset":0,"total":0,"items":[]})).unwrap();
    page.retain_offsets(Some(&old));
    assert_eq!(page.previous_offsets, vec![0]);
}
