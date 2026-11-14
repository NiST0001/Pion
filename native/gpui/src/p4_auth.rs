//! 认证纯状态，当前背景窗口无UI接线。
//! The owner supplies explicit requests and retains actual pending/drain receipts.
use std::{cell::Cell, collections::{BTreeMap, BTreeSet}, rc::Rc};
use serde::Deserialize;
use serde_json::Value;
use crate::agent_wire::{AgentMethod, Response};

const MAX: u64 = 9_007_199_254_740_991;
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Challenge { pub request_id: String, pub method: String, pub title: String, pub secret: bool, pub options: Option<Vec<String>> }
#[derive(Clone, Deserialize)]
pub struct Link { pub id: String, pub label: String }
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub availability: String, pub scope: String, pub operation_id: Option<String>, pub actual_pending: bool,
    pub phase: String, pub message: String, pub challenge: Option<Challenge>, pub links: Vec<Link>, pub open_url_availability: String,
    #[serde(default)] pub providers: Vec<AuthProvider>,
    #[serde(default = "unavailable")] pub providers_availability: String,
}
fn unavailable() -> String { "unavailable".into() }
/// Public catalogue projection from an owner-bound native auth snapshot.
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthProvider { pub id: String, pub oauth_interactive: bool }
struct Pending { epoch: u64, revision: u64, operation: String, operation_id: Option<String>, request_id: Option<String>, public_args: Option<Value> }
/// No reply text/secret is retained in pending records or expected envelopes.
fn lane(operation: &str) -> &'static str {
    match operation {
        "authState" => "read", "prepareAuth" | "login" | "logout" => "mutation",
        "openAuthUrl" => "opener", "cancelAuth" => "cancel", "replyAuth" => "reply", _ => "unsupported",
    }
}
pub struct Transport {
    lane_revisions: BTreeMap<&'static str, u64>,
    tickets: Rc<Cell<u64>>, epoch: u64, connected: bool, revision: u64, pending: BTreeMap<u64, Pending>, held_epochs: BTreeSet<u64>,
}
impl Transport {
    pub fn new(tickets: Rc<Cell<u64>>) -> Self { Self { lane_revisions: BTreeMap::new(), tickets, epoch: 0, connected: false, revision: 0, pending: BTreeMap::new(), held_epochs: BTreeSet::new() } }
    pub fn busy(&self, operation: &str) -> bool {
        self.pending.values().any(|p| lane(&p.operation) == lane(operation))
    }
    pub fn reserve(&mut self, operation: &str, args: &Value) -> Option<(u64, u64)> {
        if !self.connected || self.epoch == 0 || self.busy(operation) || self.revision >= MAX || lane(operation) == "unsupported"
            || self.held_epochs.iter().any(|epoch| *epoch != self.epoch) { return None; }
        let ticket = self.tickets.get().checked_add(1).filter(|n| *n <= MAX)?;
        self.revision += 1; self.tickets.set(ticket);
        self.lane_revisions.insert(lane(operation), self.revision);
        self.pending.insert(ticket, Pending { epoch: self.epoch, revision: self.revision, operation: operation.into(),
            operation_id: args["operationId"].as_str().map(str::to_owned), request_id: args["requestId"].as_str().map(str::to_owned),
            public_args: if operation == "replyAuth" { None } else { Some(args.clone()) } });
        Some((ticket, self.revision))
    }
    pub fn can_dispatch(&self, ticket: u64, epoch: u64, params: &Value) -> bool {
        self.connected && epoch == self.epoch && self.pending.get(&ticket).is_some_and(|p|
            p.epoch == epoch && self.lane_revisions.get(lane(&p.operation)) == Some(&p.revision) && params["intentRevision"] == ticket
            && params["domain"] == "models" && params["target"].is_null() && params["operation"] == p.operation
            && params["args"]["operationId"].as_str() == p.operation_id.as_deref()
            && params["args"]["requestId"].as_str() == p.request_id.as_deref()
            && match &p.public_args { Some(args) => params["args"] == *args, None =>
                params["args"].as_object().is_some_and(|args| args.len() == 3)
                && params["args"]["value"].as_str().is_some_and(|value| value.len() <= 16000) })
    }
    pub fn receive(&mut self, response: &Response) -> Option<Result<Value, ()>> {
        let p = self.pending.get(&response.ticket)?;
        if response.method != AgentMethod::BusinessRequest || response.connection_epoch != p.epoch { return None; }
        let p = self.pending.remove(&response.ticket)?;
        if !self.connected || self.epoch != p.epoch || self.lane_revisions.get(lane(&p.operation)) != Some(&p.revision) { return None; }
        Some(match &response.result {
            Ok(v) if v["domain"] == "models" && v["operation"] == p.operation && v["target"].is_null()
                && v["intentRevision"] == response.ticket => Ok(v["payload"].clone()),
            _ => Err(())
        })
    }
    /// Retire admission on a real owner or connection change; pending survives.
    pub fn set_owner(&mut self, epoch: u64, connected: bool) {
        if self.epoch != epoch {
            self.lane_revisions.clear();
            self.revision = self.revision.saturating_add(1);
        }
        if self.connected != connected {
            self.lane_revisions.clear();
            self.revision = self.revision.saturating_add(1);
        }
        self.epoch = epoch; self.connected = connected;
    }
    pub fn owner_closed(&mut self, epoch: u64) {
        if epoch == self.epoch {
            self.lane_revisions.clear(); self.connected = false;
            self.revision = self.revision.saturating_add(1);
        }
    }
    /// Call only after the actual owner transport/process/pending shutdown.
    pub fn owner_drained(&mut self, epoch: u64) {
        self.pending.retain(|_, p| p.epoch != epoch); self.held_epochs.remove(&epoch);
    }
    /// Reserve and hold a login/logout operation as the former UI request path did.
    pub fn request(&mut self, operation: &str, args: &Value) -> Option<(u64, u64)> {
        let result = self.reserve(operation, args)?;
        if operation == "login" || operation == "logout" { self.held_epochs.insert(self.epoch); }
        Some(result)
    }
    /// Synchronous proof that a reserved request was not admitted.
    pub fn rejected(&mut self, ticket: u64) {
        if let Some(pending) = self.pending.remove(&ticket) {
            if pending.operation == "login" || pending.operation == "logout" { self.held_epochs.remove(&pending.epoch); }
        }
    }
    /// Accept only a global snapshot from the current connected owner.
    pub fn observe(&mut self, epoch: u64, payload: Value) -> Option<Snapshot> {
        if epoch != self.epoch || !self.connected { return None; }
        let next = serde_json::from_value::<Snapshot>(payload).ok()?;
        if next.scope != "global" { return None; }
        if next.actual_pending { self.held_epochs.insert(self.epoch); }
        else { self.held_epochs.remove(&self.epoch); }
        Some(next)
    }
}

#[cfg(test)]
#[path = "p4_auth_tests.rs"]
mod tests;
