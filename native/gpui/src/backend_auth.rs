//! Global auth surface for the original interactive owner. No conversation target.
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
};

use pion_native_dev::{
    agent_wire::{AgentMethod, AgentMode, Incoming, Response},
    draft_persistence::uuid_v4,
    p4_auth::{DeviceCodeReveal, Snapshot, Transport, valid_reply_length},
    read_only_owner::{OwnerEvent, OwnerState, ReadOnlyOwner},
};
use serde_json::{Value, json};

const AUTH_EVENT: &str = "pion:model-provider-auth-state";
const PAGE: usize = 4;
const STALE: &str = "认证控件已失效。";
const OFFLINE: &str = "交互后端尚未就绪。";
const NOT_SENT: &str = "认证请求未发出。";
const UNKNOWN: &str = "认证状态待确认，请手动刷新。";
const TOO_LONG: &str = "认证输入超过长度限制。";
const REFRESHING: &str = "正在刷新认证状态。";
static TEXT_GENERATIONS: AtomicU64 = AtomicU64::new(0);

/// Opaque handle for this visible incarnation of a host text request.
#[derive(Clone, Eq, PartialEq, Debug)]
pub struct TextChallenge {
    generation: u64,
    operation_id: String,
    request_id: String,
    secret: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LoginAuthType { OAuth, ApiKey }

impl LoginAuthType {
    fn as_str(self) -> &'static str {
        match self { Self::OAuth => "oauth", Self::ApiKey => "api_key" }
    }

    fn label(self) -> &'static str {
        match self { Self::OAuth => "OAuth", Self::ApiKey => "API Key" }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AuthAction {
    Close,
    Refresh,
    Prepare,
    PreviousPage,
    NextPage,
    Login(usize, LoginAuthType),
    Logout(usize),
    Confirm,
    Back,
    Cancel,
    OpenLink(usize),
    RevealDeviceCode,
    HideDeviceCode,
    ReplyOption(usize),
}

type Controls = (String, Vec<(u64, AuthAction, String)>);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Request { Read, Reveal, Prepare, Login, Logout, Cancel, OpenLink, Reply }
impl Request {
    fn operation(self) -> &'static str {
        match self {
            Self::Read | Self::Reveal => "authState", Self::Prepare => "prepareAuth", Self::Login => "login",
            Self::Logout => "logout", Self::Cancel => "cancelAuth", Self::OpenLink => "openAuthUrl",
            Self::Reply => "replyAuth",
        }
    }

    fn begins(self) -> bool { matches!(self, Self::Login | Self::Logout) }

    fn preclose(self) -> bool {
        // These two RPCs await actual host work. Node starts retirement before
        // its drain (including cancellation of the opener); never await their
        // responses as a prerequisite for sending the owner shutdown signal.
        !matches!(self, Self::Prepare | Self::OpenLink)
    }
}

struct Flight {
    request: Request,
    revision: u64,
    previous_operation: Option<String>,
    reply_request: Option<String>,
}

enum Confirmation { Prepare, Login(String, LoginAuthType), Logout(String) }

pub struct BackendAuth {
    owner: Rc<RefCell<ReadOnlyOwner>>,
    epoch: u64,
    wire: Transport,
    flights: BTreeMap<u64, Flight>,
    snapshot: Option<Snapshot>,
    visible: bool,
    token: u64,
    revision: u64,
    provider_page: usize,
    option_page: usize,
    confirm: Option<Confirmation>,
    text: Option<TextChallenge>,
    device_reveal_ticket: Option<u64>,
    revealed_device_code: Option<String>,
    submitted: BTreeMap<String, BTreeSet<String>>,
    notice: &'static str,
}

impl BackendAuth {
    pub fn new(owner: Rc<RefCell<ReadOnlyOwner>>, tickets: Rc<Cell<u64>>) -> Self {
        let epoch = owner.borrow().connection_epoch();
        Self { owner, epoch, wire: Transport::new(tickets), flights: BTreeMap::new(),
            snapshot: None, visible: false, token: 0, revision: 0, provider_page: 0,
            option_page: 0, confirm: None, text: None, device_reveal_ticket: None,
            revealed_device_code: None, submitted: BTreeMap::new(), notice: "" }
    }

