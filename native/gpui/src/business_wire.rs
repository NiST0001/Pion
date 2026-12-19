//! Shared P4 panel transport. No constructor-side requests or backend creation.
#[cfg(test)]
#[path = "business_wire_tests.rs"]
mod tests;
use std::{cell::Cell, collections::{BTreeMap, VecDeque}, rc::Rc};
use serde_json::{json, Value};
use crate::{agent_wire::{AgentMethod, Response}, conversation_state::ConversationTarget};
use crate::agent_wire::SAFE_INTEGER as MAX;

/// Latest explicit read intent. Retired transport keeps its real slot until settlement.
#[derive(Default)]
pub struct PanelReadQueue {
    generation: u64,
    reads: VecDeque<(&'static str, Value)>,
    flight: Option<u64>,
}
impl PanelReadQueue {
    pub fn new() -> Self { Self::default() }
    pub fn restart(&mut self, reads: impl IntoIterator<Item = (&'static str, Value)>) {
        self.generation = self.generation.saturating_add(1);
        self.reads = reads.into_iter().collect();
    }
    pub fn push_front(&mut self, operation: &'static str, args: Value) {
        self.reads.push_front((operation, args));
    }
    pub fn next(&mut self, state: &mut BusinessPanelState) -> Option<BusinessRequest> {
        if self.flight.is_some() || state.busy() { return None; }
        let (operation, args) = self.reads.front()?;
        let request = state.request(operation, args.clone())?;
        self.reads.pop_front();
        self.flight = Some(self.generation);
        Some(request)
    }
    /// Settlement releases only the completed flight; explicit later reads stay queued.
    pub fn settled(&mut self) -> bool {
        self.flight.take() == Some(self.generation)
    }
    pub fn retire(&mut self) {
        self.generation = self.generation.saturating_add(1);
        self.reads.clear();
    }
    pub fn is_empty(&self) -> bool { self.reads.is_empty() && self.flight.is_none() }
}
#[derive(Clone, Debug)]
pub struct BusinessRequest { pub ticket: u64, pub method: AgentMethod, pub params: Value }
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BusinessScope { pub target: Option<ConversationTarget>, pub epoch: u64, pub selection: u64, pub active: bool }
impl BusinessScope {
    /// Visibility may change while the same selection retains its display state.
    pub(crate) fn same_selection(&self, other: &Self) -> bool {
        self.epoch == other.epoch && self.selection == other.selection && self.target == other.target
    }
}
struct Pending { scope: BusinessScope, operation: String, params: Value, revision: u64 }
pub struct BusinessReply { pub operation: String, pub payload: Value, pub current: bool, pub error: bool }
impl BusinessReply {
    /// A successful writer may have no display snapshot. Reads never acknowledge writes.
    pub fn operation_completed(&self) -> bool {
        !self.error && self.payload["operationCompleted"] == true && matches!(self.operation.as_str(),
            "setModel" | "setThinking" | "setProviderVisible" | "setSubagentSettings" | "setSubagentDefaults" | "addProvider"
            | "theme.set" | "display.set" | "session.set" | "update" | "policy.set" | "policy.reset"
            | "trust.set" | "question.set" | "plan.set" | "yolo.set" | "subagents.set"
            | "verification.start" | "verification.cancel" | "verification.policy.set" | "verification.repair")
    }
}
pub struct BusinessPanelState {
    domain: &'static str, tickets: Rc<Cell<u64>>, scope: BusinessScope,
    revision: u64, pending: BTreeMap<u64, Pending>,
}
impl BusinessPanelState {
    pub fn new(domain: &'static str, tickets: Rc<Cell<u64>>) -> Self {
        Self { domain, tickets, scope: BusinessScope { target: None, epoch: 0, selection: 0, active: false }, revision: 0, pending: BTreeMap::new() }
    }
    pub fn scope(&self) -> &BusinessScope { &self.scope }
    pub fn set_scope(&mut self, scope: BusinessScope) {
        if self.scope != scope { self.revision = self.revision.saturating_add(1); self.scope = scope; }
    }
    pub fn busy(&self) -> bool { !self.pending.is_empty() }
    fn current(&self, pending: &Pending) -> bool {
        self.scope.active && pending.scope == self.scope && pending.revision == self.revision
    }
    /// Show the requested choice while the matching settings write is in flight.
    pub(crate) fn pending_args(&self, operation: &str) -> Option<&Value> {
        let pending = self.pending.values().next()?;
        (pending.operation == operation && self.current(pending)).then(|| &pending.params["args"])
    }
    /// Recheck the original intent at the actual transport boundary, including
    /// hide/reopen ABA that returns to an otherwise identical scope.
    pub fn can_dispatch(&self, request: &BusinessRequest) -> bool {
        request.method == AgentMethod::BusinessRequest
            && self.pending.get(&request.ticket).is_some_and(|p| self.current(p) && p.params == request.params)
    }
    pub fn request(&mut self, operation: &str, args: Value) -> Option<BusinessRequest> {
        if self.busy() || !self.scope.active || self.scope.epoch == 0 || (self.scope.target.is_some() && self.scope.selection == 0) || self.revision >= MAX { return None; }
        let ticket = self.tickets.get().checked_add(1).filter(|n| *n <= MAX)?;
        self.revision += 1;
        let params = json!({"domain":self.domain,"operation":operation,"target":self.scope.target.as_ref().map(|t|t.wire(self.scope.selection)),"args":args,"intentRevision":ticket});
        self.pending.insert(ticket, Pending { scope: self.scope.clone(), operation: operation.into(), params: params.clone(), revision: self.revision });
        self.tickets.set(ticket);
        Some(BusinessRequest { ticket, method: AgentMethod::BusinessRequest, params })
    }
    pub fn receive(&mut self, response: &Response) -> Option<BusinessReply> {
        let p = self.pending.get(&response.ticket)?;
        if p.scope.epoch != response.connection_epoch || response.method != AgentMethod::BusinessRequest { return None; }
        let p = self.pending.remove(&response.ticket)?;
        let current = self.current(&p);
        let value = match &response.result { Ok(value) => value, Err(_) => return Some(BusinessReply { operation: p.operation, payload: Value::Null, current, error: true }) };
        let payload = value.get("payload").cloned();
        let error = payload.is_none();
        Some(BusinessReply { operation: p.operation, payload: payload.unwrap_or(Value::Null), current, error })
    }
    /// Synchronous proof of no transport admission, never a timeout substitute.
    pub fn rejected(&mut self, ticket: u64) { self.pending.remove(&ticket); }
    pub fn owner_closed(&mut self, epoch: u64) { self.pending.retain(|_, p| p.scope.epoch != epoch); }
}

#[cfg(test)]
mod completion_tests {
    use super::*;
    #[test]
    fn completion_marker_is_only_a_successful_writer_receipt() {
        for operation in ["setModel", "setThinking", "theme.set", "plan.set", "verification.start"] {
            let mut reply = BusinessReply { operation: operation.into(), payload: json!({"operationCompleted":true}), current: true, error: false };
            assert!(reply.operation_completed());
            reply.error = true;
            assert!(!reply.operation_completed());
        }
        for operation in ["snapshot", "pageSnapshot", "mode.get", "read", "verification.list"] {
            let reply = BusinessReply { operation: operation.into(), payload: json!({"operationCompleted":true}), current: true, error: false };
            assert!(!reply.operation_completed());
        }
    }
}
