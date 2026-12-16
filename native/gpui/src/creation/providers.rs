//! Shared selectors for the image editor and generation clips. Only the CLI catalog goes online.
use super::*;

mod options;
pub(super) use options::{accepts_video, option_caption, option_name, reset_video_model};

pub(super) const JIMENG: &str = "jimeng-novel";
pub(super) const EVO: &str = "evolink";
pub(super) const VIDEO: &[(&str, &str)] = &[(JIMENG, "即梦短剧"), (EVO, "EvoLink")];
pub(super) const IMAGE: &[(&str, &str)] = &[("codex", "Codex"), VIDEO[0], VIDEO[1]];

pub(super) fn title(key: &str) -> &str {
    match key {
        "local" => "本地编排", "dreamina" => "旧版即梦画布",
        _ => IMAGE.iter().find(|(id, _)| *id == key).map_or(key, |(_, title)| *title),
    }
}

pub(super) fn clip(t: &Value) -> &'static str {
    if t["kind"] == "aiAudio" { "local" } else if t["provider"] == EVO { EVO } else { JIMENG }
}

// The reference type can differ from the output: i2v belongs in the video editor.
pub(super) fn output_kind(spec: &Value) -> &str {
    match label(&spec["mode"]) {
        "t2i" | "i2i" => "image",
        "t2v" | "i2v" | "m2v" => "video",
        mode => mode,
    }
}

impl CreationPanel {
    fn model_kind(&self) -> Option<&'static str> {
        match self.page {
            CreationPage::Images => Some("image"),
            CreationPage::Video => Some("video"),
            _ => None,
        }
    }

    pub(super) fn catalog(&self, provider: &str) -> Option<impl Iterator<Item = &Value>> {
        let kind = self.model_kind()?;
        let catalog = &self.data["modelCatalog"];
        (catalog["provider"] == provider && catalog["kind"] == kind).then(||
            rows(&catalog["models"]).iter().filter(move |spec| output_kind(spec) == kind))
    }

    fn family(&self, kind: &str) -> &str {
        let current = label(&self.form["modelFamily"][kind]);
        let Some(mut models) = self.catalog(EVO) else { return "" };
        if !current.is_empty() && models.any(|s| s["family"] == current) { return current; }
        self.catalog(EVO).and_then(|mut it| it.next()).map_or("", |s| label(&s["family"]))
    }

    pub(super) fn family_catalog(&self, provider: &str) -> Option<impl Iterator<Item = &Value>> {
        let family = self.family(self.model_kind()?);
        Some(self.catalog(provider)?.filter(move |s| provider != EVO || s["family"] == family))
    }

    pub(super) fn catalog_bar(&self, provider: &'static str, model: &str, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let Some(kind) = self.model_kind() else { return div() };
        let title = if provider == EVO { "查看已适配模型" } else { "联网读取即梦模型" };
        let mut bar = style::actions().gap_1().child(self.action(format!("models-{provider}-{kind}"), title, window, cx,
            move |this, cx| {
                this.data["modelCatalog"] = Value::Null;
                this.send("providers.models", json!({"provider":provider,"kind":kind}), cx);
            }).px_2().text_size(px(15.)));
        if provider == JIMENG && !model.trim().is_empty() {
            let model = model.trim().to_owned();
            bar = bar.child(self.action("creation-model-info", "联网读取当前模型参数", window, cx, move |this, cx| {
                this.send("providers.models", json!({"provider":provider,"kind":kind,"model":model}), cx);
            }).px_2().text_size(px(15.)));
        }
        let Some(models) = self.catalog(provider) else { return bar };
        bar = bar.child(self.action("creation-hide-models", "收起", window, cx,
            |this, _| this.data["modelCatalog"] = Value::Null).px_2().text_size(px(15.)));
        if provider == EVO {
            let mut families = Vec::new();
            for name in models.filter_map(|s| s["family"].as_str()) {
                if !families.contains(&name) { families.push(name); }
            }
            let choices = families.into_iter().map(|name| style::PickerChoice {
                value: name.to_owned(), label: name.to_owned(),
            }).collect();
            let picker = self.studio_picker("creation-model-family", self.family(kind), choices, window, cx,
                move |this, name| this.form["modelFamily"][kind] = json!(name));
            bar = bar.child(style::actions().child("筛选家族").child(picker));
        }
        bar
    }
}

#[cfg(test)]
#[test]
fn catalog_follows_the_page_and_filters_by_output_not_reference_type() {
    let mut panel = CreationPanel::new(Default::default());
    panel.page = CreationPage::Images;
    panel.data["modelCatalog"] = json!({"provider":EVO, "kind":"image", "models":[
        {"mode":"image"}, {"mode":"i2v"}, {"mode":"t2v"}, {"mode":"m2v"}, {"mode":"audio"}
    ]});
    let modes = |p: &CreationPanel| p.catalog(EVO).unwrap().map(|m| m["mode"].clone()).collect::<Vec<_>>();
    assert_eq!(modes(&panel), [json!("image")]);
    panel.page = CreationPage::Video;
    assert!(panel.catalog(EVO).is_none());
    panel.data["modelCatalog"]["kind"] = json!("video");
    assert_eq!(modes(&panel), [json!("i2v"), json!("t2v"), json!("m2v")]);
    assert!(panel.catalog(JIMENG).is_none());
    panel.data["modelCatalog"]["models"] = json!([
        {"mode":"i2v","family":"Kling"}, {"mode":"m2v","family":"Wan"}, {"mode":"image","family":"Wan"}
    ]);
    panel.form["modelFamily"]["video"] = json!("Wan");
    let wan = panel.family_catalog(EVO).unwrap().collect::<Vec<_>>();
    assert_eq!(wan.len(), 1);
    assert_eq!(wan[0]["mode"], "m2v");
    panel.page = CreationPage::Images;
    assert!(panel.catalog(EVO).is_none());
}
