//! 认证纯状态，当前背景窗口无UI接线。
//! The owner supplies explicit requests and retains actual pending/drain receipts.
use std::{cell::Cell, collections::{BTreeMap, BTreeSet}, rc::Rc};
use serde::Deserialize;
use serde_json::Value;
use crate::agent_wire::{AgentMethod, Response};

const MAX: u64 = 9_007_199_254_740_991;

/// Match the host's string-length budget (UTF-16 code units).
pub fn valid_reply_length(value: &str) -> bool {
    value.encode_utf16().take(16_001).count() <= 16_000
}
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
    pub revision: Option<u64>,
    pub auth_type: Option<String>,
    pub device_code_id: Option<String>,
    #[serde(default)] pub providers: Vec<AuthProvider>,
    #[serde(default = "unavailable")] pub providers_availability: String,
}
impl Snapshot {
    pub fn device_code_identity(&self) -> Option<(&str, &str)> {
        use crate::draft_persistence::uuid_v4;
        let op = self.operation_id.as_deref().filter(|id| uuid_v4(id))?;
        let code = self.device_code_id.as_deref().filter(|id| uuid_v4(id))?;
        (self.revision.is_some() && self.availability == "available" && self.phase == "waiting"
            && self.actual_pending && self.auth_type.as_deref() == Some("oauth") && self.challenge.is_none())
            .then_some((op, code))
    }

    pub fn decode(payload: Value) -> Option<Self> {
        // Absence is legacy-compatible; a present revision must be a positive safe integer.
        if payload.get("revision").is_some_and(|r| !r.as_u64().is_some_and(|n| (1..=MAX).contains(&n))) {
            return None;
        }
        let snapshot = serde_json::from_value::<Self>(payload).ok()?;
        (snapshot.scope == "global").then_some(snapshot)
    }
}
/// This payload belongs only to an explicit reveal response. No Debug/Clone.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeviceCodeReveal {
    operation_id: String,
    device_code_id: String,
    user_code: String,
}
impl DeviceCodeReveal {
    pub fn accept(payload: Value, identity: (&str, &str)) -> Option<String> {
        let reply: Self = serde_json::from_value(payload).ok()?;
        let code = &reply.user_code;
        (identity == (reply.operation_id.as_str(), reply.device_code_id.as_str())
            && code.len() <= 32 && code.split('-').all(|part| !part.is_empty()
                && part.bytes().all(|b| b.is_ascii_alphanumeric())))
            .then_some(reply.user_code)
    }
}
fn unavailable() -> String { "unavailable".into() }
/// Public catalogue projection from an owner-bound native auth snapshot.
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthProvider {
    pub id: String,
    pub oauth_interactive: bool,
    #[serde(default)] pub api_key_interactive: bool,
}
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
            || self.held_epochs.iter().any(|epoch| *epoch != self.epoch)
            || self.pending.values().any(|p| p.epoch != self.epoch && lane(&p.operation) == "mutation") { return None; }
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
                && p.operation_id.is_some() && p.request_id.is_some()
                && params["args"]["value"].as_str().is_some_and(valid_reply_length) })
    }
    pub fn receive(&mut self, response: &Response) -> Option<Result<Value, ()>> {
        let p = self.pending.get(&response.ticket)?;
        if response.method != AgentMethod::BusinessRequest || response.connection_epoch != p.epoch { return None; }
        let p = self.pending.remove(&response.ticket)?;
        let mutation = lane(&p.operation) == "mutation";
        if !self.connected || self.epoch != p.epoch || self.lane_revisions.get(lane(&p.operation)) != Some(&p.revision) {
            if mutation { self.held_epochs.insert(p.epoch); }
            return None;
        }
        Some(match &response.result {
            Ok(v) if v["domain"] == "models" && v["operation"] == p.operation && v["target"].is_null()
                && v["intentRevision"] == response.ticket => Ok(v["payload"].clone()),
            _ => {
                if mutation { self.held_epochs.insert(p.epoch); }
                Err(())
            }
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
    pub fn request(&mut self, operation: &str, args: &Value) -> Option<(u64, u64)> {
        self.reserve(operation, args)
    }
    /// Synchronous proof that a reserved request was not admitted.
    pub fn rejected(&mut self, ticket: u64) { self.pending.remove(&ticket); }

    /// Record admitted host work independently of the RPC lane. Even an idle
    /// snapshot leaves the mutation RPC pending until its own receipt arrives.
    pub fn record_snapshot(&mut self, epoch: u64, next: &Snapshot) -> bool {
        if epoch != self.epoch || !self.connected || next.scope != "global" { return false; }
        if next.actual_pending { self.held_epochs.insert(self.epoch); }
        else { self.held_epochs.remove(&self.epoch); }
        true
    }

    pub fn observe(&mut self, epoch: u64, payload: Value) -> Option<Snapshot> {
        let next = Snapshot::decode(payload)?;
        self.record_snapshot(epoch, &next).then_some(next)
    }
}

#[cfg(test)]
#[path = "p4_auth_tests.rs"]
mod tests;
