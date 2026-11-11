//! Private command receipt admission. Navigation remains separate from snapshot-gated domain actions.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Route { Settings, Models, Thinking, Auth, Sessions, NewSession, CloneSession, Trust, Quit, Debug, Plan, Yolo, Verify, Agents, Usage }
impl Route {
    fn parse(value: &str) -> Option<Self> {
        Some(match value { "settings" => Self::Settings, "models" => Self::Models, "thinking" => Self::Thinking,
            "auth" => Self::Auth, "sessions" => Self::Sessions, "new-session" => Self::NewSession,
            "clone-session" => Self::CloneSession, "trust" => Self::Trust, "quit" => Self::Quit,
            "debug" => Self::Debug, "plan" => Self::Plan, "yolo" => Self::Yolo, "verify" => Self::Verify,
            "agents" => Self::Agents, "usage" => Self::Usage, _ => return None })
    }
    fn command(raw: &str) -> Option<Self> {
        let name = raw.trim().strip_prefix('/')?.split_whitespace().next()?.to_ascii_lowercase();
        Self::parse(match name.as_str() { "model" => "models", "login" | "logout" => "auth", "new" => "new-session",
            "resume" => "sessions", "clone" => "clone-session", "stats" => "usage", other => other })
    }
    fn domain(self) -> Option<&'static str> {
        Some(match self { Self::Settings | Self::Trust | Self::Plan | Self::Yolo => "capabilities",
            Self::Models | Self::Thinking => "models", Self::Sessions | Self::CloneSession => "sessions",
            Self::Verify | Self::Agents => "workflows", Self::Usage => "usage", _ => return None })
    }
}
/// The host owner/intent are association metadata; admission authority stays in the original pipe request.
fn navigation(value: &Value, target: &Value, expected: Route) -> bool {
    let Some(v) = value.as_object() else { return false; };
    if v.keys().any(|k| !["kind", "target", "ownerId", "intentRevision", "argument", "authIntent"].contains(&k.as_str())) { return false; }
    Route::parse(value["kind"].as_str().unwrap_or("")) == Some(expected) && value["target"] == *target
        && value["ownerId"].as_u64().is_some_and(|n| n <= 9_007_199_254_740_991)
        && value["intentRevision"].as_u64().is_some_and(|n| n <= 9_007_199_254_740_991)
        && value.get("authIntent").is_none_or(|v| expected == Route::Auth && matches!(v.as_str(), Some("login" | "logout")))
        && value.get("argument").is_none_or(|v| v.as_str().is_some_and(|s| s.encode_utf16().count() <= 4096 && !s.chars().any(char::is_control)))
}
pub(super) struct Flight {
    method: ReadMethod, epoch: u64, selection: u64, visibility: u64, ui: u64, tab: u64,
    target: Value, intent: Option<Value>, route: Route,
}
#[derive(Clone)]
pub struct CommandWindowClose;
impl gpui::EventEmitter<CommandWindowClose> for ReadOnlyView {}
impl ReadOnlyView {
    pub(super) fn remember_command_intent(&mut self, ticket: u64, method: ReadMethod, params: &Value, cx: &mut Context<Self>) {
        let (raw, intent) = if method == ReadMethod::ConversationSend {
            (params["message"].as_str(), None)
        } else if method == ReadMethod::BusinessRequest && params["domain"] == "commands" && params["operation"] == "execute" {
            (params["args"]["rawSlash"].as_str(), Some(params["intentRevision"].clone()))
        } else { return; };
        let Some(raw) = raw else { return; };
        let route = Route::command(raw);
        let Some(ui) = self.command_ui_epoch.checked_add(1) else { return; };
        // A newer explicit command supersedes any older in-flight navigation.
        self.command_ui_epoch = ui;
        self.workbench.update(cx, |view, _| view.cancel_command_action());
        let Some(route) = route else { return; };
        self.command_intents.insert(ticket, Flight { method, epoch: self.epoch.unwrap_or(0), selection: self.selection,
            visibility: self.visibility, ui: self.command_ui_epoch, tab: self.workbench.read(cx).navigation_revision(),
            target: params["target"].clone(), intent, route });
    }
    pub(super) fn command_reply(&mut self, response: &Response, window: &mut Window, cx: &mut Context<Self>) {
        let Some(f) = self.command_intents.remove(&response.ticket) else { return; };
        if !self.active || !self.interactive || !self.ready || self.state != OwnerState::Ready || self.draft_close_requested
            || self.child_surface.is_some() || !self.effect_pending.is_empty() || self.epoch != Some(f.epoch)
            || response.connection_epoch != f.epoch || response.method != f.method || self.selection != f.selection
            || self.visibility != f.visibility || self.command_ui_epoch != f.ui || self.workbench.read(cx).navigation_revision() != f.tab
            || self.business_target(cx).as_ref().map(|t| t.wire(self.selection)).unwrap_or(Value::Null) != f.target { return; }
        let Ok(value) = &response.result else { return; };
        if value["target"] != f.target { return; }
        let payload = if let Some(intent) = &f.intent {
            if value["domain"] != "commands" || value["operation"] != "execute" || value["intentRevision"] != *intent { return; }
            &value["payload"]
        } else { &value["command"] };
        if payload["status"] != "display" || !navigation(&payload["navigation"], &f.target, f.route)
            || f.intent.as_ref().is_some_and(|intent| payload["navigation"]["intentRevision"] != *intent) { return; }
        self.command_ui_epoch = self.command_ui_epoch.saturating_add(1);
        self.command_feedback = crate::p4_commands::command_notice(payload);
        if let Some(domain) = f.route.domain() {
            self.business_open = true;
            self.workbench.update(cx, |view, cx| { view.open_command_page(domain, cx); });
            self.sync_panes(cx);
            let kind = payload["navigation"]["kind"].as_str().unwrap_or("");
            let argument = payload["navigation"]["argument"].as_str().unwrap_or("");
            if f.route == Route::CloneSession || (!argument.is_empty() && matches!(f.route, Route::Models | Route::Thinking | Route::Plan | Route::Yolo)) {
                self.workbench.update(cx, |view, cx| view.command_action(kind, argument, cx));
                self.notice = "已请求所属页快照；实际动作等待精确回执。";
            } else { self.notice = "已打开原生业务入口；请使用该页现有明确操作。"; }
        } else { match f.route {
            Route::Auth => {
                if !self.auth_open { self.toggle_auth(window, cx); }
                self.auth.update(cx, |view, cx| view.command_navigate(payload["navigation"]["argument"].as_str(),
                    payload["navigation"]["authIntent"].as_str().unwrap_or("login"), window, cx));
            },
            // Reuse the toolbar's local draft entry. No backend allocation/effect is manufactured.
            Route::NewSession => { self.new_conversation(cx); },
            Route::Quit => { cx.emit(CommandWindowClose); },
            Route::Debug => {
                // Existing local owner cache only; no SDK, auth or environment probe.
                self.command_debug = Some(format!("owner={:?} epoch={} selection={} pending={} interactive={}",
                    self.state, f.epoch, self.selection, self.transport_pending, self.interactive));
            }, _ => {},
        }}
        cx.notify();
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn closed_routes_and_metadata_are_exact() {
        for command in ["/settings", "/model exact-provider/model-ID", "/thinking high", "/login provider", "/logout", "/new", "/resume", "/clone", "/trust", "/quit", "/debug", "/plan off", "/yolo on", "/verify", "/agents", "/stats"] {
            assert!(Route::command(command).is_some(), "{command}");
        }
        for command in ["/tree", "/fork", "/import", "/resource", "model"] { assert!(Route::command(command).is_none()); }
        let target = json!({"cwd":"/project","selectionRevision":3});
        let good = json!({"kind":"models","target":target,"ownerId":1,"intentRevision":2,"argument":"ExactProvider/Model-ID"});
        assert!(navigation(&good, &target, Route::Models));
        assert!(!navigation(&good, &target, Route::Auth));
        let mut wrong = target.clone(); wrong["selectionRevision"] = json!(5);
        assert!(!navigation(&good, &wrong, Route::Models));
        let mut injected = good.clone(); injected["acceptedRunId"] = json!("forged");
        assert!(!navigation(&injected, &target, Route::Models));
        let mut multiline = good; multiline["argument"] = json!("id\nother");
        assert!(!navigation(&multiline, &target, Route::Models));
    }
}
