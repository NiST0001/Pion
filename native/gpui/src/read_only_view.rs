//! Explicit read-only session/history GUI. The host exit gate shares the same owner.
use std::{cell::{Cell, RefCell}, collections::{BTreeMap, BTreeSet}, rc::Rc, time::Duration};
use gpui::{div, prelude::*, px, rgb, Context, Entity, FocusHandle, MouseButton, ScrollHandle, Subscription, Window};
use gpui_base::{Button, Dialog, DialogBackdrop, DialogPopup, Scrollbar, ScrollbarMode, SelectableText};
use pion_native_dev::{agent_client::ReadOnlyPaths, agent_wire::{ReadMethod, Response},
    read_only_owner::{OwnerEvent, OwnerState, ReadOnlyOwner}};
use serde_json::{json, Value};
#[path = "workspace_conversation.rs"]
mod conversation;
#[path = "pending_navigation.rs"]
mod pending_navigation;
#[path = "native_command_intent.rs"]
mod native_command_intent;
pub use native_command_intent::CommandWindowClose;
use crate::{conversation_pane::{ConversationPane, ConversationRequest, ConversationUpdate}, history_browser::{HistoryRequest, HistoryTarget}, history_pane::{HistoryPane, HistoryPaneEvent},
    theme::{self, NativePalette, CARD_RADIUS}};

const ROW_WINDOW: usize = 64;
const FIELD_WINDOW: usize = 256;
#[derive(Clone)]
struct ReadIntent { epoch: u64, visibility: u64, cwd: Option<String>, method: ReadMethod }
impl ReadIntent {
    fn accepts(&self, response: &Response, active: bool, visibility: u64, cwd: Option<&str>) -> bool {
        active && self.visibility == visibility && self.cwd.as_deref() == cwd && self.epoch == response.connection_epoch
            && self.method == response.method
    }
}
#[derive(Clone, Copy)]
struct ConnectReadIntent { visibility: u64, epoch: Option<u64> }
impl ConnectReadIntent {
    fn accepts(self, epoch: u64, active: bool, visibility: u64) -> bool {
        active && self.visibility == visibility && self.epoch == Some(epoch)
    }
}
/// A consumed attempt survives failure, hiding and owner retirement.
#[derive(Default)]
struct LocalBackendStart { attempted: bool }
impl LocalBackendStart {
    fn claim(&mut self, active: bool, development: bool, configured: bool, state: OwnerState) -> bool {
        if self.attempted || !active || development || !configured || state != OwnerState::Dormant { return false; }
        self.attempted = true;
        true
    }
}
fn business_active(active: bool, visible: bool, interactive: bool, ready: bool, state: OwnerState) -> bool {
    active && visible && interactive && ready && state == OwnerState::Ready
}
struct SessionRow { key: String, text: String, target: HistoryTarget }
/// UI-only rows survive discovery refreshes; allocation adds an exact source, never a new UI key.
struct LocalDraftRow { cwd: String, target: Option<HistoryTarget> }
struct SessionWindow { rows: Vec<SessionRow>, total: usize }
struct SessionPane { view: Entity<HistoryPane>, _events: Subscription }
struct HistoryFlight { key: String, epoch: u64, method: ReadMethod }
struct ResourceLinkFlight { key: String, receipt: crate::history_projection::ResourceReceipt, url: String }
fn remote_opened(value: &Value, target: &Value, url: &str) -> bool {
    value.as_object().is_some_and(|o| o.len() == 3)
        && value["target"] == *target && value["url"] == url && value["opened"] == true
}
struct ClipboardFlight { key: String, selection: u64, ack_ticket: u64, context: crate::native_clipboard::ClipboardRequestContext }
struct ClipboardAckFlight { epoch: u64, receipt: Value }
struct ConversationSlot { view: Entity<ConversationPane>, _requests: Subscription, _updates: Subscription }
struct SessionEffectFlight { key: String, old_scope: crate::business_wire::BusinessScope,
    draft: crate::conversation_pane::EmptyDraftReceipt, fresh: Value, effect_id: String, new_draft: bool, ack: bool }

