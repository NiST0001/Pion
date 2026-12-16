use super::{BackendChat, ConversationMode, Response, Value};
use pion_native_dev::p4_capabilities::{ModeSnapshot, confirms_mode};

/// Paint only. Admission and the next command always use the confirmed snapshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SwitchPreview { Plan(bool), Yolo(bool), Subagents(bool) }

#[derive(Debug, PartialEq, Eq)]
pub(super) struct RuntimeStatus {
    mode: Option<ConversationMode>,
    pub(super) active: bool,
    subagents: Option<bool>,
    capacity: Option<u64>,
    model: Option<String>,
    level: Option<&'static str>,
    levels: Vec<&'static str>,
}

fn level(value: &Value) -> Option<&'static str> {
    crate::p4_models::THINKING_LEVELS.into_iter().find(|candidate| value.as_str() == Some(*candidate))
}

impl RuntimeStatus {
    pub(super) fn same_switches(&self, other: &Self) -> bool {
        (self.active, self.mode, self.subagents) == (other.active, other.mode, other.subagents)
    }

    pub(super) fn parse(info: &Value) -> Option<Self> {
        let status = info.get("nativeControls")?;
        let active = status["active"].as_bool()?;
        let mode = match status["mode"].as_str() {
            Some("build") => Some(ConversationMode::Build),
            Some("plan") => Some(ConversationMode::Plan),
            _ => None,
        };
        let model = crate::backend_models::state_model_label(&status["selected"]);
        let mut levels = Vec::new();
        if let Some(values) = status["levels"].as_array().filter(|v| v.len() <= 7 && model.is_some()) {
            for value in values {
                let Some(level) = level(value).filter(|level| !levels.contains(level)) else {
                    levels.clear();
                    break;
                };
                levels.push(level);
            }
        }
        let level = level(&status["thinking"]).filter(|level| levels.contains(level));
        Some(Self { mode, active, model, level, levels, capacity: status["capacity"].as_u64(), subagents: info["subagentsEnabled"].as_bool() })
    }
}

impl BackendChat {
    fn status(&self) -> Option<&RuntimeStatus> {
        if !self.selected_on_host() || (self.live.is_none() && self.prepared_draft().is_none()) { return None; }
        self.runtime_status.as_ref()
    }

    fn current_metrics(&self, sample: &Value) -> bool {
        let Some(selection) = self.selection() else { return false; };
        self.slash_mode_backend().is_some_and(|(id, _)| sample["backendId"] == id)
            && sample["cwd"] == selection.target.cwd && sample["sessionPath"].as_str() == self.session_path()
            && sample["sessionId"].as_str() == selection.target.session_id.as_deref()
    }

    pub(crate) fn metrics(&self) -> Option<&Value> {
        self.metrics.as_ref().filter(|m| self.current_metrics(m))
    }

    pub(super) fn accept_metrics(&mut self, sample: &Value) -> bool {
        if !self.current_metrics(sample)
            || sample["sample"].as_u64() <= self.metrics().and_then(|m| m["sample"].as_u64()) { return false; }
        self.metrics = Some(sample.clone());
        true
    }

    pub(crate) fn occupancy(&self) -> crate::run_metrics::Occupancy {
        let mut context = crate::run_metrics::Occupancy::from_sample(self.metrics(), self.status().and_then(|s| s.capacity));
        context.compacting_since = self.live.as_ref().filter(|_| self.selected_on_host()).and_then(|s| s.compacting_since);
        context
    }

    pub(crate) fn switch_preview(&self) -> Option<SwitchPreview> {
        let change = self.pending_mode_change()?;
        if self.slash_mode_backend()?.0 != change.backend { return None; }
        let enabled = change.params["args"]["enabled"].as_bool()?;
        match change.params["operation"].as_str()? {
            "plan.set" => Some(SwitchPreview::Plan(enabled)),
            "yolo.set" => Some(SwitchPreview::Yolo(enabled)),
            "subagents.set" => Some(SwitchPreview::Subagents(enabled)),
            _ => None,
        }
    }

    pub(crate) fn status_mode(&self) -> Option<ConversationMode> {
        if self.session_path().is_none() { return self.draft_mode(); }
        if self.slash_mode_backend().is_none() { return None; }
        // Runtime reads and command validation use only confirmed values.
        self.runtime_mode.or_else(|| self.status().and_then(|status| status.mode))
    }

    pub(crate) fn status_subagents(&self) -> Option<bool> {
        self.slash_mode_backend()?;
        self.status()?.subagents.map(|on| on && self.status_mode() == Some(ConversationMode::Build))
    }

    pub(crate) fn can_toggle_subagents(&self) -> bool {
        self.status_can_mode() && self.current_mode() == Some(ConversationMode::Build)
            && self.status_subagents().is_some()
    }

    pub(crate) fn status_yolo(&self) -> Option<bool> {
        self.slash_mode_backend()?;
        self.runtime_yolo
    }

    /// Called with a correlated reply and the existing setter's original params.
    pub(super) fn adopt_workbench_mode(&mut self, response: &Response, params: &Value) -> bool {
        let Ok(value) = &response.result else { return false; };
        let Some(operation @ ("plan.set" | "yolo.set" | "subagents.set")) = params["operation"].as_str() else { return false; };
        if value["domain"] != "capabilities" || value["operation"] != operation
            || value["target"] != params["target"] || value["intentRevision"] != params["intentRevision"] { return false; }
        let Some(snapshot) = ModeSnapshot::parse(&value["payload"]) else { return false; };
        if !confirms_mode(operation, &params["args"], &snapshot) || !self.cache_mode_snapshot(&snapshot) { return false; }
        // Fence a prior State sample without dropping its real wire flight.
        self.state_ticket = None;
        true
    }

