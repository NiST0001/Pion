//! Retained P4 model settings. Auth belongs to an independently mounted global
//! owner/panel; this session-scoped panel never renders or retains auth secrets.
use crate::scroll::SmoothViewport;
use std::{cell::{Cell, OnceCell}, collections::HashSet, rc::Rc};
use gpui::{div, prelude::*, px, rgb, Context, Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable, Pixels, Role, Subscription, Window};
use gpui_base::input::{InputAccessibility, InputEvent, InputState};
use serde::Deserialize;
use serde_json::{json, Value};
use crate::{agent_wire::Response, business_wire::{BusinessPanelState, BusinessRequest, BusinessScope, PanelReadQueue}, theme::NativePalette};

#[path = "panel_style.rs"]
pub mod panel_style;
use panel_style::{PanelPicker, PickerChoice, PickerView};

#[path = "panel_controls.rs"]
mod controls;

pub const THINKING_LEVELS: [&str; 7] = ["off", "minimal", "low", "medium", "high", "xhigh", "max"];

#[derive(Clone, Deserialize)]
struct Model { provider: String, id: String, transport: String, name: Option<String>, #[serde(default)] visible: bool, #[serde(default)] reasoning: bool }
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CatalogModel { provider: String, id: String, api: String, name: String, context_window: f64, max_tokens: f64, #[serde(default)] reasoning: bool, cost: CatalogCost }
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
    max_parallel: u64, timeout_minutes: u64, max_turns: u64, max_result_chars: u64,
}
use crate::agent_wire::SAFE_INTEGER as MAX_NUMBER;
const LIMIT_FIELDS: [(&str, &str, u64, u64); 4] = [
    ("maxParallel", "并发", 1, MAX_NUMBER), ("timeoutMinutes", "超时（分钟）", 1, 0x7fff_ffff / 60_000),
    ("maxTurns", "轮次", 1, MAX_NUMBER), ("maxResultChars", "结果字符数", 1, MAX_NUMBER),
];
fn limits_args(values: [u64; 4]) -> Value {
    Value::Object(LIMIT_FIELDS.iter().zip(values).map(|((key, _, _, _), value)| (key.to_string(), json!(value))).collect())
}
fn parse_limit(text: &str, min: u64, max: u64) -> Option<u64> {
    if text.is_empty() || !text.bytes().all(|c| c.is_ascii_digit()) { return None; }
    text.parse::<u64>().ok().filter(|n| (min..=max).contains(n))
}
impl Subagents {
    fn limits(&self) -> [u64; 4] { [self.max_parallel, self.timeout_minutes, self.max_turns, self.max_result_chars] }
    fn valid(&self) -> bool {
        self.limits().into_iter().zip(LIMIT_FIELDS).all(|(value, (_, _, min, max))| (min..=max).contains(&value))
            && self.default_thinking_level.as_deref().is_none_or(|level| THINKING_LEVELS.contains(&level))
            && self.default_model.as_ref().is_none_or(|m| identity(&m.provider) && identity(&m.id))
    }
}
struct LimitEditor { input: Entity<InputState>, confirmed: u64, _subscription: Subscription }
struct SearchEditor { input: Entity<InputState>, _subscription: Subscription }
fn confirms_limits(_args: &Value, settings: &Subagents) -> bool {
    settings.valid()
}
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Snapshot {
    #[serde(skip)]
    submodel_choices: OnceCell<Rc<[Choice]>>,
    #[serde(skip)]
    model_cards: OnceCell<Rc<[model_cards::ModelCard]>>,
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
fn snapshot_cursor(snapshot: &Snapshot) -> Value {
    let page = &snapshot.pagination;
    json!({"snapshotId":page.snapshot_id,"provider":page.provider,"providerOffset":page.provider_offset,"modelOffset":page.model_offset})
}
#[derive(Clone, Copy, PartialEq)]
#[repr(usize)]
enum Picker { Thinking, Submodel, Subthinking }
type Choice = PickerChoice<Value>;

impl Snapshot {
    fn submodel_choices(&self) -> Rc<[Choice]> {
        // A new wire snapshot (including each merged page) owns a fresh cache.
        self.submodel_choices.get_or_init(|| {
            let mut seen = HashSet::with_capacity(self.subagent_models.len());
            let inherit = Choice { label: "明确继承父模型".into(), value: Value::Null };
            std::iter::once(inherit).chain(self.subagent_models.iter()
                .filter(|m| seen.insert((&m.provider, &m.id)))
                .map(|m| Choice { label: format!("{}/{}", m.provider, m.id),
                    value: json!({"provider":m.provider,"id":m.id}) })).collect()
        }).clone()
    }
}

fn identity(value: &str) -> bool { !value.is_empty() }
fn valid_snapshot(s: &Snapshot) -> bool {
    let p = &s.pagination;
    let row_count = |total: usize, offset: usize| total.saturating_sub(offset).min(p.page_size);
    let valid_model = |m: &Model| identity(&m.provider) && identity(&m.id) && identity(&m.transport);
    let valid_submodel = |m: &Submodel| identity(&m.provider) && identity(&m.id);
    p.page_size > 0 && identity(&p.snapshot_id)
        && p.provider.as_deref().is_none_or(identity)
        && (p.provider_offset == 0 || p.provider_offset < p.provider_total)
        && (p.model_offset == 0 || p.model_offset < p.model_total)
        && [p.provider_offset, p.provider_total, p.model_offset, p.model_total,
            p.catalog_model_total, p.runtime_model_total, p.subagent_model_total, p.page_size]
            .into_iter().all(|value| value as u128 <= u128::from(MAX_NUMBER))
        && p.model_total == p.runtime_model_total.max(p.catalog_model_total).max(p.subagent_model_total)
        && s.providers.len() == row_count(p.provider_total, p.provider_offset)
        && s.providers.iter().all(|p| identity(&p.id) && (p.configured.is_boolean() || p.configured == "unknown"))
        && s.models.len() == row_count(p.runtime_model_total, p.model_offset)
        && s.models.iter().all(valid_model) && s.selected.as_ref().is_none_or(valid_model)
        && s.subagent_models.len() == row_count(p.subagent_model_total, p.model_offset)
        && s.subagent_models.iter().all(valid_submodel)
        && s.subagents.as_ref().is_none_or(Subagents::valid)
        && s.thinking_levels.iter().all(|l| identity(l))
        && s.thinking.as_deref().is_none_or(identity)
        && match (&*s.catalog_availability, &s.catalog) {
            ("available", Some(c)) => c.source == "fixed-sdk-builtin-and-models-json" && c.models.len() == row_count(p.catalog_model_total, p.model_offset),
            ("unavailable", None) => p.catalog_model_total == 0,
            _ => false,
        }
        && matches!(s.providers_availability.as_str(), "available" | "unavailable")
        && matches!(s.subagent_models_availability.as_str(), "available" | "unavailable")
        && match (s.availability.as_str(), s.backend_id.as_deref()) {
            ("available", Some(backend)) => identity(backend),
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
fn continues_page(old: &Snapshot, next: &Snapshot) -> bool {
    continues_models(old, next) || {
        let (a, b) = (&old.pagination, &next.pagination);
        a.snapshot_id == b.snapshot_id && a.provider == b.provider && old.backend_id == next.backend_id
            && a.model_offset == b.model_offset && a.provider_total == b.provider_total
            && old.providers.len() == b.provider_offset
    }
}
fn next_page(snapshot: &Snapshot) -> Option<Value> {
    let p = &snapshot.pagination;
    let mut args = snapshot_cursor(snapshot);
    let model_next = snapshot.models.len().max(snapshot.subagent_models.len()).max(snapshot.catalog.as_ref().map_or(0, |c| c.models.len()));
    let provider_next = snapshot.providers.len();
    if model_next < p.model_total {
        args["modelOffset"] = json!(model_next);
    } else if provider_next < p.provider_total {
        args["providerOffset"] = json!(provider_next);
    } else { return None; }
    Some(args)
}
fn confirms(request: &BusinessRequest, snapshot: &Snapshot) -> bool {
    let args = &request.params["args"];
    let same_backend = |s: &Snapshot| s.backend_id.as_deref().is_some_and(|b| args["backendId"] == b);
    match request.params["operation"].as_str() {
        Some("snapshot") => snapshot.pagination.provider.is_none() && snapshot.pagination.provider_offset == 0 && snapshot.pagination.model_offset == 0,
        Some("pageSnapshot") => snapshot_cursor(snapshot) == *args,
        Some("setModel" | "setThinking") => same_backend(snapshot),
        Some("addProvider") => snapshot.pagination.provider.is_none() && snapshot.pagination.provider_offset == 0 && snapshot.pagination.model_offset == 0,
        Some("setSubagentDefaults") => snapshot.subagents.is_some(),
        Some("setProviderVisible") => snapshot.pagination.provider.is_none() && snapshot.pagination.model_offset == 0
            && snapshot.pagination.provider_offset == 0 && args["snapshotId"] != snapshot.pagination.snapshot_id,
        _ => false,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelsPage { Models, Providers, Subagents }

#[path = "models/provider_cards.rs"]
mod provider_cards;
#[path = "models/model_cards.rs"]
mod model_cards;
#[path = "models/provider_form.rs"]
mod provider_form;

pub struct ModelsPanel {
    page: ModelsPage,
    reads: PanelReadQueue,
    provider_form: Option<provider_form::ProviderForm>,
    searches: [Option<SearchEditor>; 2],
    topbar_inset: Pixels,
    header: Option<Box<dyn Fn() -> gpui::AnyElement>>,
    state: BusinessPanelState, palette: NativePalette, snapshot: Option<Snapshot>,
    error: Option<&'static str>, picker: PanelPicker<Picker>, focus: [FocusHandle; 3],
    pending: Option<BusinessRequest>, stamp: Rc<()>, fresh: bool,
    limits: Option<[LimitEditor; 4]>,
}
impl EventEmitter<BusinessRequest> for ModelsPanel {}
impl ModelsPanel {
    pub fn can_dispatch(&self, request: &BusinessRequest) -> bool { self.state.can_dispatch(request) }
    pub fn settings_composing(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.state.scope().active { return false; }
        let search = match self.page { ModelsPage::Models => Some(0), ModelsPage::Providers => Some(1), ModelsPage::Subagents => None };
        if search.and_then(|i| self.searches[i].as_ref()).is_some_and(|editor| editor.input.focus_handle(cx).is_focused(window)
            && editor.input.update(cx, |input, cx| input.marked_text_range(window, cx).is_some())) { return true; }
        if self.page == ModelsPage::Providers {
            return self.provider_form.as_ref().is_some_and(|form| form.composing(window, cx));
        }
        if self.page != ModelsPage::Subagents { return false; }
        self.limits.iter().flatten().any(|editor| editor.input.focus_handle(cx).is_focused(window)
            && editor.input.update(cx, |input, cx| input.marked_text_range(window, cx).is_some()))
    }
    pub fn new(tickets: Rc<Cell<u64>>, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self { page: ModelsPage::Models, reads: PanelReadQueue::new(), provider_form: None, searches: [None, None], topbar_inset: px(0.), header: None, state: BusinessPanelState::new("models", tickets), palette: NativePalette::default(), snapshot: None,
            error: None, picker: PanelPicker::default(), focus: std::array::from_fn(|_| cx.focus_handle()),
            pending: None, stamp: Rc::new(()), fresh: false, limits: None }
    }
    pub fn set_scope(&mut self, scope: BusinessScope, cx: &mut Context<Self>) {
        if self.state.scope() != &scope {
            let old = self.state.scope();
            let changed_owner = old.epoch != scope.epoch || old.selection != scope.selection || old.target != scope.target;
            self.stamp = Rc::new(()); self.picker.retire();
            if changed_owner {
                self.fresh = false;
                // Global forms survive category/conversation routing; only a new
                // connection retires their configuration ownership.
                if old.epoch != scope.epoch { self.limits = None; self.provider_form = None; }
                self.snapshot = None; self.error = None;
                self.reads.retire();
            }
            if !scope.active { self.reads.retire(); }
            self.state.set_scope(scope); cx.notify();
        }
    }
    pub fn set_provider_settings(&mut self, providers: bool, cx: &mut Context<Self>) {
        self.set_page(if providers { ModelsPage::Providers } else { ModelsPage::Models }, cx);
    }
    /// Parent navigation calls refresh once per real open/category click, after scope.
    /// Frame-by-frame scope/activation updates preserve editors and never read.
    pub fn set_page(&mut self, page: ModelsPage, cx: &mut Context<Self>) {
        if self.page == page { return; }
        self.page = page; self.picker.retire();
        self.stamp = Rc::new(()); cx.notify();
    }
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.reads.restart([("snapshot", json!({}))]);
        self.pump_reads(cx);
    }
    fn pump_reads(&mut self, cx: &mut Context<Self>) {
        if let Some(request) = self.reads.next(&mut self.state) {
            self.pending = Some(request.clone()); self.error = None;
            cx.emit(request); cx.notify();
        }
    }
    pub fn with_header(mut self, header: impl Fn() -> gpui::AnyElement + 'static) -> Self {
        self.header = Some(Box::new(header));
        self
    }
    pub fn set_palette(&mut self, palette: NativePalette, cx: &mut Context<Self>) { self.palette = palette; cx.notify(); }
    pub fn set_topbar_inset(&mut self, inset: Pixels, cx: &mut Context<Self>) {
        if self.topbar_inset == inset { return; }
        self.topbar_inset = inset;
        cx.notify();
    }
    pub fn receive(&mut self, response: &Response, cx: &mut Context<Self>) {
        if let Some(reply) = self.state.receive(response) {
            let pending = self.pending.take();
            let is_read = matches!(reply.operation.as_str(), "snapshot" | "pageSnapshot");
            let current_plan = !is_read || self.reads.settled();
            if reply.current && current_plan {
                self.error = None;
                if reply.error { self.error = Some("操作失败，已保留原设置；可重新选择或刷新"); }
                else if reply.operation_completed() { /* Saved; keep the last real snapshot and form. */ }
                else if reply.operation == "setSubagentSettings" {
                    let confirmed = serde_json::from_value::<Subagents>(reply.payload).ok().filter(|settings| {
                        pending.as_ref().is_some_and(|p| confirms_limits(&p.params["args"], settings))
                    });
                    if let (Some(snapshot), Some(settings)) = (&mut self.snapshot, confirmed) {
                        snapshot.subagents = Some(settings);
                        self.fresh = true;
                    } else { self.error = Some("子代理数值保存未确认；请刷新"); }
                }
                else if let Some(mut snapshot) = serde_json::from_value::<Snapshot>(reply.payload).ok()
                    .filter(|s| valid_snapshot(s) && pending.as_ref().is_some_and(|p| confirms(p, s))
                        && (reply.operation != "pageSnapshot"
                            || self.snapshot.as_ref().is_some_and(|old| continues_page(old, s)))) {
                    self.fresh = true;
                    if reply.operation == "pageSnapshot" && let Some(old) = self.snapshot.take() {
                        if snapshot.pagination.provider_offset > old.pagination.provider_offset {
                            let mut providers = old.providers;
                            providers.append(&mut snapshot.providers);
                            snapshot.providers = providers;
                            snapshot.models = old.models;
                            snapshot.subagent_models = old.subagent_models;
                            snapshot.catalog = old.catalog;
                        } else {
                        snapshot.providers = old.providers;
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
                    }
                    if let Some(args) = next_page(&snapshot) { self.reads.push_front("pageSnapshot", args); }
                    if reply.operation == "addProvider" { self.provider_form = None; }
                    self.snapshot = Some(snapshot);
                } else { self.error = Some("模型设置回执格式无效"); }
            }
            self.pump_reads(cx);
            cx.notify();
        }
    }
    pub fn rejected(&mut self, ticket: u64, cx: &mut Context<Self>) {
        if !self.pending.as_ref().is_some_and(|p| p.ticket == ticket) { return; }
        let current = self.pending.as_ref().is_some_and(|p| self.state.can_dispatch(p));
        let is_read = self.pending.as_ref().is_some_and(|p| matches!(p.params["operation"].as_str(), Some("snapshot" | "pageSnapshot")));
        self.pending = None;
        self.state.rejected(ticket);
        if is_read { self.reads.settled(); }
        if current { self.error = Some("请求未进入传输，可显式重试"); }
        self.pump_reads(cx); cx.notify();
    }
    pub fn owner_closed(&mut self, epoch: u64, cx: &mut Context<Self>) {
        self.state.owner_closed(epoch);
        if !self.state.busy() { self.pending = None; self.reads.settled(); }
        if self.state.scope().epoch == epoch {
            self.set_scope(BusinessScope { active: false, ..self.state.scope().clone() }, cx);
            self.error = Some("所属连接已关闭");
        }
        cx.notify();
    }
    fn request(&mut self, operation: &str, args: Value, cx: &mut Context<Self>) {
        if operation == "snapshot" { self.refresh(cx); return; }
        self.picker.retire();
        if !self.fresh { return; }
        if matches!(operation, "setSubagentDefaults" | "setSubagentSettings")
            && self.snapshot.as_ref().and_then(|s| s.subagents.as_ref()).is_none() { return; }
        if let Some(request) = self.state.request(operation, args) {
            self.stamp = Rc::new(()); self.pending = Some(request.clone());
            self.error = None; cx.emit(request); cx.notify();
        }
    }
    fn choose(&mut self, picker: Picker, value: Value, cx: &mut Context<Self>) {
        let Some(snapshot) = &self.snapshot else { return; };
        if self.state.busy() || !self.fresh || !self.picker.is_open(picker) { return; }
        let (operation, args) = match picker {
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
    fn sync_limits(&mut self, values: [u64; 4], window: &mut Window, cx: &mut Context<Self>) {
        let new_editor = |index: usize, window: &mut Window, cx: &mut Context<Self>| {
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
        if let Some(editors) = &mut self.limits {
            for (index, editor) in editors.iter_mut().enumerate() {
                if editor.confirmed == values[index] { continue; }
                if editor.input.read(cx).value().as_ref() == editor.confirmed.to_string()
                    && !editor.input.update(cx, |input, cx| input.marked_text_range(window, cx).is_some()) {
                    editor.input.update(cx, |input, cx| input.set_value(values[index].to_string(), window, cx));
                }
                editor.confirmed = values[index];
            }
        } else { self.limits = Some(std::array::from_fn(|i| new_editor(i, window, cx))); }
    }
    fn directory_search(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<(Entity<InputState>, String)> {
        let index = match self.page { ModelsPage::Models => 0, ModelsPage::Providers => 1, ModelsPage::Subagents => return None };
        if self.searches[index].is_none() {
            let input = cx.new(|cx| {
                let mut input = InputState::new(window, cx).placeholder(if index == 0 { "搜索模型" } else { "搜索提供商" });
                input.set_accessibility(InputAccessibility::new(Some(Role::TextInput)).with_label(Some("搜索名称、提供商或模型 ID".into())));
                input
            });
            let subscription = cx.subscribe(&input, |_, _, event: &InputEvent, cx| { if matches!(event, InputEvent::Change) { cx.notify(); } });
            self.searches[index] = Some(SearchEditor { input, _subscription: subscription });
        }
        let input = self.searches[index].as_ref()?.input.clone();
        let query = input.read(cx).value().trim().to_lowercase();
        Some((input, query))
    }
    fn limit_patch(&self, cx: &Context<Self>) -> Option<Value> {
        let editors = self.limits.as_ref()?;
        let mut values = [0; 4];
        for (i, (_, _, min, max)) in LIMIT_FIELDS.into_iter().enumerate() {
            values[i] = parse_limit(editors[i].input.read(cx).value().as_ref(), min, max)?;
        }
        (values != self.snapshot.as_ref()?.subagents.as_ref()?.limits()).then(|| limits_args(values))
    }
    fn picker(&self, kind: Picker, id: &'static str, title: String, choices: Rc<[Choice]>, enabled: bool, window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        self.picker.render(PickerView {
            kind, id, title, choices, enabled, focus: &self.focus[kind as usize], palette: self.palette,
            group: |value| value["provider"].as_str(),
        }, move |this| {
            (this.state.scope().active && this.fresh && !this.state.busy()).then_some(&mut this.picker)
        }, |_| {}, move |this, value, cx| this.choose(kind, value, cx), window, cx)
    }
}
impl Render for ModelsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.palette.colors();
        let stamp = self.stamp.clone();
        let active = self.state.scope().active && !self.state.busy();
        let editable = active && self.fresh;
        let scroller = div().id("p4-models-panel").size_full().flex().flex_col().smooth_y(window, cx, None).text_color(rgb(c.text));
        let topbar_inset = self.topbar_inset;
        let finish = |body| scroller.child(panel_style::scroll_body(topbar_inset, body));
        let title = match self.page { ModelsPage::Models => "模型", ModelsPage::Providers => "提供商", ModelsPage::Subagents => "子代理" };
        let generation = Rc::as_ptr(&stamp) as usize as u64;
        let refresh = panel_style::action("p4-models-refresh", "刷新目录", active, generation, self.palette, window, cx)
            .on_click(cx.listener(move |this, _, _, cx| {
                if Rc::ptr_eq(&this.stamp, &stamp) { this.request("snapshot", json!({}), cx); }
            }));
        let mut body = panel_style::settings_page(self.palette)
            .child(panel_style::settings_header(title, "本机配置与模型目录", self.palette).child(refresh))
            .children(self.header.as_ref().filter(|_| self.page == ModelsPage::Providers).map(|header| div().flex_shrink_0().child(header())));
        if let Some(error) = self.error {
            body = body.child(div().text_size(px(14.)).text_color(rgb(c.muted)).child(error));
        }
        let mut query = String::new();
        if let Some((input, value)) = self.directory_search(window, cx) {
            query = value;
            body = body.child(panel_style::input(&input, self.palette, cx));
        }
        if let Some(snapshot) = &self.snapshot {
            let runtime_available = snapshot.availability == "available";
            let enabled = runtime_available && snapshot.backend_id.is_some() && editable;
            if self.page == ModelsPage::Models && !runtime_available && self.state.scope().target.is_some() {
                body = body.child("当前会话尚未启动，模型目录仅供浏览。");
            }
            if self.page == ModelsPage::Models {
                body = body.child(self.model_cards(snapshot, &query, editable, cx));
                if self.state.scope().target.is_some() {
                    let thinking = snapshot.thinking_levels.iter().map(|level| Choice { label: level.clone(), value: json!(level) }).collect();
                    body = body.child(self.picker(Picker::Thinking, "p4-main-thinking", format!("主会话思考：{}", snapshot.thinking.as_deref().unwrap_or("未知")), thinking, enabled, window, cx));
                }
                return finish(body);
            }
            if self.page == ModelsPage::Providers {
                body = body.child(self.provider_cards(snapshot, &query, editable, window, cx));
                return finish(self.render_provider_form(body, editable, window, cx));
            }
            let defaults = panel_style::settings_card("默认模型与思考", "", self.palette, cx);
            let Some(settings) = &snapshot.subagents else {
                self.limits = None;
                return finish(body.child(div().text_size(px(14.)).text_color(rgb(c.muted))
                    .child("子代理设置读取不可用 · 保留原配置，可显式刷新重读")));
            };
            if snapshot.subagent_models_availability != "available" { body = body.child("子模型目录暂时不可用，保留已保存的默认值。"); }
            let title = settings.default_model.as_ref().map(|m| format!("子模型：{}/{}", m.provider, m.id)).unwrap_or_else(|| "子模型：继承父模型".into());
            let defaults = defaults.child(self.picker(Picker::Submodel, "p4-submodel", title, snapshot.submodel_choices(), editable && snapshot.subagent_models_availability == "available", window, cx));
            let mut levels = vec![Choice { label: "明确继承父思考等级".into(), value: Value::Null }];
            for level in THINKING_LEVELS { levels.push(Choice { label: level.into(), value: json!(level) }); }
            let defaults = defaults.child(self.picker(Picker::Subthinking, "p4-subthinking", format!("子代理思考：{}", settings.default_thinking_level.as_deref().unwrap_or("继承父级")), levels.into(), editable, window, cx));
            body = body.child(defaults);
            let mut limits = panel_style::settings_card("执行限制", "", self.palette, cx);
            self.sync_limits(settings.limits(), window, cx);
            if let Some(editors) = &self.limits {
                for (editor, (_, label, _, _)) in editors.iter().zip(LIMIT_FIELDS) {
                    limits = limits.child(panel_style::settings_row(label, &format!("已保存 {}", editor.confirmed), self.palette)
                        .child(panel_style::input(&editor.input, self.palette, cx).max_w(px(220.))));
                }
            }
            let actions = panel_style::actions().child(panel_style::action("p4-subagent-defaults", "恢复默认数值草稿", editable, generation, self.palette, window, cx)
                .on_click(cx.listener(|this, _, window, cx| {
                    if let Some(editors) = &this.limits {
                        for (editor, value) in editors.iter().zip([3, 10, 24, 16000]) {
                            editor.input.update(cx, |input, cx| input.set_value(value.to_string(), window, cx));
                        }
                    }
                    cx.notify();
                })));
            let stamp = self.stamp.clone();
            let actions = actions.child(panel_style::action("p4-subagent-save", "保存数值设置", editable && self.limit_patch(cx).is_some(), generation, self.palette, window, cx)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if Rc::ptr_eq(&this.stamp, &stamp) && !this.state.busy() && this.fresh {
                        if let Some(patch) = this.limit_patch(cx) { this.request("setSubagentSettings", patch, cx); }
                    }
                })));
            body = body.child(limits.child(actions));
        }
        finish(body)
    }
}

#[cfg(test)]
#[path = "models_tests.rs"]
mod tests;
