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
    p4_auth::{DeviceCodeReveal, Snapshot, Transport},
    read_only_owner::{OwnerEvent, OwnerState, ReadOnlyOwner},
};
use serde_json::{Value, json};

const AUTH_EVENT: &str = "pion:model-provider-auth-state";
const PAGE: usize = 4;
const STALE: &str = "认证控件已失效。";
const OFFLINE: &str = "交互后端尚未就绪。";
const NOT_SENT: &str = "认证请求未发出。";
const UNKNOWN: &str = "认证状态待确认，请手动刷新。";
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
    Cancel,
    OpenLink(usize),
    RevealDeviceCode,
    HideDeviceCode,
    ReplyOption(usize),
}

type Controls = (String, Vec<(u64, AuthAction, String)>);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Request { Read, Recovery, Reveal, Prepare, Login, Logout, Cancel, OpenLink, Reply }
impl Request {
    fn operation(self) -> &'static str {
        match self {
            Self::Read | Self::Recovery | Self::Reveal => "authState", Self::Prepare => "prepareAuth", Self::Login => "login",
            Self::Logout => "logout", Self::Cancel => "cancelAuth", Self::OpenLink => "openAuthUrl",
            Self::Reply => "replyAuth",
        }
    }

    fn begins(self) -> bool { matches!(self, Self::Login | Self::Logout) }

    fn preclose(self) -> bool {
        // These two RPCs await actual host work. Node starts retirement before
        // its drain (including cancellation of the opener); never await their
        // responses as a prerequisite for sending the owner shutdown signal.
        !matches!(self, Self::Recovery | Self::Prepare | Self::OpenLink)
    }
}

struct Flight {
    request: Request,
    revision: u64,
    previous_operation: Option<String>,
    reply_request: Option<String>,
    login_after_prepare: Option<(String, LoginAuthType)>,
}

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
    text: Option<TextChallenge>,
    device_reveal_ticket: Option<u64>,
    revealed_device_code: Option<String>,
    submitted: BTreeMap<String, BTreeSet<String>>,
    notice: &'static str,
    display_dirty_again: bool,
}

impl BackendAuth {
    pub fn new(owner: Rc<RefCell<ReadOnlyOwner>>, tickets: Rc<Cell<u64>>) -> Self {
        let epoch = owner.borrow().connection_epoch();
        Self { owner, epoch, wire: Transport::new(tickets), flights: BTreeMap::new(),
            snapshot: None, visible: false, token: 0, revision: 0, provider_page: 0,
            option_page: 0, text: None, device_reveal_ticket: None,
            revealed_device_code: None, submitted: BTreeMap::new(), notice: "", display_dirty_again: false }
    }