    pub(crate) fn adopt_mode_snapshot(&mut self, snapshot: &ModeSnapshot) -> bool {
        if !snapshot.active || !self.slash_mode_backend().is_some_and(|(id, _)| id == snapshot.backend_id) { return false; }
        self.cache_mode_snapshot(snapshot)
    }

    fn cache_mode_snapshot(&mut self, snapshot: &ModeSnapshot) -> bool {
        // Build/Plan on a draft is local until first Send. Its SDK snapshot
        // can still confirm both switches independently of a branch mode.
        if self.session_path().is_some() {
            let Some(mode) = snapshot.conversation_mode() else { return false; };
            self.runtime_mode = Some(mode);
        }
        self.mode_ticket = None;
        self.runtime_yolo = Some(snapshot.yolo);
        if let Some(status) = &mut self.runtime_status {
            status.mode = snapshot.conversation_mode();
            if let Some(enabled) = snapshot.subagents { status.subagents = Some(enabled); }
        }
        true
    }

    pub(crate) fn status_model(&self) -> Option<&str> { self.status()?.model.as_deref() }
    pub(crate) fn status_thinking(&self) -> Option<&'static str> { self.status()?.level }
    pub(crate) fn status_levels(&self) -> &[&'static str] { self.status().map_or(&[], |s| &s.levels) }

    pub(crate) fn status_can_mode(&self) -> bool {
        if !self.selected_on_host() { return false; }
        let Some(scope) = self.selection() else { return false; };
        if scope.target.session_path.is_none() {
            return !self.waiting_send() && self.current_mode().is_some();
        }
        self.slash_mode_backend().is_some() && self.current_mode().is_some()
            && self.status().is_some_and(|s| s.active && s.mode == self.current_mode())
    }

    pub(crate) fn status_can_think(&self) -> bool {
        self.status().is_some_and(|s| s.active && s.level.is_some()
            && s.levels.iter().any(|level| Some(*level) != s.level))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn mode_controls_ignore_unrelated_rpc_queue_and_run_gates() {
        use super::super::{LiveSource, Pending, Selection};
        use pion_native_dev::{conversation_state::ConversationTarget, read_only_owner::ReadOnlyOwner};
        use std::{cell::RefCell, rc::Rc};
        let mut chat = BackendChat::new(Rc::new(RefCell::new(ReadOnlyOwner::new_interactive(7))), "/work".into()).unwrap();
        let scope = Selection { route: "session".into(), revision: 1, target: ConversationTarget {
            cwd: "/work".into(), session_path: Some("/sdk/session".into()), session_id: Some("session".into()),
        } };
        chat.history_test_wire = Some(super::super::history_load_tests::TestWire::default());
        chat.revision = 1;
        chat.selected = Some(scope.clone());
        chat.admission.selected = true;
        chat.live = Some(LiveSource { backend: "backend".into(), revision: 2, lifecycle: None, active: true, phase: Default::default(), compacting_since: None });
        chat.runtime_mode = Some(ConversationMode::Build);
        chat.runtime_status = RuntimeStatus::parse(&json!({"nativeControls":{"active":true,"mode":"build"}, "subagentsEnabled":true}));
        let sample = json!({"backendId":"backend","cwd":"/work","sessionPath":"/sdk/session","sessionId":"session","sample":9,"used":17});
        assert!(chat.accept_metrics(&sample));
        let mut late = sample.clone();
        late["sample"] = json!(8);
        assert!(!chat.accept_metrics(&late));
        late["sample"] = json!(10);
        late["sessionId"] = json!("other");
        assert!(!chat.accept_metrics(&late));
        assert_eq!(chat.metrics(), Some(&sample));
        assert!(chat.can_toggle_subagents());
        chat.streaming = Some(true);
        let mut other = scope.clone();
        other.route = "other".into();
        other.target.session_path = Some("/sdk/other".into());
        chat.pending.insert(10, Pending { method: super::super::Method::ConversationSend, scope: Some(other), visibility: 0,
            anchor: None, explicit_history: false, history_retired: false, runtime_changed: false });
        assert!(chat.mutation_pending() && chat.busy());
        assert!(!chat.can_send());
        assert!(chat.queue_lines().is_none());
        assert!(chat.status_can_mode());
        chat.live = None;
        assert!(chat.metrics().is_none());
        assert!(!chat.can_toggle_subagents());
        assert!(!chat.status_can_mode());
        chat.live = Some(LiveSource { backend: "backend".into(), revision: 2, lifecycle: None, active: true, phase: Default::default(), compacting_since: None });
        chat.admission.selected = false;
        assert!(!chat.status_can_mode());
    }

    #[test]
    fn status_does_not_guess_mode_or_thinking_level() {
        let mut info = json!({"nativeControls": {"active": true, "mode": "plan",
            "selected": {"provider": "p", "id": "m", "transport": "api"},
            "thinking": "high", "levels": ["off", "high"] }});
        let status = RuntimeStatus::parse(&info).unwrap();
        assert_eq!(status.mode, Some(ConversationMode::Plan));
        assert_eq!(status.level, Some("high"));
        info["nativeControls"]["mode"] = json!("PLAN");
        info["nativeControls"]["levels"] = json!(["off", "medium"]);
        let status = RuntimeStatus::parse(&info).unwrap();
        assert_eq!(status.mode, None);
        assert_eq!(status.level, None);
        assert!(RuntimeStatus::parse(&json!({"modelId": "m", "thinkingLevel": "high"})).is_none());
    }
}
