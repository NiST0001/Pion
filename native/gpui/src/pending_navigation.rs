//! Cache-only, connection-owned pending navigation. No SDK/history/auth queries.
use std::collections::{BTreeMap, BTreeSet};
use serde_json::Value;
use crate::agent_wire::{ReadMethod, Response};
use crate::native_paths::valid_cwd;

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(crate) struct PendingSession { pub cwd: String, pub path: String }
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(crate) enum Kind { Permissions, Questions }
impl Kind {
    pub(crate) fn method(self) -> ReadMethod { match self { Self::Permissions => ReadMethod::Permissions, Self::Questions => ReadMethod::Questions } }
    pub(crate) fn channel(self) -> &'static str { match self { Self::Permissions => "pion:tool-permission-requests", Self::Questions => "pion:extension-ui-requests" } }
}
#[derive(Clone)]
struct Snapshot { epoch: u64, kind: Kind, revision: u64 }
#[derive(Default)]
pub(crate) struct PendingNavigation {
    epoch: Option<u64>, revisions: BTreeMap<Kind, u64>,
    requests: BTreeMap<Kind, BTreeMap<String, PendingSession>>, flights: BTreeMap<u64, Snapshot>,
    unread: BTreeSet<String>,
}
fn identity(value: &Value) -> Option<PendingSession> {
    if value["source"] == "provider-auth" || value["scope"] == "global" || value["secret"] == true { return None; }
    let cwd = value["cwd"].as_str().filter(|s| valid_cwd(s))?;
    let path = value["sessionPath"].as_str().filter(|s| !s.is_empty() && !s.contains('\0') && s.encode_utf16().count() <= 4096)?;
    Some(PendingSession { cwd: cwd.into(), path: path.into() })
}
impl PendingNavigation {
    pub(crate) fn start(&mut self, epoch: u64) { if self.epoch != Some(epoch) { *self = Self { epoch: Some(epoch), ..Default::default() }; } }
    pub(crate) fn closed(&mut self, epoch: u64) { if self.epoch == Some(epoch) { *self = Self::default(); } }
    fn ingest(&mut self, kind: Kind, value: &Value) -> bool {
        let Some(array) = value.as_array() else { return false; };
        let mut requests = BTreeMap::new();
        for item in array {
            let Some(session) = identity(item) else { continue; };
            let Some(id) = item["id"].as_str().filter(|s| !s.is_empty() && !s.contains('\0')) else { continue; };
            if requests.insert(id.into(), session.clone()).is_some_and(|old| old != session) { return false; }
        }
        self.requests.insert(kind, requests); true
    }
    pub(crate) fn observe(&mut self, epoch: u64, channel: &str, value: &Value) {
        if self.epoch != Some(epoch) { return; }
        if channel == "pion:agent-unread-sessions" {
            if let Some(paths) = value.as_array().and_then(|a| a.iter().map(|v| v.as_str().map(str::to_owned)).collect::<Option<BTreeSet<_>>>()) { self.unread = paths; }
            return;
        }
        for kind in [Kind::Permissions, Kind::Questions] {
            if channel != kind.channel() { continue; }
            let Some(next) = self.revisions.get(&kind).copied().unwrap_or(0).checked_add(1) else { return; };
            // Even malformed new pushes retire an older query response.
            self.revisions.insert(kind, next); self.ingest(kind, value);
        }
    }
    pub(crate) fn snapshot(&mut self, ticket: u64, kind: Kind) -> Option<()> {
        let epoch = self.epoch?;
        let revision = self.revisions.get(&kind).copied().unwrap_or(0).checked_add(1)?;
        self.revisions.insert(kind, revision);
        self.flights.insert(ticket, Snapshot { epoch, kind, revision }); Some(())
    }
    pub(crate) fn receive(&mut self, response: &Response) -> bool {
        let Some(flight) = self.flights.get(&response.ticket) else { return false; };
        if flight.epoch != response.connection_epoch || flight.kind.method() != response.method { return false; }
        let flight = self.flights.remove(&response.ticket).unwrap();
        if self.epoch == Some(flight.epoch) && self.revisions.get(&flight.kind) == Some(&flight.revision) {
            if let Ok(value) = &response.result { self.ingest(flight.kind, value); }
        }
        true
    }
    pub(crate) fn rejected(&mut self, ticket: u64) { self.flights.remove(&ticket); }
    pub(crate) fn sessions(&self) -> BTreeMap<PendingSession, usize> {
        let mut sessions = BTreeMap::new();
        for requests in self.requests.values() { for session in requests.values() { *sessions.entry(session.clone()).or_insert(0) += 1; } }
        sessions
    }
    pub(crate) fn count(&self, cwd: &str, path: &str) -> usize {
        self.requests.values().flat_map(|r| r.values()).filter(|s| s.cwd == cwd && s.path == path).count()
    }
    pub(crate) fn is_unread(&self, path: &str) -> bool { self.unread.contains(path) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn request(id: &str, cwd: &str, path: &str) -> Value { json!({"id":id,"cwd":cwd,"sessionPath":path,"source":"extension"}) }
    #[test]
    fn aggregate_exact_scopes_auth_exclusion_and_independent_unread() {
        let mut model = PendingNavigation::default(); model.start(3);
        model.observe(3, Kind::Questions.channel(), &json!([request("a","/p","/s"), request("b","/q","/s"),
            {"id":"auth","cwd":"/p","sessionPath":"/s","source":"provider-auth"},
            {"id":"global","cwd":"/p","sessionPath":"/s","scope":"global"}, {"id":"missing","cwd":"/p"}]));
        model.observe(3, Kind::Permissions.channel(), &json!([request("permission","/p","/s")]));
        assert_eq!(model.count("/p", "/s"), 2); assert_eq!(model.sessions().len(), 2);
        model.observe(3, "pion:agent-unread-sessions", &json!(["/s"]));
        assert!(model.is_unread("/s"));
        model.observe(3, "pion:agent-unread-sessions", &json!([]));
        assert!(!model.is_unread("/s")); assert_eq!(model.count("/p", "/s"), 2);
        model.observe(4, Kind::Questions.channel(), &json!([])); assert_eq!(model.count("/p", "/s"), 2);
        model.observe(3, Kind::Questions.channel(), &json!([])); assert_eq!(model.count("/p", "/s"), 1);
    }
    #[test]
    fn push_retires_snapshot_actual_response_drains_once_and_closed_clears() {
        let mut model = PendingNavigation::default(); model.start(3); model.snapshot(8, Kind::Questions);
        model.observe(3, Kind::Questions.channel(), &json!([request("a","/p","/s")]));
        let mut response = Response { connection_epoch: 4, ticket: 8, id: 1, method: ReadMethod::Questions, result: Ok(json!([])) };
        assert!(!model.receive(&response)); assert!(model.flights.contains_key(&8));
        response.connection_epoch = 3; assert!(model.receive(&response)); assert!(!model.receive(&response));
        assert_eq!(model.count("/p", "/s"), 1); model.closed(4); assert_eq!(model.count("/p", "/s"), 1);
        model.closed(3); assert!(model.sessions().is_empty());
    }
}
