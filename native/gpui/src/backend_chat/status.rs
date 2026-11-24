use super::{BackendChat, ConversationMode, Value};

#[derive(Debug, PartialEq, Eq)]
pub(super) struct RuntimeStatus {
    mode: Option<ConversationMode>,
    active: bool,
    model: Option<String>,
    level: Option<&'static str>,
    levels: Vec<&'static str>,
}

fn level(value: &Value) -> Option<&'static str> {
    ["off", "minimal", "low", "medium", "high", "xhigh", "max"]
        .into_iter().find(|candidate| value.as_str() == Some(*candidate))
}

impl RuntimeStatus {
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
        Some(Self { mode, active, model, level, levels })
    }
}

impl BackendChat {
    fn status(&self) -> Option<&RuntimeStatus> {
        if !self.selected_on_host() || (self.live.is_none() && self.prepared_draft().is_none()) { return None; }
        self.runtime_status.as_ref()
    }

    pub(crate) fn status_mode(&self) -> Option<ConversationMode> {
        if self.session_path().is_none() { return self.current_mode(); }
        if self.workbench_plan.values().any(|flight| self.owns_plan_mutation(flight)) { return None; }
        self.status().and_then(|status| status.mode).or_else(|| self.current_mode())
    }

    pub(crate) fn status_model(&self) -> Option<&str> { self.status()?.model.as_deref() }
    pub(crate) fn status_thinking(&self) -> Option<&'static str> { self.status()?.level }

    pub(crate) fn status_can_mode(&self) -> bool {
        if !self.selected_on_host() || self.mutation_pending() || self.busy() { return false; }
        let Some(scope) = self.selection() else { return false; };
        if scope.target.session_path.is_none() {
            return self.drafts.get(&scope.route) == Some(&scope.target) && self.admission.attempt.is_none();
        }
        self.can_send() && self.status().is_some_and(|s| s.active && s.mode == self.current_mode())
    }

    pub(crate) fn status_can_think(&self) -> bool {
        self.idle_confirmed && self.status().is_some_and(|s| s.active && s.level.is_some()
            && s.levels.iter().any(|level| Some(*level) != s.level))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
