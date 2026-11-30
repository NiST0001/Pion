//! Retained P4 model settings. Auth belongs to an independently mounted global
//! owner/panel; this session-scoped panel never renders or retains auth secrets.
use std::{cell::Cell, rc::Rc};
use gpui::{div, prelude::*, px, rgb, Context, Entity, EventEmitter, FocusHandle, Role, ScrollHandle, Subscription, Window};
use gpui_base::{actions::{Cancel, SelectDown, SelectUp}, input::{Input, InputAccessibility, InputEvent, InputState}, Popup, Select};
use serde::Deserialize;
use serde_json::{json, Value};
use crate::{agent_wire::Response, business_wire::{BusinessPanelState, BusinessRequest, BusinessScope}, theme::NativePalette};

#[path = "p4_panel_controls.rs"]
mod controls;

const LEVELS: [&str; 7] = ["off", "minimal", "low", "medium", "high", "xhigh", "max"];

#[derive(Clone, Deserialize)]
struct Model { provider: String, id: String, transport: String, name: Option<String> }
impl Model {
    fn label(&self) -> String { format!("{} · {}/{} · {}", self.name.as_deref().unwrap_or(&self.id), self.provider, self.id, self.transport) }
}
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CatalogModel { provider: String, id: String, api: String, name: String, context_window: f64, max_tokens: f64, cost: CatalogCost }
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CatalogCost { input: f64, output: f64, cache_read: f64, cache_write: f64 }
#[derive(Clone, Deserialize)]
struct Catalog { source: String, models: Vec<CatalogModel> }
#[derive(Clone, Deserialize)]
struct Provider { id: String, name: String, visible: bool, configured: Value }
impl Provider {
    fn configuration_label(&self) -> &'static str {
        match self.configured.as_bool() { Some(true) => "已有配置", Some(false) => "未配置", None => "配置状态未知" }
    }
}
#[derive(Clone, Deserialize)]
struct Submodel { provider: String, id: String }
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Subagents {
    default_model: Option<Submodel>, default_thinking_level: Option<String>,
    max_parallel: u32, timeout_minutes: u32, max_turns: u32, max_result_chars: u32,
}
const LIMIT_FIELDS: [(&str, &str, u32, u32); 4] = [
    ("maxParallel", "并发", 1, 100), ("timeoutMinutes", "超时（分钟）", 1, 300),
    ("maxTurns", "轮次", 1, 1000), ("maxResultChars", "结果字符数", 1000, 32000),
];
fn limits_args(values: [u32; 4]) -> Value {
    Value::Object(LIMIT_FIELDS.iter().zip(values).map(|((key, _, _, _), value)| (key.to_string(), json!(value))).collect())
}
fn parse_limit(text: &str, min: u32, max: u32) -> Option<u32> {
    if text.is_empty() || !text.bytes().all(|c| c.is_ascii_digit()) { return None; }
    text.parse::<u32>().ok().filter(|n| (min..=max).contains(n))
}
impl Subagents {
    fn limits(&self) -> [u32; 4] { [self.max_parallel, self.timeout_minutes, self.max_turns, self.max_result_chars] }
    fn valid(&self) -> bool {
        self.limits().into_iter().zip(LIMIT_FIELDS).all(|(value, (_, _, min, max))| (min..=max).contains(&value))
            && self.default_thinking_level.as_deref().is_none_or(|level| LEVELS.contains(&level))
            && self.default_model.as_ref().is_none_or(|m| identity(&m.provider, 128) && identity(&m.id, 256))
    }
}
struct LimitEditor { input: Entity<InputState>, confirmed: u32, _subscription: Subscription }
fn confirms_limits(args: &Value, settings: &Subagents) -> bool {
    settings.valid() && *args == limits_args(settings.limits())
}
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Snapshot {
    pagination: Pagination,
    availability: String, backend_id: Option<String>, models: Vec<Model>, providers: Vec<Provider>,
    #[serde(default)]
    catalog: Option<Catalog>,
    catalog_availability: String,
    providers_availability: String, subagent_models_availability: String,
    thinking_levels: Vec<String>, selected: Option<Model>, thinking: Option<String>, subagents: Option<Subagents>, subagent_models: Vec<Submodel>,
}
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Pagination { snapshot_id: String, provider: Option<String>, provider_offset: usize, provider_total: usize, model_offset: usize, model_total: usize, catalog_model_total: usize, runtime_model_total: usize, subagent_model_total: usize, page_size: usize }
fn command_cursor(snapshot: &Snapshot) -> Value {
    let page = &snapshot.pagination;
    json!({"snapshotId":page.snapshot_id,"provider":page.provider,"providerOffset":page.provider_offset,"modelOffset":page.model_offset})
}
fn command_hint(kind: &str, argument: &str) -> Option<(Picker, String)> {
    let picker = match kind { "models" => Picker::Model, "thinking" => Picker::Thinking, _ => return None };
    (argument.encode_utf16().count() <= 385 && !argument.chars().any(|c| c.is_control() || c.is_whitespace()))
        .then(|| (picker, argument.to_owned()))
}
#[derive(Clone, Copy, PartialEq)]
enum Picker { Model, Thinking, Submodel, Subthinking, Catalog, Provider }
#[derive(Clone)]
struct Choice { label: String, value: Value }

