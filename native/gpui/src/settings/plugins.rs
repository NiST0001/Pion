//! Retained P5 plugin store. The sidecar owns every effect and the actual drain.
use pion_native_dev::scroll::SmoothViewport;
use std::{cell::Cell, rc::Rc};

use gpui::{ClickEvent, Context, ElementId, Entity, EntityInputHandler, EventEmitter, Focusable, Pixels, ScrollHandle, Window, div, prelude::*, px};
use gpui_base::{Button, input::InputState};
use pion_native_dev::{agent_wire::Response, business_wire::{BusinessPanelState, BusinessRequest, BusinessScope}, p4_models::panel_style, theme::NativePalette};
use serde::Deserialize;
use serde_json::{Value, json};

#[cfg(test)]
#[path = "plugins_tests.rs"]
mod tests;
#[cfg(test)]
#[path = "plugins_auto_read_tests.rs"]
mod auto_read_tests;

#[cfg(test)]
mod pending_read_tests {
    use super::*;
    #[test]
    fn reopen_waits_for_original_installed_slot_then_reads_once() {
        let mut state = PluginState::new(Rc::new(Cell::new(0)));
        let active = BusinessScope { target: None, selection: 1, active: true, epoch: 7 };
        state.set_scope(active.clone());
        let original = state.outgoing.iter().find(|r| r.params["operation"] == "installed").unwrap().ticket;
        state.outgoing.clear();
        state.set_scope(BusinessScope { active: false, ..active.clone() });
        state.set_scope(active);
        assert!(state.installed_queued);
        assert!(!state.outgoing.iter().any(|r| r.params["operation"] == "installed"));
        state.rejected(original);
        let next = state.outgoing.iter().find(|r| r.params["operation"] == "installed").unwrap().ticket;
        assert_ne!(next, original);
        assert!(!state.installed_queued);
        state.outgoing.clear();
        state.rejected(next);
        assert!(!state.outgoing.iter().any(|r| r.params["operation"] == "installed"));
    }
}

const PAGE: usize = 8;
const FILTERS: [&str; 8] = ["all", "extension", "skill", "theme", "prompt", "package", "installed", "not-installed"];
const LABELS: [&str; 8] = ["全部", "扩展", "技能", "主题", "提示词", "包", "已安装", "未安装"];