/// No constructor-side connect, filesystem inspection, SDK creation or root discovery.
pub struct ReadOnlyView {
    owner: Rc<RefCell<ReadOnlyOwner>>, paths: Option<ReadOnlyPaths>, cwd: Option<String>,
    palette: NativePalette, active: bool, visibility: u64, epoch: Option<u64>, pid: Option<u32>,
    ready: bool, state: OwnerState, transport_pending: bool, tickets: Rc<Cell<u64>>,
    panes: BTreeMap<String, SessionPane>, history_pending: BTreeMap<u64, HistoryFlight>,
    selected: Option<String>, selection: u64, sessions_open: bool, deferred_open: Option<(String, u64)>,
    pending: BTreeMap<u64, ReadIntent>, status: Option<String>, sessions: Option<SessionWindow>,
    notice: &'static str, focus: FocusHandle, scroll: ScrollHandle,
    development: bool, connect_read: Option<ConnectReadIntent>, metadata_error: bool,
    local_start: LocalBackendStart,
    drafts_list_requested: bool, draft_list_pages: pion_native_dev::draft_persistence::ListPages, draft_close_requested: bool, close_frozen: bool,
    workbench: Entity<crate::business_workbench::BusinessWorkbench>, _business_events: Subscription, _mode_events: Subscription,
    business_open: bool, business_pending: BTreeMap<u64, u64>,
    command_intents: BTreeMap<u64, native_command_intent::Flight>, command_ui_epoch: u64, command_debug: Option<String>, command_feedback: Option<String>,
    _child_events: Subscription, child_surface: Option<Entity<crate::p4_tasks::child_session_view::ChildSessionView>>,
    _session_effect_events: Subscription, effect_pending: BTreeMap<u64, SessionEffectFlight>,
    auth: Entity<crate::p4_auth::AuthPanel<crate::business_wire::BusinessRequest>>, _auth_events: Subscription,
    auth_open: bool, auth_pending: BTreeMap<u64, u64>, auth_focus: FocusHandle, auth_return_focus: Option<FocusHandle>,
    interactive: bool, window: gpui::AnyWindowHandle,
    conversations: BTreeMap<String, ConversationSlot>, conversation_pending: BTreeMap<u64, HistoryFlight>,
    live_tools: BTreeMap<String, crate::live_projection::LiveToolReceipts>,
    clipboard: Option<(u64, String, crate::native_clipboard::NativeClipboard)>,
    clipboard_requests: BTreeMap<u64, ClipboardFlight>, clipboard_acks: BTreeMap<u64, ClipboardAckFlight>,
    remote: Entity<crate::remote_resource_panel::RemoteResourcePanel>, _remote_events: Subscription,
    remote_open_pending: BTreeMap<u64, ResourceLinkFlight>,
    pending_navigation: pending_navigation::PendingNavigation, pending_focus: FocusHandle,
    drafts: BTreeMap<String, LocalDraftRow>,
    creating: BTreeSet<String>, aliases: BTreeMap<String, String>, project_rows: Vec<(String, String)>, worktree_rows: Vec<(String, String)>, projects_open: bool,
}
impl ReadOnlyView {
    pub fn new(owner: Rc<RefCell<ReadOnlyOwner>>, paths: Option<ReadOnlyPaths>, cwd: Option<String>,
        window: &mut Window, cx: &mut Context<Self>) -> Self {
        let interactive = owner.borrow().mode() == crate::agent_wire::AgentMode::Interactive;
        let cwd = cwd.and_then(|cwd| normalize_cwd(&cwd));
        let state = owner.borrow().state();
        let transport_pending = owner.borrow().is_pending();
        let configured = paths.as_ref().is_some_and(|paths| paths.validate().is_ok());
        let tickets = Rc::new(Cell::new(0));
        let workbench = cx.new(|cx| crate::business_workbench::BusinessWorkbench::new(tickets.clone(), window, cx));
        let business_events = cx.subscribe(&workbench, |this, _, request: &crate::business_wire::BusinessRequest, cx| {
            this.admit_business(request, cx);
        });
        let mode_events = cx.subscribe(&workbench, |this, _, event: &crate::p4_capabilities::ModeChanged, cx| {
            if this.owner.borrow().state() != OwnerState::Ready { return; }
            let scope = this.business_scope(cx);
            let Some(mode) = event.composer_mode(&scope) else { return; };
            // Reuse the exact selected cached entity for both discovered sessions
            // and local drafts; HistoryPane owns reading only in this layout.
            let Some(view) = this.selected.as_ref().and_then(|key| this.conversations.get(key)).map(|slot| slot.view.clone()) else { return; };
            view.update(cx, |view, cx| view.apply_workbench_mode(&scope, mode, cx));
        });
        let child_events = cx.subscribe_in(&workbench, window, |this, _, event: &crate::p4_tasks::child_session_view::ChildSurfaceEvent, window, cx| {
            use crate::p4_tasks::child_session_view::{ChildSessionView, ChildSurfaceEvent};
            match event {
                ChildSurfaceEvent::Open(projection) => {
                    let scope = this.business_scope(cx);
                    if !projection.current(&scope) || !this.effect_pending.is_empty() { return; }
                    let same = this.child_surface.as_ref().is_some_and(|current| current.read(cx).projection().same_source(projection));
                    if same {
                        let current = this.child_surface.as_ref().unwrap();
                        if !current.read(cx).projection().accepts_update(projection) { return; }
                        current.update(cx, |view, cx| view.update_projection(projection.clone(), cx));
                    } else {
                        this.child_surface = Some(cx.new(|cx| ChildSessionView::new(projection.clone(), this.palette, cx)));
                    }
                    this.remote.update(cx, |view, cx| view.retire(cx));
                    this.set_parent_readonly(true, cx);
                    this.focus.focus(window, cx);
                },
                ChildSurfaceEvent::Retired { epoch, selection } => {
                    if this.child_surface.as_ref().is_some_and(|v| {
                        let p = v.read(cx).projection(); p.scope.epoch == *epoch && p.scope.selection == *selection
                    }) { this.close_child_surface(cx); }
                },
            }
            cx.notify();
        });
        let session_effect_events = cx.subscribe_in(&workbench, window, |this, _, event: &crate::p4_sessions::SessionOperationReceipt, window, cx| {
            this.take_session_effect(event, window, cx);
        });
        let auth = cx.new(|cx| crate::p4_auth::AuthPanel::new(tickets.clone(),
            |ticket, method, params| crate::business_wire::BusinessRequest { ticket, method, params }, window, cx));
        let auth_events = cx.subscribe(&auth, |this, _, request: &crate::business_wire::BusinessRequest, cx| {
            this.admit_auth(request, cx);
        });
        let remote = cx.new(|cx| crate::remote_resource_panel::RemoteResourcePanel::new(tickets.clone(), cx));
        let remote_events = cx.subscribe(&remote, |this, _, request: &crate::remote_resource_panel::RemotePreviewRequest, cx| {
            this.admit_remote_preview(request, cx);
        });
        let this = Self { owner, paths, cwd, palette: NativePalette::default(), active: false,
            visibility: 1, epoch: None, pid: None, ready: false, state, transport_pending,
            tickets, panes: BTreeMap::new(), history_pending: BTreeMap::new(),
            workbench, _business_events: business_events, _mode_events: mode_events, business_open: false, business_pending: BTreeMap::new(),
            command_intents: BTreeMap::new(), command_ui_epoch: 0, command_debug: None, command_feedback: None,
            _child_events: child_events, child_surface: None,
            _session_effect_events: session_effect_events, effect_pending: BTreeMap::new(),
            auth, _auth_events: auth_events, auth_open: false, auth_pending: BTreeMap::new(),
            auth_focus: cx.focus_handle(), auth_return_focus: None,
            selected: None, selection: 1, sessions_open: true, deferred_open: None,
            pending: BTreeMap::new(), status: None, sessions: None,
            development: false, connect_read: None, metadata_error: false, local_start: LocalBackendStart::default(), drafts_list_requested: false, draft_list_pages: Default::default(), draft_close_requested: false, close_frozen: false,
            interactive, window: window.window_handle(), conversations: BTreeMap::new(), conversation_pending: BTreeMap::new(), live_tools: BTreeMap::new(),
            clipboard: None, clipboard_requests: BTreeMap::new(), clipboard_acks: BTreeMap::new(),
            remote, _remote_events: remote_events, remote_open_pending: BTreeMap::new(),
            pending_navigation: pending_navigation::PendingNavigation::default(), pending_focus: cx.focus_handle(),
            drafts: BTreeMap::new(), creating: BTreeSet::new(), aliases: BTreeMap::new(), project_rows: Vec::new(), worktree_rows: Vec::new(), projects_open: false,
            notice: if configured { "正在准备本地会话" } else { "未配置本地后端" },
            focus: cx.focus_handle(), scroll: ScrollHandle::new() };
        // Timer owns only a weak entity reference. Hidden pages continue draining the bounded pipe.
        Self::schedule_poll(this.window, cx);
        this
    }
    pub fn set_palette(&mut self, palette: NativePalette, cx: &mut Context<Self>) {
        self.palette = palette;
        self.remote.update(cx, |view, cx| view.set_palette(palette, cx));
        self.workbench.update(cx, |view, cx| view.set_palette(palette, cx));
        self.auth.update(cx, |view, cx| view.set_palette(palette, cx));
        if let Some(view) = &self.child_surface { view.update(cx, |view, cx| view.set_palette(palette, cx)); }
        for pane in self.panes.values() { pane.view.update(cx, |view, cx| view.set_palette(palette, cx)); }
        for pane in self.conversations.values() { pane.view.update(cx, |view, cx| view.set_palette(palette, cx)); }
        cx.notify();
    }
    pub fn set_development(&mut self, development: bool, cx: &mut Context<Self>) {
        self.development = development;
        for pane in self.panes.values() {
            pane.view.update(cx, |view, cx| view.set_development(development, cx));
        }
        cx.notify();
    }
    pub fn set_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.close_frozen { return; }
        if self.active == active { return; }
        if let Some(visibility) = self.visibility.checked_add(1) {
            self.visibility = visibility; self.active = active;
        } else { self.active = false; self.notice = "视图操作代际已用尽"; }
        self.remote.update(cx, |view, cx| view.retire(cx));
        // Cache and actual request slots survive hiding; the old reply only drains its slot.
        self.advance_selection(); self.deferred_open = None; self.connect_read = None;
        // Reactivation of an existing target is registered by its pane. A revision
        // carries one intent; only hiding (or an unallocated draft) retires to null.
        if retire_to_null(self.active, self.selected.as_ref().and_then(|key| self.panes.get(key)).is_some()) {
            self.retire_dispatch_selection();
        }
        self.sync_panes(cx);
        cx.notify();
    }
    /// Explicit host startup hook. Constructors, activation and status remain metadata-only.
    pub fn start_local_backend(&mut self, cx: &mut Context<Self>) {
        if !self.active || self.development { return; }
        if !self.paths.as_ref().is_some_and(|paths| paths.validate().is_ok()) {
            self.notice = "未配置本地后端"; cx.notify(); return;
        }
        self.connect(true, cx);
    }
    fn schedule_poll(handle: gpui::AnyWindowHandle, cx: &mut Context<Self>) {
        cx.spawn(async move |weak, cx| {
            cx.background_executor().timer(Duration::from_millis(25)).await;
            let _ = handle.update(cx, |_, window, cx| {
                let _ = weak.update(cx, |this, cx| { this.poll(window, cx); Self::schedule_poll(handle, cx); });
            });
        }).detach();
    }
    fn poll(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (events, state, transport_pending) = {
            let mut owner = self.owner.borrow_mut();
            let events = owner.poll(); (events, owner.state(), owner.is_pending())
        };
        let changed = !events.is_empty() || self.state != state || self.transport_pending != transport_pending;
        self.state = state;
        for event in events {
            match event {
                OwnerEvent::Started { epoch, pid } if self.epoch.is_none() => {
                    self.epoch = Some(epoch); self.pid = Some(pid);
                    if let Some(intent) = &mut self.connect_read { intent.epoch = Some(epoch); }
                }
                OwnerEvent::Ready { epoch } if self.epoch == Some(epoch) => {
                    self.ready = true;
                    self.start_pending_navigation(epoch);
                    self.auth.update(cx, |view, cx| view.set_owner(epoch, self.interactive, window, cx));
                    if self.active { self.notice = "正在读取会话"; }
                    if self.connect_read.take().is_some_and(|intent| intent.accepts(epoch, self.active, self.visibility)) {
                        self.refresh(cx);
                    }
                }
                OwnerEvent::Response(response) => self.response(response, window, cx),
                OwnerEvent::Rejected { ticket } => {
                    // Rejected/lost ACK remains unknown until exact owner close.
                    if self.clipboard_acks.contains_key(&ticket) { continue; }
                    self.pending_navigation.rejected(ticket);
                    self.remote.update(cx, |view, cx| view.rejected(ticket, cx));
                    self.remote_open_pending.remove(&ticket);
                    if self.auth_pending.remove(&ticket).is_some() {
                        self.auth.update(cx, |view, cx| view.rejected(ticket, cx));
                        continue;
                    }
                    if self.business_pending.remove(&ticket).is_some() {
                        self.workbench.update(cx, |view, cx| view.rejected(ticket, cx));
                    }
                    if let Some(flight) = self.conversation_pending.remove(&ticket) { self.conversation_rejected(&flight.key, ticket, cx); }
                    if let Some(flight) = self.history_pending.remove(&ticket) {
                        if let Some(pane) = self.panes.get(&flight.key) {
                            pane.view.update(cx, |view, cx| view.admission_failed(ticket, cx));
                        }
                        self.start_deferred(cx);
                    }
                    if let Some(intent) = self.pending.remove(&ticket) {
                        if self.active && intent.visibility == self.visibility && self.epoch == Some(intent.epoch) {
                            self.metadata_error = true;
                            self.notice = "读取准入被拒绝 · 保留上次成功快照";
                        }
                    }
                }
                OwnerEvent::Fault { epoch, code } if self.epoch.is_none() || self.epoch == Some(epoch) => {
                    // Rust-owned static codes only; no Node stderr, JSON or transcript values.
                    eprintln!("[pion-native] readonly owner fault epoch={epoch} code={code}");
                    self.retire_clipboard();
                    self.ready = false; self.deferred_open = None; self.connect_read = None;
                    self.auth.update(cx, |view, cx| view.set_owner(epoch, false, window, cx));
                    for (ticket, flight) in &self.history_pending {
                        if let Some(pane) = self.panes.get(&flight.key) {
                            pane.view.update(cx, |view, cx| view.reject(*ticket, cx));
                        }
                    }
                    self.notice = "本地后端启动失败或异常 · 保留缓存，等待所属资源收尾";
                }
                OwnerEvent::Closed { epoch } if self.epoch.is_none() || self.epoch == Some(epoch) => {
                    self.clipboard_owner_closed(epoch);
                    self.pending_navigation.closed(epoch);
                    self.remote.update(cx, |view, cx| view.owner_closed(epoch, cx));
                    self.remote_open_pending.retain(|_, flight| flight.receipt.connection_epoch != epoch);
                    self.auth_drained(epoch, window, cx);
                    self.business_closed(epoch, cx);
                    self.pending.clear(); self.ready = false; self.deferred_open = None; self.connect_read = None;
                    for pane in self.panes.values() { pane.view.update(cx, |view, cx| view.closed(epoch, cx)); }
                    self.history_pending.clear(); self.conversation_pending.clear();
                    for pane in self.conversations.values() { pane.view.update(cx, |view, cx| view.owner_closed(epoch, cx)); }
                    self.notice = "本地后端已关闭 · 历史与阅读缓存保留";
                }
                OwnerEvent::Domain(crate::agent_wire::Incoming::Event { connection_epoch, channel, value, .. })
                    if self.interactive && self.epoch == Some(connection_epoch) => {
                        self.pending_navigation.observe(connection_epoch, &channel, &value);
                        if channel == "pion:native-clipboard" {
                            self.clipboard_event(connection_epoch, &value, cx);
                        } else if channel == "pion:model-provider-auth-state" {
                            self.auth.update(cx, |view, cx| view.observe(connection_epoch, value, window, cx));
                        } else if channel == "pion:native-generated-image" {
                            if value.as_object().is_some_and(|o| o.len() == 2 && o.contains_key("target") && o.contains_key("metadata"))
                                && value["metadata"]["id"].as_str().is_some_and(crate::draft_persistence::uuid_v4) {
                                for pane in self.conversations.values() {
                                    pane.view.update(cx, |view, cx| view.generated_source_changed(connection_epoch, &value["target"], cx));
                                }
                            }
                        } else { self.conversation_domain(connection_epoch, channel, value, cx); }
                    },
                OwnerEvent::Domain(_) | OwnerEvent::Started { .. } | OwnerEvent::Ready { .. }
                    | OwnerEvent::Fault { .. } | OwnerEvent::Closed { .. } => {}
            }
        }
        self.state = state; self.transport_pending = transport_pending;
        // The host exit gate may have consumed the authoritative Closed event first.
        if state == OwnerState::Closed {
            if changed { if let Some(epoch) = self.epoch {
                self.clipboard_owner_closed(epoch);
                self.pending_navigation.closed(epoch);
                self.remote.update(cx, |view, cx| view.owner_closed(epoch, cx));
                self.remote_open_pending.retain(|_, flight| flight.receipt.connection_epoch != epoch);
                self.auth_drained(epoch, window, cx); self.business_closed(epoch, cx);
                for pane in self.panes.values() { pane.view.update(cx, |view, cx| view.closed(epoch, cx)); }
                for pane in self.conversations.values() { pane.view.update(cx, |view, cx| view.owner_closed(epoch, cx)); }
                self.history_pending.clear(); self.conversation_pending.clear();
            } }
            self.pending.clear(); self.ready = false; self.connect_read = None;
        }
        if matches!(state, OwnerState::Closing | OwnerState::Failed) {
            self.ready = false; self.connect_read = None;
            if let Some(epoch) = self.epoch { self.auth.update(cx, |view, cx| view.set_owner(epoch, false, window, cx)); }
        }
        if self.interactive && self.ready && self.state == OwnerState::Ready {
            self.flush_drafts(window, cx);
            if self.draft_close_requested { self.freeze_and_shutdown(window, cx); }
        }
        self.retire_stale_remote(cx);
        if changed { self.sync_panes(cx); cx.notify(); }
    }
    /// The host retains the Root/window and keeps polling until both barriers drain.
    pub fn request_host_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.retire_clipboard();
        self.workbench.update(cx, |view, _| view.cancel_command_action());
        self.draft_close_requested = true; self.deferred_open = None; self.connect_read = None;
        self.flush_drafts(window, cx);
        if !self.freeze_and_shutdown(window, cx) { self.notice = "正在保存草稿；保存失败或输入法编辑期间窗口与原输入保留。"; }
        cx.notify();
    }
    pub fn host_close_ready(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.poll(window, cx);
        if !self.drafts_drained(cx) {
            if self.conversations.values().any(|p| p.view.read(cx).draft_persistence_failed())
                && self.notice != "草稿保存或恢复失败 · 窗口及原输入保留，退出已暂停" {
                self.notice = "草稿保存或恢复失败 · 窗口及原输入保留，退出已暂停";
                cx.notify();
            }
            return false;
        }
        if !self.freeze_and_shutdown(window, cx) { return false; }
        let owner = self.owner.borrow();
        matches!(owner.state(), OwnerState::Dormant | OwnerState::Closed) && !owner.is_pending()
    }
    fn freeze_and_shutdown(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.drafts_drained(cx) { return false; }
        if !self.close_frozen {
            if !self.effect_pending.is_empty() { return false; }
            let views: Vec<_> = self.conversations.values().map(|p| p.view.clone()).collect();
            // Preflight every constant composer before freezing any of them. No
            // await or event dispatch occurs between this proof and final freeze.
            if !views.iter().all(|view| view.update(cx, |v, cx| v.can_freeze_close(window, cx))) { return false; }
            for view in views {
                if !view.update(cx, |v, cx| v.freeze_close(window, cx)) { return false; }
            }
            self.close_frozen = true;
            // Gate navigation, selection, child returns and delayed focus intents.
            // The constant entities and every actual RPC slot remain retained.
            self.active = false; self.deferred_open = None; self.connect_read = None;
            self.set_parent_readonly(true, cx);
        }
        self.owner.borrow_mut().request_shutdown(); self.ready = false; self.sync_panes(cx);
        true
    }
    /// Host close/reload must keep this entity polling until this barrier drains.
    pub fn flush_drafts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let views: Vec<_> = self.conversations.values().map(|p| p.view.clone()).collect();
        for view in views { view.update(cx, |v, cx| v.persistence_tick(window, cx)); }
    }
    pub fn drafts_drained(&self, cx: &gpui::App) -> bool {
        self.conversations.values().all(|p| p.view.read(cx).drafts_drained_app(cx))
    }
    fn response(&mut self, response: Response, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(flight) = self.clipboard_acks.get(&response.ticket) {
            if response.connection_epoch == flight.epoch && response.method == ReadMethod::ClipboardAck
                && response.result.as_ref().is_ok_and(|v| *v == json!({"acknowledged":true})) {
                let request = flight.receipt["requestId"].as_u64().unwrap_or(0);
                self.clipboard_acks.remove(&response.ticket); self.clipboard_requests.remove(&request);
            }
            return;
        }
        if self.pending_navigation.receive(&response) { cx.notify(); return; }
        if self.remote.read(cx).owns_response(&response) {
            let current = self.remote.read(cx).pending_receipt().is_some_and(|receipt| self.current_resource(receipt, cx));
            self.remote.update(cx, |view, cx| view.receive(&response, current, cx));
            return;
        }
        if let Some(flight) = self.remote_open_pending.get(&response.ticket) {
            if response.method != ReadMethod::RemoteOpen || response.connection_epoch != flight.receipt.connection_epoch { return; }
            let flight = self.remote_open_pending.remove(&response.ticket).unwrap();
            if self.selected.as_deref() == Some(&flight.key) && self.current_resource(&flight.receipt, cx) {
                let opened = response.result.as_ref().ok().is_some_and(|v| remote_opened(v, &flight.receipt.target, &flight.url));
                self.notice = if opened { "链接已交给系统处理" } else { "链接打开失败或回执无效" };
                cx.notify();
            }
            return;
        }
        if self.effect_pending.contains_key(&response.ticket) { self.session_effect_response(response, window, cx); return; }
        if let Some(epoch) = self.auth_pending.get(&response.ticket) {
            if *epoch != response.connection_epoch || response.method != crate::agent_wire::AgentMethod::BusinessRequest { return; }
            self.auth_pending.remove(&response.ticket);
            self.auth.update(cx, |view, cx| view.receive(&response, window, cx));
            return;
        }
        if let Some(epoch) = self.business_pending.get(&response.ticket) {
            if *epoch != response.connection_epoch || response.method != crate::agent_wire::AgentMethod::BusinessRequest { return; }
            self.business_pending.remove(&response.ticket);
            self.command_reply(&response, window, cx);
            self.workbench.update(cx, |view, cx| view.receive(&response, cx));
            return;
        }
        if let Some(flight) = self.conversation_pending.get(&response.ticket) {
            if flight.epoch != response.connection_epoch || flight.method != response.method { return; }
            let flight = self.conversation_pending.remove(&response.ticket).unwrap();
            self.command_reply(&response, window, cx);
            self.conversation_response(&flight.key, response, cx);
            return;
        }
        if let Some(flight) = self.history_pending.get(&response.ticket) {
            if flight.epoch != response.connection_epoch || flight.method != response.method { return; }
            let flight = self.history_pending.remove(&response.ticket).unwrap();
            if let Some(pane) = self.panes.get(&flight.key) { pane.view.update(cx, |view, cx| view.receive(response, cx)); }
            self.start_deferred(cx);
            return;
        }
        let Some(intent) = self.pending.get(&response.ticket).cloned() else { return; };
        // An unrelated or malformed receipt never frees this view's real request slot.
        if intent.epoch != response.connection_epoch || intent.method != response.method { return; }
        self.pending.remove(&response.ticket);
        if response.method == ReadMethod::DraftsList && self.epoch == Some(response.connection_epoch) {
            if !self.active || self.draft_close_requested || self.state != OwnerState::Ready { return; }
            let page = response.result.as_ref().ok().and_then(|value| self.draft_list_pages.accept(value));
            let Some((rows, next)) = page else {
                self.notice = "草稿目录读取失败；保留旧显示与已保存源。"; self.metadata_error = true; cx.notify(); return;
            };
            self.merge_draft_list_rows(rows);
            // A successor is admitted only from this exact RPC's actual success.
            // A failed/malformed page stops here; no poll/refresh retry loop.
            if let Some(cursor) = next { self.read(ReadMethod::DraftsList, json!({"cursor":cursor})); }
            cx.notify();
            return;
        }
        if self.epoch != Some(response.connection_epoch) || !intent.accepts(&response, self.active, self.visibility, self.cwd.as_deref())
            || self.state != OwnerState::Ready { return; }
        let Ok(value) = response.result else {
            self.metadata_error = true; self.notice = "元数据读取失败 · 保留上次成功快照"; return;
        };
        match response.method {
            ReadMethod::ProjectList | ReadMethod::ProjectWorktrees => self.workspace_response(response.method, &value, cx),
            ReadMethod::Status => match if self.interactive { conversation::interactive_status(&value) } else { status_projection(&value) } {
                Some(text) => { self.status = Some(text); self.notice = "状态快照已更新"; }
                None => { self.metadata_error = true; self.notice = "状态格式校验失败 · 保留上次成功快照"; },
            },
            ReadMethod::Sessions => match self.cwd.as_deref().and_then(|cwd| session_projection(&value, cwd)) {
                Some(mut window) => {
                    // Hidden composers may already hold a validated allocation before
                    // publishing their activation fact. Resolve discovery through that
                    // exact cached entity now, so its row never creates a second composer.
                    for (key, slot) in &self.conversations {
                        if let Some(target) = slot.view.read(cx).target().history_target() {
                            bind_local_allocation(&mut self.drafts, &mut self.aliases, key, &target);
                        }
                    }
                    reconcile_local_rows(&mut window, &mut self.drafts, &mut self.aliases);
                    // Keep the selected exact-source cache while it remains in this listing.
                    // A removed/replaced header retires its display intent before choosing another.
                    if self.selected.as_ref().is_some_and(|key| !listing_keeps_selection(&window, key)
                        && !self.drafts.get(key).is_some_and(|row| Some(&row.cwd) == self.cwd.as_ref())) {
                        self.selected = None; self.deferred_open = None;
                        self.advance_selection(); self.sync_panes(cx);
                    }
                    let first = initial_session(&window, self.selected.as_deref());
                    self.sessions = Some(window); self.notice = "会话已更新";
                    if let Some(key) = first { self.select_session(key, cx); }
                }
                None => { self.metadata_error = true; self.notice = "会话格式或目录归属校验失败 · 保留上次成功快照"; },
            },
            _ => {},
        }
    }
    fn connect(&mut self, automatic: bool, cx: &mut Context<Self>) {
        let configured = self.paths.as_ref().is_some_and(|paths| paths.validate().is_ok());
        let state = self.owner.borrow().state();
        // Development-only manual startup shares the same single-attempt latch.
        if !self.local_start.claim(self.active, automatic && self.development, configured, state) { return; }
        let Some(paths) = self.paths.clone() else { return; };
        let admitted = self.owner.borrow_mut().connect(paths).is_ok();
        if admitted { self.connect_read = Some(ConnectReadIntent { visibility: self.visibility, epoch: None }); }
        self.notice = if admitted { "正在准备本地会话" } else { "本地后端启动失败 · 无自动重试" };
        cx.notify();
    }
    fn refresh(&mut self, cx: &mut Context<Self>) {
        if !self.can_refresh() { return; }
        self.metadata_error = false;
        let session_params = self.cwd.as_deref().filter(|cwd| valid_cwd(cwd)).map(|cwd| json!({ "cwd": cwd }));
        self.read(ReadMethod::Status, Value::Null);
        if self.interactive {
            if !self.drafts_list_requested {
                self.drafts_list_requested = true; self.read(ReadMethod::DraftsList, Value::Null);
            }
            self.read(ReadMethod::ProjectList, json!({"selectionRevision": self.selection}));
            if let Some(cwd) = self.cwd.clone() { self.read(ReadMethod::ProjectWorktrees, json!({"cwd":cwd,"selectionRevision":self.selection})); }
        }
        if let Some(params) = session_params { self.read(ReadMethod::Sessions, params); }
        cx.notify();
    }
    fn read(&mut self, method: ReadMethod, params: Value) {
        let Some(epoch) = self.epoch else { return; };
        let Some(ticket) = self.tickets.get().checked_add(1) else { self.notice = "读取编号已用尽"; return; };
        self.tickets.set(ticket);
        if self.owner.borrow_mut().request(method, params, ticket).is_ok() {
            self.pending.insert(ticket, ReadIntent { epoch, visibility: self.visibility, cwd: self.cwd.clone(), method });
            self.notice = "正在读取会话";
        } else { self.metadata_error = true; self.notice = "读取准入失败 · 保留缓存，无自动重试"; }
    }
    fn close(&mut self, cx: &mut Context<Self>) {
        self.retire_clipboard();
        if !self.active || !self.transport_pending { return; }
        if let Some(visibility) = self.visibility.checked_add(1) { self.visibility = visibility; }
        self.draft_close_requested = true; self.deferred_open = None; self.connect_read = None;
        // Parent poll flushes the actual latest composer tail before retiring owner.
        // Poll performs the shared saved-snapshot/IME/UI-freeze gate.
        self.sync_panes(cx);
        self.notice = "已请求关闭 · 等待进程、全部管道与 I/O 收口";
        cx.notify();
    }
    fn can_refresh(&self) -> bool {
        self.active && self.paths.is_some() && self.ready && self.state == OwnerState::Ready && self.pending.is_empty() && self.history_pending.is_empty()
    }
    fn advance_selection(&mut self) {
        self.retire_clipboard();
        if let Some(next) = self.selection.checked_add(1).filter(|n| *n <= 9_007_199_254_740_991) {
            self.selection = next;
        } else { self.active = false; self.notice = "会话选择代际已用尽"; }
    }
    fn business_target(&self, cx: &gpui::App) -> Option<crate::conversation_state::ConversationTarget> {
        let key = self.selected.as_ref()?;
        if let Some(target) = self.panes.get(key).and_then(|p| p.view.read(cx).target().cloned()) { return Some(target.into()); }
        let draft = self.drafts.get(key)?;
        if let Some(target) = &draft.target { return Some(target.clone().into()); }
        if let Some(pane) = self.conversations.get(key) { return Some(pane.view.read(cx).target().clone()); }
        Some(crate::conversation_state::ConversationTarget::new_session(draft.cwd.clone()))
    }
    fn business_scope(&self, cx: &gpui::App) -> crate::business_wire::BusinessScope {
        crate::business_wire::BusinessScope { target: self.business_target(cx), epoch: self.epoch.unwrap_or(0), selection: self.selection,
            active: business_active(self.active, self.business_open, self.interactive, self.ready, self.state) }
    }
    fn toggle_auth(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.retire_clipboard();
        if self.close_frozen { return; }
        self.command_ui_epoch = self.command_ui_epoch.saturating_add(1);
        self.workbench.update(cx, |view, _| view.cancel_command_action());
        if self.auth_open {
            let restore = self.auth_focus.contains_focused(window, cx);
            self.auth_open = false;
            if let Some(focus) = self.auth_return_focus.take().filter(|_| restore) { focus.focus(window, cx); }
        } else {
            self.auth_return_focus = window.focused(cx); self.auth_open = true;
            self.auth_focus.focus(window, cx);
        }
        cx.notify();
    }
    fn admit_auth(&mut self, request: &crate::business_wire::BusinessRequest, cx: &mut Context<Self>) {
        let epoch = self.epoch.unwrap_or(0);
        let valid = self.interactive && self.ready && self.state == OwnerState::Ready
            && request.method == crate::agent_wire::AgentMethod::BusinessRequest
            && !self.auth_pending.contains_key(&request.ticket)
            && self.auth.read(cx).can_dispatch(request.ticket, epoch, &request.params);
        // The pipe takes one owned copy; Root retains only the ticket and owner.
        if valid && self.owner.borrow_mut().request(request.method, request.params.clone(), request.ticket).is_ok() {
            self.auth_pending.insert(request.ticket, epoch);
        } else { self.auth.update(cx, |view, cx| view.rejected(request.ticket, cx)); }
    }
    fn auth_drained(&mut self, epoch: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.auth_pending.retain(|_, owner| *owner != epoch);
        self.auth.update(cx, |view, cx| {
            view.owner_closed(epoch, window, cx); view.owner_drained(epoch, cx);
        });
    }
    fn admit_business(&mut self, request: &crate::business_wire::BusinessRequest, cx: &mut Context<Self>) {
        let scope = self.business_scope(cx);
        let wb = self.workbench.read(cx);
        let valid = !self.draft_close_requested && !self.close_frozen && scope.active && wb.scope() == &scope && wb.accepts(request, cx)
            && request.method == crate::agent_wire::AgentMethod::BusinessRequest
            && !self.business_pending.contains_key(&request.ticket);
        if valid && self.owner.borrow_mut().request(request.method, request.params.clone(), request.ticket).is_ok() {
            self.business_pending.insert(request.ticket, scope.epoch);
            self.remember_command_intent(request.ticket, request.method, &request.params, cx);
        } else { self.workbench.update(cx, |view, cx| view.rejected(request.ticket, cx)); }
    }
    fn business_closed(&mut self, epoch: u64, cx: &mut Context<Self>) {
        self.command_intents.clear();
        self.business_pending.retain(|_, e| *e != epoch);
        let tickets: Vec<_> = self.effect_pending.iter().filter(|(_, f)| f.old_scope.epoch == epoch).map(|(t, _)| *t).collect();
        for ticket in tickets { if let Some(flight) = self.effect_pending.remove(&ticket) {
            if let Some(slot) = self.conversations.get(&flight.key) { slot.view.update(cx, |v, cx| v.release_session_effect(&flight.draft, cx)); }
        } }
        self.workbench.update(cx, |view, cx| view.owner_closed(epoch, cx));
    }
    fn set_parent_readonly(&mut self, readonly: bool, cx: &mut Context<Self>) {
        if readonly { self.retire_clipboard(); }
        let readonly = readonly || self.close_frozen;
        for (key, pane) in &self.conversations {
            if self.close_frozen || !readonly || self.selected.as_ref() == Some(key) {
                // UI-only gate: preserves backend, actual RPCs, drafts and their original receipts.
                pane.view.update(cx, |view, cx| view.set_readonly_surface(readonly, cx));
            }
        }
    }
    fn close_child_surface(&mut self, cx: &mut Context<Self>) {
        if self.child_surface.take().is_some() { self.set_parent_readonly(false, cx); }
        cx.notify();
    }
    fn sync_panes(&mut self, cx: &mut Context<Self>) {
        if !self.active || !self.ready || self.business_open || self.auth_open || self.child_surface.is_some()
            || self.draft_close_requested || self.close_frozen || self.state != OwnerState::Ready { self.retire_clipboard(); }
        let scope = self.business_scope(cx);
        if self.child_surface.as_ref().is_some_and(|view| {
            let mut parent = scope.clone(); parent.active = self.active && self.ready && self.state == OwnerState::Ready;
            !view.read(cx).projection().current(&parent)
        }) { self.close_child_surface(cx); }
        self.workbench.update(cx, |view, cx| view.set_scope(scope, cx));
        let epoch = self.epoch.unwrap_or(1);
        let ready = self.ready && self.state == OwnerState::Ready;
        for (key, pane) in &self.panes {
            let active = self.active && self.selected.as_ref() == Some(key);
            pane.view.update(cx, |view, cx| {
                view.set_development(self.development, cx); view.set_persistence(self.interactive, cx);
                view.set_resources_enabled(self.interactive, cx);
                view.set_active(active, epoch, self.selection, cx); view.set_transport_ready(ready, cx);
            });
        }
        for (key, pane) in &self.conversations {
            // Reserved old composer retains its exact receipt until the actual
            // effect response/Closed; fresh revision is held by Root meanwhile.
            if self.effect_pending.values().any(|flight| !flight.ack && &flight.key == key) { continue; }
            let active = self.active && ready && self.selected.as_ref() == Some(key);
            pane.view.update(cx, |view, cx| view.set_active(active, epoch, self.selection, cx));
        }
    }
    fn select_session(&mut self, key: String, cx: &mut Context<Self>) {
        if !self.active || !self.effect_pending.is_empty() { return; }
        self.close_child_surface(cx);
        let Some(epoch) = self.epoch else { return; };
        if self.drafts.get(&key).is_some_and(|row| Some(&row.cwd) == self.cwd.as_ref()) {
            if self.selected.as_ref() != Some(&key) { self.advance_selection(); }
            if !self.active { return; }
            self.selected = Some(key.clone()); self.sessions_open = false;
            self.deferred_open = None;
            self.sync_panes(cx);
            self.ensure_conversation(key.clone(), true, cx);
            // Reuse the original composer, including an unsubmitted draft. No backend allocation.
            if let Some(pane) = self.panes.get(&key) {
                if pane.view.read(cx).needs_read() {
                    self.deferred_open = Some((key, self.selection)); self.start_deferred(cx);
                }
            }
            cx.notify(); return;
        }
        let Some(target) = self.sessions.as_ref().and_then(|list| list.rows.iter()
            .find(|row| row.key == key).map(|row| row.target.clone())) else { return; };
        // A rejected new target leaves the selected pane and its generation intact.
        if !self.panes.contains_key(&key) && self.panes.len() >= ROW_WINDOW {
            self.notice = "已打开会话缓存已满 · 原视图保留"; return;
        }
        if self.selected.as_ref() != Some(&key) { self.advance_selection(); }
        if !self.active { return; }
        if !self.panes.contains_key(&key) {
            // Keep one constant entity per exact (cwd/path/header ID), including hidden sessions.
            let tickets = self.tickets.clone(); let selection = self.selection;
            let view = cx.new(|cx| HistoryPane::new(target, epoch, selection, tickets, cx));
            let event_key = key.clone();
            let events = cx.subscribe(&view, move |this, _, event: &HistoryPaneEvent, cx| {
                match event {
                    HistoryPaneEvent::Read(request) => this.admit_history(&event_key, request.clone(), cx),
                    HistoryPaneEvent::Reading { ticket, method, params } => this.admit_reading(&event_key, *ticket, *method, params.clone(), cx),
                    HistoryPaneEvent::Resource(intent) => this.resource_intent(&event_key, intent, cx),
                }
            });
            view.update(cx, |view, cx| {
                view.set_palette(self.palette, cx); view.set_development(self.development, cx);
            });
            self.panes.insert(key.clone(), SessionPane { view, _events: events });
        }
        self.selected = Some(key.clone()); self.sessions_open = false; self.sync_panes(cx);
        self.ensure_conversation(key.clone(), false, cx);
        if self.panes.get(&key).is_some_and(|pane| pane.view.read(cx).needs_read()) {
            self.deferred_open = Some((key, self.selection)); self.start_deferred(cx);
        }
        cx.notify();
    }
    /// The actual currently mounted parent pane owns every source dimension.
    /// This gate is repeated at click, transport dispatch and publication.
    fn current_resource(&self, receipt: &crate::history_projection::ResourceReceipt, cx: &gpui::App) -> bool {
        self.active && self.interactive && self.ready && self.state == OwnerState::Ready
            && self.owner.borrow().state() == OwnerState::Ready
            && self.epoch == Some(receipt.connection_epoch) && self.selection == receipt.selection
            && self.child_surface.is_none() && !self.draft_close_requested
            && !self.effect_pending.values().any(|flight| !flight.ack)
            && self.selected.as_ref().and_then(|key| self.panes.get(key))
                .is_some_and(|pane| pane.view.read(cx).owns_resource(receipt))
    }
    fn retire_stale_remote(&mut self, cx: &mut Context<Self>) {
        if self.remote.read(cx).visible_receipt().is_some_and(|receipt| !self.current_resource(receipt, cx)) {
            self.remote.update(cx, |view, cx| view.retire(cx));
        }
    }
    fn resource_intent(&mut self, key: &str, intent: &crate::history_projection::HistoryResourceIntent, cx: &mut Context<Self>) {
        if self.selected.as_deref() != Some(key) || !self.current_resource(intent.receipt(), cx) { return; }
        use crate::history_projection::HistoryResourceIntent;
        match intent {
            HistoryResourceIntent::PreviewImage { receipt, url } => {
                self.remote.update(cx, |view, cx| view.open(receipt.clone(), url.clone(), cx));
            }
            HistoryResourceIntent::OpenLink { receipt, url } => {
                if !self.remote_open_pending.is_empty() || !crate::history_projection::resource_url(url) { return; }
                let Some(ticket) = self.tickets.get().checked_add(1).filter(|n| *n <= 9_007_199_254_740_991) else { return; };
                self.tickets.set(ticket);
                let params = json!({"target":receipt.target,"url":url});
                // No platform URL action in the GUI: the owner holds the actual helper RPC.
                if self.current_resource(receipt, cx)
                    && self.owner.borrow_mut().request(ReadMethod::RemoteOpen, params, ticket).is_ok() {
                    self.remote_open_pending.insert(ticket, ResourceLinkFlight { key: key.into(), receipt: receipt.clone(), url: url.clone() });
                }
            }
        }
    }
    fn admit_remote_preview(&mut self, request: &crate::remote_resource_panel::RemotePreviewRequest, cx: &mut Context<Self>) {
        let owns = self.remote.read(cx).owns_request(request) && self.current_resource(&request.receipt, cx);
        let admitted = owns && self.owner.borrow_mut().request(request.method, request.params.clone(), request.ticket).is_ok();
        if !admitted { self.remote.update(cx, |view, cx| view.rejected(request.ticket, cx)); }
    }
    fn admit_history(&mut self, key: &str, request: HistoryRequest, cx: &mut Context<Self>) {
        let epoch = self.epoch.unwrap_or(0);
        let target_matches = self.panes.get(key).and_then(|pane| pane.view.read(cx).target()).is_some_and(|target|
            request.params["target"]["cwd"].as_str() == Some(target.cwd.as_str())
            && request.params["target"]["sessionPath"].as_str() == Some(target.session_path.as_str())
            && request.params["target"]["sessionId"].as_str() == Some(target.session_id.as_str()));
        let owns = target_matches && self.active && self.selected.as_deref() == Some(key)
            && request.params["target"]["selectionRevision"].as_u64() == Some(self.selection)
            && self.state == OwnerState::Ready && self.ready && !self.history_pending.values().any(|f| matches!(f.method, ReadMethod::HistoryPage | ReadMethod::HistoryIndex))
            && matches!(request.method, ReadMethod::HistoryPage | ReadMethod::HistoryIndex);
        let admitted = owns && self.owner.borrow_mut().read(request.method, request.params, request.ticket).is_ok();
        if admitted {
            self.history_pending.insert(request.ticket, HistoryFlight { key: key.to_owned(), epoch, method: request.method });
        } else if let Some(pane) = self.panes.get(key) {
            pane.view.update(cx, |view, cx| view.admission_failed(request.ticket, cx));
        }
        cx.notify();
    }
    fn start_deferred(&mut self, cx: &mut Context<Self>) {
        if self.history_pending.values().any(|f| matches!(f.method, ReadMethod::HistoryPage | ReadMethod::HistoryIndex)) { return; }
        let Some((key, selection)) = self.deferred_open.take() else { return; };
        if !self.active || self.selected.as_ref() != Some(&key) || self.selection != selection
            || !self.ready || self.state != OwnerState::Ready { return; }
        if let Some(pane) = self.panes.get(&key) {
            if pane.view.read(cx).needs_read() && !pane.view.read(cx).pending() {
                pane.view.update(cx, |view, cx| view.resume_read(cx));
            }
        }
    }
}
fn retire_to_null(active: bool, has_target: bool) -> bool { !active || !has_target }
fn source_key(target: &HistoryTarget) -> String {
    format!("{}\0{}\0{}", target.cwd, target.session_path, target.session_id)
}
fn bind_local_allocation(drafts: &mut BTreeMap<String, LocalDraftRow>, aliases: &mut BTreeMap<String, String>, key: &str, target: &HistoryTarget) -> bool {
    let Some(row) = drafts.get_mut(key) else { return false; };
    if row.cwd != target.cwd || row.target.as_ref().is_some_and(|old| source_key(old) != source_key(target)) { return false; }
    row.target = Some(target.clone());
    aliases.insert(source_key(target), key.into());
    true
}
fn reconcile_local_rows(window: &mut SessionWindow, drafts: &mut BTreeMap<String, LocalDraftRow>, aliases: &mut BTreeMap<String, String>) {
    // A new header at an allocated path retires the old source. Absence alone may
    // reflect discovery lag; unallocated drafts never depend on a listing.
    drafts.retain(|_, local| !local.target.as_ref().is_some_and(|target| window.rows.iter().any(|row|
        row.target.cwd == target.cwd && row.target.session_path == target.session_path
            && row.target.session_id != target.session_id)));
    aliases.retain(|source, key| drafts.get(key).and_then(|row| row.target.as_ref())
        .is_some_and(|target| source_key(target) == *source));
    for row in &mut window.rows {
        if let Some(alias) = aliases.get(&source_key(&row.target)) { row.key = alias.clone(); }
    }
}
fn metadata_retry(error: bool, sessions_missing: bool, cwd_present: bool) -> bool {
    error || (sessions_missing && cwd_present)
}
fn listing_keeps_selection(window: &SessionWindow, key: &str) -> bool {
    window.rows.iter().any(|row| row.key == key)
}
fn initial_session(window: &SessionWindow, selected: Option<&str>) -> Option<String> {
    if selected.is_some() { return None; }
    window.rows.first().map(|row| row.key.clone())
}
/// Match Node's absolute lexical cwd identity without resolving symlink aliases.
pub fn normalize_cwd(cwd: &str) -> Option<String> {
    use std::path::{Component, Path, PathBuf};
    if cwd.contains('\0') || cwd.encode_utf16().count() > 4096 || !Path::new(cwd).is_absolute() { return None; }
    let mut normalized = PathBuf::new();
    for part in Path::new(cwd).components() {
        match part {
            Component::RootDir | Component::Normal(_) => normalized.push(part.as_os_str()),
            Component::CurDir => {}, Component::ParentDir => { normalized.pop(); },
            Component::Prefix(_) => return None,
        }
    }
    normalized.to_str().map(str::to_owned)
}
fn valid_cwd(cwd: &str) -> bool { normalize_cwd(cwd).as_deref() == Some(cwd) }
/// Plain display strings only; control characters are replaced and display truncation is explicit.
fn display_field(text: &str) -> String {
    let mut chars = text.chars();
    let mut result: String = chars.by_ref().take(FIELD_WINDOW)
        .map(|ch| if ch.is_control() { ' ' } else { ch }).collect();
    if chars.next().is_some() { result.push_str("… [字段截断]"); }
    result
}
fn preview_field(text: &str) -> String {
    let mut chars = text.chars();
    let short: String = chars.by_ref().take(96).collect();
    let mut short = display_field(&short);
    if chars.next().is_some() { short.push('…'); }
    short
}
fn status_projection(value: &Value) -> Option<String> {
    if value.get("readOnly")?.as_bool()? != true || value.get("agentEnabled")?.as_bool()? != false { return None; }
    let phase = match value.get("status")?.get("phase")?.as_str()? {
        "stopped" => "已停止", "starting" => "启动中", "ready" => "工作区已选择", "running" => "运行中", "error" => "异常",
        _ => "未知阶段",
    };
    Some(format!("readOnly: true · agentEnabled: false · 后端状态: {phase}"))
}
fn session_projection(value: &Value, cwd: &str) -> Option<SessionWindow> {
    let list = value.as_array()?;
    let mut rows = Vec::new(); let mut seen = BTreeSet::new();
    for item in list {
        let path = item.get("path")?.as_str()?; let id = item.get("id")?.as_str()?;
        if path.is_empty() || id.is_empty() || path.contains('\0') || id.contains('\0')
            || path.encode_utf16().count() > 4096 || id.encode_utf16().count() > 512 { return None; }
        if item.get("projectCwd")?.as_str()? != cwd { return None; }
        if !seen.insert((path, id)) { return None; }
        item.get("messageCount")?.as_u64()?;
        item.get("timestamp")?.as_str()?;
        let name = match item.get("name") { None | Some(Value::Null) => "未命名会话", Some(value) => value.as_str()? };
        let preview = match item.get("preview") {
            None | Some(Value::Null) => "暂无预览", Some(value) => value.as_str()?,
        };
        if rows.len() < ROW_WINDOW {
            rows.push(SessionRow { key: format!("{path}\0{id}"), target: HistoryTarget {
                cwd: cwd.to_owned(), session_path: path.to_owned(), session_id: id.to_owned() },
                text: format!("{}\n{}", display_field(name), preview_field(preview)) });
        }
    }
    Some(SessionWindow { rows, total: list.len() })
}
fn state_label(state: OwnerState) -> &'static str {
    match state { OwnerState::Dormant => "尚未连接", OwnerState::Connecting => "连接中",
        OwnerState::Ready => "只读连接就绪", OwnerState::Closing => "关闭中 · 等待实际收口",
        OwnerState::Closed => "连接已实际收口", OwnerState::Failed => "连接异常 · 收口状态另列" }
}
impl Render for ReadOnlyView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.retire_stale_remote(cx);
        let c = self.palette.colors();
        let narrow = f32::from(window.viewport_size().width) < 760.;
        let business_stacked = f32::from(window.viewport_size().width) < 1100.;
        let business_height = (f32::from(window.viewport_size().height) * 0.4).clamp(180., 320.);
        let connect_enabled = self.active && !self.local_start.attempted
            && self.paths.as_ref().is_some_and(|paths| paths.validate().is_ok()) && self.state == OwnerState::Dormant;
        let refresh_enabled = self.can_refresh();
        let close_enabled = self.active && self.paths.is_some() && self.transport_pending
            && !matches!(self.state, OwnerState::Closing | OwnerState::Closed);
        let mut body = div().id("readonly-metadata-scroll").size_full().min_h_0().p_4().flex().flex_col().gap_3()
            .overflow_y_scroll().track_scroll(&self.scroll)
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.focus.focus(window, cx)))
            .when(self.development, |view| view.child(div().p_4().rounded(px(CARD_RADIUS)).border_1()
                .border_color(rgb(c.border)).bg(rgb(c.surface))
                .child(SelectableText::new("readonly-status-text", self.status.clone().unwrap_or_else(|| "尚无成功状态快照".into())))));
        if self.interactive && self.projects_open {
            for (cwd, name) in self.project_rows.iter().chain(self.worktree_rows.iter()) {
                let cwd = cwd.clone();
                body = body.child(theme::button(gpui::ElementId::Name(format!("workspace:{cwd}").into()), name.clone(), self.palette)
                    .on_click(cx.listener(move |this, _, _, cx| this.choose_cwd(cwd.clone(), cx))));
            }
        }
        for (key, row) in &self.drafts {
            if Some(&row.cwd) != self.cwd.as_ref() { continue; }
            let key = key.clone();
            let selected = self.selected.as_ref() == Some(&key);
            body = body.child(Button::new(gpui::ElementId::Name(format!("readonly-row:{key}").into()))
                .w_full().p_3().flex_shrink_0().rounded(px(CARD_RADIUS)).border_1()
                .border_color(rgb(if selected { c.accent } else { c.border }))
                .bg(rgb(if selected { c.panel } else { c.surface })).text_color(rgb(c.text)).text_size(px(12.))
                .focus_visible(move |style| style.border_color(rgb(c.accent)))
                .disabled(!self.active)
                .when_some(row.target.as_ref(), |view, target| view.child(self.pending_navigation.marker(&target.cwd, &target.session_path, self.palette)))
                .child(if row.target.is_some() { "新会话" } else { "本地草稿 · 未分配会话" })
                .on_click(cx.listener(move |this, _, _, cx| this.select_session(key.clone(), cx))));
        }
        if let Some(sessions) = &self.sessions {
            body = body.child(div().text_size(px(11.)).text_color(rgb(c.muted)).child(
                if sessions.total > ROW_WINDOW { format!("显示前 {} 个会话", ROW_WINDOW) }
                else { format!("{} 个会话", sessions.total) }));
            for row in &sessions.rows {
                if self.drafts.contains_key(&row.key) { continue; }
                let key = row.key.clone();
                let selected = self.selected.as_ref() == Some(&key);
                body = body.child(Button::new(gpui::ElementId::Name(format!("readonly-row:{}", row.key).into()))
                    .w_full().p_3().flex_shrink_0().rounded(px(CARD_RADIUS)).border_1()
                    .border_color(rgb(if selected { c.accent } else { c.border }))
                    .bg(rgb(if selected { c.panel } else { c.surface })).text_color(rgb(c.text)).text_size(px(12.))
                    .focus_visible(move |style| style.border_color(rgb(c.accent)))
                    .disabled(!self.active)
                    .child(self.pending_navigation.marker(&row.target.cwd, &row.target.session_path, self.palette))
                    .child(row.text.clone())
                    .on_click(cx.listener(move |this, _, _, cx| this.select_session(key.clone(), cx))));
            }
        } else {
            body = body.child(div().text_size(px(12.)).text_color(rgb(c.muted)).child("尚无成功会话列表快照"));
        }
        let selected_pane = self.selected.as_ref().and_then(|key| self.panes.get(key)).map(|pane| pane.view.clone());
        let selected_conversation = self.selected.as_ref().and_then(|key| self.conversations.get(key)).map(|pane| pane.view.clone());
        // Mount modal content outside the history/composer scroll clips, once.
        let child_visible = self.child_surface.is_some();
        let overlay = if child_visible { None } else { selected_conversation.as_ref().map(|pane| pane.update(cx, |pane, cx| pane.render_overlays(window, cx))) };
        let auth_overlay = if self.auth_open && self.interactive {
            let entity = cx.entity();
            let width = (f32::from(window.viewport_size().width) - 32.).clamp(1., 520.);
            let height = (f32::from(window.viewport_size().height) - 32.).clamp(1., 560.);
            Some(Dialog::new(cx).focus_handle(self.auth_focus.clone()).on_ok(|_, _, _| false)
                .on_open_change(move |open, _, window, cx| {
                    if !open { entity.update(cx, |this, cx| { if this.auth_open { this.toggle_auth(window, cx); } }); }
                })
                .backdrop(DialogBackdrop::new().size_full().bg(gpui::black().opacity(0.65)))
                .popup(DialogPopup::new().w(px(width)).h(px(height)).flex().flex_col()
                    .bg(rgb(c.panel)).text_color(rgb(c.text)).border_1().border_color(rgb(c.border)).rounded(px(CARD_RADIUS))
                    .child(div().p_2().flex().justify_end().child(theme::button("workspace-auth-hide", "隐藏认证", self.palette)
                        .on_click(cx.listener(|this, _, window, cx| this.toggle_auth(window, cx)))))
                    .child(div().flex_1().min_h_0().child(self.auth.clone()))).into_any_element())
        } else { None };
        let listing = div().size_full().min_h_0().flex().flex_col()
            .child(div().relative().flex_1().min_h_0().child(body)
                .child(Scrollbar::vertical(&self.scroll).id("readonly-scrollbar").mode(ScrollbarMode::Always)))
            .when(self.interactive, |view| view.child(self.pending_footer(cx)));
        let content = div().size_full().min_h_0().flex()
            .when(!narrow || self.sessions_open || selected_pane.is_none(), |view| view.child(
                div().w(px(if narrow { 220. } else { 280. })).min_w_0().h_full().flex_shrink_0()
                    .border_r_1().border_color(rgb(c.border)).child(listing)))
            .child(div().relative().flex_1().min_w_0().min_h_0().h_full()
                // Parent entities remain mounted with their original geometry and scroll handles.
                .child(div().size_full().min_h_0().flex().flex_col().when(child_visible, |view| view.invisible())
                    .child(div().flex_1().min_h_0().overflow_hidden().when_some(selected_pane, |view, pane| view.child(pane)))
                    .when_some(selected_conversation, |view, pane| view.child(div().id("workspace-conversation-scroll").flex_shrink_0().max_h(px(360.)).overflow_y_scroll().p_3().child(pane))))
                .when_some(self.child_surface.clone(), |view, child| view.child(div().absolute().inset_0().size_full().occlude().child(child))));
        div().id("readonly-view").relative().track_focus(&self.focus).size_full().min_h_0().flex().flex_col()
            .bg(rgb(c.background)).text_color(rgb(c.text))
            .on_action(cx.listener(|_, _: &gpui_base::input::Copy, window, cx| {
                if !crate::selection::copy_selected(window, cx) { cx.propagate(); }
            }))
            .child(div().px_4().py_2().flex_shrink_0().flex().flex_col().gap_2()
                .child(div().text_size(px(13.)).child(if self.interactive { "会话" } else { "历史会话 · 只读" }))
                .child(div().flex().flex_wrap().gap_2()
                    .when(self.interactive, |view| view
                        .child(theme::button("workspace-auth", "认证", self.palette)
                            .on_click(cx.listener(|this, _, window, cx| this.toggle_auth(window, cx))))
                        .child(theme::button("workspace-business", "业务", self.palette)
                            .on_click(cx.listener(|this, _, _, cx| { this.command_ui_epoch = this.command_ui_epoch.saturating_add(1); this.business_open = !this.business_open; this.sync_panes(cx); cx.notify(); })))
                        .child(theme::button("workspace-projects", "项目 / 分支", self.palette)
                            .on_click(cx.listener(|this, _, _, cx| { this.projects_open = !this.projects_open; this.sessions_open = true; cx.notify(); })))
                        .child(theme::button("workspace-new", "新建会话", self.palette).disabled(!self.ready || self.cwd.is_none())
                            .on_click(cx.listener(|this, _, _, cx| this.new_conversation(cx)))))
                    .when(self.development, |view| view.child(
                        theme::button("readonly-connect", "启动本地后端", self.palette).disabled(!connect_enabled)
                            .on_click(cx.listener(|this, _, _, cx| this.connect(false, cx)))))
                    .when(self.development || (refresh_enabled && metadata_retry(self.metadata_error,
                        self.sessions.is_none(), self.cwd.is_some())), |view| view.child(
                        theme::button("readonly-refresh", if self.development { "刷新会话" } else { "重新读取" }, self.palette)
                            .disabled(!refresh_enabled).on_click(cx.listener(|this, _, _, cx| this.refresh(cx)))))
                    .when(narrow && self.selected.is_some(), |view| view.child(theme::button("readonly-list", "会话列表", self.palette)
                        .on_click(cx.listener(|this, _, _, cx| { this.sessions_open = !this.sessions_open; cx.notify(); }))))
                    .when(self.development, |view| view.child(
                        theme::button("readonly-close", "关闭本地后端", self.palette).disabled(!close_enabled)
                            .on_click(cx.listener(|this, _, _, cx| this.close(cx))))))
                .when(self.development, |view| view
                    .child(div().text_size(px(11.)).text_color(rgb(c.muted)).child(format!(
                        "{} · epoch {} · PID {} · 未答 {} · owner 占槽 {}", state_label(self.state),
                        self.epoch.map(|v| v.to_string()).unwrap_or_else(|| "待回执".into()),
                        self.pid.map(|v| v.to_string()).unwrap_or_else(|| "待回执".into()),
                        self.pending.len() + self.history_pending.len(), self.transport_pending)))
                    .child(div().text_size(px(11.)).text_color(rgb(c.muted)).child(if self.paths.is_none() {
                        "未提供显式业务路径 · 操作停用".to_owned()
                    } else if let Some(cwd) = self.cwd.as_deref().filter(|cwd| valid_cwd(cwd)) {
                        format!("会话目录: {}", display_field(cwd))
                    } else { "未提供有效显式 cwd · 刷新仅读取状态".to_owned() })))
                .when_some(self.command_feedback.clone(), |view, text| view.child(div().id("command-navigation-notice").max_h(px(100.)).overflow_y_scroll().text_size(px(11.)).child(text)))
                .when_some(self.command_debug.clone(), |view, text| view.child(div().id("command-debug").text_size(px(11.)).child(text)))
                .child(div().text_size(px(11.)).text_color(rgb(c.warm)).child(self.notice)))
            .child(div().flex_1().min_h_0().flex().when(business_stacked, |view| view.flex_col())
                .child(div().flex_1().min_w_0().min_h_0().child(content))
                .when(self.business_open && self.interactive, |view| view.child(
                    div().flex_shrink_0().min_h_0().border_color(rgb(c.border))
                        .when(business_stacked, |view| view.w_full().h(px(business_height)).border_t_1())
                        .when(!business_stacked, |view| view.w(px(390.)).h_full().border_l_1())
                        .child(self.workbench.clone()))))
            .when_some(overlay, |view, overlay| view.child(overlay))
            .child(self.remote.clone())
            .when_some(auth_overlay, |view, overlay| view.child(overlay))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn host_shutdown_has_one_saved_snapshot_ui_freeze_path_and_child_return_keeps_gate() {
        let source = include_str!("read_only_view.rs").split("#[cfg(test)]").next().unwrap();
        assert_eq!(source.matches(".request_shutdown()").count(), 1);
        let freeze = source.split("    fn freeze_and_shutdown(").nth(1).unwrap().split("    pub fn flush_drafts(").next().unwrap();
        let proof = freeze.find("self.drafts_drained(cx)").unwrap();
        let preflight = freeze.find("v.can_freeze_close(window, cx)").unwrap();
        let ui = freeze.find("v.freeze_close(window, cx)").unwrap();
        let drain = freeze.find(".request_shutdown()").unwrap();
        assert!(proof < preflight && preflight < ui && ui < drain);
        assert!(freeze.contains("self.active = false"));
        let readonly = source.split("    fn set_parent_readonly(").nth(1).unwrap().split("    fn close_child_surface(").next().unwrap();
        assert!(readonly.contains("readonly || self.close_frozen"));
        let activate = source.split("    pub fn set_active(").nth(1).unwrap().split("    pub fn start_local_backend(").next().unwrap();
        assert!(activate.contains("if self.close_frozen { return; }"));
    }
    #[test]
    fn remote_link_success_is_exact_to_original_target_and_url() {
        use super::*;
        let target = json!({"cwd":"/work","sessionPath":"/sdk/a","sessionId":"a","selectionRevision":1});
        let good = json!({"target":target,"url":"https://example.test/page","opened":true});
        assert!(remote_opened(&good, &target, "https://example.test/page"));
        assert!(!remote_opened(&good, &target, "https://example.test/other"));
        let mut changed = target.clone(); changed["selectionRevision"] = json!(2);
        assert!(!remote_opened(&good, &changed, "https://example.test/page"));
        let mut changed = good.clone(); changed["opened"] = json!(false);
        assert!(!remote_opened(&changed, &target, "https://example.test/page"));
        let mut changed = good; changed["extra"] = json!(true);
        assert!(!remote_opened(&changed, &target, "https://example.test/page"));
    }
    #[test]
    fn business_panel_requires_all_current_workspace_gates() {
        use super::*;
        assert!(business_active(true, true, true, true, OwnerState::Ready));
        for flags in 0u8..15 {
            assert!(!business_active(flags & 1 != 0, flags & 2 != 0, flags & 4 != 0, flags & 8 != 0, OwnerState::Ready));
        }
        for state in [OwnerState::Dormant, OwnerState::Connecting, OwnerState::Closing, OwnerState::Closed, OwnerState::Failed] {
            assert!(!business_active(true, true, true, true, state));
        }
    }
    use super::*;
    #[test]
    fn hide_reactivate_has_one_target_per_revision_for_existing_and_draft() {
        for has_target in [true, false] {
            // Hiding owns revision 8 and registers only null.
            assert!(retire_to_null(false, has_target));
            // On revision 9 a real target is registered solely by its pane;
            // a draft's null retirement and pane registration are identical.
            assert_eq!(retire_to_null(true, has_target), !has_target);
        }
    }
    #[test]
    fn workspace_directory_receipts_survive_initial_selection_in_both_orders() {
        for (method, directory_first) in [(ReadMethod::ProjectList, true), (ReadMethod::ProjectList, false),
            (ReadMethod::ProjectWorktrees, true), (ReadMethod::ProjectWorktrees, false)] {
            let intent = ReadIntent { epoch: 7, visibility: 3, cwd: Some("/fixture".into()), method };
            let reply = Response { connection_epoch: 7, ticket: 2, id: 1,
                method, result: Ok(json!({"selectionRevision":4,"cwd":"/fixture"})) };
            let mut selection = 4;
            if !directory_first { selection += 1; } // SessionList auto-selects its first row.
            assert!(intent.accepts(&reply, true, 3, Some("/fixture")));
            if directory_first { selection += 1; }
            assert_eq!(selection, 5);
            assert!(intent.accepts(&reply, true, 3, Some("/fixture")));
            assert!(!intent.accepts(&reply, true, 3, Some("/B"))); // exact cwd
            assert!(!intent.accepts(&reply, true, 4, Some("/B"))); // cwd B
            assert!(!intent.accepts(&reply, true, 5, Some("/fixture"))); // cwd A again
            assert!(!intent.accepts(&reply, false, 3, Some("/fixture")));
        }
    }
    #[test]
    fn local_draft_refresh_hidden_allocation_and_source_alias_keep_the_ui_key() {
        let key = "draft-intent:5".to_owned();
        let mut drafts = BTreeMap::from([(key.clone(), LocalDraftRow { cwd: "/fixture".into(), target: None })]);
        let mut aliases = BTreeMap::new();
        let mut empty = SessionWindow { rows: vec![], total: 0 };
        reconcile_local_rows(&mut empty, &mut drafts, &mut aliases);
        assert!(drafts.contains_key(&key)); // switching away/refresh keeps a navigable UI row
        assert!(drafts[&key].target.is_none()); // no fabricated SDK identity
        let target = HistoryTarget { cwd: "/fixture".into(), session_path: "/fixture/a.jsonl".into(), session_id: "a".into() };
        // The parent accepts the cached entity's allocation fact even while B is selected.
        let selected = "B";
        assert!(bind_local_allocation(&mut drafts, &mut aliases, &key, &target));
        assert!(bind_local_allocation(&mut drafts, &mut aliases, &key, &target));
        let mut conflicting = target.clone(); conflicting.session_id = "other".into();
        assert!(!bind_local_allocation(&mut drafts, &mut aliases, &key, &conflicting));
        conflicting.cwd = "/elsewhere".into();
        assert!(!bind_local_allocation(&mut drafts, &mut aliases, &key, &conflicting));
        reconcile_local_rows(&mut empty, &mut drafts, &mut aliases);
        assert_eq!(selected, "B");
        assert_eq!(source_key(drafts[&key].target.as_ref().unwrap()), source_key(&target));
        let rows = json!([{"path":"/fixture/a.jsonl","id":"a","timestamp":"unknown",
            "messageCount":0,"projectCwd":"/fixture"}]);
        let mut discovered = session_projection(&rows, "/fixture").unwrap();
        reconcile_local_rows(&mut discovered, &mut drafts, &mut aliases);
        assert_eq!(discovered.rows[0].key, key); // one entity/key across local and SDK discovery
        assert_eq!(drafts.len(), 1);
        let mut replaced = session_projection(&json!([{"path":"/fixture/a.jsonl","id":"new-header",
            "timestamp":"unknown","messageCount":0,"projectCwd":"/fixture"}]), "/fixture").unwrap();
        reconcile_local_rows(&mut replaced, &mut drafts, &mut aliases);
        assert!(drafts.is_empty()); assert!(aliases.is_empty());
        assert_ne!(replaced.rows[0].key, key);
    }
    #[test]
    fn local_start_is_single_attempt_and_requires_normal_active_configured_dormant_view() {
        let mut start = LocalBackendStart::default();
        for (active, development, configured, state) in [
            (false, false, true, OwnerState::Dormant),
            (true, true, true, OwnerState::Dormant),
            (true, false, false, OwnerState::Dormant),
            (true, false, true, OwnerState::Connecting),
            (true, false, true, OwnerState::Ready),
            (true, false, true, OwnerState::Closing),
            (true, false, true, OwnerState::Closed),
            (true, false, true, OwnerState::Failed),
        ] {
            assert!(!start.claim(active, development, configured, state));
            assert!(!start.attempted);
        }
        assert!(start.claim(true, false, true, OwnerState::Dormant));
        for state in [OwnerState::Dormant, OwnerState::Failed, OwnerState::Closed] {
            assert!(!start.claim(true, false, true, state));
        }
        let mut paths = ReadOnlyPaths { node: "/fixture/node".into(), entry: "/fixture/entry".into(),
            runtime_entry: "/fixture/runtime".into(), user_data: "/fixture/profile".into(),
            sdk_agent_dir: "/fixture/sdk".into(), catalog_coding_root: None, catalog_ai_root: None, preview_executable: None, external_opener: None };
        assert!(paths.validate().is_ok());
        paths.sdk_agent_dir = "".into();
        assert!(paths.validate().is_err());
    }
    #[test]
    fn connection_load_is_explicit_once_and_scope_bound() {
        let mut intent: Option<ConnectReadIntent> = None;
        assert!(!intent.take().is_some_and(|intent| intent.accepts(7, true, 3)));
        intent = Some(ConnectReadIntent { visibility: 3, epoch: Some(7) });
        assert!(intent.take().is_some_and(|intent| intent.accepts(7, true, 3)));
        // Failure or another Ready event has no remaining automatic load intent.
        assert!(!intent.take().is_some_and(|intent| intent.accepts(7, true, 3)));
        for (epoch, active, visibility) in [(8, true, 3), (7, false, 3), (7, true, 4), (7, true, 5)] {
            let old = ConnectReadIntent { visibility: 3, epoch: Some(7) };
            assert!(!old.accepts(epoch, active, visibility));
        }
        assert!(!ConnectReadIntent { visibility: 3, epoch: None }.accepts(7, true, 3));
    }
    #[test]
    fn first_session_selection_preserves_existing_source_and_cache() {
        let rows = json!([{"path":"/fixture/a.jsonl","id":"a","timestamp":"unknown",
            "messageCount":2,"projectCwd":"/fixture","name":"会话 A","preview":"简短预览"}]);
        let window = session_projection(&rows, "/fixture").unwrap();
        assert_eq!(initial_session(&window, None).as_deref(), Some("/fixture/a.jsonl\0a"));
        assert!(initial_session(&window, Some("/fixture/cached.jsonl\0cached")).is_none());
        assert!(listing_keeps_selection(&window, "/fixture/a.jsonl\0a"));
        assert!(!listing_keeps_selection(&window, "/fixture/a.jsonl\0replaced-header"));
        assert!(!listing_keeps_selection(&window, "/fixture/cached.jsonl\0cached"));
        // A changed discovery retires the old intent before selecting this first row.
        assert_eq!(initial_session(&window, None).as_deref(), Some("/fixture/a.jsonl\0a"));
        assert_eq!(window.rows[0].text, "会话 A\n简短预览");
        assert!(initial_session(&SessionWindow { rows: vec![], total: 0 }, None).is_none());
    }
    #[test]
    fn retired_initial_listing_allows_explicit_retry_without_automatic_reads() {
        assert!(metadata_retry(false, true, true));
        assert!(metadata_retry(true, false, true));
        assert!(!metadata_retry(false, false, true));
        assert!(!metadata_retry(false, true, false));
        assert_eq!(preview_field("短\n预览"), "短 预览");
        assert_eq!(preview_field(&"字".repeat(97)), format!("{}…", "字".repeat(96)));
    }
    #[test]
    fn absolute_cwd_is_lexical_and_preserves_alias_names() {
        assert_eq!(normalize_cwd("/fixture/./alias/../work/"), Some("/fixture/work".into()));
        assert_eq!(normalize_cwd("/../../"), Some("/".into()));
        assert!(normalize_cwd("relative").is_none());
        assert!(normalize_cwd("/bad\0cwd").is_none());
    }
    #[test]
    fn stale_visibility_epoch_and_method_never_publish() {
        let intent = ReadIntent { epoch: 7, visibility: 3, cwd: None, method: ReadMethod::Status };
        let mut reply = Response { connection_epoch: 7, ticket: 2, id: 1, method: ReadMethod::Status, result: Ok(Value::Null) };
        assert!(intent.accepts(&reply, true, 3, None));
        assert!(!intent.accepts(&reply, false, 3, None)); assert!(!intent.accepts(&reply, true, 4, None));
        reply.connection_epoch = 8; assert!(!intent.accepts(&reply, true, 3, None));
        reply.connection_epoch = 7; reply.method = ReadMethod::Sessions; assert!(!intent.accepts(&reply, true, 3, None));
    }
    #[test]
    fn metadata_projection_is_bounded_plain_and_scope_checked() {
        let row = json!({"path":"/fixture/a.jsonl","id":"a","timestamp":"2026-01-01", "messageCount":2,
            "projectCwd":"/fixture", "name":"[link](https://example.invalid)\u{001b}"});
        let projection = session_projection(&json!([row.clone()]), "/fixture").unwrap();
        assert_eq!(projection.total, 1); assert!(projection.rows[0].text.contains("[link]"));
        assert!(!projection.rows[0].text.contains('\u{001b}'));
        assert!(session_projection(&json!([row.clone()]), "/other").is_none());
        assert!(session_projection(&json!([row.clone(), row]), "/fixture").is_none());
        let rows: Vec<Value> = (0..ROW_WINDOW + 1).map(|index| json!({"path":format!("/fixture/{index}.jsonl"),
            "id":index.to_string(),"timestamp":"unknown","messageCount":0,"projectCwd":"/fixture"})).collect();
        let window = session_projection(&json!(rows), "/fixture").unwrap();
        assert_eq!(window.rows.len(), ROW_WINDOW); assert_eq!(window.total, ROW_WINDOW + 1);
        assert!(display_field(&"字".repeat(FIELD_WINDOW + 1)).ends_with("[字段截断]"));
        assert!(status_projection(&json!({"readOnly":false,"agentEnabled":true,"status":{"phase":"running"}})).is_none());
    }
}