fn hint_index(snapshot: &Snapshot, picker: Picker, argument: &str) -> Option<usize> {
    if argument.is_empty() { return None; }
    match picker {
        Picker::Thinking => snapshot.thinking_levels.iter().position(|level| level == argument),
        Picker::Model => {
            let (provider, id) = argument.split_once('/')?;
            let mut exact = snapshot.models.iter().enumerate().filter(|(_, m)| m.id == id && m.provider == provider);
            let (index, _) = exact.next()?;
            exact.next().is_none().then_some(index)
        }
        _ => None,
    }
}

fn identity(value: &str, max: usize) -> bool {
    !value.is_empty() && value.encode_utf16().take(max + 1).count() <= max
        && !value.chars().any(|c| c.is_control() || c.is_whitespace() || c == '\u{feff}')
}
fn valid_snapshot(s: &Snapshot) -> bool {
    let p = &s.pagination;
    let row_count = |total: usize, offset: usize| total.saturating_sub(offset).min(p.page_size);
    let valid_model = |m: &Model| identity(&m.provider, 128) && identity(&m.id, 256) && identity(&m.transport, 64);
    let valid_submodel = |m: &Submodel| identity(&m.provider, 128) && identity(&m.id, 256);
    (1..=32).contains(&p.page_size) && identity(&p.snapshot_id, 256)
        && p.provider.as_deref().is_none_or(|id| identity(id, 128))
        && (p.provider_offset == 0 || p.provider_offset < p.provider_total)
        && (p.model_offset == 0 || p.model_offset < p.model_total)
        && [p.provider_offset, p.provider_total, p.model_offset, p.model_total,
            p.catalog_model_total, p.runtime_model_total, p.subagent_model_total, p.page_size]
            .into_iter().all(|value| value as u128 <= 9_007_199_254_740_991)
        && p.model_total == p.runtime_model_total.max(p.catalog_model_total).max(p.subagent_model_total)
        && s.providers.len() == row_count(p.provider_total, p.provider_offset)
        && s.providers.iter().all(|p| identity(&p.id, 128) && (p.configured.is_boolean() || p.configured == "unknown"))
        && s.models.len() == row_count(p.runtime_model_total, p.model_offset)
        && s.models.iter().all(valid_model) && s.selected.as_ref().is_none_or(valid_model)
        && s.subagent_models.len() == row_count(p.subagent_model_total, p.model_offset)
        && s.subagent_models.iter().all(valid_submodel)
        && s.subagents.as_ref().is_none_or(Subagents::valid)
        && s.thinking_levels.len() <= 32 && s.thinking_levels.iter().all(|l| identity(l, 64))
        && s.thinking.as_deref().is_none_or(|l| identity(l, 64))
        && match (&*s.catalog_availability, &s.catalog) {
            ("available", Some(c)) => c.source == "fixed-sdk-builtin-and-models-json" && c.models.len() == row_count(p.catalog_model_total, p.model_offset),
            ("unavailable", None) => p.catalog_model_total == 0,
            _ => false,
        }
        && matches!(s.providers_availability.as_str(), "available" | "unavailable")
        && matches!(s.subagent_models_availability.as_str(), "available" | "unavailable")
        && match (s.availability.as_str(), s.backend_id.as_deref()) {
            ("available", Some(backend)) => identity(backend, 256),
            ("unavailable", None) => p.runtime_model_total == 0 && s.thinking_levels.is_empty() && s.selected.is_none() && s.thinking.is_none(),
            _ => false,
        }
}
fn continues_models(old: &Snapshot, next: &Snapshot) -> bool {
    let (a, b) = (&old.pagination, &next.pagination);
    a.snapshot_id == b.snapshot_id && a.provider == b.provider
        && a.provider_offset == b.provider_offset
        && a.model_offset.checked_add(a.page_size) == Some(b.model_offset)
        && a.runtime_model_total == b.runtime_model_total
        && a.catalog_model_total == b.catalog_model_total
        && a.subagent_model_total == b.subagent_model_total
        && old.backend_id == next.backend_id
}
fn confirms(request: &BusinessRequest, snapshot: &Snapshot) -> bool {
    let args = &request.params["args"];
    let same_backend = |s: &Snapshot| s.backend_id.as_deref().is_some_and(|b| args["backendId"] == b);
    match request.params["operation"].as_str() {
        Some("snapshot") => snapshot.pagination.provider.is_none() && snapshot.pagination.provider_offset == 0 && snapshot.pagination.model_offset == 0,
        Some("pageSnapshot") => {
            let mut returned = command_cursor(snapshot);
            if args["runtimeActual"] == true {
                // Host may rebuild this cursor; its new snapshot ID may differ.
                returned["runtimeActual"] = json!(true);
                returned["snapshotId"] = args["snapshotId"].clone();
            }
            returned == *args
        }
        Some("setModel") => same_backend(snapshot) && snapshot.selected.as_ref().is_some_and(|m| {
            args["provider"] == m.provider && args["id"] == m.id && args["transport"] == m.transport
        }),
        Some("setThinking") => same_backend(snapshot) && snapshot.thinking.as_deref().is_some_and(|l| args["level"] == l),
        Some("setSubagentDefaults") => snapshot.subagents.as_ref().is_some_and(|settings| {
            args["model"] == settings.default_model.as_ref().map_or(Value::Null, |m| json!({"provider":m.provider,"id":m.id}))
                && args["thinking"] == json!(settings.default_thinking_level)
        }),
        Some("setProviderVisible") => snapshot.pagination.provider.is_none() && snapshot.pagination.model_offset == 0
            && args["snapshotId"] != snapshot.pagination.snapshot_id
            && args["providerOffset"] == snapshot.pagination.provider_offset
            && snapshot.providers.iter().any(|p| args["provider"] == p.id && args["visible"] == p.visible),
        _ => false,
    }
}

