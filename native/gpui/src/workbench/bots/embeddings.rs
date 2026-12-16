//! Registered IDs come from the same visible catalog as the other Bot pickers.
//! Providers may expose more embedding IDs than their chat-model directory lists.
use super::*;

pub(super) const SOURCE: &str = "/embeddingProvider";
pub(super) const MODEL: &str = "/embeddingModel";
const CUSTOM: &str = "/embeddingCustom";
const WIDTH: &str = "/embeddingWidth";
const LOCAL: &str = "LM Studio · 本机";
const MANUAL: &str = "手动输入模型 ID";
type Choices = Rc<[PickerChoice<Value>]>;

pub(super) struct EmbeddingCatalog {
    sources: Choices,
    models: BTreeMap<String, Choices>,
}

impl EmbeddingCatalog {
    pub(super) fn new(sdk: &[Value]) -> Self {
        let mut models = BTreeMap::<String, Vec<_>>::new();
        for row in sdk {
            let id = &row["id"];
            models.entry(label(&row["provider"]).to_owned()).or_default()
                .push(PickerChoice { label: label(id).to_owned(), value: id.clone() });
        }
        let sources = std::iter::once(PickerChoice { label: LOCAL.into(), value: Value::Null })
            .chain(models.keys().map(|id| PickerChoice { label: id.clone(), value: json!(id) })).collect();
        let models = models.into_iter().map(|(provider, mut choices)| {
            choices.insert(0, Self::manual());
            (provider, choices.into())
        }).collect();
        Self { sources, models }
    }

    fn manual() -> PickerChoice<Value> { PickerChoice { label: MANUAL.into(), value: Value::Null } }

    pub(super) fn choices(&self, path: &str, form: &Value) -> (String, Choices) {
        let value = form.pointer(path).and_then(Value::as_str);
        if path == SOURCE { return (value.unwrap_or(LOCAL).into(), self.sources.clone()); }
        let choices = self.models.get(label(&form["embeddingProvider"])).cloned()
            .unwrap_or_else(|| Rc::from([Self::manual()]));
        (value.unwrap_or(MANUAL).into(), choices)
    }
}

impl BotPanel {
    pub(super) fn init_embedding(&mut self) {
        let saved = &self.form["embedding"];
        let provider = saved["provider"].clone();
        let identifier = saved["identifier"].clone();
        let width = saved["dimensions"].as_u64();
        let port = saved["port"].as_u64().unwrap_or(u64::from(models::CHAT_PORT));
        self.form["port"] = json!(port);
        self.form["embeddingProvider"] = provider.clone();
        self.form["embeddingModel"] = Value::Null;
        self.form["embeddingCustom"] = json!("");
        self.form["embeddingWidth"] = json!("");
        if let Some(source) = provider.as_str() {
            self.form["embedding"] = Value::Null;
            if self.models.providers.models.get(source).is_some_and(|choices| choices.iter().any(|c| c.value == identifier)) {
                self.form["embeddingModel"] = identifier.clone();
            }
            self.form["embeddingCustom"] = identifier;
            if let Some(n) = width { self.form["embeddingWidth"] = json!(n.to_string()); }
        }
    }

    pub(super) fn select_profile_value(&mut self, path: &'static str, value: Value) {
        if self.form.pointer(path) == Some(&value) { return; }
        if path == SOURCE {
            self.form["embeddingModel"] = Value::Null;
            self.form["embeddingCustom"] = json!("");
            self.fields.remove(CUSTOM);
        }
        if matches!(path, SOURCE | MODEL) {
            self.form["embeddingWidth"] = json!("");
            self.fields.remove(WIDTH);
        }
        *self.form.pointer_mut(path).unwrap() = value;
    }

    pub(super) fn provider_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut fields = div().flex().flex_col().gap_2()
            .child(style::settings_hint("仅选支持 OpenAI 兼容 /embeddings 的服务。检索和记忆文本将发送给所选提供商，可能收费。", self.palette))
            .child(self.pick(MODEL, "嵌入模型", true, window, cx));
        if self.form["embeddingModel"].is_null() {
            fields = fields.child(self.field(CUSTOM, "嵌入模型 ID", false, window, cx));
        }
        fields.child(self.field(WIDTH, "输出维度（可选，留空使用模型默认值）", false, window, cx))
    }
}

pub(super) fn submit(data: &mut Value) -> Result<(), &'static str> {
    let draft = data.as_object_mut().unwrap();
    draft.remove("port");
    let provider = draft.remove("embeddingProvider");
    let choice = draft.remove("embeddingModel");
    let custom = draft.remove("embeddingCustom");
    let width = draft.remove("embeddingWidth");
    if let Some(Value::String(provider)) = provider {
        let id = choice.as_ref().and_then(Value::as_str).or_else(|| custom.as_ref()?.as_str()).unwrap_or_default().trim();
        if id.is_empty() { return Err("请填写嵌入模型 ID"); }
        let mut selection = json!({"provider":provider,"identifier":id});
        if let Some(raw) = width.as_ref().and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
            let n = raw.parse::<u32>().ok().filter(|&n| n > 0).ok_or("输出维度请填写正整数或留空")?;
            selection["dimensions"] = json!(n);
        }
        data["embedding"] = selection;
    }
    Ok(())
}

#[test]
fn embedding_sources_keep_registered_custom_and_local_choices_separate() {
    let mut p = BotPanel::new(Default::default(), false);
    p.models.providers = EmbeddingCatalog::new(&[json!({"provider":"remote","id":"one"}),
        json!({"provider":"remote","id":"two"}),json!({"provider":"local","id":"one"})]);
    for mode in ["direct", "cognition"] {
        let mut draft = json!({"settings":{"mode":mode},"embedding":{"provider":"remote","identifier":"two","dimensions":1024}});
        p.show(Page::Profile, draft.clone());
        assert_eq!(p.models.providers.choices(SOURCE, &p.form).1.len(), 3);
        let (title, ids) = p.models.providers.choices(MODEL, &p.form);
        assert_eq!(title, "two");
        assert_eq!(ids.len(), 3);
        let mut submitted = p.form.clone();
        submit(&mut submitted).unwrap();
        assert_eq!(submitted, draft);
        p.select_profile_value(SOURCE, json!("local"));
        assert!(p.form["embeddingModel"].is_null());
        p.form["embeddingCustom"] = json!("  custom-v2 ");
        submitted = p.form.clone();
        submit(&mut submitted).unwrap();
        assert_eq!(submitted["embedding"], json!({"provider":"local","identifier":"custom-v2"}));
        draft["embedding"] = json!({"port":2345,"identifier":"original","modelRevision":"a"});
        p.show(Page::Profile, draft.clone());
        assert_eq!(p.form["port"], 2345);
        submit(&mut p.form).unwrap();
        assert_eq!(p.form, draft);
    }
}
