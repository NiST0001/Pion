//! Keep request collection next to the visible fields. Each service owns its image settings.
use super::*;

pub(in crate::creation) const CODEX_MODELS: &[(&str, &str)] = &[
    ("gpt-image-2", "gpt-image-2"),
    ("gpt-image-2.5-flare", "2.5 Flare · 实验"),
    ("gpt-image-2.5-sunburst", "2.5 Sunburst · 实验"),
];

fn parameter(title: &'static str, control: impl IntoElement) -> Div {
    style::actions().child(div().w(px(68.)).flex_none().child(title))
        .child(div().min_w_0().w(px(224.)).flex_grow(1.).flex().flex_col().child(control))
}

impl CreationPanel {
    pub(super) fn image_input(&self, cx: &App) -> Value {
        let form = &self.form["image"];
        let provider = &self.form["provider"];
        let mut input = json!({"kind":"image", "provider":provider, "prompt":self.value("image.prompt", cx),
            "assetIds":rows(&form["assetIds"]), "entities":rows(&form["entities"])});
        if provider == "codex" {
            input["model"] = self.form["codexModel"].clone();
            input["quality"] = self.form["quality"].clone();
            input["size"] = json!(self.value("image.size", cx).trim());
        } else {
            let service = label(provider);
            let state = &form[service];
            for key in ["model", "ratio", "resolution", "effort", "quality", "size"] {
                let field = format!("image.{service}.{key}");
                let value = if self.fields.contains_key(&field) { self.value(&field, cx) }
                    else { label(&state[key]).to_owned() };
                if !value.trim().is_empty() { input[key] = json!(value.trim()); }
            }
            if provider == providers::EVO {
                if state["options"].is_object() { input["options"] = state["options"].clone(); }
                let key = "image.evolink.seed";
                if self.fields.contains_key(key) {
                    let seed = self.value(key, cx);
                    let seed = seed.trim();
                    if !seed.is_empty() { input["seed"] = seed.parse::<i64>().map_or_else(|_| json!(seed), |v| json!(v)); }
                } else if state["seed"].is_number() { input["seed"] = state["seed"].clone(); }
            } else if state["spec"].is_object() {
                input["modelSpec"] = state["spec"].clone();
            }
        }
        input
    }

    pub(super) fn image_parameters(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let mut params = div().min_w_0().flex().flex_col().gap_3().child(studio::heading("生成参数"))
            .child(parameter("平台", self.directory_kinds("provider", providers::IMAGE, window, cx)));
        if self.form["provider"] == "codex" {
            let size = self.form["image"]["size"].as_str().unwrap_or("auto").to_owned();
            let model = label(&self.form["codexModel"]);
            let title = CODEX_MODELS.iter().find(|(id, _)| *id == model).map_or(model, |(_, name)| *name);
            let choices = CODEX_MODELS.iter().map(|&(id, name)| style::PickerChoice {
                value: id.to_owned(), label: name.to_owned(),
            }).collect();
            let model = self.studio_picker("image-model", title, choices, window, cx,
                |this, id| this.form["codexModel"] = json!(id));
            let quality = self.directory_kinds("quality", &[("auto", "自动"), ("low", "低"), ("medium", "中"), ("high", "高")], window, cx);
            let size = style::actions().child(div().min_w_0().w(px(112.)).flex_grow(1.)
                .child(self.line_input("image.size", &size, window, cx)))
                .child(studio::caption("auto 或 宽x高", p));
            params = params.child(parameter("模型", model)).child(parameter("质量", quality)).child(parameter("尺寸", size))
                .child(studio::caption("模型、尺寸和质量为请求值，实际模型版本未知。", p));
        } else {
            let provider = if self.form["provider"] == providers::EVO { providers::EVO } else { providers::JIMENG };
            let key = format!("image.{provider}.model");
            // Reopening a job restores the request, without persisting the entire catalog.
            let state = &self.form["image"][provider];
            if provider == providers::EVO && state["model"].is_string() && state["spec"].is_null() {
                let spec = self.catalog(provider).into_iter().flatten().find(|s| s["model"] == state["model"]).cloned();
                if let Some(spec) = spec { self.form["image"][provider]["spec"] = spec; }
            }
            let options = self.form["image"][provider].clone();
            let current = if self.fields.contains_key(&key) { self.value(&key, cx) } else { label(&options["model"]).to_owned() };
            params = params.child(self.catalog_bar(provider, &current, window, cx));
            if let Some(models) = self.family_catalog(provider) {
                let mut choices = style::actions();
                let mut any = false;
                for spec in models {
                    any = true;
                    let model = label(&spec["model"]);
                    let name = spec["name"].as_str().unwrap_or(model);
                    let choice = spec.clone();
                    let button = self.action(format!("image-model-{provider}-{model}"), name, window, cx,
                        move |this, _| {
                            let state = &mut this.form["image"][provider];
                            if state["spec"] == choice { return; }
                            let prefix = format!("image.{provider}.");
                            this.fields.retain(|k, _| !k.starts_with(&prefix));
                            *state = json!({"model":choice["model"], "spec":choice});
                        });
                    choices = choices.child(studio::active(button, current == model, p, window, cx));
                }
                params = if any { params.child(choices) } else { params.child(studio::caption("当前目录暂无图像模型。", p)) };
            }
            if provider == providers::JIMENG && !options["spec"].is_object() {
                params = params.child(parameter("模型 ID", self.line_input(&key, &current, window, cx)));
            } else if !current.is_empty() {
                params = params.child(studio::caption(&format!("已选 {current}"), p));
            }
            if provider == providers::JIMENG && options["spec"].is_object() {
                params = params.child(self.action("image-manual-model", "手填其他模型", window, cx, move |this, _| {
                    this.fields.retain(|k, _| !k.starts_with("image.jimeng-novel."));
                    this.form["image"][provider] = Value::Null;
                }));
            }
            let spec = &options["spec"];
            if provider == providers::EVO && !current.is_empty() && spec.is_null() {
                params = params.child(studio::caption("点「查看已适配模型」调整这份任务的选项。", p));
            }
            if spec.is_object() {
                params = params.child(self.model_options(spec, &options, "", window, cx));
                if let Some(max) = spec["references"]["max"].as_u64() {
                    let min = spec["references"]["min"].as_u64().unwrap_or(0);
                    let notice = if max == 0 { "仅文生图".to_owned() } else { format!("参考图 {min}–{max} 张") };
                    params = params.child(studio::caption(&notice, p));
                }
                let count = confirmation::image_count(&options);
                if count > 1 {
                    let note = if spec["family"] == "Midjourney" {
                        format!("预计 {count} 张，取回时一起入库")
                    } else {
                        format!("请求 {count} 张，可能按张计费。实际张数以返回结果为准。")
                    };
                    params = params.child(studio::caption(&note, p));
                }
            }
            if spec["seedRange"].is_array() {
                let seed = options["seed"].as_i64().map(|v| v.to_string()).unwrap_or_default();
                params = params.child(parameter("随机种子", self.line_input("image.evolink.seed", &seed, window, cx)));
            }
            if provider == providers::JIMENG {
                for (field, title, list) in [("ratio", "画面比例", "ratios"), ("resolution", "分辨率", "resolutions"),
                    ("effort", "推理档位", "efforts")] {
                    if !spec[list].is_array() {
                        let id = format!("image.{provider}.{field}");
                        params = params.child(parameter(title, self.line_input(&id, label(&options[field]), window, cx)));
                    }
                }
            }
        }
        params
    }
}
