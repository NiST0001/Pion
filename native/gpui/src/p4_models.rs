//! Retained P4 model settings. Auth belongs to an independently mounted global
//! owner/panel; this session-scoped panel never renders or retains auth secrets.
use std::{cell::Cell, rc::Rc};
use gpui::{div, prelude::*, px, rgb, Context, EventEmitter, FocusHandle, Role, ScrollHandle, Window};
use gpui_base::{actions::{Cancel, SelectDown, SelectUp}, Popup, Select};
use serde::Deserialize;
use serde_json::{json, Value};
use crate::{agent_wire::Response, business_wire::{BusinessPanelState, BusinessRequest, BusinessScope}, theme::{self, NativePalette}};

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
struct Catalog { models: Vec<CatalogModel> }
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
struct Subagents { default_model: Option<Submodel>, default_thinking_level: Option<String> }
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Snapshot {
    pagination: Pagination,
    availability: String, backend_id: Option<String>, models: Vec<Model>, providers: Vec<Provider>,
    #[serde(default)]
    catalog: Option<Catalog>,
    catalog_availability: String,
    providers_availability: String, subagent_models_availability: String,
    thinking_levels: Vec<String>, selected: Option<Model>, thinking: Option<String>, subagents: Subagents, subagent_models: Vec<Submodel>,
}
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Pagination { snapshot_id: String, provider: Option<String>, provider_offset: usize, provider_total: usize, model_offset: usize, model_total: usize, catalog_model_total: usize, page_size: usize }
fn command_cursor(snapshot: &Snapshot) -> Value {
    let page = &snapshot.pagination;
    json!({"snapshotId":page.snapshot_id,"provider":page.provider,"providerOffset":page.provider_offset,"modelOffset":page.model_offset})
}
fn command_args(snapshot: &Snapshot, kind: &str, argument: &str) -> Option<(&'static str, Value)> {
    if snapshot.availability != "available" || argument.is_empty() || argument.chars().any(char::is_whitespace) { return None; }
    let backend = snapshot.backend_id.as_ref()?;
    match kind {
        "models" | "thinking" if kind == "models" || snapshot.thinking_levels.iter().any(|level| level == argument) => {
            // Resolve against full captured runtime metadata on host, including
            // exact rows beyond the visible page. Never infer identity/transport.
            let mut args = command_cursor(snapshot);
            args["backendId"] = json!(backend); args["kind"] = json!(kind); args["arg"] = json!(argument);
            Some(("resolveCommand", args))
        }
        _ => None,
    }
}
#[derive(Clone, Copy, PartialEq)]
enum Picker { Model, Thinking, Submodel, Subthinking, Catalog, Provider }
#[derive(Clone)]
struct Choice { label: String, value: Value }

