//! Independent global authentication Entity. No session scope, polling or URL
//! opener. Parent injects its existing BusinessRequest constructor (the binary's
//! business_wire is intentionally private) and subscribes to EventEmitter<R>.
//! R is the existing business_wire::BusinessRequest, not a second wire protocol.
use std::{cell::Cell, collections::{BTreeMap, BTreeSet}, rc::Rc};
use gpui::{div, prelude::*, px, Context, Entity, EventEmitter, Window};
use gpui_base::input::{Input, InputState};
use serde::Deserialize;
use serde_json::{json, Value};
use crate::{agent_wire::{AgentMethod, Response}, theme::{self, NativePalette}};

const MAX: u64 = 9_007_199_254_740_991;
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Challenge { request_id: String, method: String, title: String, secret: bool, options: Option<Vec<String>> }
#[derive(Clone, Deserialize)]
struct Link { id: String, label: String }
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Snapshot {
    availability: String, scope: String, operation_id: Option<String>, actual_pending: bool,
    phase: String, message: String, challenge: Option<Challenge>, links: Vec<Link>, open_url_availability: String,
    #[serde(default)] providers: Vec<AuthProvider>,
    #[serde(default = "unavailable")] providers_availability: String,
}
/// Public catalogue projection from an owner-bound native auth snapshot.
fn unavailable() -> String { "unavailable".into() }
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
struct Transport {
    lane_revisions: BTreeMap<&'static str, u64>,
    tickets: Rc<Cell<u64>>, epoch: u64, connected: bool, revision: u64, pending: BTreeMap<u64, Pending>, held_epochs: BTreeSet<u64>,
}
impl Transport {
    fn new(tickets: Rc<Cell<u64>>) -> Self { Self { lane_revisions: BTreeMap::new(), tickets, epoch: 0, connected: false, revision: 0, pending: BTreeMap::new(), held_epochs: BTreeSet::new() } }
    fn busy(&self, operation: &str) -> bool {
        self.pending.values().any(|p| lane(&p.operation) == lane(operation))
    }
    fn reserve(&mut self, operation: &str, args: &Value) -> Option<(u64, u64)> {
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
    fn can_dispatch(&self, ticket: u64, epoch: u64, params: &Value) -> bool {
        self.connected && epoch == self.epoch && self.pending.get(&ticket).is_some_and(|p|
            p.epoch == epoch && self.lane_revisions.get(lane(&p.operation)) == Some(&p.revision) && params["intentRevision"] == ticket
            && params["domain"] == "models" && params["target"].is_null() && params["operation"] == p.operation
            && params["args"]["operationId"].as_str() == p.operation_id.as_deref()
            && params["args"]["requestId"].as_str() == p.request_id.as_deref()
            && match &p.public_args { Some(args) => params["args"] == *args, None =>
                params["args"].as_object().is_some_and(|args| args.len() == 3)
                && params["args"]["value"].as_str().is_some_and(|value| value.len() <= 16000) })
    }
    fn receive(&mut self, response: &Response) -> Option<Result<Value, ()>> {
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
}

/// Mount once per global document owner, independently of visible session/page.
/// `new(..., |ticket, method, params| BusinessRequest { ticket, method, params })`.
/// Parent delivers only the private native projection on the real
/// ModelProviderAuthState channel. Confirmed authState/prepareAuth reads are
/// explicit; rendering, showing and session changes never initialize auth.
/// Subscribe once, then check can_dispatch at actual admission. Parent must avoid
/// logging/cloning replyAuth payloads or retaining request params after dispatch.
pub struct AuthPanel<BusinessRequest: 'static> {
    transport: Transport, make_request: fn(u64, AgentMethod, Value) -> BusinessRequest,
    providers: Option<Vec<AuthProvider>>, provider: Entity<InputState>, reply: Entity<InputState>,
    snapshot: Option<Snapshot>, message: String, palette: NativePalette, confirm_read: Option<&'static str>,
    command_provider: Option<String>,
}
impl<R: 'static> EventEmitter<R> for AuthPanel<R> {}
impl<R: 'static> AuthPanel<R> {
    pub fn new(tickets: Rc<Cell<u64>>, make_request: fn(u64, AgentMethod, Value) -> R, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self { transport: Transport::new(tickets), make_request, providers: None,
            provider: cx.new(|cx| InputState::new(window, cx).placeholder("精确提供商 ID（须确认读取目录）")),
            reply: cx.new(|cx| InputState::new(window, cx).masked(true)), snapshot: None,
            message: "全局认证 · 入口仅显示；读取目录须明确确认，可能初始化认证 runtime".into(),
            palette: NativePalette::default(), confirm_read: None, command_provider: None }
    }
    /// Local exact-provider navigation; no catalogue preparation or OAuth request.
    pub fn command_navigate(&mut self, provider: Option<&str>, intent: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.command_provider = provider.filter(|id| !id.is_empty()).map(str::to_owned);
        if let Some(id) = &self.command_provider { self.provider.update(cx, |input, cx| input.set_value(id.clone(), window, cx)); }
        self.message = format!("已打开 {intent} 入口；提供商仅精确筛选，实际认证操作请明确点击");
        self.confirm_read = None; cx.notify();
    }
    pub fn set_palette(&mut self, palette: NativePalette, cx: &mut Context<Self>) { self.palette = palette; cx.notify(); }
    fn clear_reply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // set_value also clears the editor undo/redo history.
        self.reply.update(cx, |input, cx| input.set_value("", window, cx));
    }
    /// Called only for real connection/document owner changes, never selection.
    /// Old transport pending stays held until its receipt or owner_drained proof.
    pub fn set_owner(&mut self, epoch: u64, connected: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.transport.epoch != epoch {
            self.transport.lane_revisions.clear();
            self.clear_reply(window, cx); self.providers = None; self.snapshot = None; self.confirm_read = None; self.command_provider = None;
            self.provider.update(cx, |input, cx| input.set_value("", window, cx));
            self.transport.revision = self.transport.revision.saturating_add(1);
        }
        if self.transport.connected != connected {
            self.transport.lane_revisions.clear();
            self.transport.revision = self.transport.revision.saturating_add(1);
            if !connected { self.clear_reply(window, cx); }
        }
        self.transport.epoch = epoch; self.transport.connected = connected; cx.notify();
    }
    /// Retained when hidden. Closing is no cancellation and no drain receipt.
    pub fn owner_closed(&mut self, epoch: u64, window: &mut Window, cx: &mut Context<Self>) {
        if epoch == self.transport.epoch {
            self.transport.lane_revisions.clear();
            self.transport.connected = false; self.transport.revision = self.transport.revision.saturating_add(1);
            self.clear_reply(window, cx);
        }
        cx.notify();
    }
    /// Parent calls only after actual owner transport/process/pending shutdown.
    pub fn owner_drained(&mut self, epoch: u64, cx: &mut Context<Self>) {
        self.transport.pending.retain(|_, p| p.epoch != epoch); self.transport.held_epochs.remove(&epoch); cx.notify();
    }
    pub fn can_dispatch(&self, ticket: u64, epoch: u64, params: &Value) -> bool { self.transport.can_dispatch(ticket, epoch, params) }
    /// Synchronous non-admission proof only. Sensitive drafts remain cleared.
    pub fn rejected(&mut self, ticket: u64, cx: &mut Context<Self>) {
        if let Some(pending) = self.transport.pending.remove(&ticket) {
            if pending.operation == "login" || pending.operation == "logout" { self.transport.held_epochs.remove(&pending.epoch); }
        }
        self.message = "请求未进入传输，请显式重试".into(); cx.notify();
    }
    pub fn receive(&mut self, response: &Response, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(result) = self.transport.receive(response) {
            match result { Ok(payload) => self.accept_snapshot(payload, window, cx), Err(()) => self.message = "操作失败；请显式刷新确认".into() }
        }
        cx.notify();
    }
    /// Trusted private source events carry global owner epoch, never cwd/selection.
    pub fn observe(&mut self, epoch: u64, payload: Value, window: &mut Window, cx: &mut Context<Self>) {
        if epoch == self.transport.epoch && self.transport.connected { self.accept_snapshot(payload, window, cx); cx.notify(); }
    }
    fn accept_snapshot(&mut self, payload: Value, window: &mut Window, cx: &mut Context<Self>) {
        let Ok(next) = serde_json::from_value::<Snapshot>(payload) else { self.message = "认证回执无效".into(); return; };
        if next.scope != "global" { self.message = "认证来源无效".into(); return; }
        let old_key = self.snapshot.as_ref().map(|s| (&s.operation_id, s.challenge.as_ref().map(|c| &c.request_id)));
        let new_key = Some((&next.operation_id, next.challenge.as_ref().map(|c| &c.request_id)));
        if old_key != new_key { self.clear_reply(window, cx); }
        self.reply.update(cx, |input, cx| input.set_masked(next.challenge.as_ref().is_some_and(|c| c.secret), window, cx));
        if next.actual_pending { self.transport.held_epochs.insert(self.transport.epoch); }
        else { self.transport.held_epochs.remove(&self.transport.epoch); }
        self.providers = (next.providers_availability == "available").then(|| next.providers.clone());
        self.message = next.message.clone(); self.snapshot = Some(next);
    }
    fn request(&mut self, operation: &str, args: Value, cx: &mut Context<Self>) -> bool {
        let Some((ticket, _revision)) = self.transport.reserve(operation, &args) else { return false; };
        if operation == "login" || operation == "logout" { self.transport.held_epochs.insert(self.transport.epoch); }
        // Move the reply into the sole emitted payload; pending holds metadata only.
        let params = json!({"domain":"models","operation":operation,"target":null,"args":args,"intentRevision":ticket});
        cx.emit((self.make_request)(ticket, AgentMethod::BusinessRequest, params)); cx.notify(); true
    }
    fn select_provider(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.providers.as_ref().is_some_and(|ps| ps.iter().any(|p| p.id == id)) {
            self.provider.update(cx, |input, cx| input.set_value(id.to_owned(), window, cx)); cx.notify();
        }
    }
    fn authenticate(&mut self, login: bool, cx: &mut Context<Self>) {
        if self.snapshot.as_ref().is_some_and(|s| s.actual_pending) || self.transport.held_epochs.contains(&self.transport.epoch) { return; }
        let provider = self.provider.read(cx).value().to_string();
        let Some(metadata) = self.providers.as_ref().and_then(|ps| ps.iter().find(|p| p.id == provider)) else {
            self.message = "提供商目录 unavailable，请先确认读取认证目录".into(); cx.notify(); return;
        };
        if login && self.snapshot.as_ref().is_none_or(|s| s.open_url_availability != "available") {
            self.message = "OAuth 等待真实异步系统链接端口接线".into(); cx.notify(); return;
        }
        if login && !metadata.oauth_interactive { self.message = "所选提供商 OAuth unsupported".into(); cx.notify(); return; }
        let args = if login { json!({"provider":provider,"authType":"oauth"}) } else { json!({"provider":provider}) };
        self.request(if login { "login" } else { "logout" }, args, cx);
    }
    fn submit(&mut self, selected: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(snapshot) = &self.snapshot else { return; };
        let (Some(operation), Some(challenge)) = (&snapshot.operation_id, &snapshot.challenge) else { return; };
        let value = match (challenge.method.as_str(), selected) {
            ("select", Some(value)) if challenge.options.as_ref().is_some_and(|opts| opts.contains(&value)) => value,
            ("input", None) => self.reply.read(cx).value().to_string(),
            _ => return
        };
        if value.len() > 16000 { return; }
        let args = json!({"operationId":operation,"requestId":challenge.request_id,"value":value});
        if self.request("replyAuth", args, cx) { self.clear_reply(window, cx); }
    }
}
impl<R: 'static> Render for AuthPanel<R> {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = !self.transport.connected
            || self.transport.held_epochs.iter().any(|epoch| *epoch != self.transport.epoch);
        let actual = self.snapshot.as_ref().is_some_and(|s| s.actual_pending)
            || self.transport.held_epochs.contains(&self.transport.epoch);
        let mut body = div().id("p4-global-auth").size_full().overflow_y_scroll().p_3().flex().flex_col().gap_2()
            .child(div().text_size(px(16.)).child("全局提供商认证"))
            .child(theme::button("p4-auth-refresh", "读取认证状态 / 目录…", self.palette).disabled(busy || self.transport.busy("authState"))
                .on_click(cx.listener(|this, _, _, cx| { this.confirm_read = Some("authState"); cx.notify(); })))
            .child(theme::button("p4-auth-prepare", "准备认证目录…", self.palette).disabled(busy || self.transport.busy("prepareAuth") || actual)
                .on_click(cx.listener(|this, _, _, cx| { this.confirm_read = Some("prepareAuth"); cx.notify(); })))
            .child(div().text_size(px(12.)).child(self.message.clone()))
            .child(Input::new(&self.provider))
            .child(theme::button("p4-auth-login", "登录精确提供商", self.palette).disabled(busy || self.transport.busy("login") || actual || self.providers.is_none() || self.snapshot.as_ref().is_none_or(|s| s.open_url_availability != "available"))
                .on_click(cx.listener(|this, _, _, cx| this.authenticate(true, cx))))
            .child(theme::button("p4-auth-logout", "登出精确提供商", self.palette).disabled(busy || self.transport.busy("logout") || actual || self.providers.is_none())
                .on_click(cx.listener(|this, _, _, cx| this.authenticate(false, cx))));
        if let Some(operation) = self.confirm_read {
            body = body.child("确认读取显式 SDK 根的认证目录；首次读取可能初始化认证 runtime。此操作仅准备状态，登录另行点击。")
                .child(theme::button("p4-auth-confirm", "确认读取认证目录", self.palette).disabled(busy || self.transport.busy(operation))
                    .on_click(cx.listener(move |this, _, _, cx| { this.confirm_read = None; this.request(operation, json!({}), cx); })))
                .child(theme::button("p4-auth-dismiss", "返回", self.palette)
                    .on_click(cx.listener(|this, _, _, cx| { this.confirm_read = None; cx.notify(); })));
        }
        if let Some(providers) = self.providers.clone() {
            if self.command_provider.as_ref().is_some_and(|id| !providers.iter().any(|p| &p.id == id)) {
                body = body.child("参数中的精确提供商未在当前目录中找到；保留参数，请明确重选");
            }
            for (index, provider) in providers.into_iter().enumerate().filter(|(_, p)| self.command_provider.as_ref().is_none_or(|id| &p.id == id)) {
                body = body.child(theme::button(("p4-auth-provider", index), provider.id.clone(), self.palette).disabled(busy || actual)
                    .on_click(cx.listener(move |this, _, window, cx| this.select_provider(&provider.id, window, cx))));
            }
        }
        if let Some(snapshot) = self.snapshot.clone() {
            if snapshot.availability != "available" { body = body.child(format!("认证 {}", snapshot.availability)); }
            body = body.child(format!("提供商目录 {}", snapshot.providers_availability));
            body = body.child(format!("{} · actual pending: {}", snapshot.phase, snapshot.actual_pending));
            if let Some(operation) = snapshot.operation_id {
                let cancel_operation = operation.clone();
                body = body.child(theme::button("p4-auth-cancel", "取消认证（等待实际收口）", self.palette).disabled(busy || self.transport.busy("cancelAuth") || !snapshot.actual_pending)
                    .on_click(cx.listener(move |this, _, _, cx| { this.request("cancelAuth", json!({"operationId":cancel_operation}), cx); })));
                if let Some(challenge) = snapshot.challenge {
                    body = body.child(challenge.title);
                    if challenge.method == "select" {
                        for (index, option) in challenge.options.unwrap_or_default().into_iter().enumerate() {
                            body = body.child(theme::button(("p4-auth-select", index), option.clone(), self.palette).disabled(busy || self.transport.busy("replyAuth"))
                                .on_click(cx.listener(move |this, _, window, cx| this.submit(Some(option.clone()), window, cx))));
                        }
                    } else if challenge.method == "input" {
                        body = body.child(Input::new(&self.reply))
                            .child(theme::button("p4-auth-submit", "提交本次认证回复", self.palette).disabled(busy || self.transport.busy("replyAuth"))
                                .on_click(cx.listener(|this, _, window, cx| this.submit(None, window, cx))));
                    }
                }
                for (index, link) in snapshot.links.into_iter().enumerate() {
                    let operation = operation.clone();
                    body = body.child(theme::button(("p4-auth-link", index), link.label, self.palette).disabled(busy || self.transport.busy("openAuthUrl") || snapshot.open_url_availability != "available")
                        .on_click(cx.listener(move |this, _, _, cx| { this.request("openAuthUrl", json!({"operationId":operation,"linkId":link.id}), cx); })));
                }
                if snapshot.open_url_availability != "available" { body = body.child("打开认证链接 unsupported · 等待真实异步系统端口"); }
            }
        }
        body
    }
}

#[cfg(test)]
#[path = "p4_auth_tests.rs"]
mod tests;
