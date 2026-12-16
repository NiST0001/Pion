//! The local directory has its own read lane so an offline LM Studio never
//! holds the profile editor, navigation or SDK choices busy.
use super::*;
use pion_native_dev::business_wire::PanelReadQueue;

#[cfg(all(test, target_os = "linux"))]
#[path = "model_tests.rs"]
mod tests;

pub(super) const CHAT_PORT: u16 = 1234;

fn provider_name(v: &Value) -> Option<&str> {
    match v["provider"].as_str()? {
        "pion-lmstudio-local" => Some("LM Studio · 本机"),
        id => Some(id),
    }
}

fn model_name(v: &Value) -> String {
    format!("{} / {}", provider_name(v).unwrap_or_default(), label(&v["id"]))
}

pub(super) struct ModelDirectory {
    pub(super) wire: BusinessPanelState,
    reads: PanelReadQueue,
    flight: Option<(u64, u16)>,
    pub(super) sdk: Vec<Value>,
    pub(super) providers: embeddings::EmbeddingCatalog,
    local: Vec<Value>,
    explicit: Rc<[PickerChoice<Value>]>,
    inherited: Rc<[PickerChoice<Value>]>,
    pub(super) embeddings: Vec<Value>,
    pub(super) catalog_error: Option<String>,
    chat_error: Option<String>,
    embedding_error: Option<String>,
}

impl ModelDirectory {
    pub(super) fn new(tickets: Rc<Cell<u64>>) -> Self {
        Self { wire: BusinessPanelState::new("bots", tickets), reads: PanelReadQueue::new(), flight: None,
            sdk: vec![], providers: embeddings::EmbeddingCatalog::new(&[]), local: vec![], explicit: Rc::from([]), inherited: Rc::from([]), embeddings: vec![],
            catalog_error: None, chat_error: None, embedding_error: None }
    }
    pub(super) fn close_profile(&mut self) {
        self.wire.set_scope(BusinessScope { active: false, ..self.wire.scope().clone() });
        self.reads.retire();
        self.local.clear();
        self.embeddings.clear();
        self.chat_error = None;
        self.embedding_error = None;
    }
    fn pump(&mut self, cx: &mut Context<BotPanel>) {
        if let Some(request) = self.reads.next(&mut self.wire) {
            self.flight = Some((request.ticket, request.params["args"]["port"].as_u64().unwrap() as u16));
            cx.emit(request);
        }
        cx.notify();
    }
    fn refresh(&mut self, port: u16, cx: &mut Context<BotPanel>) {
        self.reads.restart([("local", json!({"port":port}))]);
        self.pump(cx);
    }
    pub(super) fn owner_closed(&mut self, epoch: u64) {
        self.wire.owner_closed(epoch);
        if !self.wire.busy() { self.flight = None; self.reads.settled(); }
    }
    pub(super) fn rejected(&mut self, ticket: u64, cx: &mut Context<BotPanel>) -> bool {
        let Some((pending, port)) = self.flight else { return false; };
        if pending != ticket { return false; }
        self.wire.rejected(ticket);
        self.flight = None;
        if self.reads.settled() {
            let status = if port == CHAT_PORT { &mut self.chat_error } else { &mut self.embedding_error };
            *status = Some("LM Studio 目录读取未提交，请刷新。".into());
        }
        self.pump(cx);
        true
    }
}