    pub fn open(&mut self) -> Result<(), &'static str> {
        self.ready()?;
        self.show();
        if !self.can_read() { return Ok(()); }
        self.dispatch(Request::Read, json!({}))
    }

    fn show(&mut self) {
        self.visible = true;
        self.confirm = None;
        self.sync_text_challenge();
        self.invalidate_controls();
    }

    pub fn hide(&mut self) {
        self.visible = false;
        self.clear_device_code();
        self.text = None;
        self.confirm = None;
        self.invalidate_controls();
    }

    pub fn visible(&self) -> bool { self.visible }

    /// Retire a reveal on outer surface retirement without closing the auth panel.
    pub fn conceal_device_code(&mut self) -> bool {
        let had_code = self.device_reveal_ticket.is_some() || self.revealed_device_code.is_some();
        if had_code { self.clear_device_code(); self.invalidate_controls(); }
        had_code
    }

    pub fn revealed_device_code(&self) -> Option<&str> {
        self.device_identity()?;
        self.revealed_device_code.as_deref()
    }

    /// A refresh preserves editor identity while its read receipt is in flight.
    pub fn text_challenge(&self) -> Option<TextChallenge> {
        if !self.owner_ready() || self.busy(Request::Reply) { return None; }
        self.text.clone()
    }

    pub fn submit_text(&mut self, challenge: &TextChallenge, value: String) -> Result<(), &'static str> {
        self.ready()?;
        self.submit_text_with(challenge, value, |auth, args| auth.dispatch(Request::Reply, args))
    }

    fn submit_text_with(&mut self, challenge: &TextChallenge, value: String,
        send: impl FnOnce(&mut Self, Value) -> Result<(), &'static str>,
    ) -> Result<(), &'static str> {
        if self.text.as_ref() != Some(challenge) || self.busy(Request::Reply) { return Err(STALE); }
        if self.busy(Request::Read) { return Err(REFRESHING); }
        if !valid_reply_length(&value) { return Err(TOO_LONG); }
        let mut args = json!({"operationId":challenge.operation_id,"requestId":challenge.request_id});
        args["value"] = Value::String(value);
        self.invalidate_controls();
        send(self, args)
    }

    /// Only short wire receipts participate in preclose. The owner/Node close
    /// barrier still covers every actual operation and every admitted request.
    pub fn pending(&self) -> bool { self.flights.values().any(|f| f.request.preclose()) }

    pub fn act(&mut self, token: u64, action: AuthAction) -> Result<(), &'static str> {
        if token != self.token || !self.controls().is_some_and(|(_, controls)| {
            controls.iter().any(|(_, offered, _)| *offered == action)
        }) { return Err(STALE); }
        if action == AuthAction::Close { self.hide(); return Ok(()); }
        self.ready()?;
        self.invalidate_controls();
        let request = match action {
            AuthAction::Close => unreachable!(),
            AuthAction::Refresh => (Request::Read, json!({})),
            AuthAction::RevealDeviceCode => {
                let (operation, id) = self.device_identity().ok_or(STALE)?;
                (Request::Reveal, json!({"operationId":operation,"deviceCodeId":id}))
            }
            AuthAction::HideDeviceCode => { self.clear_device_code(); return Ok(()); }
            AuthAction::Prepare => { self.confirm = Some(Confirmation::Prepare); return Ok(()); }
            AuthAction::Back => { self.confirm = None; return Ok(()); }
            AuthAction::Login(i, auth_type) => {
                let id = self.snapshot.as_ref().and_then(|s| s.providers.get(i)).ok_or(STALE)?.id.clone();
                self.confirm = Some(Confirmation::Login(id, auth_type));
                return Ok(());
            }
            AuthAction::Logout(i) => {
                let id = self.snapshot.as_ref().and_then(|s| s.providers.get(i)).ok_or(STALE)?.id.clone();
                self.confirm = Some(Confirmation::Logout(id));
                return Ok(());
            }
            AuthAction::Confirm => match self.confirm.take().ok_or(STALE)? {
                Confirmation::Prepare => (Request::Prepare, json!({})),
                Confirmation::Login(provider, auth_type) => (Request::Login, json!({"provider":provider,"authType":auth_type.as_str()})),
                Confirmation::Logout(provider) => (Request::Logout, json!({"provider":provider})),
            },
            AuthAction::PreviousPage | AuthAction::NextPage => {
                let page = if self.snapshot.as_ref().is_some_and(|s| s.actual_pending) {
                    &mut self.option_page
                } else { &mut self.provider_page };
                *page = if action == AuthAction::NextPage { *page + PAGE } else { page.saturating_sub(PAGE) };
                return Ok(());
            }
            AuthAction::Cancel => (Request::Cancel, json!({"operationId":self.operation().ok_or(STALE)?})),
            AuthAction::OpenLink(i) => {
                let s = self.snapshot.as_ref().ok_or(STALE)?;
                let link = s.links.get(i).ok_or(STALE)?;
                (Request::OpenLink, json!({"operationId":self.operation().ok_or(STALE)?,"linkId":link.id}))
            }
            AuthAction::ReplyOption(i) => {
                let s = self.snapshot.as_ref().ok_or(STALE)?;
                let challenge = s.challenge.as_ref().ok_or(STALE)?;
                let value = challenge.options.as_ref().and_then(|v| v.get(i)).ok_or(STALE)?;
                let op = self.operation().ok_or(STALE)?;
                (Request::Reply, json!({"operationId":op,"requestId":challenge.request_id,"value":value}))
            }
        };
        self.dispatch(request.0, request.1)
    }

    pub fn controls(&self) -> Option<Controls> {
        if !self.visible || self.token == u64::MAX { return None; }
        let mut text = "提供商认证 · 全局".to_owned();
        let mut actions = Vec::new();
        let mut add = |action, label: String| actions.push((self.token, action, label));
        add(AuthAction::Close, "关闭".into());
        if !self.notice.is_empty() { text.push_str(&format!("\n{}", self.notice)); }
        if let Some(confirm) = &self.confirm {
            text.push_str(&match confirm {
                Confirmation::Prepare => "\n准备目录将初始化后端认证目录。".into(),
                Confirmation::Login(id, auth_type) => format!("\n确认使用 {} 登录 {id}？认证适用于当前配置档。", auth_type.label()),
                Confirmation::Logout(id) => format!("\n确认登出 {id}？此操作将移除当前配置档中的该提供商凭据。"),
            });
            add(AuthAction::Confirm, "确认".into());
            add(AuthAction::Back, "返回".into());
            return Some((text, actions));
        }
        let read_busy = self.busy(Request::Read);
        let opener_busy = self.busy(Request::OpenLink);
        let action_busy = self.busy(Request::Reply) || self.busy(Request::Cancel);
        if self.can_read() { add(AuthAction::Refresh, "刷新认证状态".into()); }
        if !self.flights.is_empty() { text.push_str("\n正在等待认证请求回执…"); }
        // A push describes host work, not settlement of the mutation RPC.
        if self.busy(Request::Prepare) { return Some((text, actions)); }
        if let Some(s) = &self.snapshot {
            if s.availability != "available" {
                text.push_str("\n当前后端未开放认证。");
            } else if s.actual_pending || opener_busy {
                let status = if s.phase == "cancelling" || s.phase == "cancelled" {
                    "已请求取消，等待真实操作收口。"
                } else if s.revision.is_some() && s.phase == "waiting" && self.operation().is_some() && s.auth_type.is_none() {
                    "正在登出；请等待操作收口。"
                } else { "认证操作进行中；可手动刷新进度。" };
                text.push_str(&format!("\n{status}"));
                let login = matches!(s.auth_type.as_deref(), Some("oauth" | "api_key")) && self.operation().is_some();
                let waiting = login && s.actual_pending && s.phase == "waiting";
                if login && s.actual_pending && !self.busy(Request::Cancel)
                    && (waiting || (opener_busy && matches!(s.phase.as_str(), "completed" | "failed"))) {
                    add(AuthAction::Cancel, "取消当前认证操作".into());
                }
                if waiting {
                    if self.device_identity().is_some() {
                        text.push_str("\n请在打开的认证页面输入设备代码。");
                        if self.revealed_device_code.is_some() {
                            add(AuthAction::HideDeviceCode, "隐藏设备代码".into());
                        } else if !read_busy {
                            add(AuthAction::RevealDeviceCode, "显示设备代码".into());
                        }
                    }
                    if !opener_busy && !action_busy && !read_busy
                        && self.notice != UNKNOWN && s.auth_type.as_deref() == Some("oauth")
                        && s.open_url_availability == "available" {
                        for (i, link) in s.links.iter().enumerate() {
                            if uuid_v4(&link.id) { add(AuthAction::OpenLink(i), format!("打开认证页面 {}", i + 1)); }
                        }
                    }
                    if let Some(challenge) = &s.challenge {
                        if !challenge.secret && challenge.method == "select" && !action_busy && !read_busy
                            && self.notice != UNKNOWN && uuid_v4(&challenge.request_id)
                            && self.operation().is_some_and(|op| !self.was_submitted(op, &challenge.request_id)) {
                            if let Some(options) = &challenge.options {
                                text.push_str("\n请选择认证选项。");
                                let start = self.option_page;
                                for (i, value) in options.iter().enumerate().skip(start).take(PAGE) {
                                    if !value.trim().is_empty() && !value.chars().any(char::is_control) {
                                        add(AuthAction::ReplyOption(i), format!("提交：{value}"));
                                    }
                                }
                                page_controls(start, options.len(), &mut add);
                            }
                        }
                    }
                }
            } else {
                text.push_str(match s.phase.as_str() {
                    "completed" => "\n认证操作已收口。",
                    "failed" => "\n认证操作失败。",
                    "cancelled" => "\n取消请求已收口；凭据状态请手动刷新确认。",
                    _ => "",
                });
                if !action_busy && !read_busy && self.notice != UNKNOWN {
                    if s.providers_availability == "available" {
                        let total = s.providers.len();
                        let start = self.provider_page;
                        text.push_str(&format!("\n提供商 {}–{} / {total}", if total == 0 { 0 } else { start + 1 }, (start + PAGE).min(total)));
                        if s.open_url_availability != "available" { text.push_str("\n后端外链端口不可用，OAuth 登录已关闭。"); }
                        for (i, provider) in s.providers.iter().enumerate().skip(start).take(PAGE) {
                            if provider.oauth_interactive && s.open_url_availability == "available" {
                                add(AuthAction::Login(i, LoginAuthType::OAuth), format!("OAuth 登录 {}", provider.id));
                            }
                            if provider.api_key_interactive {
                                add(AuthAction::Login(i, LoginAuthType::ApiKey), format!("API Key 登录 {}", provider.id));
                            }
                            add(AuthAction::Logout(i), format!("登出 {}", provider.id));
                        }
                        page_controls(start, total, &mut add);
                    } else {
                        text.push_str("\n提供商目录尚未准备。读取状态不会初始化目录。");
                        add(AuthAction::Prepare, "准备认证目录…".into());
                    }
                }
            }
        }
        Some((text, actions))
    }

    pub fn owner_event(&mut self, event: &OwnerEvent) {
        match event {
            OwnerEvent::Ready { epoch } if *epoch == self.epoch => { let _ = self.ready(); }
            OwnerEvent::Fault { epoch, .. } if *epoch == self.epoch => {
                self.wire.owner_closed(*epoch);
                self.hide();
            }
            OwnerEvent::Closed { epoch } if *epoch == self.epoch => self.owner_joined(),
            OwnerEvent::Rejected { ticket } if self.flights.remove(ticket).is_some() => {
                self.wire.rejected(*ticket);
                if self.device_reveal_ticket == Some(*ticket) { self.clear_device_code(); }
                self.confirm = None;
                self.invalidate_controls();
                if self.notice != UNKNOWN { self.notice = NOT_SENT; }
                self.sync_text_challenge();
            }
            OwnerEvent::Response(response) => self.receive(response),
            OwnerEvent::Domain(Incoming::Event { connection_epoch, channel, value, .. })
                if *connection_epoch == self.epoch && channel == AUTH_EVENT => {
                // The Node host emits the same typed projection as authState.
                // Update even while hidden, without opening the panel or sending RPCs.
                if !Snapshot::decode(value.clone()).is_some_and(|s| self.observe(s)) {
                    self.unconfirmed();
                }
            }
            _ => {}
        }
    }

    /// The original owner joined. This retires UI admission and wire receipts;
    /// shutdown verification remains the owner's responsibility.
    pub fn owner_joined(&mut self) {
        self.wire.owner_closed(self.epoch);
        self.wire.owner_drained(self.epoch);
        self.flights.clear();
        self.snapshot = None;
        self.submitted.clear();
        self.epoch = 0;
        self.hide();
    }

    fn owner_ready(&self) -> bool {
        let owner = self.owner.borrow();
        self.epoch != 0 && owner.connection_epoch() == self.epoch
            && owner.mode() == AgentMode::Interactive && owner.state() == OwnerState::Ready
    }

    fn ready(&mut self) -> Result<(), &'static str> {
        let available = self.owner_ready();
        self.wire.set_owner(self.epoch, available);
        if available { Ok(()) } else { self.text = None; self.clear_device_code(); Err(OFFLINE) }
    }

    fn busy(&self, r: Request) -> bool { self.wire.busy(r.operation()) }

    fn can_read(&self) -> bool { !self.pending() }

    fn invalidate_controls(&mut self) { self.token = self.token.saturating_add(1); }

    fn operation(&self) -> Option<&str> { self.snapshot.as_ref()?.operation_id.as_deref() }

    fn clear_device_code(&mut self) {
        self.device_reveal_ticket = None;
        self.revealed_device_code = None;
    }

    fn device_identity(&self) -> Option<(&str, &str)> {
        if !self.visible || self.notice == UNKNOWN || self.busy(Request::Cancel) { return None; }
        self.snapshot.as_ref()?.device_code_identity()
    }

    fn was_submitted(&self, operation: &str, request: &str) -> bool {
        self.submitted.get(operation).is_some_and(|requests| requests.contains(request))
    }

    fn text_identity(&self) -> Option<(&str, &str, bool)> {
        if !self.visible || self.confirm.is_some() || self.notice == UNKNOWN || self.busy(Request::Cancel) {
            return None;
        }
        let snapshot = self.snapshot.as_ref()?;
        let operation = self.operation()?;
        let challenge = snapshot.challenge.as_ref()?;
        (snapshot.availability == "available" && matches!(snapshot.auth_type.as_deref(), Some("oauth" | "api_key"))
            && snapshot.actual_pending && snapshot.phase == "waiting" && challenge.method == "input"
            && uuid_v4(operation) && uuid_v4(&challenge.request_id)
            && !self.was_submitted(operation, &challenge.request_id))
            .then_some((operation, &challenge.request_id, challenge.secret))
    }

    fn sync_text_challenge(&mut self) {
        let Some((op, request, secret)) = self.text_identity() else { self.text = None; return; };
        if self.text.as_ref().is_some_and(|c| c.operation_id == op && c.request_id == request && c.secret == secret) {
            return;
        }
        self.text = TEXT_GENERATIONS.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
            .ok().map(|generation| TextChallenge { generation, operation_id: op.into(), request_id: request.into(), secret });
    }

    fn dispatch(&mut self, request: Request, args: Value) -> Result<(), &'static str> {
        let operation = request.operation();
        let (ticket, _) = self.wire.request(operation, &args).ok_or(NOT_SENT)?;
        let reply_request = if request == Request::Reply { args["requestId"].as_str().map(str::to_owned) } else { None };
        let mut params = json!({"domain":"models","operation":operation,"target":null,"intentRevision":ticket});
        params["args"] = args;
        if !self.wire.can_dispatch(ticket, self.epoch, &params)
            || self.owner.borrow_mut().request(AgentMethod::BusinessRequest, params, ticket).is_err() {
            self.wire.rejected(ticket);
            if self.notice != UNKNOWN { self.notice = NOT_SENT; }
            return Err(NOT_SENT);
        }
        self.record_admission(ticket, request, reply_request);
        Ok(())
    }

    fn record_admission(&mut self, ticket: u64, request: Request, reply_request: Option<String>) {
        // A read already underway may have sampled pre-action state.
        if !matches!(request, Request::Read | Request::Reveal) { self.revision = self.revision.saturating_add(1); }
        let previous_operation = self.operation().map(str::to_owned);
        if let Some((op, id)) = previous_operation.as_ref().zip(reply_request.as_ref()) {
            // Admitted replies are single-use even if the outcome is unknown.
            self.submitted.entry(op.clone()).or_default().insert(id.clone());
            self.sync_text_challenge();
        }
        if request == Request::Cancel { self.text = None; self.clear_device_code(); }
        if request == Request::Reveal { self.device_reveal_ticket = Some(ticket); }
        self.flights.insert(ticket, Flight { request, revision: self.revision, previous_operation, reply_request });
    }

    fn receive(&mut self, response: &Response) {
        if response.method != AgentMethod::BusinessRequest || response.connection_epoch != self.epoch { return; }
        let Some(flight) = self.flights.remove(&response.ticket) else { return; };
        self.invalidate_controls();
        if flight.request == Request::Reveal {
            let payload = self.wire.receive(response).and_then(Result::ok);
            if self.device_reveal_ticket != Some(response.ticket) { return; }
            self.device_reveal_ticket = None;
            self.revealed_device_code = payload.zip(self.device_identity())
                .and_then(|(data, identity)| DeviceCodeReveal::accept(data, identity));
            if self.revealed_device_code.is_none() { self.unconfirmed(); }
            return;
        }
        let current = flight.revision == self.revision;
        let prior = flight.previous_operation.as_deref();
        let same_reply = self.operation() == prior && flight.reply_request.as_deref().is_some_and(|id|
            self.snapshot.as_ref().and_then(|s| s.challenge.as_ref()).is_some_and(|c| c.request_id == id));
        let Some(snapshot) = self.wire.receive(response).and_then(Result::ok).and_then(Snapshot::decode) else {
            if current || same_reply || flight.request == Request::Prepare || (flight.request.begins() && self.operation() == prior) {
                self.unconfirmed();
            }
            return;
        };
        if self.stale_snapshot(&snapshot) { return; }
        let next = snapshot.operation_id.as_deref();
        let versioned = snapshot.revision.is_some();
        if (flight.request.begins() && (next == prior || !next.is_some_and(uuid_v4)))
            || (matches!(flight.request, Request::Cancel | Request::OpenLink | Request::Reply) && next != prior) {
            if current || same_reply || (versioned && flight.request != Request::Reply) { self.unconfirmed(); }
            return;
        }
        // Only legacy hosts need the arrival-order fallback. A synchronous
        // pre-begin notification can still describe the previous operation.
        let new_begin = flight.request.begins() && next.is_some() && next != prior && self.operation() == prior;
        if versioned || current || new_begin {
            if !self.observe(snapshot) { self.unconfirmed(); }
        } else if flight.request == Request::Cancel && self.operation() == prior
            && self.snapshot.as_ref().is_some_and(|s| s.phase == "waiting") {
            self.unconfirmed();
        }
    }

    fn stale_snapshot(&self, s: &Snapshot) -> bool {
        // Once versioned snapshots arrive, unversioned payloads have no authority.
        self.snapshot.as_ref().and_then(|s| s.revision)
            .is_some_and(|last| s.revision.is_none_or(|next| next <= last))
    }

    fn observe(&mut self, mut s: Snapshot) -> bool {
        if self.stale_snapshot(&s) { return true; }
        if self.epoch == 0 || !s.operation_id.as_deref().is_none_or(uuid_v4)
            || (s.actual_pending && s.phase == "waiting" && s.operation_id.is_none())
            || !self.wire.record_snapshot(self.epoch, &s) {
            return false;
        }
        // Provider-controlled prompt copy can include an authorization code.
        s.message = String::new();
        if let Some(challenge) = &mut s.challenge {
            challenge.title = String::new();
            if challenge.secret || challenge.method != "select" { challenge.options = None; }
        }
        let same_challenge = s.challenge.as_ref().zip(self.snapshot.as_ref().and_then(|s| s.challenge.as_ref()))
            .is_some_and(|(a, b)| a.request_id == b.request_id);
        if !same_challenge || s.challenge.as_ref().and_then(|c| c.options.as_ref())
            .is_none_or(|options| self.option_page >= options.len()) { self.option_page = 0; }
        if self.provider_page >= s.providers.len() { self.provider_page = 0; }
        if s.device_code_identity() != self.snapshot.as_ref().and_then(Snapshot::device_code_identity) {
            self.clear_device_code();
        }
        self.snapshot = Some(s);
        self.revision = self.revision.saturating_add(1);
        self.notice = "";
        self.confirm = None;
        self.sync_text_challenge();
        self.invalidate_controls();
        true
    }

    fn unconfirmed(&mut self) {
        self.revision = self.revision.saturating_add(1);
        self.notice = UNKNOWN;
        self.clear_device_code();
        self.text = None;
        self.confirm = None;
        self.invalidate_controls();
    }
}