pub struct ModelsPanel {
    state: BusinessPanelState, palette: NativePalette, snapshot: Option<Snapshot>,
    message: String, menu: Option<Picker>, highlighted: usize, focus: FocusHandle, menu_scroll: ScrollHandle,
    catalog_choice: Option<(String, String, String)>,
    command_ticket: Option<u64>, command_metadata: Option<Snapshot>,
}
impl EventEmitter<BusinessRequest> for ModelsPanel {}
impl ModelsPanel {
    pub fn can_dispatch(&self, request: &BusinessRequest) -> bool { self.state.can_dispatch(request) }
    pub fn new(tickets: Rc<Cell<u64>>, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self { state: BusinessPanelState::new("models", tickets), palette: NativePalette::default(), snapshot: None,
            message: "显式刷新读取固定 SDK 与模型配置目录".into(), menu: None, highlighted: 0, focus: cx.focus_handle(), menu_scroll: ScrollHandle::default(), catalog_choice: None, command_ticket: None, command_metadata: None }
    }
    pub fn set_scope(&mut self, scope: BusinessScope, cx: &mut Context<Self>) {
        if self.state.scope() != &scope {
            // Clear display on every owner/selection incarnation, preserving true pending.
            self.command_ticket = None; self.command_metadata = None;
            self.snapshot = None; self.menu = None; self.catalog_choice = None; self.message = "点击刷新读取当前所属设置".into();
            self.state.set_scope(scope); cx.notify();
        }
    }
    pub fn set_palette(&mut self, palette: NativePalette, cx: &mut Context<Self>) { self.palette = palette; cx.notify(); }
    pub fn receive(&mut self, response: &Response, cx: &mut Context<Self>) {
        if let Some(reply) = self.state.receive(response) {
            let command = self.command_ticket == Some(response.ticket);
            if command { self.command_ticket = None; self.command_metadata = None; }
            if reply.current {
                if reply.error { self.message = "操作失败；保留上次结果，请显式刷新或重试".into(); }
                else if let Ok(snapshot) = serde_json::from_value::<Snapshot>(reply.payload) {
                    if command { self.command_metadata = Some(snapshot.clone()); }
                    self.snapshot = Some(snapshot);
                    self.message = if reply.operation == "snapshot" || reply.operation == "pageSnapshot" { "已读取所属元数据页" } else { "已保存并读取所属结果" }.into();
                } else { self.message = "模型设置回执格式无效".into(); }
            }
            cx.notify();
        }
    }
    pub fn rejected(&mut self, ticket: u64, cx: &mut Context<Self>) {
        if self.command_ticket == Some(ticket) { self.command_ticket = None; self.command_metadata = None; }
        self.state.rejected(ticket); self.message = "请求未进入传输，可显式重试".into(); cx.notify();
    }
    pub fn owner_closed(&mut self, epoch: u64, cx: &mut Context<Self>) {
        self.state.owner_closed(epoch);
        if self.state.scope().epoch == epoch { self.command_ticket = None; self.command_metadata = None; self.snapshot = None; self.menu = None; self.message = "所属连接已关闭".into(); }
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
        let ticket = request.ticket; self.command_ticket = Some(ticket); self.menu = None;
        self.message = "正在读取所属模型元数据…".into(); cx.emit(request); cx.notify(); Some(ticket)
    }
    /// Workbench takes the original intent before invoking this exact-once action.
    pub fn command_apply(&mut self, kind: &str, argument: &str, cx: &mut Context<Self>) {
        let metadata = self.command_metadata.take();
        if self.state.busy() || !self.state.scope().active { return; }
        let Some(snapshot) = metadata else { return; };
        if argument.is_empty() { self.message = "已读取模型页，请明确选择精确模型或思考等级".into(); cx.notify(); return; }
        if snapshot.availability != "available" || snapshot.backend_id.is_none() {
            self.message = "当前无现存可用运行时；命令尚未应用，目录仅供浏览".into(); cx.notify(); return;
        }
        match command_args(&snapshot, kind, argument) {
            Some((operation, args)) => self.request(operation, args, cx),
            None => { self.message = "命令参数未精确匹配；操作尚未应用".into(); cx.notify(); },
        }
    }
    fn request(&mut self, operation: &str, args: Value, cx: &mut Context<Self>) {
        self.command_ticket = None; self.command_metadata = None;
        self.menu = None;
        if let Some(request) = self.state.request(operation, args) {
            self.message = "正在等待实际操作收口…".into(); cx.emit(request); cx.notify();
        }
    }
    fn choose(&mut self, picker: Picker, value: Value, cx: &mut Context<Self>) {
        let Some(snapshot) = &self.snapshot else { return; };
        if self.state.busy() { return; }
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
                ("setModel", json!({"backendId":backend,"provider":value["provider"],"id":value["id"],"transport":value["transport"]}))
            }
            Picker::Thinking => {
                let Some(backend) = &snapshot.backend_id else { return; };
                ("setThinking", json!({"backendId":backend,"level":value}))
            }
            Picker::Submodel => ("setSubagentDefaults", json!({"model":value,"thinking":snapshot.subagents.default_thinking_level})),
            Picker::Subthinking => {
                let model = snapshot.subagents.default_model.as_ref().map(|m| json!({"provider":m.provider,"id":m.id}));
                ("setSubagentDefaults", json!({"model":model,"thinking":value}))
            }
        };
        self.request(operation, args, cx);
    }
    fn picker(&mut self, kind: Picker, id: &'static str, title: String, choices: Vec<Choice>, enabled: bool, cx: &mut Context<Self>) -> gpui::AnyElement {
        let c = self.palette.colors();
        let open = self.menu == Some(kind) && enabled && self.state.scope().active;
        let count = choices.len();
        let confirm_choices = choices.clone();
        let trigger = div().id((id, 0usize)).px_3().py_2().rounded(px(8.)).border_1().border_color(rgb(c.border))
            .text_color(rgb(if enabled { c.text } else { c.muted })).bg(rgb(c.surface)).child(format!("{} ▾", title))
            .on_click(cx.listener(move |this, _, _, cx| {
                if enabled && !this.state.busy() { this.menu = if this.menu == Some(kind) { None } else { Some(kind) }; this.highlighted = 0; cx.notify(); }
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
                rows = rows.child(div().id((id, index + 2)).role(Role::ListBoxOption).aria_selected(self.highlighted == index)
                    .when(self.highlighted == index, |row| row.bg(rgb(c.raised))).px_2().py_1().text_color(rgb(c.text))
                    .hover(move |style| style.bg(rgb(c.raised)))
                    .when_some(heading, |row, heading| row.child(div().text_size(px(11.)).text_color(rgb(c.muted)).child(heading)))
                    .child(choice.label)
                    .on_click(cx.listener(move |this, _, _, cx| this.choose(kind, choice.value.clone(), cx))));
            }
            popup = popup.content(rows);
        }
        let entity = cx.entity();
        let confirm = cx.entity();
        div().on_action(cx.listener(move |this, _: &SelectDown, _, cx| {
                if this.menu == Some(kind) && count > 0 { this.highlighted = (this.highlighted + 1) % count; this.menu_scroll.scroll_to_item(this.highlighted); cx.notify(); }
            })).on_action(cx.listener(move |this, _: &SelectUp, _, cx| {
                if this.menu == Some(kind) && count > 0 { this.highlighted = (this.highlighted + count - 1) % count; this.menu_scroll.scroll_to_item(this.highlighted); cx.notify(); }
            })).on_action(cx.listener(move |this, _: &Cancel, _, cx| {
                if this.menu == Some(kind) { this.menu = None; cx.notify(); }
            })).child(Select::new(id).open(open).disabled(!enabled || self.state.busy()).focus_handle(&self.focus)
            .accessibility_label(title)
            .on_open_change(move |open, _, cx| entity.update(cx, |this, cx| {
                this.menu = if open && enabled && !this.state.busy() { Some(kind) } else { None }; this.highlighted = 0; cx.notify();
            })).on_confirm(move |_, cx| confirm.update(cx, |this, cx| {
                if this.menu == Some(kind) { if let Some(choice) = confirm_choices.get(this.highlighted) { this.choose(kind, choice.value.clone(), cx); } }
            })).child(popup)).into_any_element()
    }
}
impl Render for ModelsPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.palette.colors();
        let mut body = div().id("p4-models-panel").size_full().overflow_y_scroll().p_3().flex().flex_col().gap_2().text_color(rgb(c.text))
            .child(div().text_size(px(16.)).child("模型与提供商"))
            .child(theme::button("p4-models-refresh", "刷新本地模型目录", self.palette)
                .on_click(cx.listener(|this, _, _, cx| this.request("snapshot", json!({}), cx))))
            .child(div().text_size(px(12.)).text_color(rgb(c.muted)).child(self.message.clone()));
        if let Some(snapshot) = self.snapshot.clone() {
            let enabled = snapshot.availability == "available" && snapshot.backend_id.is_some() && self.state.scope().active;
            if !enabled { body = body.child("所属运行时 unavailable · 目录仍可只读浏览；主模型变更需现存空闲运行时"); }
            let page = &snapshot.pagination;
            let mut providers = vec![Choice { label: "所有提供商 · 按页浏览".into(), value: Value::Null }];
            providers.extend(snapshot.providers.iter().map(|provider| Choice { label: format!("{} · {}", provider.name, provider.id), value: json!(provider.id) }));
            body = body.child(self.picker(Picker::Provider, "p4-catalog-provider", format!("提供商筛选：{}", page.provider.as_deref().unwrap_or("全部")), providers, self.state.scope().active, cx));
            body = body.child(format!("提供商页 {}–{} / {} · 模型页 {}–{} / {}", page.provider_offset, (page.provider_offset + snapshot.providers.len()).min(page.provider_total), page.provider_total,
                page.model_offset, (page.model_offset + page.page_size).min(page.model_total), page.model_total));
            for (id, title, provider_offset, model_offset, valid) in [
                ("p4-provider-prev", "上一页提供商", page.provider_offset.saturating_sub(page.page_size), page.model_offset, page.provider_offset > 0),
                ("p4-provider-next", "下一页提供商", page.provider_offset + page.page_size, page.model_offset, page.provider_offset + page.page_size < page.provider_total),
                ("p4-model-prev", "上一页模型", page.provider_offset, page.model_offset.saturating_sub(page.page_size), page.model_offset > 0),
                ("p4-model-next", "下一页模型", page.provider_offset, page.model_offset + page.page_size, page.model_offset + page.page_size < page.model_total),
            ] {
                if valid {
                    let args = json!({"snapshotId":page.snapshot_id,"provider":page.provider,"providerOffset":provider_offset,"modelOffset":model_offset});
                    body = body.child(theme::button(id, title, self.palette).on_click(cx.listener(move |this, _, _, cx| this.request("pageSnapshot", args.clone(), cx))));
                }
            }
            if let Some(catalog) = &snapshot.catalog {
                let selected = self.catalog_choice.as_ref().and_then(|(provider, id, api)| catalog.models.iter().find(|model| &model.provider == provider && &model.id == id && &model.api == api));
                let title = selected.map(|model| format!("目录：{} · {}/{} · API {}", model.name, model.provider, model.id, model.api))
                    .unwrap_or_else(|| format!("本地聊天模型目录 · 本页 {} 项 / 筛选后 {} 项 · 只读查看", catalog.models.len(), page.catalog_model_total));
                let choices = catalog.models.iter().map(|model| Choice { label: format!("{} · {}/{} · API {}", model.name, model.provider, model.id, model.api),
                    value: json!({"provider":model.provider,"id":model.id,"api":model.api}) }).collect();
                body = body.child(self.picker(Picker::Catalog, "p4-cold-catalog", title, choices, self.state.scope().active, cx));
                if let Some(model) = selected {
                    body = body.child(format!("上下文 {} · 输出上限 {} · 每百万 token USD 基础估算：输入 {} / 输出 {} / 缓存读 {} / 写 {}",
                        model.context_window, model.max_tokens, model.cost.input, model.cost.output, model.cost.cache_read, model.cost.cache_write));
                }
                body = body.child("目录来源：固定 SDK 内置 + 显式 models.json；认证状态未知，估算价格仅供参考，服务与计费兼容性待独立验证");
            } else { body = body.child(format!("本地模型目录 {} · 保留已保存设置", snapshot.catalog_availability)); }
            let models = snapshot.models.iter().map(|m| Choice { label: m.label(), value: json!({"provider":m.provider,"id":m.id,"transport":m.transport}) }).collect();
            body = body.child(self.picker(Picker::Model, "p4-main-model", snapshot.selected.as_ref().map(Model::label).unwrap_or_else(|| "主会话模型待读取".into()), models, enabled, cx));
            let thinking = snapshot.thinking_levels.iter().map(|level| Choice { label: level.clone(), value: json!(level) }).collect();
            body = body.child(self.picker(Picker::Thinking, "p4-main-thinking", format!("主会话思考：{}", snapshot.thinking.as_deref().unwrap_or("未知")), thinking, enabled, cx));
            body = body.child(div().text_size(px(14.)).child("提供商模型显示 · 独立可见性偏好"));
            if snapshot.providers_availability != "available" { body = body.child("提供商元数据 unavailable · 保留配置与认证状态未知"); }
            for (index, provider) in snapshot.providers.iter().enumerate() {
                let id = provider.id.clone(); let visible = provider.visible;
                body = body.child(theme::button(("p4-provider", index), format!("{} [{}] · {} · {}", provider.name, provider.id,
                    provider.configuration_label(), if visible { "显示" } else { "隐藏" }), self.palette)
                    .on_click(cx.listener(move |this, _, _, cx| this.request("setProviderVisible", json!({"provider":id,"visible":!visible}), cx))));
            }
            body = body.child(div().text_size(px(14.)).child("子代理默认 · 下一批生效，选择即保存"));
            if snapshot.subagent_models_availability != "available" { body = body.child("子模型目录 unavailable · 已保存默认值保留"); }
            // Independent unfiltered catalog, including hidden providers.
            let mut submodels = vec![Choice { label: "明确继承父模型".into(), value: Value::Null }];
            for model in &snapshot.subagent_models {
                if !submodels.iter().any(|choice| choice.value["provider"] == model.provider && choice.value["id"] == model.id) {
                    submodels.push(Choice { label: format!("{}/{}", model.provider, model.id), value: json!({"provider":model.provider,"id":model.id}) });
                }
            }
            let title = snapshot.subagents.default_model.as_ref().map(|m| format!("子模型：{}/{}", m.provider, m.id)).unwrap_or_else(|| "子模型：继承父模型".into());
            body = body.child(self.picker(Picker::Submodel, "p4-submodel", title, submodels, self.state.scope().active, cx));
            let mut levels = vec![Choice { label: "明确继承父思考等级".into(), value: Value::Null }];
            for level in ["off", "minimal", "low", "medium", "high", "xhigh", "max"] { levels.push(Choice { label: level.into(), value: json!(level) }); }
            body = body.child(self.picker(Picker::Subthinking, "p4-subthinking", format!("子代理思考：{}", snapshot.subagents.default_thinking_level.as_deref().unwrap_or("继承父级")), levels, self.state.scope().active, cx));
        }
        body.child(div().text_size(px(12.)).text_color(rgb(c.muted)).child("提供商认证使用独立全局面板；缺真实认证或系统外链端口时显示 unsupported"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command_fixture() -> Snapshot {
        serde_json::from_value(json!({
            "availability":"available","backendId":"actual-backend","models":[],"providers":[],
            "catalogAvailability":"unavailable","providersAvailability":"unavailable","subagentModelsAvailability":"unavailable",
            "pagination":{"snapshotId":"owned-page","provider":"exact-provider","providerOffset":2,"providerTotal":4,"modelOffset":4,"modelTotal":10,"catalogModelTotal":10,"pageSize":2},
            "thinkingLevels":["off","high"],"selected":null,"thinking":"off",
            "subagents":{"defaultModel":null,"defaultThinkingLevel":null},"subagentModels":[]
        })).unwrap()
    }
    #[test]
    fn command_uses_owned_cursor_and_actual_backend_without_guessing_unseen_models() {
        let snapshot = command_fixture();
        let (operation, args) = command_args(&snapshot, "models", "exact-provider/family/model").unwrap();
        assert_eq!(operation, "resolveCommand");
        assert_eq!(args, json!({"snapshotId":"owned-page","provider":"exact-provider","providerOffset":2,"modelOffset":4,
            "backendId":"actual-backend","kind":"models","arg":"exact-provider/family/model"}));
        // No local first-row fallback, provider/id rewriting or transport input.
        assert!(args.get("transport").is_none());
        assert!(command_args(&snapshot, "thinking", "high").is_some());
        for level in ["HIGH", "default", "", " high"] { assert!(command_args(&snapshot, "thinking", level).is_none()); }
    }
    #[test]
    fn cold_catalog_commands_stay_unapplied_and_do_not_change_subagent_defaults() {
        let mut snapshot = command_fixture();
        snapshot.availability = "unavailable".into(); snapshot.backend_id = None;
        assert!(command_args(&snapshot, "models", "exact-provider/model").is_none());
        assert!(command_args(&snapshot, "thinking", "high").is_none());
        assert!(snapshot.subagents.default_model.is_none());
    }
    #[test]
    fn reads_cold_catalogue_with_distinct_provider_id_name_and_api_without_backend() {
        let snapshot: Snapshot = serde_json::from_value(json!({
            "availability":"unavailable", "backendId":null, "models":[],
            "providersAvailability":"available", "subagentModelsAvailability":"available", "catalogAvailability":"available",
            "pagination":{"snapshotId":"snapshot-a","provider":null,"providerOffset":0,"providerTotal":1,"modelOffset":0,"modelTotal":1,"catalogModelTotal":1,"pageSize":2},
            "providers":[{"id":"provider-id","name":"Display name","visible":true,"configured":"unknown"}],
            "catalog":{"source":"fixed-sdk-builtin-and-models-json","models":[{
                "provider":"provider-id","id":"exact-model","name":"Model label","api":"physical-api","transport":"physical-api",
                "contextWindow":32000,"maxTokens":4096,"cost":{"input":1,"output":2,"cacheRead":0,"cacheWrite":0}
            }]},
            "thinkingLevels":[],"selected":null,"thinking":null,
            "subagents":{"defaultModel":null,"defaultThinkingLevel":null},"subagentModels":[]
        })).unwrap();
        assert!(snapshot.backend_id.is_none());
        let catalog = snapshot.catalog.unwrap();
        assert_eq!(catalog.models[0].provider, "provider-id");
        assert_eq!(catalog.models[0].name, "Model label");
        assert_eq!(catalog.models[0].api, "physical-api");
    }

    #[test]
    fn keeps_unknown_provider_configuration_and_missing_catalogue_explicit() {
        let snapshot: Snapshot = serde_json::from_value(json!({
            "availability":"unavailable", "backendId":null, "models":[],
            "providersAvailability":"available", "subagentModelsAvailability":"unavailable", "catalogAvailability":"unavailable",
            "pagination":{"snapshotId":"snapshot-a","provider":null,"providerOffset":0,"providerTotal":1,"modelOffset":0,"modelTotal":0,"catalogModelTotal":0,"pageSize":2},
            "providers":[{"id":"fixture","name":"fixture","visible":false,"configured":"unknown"}],
            "thinkingLevels":[], "selected":null, "thinking":null,
            "subagents":{"defaultModel":{"provider":"saved","id":"exact"},"defaultThinkingLevel":null},
            "subagentModels":[]
        })).unwrap();
        assert_eq!(snapshot.providers[0].configuration_label(), "配置状态未知");
        assert_eq!(snapshot.subagent_models_availability, "unavailable");
        assert_eq!(snapshot.subagents.default_model.unwrap().id, "exact");
    }
}
