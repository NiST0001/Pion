//! Public custom-provider configuration. Secrets stay in the mounted auth owner.
use super::*;
use gpui::Div;

const APIS: [(&str, &str); 4] = [
    ("openai-completions", "OpenAI Chat Completions"),
    ("openai-responses", "OpenAI Responses"),
    ("anthropic-messages", "Anthropic Messages"),
    ("google-generative-ai", "Google Generative AI"),
];
const FIELDS: [(&str, &str); 5] = [
    ("提供商 ID", "my-provider"), ("Base URL", "https://api.example.com/v1"),
    ("模型 ID（逗号或换行分隔）", ""), ("上下文窗口", "128000"), ("最大输出", "8192"),
];
pub(super) struct ProviderForm {
    inputs: [Entity<InputState>; 5],
    _subscriptions: Vec<Subscription>,
    api: usize, reasoning: bool, image_input: bool, auth_header: bool,
}
impl ProviderForm {
    fn new(window: &mut Window, cx: &mut Context<ModelsPanel>) -> Self {
        let inputs = std::array::from_fn(|i| cx.new(|cx| {
            let mut state = InputState::new(window, cx).default_value(FIELDS[i].1);
            state.set_accessibility(InputAccessibility::new(Some(Role::TextInput)).with_label(Some(FIELDS[i].0.into())));
            state
        }));
        let subscriptions = inputs.iter().map(|input| cx.subscribe(input, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) { cx.notify(); }
        })).collect();
        Self { inputs, _subscriptions: subscriptions, api: 0, reasoning: false, image_input: false, auth_header: true }
    }
    pub(super) fn composing(&self, window: &mut Window, cx: &mut Context<ModelsPanel>) -> bool {
        self.inputs.iter().any(|input| input.focus_handle(cx).is_focused(window)
            && input.update(cx, |state, cx| state.marked_text_range(window, cx).is_some()))
    }
    fn args(&self, cx: &Context<ModelsPanel>) -> Option<Value> {
        let values: [String; 5] = std::array::from_fn(|i| self.inputs[i].read(cx).value().trim().to_string());
        let provider = &values[0];
        if !identity(provider) { return None; }
        let url = &values[1];
        if !url::Url::parse(url).is_ok_and(|url| url.has_host() && matches!(url.scheme(), "http" | "https")) { return None; }
        let ids: Vec<_> = values[2].split([',', '\n']).map(str::trim).filter(|id| !id.is_empty()).collect();
        if ids.is_empty() || ids.iter().any(|id| !identity(id)) { return None; }
        let context = parse_limit(&values[3], 1, MAX_NUMBER)?;
        let max = parse_limit(&values[4], 1, MAX_NUMBER)?;
        Some(json!({"providerId":provider,"baseUrl":url,"api":APIS[self.api].0,"modelIds":ids,
            "contextWindow":context,"maxTokens":max,"reasoning":self.reasoning,"imageInput":self.image_input,"authHeader":self.auth_header}))
    }
}
impl ModelsPanel {
    pub(super) fn render_provider_form(&mut self, mut body: Div, editable: bool, _window: &mut Window, cx: &mut Context<Self>) -> Div {
        if self.provider_form.is_none() {
            return body.child(controls::button("models-add-provider", "添加自定义提供商", self.palette).disabled(!editable)
                .on_click(cx.listener(|this, _, window, cx| { this.provider_form = Some(ProviderForm::new(window, cx)); cx.notify(); })));
        }
        let form = self.provider_form.as_ref().unwrap();
        let mut card = panel_style::settings_card("自定义提供商", "仅保存公开模型配置。API key 请在添加成功后通过上方提供商认证卡的专用密钥输入提交。", self.palette, cx);
        for (i, (label, _)) in FIELDS.iter().enumerate() {
            card = card.child(panel_style::settings_row(label, "", self.palette).child(panel_style::input(&form.inputs[i], self.palette, cx)));
        }
        for (index, (_, label)) in APIS.iter().enumerate() {
            let selected = form.api == index;
            card = card.child(controls::button(("models-provider-api", index), format!("{} {label}", if selected { "●" } else { "○" }), self.palette).disabled(!editable)
                .on_click(cx.listener(move |this, _, _, cx| { if let Some(form) = &mut this.provider_form { form.api = index; cx.notify(); } })));
        }
        for (index, label, checked) in [(0, "推理能力", form.reasoning), (1, "图片输入", form.image_input), (2, "Auth Header", form.auth_header)] {
            card = card.child(controls::button(("models-provider-option", index as usize), format!("{} {label}", if checked { "✓" } else { "○" }), self.palette).disabled(!editable)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(form) = &mut this.provider_form {
                        match index { 0 => form.reasoning = !form.reasoning, 1 => form.image_input = !form.image_input, _ => form.auth_header = !form.auth_header }
                        cx.notify();
                    }
                })));
        }
        let valid = form.args(cx).is_some();
        card = card.child(controls::button("models-provider-save", "添加提供商", self.palette).disabled(!editable || !valid)
            .on_click(cx.listener(|this, _, _, cx| {
                if let Some(args) = this.provider_form.as_ref().and_then(|form| form.args(cx)) { this.request("addProvider", args, cx); }
            })))
            .child(controls::button("models-provider-cancel", "收起表单", self.palette).disabled(!editable)
                .on_click(cx.listener(|this, _, _, cx| { this.provider_form = None; cx.notify(); })));
        body = body.child(card);
        body
    }
}
