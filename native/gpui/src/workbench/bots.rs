//! The dock panes share controls and the host's business transport. Bot
//! conversation selection goes back to Root, never to a second chat client.
use pion_native_dev::scroll::SmoothViewport;
use std::{cell::Cell, collections::BTreeMap, rc::Rc};
use gpui::{ClickEvent, Context, Div, ElementId, Entity, EventEmitter, FocusHandle, ScrollHandle, Window, div, prelude::*, px};
use gpui_base::{Button, input::{InputState, Textarea, TextareaState}};
use pion_native_dev::{agent_wire::Response, business_wire::{BusinessPanelState, BusinessRequest, BusinessScope},
    conversation_state::ConversationTarget, p4_models::panel_style::{self as style, PanelPicker, PickerChoice, PickerView}, theme::NativePalette};
use serde_json::{Value, json};

#[derive(Clone)]
pub(crate) struct BotOpen { pub id: String, pub target: ConversationTarget, pub name: String }
pub(crate) struct ShowBotPage;
#[derive(Clone, Copy, PartialEq)]
enum Page { List, Profile, Memories, Status, Fact }
enum Field { Line(Entity<InputState>), Body(Entity<TextareaState>) }

pub(crate) struct BotPanel {
    wire: BusinessPanelState,
    follow_page: Option<Page>,
    enabled: bool,
    palette: NativePalette,
    scroll: ScrollHandle,
    page: Page,
    bots: Rc<[Value]>,
    models: models::ModelDirectory,
    plugins: Vec<Value>,
    projects: Vec<Value>,
    saved_projects: Value,
    template: Value,
    default_directory: String,
    create_directory: Option<String>,
    selected: Value,
    form: Value,
    facts: Value,
    fields: BTreeMap<&'static str, Field>,
    picker: PanelPicker<&'static str>,
    focus: BTreeMap<&'static str, FocusHandle>,
    error: Option<String>,
    status_read: Option<std::time::Instant>,
    agent_folds: BTreeMap<String, pion_ui::animation::Disclosure>,
    fold_frame: Option<std::time::Instant>,
    refresh: bool,
}
impl EventEmitter<BusinessRequest> for BotPanel {}
impl EventEmitter<BotOpen> for BotPanel {}
impl EventEmitter<ShowBotPage> for BotPanel {}

fn label(v: &Value) -> &str { v.as_str().unwrap_or_default() }
fn rows(v: &Value) -> &[Value] { v.as_array().map(Vec::as_slice).unwrap_or_default() }