impl BotPanel {
    fn embedding_port(&self, cx: &gpui::App) -> Option<u16> {
        if let Some(Field::Line(input)) = self.fields.get("/port") {
            input.read(cx).value().trim().parse().ok()
        } else { self.form["port"].as_u64().map(|v| v as u16) }
    }
    pub(super) fn sync_local_models(&mut self, cx: &mut Context<Self>) {
        if self.page != Page::Profile || !self.wire.scope().active {
            self.models.close_profile();
            return;
        }
        self.models.wire.set_scope(self.wire.scope().clone());
        let port = self.form["embedding"]["port"].as_u64().map(|p| p as u16);
        let ports = std::iter::once(CHAT_PORT).chain(port.filter(|p| *p != CHAT_PORT));
        self.models.reads.restart(ports.map(|port| ("local", json!({"port":port}))));
        self.models.pump(cx);
        self.rebuild_choices();
    }
    pub(super) fn receive_local(&mut self, response: &Response, cx: &mut Context<Self>) -> bool {
        let Some(reply) = self.models.wire.receive(response) else { return false; };
        let (_, port) = self.models.flight.take().unwrap();
        if self.models.reads.settled() && reply.current {
            let data = reply.payload;
            let error = if reply.error || data["error"].is_string() {
                Some(format!("LM Studio（{port}）：{}", data["error"].as_str().unwrap_or("读取失败")))
            } else { None };
            if self.embedding_port(cx) == Some(port) {
                self.models.embeddings = rows(&data["embeddings"]).to_vec();
                self.models.embedding_error = error.clone().or_else(|| self.models.embeddings.is_empty()
                    .then(|| "LM Studio 未返回嵌入模型".into()));
            }
            if port == CHAT_PORT {
                self.models.local = rows(&data["models"]).to_vec();
                self.models.chat_error = error.or_else(|| self.models.local.is_empty().then(|| {
                    if data["chatHidden"] == true { "请在设置 → 提供商中显示 LM Studio".into() }
                    else { "请先在 LM Studio 中加载聊天模型".into() }
                }));
                self.rebuild_choices();
            }
        }
        self.models.pump(cx);
        true
    }
    pub(super) fn rebuild_choices(&mut self) {
        let models = &mut self.models;
        let choices = models.local.iter().chain(&models.sdk);
        if !models.inherited.is_empty() && models.explicit.iter().map(|c| &c.value).eq(choices.clone()) { return; }
        let explicit: Rc<[_]> = choices.map(|v| PickerChoice { label: label(&v["id"]).to_owned(), value: v.clone() }).collect();
        let inherit = PickerChoice { label: "沿用主模型".into(), value: Value::Null };
        models.inherited = std::iter::once(inherit).chain(explicit.iter().map(|m|
            PickerChoice { label: m.label.clone(), value: m.value.clone() })).collect();
        models.explicit = explicit;
        models.providers = embeddings::EmbeddingCatalog::new(&models.sdk);
        self.picker.choices_changed();
    }
    pub(super) fn refresh_button(&self, embedding: bool, window: &mut Window, cx: &mut Context<Self>) -> style::Projected<gpui_base::Button> {
        let (id, title, error) = if embedding {
            ("scan-embedding", "刷新 LM Studio 嵌入模型", &self.models.embedding_error)
        } else { ("scan-local", "刷新 LM Studio 本机聊天模型", &self.models.chat_error) };
        let hint: gpui::SharedString = error.as_ref().map_or_else(|| title.into(), |e| format!("{title} · {e}").into());
        let p = self.palette;
        let enabled = self.ready() && self.models.reads.is_empty();
        style::action(id, "↻", enabled, self.wire.scope().epoch, p, window, cx)
            .size(px(36.)).px_0().flex_none().text_size(px(22.)).accessibility_label(hint.clone())
            .tooltip(move |_, cx| cx.new(|_| crate::controls::StatusHint(hint.clone(), p == NativePalette::Contrast)).into())
            .on_click(cx.listener(move |panel, _, _, cx| {
                if !panel.ready() || !panel.models.reads.is_empty() { return; }
                panel.picker.retire();
                let port = if embedding { panel.embedding_port(cx) } else { Some(CHAT_PORT) };
                if let Some(port) = port {
                    panel.error = None;
                    panel.models.refresh(port, cx);
                } else {
                    panel.error = Some("请输入端口号。".into());
                    cx.notify();
                }
                cx.stop_propagation();
            }))
    }
    pub(super) fn pick(&mut self, path: &'static str, title: &str, model: bool, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let v = self.form.pointer(path).unwrap_or(&Value::Null);
        let required = path == "/model" || (path == "/settings/memoryProfile/model" && self.form["settings"]["mode"] == "direct");
        let (text, choices) = if matches!(path, embeddings::SOURCE | embeddings::MODEL) {
            self.models.providers.choices(path, &self.form)
        } else {
            let text = if v.is_object() { model_name(v) } else if v.is_string() { label(v).into() }
                else if required { "选择模型".into() } else if model { "沿用主模型".into() } else { "默认".into() };
            let choices = if model {
                if required { self.models.explicit.clone() } else { self.models.inherited.clone() }
            } else {
                let mut levels = vec![PickerChoice { label: "默认".into(), value: Value::Null }];
                levels.extend(["off", "minimal", "low", "medium", "high", "xhigh", "max"].map(|s| PickerChoice { label: s.into(), value: json!(s) }));
                levels.into()
            };
            (text, choices)
        };
        let enabled = self.ready();
        let focus = self.focus.entry(path).or_insert_with(|| cx.focus_handle());
        let selection = (!required || !v.is_null()).then_some(v);
        let trigger = self.picker.render_with_selection(PickerView { kind: path, id: path, title: text, choices,
            enabled, focus, palette: self.palette, group: provider_name }, model.then_some("搜索模型或提供商"), Some(selection),
            |p: &mut Self| p.ready().then_some(&mut p.picker), |_| {},
            move |p, value, cx| {
                p.select_profile_value(path, value);
                p.picker.retire();
                cx.notify();
            }, window, cx);
        let row = style::settings_row(title, "", self.palette);
        if path == "/model" {
            row.child(div().min_w_0().max_w_full().flex().items_center().gap_2()
                .child(trigger).child(self.refresh_button(false, window, cx)))
                .when_some(self.models.catalog_error.as_deref(), |d, error| d.child(style::settings_hint(error, self.palette)))
        } else { row.child(trigger) }
    }
}