fn global_scope(scope: BusinessScope) -> BusinessScope {
    BusinessScope { target: None, selection: 1, ..scope }
}
fn text(s: &str) -> bool {
    !s.contains('\0')
}
fn id(s: &str) -> bool {
    !s.is_empty() && !s.contains('\0')
}
fn source(s: &str) -> bool { !s.is_empty() && text(s) }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Action { Install, Uninstall }
impl Action {
    fn wire(self) -> &'static str { match self { Self::Install => "install", Self::Uninstall => "uninstall" } }
    fn label(self) -> &'static str { match self { Self::Install => "安装", Self::Uninstall => "移除" } }
}
#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Collection { Catalog, Installed }
#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum ReadState { Unloaded, Unknown, Ready, Error }
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CollectionState { state: ReadState, id: Option<String>, #[serde(default)] stale: bool }
#[derive(Clone, Deserialize)]
struct UserScope { kind: String, id: String, label: String }
impl UserScope {
    fn valid(&self) -> bool { self.kind == "agent-user" && id(&self.id) && !self.label.is_empty() && text(&self.label) }
}
#[derive(Deserialize)]
struct Available { catalog: bool, installed: bool, mutation: bool, open: bool }
#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum MutationState { Idle, Pending, Unknown }
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Snapshot {
    scope: Option<UserScope>, catalog_state: CollectionState, installed_state: CollectionState,
    mutation_state: MutationState, mutation_operation_id: Option<String>, available: Available,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Item {
    name: String, description: String, r#type: String, source: String, installed: Option<bool>,
    downloads: Option<u64>, package_url: String, npm_url: Option<String>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Page {
    collection: Collection, snapshot_id: String, offset: usize, total: usize, items: Vec<Item>,
    #[serde(skip)]
    previous_offsets: Vec<usize>,
}
impl Page {
    fn retain_offsets(&mut self, previous: Option<&Page>) {
        if self.offset == 0 { return; }
        if let Some(previous) = previous {
            self.previous_offsets.clone_from(&previous.previous_offsets);
            self.previous_offsets.retain(|offset| *offset < self.offset);
            if previous.offset < self.offset { self.previous_offsets.push(previous.offset); }
        }
    }
    fn matches(&self, collection: Collection, offset: usize, snapshot: Option<&str>) -> bool {
        self.collection == collection && self.offset == offset && id(&self.snapshot_id)
            && snapshot.is_none_or(|id| id == self.snapshot_id)
            && self.items.len() <= self.total.saturating_sub(offset)
            && (offset >= self.total || !self.items.is_empty())
            && self.items.iter().all(|row| source(&row.source) && text(&row.name)
                && text(&row.description) && text(&row.r#type))
    }
}
struct MutationIntent { action: Action, source: String }

// The public catalogue includes community packages. Attribute the installation
// source, never the card's arbitrary display name or its catalogue membership.
fn origin(source: &str) -> (&'static str, u32) {
    let npm = source.strip_prefix("npm:");
    let repo = source.strip_prefix("git:").unwrap_or(source);
    let repo = repo.strip_prefix("https://").unwrap_or(repo).strip_prefix("github.com/");
    let owner = |path: &str| path.split_once('/').map(|(owner, _)| owner.to_ascii_lowercase());
    let npm_scope = npm.and_then(owner);
    let git_owner = repo.and_then(owner);
    let package = npm.or(repo).unwrap_or(source).split_once('/').map_or(npm.unwrap_or(source), |(_, name)| name);
    match (npm_scope.as_deref(), git_owner.as_deref()) {
        (Some("@earendil-works" | "@mariozechner"), _) | (_, Some("earendil-works" | "badlogic")) => ("◆ Pi 官方", 0x88d9ff),
        (_, Some("nist0001")) => ("◆ Oneiron 官方", 0xff681f),
        _ if package.starts_with("oneiron-") || package.starts_with("pion-") => ("◇ 第三方 Oneiron", 0xffbc87),
        _ => ("◇ 第三方 Pi", 0xc1cad6),
    }
}

#[test]
fn package_origin_uses_install_identity() {
    for (source, label) in [("npm:@earendil-works/pi-demo", "◆ Pi 官方"), ("npm:@community/pi-demo", "◇ 第三方 Pi"),
        ("git:github.com/NiST0001/demo", "◆ Oneiron 官方"), ("npm:oneiron-demo", "◇ 第三方 Oneiron"),
        ("https://github.com/nist0001/demo", "◆ Oneiron 官方"), ("npm:@community/pion-theme", "◇ 第三方 Oneiron"),
        ("npm:badlogic/demo", "◇ 第三方 Pi")] {
        assert_eq!(origin(source).0, label);
    }
}
#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Outcome { Succeeded, Failed, Unknown, Partial }
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Operation { operation_id: String, state: Outcome, source: String, action: Action, warning: Option<String> }
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum Payload { Snapshot(Snapshot), Page(Page), Mutation(Operation), Opened { source: String } }

#[derive(Clone, Copy)]
enum Lane { Catalog, Installed, Status, Mutation, Open }
impl Lane { const ALL: [Self; 5] = [Self::Catalog, Self::Installed, Self::Status, Self::Mutation, Self::Open]; }
struct Flight { request: BusinessRequest, mutation: Option<MutationIntent>, view_revision: u64 }
struct Port { wire: BusinessPanelState, flight: Option<Flight> }
#[derive(Clone, Copy, PartialEq, Eq)]
enum View { Catalog, Installed, Manual }

// Retained state and outgoing intents are independent of the GPUI event loop.
struct PluginState {
    outgoing: Vec<BusinessRequest>,
    ports: [Port; 5], scope: BusinessScope, verified_scope: Option<UserScope>,
    snapshot: Option<Snapshot>, snapshot_current: bool, snapshot_queued: bool, catalog: Option<Page>, installed: Option<Page>,
    installed_verified: bool, catalog_status: Option<&'static str>, installed_error: bool,
    local_catalog_queued: bool, installed_queued: bool,
    operation: Option<Operation>,
    // A lost receipt does not prove failure. Recover its exact host ID via a local snapshot.
    unresolved: Option<(MutationIntent, Option<String>)>,
    status_error: Option<&'static str>, view: View,
    applied_query: String, filter: usize, revision: u64, view_revision: u64,
}
impl PluginState {
    fn new(tickets: Rc<Cell<u64>>) -> Self {
        Self {
            outgoing: Vec::new(),
            ports: std::array::from_fn(|_| Port { wire: BusinessPanelState::new("plugins", tickets.clone()), flight: None }),
            scope: global_scope(BusinessScope { target: None, epoch: 0, selection: 0, active: false }), verified_scope: None,
            snapshot: None, snapshot_current: false, snapshot_queued: false, catalog: None, installed: None, installed_verified: false, catalog_status: None, installed_error: false,
            operation: None, unresolved: None, status_error: None, local_catalog_queued: false, installed_queued: false,
            view: View::Catalog,
            applied_query: String::new(), filter: 0, revision: 0, view_revision: 0,
        }
    }
    fn update(&mut self) { self.revision = self.revision.saturating_add(1); }
    fn port(&self, lane: Lane) -> &Port { &self.ports[lane as usize] }
    fn busy(&self, lane: Lane) -> bool { self.port(lane).wire.busy() }
    fn set_scope(&mut self, scope: BusinessScope) {
        let next = global_scope(scope);
        if next == self.scope { return; }
        if next.epoch != self.scope.epoch {
            self.snapshot = None;
            self.verified_scope = None;
            self.catalog = None;
            self.installed = None;
            self.operation = None;
            self.unresolved = None;
            self.catalog_status = None;
            self.installed_error = false;
            self.status_error = None;
        }
        self.scope = next;
        self.installed_verified = false;
        self.snapshot_current = false;
        self.snapshot_queued = false;
        for port in &mut self.ports { port.wire.set_scope(self.scope.clone()); }
        // Page admission reads local configuration and retained catalog only.
        self.local_catalog_queued = false;
        self.installed_queued = false;
        if self.scope.active { self.refresh(); }
        self.update();
    }
    fn refresh(&mut self) {
        if !self.scope.active { return; }
        self.read_snapshot();
        self.installed_queued = true;
        self.local_catalog_queued = true;
        self.flush_local_catalog();
    }
    fn switch_view(&mut self, view: View) {
        if self.view == view { return; }
        self.view = view;
        self.view_revision = self.view_revision.saturating_add(1);
        self.refresh();
        self.update();
    }
    fn flush_local_catalog(&mut self) {
        if self.installed_queued && self.scope.active && !self.busy(Lane::Installed) && !self.busy(Lane::Mutation) {
            self.installed_queued = false;
            self.installed_request(0);
        }
        if self.local_catalog_queued && self.scope.active && !self.busy(Lane::Catalog) && !self.busy(Lane::Installed) {
            self.local_catalog_queued = false;
            self.send(Lane::Catalog, "catalog", json!({"refresh":false,"offset":0,"limit":PAGE,
                "query":self.applied_query,"filter":FILTERS[self.filter],"snapshotId":null}), None);
        }
    }
    fn send(&mut self, lane: Lane, op: &str, args: Value, mutation: Option<MutationIntent>) {
        let port = &mut self.ports[lane as usize];
        let Some(request) = port.wire.request(op, args) else { return; };
        port.flight = Some(Flight { request: request.clone(), mutation, view_revision: self.view_revision });
        self.outgoing.push(request);
        self.update();
    }
    fn read_snapshot(&mut self) {
        if !self.scope.active { return; }
        self.snapshot_current = false;
        self.snapshot_queued = self.busy(Lane::Status);
        if !self.snapshot_queued { self.send(Lane::Status, "snapshot", json!({}), None); }
    }
    fn flush_snapshot(&mut self) {
        if self.snapshot_queued && !self.busy(Lane::Status) { self.read_snapshot(); }
        self.flush_local_catalog();
    }
    fn can_dispatch(&self, request: &BusinessRequest) -> bool {
        self.ports.iter().any(|p| p.wire.can_dispatch(request)
            && (request.params["operation"] != "prepare"
                || p.flight.as_ref().is_some_and(|f| f.view_revision == self.view_revision)))
    }
    fn rejected(&mut self, ticket: u64) {
        for port in &mut self.ports {
            if port.flight.as_ref().is_some_and(|f| f.request.ticket == ticket) {
                let current = port.flight.as_ref().is_some_and(|f| port.wire.can_dispatch(&f.request));
                port.flight = None;
                port.wire.rejected(ticket);
                if current { self.status_error = Some("请求未派发，请检查工作台连接。"); }
                self.flush_snapshot();
                self.update();
                return;
            }
        }
    }
    fn closed(&mut self, epoch: u64) {
        for port in &mut self.ports {
            port.wire.owner_closed(epoch);
            if !port.wire.busy() { port.flight = None; }
        }
        if self.scope.epoch == epoch {
            self.set_scope(BusinessScope { active: false, ..self.scope.clone() });
        } else { self.update(); }
    }
    fn accept_snapshot(&mut self, reply: Snapshot) -> bool {
        if reply.scope.as_ref().is_some_and(|s| !s.valid() || self.verified_scope.as_ref().is_some_and(|old| old.id != s.id))
            || [&reply.catalog_state.id, &reply.installed_state.id, &reply.mutation_operation_id].into_iter().flatten().any(|s| !id(s)) {
            return false;
        }
        if let Some(scope) = &reply.scope { self.verified_scope = Some(scope.clone()); }
        self.installed_verified = reply.installed_state.state == ReadState::Ready
            && self.installed.as_ref().is_some_and(|page| reply.installed_state.id.as_deref() == Some(&page.snapshot_id));
        self.snapshot_current = !self.snapshot_queued;
        self.snapshot = Some(reply);
        true
    }
    fn operation_matches(record: &Operation, action: Action, source: &str, known_id: Option<&str>) -> bool {
        id(&record.operation_id) && action == record.action && source == record.source
            && known_id.is_none_or(|id| id == record.operation_id)
    }
    fn receive(&mut self, response: &Response) {
        let Some((lane, reply, flight)) = Lane::ALL.into_iter().find_map(|lane| {
            let port = &mut self.ports[lane as usize];
            let reply = port.wire.receive(response)?;
            Some((lane, reply, port.flight.take()?))
        }) else { return; };
        let args = &flight.request.params["args"];
        let payload = (!reply.error).then(|| serde_json::from_value::<Payload>(reply.payload).ok()).flatten();
        if let Some(intent) = flight.mutation {
            // Retain the admitted mutation receipt even after page retirement.
            if self.scope.epoch == response.connection_epoch {
                self.installed_verified = false;
                self.catalog_status = None;
                let previous = self.snapshot.as_ref().and_then(|s| s.mutation_operation_id.clone());
                match payload {
                    Some(Payload::Mutation(record)) if Self::operation_matches(&record, intent.action, &intent.source, None)
                        && previous.as_deref() != Some(&record.operation_id) => self.operation = Some(record),
                    _ => self.unresolved = Some((intent, previous)),
                }
                if self.scope.active {
                    if self.operation.as_ref().is_some_and(|r| matches!(r.state, Outcome::Succeeded)) { self.refresh(); }
                    else { self.read_snapshot(); }
                }
            }
            self.update();
            return;
        }
        if !reply.current || reply.operation == "prepare" && flight.view_revision != self.view_revision {
            if self.scope.epoch == response.connection_epoch && matches!(lane, Lane::Catalog | Lane::Installed) {
                self.read_snapshot();
            }
            self.flush_snapshot();
            self.update();
            return;
        }
        let offset = args["offset"].as_u64().unwrap_or(0) as usize;
        let good = match (reply.operation.as_str(), payload) {
            ("snapshot" | "catalog", Some(Payload::Snapshot(snapshot))) => self.accept_snapshot(snapshot),
            ("installed", Some(Payload::Snapshot(snapshot))) if snapshot.installed_state.state == ReadState::Error => {
                self.installed_error = true;
                self.accept_snapshot(snapshot)
            }
            ("catalog", Some(Payload::Page(mut page))) if page.matches(Collection::Catalog, offset, args["snapshotId"].as_str()) => {
                let previous = self.catalog.as_ref().filter(|old| old.snapshot_id == page.snapshot_id);
                page.retain_offsets(previous);
                self.catalog = Some(page);
                self.applied_query = args["query"].as_str().unwrap_or_default().to_owned();
                self.filter = FILTERS.iter().position(|f| args["filter"] == *f).unwrap_or(0);
                self.catalog_status = None;
                // A refresh can return its old page on failure; a cache-only summary reports this.
                if args["refresh"] == true { self.read_snapshot(); }
                true
            }
            ("installed", Some(Payload::Page(mut page))) if page.matches(Collection::Installed, offset,
                args["snapshotId"].as_str())
                && page.items.iter().all(|row| row.installed == Some(true)) => {
                page.retain_offsets(self.installed.as_ref());
                self.installed = Some(page);
                self.installed_verified = true;
                self.installed_error = false;
                if args["snapshotId"].is_null() {
                    self.read_snapshot(); // Captures changed catalog identity; does not refetch it.
                    self.local_catalog_queued = true;
                }
                true
            }
            ("operation", Some(Payload::Mutation(record))) if self.operation_id() == args["operationId"].as_str()
                && self.unresolved.as_ref().map(|(c, _)| (c.action, c.source.as_str()))
                    .or_else(|| self.operation.as_ref().map(|o| (o.action, o.source.as_str())))
                    .is_none_or(|(action, source)| Self::operation_matches(&record, action, source, args["operationId"].as_str()))
                && id(&record.operation_id) && args["operationId"] == record.operation_id && source(&record.source) => {
                self.unresolved = None;
                self.operation = Some(record);
                true
            }
            ("open", Some(Payload::Opened { source })) => args["source"] == source,
            _ => false,
        };
        if !good {
            match lane {
                Lane::Catalog => self.catalog_status = Some("目录读取失败或快照已更换；保留旧目录。"),
                Lane::Installed => { self.installed_verified = false; self.installed_error = true; },
                Lane::Status => self.status_error = Some("状态读取失败；保留已有记录。"),
                Lane::Mutation => self.status_error = Some("插件变更失败；保留已有记录。"),
                Lane::Open => self.status_error = Some("外链打开失败。"),
            }
        }
        self.flush_snapshot();
        self.update();
    }
    fn operation_id(&self) -> Option<&str> {
        let host = self.snapshot.as_ref().and_then(|s| s.mutation_operation_id.as_deref());
        if let Some((_, previous)) = &self.unresolved {
            return host.filter(|id| Some(*id) != previous.as_deref());
        }
        self.operation.as_ref().map(|record| record.operation_id.as_str()).or(host)
    }
    fn mutation_allowed(&self) -> bool {
        !self.busy(Lane::Mutation) && !self.busy(Lane::Installed) && !self.busy(Lane::Status)
            && self.unresolved.is_none() && self.snapshot_current
            && self.operation.as_ref().is_none_or(|r| matches!(r.state, Outcome::Succeeded | Outcome::Failed))
            && self.snapshot.as_ref().is_some_and(|s| s.available.mutation && s.mutation_state == MutationState::Idle)
    }
    fn catalog_id(&self) -> Option<&str> {
        self.snapshot.as_ref().filter(|_| self.snapshot_current)?.catalog_state.id.as_deref()
    }
    fn catalog_request(&mut self, refresh: bool, offset: usize, filter: usize, query: String) {
        let snapshot = if refresh { None } else { self.catalog_id().map(str::to_owned) };
        if !text(&query) { self.status_error = Some("搜索内容包含控制字符。"); self.update(); return; }
        self.send(Lane::Catalog, "catalog", json!({"refresh":refresh,"offset":offset,"limit":PAGE,"query":query,"filter":FILTERS[filter],"snapshotId":snapshot}), None);
    }
    fn installed_request(&mut self, offset: usize) {
        let snapshot = (offset > 0).then(|| self.installed.as_ref().map(|p| p.snapshot_id.clone())).flatten();
        self.installed_page_request(offset, snapshot);
    }
    fn installed_page_request(&mut self, offset: usize, snapshot: Option<String>) {
        self.send(Lane::Installed, "installed", json!({"offset":offset,"limit":PAGE,"snapshotId":snapshot}), None);
    }
    fn prepare(&mut self, action: Action, exact: String) {
        if !self.mutation_allowed() { return; }
        if !source(&exact) { self.status_error = Some("请输入有效的完整来源。"); self.update(); return; }
        self.send(Lane::Mutation, "prepare", json!({"action":action.wire(),"source":exact}), Some(MutationIntent { action, source: exact }));
    }
    fn query_operation(&mut self, id: &str) {
        self.send(Lane::Status, "operation", json!({"operationId":id}), None);
    }
}

pub struct PluginsPanel {
    state: PluginState,
    query: Entity<InputState>, manual: Entity<InputState>, palette: NativePalette, scroll: [ScrollHandle; 3],
    topbar_inset: Pixels,
    input_enabled: bool,
}
impl EventEmitter<BusinessRequest> for PluginsPanel {}
impl PluginsPanel {
    pub fn new(tickets: Rc<Cell<u64>>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            state: PluginState::new(tickets),
            query: cx.new(|cx| InputState::new(window, cx).placeholder("搜索名称、描述或来源")),
            manual: cx.new(|cx| InputState::new(window, cx).placeholder("精确 npm / Git / 本地包来源")),
            palette: NativePalette::default(),
            scroll: std::array::from_fn(|_| ScrollHandle::default()), topbar_inset: px(0.), input_enabled: true,
        }
    }
    pub fn set_palette(&mut self, palette: NativePalette, cx: &mut Context<Self>) { self.palette = palette; cx.notify(); }
    pub(crate) fn set_topbar_inset(&mut self, inset: Pixels, cx: &mut Context<Self>) {
        if self.topbar_inset == inset { return; }
        self.topbar_inset = inset;
        cx.notify();
    }
    fn apply_state(&mut self, cx: &mut Context<Self>, action: impl FnOnce(&mut PluginState)) {
        let revision = self.state.revision;
        action(&mut self.state);
        for request in self.state.outgoing.drain(..) { cx.emit(request); }
        if revision != self.state.revision { cx.notify(); }
    }
    pub fn set_scope(&mut self, scope: BusinessScope, cx: &mut Context<Self>) {
        self.apply_state(cx, |state| state.set_scope(scope));
    }
    /// Same-page explicit settings navigation uses this local-only refresh.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.apply_state(cx, PluginState::refresh);
    }
    /// Focus admission is independent of page lifetime and retained requests/drafts.
    pub fn set_input_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.input_enabled == enabled { return; }
        self.input_enabled = enabled;
        self.query.update(cx, |input, cx| input.set_disabled(!enabled, cx));
        self.manual.update(cx, |input, cx| input.set_disabled(!enabled, cx));
        cx.notify();
    }
    pub(crate) fn settings_composing(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.state.scope.active || !self.input_enabled { return false; }
        let input = match self.state.view {
            View::Catalog => &self.query,
            View::Manual => &self.manual,
            View::Installed => return false,
        };
        input.focus_handle(cx).is_focused(window)
            && input.update(cx, |input, cx| input.marked_text_range(window, cx).is_some())
    }
    pub fn can_dispatch(&self, request: &BusinessRequest) -> bool { self.state.can_dispatch(request) }
    pub fn rejected(&mut self, ticket: u64, cx: &mut Context<Self>) { self.apply_state(cx, |state| state.rejected(ticket)); }
    pub fn closed(&mut self, epoch: u64, cx: &mut Context<Self>) { self.apply_state(cx, |state| state.closed(epoch)); }
    pub fn receive(&mut self, response: &Response, cx: &mut Context<Self>) { self.apply_state(cx, |state| state.receive(response)); }
    fn button(&self, window: &mut Window, id: impl Into<ElementId>, label: &'static str, disabled: bool, cx: &mut Context<Self>,
        action: impl Fn(&mut Self, &mut Context<Self>) + 'static) -> panel_style::Projected<Button> {
        let revision = self.state.view_revision;
        let epoch = self.state.scope.epoch;
        let page_id = match self.state.view { View::Catalog => self.state.catalog.as_ref(), View::Installed => self.state.installed.as_ref(), View::Manual => None }
            .map(|page| (page.snapshot_id.clone(), page.offset));
        panel_style::action(id, label, !disabled && self.input_enabled, revision, self.palette, window, cx)
            .on_click(cx.listener(move |panel, _: &ClickEvent, window, cx| {
                let current_page = match panel.state.view { View::Catalog => panel.state.catalog.as_ref(), View::Installed => panel.state.installed.as_ref(), View::Manual => None }
                    .map(|page| (page.snapshot_id.clone(), page.offset));
                if disabled || !panel.input_enabled || !panel.state.scope.active || panel.state.view_revision != revision
                    || panel.state.scope.epoch != epoch || current_page != page_id || !window.is_window_active()
                    || cx.has_active_drag() || gpui_base::active_focus_trap(window, cx).is_some() { return; }
                panel.state.status_error = None;
                action(panel, cx);
                cx.stop_propagation();
            }))
    }
}

impl Render for PluginsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut body = panel_style::settings_page(self.palette)
            .child(panel_style::settings_header("插件", "管理当前 Agent 用户级扩展与资源。官方目录仅在明确获取时联网。", self.palette));
        let state = &self.state;
        let scroll = state.view as usize;
        let scroller = div().id(("plugins-scroll", scroll)).size_full().flex().flex_col().smooth_y(window, cx, Some(&self.scroll[scroll]));
        if !state.scope.active { return scroller; }
        let finish = |body| scroller.child(panel_style::scroll_body(self.topbar_inset, body));
        let controls = panel_style::actions;
        if let Some(error) = state.status_error { body = body.child(error); }
        let mut mode = controls();
        for (view, label) in [(View::Catalog, "目录"), (View::Installed, "已安装"), (View::Manual, "手工来源")] {
            mode = mode.child(self.button(window, ("plugins-mode", view as usize), label, false, cx, move |p, cx| p.apply_state(cx, |s| {
                s.switch_view(view);
            }))
                .selected(state.view == view)
                .when(state.view == view, |b| b.text_color(gpui::rgb(self.palette.selection_ink())).underline()));
        }
        let status_busy = state.busy(Lane::Status);
        body = body.child(mode);
        if let Some(record) = &state.operation {
            let outcome = match record.state { Outcome::Succeeded => "已完成", Outcome::Failed => "失败", Outcome::Unknown => "结果未知", Outcome::Partial => "部分完成" };
            body = body.child(format!("{} · {} · {} · {}", record.action.label(), outcome, record.source, record.operation_id));
            if record.warning.as_deref() == Some("plugins.resources-refresh-failed") {
                body = body.child("包变更已完成，资源更新通知未确认。");
            }
        }
        if let Some((original, _)) = &state.unresolved {
            body = body.child(format!("{} {}：结果未知，保留原记录并暂停新变更。", original.action.label(), original.source));
        } else if state.snapshot.as_ref().is_some_and(|s| s.mutation_state == MutationState::Unknown) {
            body = body.child("变更结果未知；保留原操作记录，暂停新变更。");
        }
        if let Some(id) = state.operation_id().filter(|_| state.unresolved.is_some()
            || state.operation.as_ref().is_some_and(|r| matches!(r.state, Outcome::Unknown | Outcome::Partial))).map(str::to_owned) {
            body = body.child(self.button(window, "plugins-operation", "查询原操作", status_busy, cx, move |p, cx| {
                p.apply_state(cx, |s| s.query_operation(&id));
            }));
        }
        let catalog = state.view == View::Catalog;
        let available = state.snapshot.as_ref().map(|s| &s.available);
        match state.view {
            View::Manual => return finish(body.child(panel_style::settings_card("手工来源", "仅修改当前 Agent 用户级包配置；安装和移除均需核对精确来源。", self.palette, cx)
                .when(available.is_some_and(|a| !a.mutation), |e| e.child("包变更当前不可用。"))
                .child(panel_style::input(&self.manual, self.palette, cx)).child(controls().children([Action::Install, Action::Uninstall].map(|action| {
                    self.button(window, ("plugins-manual", action as usize), action.label(), !state.mutation_allowed(), cx, move |p, cx| {
                        let value = p.manual.read(cx).value().to_string();
                        p.apply_state(cx, |s| s.prepare(action, value));
                    })
                }))))),
            View::Catalog => {
                let busy = state.busy(Lane::Catalog);
                let can_cache = !busy;
                let catalog_state = state.snapshot.as_ref().map(|s| &s.catalog_state);
                if let Some(message) = state.catalog_status { body = body.child(message); }
                if catalog_state.is_some_and(|s| s.state == ReadState::Error) {
                    body = body.child("官方目录读取失败；若有缓存则继续显示。");
                }
                if catalog_state.is_some_and(|s| s.stale) { body = body.child("目录缓存已过期。"); }
                let search = panel_style::settings_card("官方目录", "搜索本机缓存，点击「获取官方目录」才会联网。", self.palette, cx)
                    .child(panel_style::input(&self.query, self.palette, cx)).child(controls()
                    .child(self.button(window, "plugins-search", "搜索", !can_cache, cx, |p, cx| {
                        let query = p.query.read(cx).value().to_string();
                        p.apply_state(cx, |s| s.catalog_request(false, 0, s.filter, query));
                    }))
                    .child(self.button(window, "plugins-refresh", "获取官方目录", busy || !available.is_some_and(|a| a.catalog), cx, |p, cx| {
                        let query = p.query.read(cx).value().to_string();
                        p.apply_state(cx, |s| s.catalog_request(true, 0, s.filter, query));
                    })))
                    .child(controls().children(LABELS.iter().enumerate().map(|(filter, label)| {
                        self.button(window, ("plugins-category", filter), label, !can_cache, cx, move |p, cx| {
                            let query = p.query.read(cx).value().to_string();
                            p.apply_state(cx, |s| s.catalog_request(false, 0, filter, query));
                        }).selected(state.filter == filter)
                            .when(state.filter == filter, |b| b.text_color(gpui::rgb(self.palette.selection_ink())).underline())
                    })));
                body = body.child(search);
            }
            View::Installed => {
                if state.installed_error {
                    body = body.child(panel_style::settings_hint("读取失败；安装状态未知，保留上次记录。", self.palette))
                        .child(self.button(window, "plugins-installed-retry", "重试", state.busy(Lane::Installed) || state.busy(Lane::Mutation)
                            || !available.is_some_and(|a| a.installed), cx, |p, cx| p.apply_state(cx, PluginState::refresh)));
                } else if !state.installed_verified && state.installed.is_some() {
                    body = body.child("上次读取");
                }
            }
        }
        let page = if catalog { &state.catalog } else { &state.installed };
        if let Some(page) = page {
            let exact_catalog = catalog && state.catalog_id() == Some(&page.snapshot_id) && state.catalog_status.is_none();
            let badges = !state.busy(Lane::Installed) && !state.busy(Lane::Mutation) && !state.installed_error && state.unresolved.is_none()
                && if catalog { exact_catalog && state.snapshot.as_ref().is_some_and(|s| s.installed_state.state == ReadState::Ready) }
                else { state.installed_verified };
            if page.items.is_empty() {
                body = body.child(if catalog && exact_catalog { "该页无匹配插件。" } else if !catalog && badges { "该页无已安装记录。" } else { "缓存页无条目。" });
            }
            for (index, item) in page.items.iter().enumerate() {
                let installed = item.installed.filter(|_| badges);
                let (badge, color) = origin(&item.source);
                let mut row = panel_style::settings_card(&item.name, &item.description, self.palette, cx)
                    .child(div().text_size(px(17.)).font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(gpui::rgb(if self.palette == NativePalette::Contrast { 0xffffff } else { color })).child(badge))
                    .child(panel_style::settings_hint(&format!("{} · {}", item.r#type, item.source), self.palette))
                    .when_some(installed, |row, installed| row.child(if installed { "已安装" } else { "未安装" }));
                if let Some(downloads) = item.downloads { row = row.child(format!("下载量：{downloads}")); }
                let mut actions = controls();
                if let Some(installed) = installed {
                    let action = if installed { Action::Uninstall } else { Action::Install };
                    let exact = item.source.clone();
                    actions = actions.child(self.button(window, ("plugins-package-mutation", index), action.label(), !state.mutation_allowed(), cx,
                        move |p, cx| p.apply_state(cx, |s| s.prepare(action, exact.clone()))));
                } else if exact_catalog {
                    let exact = item.source.clone();
                    actions = actions.child(self.button(window, ("plugins-package-install", index), "安装", !state.mutation_allowed(), cx,
                        move |p, cx| p.apply_state(cx, |s| s.prepare(Action::Install, exact.clone()))));
                }
                if catalog {
                    for (kind, label, exists) in [("package", "官方详情", !item.package_url.is_empty()), ("npm", "npm 页面", item.npm_url.is_some())] {
                        if !exists { continue; }
                        let exact = item.source.clone();
                        let snapshot = page.snapshot_id.clone();
                        actions = actions.child(self.button(window, (kind, index), label, !exact_catalog || state.busy(Lane::Open)
                            || !available.is_some_and(|a| a.open), cx, move |p, cx| {
                            p.apply_state(cx, |s| s.send(Lane::Open, "open", json!({"snapshotId":snapshot,"source":exact,"kind":kind}), None));
                        }));
                    }
                }
                body = body.child(row.child(actions));
            }
            let end = page.offset.saturating_add(page.items.len());
            let busy = if catalog { state.busy(Lane::Catalog) || !exact_catalog } else {
                state.busy(Lane::Installed) || state.busy(Lane::Mutation) || !state.installed_verified
            };
            let paging = move |p: &mut Self, offset, cx: &mut Context<Self>| p.apply_state(cx, |s| {
                if catalog { s.catalog_request(false, offset, s.filter, s.applied_query.clone()); }
                else { s.installed_page_request(offset, s.installed.as_ref().map(|p| p.snapshot_id.clone())); }
            });
            let prev = page.previous_offsets.last().copied().unwrap_or(0);
            body = body.child(controls()
                .child(self.button(window, "plugins-prev", "上一页", busy || page.offset == 0, cx, move |p, cx| paging(p, prev, cx)))
                .child(self.button(window, "plugins-next", "下一页", busy || end >= page.total, cx, move |p, cx| paging(p, end, cx)))
                .child(format!("当前页 {} 项 · 总计 {} 项", page.items.len(), page.total)));
        }
        if catalog && state.catalog.is_none() && !state.busy(Lane::Catalog) && !state.busy(Lane::Installed) {
            body = body.child(panel_style::settings_hint("本地暂无目录缓存。可点「获取官方目录」浏览官方资源，或使用手工来源。", self.palette));
        }
        finish(body)
    }
}
