//! Shared P4 panel transport. No constructor-side requests or backend creation.
#[cfg(test)]
#[path = "business_wire_tests.rs"]
mod tests;
use std::{cell::Cell, collections::BTreeMap, rc::Rc};
use serde_json::{json, Value};
use crate::{agent_wire::{AgentMethod, Response}, conversation_state::ConversationTarget};
const MAX: u64 = 9_007_199_254_740_991;
#[derive(Clone, Debug)]
pub struct BusinessRequest { pub ticket: u64, pub method: AgentMethod, pub params: Value }
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BusinessScope { pub target: Option<ConversationTarget>, pub epoch: u64, pub selection: u64, pub active: bool }
struct Pending { scope: BusinessScope, operation: String, params: Value, revision: u64 }
pub struct BusinessReply { pub operation: String, pub payload: Value, pub current: bool, pub error: bool }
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
    /// Recheck the original intent at the actual transport boundary, including
    /// hide/reopen ABA that returns to an otherwise identical scope.
    pub fn can_dispatch(&self, request: &BusinessRequest) -> bool {
        request.method == AgentMethod::BusinessRequest && self.scope.active
            && self.pending.get(&request.ticket).is_some_and(|p| p.scope == self.scope
                && p.revision == self.revision && p.params == request.params)
    }
    pub fn request(&mut self, operation: &str, args: Value) -> Option<BusinessRequest> {
        if self.busy() || !self.scope.active || self.scope.epoch == 0 || self.scope.selection == 0 || self.revision >= MAX { return None; }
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
        let current = p.scope == self.scope && self.scope.active && p.revision == self.revision;
        let value = match &response.result { Ok(value) => value, Err(_) => return Some(BusinessReply { operation: p.operation, payload: Value::Null, current, error: true }) };
        let valid = value["domain"] == p.params["domain"] && value["operation"] == p.params["operation"]
            && value["target"] == p.params["target"] && value["intentRevision"] == p.params["intentRevision"];
        Some(BusinessReply { operation: p.operation, payload: if valid { value["payload"].clone() } else { Value::Null }, current, error: !valid })
    }
    /// Synchronous proof of no transport admission, never a timeout substitute.
    pub fn rejected(&mut self, ticket: u64) { self.pending.remove(&ticket); }
    pub fn owner_closed(&mut self, epoch: u64) { self.pending.retain(|_, p| p.scope.epoch != epoch); }
}