    pub fn open(&mut self) -> Result<(), &'static str> {
        self.ready()?;
        self.show();
        if !self.can_read() { return Ok(()); }
        self.dispatch(Request::Read, json!({}))
    }

    fn show(&mut self) {
        self.visible = true;
        self.sync_text_challenge();
        self.invalidate_controls();
    }

    pub fn hide(&mut self) {
        self.visible = false;
        for flight in self.flights.values_mut() { flight.login_after_prepare = None; }
        self.clear_device_code();
        self.text = None;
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
            AuthAction::Prepare => (Request::Prepare, json!({})),
            AuthAction::Login(i, auth_type) => {
                let id = self.snapshot.as_ref().and_then(|s| s.providers.get(i)).ok_or(STALE)?.id.clone();
                return self.prepare_login(id, auth_type, |auth| auth.dispatch(Request::Prepare, json!({})));
            }
            AuthAction::Logout(i) => {
                let id = self.snapshot.as_ref().and_then(|s| s.providers.get(i)).ok_or(STALE)?.id.clone();
                (Request::Logout, json!({"provider":id}))
            }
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
        let mut text = String::new();
        let mut actions = Vec::new();
        let mut add = |action, label: String| actions.push((self.token, action, label));
        add(AuthAction::Close, "关闭".into());
        if !self.notice.is_empty() { text.push_str(&format!("\n{}", self.notice)); }
        let opener_busy = self.busy(Request::OpenLink);
        let action_busy = self.busy(Request::Reply) || self.busy(Request::Cancel);
        if self.can_read() { add(AuthAction::Refresh, "刷新认证状态".into()); }
        // A push describes host work, not settlement of the mutation RPC.
        if self.busy(Request::Prepare) { return Some((text, actions)); }
        if let Some(s) = &self.snapshot {
            if s.availability != "available" {
                text.push_str("\n当前后端未开放认证。");
            } else if s.actual_pending || opener_busy {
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
                        } else {
                            add(AuthAction::RevealDeviceCode, "显示设备代码".into());
                        }
                    }
                    if s.open_url_availability != "available" {
                        for link in &s.links { text.push_str(&format!("\n认证地址（手动复制）：{}", link.label)); }
                    }
                    if !opener_busy && !action_busy
                        && self.notice != UNKNOWN && s.auth_type.as_deref() == Some("oauth")
                        && s.open_url_availability == "available" {
                        for (i, link) in s.links.iter().enumerate() {
                            if uuid_v4(&link.id) { add(AuthAction::OpenLink(i), format!("打开认证页面 {}", i + 1)); }
                        }
                    }
                    if let Some(challenge) = &s.challenge {
                        if !challenge.secret && challenge.method == "select" && !action_busy
                            && self.notice != UNKNOWN && uuid_v4(&challenge.request_id)
                            && self.operation().is_some_and(|op| !self.was_submitted(op, &challenge.request_id)) {
                            if let Some(options) = &challenge.options {
                                text.push_str("\n请选择认证选项。");
                                let start = self.option_page;
                                for (i, value) in options.iter().enumerate().skip(start).take(PAGE) {
                                    if !value.is_empty() {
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
                    "completed" => "\n认证操作已完成。",
                    "failed" => "\n认证操作失败。",
                    "cancelled" => "\n凭据状态请手动刷新确认。",
                    _ => "",
                });
                if !self.wire.busy("login") {
                    if s.providers_availability == "available" {
                        let total = s.providers.len();
                        let start = self.provider_page;
                        text.push_str(&format!("\n提供商 {}–{} / {total}", if total == 0 { 0 } else { start + 1 }, (start + PAGE).min(total)));
                        if s.open_url_availability != "available" { text.push_str("\n认证地址将显示供手动复制。"); }
                        // Login/logout share one provider heading. The typed action carries the method.
                        for (i, provider) in s.providers.iter().enumerate().skip(start).take(PAGE) {
                            if provider.oauth_interactive {
                                add(AuthAction::Login(i, LoginAuthType::OAuth), provider.id.clone());
                            }
                            if provider.api_key_interactive {
                                add(AuthAction::Login(i, LoginAuthType::ApiKey), provider.id.clone());
                            }
                            add(AuthAction::Logout(i), provider.id.clone());
                        }
                        page_controls(start, total, &mut add);
                    } else {
                        add(AuthAction::Prepare, "准备认证目录…".into());
                    }
                }
            }
        }
        Some((text, actions))
    }

    /// Owner metadata hint only: no prepare/login/opener and no visibility change.
    pub(crate) fn display_invalidated(&mut self, epoch: u64) {
        if epoch == self.epoch && self.owner_ready() {
            self.display_dirty_again = true;
            self.advance_display_recovery();
        }
    }

    fn advance_display_recovery(&mut self) {
        if !self.owner_ready() { self.display_dirty_again = false; return; }
        if !self.display_dirty_again || self.wire.busy("authState") { return; }
        self.display_dirty_again = false;
        if self.ready().is_ok() { let _ = self.dispatch(Request::Recovery, json!({})); }
    }

    pub fn owner_event(&mut self, event: &OwnerEvent) {
        match event {
            OwnerEvent::Ready { epoch } if *epoch == self.epoch => { let _ = self.ready(); }
            OwnerEvent::Fault { epoch, .. } if *epoch == self.epoch => {
                self.display_dirty_again = false;
                self.wire.owner_closed(*epoch);
                self.hide();
            }
            OwnerEvent::Closed { epoch } if *epoch == self.epoch => self.owner_joined(),
            OwnerEvent::Rejected { ticket } if self.flights.contains_key(ticket) => {
                let flight = self.flights.remove(ticket).unwrap();
                self.wire.rejected(*ticket);
                if flight.request == Request::Recovery {
                    self.advance_display_recovery();
                    return;
                }
                if self.device_reveal_ticket == Some(*ticket) { self.clear_device_code(); }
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
        self.advance_display_recovery();
    }

    /// The original owner joined. This retires UI admission and wire receipts;
    /// shutdown verification remains the owner's responsibility.
    pub fn owner_joined(&mut self) {
        self.wire.owner_closed(self.epoch);
        self.wire.owner_drained(self.epoch);
        self.flights.clear();
        self.display_dirty_again = false;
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

    fn busy(&self, r: Request) -> bool {
        // Recovery occupies the real read lane while existing action tokens
        // and challenge eligibility remain available.
        if r.operation() == "authState" {
            return self.flights.values().any(|flight| matches!(flight.request, Request::Read | Request::Reveal));
        }
        self.wire.busy(r.operation())
    }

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
        if !self.visible || self.notice == UNKNOWN || self.busy(Request::Cancel) {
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
            if request != Request::Recovery && self.notice != UNKNOWN { self.notice = NOT_SENT; }
            return Err(NOT_SENT);
        }
        self.record_admission(ticket, request, reply_request);
        Ok(())
    }

    fn prepare_login(&mut self, provider: String, auth_type: LoginAuthType,
        send: impl FnOnce(&mut Self) -> Result<(), &'static str>,
    ) -> Result<(), &'static str> {
        send(self)?;
        if let Some(flight) = self.flights.values_mut().find(|f| f.request == Request::Prepare) {
            flight.login_after_prepare = Some((provider, auth_type));
        }
        Ok(())
    }

    fn record_admission(&mut self, ticket: u64, request: Request, reply_request: Option<String>) {
        // A read already underway may have sampled pre-action state.
        if !matches!(request, Request::Read | Request::Recovery | Request::Reveal) { self.revision = self.revision.saturating_add(1); }
        let previous_operation = self.operation().map(str::to_owned);
        if let Some((op, id)) = previous_operation.as_ref().zip(reply_request.as_ref()) {
            // Admitted replies are single-use even if the outcome is unknown.
            self.submitted.entry(op.clone()).or_default().insert(id.clone());
            self.sync_text_challenge();
        }
        if request == Request::Cancel { self.text = None; self.clear_device_code(); }
        if request == Request::Reveal { self.device_reveal_ticket = Some(ticket); }
        self.flights.insert(ticket, Flight { request, revision: self.revision, previous_operation, reply_request, login_after_prepare: None });
    }

    fn receive(&mut self, response: &Response) {
        self.receive_with(response, |auth, provider, auth_type| auth.dispatch(Request::Login,
            json!({"provider":provider,"authType":auth_type.as_str()})));
    }

    fn receive_with(&mut self, response: &Response,
        begin: impl FnOnce(&mut Self, String, LoginAuthType) -> Result<(), &'static str>,
    ) {
        if response.method != AgentMethod::BusinessRequest || response.connection_epoch != self.epoch { return; }
        let Some(flight) = self.flights.remove(&response.ticket) else { return; };
        if flight.request == Request::Recovery {
            // A cache read failure grants no new fact and retires no live UI.
            if let Some(snapshot) = self.wire.receive(response).and_then(Result::ok).and_then(Snapshot::decode)
                && (snapshot.revision.is_some() || flight.revision == self.revision) {
                let _ = self.observe(snapshot);
            }
            return;
        }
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
            if flight.request == Request::Read {
                // A failed cache read leaves the known operation/challenge intact.
                if self.notice != UNKNOWN { self.notice = NOT_SENT; }
            } else if current || same_reply || flight.request == Request::Prepare || (flight.request.begins() && self.operation() == prior) {
                self.unconfirmed();
            }
            return;
        };
        if self.stale_snapshot(&snapshot) && flight.request != Request::Prepare { return; }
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
            if !self.observe(snapshot) { self.unconfirmed(); return; }
            if flight.request == Request::Prepare && self.visible
                && let Some((provider, auth_type)) = flight.login_after_prepare
                && self.operation() == prior
                && self.snapshot.as_ref().is_some_and(|s| !s.actual_pending && s.providers.iter().any(|p|
                    p.id == provider && match auth_type { LoginAuthType::OAuth => p.oauth_interactive,
                        LoginAuthType::ApiKey => p.api_key_interactive })) {
                let _ = begin(self, provider, auth_type);
            }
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
        self.sync_text_challenge();
        self.invalidate_controls();
        true
    }

    fn unconfirmed(&mut self) {
        self.revision = self.revision.saturating_add(1);
        self.notice = UNKNOWN;
        self.clear_device_code();
        self.text = None;
        self.invalidate_controls();
    }
}

fn page_controls(start: usize, total: usize, add: &mut impl FnMut(AuthAction, String)) {
    if start > 0 { add(AuthAction::PreviousPage, "上一页".into()); }
    if start + PAGE < total { add(AuthAction::NextPage, "下一页".into()); }
}

#[cfg(test)]
mod tests;