impl BotPanel {
    pub fn new(tickets: Rc<Cell<u64>>, memory: bool) -> Self {
        Self { wire: BusinessPanelState::new("bots", tickets.clone()), follow_page: memory.then_some(Page::Memories), enabled: true, palette: NativePalette::default(),
            scroll: ScrollHandle::new(), page: Page::List, bots: Rc::from([]), models: models::ModelDirectory::new(tickets), plugins: vec![], projects: vec![],
            saved_projects: Value::Null, template: Value::Null, default_directory: String::new(), create_directory: None,
            selected: Value::Null, form: Value::Null, facts: Value::Null, fields: Default::default(),
            picker: Default::default(), focus: Default::default(), error: None, status_read: None, agent_folds: BTreeMap::new(), fold_frame: None, refresh: false }
    }
    pub fn set_palette(&mut self, palette: NativePalette, cx: &mut Context<Self>) { self.palette = palette; cx.notify(); }
    pub fn set_input_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.enabled = enabled;
        if !enabled { self.picker.retire(); }
        cx.notify();
    }
    pub(crate) fn follow_bot(&mut self, bot: Option<&BotOpen>, cx: &mut Context<Self>) {
        if self.selected["botId"].as_str() == bot.map(|b| b.id.as_str()) { return; }
        let scope = self.wire.scope().clone();
        self.wire.set_scope(BusinessScope { active: false, ..scope.clone() });
        self.selected = bot.map_or(Value::Null, |b| json!({"botId":b.id,"name":b.name}));
        self.facts = Value::Null;
        self.status_read = None;
        self.agent_folds.clear();
        self.fold_frame = None;
        self.show(bot.and(self.follow_page).unwrap_or(Page::List), Value::Null);
        self.set_scope(scope, cx);
        cx.notify();
    }
    pub fn set_scope(&mut self, scope: BusinessScope, cx: &mut Context<Self>) {
        if self.wire.scope() == &scope { return; }
        self.refresh = scope.active && self.page != Page::Fact;
        self.picker.retire();
        self.wire.set_scope(scope);
        self.refresh_pending(cx);
        self.sync_local_models(cx);
        cx.notify();
    }
    pub(crate) fn provider_visibility_changed(&mut self, cx: &mut Context<Self>) {
        if !self.wire.scope().active { return; }
        self.refresh = true;
        self.refresh_pending(cx);
        self.sync_local_models(cx);
    }
    fn refresh_pending(&mut self, cx: &mut Context<Self>) {
        if self.refresh && !self.wire.busy() {
            self.refresh = false;
            if self.page == Page::Memories { self.read_page(self.offset(), cx); }
            else if self.page == Page::Status { self.read_status(cx); }
            else if self.follow_page.is_none() { self.send("list", json!({}), cx); }
        }
    }
    fn send(&mut self, op: &str, args: Value, cx: &mut Context<Self>) {
        if let Some(request) = self.wire.request(op, args) { self.error = None; cx.emit(request); cx.notify(); }
    }
    fn offset(&self) -> u64 { self.facts["offset"].as_u64().unwrap_or(0) }
    fn read_page(&mut self, offset: u64, cx: &mut Context<Self>) {
        self.send("memory", json!({"botId":self.selected["botId"], "offset":offset, "query":self.facts["query"]}), cx);
    }
    fn show(&mut self, page: Page, form: Value) {
        self.picker.retire();
        self.fields.clear();
        self.create_directory = None;
        self.plugins.clear();
        self.projects.clear();
        self.saved_projects = form["projects"].clone();
        self.models.close_profile();
        self.form = if page == Page::Memories { json!({"query": self.facts["query"]}) } else { form };
        if page == Page::Profile { self.init_embedding(); }
        self.page = page;
        self.error = None;
        self.scroll.set_offset(Default::default());
    }
    pub(crate) fn chat_name(&self, id: &str) -> Option<&str> {
        if self.page != Page::List { return None; }
        self.bots.iter().find(|bot| bot["botId"] == id && bot["status"] == "active").map(|bot| label(&bot["name"]))
    }
    pub(crate) fn configure(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.ready() { self.send("read", json!({"botId":id}), cx); }
    }
    pub(crate) fn open_failed(&mut self, message: &str, cx: &mut Context<Self>) {
        self.error = Some(message.into());
        cx.notify();
    }
    fn edit_profile(&mut self, form: Value, cx: &mut Context<Self>) {
        self.show(Page::Profile, form);
        self.sync_local_models(cx);
        cx.emit(ShowBotPage);
    }
    pub fn can_dispatch(&self, request: &BusinessRequest) -> bool {
        self.wire.can_dispatch(request) || self.models.wire.can_dispatch(request)
    }
    pub fn owner_closed(&mut self, epoch: u64, cx: &mut Context<Self>) {
        self.wire.owner_closed(epoch);
        self.models.owner_closed(epoch);
        cx.notify();
    }
    pub fn rejected(&mut self, ticket: u64, cx: &mut Context<Self>) {
        if self.models.rejected(ticket, cx) { return; }
        self.wire.rejected(ticket);
        self.error = Some("操作未提交，请重试。".into());
        self.refresh_pending(cx);
        cx.notify();
    }
    pub fn receive(&mut self, response: &Response, cx: &mut Context<Self>) {
        if self.receive_local(response, cx) { return; }
        let Some(reply) = self.wire.receive(response) else { return; };
        let mut data = reply.payload;
        if !reply.current { self.refresh_pending(cx); cx.notify(); return; }
        if reply.error || data["error"].is_string() {
            self.error = Some(data["error"].as_str().unwrap_or("智能体操作失败").to_owned());
        } else {
            match reply.operation.as_str() {
                "open" => {
                    self.show(Page::List, Value::Null);
                    cx.emit(BotOpen { id: label(&self.selected["botId"]).into(), name: label(&data["name"]).into(),
                        target: ConversationTarget { cwd: label(&data["cwd"]).into(),
                            session_id: data["sessionId"].as_str().map(str::to_owned),
                            session_path: data["sessionPath"].as_str().map(str::to_owned) } });
                }
                "projects" => {
                    self.projects = rows(&data["items"]).to_vec();
                    if self.projects.is_empty() { self.error = Some("暂无已登记项目。".into()); }
                }
                "plugins" => {
                    self.plugins = rows(&data["items"]).to_vec();
                    self.form["pluginIds"] = data["pluginIds"].take();
                }
                "read" => self.edit_profile(data["bot"].take(), cx),
                "status" => self.facts = data,
                "memory" | "update" | "remember" | "forget" => {
                    self.facts = data;
                    self.show(Page::Memories, Value::Null);
                }
                "detail" => self.show(Page::Fact, data["item"].take()),
                _ => {
                    self.bots = rows(&data["items"]).into();
                    if reply.operation == "list" {
                        self.template = data["draft"].take();
                        self.default_directory = label(&data["defaultDirectory"]).to_owned();
                        self.models.catalog_error = data["modelError"].as_str().map(str::to_owned);
                        self.models.sdk = rows(&data["models"]).to_vec();
                        self.rebuild_choices();
                    }
                    if reply.operation != "list" || self.page != Page::Profile {
                        self.show(Page::List, Value::Null);
                    }
                }
            }
        }
        self.refresh_pending(cx);
        cx.notify();
    }
    fn ready(&self) -> bool { self.enabled && self.wire.scope().active && !self.wire.busy() }
    fn action(&self, id: impl Into<ElementId>, title: impl Into<gpui::SharedString>, window: &mut Window, cx: &mut Context<Self>,
        f: impl Fn(&mut Self, &mut Context<Self>) + 'static) -> style::Projected<Button> {
        style::action(id, title, self.ready(), self.wire.scope().epoch, self.palette, window, cx)
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                if this.ready() { this.picker.retire(); f(this, cx); cx.stop_propagation(); cx.notify(); }
            }))
    }
    fn field(&mut self, path: &'static str, title: &str, body: bool, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let v = self.form.pointer(path).unwrap_or(&Value::Null);
        let initial = if v.is_number() { v.to_string() } else { label(v).to_owned() };
        let field = self.fields.entry(path).or_insert_with(|| if body {
            Field::Body(cx.new(|cx| pion_native_dev::scroll::textarea(window, cx).auto_grow(2, 8).submit_on_enter(false).default_value(initial)))
        } else { Field::Line(cx.new(|cx| InputState::new(window, cx).default_value(initial))) });
        let input = match field {
            Field::Line(state) => style::input(state, self.palette, cx),
            Field::Body(state) => style::raised(div().w_full().px_2().py_1().flex_none(), self.palette,
                self.palette.colors().surface, 8., cx).child(Textarea::new(state)),
        };
        div().flex().flex_col().gap_1().child(title.to_owned()).child(input)
    }
    fn submit(&mut self, cx: &mut Context<Self>) {
        let mut data = self.form.clone();
        for (path, field) in &self.fields {
            let Some(dest) = data.pointer_mut(path) else { continue; };
            let value = match field { Field::Line(s) => s.read(cx).value().to_string(), Field::Body(s) => s.read(cx).value().to_string() };
            *dest = match *path {
                "/port" => continue,
                "/settings/contextTurns" | "/settings/contextTokens" => match value.trim().parse::<u32>() {
                    Ok(n) if n > 0 => json!(n),
                    _ => { self.error = Some("近期对话轮数和 Token 预算请填写正整数。".into()); return; }
                },
                "/weight" | "/confidence" => match value.trim().parse::<u32>() {
                    Ok(n) => json!(n), Err(_) => { self.error = Some("权重和置信度请填写整数。".into()); return; }
                },
                _ => Value::String(value),
            };
        }
        if self.page == Page::Fact {
            data["botId"] = self.selected["botId"].clone();
            data["offset"] = json!(self.offset());
            data["query"] = self.facts["query"].clone();
            self.send(if data["id"].is_string() { "update" } else { "remember" }, data, cx);
        } else {
            if let Err(message) = embeddings::submit(&mut data) { self.error = Some(message.into()); return; }
            let op = if data["botId"].is_string() { "save" } else { "create" };
            if op == "save" {
                if data["soul"] == self.form["soul"] { data.as_object_mut().unwrap().remove("soul"); }
                if data["projects"] == self.saved_projects { data.as_object_mut().unwrap().remove("projects"); }
            }
            let mut args = json!({"botId":data["botId"], "draft":data});
            if op == "create" && let Some(directory) = &self.create_directory {
                args["directory"] = json!(directory);
            }
            self.send(op, args, cx);
        }
    }
    fn list(&self) -> Div {
        let body = div().size_full().flex().items_center().justify_center();
        let hint = if self.follow_page.is_some() { "请先在「智能体」中选择一个智能体" }
            else if !self.template.is_object() { return body; }
            else if self.bots.iter().any(|b| b["status"] == "active") { "从左侧选择智能体，继续对话" }
            else { "新建智能体，开始第一段对话" };
        body.child(style::settings_hint(hint, self.palette))
    }
    fn memories(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let offset = self.offset();
        let mut header = style::settings_header(label(&self.selected["name"]), "长期记忆", self.palette);
        if self.facts["cognitive"] == true {
            header = header.child(self.field("/query", "记忆关键词", false, window, cx))
                .child(style::actions().child(self.action("search-facts", "搜索", window, cx, |p,cx| {
                    let Some(Field::Line(query)) = p.fields.get("/query") else { return; };
                    let query = query.read(cx).value().to_string();
                    p.send("memory", json!({"botId": p.selected["botId"], "offset":0, "query":query}), cx);
                })).child(self.action("all-facts", "全部", window, cx, |p,cx|
                    p.send("memory", json!({"botId": p.selected["botId"], "offset":0}), cx))));
        }
        let mut actions = style::actions()
            .child(self.action("refresh", "刷新", window, cx, |p,cx| p.read_page(p.offset(),cx)))
            .when(self.facts["cognitive"] == true, |a| a.child(self.action("new-fact", "新增记忆", window, cx,
                |p,_| p.show(Page::Fact, json!({"content":"","weight":50,"confidence":100})))));
        if offset > 0 { actions = actions.child(self.action("prev", "上一页", window, cx, move |p,cx| p.read_page(offset.saturating_sub(20),cx))); }
        let items = rows(&self.facts["items"]);
        if self.facts["hasMore"] == true {
            let next = offset + items.len() as u64;
            actions = actions.child(self.action("next", "下一页", window, cx, move |p,cx| p.read_page(next,cx)));
        }
        let mut body = style::settings_page(self.palette).child(header.child(actions));
        for (i, item) in items.iter().enumerate() {
            let id = item["id"].clone();
            let detail = if item["weight"].is_number() { format!("权重 {} · 置信度 {}",item["weight"],item["confidence"]) }
                else { label(&item["factType"]).into() };
            let text = item["content"].as_str().unwrap_or_else(|| label(&item["summary"]));
            body = body.child(style::settings_surface(self.palette,cx).child(text.to_owned()).child(style::settings_row(&detail,"",self.palette)
                .child(self.action(("fact",i), "详情", window, cx, move |p,cx| p.send("detail", json!({"botId":p.selected["botId"],"id":id}),cx)))));
        }
        body
    }
    fn fact_form(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut card = style::settings_card("记忆", "", self.palette, cx);
        if let Some(kind) = self.form["factType"].as_str() {
            let scope = &self.form["applicability"];
            let range = if scope["kind"] == "general" { "通用".to_owned() }
                else { format!("工作区 {}", label(&scope["workspaceBindingId"])) };
            card = card.child(style::settings_row(kind, &range, self.palette));
            let tags = rows(&self.form["tags"]).iter().map(label).collect::<Vec<_>>().join(" · ");
            if !tags.is_empty() { card = card.child(style::settings_row("标签", &tags, self.palette)); }
            if let Some(context) = self.form["context"].as_str().filter(|v| !v.is_empty()) {
                card = card.child(context.to_owned());
            }
            for source in rows(&self.form["sources"]) {
                card = card.child(style::settings_row("来源文档", label(&source["documentId"]), self.palette));
            }
        }
        card = if self.form["factType"] == "observation" { card.child(label(&self.form["content"]).to_owned()) }
            else { card.child(self.field("/content", "内容", true, window, cx)) };
        if self.facts["cognitive"] == true {
            card = card.child(self.field("/weight", "权重（0–100）", false, window, cx))
                .child(self.field("/confidence", "置信度（0–100）", false, window, cx));
        }
        let mut actions = style::actions().child(self.action("back", "返回", window, cx, |p,_| p.show(Page::Memories,Value::Null)))
            .when(self.form["factType"] != "observation", |a| a.child(self.action("save-fact", "保存", window, cx, Self::submit)));
        if self.form["id"].is_string() {
            actions = actions.child(self.action("forget", "遗忘", window, cx, |p,cx| p.send("forget",
                json!({"botId":p.selected["botId"],"id":p.form["id"],"etag":p.form["etag"],"offset":p.offset(),"query":p.facts["query"]}),cx)));
        }
        style::settings_page(self.palette).child(card.child(actions))
    }
}

#[path = "bots/embeddings.rs"]
mod embeddings;
#[path = "bots/models.rs"]
mod models;
#[path = "bots/profile.rs"]
mod profile;
#[path = "bots/status.rs"]
mod status;
#[path = "bots/sidebar.rs"]
mod sidebar;
pub(crate) use sidebar::bot_card;
impl Render for BotPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut body = match self.page {
            Page::List => self.list(), Page::Profile => self.profile(window,cx),
            Page::Status => self.status(window, cx),
            Page::Memories => self.memories(window,cx), Page::Fact => self.fact_form(window,cx),
        };
        if self.page == Page::List { return body.into_any_element(); }
        if let Some(error) = &self.error { body = body.child(error.clone()); }
        div().id(match self.page { Page::Status => "bot-status-scroll", Page::Memories | Page::Fact => "bot-memory-scroll", _ => "bot-profiles-scroll" }).size_full().flex().flex_col()
            .smooth_y(window, cx, Some(&self.scroll)).child(style::scroll_body(px(0.), body)).into_any_element()
    }
}
