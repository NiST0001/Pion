//! Private command receipt admission. Navigation remains separate from domain actions.
use crate::agent_wire::{ReadMethod, Response};
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Route { Settings, Models, Thinking, Auth, Sessions, NewSession, CloneSession, ForkSession, Trust, Quit, Debug, Plan, Yolo, Verify, Usage }
impl Route {
    pub(crate) fn parse(value: &str) -> Option<Self> {
        Some(match value { "settings" => Self::Settings, "models" => Self::Models, "thinking" => Self::Thinking,
            "auth" => Self::Auth, "sessions" => Self::Sessions, "new-session" => Self::NewSession,
            "clone-session" => Self::CloneSession, "fork-session" => Self::ForkSession, "trust" => Self::Trust, "quit" => Self::Quit,
            "debug" => Self::Debug, "plan" => Self::Plan, "yolo" => Self::Yolo, "verify" => Self::Verify,
            "usage" => Self::Usage, _ => return None })
    }
    pub(crate) fn command(raw: &str) -> Option<Self> {
        let name = raw.trim().strip_prefix('/')?.split_whitespace().next()?.to_ascii_lowercase();
        Self::parse(match name.as_str() { "model" => "models", "login" | "logout" => "auth", "new" => "new-session",
            "resume" => "sessions", "clone" => "clone-session", "fork" => "fork-session", "stats" => "usage", other => other })
    }
    pub(crate) fn domain(self) -> Option<&'static str> {
        Some(match self { Self::Settings | Self::Trust | Self::Plan | Self::Yolo => "capabilities",
            Self::Models | Self::Thinking => "models", Self::Sessions | Self::CloneSession | Self::ForkSession => "sessions",
            Self::Verify => crate::p4_verification::DOMAIN, Self::Usage => "usage", _ => return None })
    }
}
/// Host owner/intent are association metadata; authority stays in the original pipe request.
pub(crate) fn navigation(value: &Value, target: &Value, expected: Route) -> bool {
    let Some(v) = value.as_object() else { return false; };
    if v.keys().any(|k| !["kind", "target", "ownerId", "intentRevision", "argument", "authIntent"].contains(&k.as_str())) { return false; }
    Route::parse(value["kind"].as_str().unwrap_or("")) == Some(expected) && value["target"] == *target
        && value["ownerId"].as_u64().is_some_and(|n| n <= crate::agent_wire::SAFE_INTEGER)
        && value["intentRevision"].as_u64().is_some_and(|n| n <= crate::agent_wire::SAFE_INTEGER)
        && value.get("authIntent").is_none_or(|v| expected == Route::Auth && matches!(v.as_str(), Some("login" | "logout")))
        && value.get("argument").is_none_or(|v| v.as_str().is_some_and(|s| !s.chars().any(char::is_control)))
}
pub(crate) struct Flight {
    pub method: ReadMethod, pub epoch: u64, pub selection: u64, pub visibility: u64, pub ui: u64, pub tab: u64,
    pub target: Value, pub intent: Option<Value>, pub route: Route,
}
impl Flight {
    /// Caller independently checks live owner, selection, visibility and UI epochs.
    pub(crate) fn receipt<'a>(&self, response: &'a Response) -> Option<&'a Value> {
        if response.connection_epoch != self.epoch || response.method != self.method { return None; }
        let value = response.result.as_ref().ok()?;
        if value["target"] != self.target { return None; }
        let payload = if let Some(intent) = &self.intent {
            if value["domain"] != "commands" || value["operation"] != "execute" || value["intentRevision"] != *intent { return None; }
            &value["payload"]
        } else { &value["command"] };
        if payload["status"] != "display" || !navigation(&payload["navigation"], &self.target, self.route)
            || self.intent.as_ref().is_some_and(|intent| payload["navigation"]["intentRevision"] != *intent) { return None; }
        Some(payload)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test] fn closed_routes_and_metadata_are_exact() {
        for command in ["/settings", "/model exact-provider/model-ID", "/thinking high", "/login provider", "/logout", "/new", "/resume", "/clone", "/fork", "/trust", "/quit", "/debug", "/plan off", "/yolo on", "/verify", "/stats"] {
            assert!(Route::command(command).is_some(), "{command}");
        }
        for command in ["/tree", "/import", "/resource", "/agents", "model"] { assert!(Route::command(command).is_none()); }
        let target = json!({"cwd":"/project","selectionRevision":3});
        let good = json!({"kind":"models","target":target,"ownerId":1,"intentRevision":2,"argument":"ExactProvider/Model-ID"});
        assert!(navigation(&good, &target, Route::Models));
        assert!(!navigation(&good, &target, Route::Auth));
        let mut wrong = target.clone(); wrong["selectionRevision"] = json!(5);
        assert!(!navigation(&good, &wrong, Route::Models));
        let mut injected = good.clone(); injected["acceptedRunId"] = json!("forged");
        assert!(!navigation(&injected, &target, Route::Models));
        let mut long = good.clone(); long["argument"] = json!("模型".repeat(3000));
        assert!(navigation(&long, &target, Route::Models));
        let mut multiline = good; multiline["argument"] = json!("id\nother");
        assert!(!navigation(&multiline, &target, Route::Models));
    }
    #[test] fn receipt_checks_original_envelope_and_intent() {
        let target = json!({"cwd":"/project","selectionRevision":3});
        let flight = Flight { method: ReadMethod::BusinessRequest, epoch: 4, selection: 3, visibility: 1, ui: 2, tab: 1,
            target: target.clone(), intent: Some(json!(7)), route: Route::Models };
        let mut response = Response { connection_epoch: 4, ticket: 1, id: 1, method: ReadMethod::BusinessRequest,
            result: Ok(json!({"target":target,"domain":"commands","operation":"execute","intentRevision":7,
                "payload":{"status":"display","navigation":{"kind":"models","target":target,"ownerId":1,"intentRevision":7}}})) };
        assert!(flight.receipt(&response).is_some());
        response.connection_epoch = 5; assert!(flight.receipt(&response).is_none()); response.connection_epoch = 4;
        response.result.as_mut().unwrap()["payload"]["navigation"]["intentRevision"] = json!(8);
        assert!(flight.receipt(&response).is_none());
    }
}