fn page_controls(start: usize, total: usize, add: &mut impl FnMut(AuthAction, String)) {
    if start > 0 { add(AuthAction::PreviousPage, "上一页".into()); }
    if start + PAGE < total { add(AuthAction::NextPage, "下一页".into()); }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OP: &str = "00000000-0000-4000-8000-000000000001";
    const CHALLENGE: &str = "00000000-0000-4000-8000-000000000002";

    fn adapter() -> BackendAuth {
        let owner = Rc::new(RefCell::new(ReadOnlyOwner::new_interactive(7)));
        let mut auth = BackendAuth::new(owner, Rc::new(Cell::new(0)));
        auth.wire.set_owner(7, true);
        auth.visible = true;
        auth
    }

    fn state(phase: &str, pending: bool) -> Value {
        json!({"availability":"available","scope":"global","operationId":OP,"authType":"oauth",
            "actualPending":pending,"phase":phase,"message":"","challenge":null,
            "links":[],"openUrlAvailability":"available"})
    }

    fn event(auth: &mut BackendAuth, epoch: u64, value: Value) {
        auth.owner_event(&OwnerEvent::Domain(Incoming::Event { connection_epoch: epoch,
            sequence: 1, channel: AUTH_EVENT.into(), value }));
    }

    fn preload(auth: &mut BackendAuth, request: Request, args: Value) -> u64 {
        let (ticket, _) = auth.wire.request(request.operation(), &args).unwrap();
        let reply_request = if request == Request::Reply { args["requestId"].as_str().map(str::to_owned) } else { None };
        auth.record_admission(ticket, request, reply_request);
        ticket
    }

    fn offered(auth: &BackendAuth, action: AuthAction) -> bool {
        auth.controls().unwrap().1.iter().any(|(_, a, _)| *a == action)
    }

    #[test]
    fn device_code_is_revealed_only_by_its_live_visible_reply() {
        const DEVICE: &str = "00000000-0000-4000-8000-000000000003";
        const CODE: &str = "Ab12-Cd34";
        let mut auth = adapter();
        let mut waiting = state("waiting", true);
        waiting["revision"] = json!(1);
        waiting["deviceCodeId"] = json!(DEVICE);
        waiting["userCode"] = json!("IGNORED");
        event(&mut auth, 7, waiting.clone());
        assert!(offered(&auth, AuthAction::RevealDeviceCode));
        assert!(!auth.controls().unwrap().0.contains("IGNORED"));
        let args = json!({"operationId":OP,"deviceCodeId":DEVICE});
        let reply = |ticket| Response { connection_epoch: 7, ticket, id: 1,
            method: AgentMethod::BusinessRequest, result: Ok(json!({"domain":"models",
                "operation":"authState","intentRevision":ticket,"target":null,
                "payload":{"operationId":OP,"deviceCodeId":DEVICE,"userCode":CODE}})) };
        let ticket = preload(&mut auth, Request::Reveal, args.clone());
        auth.hide();
        auth.show();
        auth.receive(&reply(ticket));
        assert!(!auth.controls().unwrap().0.contains(CODE));
        let ticket = preload(&mut auth, Request::Reveal, args.clone());
        auth.receive(&reply(ticket));
        assert_eq!(auth.revealed_device_code(), Some(CODE));
        assert!(!auth.controls().unwrap().0.contains(CODE));
        assert!(offered(&auth, AuthAction::HideDeviceCode));
        auth.conceal_device_code();
        assert!(auth.revealed_device_code().is_none());
        assert!(offered(&auth, AuthAction::RevealDeviceCode));
        let ticket = preload(&mut auth, Request::Reveal, args);
        auth.receive(&reply(ticket));
        assert_eq!(auth.revealed_device_code(), Some(CODE));
        waiting["revision"] = json!(2);
        waiting["deviceCodeId"] = json!(CHALLENGE);
        event(&mut auth, 7, waiting);
        assert!(!auth.controls().unwrap().0.contains(CODE));
        assert!(auth.revealed_device_code.is_none());
        let ticket = preload(&mut auth, Request::Reveal, json!({"operationId":OP,"deviceCodeId":CHALLENGE}));
        let mut ended = state("completed", false);
        ended["revision"] = json!(3);
        event(&mut auth, 7, ended);
        auth.receive(&reply(ticket));
        assert!(!offered(&auth, AuthAction::RevealDeviceCode));
        assert!(auth.revealed_device_code.is_none());
    }

    #[test]
    fn hidden_progress_wins_over_inflight_read_and_old_controls() {
        let mut auth = adapter();
        event(&mut auth, 7, state("waiting", true));
        let old = auth.token;
        assert!(offered(&auth, AuthAction::Cancel));
        let ticket = preload(&mut auth, Request::Read, json!({}));
        auth.hide();
        event(&mut auth, 8, state("completed", false));
        assert!(auth.snapshot.as_ref().unwrap().actual_pending);
        event(&mut auth, 7, state("completed", false));
        auth.owner_event(&OwnerEvent::Response(Response { connection_epoch: 7, ticket, id: 1,
            method: AgentMethod::BusinessRequest, result: Ok(json!({"domain":"models",
                "operation":"authState","intentRevision":ticket,"target":null,"payload":state("waiting", true)})) }));
        assert!(!auth.pending());
        assert!(!auth.visible());
        assert_eq!(auth.snapshot.as_ref().unwrap().phase, "completed");
        auth.visible = true;
        assert_eq!(auth.act(old, AuthAction::Cancel), Err(STALE));
    }

    #[test]
    fn versioned_reply_beats_idle_push_and_older_or_equal_pushes_cannot_regress_it() {
        let mut auth = adapter();
        let mut idle = state("idle", false);
        idle["operationId"] = Value::Null;
        idle["authType"] = Value::Null;
        idle["revision"] = json!(1);
        event(&mut auth, 7, idle.clone());
        assert!(offered(&auth, AuthAction::Prepare));
        let ticket = preload(&mut auth, Request::Logout, json!({"provider":"provider"}));
        idle["revision"] = json!(2);
        event(&mut auth, 7, idle.clone());
        assert!(auth.pending());
        assert!(!offered(&auth, AuthAction::Prepare));

        let mut waiting = state("waiting", true);
        waiting["authType"] = Value::Null;
        waiting["revision"] = json!(3);
        auth.owner_event(&OwnerEvent::Response(Response { connection_epoch: 7, ticket, id: 1,
            method: AgentMethod::BusinessRequest, result: Ok(json!({"domain":"models",
                "operation":"logout","intentRevision":ticket,"target":null,"payload":waiting})) }));
        assert!(!auth.pending());
        assert!(!offered(&auth, AuthAction::Cancel));
        let token = auth.token;
        event(&mut auth, 7, idle.clone());
        idle["revision"] = json!(3);
        event(&mut auth, 7, idle);
        assert_eq!(auth.token, token);
        assert!(auth.snapshot.as_ref().unwrap().actual_pending);

        let ticket = preload(&mut auth, Request::Read, json!({}));
        let mut progress = state("waiting", true);
        progress["authType"] = Value::Null;
        progress["revision"] = json!(4);
        event(&mut auth, 7, progress);
        let mut completed = state("completed", false);
        completed["authType"] = Value::Null;
        completed["revision"] = json!(5);
        auth.owner_event(&OwnerEvent::Response(Response { connection_epoch: 7, ticket, id: 2,
            method: AgentMethod::BusinessRequest, result: Ok(json!({"domain":"models",
                "operation":"authState","intentRevision":ticket,"target":null,"payload":completed})) }));
        assert_eq!(auth.snapshot.as_ref().unwrap().phase, "completed");
    }

    fn text_state(revision: u64, id: &str, secret: bool) -> Value {
        let mut snapshot = state("waiting", true);
        snapshot["revision"] = json!(revision);
        snapshot["challenge"] = json!({"requestId":id,"method":"input","secret":secret,
            "title":"PRIVATE-PROMPT","placeholder":"PRIVATE-HINT"});
        snapshot
    }

    #[test]
    fn provider_login_choice_keeps_the_selected_auth_type_without_requiring_api_key_links() {
        let mut auth = adapter();
        let mut idle = state("idle", false);
        idle["operationId"] = Value::Null;
        idle["authType"] = Value::Null;
        idle["providersAvailability"] = json!("available");
        idle["providers"] = json!([
            {"id":"both","oauthInteractive":true,"apiKeyInteractive":true},
            {"id":"key-only","oauthInteractive":false,"apiKeyInteractive":true},
            {"id":"oauth-only","oauthInteractive":true,"apiKeyInteractive":false}
        ]);
        event(&mut auth, 7, idle.clone());
        assert!(offered(&auth, AuthAction::Login(0, LoginAuthType::OAuth)));
        assert!(offered(&auth, AuthAction::Login(0, LoginAuthType::ApiKey)));
        assert!(offered(&auth, AuthAction::Login(1, LoginAuthType::ApiKey)));
        assert!(!offered(&auth, AuthAction::Login(1, LoginAuthType::OAuth)));
        assert!(!offered(&auth, AuthAction::Login(2, LoginAuthType::ApiKey)));
        idle["openUrlAvailability"] = json!("unsupported");
        event(&mut auth, 7, idle);
        assert!(offered(&auth, AuthAction::Login(0, LoginAuthType::ApiKey)));
        assert!(offered(&auth, AuthAction::Login(1, LoginAuthType::ApiKey)));
        assert!(!offered(&auth, AuthAction::Login(0, LoginAuthType::OAuth)));
        for (auth_type, wire_type, label) in [
            (LoginAuthType::OAuth, "oauth", "OAuth"),
            (LoginAuthType::ApiKey, "api_key", "API Key"),
        ] {
            auth.confirm = Some(Confirmation::Login("both".into(), auth_type));
            assert!(auth.controls().unwrap().0.contains(label));
            assert_eq!(auth_type.as_str(), wire_type);
        }
    }

    #[test]
    fn api_key_and_oauth_inputs_share_private_challenge_lifecycle() {
        for auth_type in ["api_key", "oauth"] {
            let mut auth = adapter();
            let mut waiting = text_state(1, CHALLENGE, true);
            waiting["authType"] = json!(auth_type);
            waiting["openUrlAvailability"] = json!("unsupported");
            event(&mut auth, 7, waiting.clone());
            let challenge = auth.text.clone().unwrap();
            assert!(offered(&auth, AuthAction::Cancel));
            assert!(!auth.controls().unwrap().0.contains("PRIVATE-"));
            auth.submit_text_with(&challenge, "LOCAL-KEY-OR-CODE".into(), |auth, args| {
                assert_eq!(args, json!({"operationId":OP,"requestId":CHALLENGE,"value":"LOCAL-KEY-OR-CODE"}));
                preload(auth, Request::Reply, args);
                Ok(())
            }).unwrap();
            assert!(auth.text.is_none());
            assert!(!auth.controls().unwrap().0.contains("LOCAL-KEY-OR-CODE"));
            waiting["revision"] = json!(2);
            event(&mut auth, 7, waiting);
            assert!(auth.text.is_none());
            auth.hide();
            auth.show();
            assert!(auth.text.is_none());
        }
    }

    #[test]
    fn text_challenge_survives_refresh_but_not_reopen_replacement_or_cancel() {
        let mut auth = adapter();
        event(&mut auth, 7, text_state(1, CHALLENGE, false));
        let first = auth.text.clone().unwrap();
        let ticket = preload(&mut auth, Request::Read, json!({}));
        assert_eq!(auth.text.as_ref(), Some(&first));
        assert_eq!(auth.submit_text_with(&first, String::new(), |_, _| panic!("dispatch during refresh")), Err(REFRESHING));
        auth.receive(&Response { connection_epoch: 7, ticket, id: 1,
            method: AgentMethod::BusinessRequest, result: Ok(json!({"domain":"models",
                "operation":"authState","intentRevision":ticket,"target":null,"payload":text_state(2, CHALLENGE, false)})) });
        assert_eq!(auth.text.as_ref(), Some(&first));
        let display = auth.controls().unwrap().0;
        assert!(!display.contains("PRIVATE-"));
        assert!(!display.contains("专用认证输入界面"));
        assert!(!format!("{first:?}").contains("PRIVATE-"));

        auth.hide();
        assert!(auth.text.is_none());
        auth.show();
        let reopened = auth.text.clone().unwrap();
        assert_ne!(first, reopened);
        assert_eq!(auth.submit_text_with(&first, String::new(), |_, _| panic!("stale dispatch")), Err(STALE));
        event(&mut auth, 7, text_state(3, CHALLENGE, true));
        let replacement = auth.text.clone().unwrap();
        assert_ne!(replacement, reopened);
        assert_eq!(auth.submit_text_with(&reopened, String::new(), |_, _| panic!("stale dispatch")), Err(STALE));

        let cancel = preload(&mut auth, Request::Cancel, json!({"operationId":OP}));
        event(&mut auth, 7, text_state(4, CHALLENGE, true));
        assert!(auth.text.is_none());
        assert_eq!(auth.submit_text_with(&replacement, String::new(), |_, _| panic!("cancelled dispatch")), Err(STALE));
        auth.owner_event(&OwnerEvent::Rejected { ticket: cancel });
        assert_ne!(auth.text.as_ref().unwrap(), &replacement);
    }

    #[test]
    fn text_reply_is_private_once_only_and_new_challenge_recovers_after_unknown() {
        const NEXT: &str = "00000000-0000-4000-8000-000000000003";
        let mut auth = adapter();
        event(&mut auth, 7, text_state(1, CHALLENGE, true));
        let challenge = auth.text.clone().unwrap();
        // The real owner is dormant: public submission must reject before dispatch.
        assert!(auth.text_challenge().is_none());
        assert_eq!(auth.submit_text(&challenge, "private".into()), Err(OFFLINE));
        auth.wire.set_owner(7, true); // Resume the in-memory transport fixture.
        event(&mut auth, 7, text_state(2, CHALLENGE, true));
        let challenge = auth.text.clone().unwrap();
        assert_eq!(auth.submit_text_with(&challenge, "🙂".repeat(8_001), |_, _| panic!("oversize dispatch")), Err(TOO_LONG));
        assert_eq!(auth.text.as_ref(), Some(&challenge));
        let mut ticket = 0;
        auth.submit_text_with(&challenge, " PRIVATE-REPLY ".into(), |auth, args| {
            assert_eq!(args, json!({"operationId":OP,"requestId":CHALLENGE,"value":" PRIVATE-REPLY "}));
            ticket = preload(auth, Request::Reply, args);
            Ok(())
        }).unwrap();
        assert!(auth.text.is_none());
        assert!(auth.pending());
        assert!(!auth.controls().unwrap().0.contains("PRIVATE-"));
        event(&mut auth, 7, text_state(3, CHALLENGE, true));
        auth.receive(&Response { connection_epoch: 7, ticket, id: 1,
            method: AgentMethod::BusinessRequest, result: Ok(Value::Null) });
        assert_eq!(auth.notice, UNKNOWN);
        assert!(!auth.pending());
        event(&mut auth, 7, text_state(4, CHALLENGE, true));
        assert!(auth.text.is_none());
        event(&mut auth, 7, text_state(5, NEXT, false));
        assert_ne!(auth.text.as_ref().unwrap(), &challenge);
        assert_eq!(auth.submit_text_with(&challenge, String::new(), |_, _| panic!("duplicate dispatch")), Err(STALE));
        event(&mut auth, 7, text_state(6, CHALLENGE, true));
        assert!(auth.text.is_none());
    }

    #[test]
    fn challenges_allow_exact_select_only_and_opener_never_blocks_preclose() {
        let mut auth = adapter();
        let mut waiting = state("waiting", true);
        waiting["challenge"] = json!({"requestId":CHALLENGE,"method":"select","secret":false,
            "title":"Confirm account","options":["Continue","Go back"]});
        event(&mut auth, 7, waiting.clone());
        assert!(offered(&auth, AuthAction::ReplyOption(0)));
        assert!(!auth.controls().unwrap().0.contains("Confirm account"));
        assert!(auth.text.is_none());
        waiting["challenge"]["method"] = json!("secret"); // Host uses method=input + secret=true.
        event(&mut auth, 7, waiting.clone());
        assert!(auth.text.is_none());
        waiting["challenge"]["method"] = json!("select");
        waiting["challenge"]["secret"] = json!(true);
        event(&mut auth, 7, waiting);
        assert!(!offered(&auth, AuthAction::ReplyOption(0)));
        assert!(offered(&auth, AuthAction::Cancel));
        assert!(!auth.controls().unwrap().0.contains("Confirm account"));

        preload(&mut auth, Request::OpenLink, json!({"operationId":OP,"linkId":CHALLENGE}));
        assert!(auth.busy(Request::OpenLink));
        assert!(!auth.pending());
        auth.owner_joined();
        assert!(!auth.busy(Request::OpenLink));
        assert!(!auth.visible());
    }
}