pub struct ModelsPanel {
    provider_settings: bool,
    header: Option<Box<dyn Fn() -> gpui::AnyElement>>,
    state: BusinessPanelState, palette: NativePalette, snapshot: Option<Snapshot>,
    message: String, menu: Option<Picker>, highlighted: usize, focus: FocusHandle, menu_scroll: ScrollHandle,
    catalog_choice: Option<(String, String, String)>,
    command_ticket: Option<u64>, command_metadata: Option<Snapshot>,
    hint: Option<(Picker, String)>, staged: Option<(&'static str, Value, String)>,
    pending: Option<BusinessRequest>, stamp: Rc<()>, fresh: bool,
    limits: Option<[LimitEditor; 4]>,
}
impl EventEmitter<BusinessRequest> for ModelsPanel {}
impl ModelsPanel {
    pub fn can_dispatch(&self, request: &BusinessRequest) -> bool { self.state.can_dispatch(request) }
    pub fn new(tickets: Rc<Cell<u64>>, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self { provider_settings: false, header: None, state: BusinessPanelState::new("models", tickets), palette: NativePalette::default(), snapshot: None,
            message: "显式刷新读取固定 SDK 与模型配置目录".into(), menu: None, highlighted: 0, focus: cx.focus_handle(), menu_scroll: ScrollHandle::default(), catalog_choice: None, command_ticket: None, command_metadata: None,
            hint: None, staged: None, pending: None, stamp: Rc::new(()), fresh: false, limits: None }
    }
    pub fn set_scope(&mut self, scope: BusinessScope, cx: &mut Context<Self>) {
        if self.state.scope() != &scope {
            // Clear display on every owner/selection incarnation, preserving true pending.
            self.command_ticket = None; self.command_metadata = None; self.hint = None; self.staged = None;
            self.stamp = Rc::new(()); self.fresh = false; self.limits = None;
            self.snapshot = None; self.menu = None; self.catalog_choice = None; self.message = "点击刷新读取当前所属设置".into();
            self.state.set_scope(scope); cx.notify();
        }
    }
    pub fn set_provider_settings(&mut self, providers: bool, cx: &mut Context<Self>) {
        if providers == self.provider_settings { return; }
        self.provider_settings = providers;
        // Even with a null target on both pages, changing pages retires the old display.
        let scope = BusinessScope { active: false, ..self.state.scope().clone() };
        self.set_scope(scope, cx);
        cx.notify();
    }
    pub fn with_header(mut self, header: impl Fn() -> gpui::AnyElement + 'static) -> Self {
        self.header = Some(Box::new(header));
        self
    }
    pub fn set_palette(&mut self, palette: NativePalette, cx: &mut Context<Self>) { self.palette = palette; cx.notify(); }
    pub fn receive(&mut self, response: &Response, cx: &mut Context<Self>) {
        if let Some(reply) = self.state.receive(response) {
            let pending = self.pending.take();
            let command = self.command_ticket == Some(response.ticket);
            if command { self.command_ticket = None; self.command_metadata = None; }
            if reply.current {
                self.fresh = false;
                if reply.error { self.message = "结果未确认；保留上次结果，请显式刷新".into(); }
                else if reply.operation == "setSubagentSettings" {
                    let confirmed = serde_json::from_value::<Subagents>(reply.payload).ok().filter(|settings| {
                        pending.as_ref().is_some_and(|p| confirms_limits(&p.params["args"], settings))
                    });
                    if let (Some(snapshot), Some(settings)) = (&mut self.snapshot, confirmed) {
                        snapshot.subagents = Some(settings);
                        self.limits = None;
                        self.fresh = true;
                        self.message = "子代理数值已保存；下一批生效".into();
                    } else { self.message = "子代理数值保存未确认；请刷新".into(); }
                }
                else if let Some(mut snapshot) = serde_json::from_value::<Snapshot>(reply.payload).ok()
                    .filter(|s| valid_snapshot(s) && pending.as_ref().is_some_and(|p| confirms(p, s))
                        && (command || self.provider_settings || s.pagination.model_offset == 0
                            || self.snapshot.as_ref().is_some_and(|old| continues_models(old, s)))) {
                    self.fresh = true;
                    if command { self.command_metadata = Some(snapshot.clone()); }
                    if !command && !self.provider_settings && snapshot.pagination.model_offset > 0
                        && let Some(old) = self.snapshot.take() {
                        let mut models = old.models;
                        models.append(&mut snapshot.models);
                        snapshot.models = models;
                        let mut submodels = old.subagent_models;
                        submodels.append(&mut snapshot.subagent_models);
                        snapshot.subagent_models = submodels;
                        if let (Some(old), Some(catalog)) = (old.catalog, &mut snapshot.catalog) {
                            let mut models = old.models;
                            models.append(&mut catalog.models);
                            catalog.models = models;
                        }
                    }
                    let next = snapshot.pagination.model_offset + snapshot.pagination.page_size;
                    let continue_models = !command && !self.provider_settings && next < snapshot.pagination.model_total;
                    let mut args = command_cursor(&snapshot);
                    args["modelOffset"] = json!(next);
                    self.snapshot = Some(snapshot);
                    if continue_models { self.request("pageSnapshot", args, cx); }
                    self.message = if reply.operation == "snapshot" || reply.operation == "pageSnapshot" { "已读取所属元数据页" } else { "已保存并读取所属结果" }.into();
                } else { self.message = "模型设置回执格式无效".into(); }
            }
            cx.notify();
        }
    }
    pub fn rejected(&mut self, ticket: u64, cx: &mut Context<Self>) {
        if !self.pending.as_ref().is_some_and(|p| p.ticket == ticket) { return; }
        let current = self.pending.as_ref().is_some_and(|p| self.state.can_dispatch(p));
        self.pending = None;
        if self.command_ticket == Some(ticket) { self.command_ticket = None; self.command_metadata = None; }
        self.state.rejected(ticket);
        if !current { cx.notify(); return; } self.message = "请求未进入传输，可显式重试".into(); cx.notify();
    }
    pub fn owner_closed(&mut self, epoch: u64, cx: &mut Context<Self>) {
        self.state.owner_closed(epoch);
        if !self.state.busy() { self.pending = None; }
        if self.state.scope().epoch == epoch {
            self.set_scope(BusinessScope { active: false, ..self.state.scope().clone() }, cx);
            self.message = "所属连接已关闭".into();
        }
        cx.notify();
    }
    /// A command takes its own exact page ticket. Existing page/filter state stays
    /// mounted; the host keeps the complete private runtime directory.
    pub fn command_snapshot(&mut self, cx: &mut Context<Self>) -> Option<u64> {
        self.command_ticket = None; self.command_metadata = None;
        let (operation, args) = match &self.snapshot {
            Some(snapshot) => { let mut args = command_cursor(snapshot); args["runtimeActual"] = json!(true); ("pageSnapshot", args) },
            None => ("snapshot", json!({})),
        };
        let Some(request) = self.state.request(operation, args) else {
            self.message = "模型操作仍在进行，请稍后重新执行命令".into(); cx.notify(); return None;
        };
        let ticket = request.ticket; self.command_ticket = Some(ticket); self.menu = None; self.staged = None;
        self.stamp = Rc::new(()); self.pending = Some(request.clone());
        self.message = "正在读取所属模型元数据…".into(); cx.emit(request); cx.notify(); Some(ticket)
    }
    /// Workbench takes the original intent before invoking this exact-once action.
    pub fn command_apply(&mut self, kind: &str, argument: &str, cx: &mut Context<Self>) {
        let metadata = self.command_metadata.take();
        if self.state.busy() || !self.state.scope().active { return; }
        let Some(snapshot) = metadata else { return; };
        self.hint = command_hint(kind, argument);
        if snapshot.availability == "available" && snapshot.backend_id.is_some() {
            if let Some((picker, argument)) = &self.hint {
                self.menu = Some(*picker);
                self.highlighted = hint_index(&snapshot, *picker, argument).unwrap_or(0);
            }
        }
        self.message = "选择后立即应用；命令参数仅用于定位选项".into();
        cx.notify();
    }
    fn request(&mut self, operation: &str, args: Value, cx: &mut Context<Self>) {
        self.command_ticket = None; self.command_metadata = None;
        self.menu = None;
        self.staged = None;
        if operation != "snapshot" && !self.fresh { return; }
        if matches!(operation, "setSubagentDefaults" | "setSubagentSettings")
            && self.snapshot.as_ref().and_then(|s| s.subagents.as_ref()).is_none() { return; }
        if let Some(request) = self.state.request(operation, args) {
            self.stamp = Rc::new(()); self.pending = Some(request.clone());
            self.message = "正在等待实际操作收口…".into(); cx.emit(request); cx.notify();
        }
    }
    fn choose(&mut self, picker: Picker, value: Value, cx: &mut Context<Self>) {
        let Some(snapshot) = &self.snapshot else { return; };
        if self.state.busy() || !self.fresh || self.menu != Some(picker) { return; }
        if picker == Picker::Catalog {
            if let (Some(provider), Some(id), Some(api)) = (value["provider"].as_str(), value["id"].as_str(), value["api"].as_str()) {
                if snapshot.catalog.as_ref().is_some_and(|catalog| catalog.models.iter().any(|model| model.provider == provider && model.id == id && model.api == api)) {
                    self.catalog_choice = Some((provider.into(), id.into(), api.into())); self.menu = None; cx.notify();
                }
            }
            return;
        }
        let (operation, args) = match picker {
            Picker::Catalog => return,
            Picker::Provider => {
                let page = &snapshot.pagination;
                ("pageSnapshot", json!({"snapshotId":page.snapshot_id,"provider":value,"providerOffset":page.provider_offset,"modelOffset":0}))
            },
            Picker::Model => {
                let Some(backend) = &snapshot.backend_id else { return; };
                let matches = |m: &Model| value["provider"] == m.provider && value["id"] == m.id && value["transport"] == m.transport;
                if !snapshot.models.iter().any(matches) || snapshot.selected.as_ref().is_some_and(matches) { return; }
                ("setModel", json!({"backendId":backend,"provider":value["provider"],"id":value["id"],"transport":value["transport"]}))
            }
            Picker::Thinking => {
                let Some(backend) = &snapshot.backend_id else { return; };
                if !snapshot.thinking_levels.iter().any(|level| value == *level)
                    || snapshot.thinking.as_ref().is_some_and(|level| value == *level) { return; }
                ("setThinking", json!({"backendId":backend,"level":value}))
            }
            Picker::Submodel => {
                let Some(settings) = &snapshot.subagents else { return; };
                ("setSubagentDefaults", json!({"model":value,"thinking":settings.default_thinking_level}))
            },
            Picker::Subthinking => {
                let Some(settings) = &snapshot.subagents else { return; };
                let model = settings.default_model.as_ref().map(|m| json!({"provider":m.provider,"id":m.id}));
                ("setSubagentDefaults", json!({"model":model,"thinking":value}))
            }
        };
        self.request(operation, args, cx);
    }
    fn sync_limits(&mut self, values: [u32; 4], window: &mut Window, cx: &mut Context<Self>) {
        let new_editor = |index: usize, cx: &mut Context<Self>| {
            let (_, label, min, max) = LIMIT_FIELDS[index];
            let value = values[index];
            let input = cx.new(|cx| {
                let mut state = InputState::new(window, cx).default_value(value.to_string());
                state.set_accessibility(InputAccessibility::new(Some(Role::TextInput)).with_label(Some(format!("{label} {min}–{max}").into())));
                state
            });
            let subscription = cx.subscribe(&input, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) { cx.notify(); }
            });
            LimitEditor { input, confirmed: value, _subscription: subscription }
        };
        let mut new_editor = new_editor;
        if let Some(editors) = &mut self.limits {
            for (index, editor) in editors.iter_mut().enumerate() {
                if editor.confirmed == values[index] { continue; }
                if editor.input.read(cx).value().as_ref() == editor.confirmed.to_string() {
                    *editor = new_editor(index, cx);
                } else { editor.confirmed = values[index]; }
            }
        } else { self.limits = Some(std::array::from_fn(|i| new_editor(i, cx))); }
    }
    fn limit_patch(&self, cx: &Context<Self>) -> Option<Value> {
        let editors = self.limits.as_ref()?;
        let mut values = [0; 4];
        for (i, (_, _, min, max)) in LIMIT_FIELDS.into_iter().enumerate() {
            values[i] = parse_limit(editors[i].input.read(cx).value().as_ref(), min, max)?;
        }
        (values != self.snapshot.as_ref()?.subagents.as_ref()?.limits()).then(|| limits_args(values))
    }
    fn open_picker(&mut self, kind: Picker, open: bool) {
        self.menu = open.then_some(kind);
        if open { self.staged = None; }
        self.highlighted = self.hint.as_ref().filter(|(picker, _)| *picker == kind)
            .and_then(|(_, arg)| hint_index(self.snapshot.as_ref()?, kind, arg)).unwrap_or(0);
    }
    fn picker(&mut self, kind: Picker, id: &'static str, title: String, choices: Vec<Choice>, enabled: bool, cx: &mut Context<Self>) -> gpui::AnyElement {
        let c = self.palette.colors();
        let open = self.menu == Some(kind) && enabled && self.state.scope().active;
        let count = choices.len();
        let confirm_choices = choices.clone();
        let stamp = self.stamp.clone();
        let trigger = div().id((id, 0usize)).px_3().py_2().rounded(px(8.)).border_1().border_color(rgb(c.border))
            .text_color(rgb(if enabled { c.text } else { c.muted })).bg(rgb(c.surface)).child(format!("{} ▾", title))
            .on_click(cx.listener(move |this, _, _, cx| {
                if enabled && !this.state.busy() && Rc::ptr_eq(&this.stamp, &stamp) { this.open_picker(kind, this.menu != Some(kind)); cx.notify(); }
            }));
        let mut popup = Popup::new(id, trigger);
        if open {
            let mut rows = div().id((id, 1usize)).role(Role::ListBox).max_h(px(220.)).overflow_y_scroll().track_scroll(&self.menu_scroll)
                .p_1().bg(rgb(c.panel)).border_1().border_color(rgb(c.border)).rounded(px(8.));
            let mut previous_group = None;
            for (index, choice) in choices.into_iter().enumerate() {
                let group = choice.value["provider"].as_str().map(str::to_owned);
                let heading = if group != previous_group { group.clone() } else { None };
                previous_group = group;
                let stamp = self.stamp.clone();
                rows = rows.child(div().id((id, index + 2)).role(Role::ListBoxOption).aria_selected(self.highlighted == index)
                    .when(self.highlighted == index, |row| row.bg(rgb(c.raised))).px_2().py_1().text_color(rgb(c.text))
                    .hover(move |style| style.bg(rgb(c.raised)))
                    .when_some(heading, |row, heading| row.child(div().text_size(px(11.)).text_color(rgb(c.muted)).child(heading)))
                    .child(choice.label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if Rc::ptr_eq(&this.stamp, &stamp) { this.choose(kind, choice.value.clone(), cx); }
                    })));
            }
            popup = popup.content(rows);
        }
        let entity = cx.entity();
        let confirm = cx.entity();
        let stamp = self.stamp.clone();
        let confirm_stamp = stamp.clone();
        div().on_action(cx.listener(move |this, _: &SelectDown, _, cx| {
                if this.menu == Some(kind) && count > 0 { this.highlighted = (this.highlighted + 1) % count; this.menu_scroll.scroll_to_item(this.highlighted); cx.notify(); }
            })).on_action(cx.listener(move |this, _: &SelectUp, _, cx| {
                if this.menu == Some(kind) && count > 0 { this.highlighted = (this.highlighted + count - 1) % count; this.menu_scroll.scroll_to_item(this.highlighted); cx.notify(); }
            })).on_action(cx.listener(move |this, _: &Cancel, _, cx| {
                if this.menu == Some(kind) { this.menu = None; cx.notify(); }
            })).child(Select::new(id).open(open).disabled(!enabled || self.state.busy()).focus_handle(&self.focus)
            .accessibility_label(title)
            .on_open_change(move |open, _, cx| entity.update(cx, |this, cx| {
                if Rc::ptr_eq(&this.stamp, &stamp) { this.open_picker(kind, open && enabled && !this.state.busy()); cx.notify(); }
            })).on_confirm(move |_, cx| confirm.update(cx, |this, cx| {
                if this.menu == Some(kind) && Rc::ptr_eq(&this.stamp, &confirm_stamp) { if let Some(choice) = confirm_choices.get(this.highlighted) { this.choose(kind, choice.value.clone(), cx); } }
            })).child(popup)).into_any_element()
    }
}
impl Render for ModelsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.palette.colors();
        let stamp = self.stamp.clone();
        let active = self.state.scope().active && !self.state.busy();
        let editable = active && self.fresh;
        let mut body = div().id("p4-models-panel").size_full().overflow_y_scroll().p_3().flex().flex_col().gap_2().text_color(rgb(c.text))
            .child(div().text_size(px(16.)).child(if self.provider_settings { "提供商" } else { "模型" }))
            .children(self.header.as_ref().filter(|_| self.provider_settings).map(|header| div().flex_shrink_0().child(header())))
            .child(controls::button("p4-models-refresh", if self.provider_settings { "刷新提供商目录" } else { "刷新本地模型目录" }, self.palette).disabled(!active)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if Rc::ptr_eq(&this.stamp, &stamp) { this.request("snapshot", json!({}), cx); }
                })))
            .child(div().text_size(px(12.)).text_color(rgb(c.muted)).child(self.message.clone()));
        if let Some(snapshot) = self.snapshot.clone() {
            let enabled = snapshot.availability == "available" && snapshot.backend_id.is_some() && editable;
            if !enabled && self.state.scope().target.is_some() {
                body = body.child("所属运行时 unavailable · 目录仍可只读浏览；主模型变更需现存空闲运行时");
            }
            let page = &snapshot.pagination;
            let provider_page = format!("提供商页 {}–{} / {}", page.provider_offset,
                (page.provider_offset + snapshot.providers.len()).min(page.provider_total), page.provider_total);
            if self.provider_settings {
                body = body.child(provider_page);
            } else {
                let mut providers = vec![Choice { label: "所有提供商 · 按页浏览".into(), value: Value::Null }];
                providers.extend(snapshot.providers.iter().map(|provider| Choice { label: format!("{} · {}", provider.name, provider.id), value: json!(provider.id) }));
                body = body.child(self.picker(Picker::Provider, "p4-catalog-provider", format!("提供商筛选：{}", page.provider.as_deref().unwrap_or("全部")), providers, editable, cx));
                body = body.child(format!("{provider_page} · 目录 {} 行 · 运行时 {} 行 · 子代理 {} 行",
                    page.catalog_model_total, page.runtime_model_total, page.subagent_model_total));
            }
            for (id, title, provider_offset, model_offset, valid) in [
                ("p4-provider-prev", "上一页提供商", page.provider_offset.saturating_sub(page.page_size), 0, page.provider_offset > 0),
                ("p4-provider-next", "下一页提供商", page.provider_offset + page.page_size, 0, page.provider_offset + page.page_size < page.provider_total),
                ("p4-model-prev", "上一页模型", page.provider_offset, page.model_offset.saturating_sub(page.page_size), self.provider_settings && page.model_offset > 0),
                ("p4-model-next", "下一页模型", page.provider_offset, page.model_offset + page.page_size, self.provider_settings && page.model_offset + page.page_size < page.model_total),
            ] {
                if valid && (!self.provider_settings || id.starts_with("p4-provider-")) {
                    let args = json!({"snapshotId":page.snapshot_id,"provider":page.provider,"providerOffset":provider_offset,"modelOffset":model_offset});
                    let stamp = self.stamp.clone();
                    body = body.child(controls::button(id, title, self.palette).disabled(!editable).on_click(cx.listener(move |this, _, _, cx| {
                        if Rc::ptr_eq(&this.stamp, &stamp) { this.request("pageSnapshot", args.clone(), cx); }
                    })));
                }
            }
            if !self.provider_settings {
            if let Some(catalog) = &snapshot.catalog {
                let selected = self.catalog_choice.as_ref().and_then(|(provider, id, api)| catalog.models.iter().find(|model| &model.provider == provider && &model.id == id && &model.api == api));
                let title = selected.map(|model| format!("目录：{} · {}/{} · API {}", model.name, model.provider, model.id, model.api))
                    .unwrap_or_else(|| format!("本地聊天模型目录 · 本页 {} 项 / 筛选后 {} 项 · 只读查看", catalog.models.len(), page.catalog_model_total));
                let choices = catalog.models.iter().map(|model| Choice { label: format!("{} · {}/{} · API {}", model.name, model.provider, model.id, model.api),
                    value: json!({"provider":model.provider,"id":model.id,"api":model.api}) }).collect();
                body = body.child(self.picker(Picker::Catalog, "p4-cold-catalog", title, choices, editable, cx));
                if let Some(model) = selected {
                    body = body.child(format!("上下文 {} · 输出上限 {} · 每百万 token USD 基础估算：输入 {} / 输出 {} / 缓存读 {} / 写 {}",
                        model.context_window, model.max_tokens, model.cost.input, model.cost.output, model.cost.cache_read, model.cost.cache_write));
                }
                body = body.child("目录来源：固定 SDK 内置 + 显式 models.json；认证状态未知，估算价格仅供参考，服务与计费兼容性待独立验证");
            } else { body = body.child(format!("本地模型目录 {} · 保留已保存设置", snapshot.catalog_availability)); }
            if self.state.scope().target.is_some() {
                let models = snapshot.models.iter().map(|m| Choice { label: m.label(), value: json!({"provider":m.provider,"id":m.id,"transport":m.transport}) }).collect();
                body = body.child(self.picker(Picker::Model, "p4-main-model", snapshot.selected.as_ref().map(Model::label).unwrap_or_else(|| "主会话模型待读取".into()), models, enabled, cx));
                let thinking = snapshot.thinking_levels.iter().map(|level| Choice { label: level.clone(), value: json!(level) }).collect();
                body = body.child(self.picker(Picker::Thinking, "p4-main-thinking", format!("主会话思考：{}", snapshot.thinking.as_deref().unwrap_or("未知")), thinking, enabled, cx));
            }
            }
            if let Some((operation, args, label)) = self.staged.clone().filter(|(operation, _, _)| {
                if *operation == "setProviderVisible" { editable } else { enabled }
            }) {
                let stamp = self.stamp.clone();
                body = body.child(controls::button("p4-model-confirm", label, self.palette).on_click(cx.listener(move |this, _, _, cx| {
                    if Rc::ptr_eq(&this.stamp, &stamp) && this.staged.as_ref().is_some_and(|(op, current, _)| *op == operation && *current == args) {
                        this.request(operation, args.clone(), cx);
                    }
                }))).child(controls::button("p4-model-cancel", "取消选项", self.palette).on_click(cx.listener(|this, _, _, cx| {
                    this.staged = None; cx.notify();
                })));
            }
            body = body.child(div().text_size(px(14.)).child("提供商模型显示 · 独立可见性偏好"));
            if snapshot.providers_availability != "available" { body = body.child("提供商元数据 unavailable · 保留配置与认证状态未知"); }
            // Provider visibility uses the original global, snapshot-bound action.
            for (index, provider) in snapshot.providers.iter().enumerate() {
                let label = format!("{} [{}] · {} · {}", provider.name, provider.id,
                    provider.configuration_label(), if provider.visible { "显示" } else { "隐藏" });
                if !self.provider_settings { body = body.child(label); continue; }
                let stamp = self.stamp.clone();
                let args = json!({"provider":provider.id,"visible":!provider.visible,
                    "snapshotId":page.snapshot_id,"providerOffset":page.provider_offset});
                let confirm = format!("确认{} {} 的模型", if provider.visible { "隐藏" } else { "显示" }, provider.name);
                body = body.child(controls::button(("p4-provider", index), label, self.palette).disabled(!editable)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if Rc::ptr_eq(&this.stamp, &stamp) && this.state.scope().active && this.fresh && !this.state.busy() {
                            this.staged = Some(("setProviderVisible", args.clone(), confirm.clone()));
                            cx.notify();
                        }
                    })));
            }
            if self.provider_settings { return body; }
            body = body.child(div().text_size(px(14.)).child("子代理默认 · 下一批生效，选择即保存"));
            let Some(settings) = &snapshot.subagents else {
                self.limits = None;
                return body.child(div().text_size(px(12.)).text_color(rgb(c.muted))
                    .child("子代理设置读取不可用 · 保留原配置，可显式刷新重读"));
            };
            if snapshot.subagent_models_availability != "available" { body = body.child("子模型目录 unavailable · 已保存默认值保留"); }
            // Independent unfiltered catalog, including hidden providers.
            let mut submodels = vec![Choice { label: "明确继承父模型".into(), value: Value::Null }];
            for model in &snapshot.subagent_models {
                if !submodels.iter().any(|choice| choice.value["provider"] == model.provider && choice.value["id"] == model.id) {
                    submodels.push(Choice { label: format!("{}/{}", model.provider, model.id), value: json!({"provider":model.provider,"id":model.id}) });
                }
            }
            let title = settings.default_model.as_ref().map(|m| format!("子模型：{}/{}", m.provider, m.id)).unwrap_or_else(|| "子模型：继承父模型".into());
            body = body.child(self.picker(Picker::Submodel, "p4-submodel", title, submodels, editable && snapshot.subagent_models_availability == "available", cx));
            let mut levels = vec![Choice { label: "明确继承父思考等级".into(), value: Value::Null }];
            for level in LEVELS { levels.push(Choice { label: level.into(), value: json!(level) }); }
            body = body.child(self.picker(Picker::Subthinking, "p4-subthinking", format!("子代理思考：{}", settings.default_thinking_level.as_deref().unwrap_or("继承父级")), levels, editable, cx));
            body = body.child("子代理数值 · 显式保存，下一批生效");
            self.sync_limits(settings.limits(), window, cx);
            if let Some(editors) = &self.limits {
                for (editor, (_, label, min, max)) in editors.iter().zip(LIMIT_FIELDS) {
                    body = body.child(div().child(format!("{label}（{min}–{max}，已保存 {}）", editor.confirmed))
                        .when(editable, |row| row.child(Input::new(&editor.input)))
                        .when(!editable, |row| row.child(editor.input.read(cx).value())));
                }
            }
            let stamp = self.stamp.clone();
            body = body.child(controls::button("p4-subagent-save", "保存数值设置", self.palette)
                .disabled(!editable || self.limit_patch(cx).is_none())
                .on_click(cx.listener(move |this, _, _, cx| {
                    if Rc::ptr_eq(&this.stamp, &stamp) && !this.state.busy() && this.fresh {
                        if let Some(patch) = this.limit_patch(cx) { this.request("setSubagentSettings", patch, cx); }
                    }
                })));
        }
        body
    }
}

#[cfg(test)]
#[path = "p4_models_tests.rs"]
mod tests;
