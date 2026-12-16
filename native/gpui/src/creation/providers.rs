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

pub(super) fn model_cache(kind: &str) -> &'static str {
    if kind == "video" { "videoModels" } else { "imageModels" }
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
        let catalog = &self.data[model_cache(kind)][provider];
        (catalog["provider"] == provider && catalog["kind"] == kind).then(||
            rows(&catalog["models"]).iter().filter(move |spec| output_kind(spec) == kind))
    }

    fn family(&self, kind: &str) -> &str {
        let current = label(&self.form["modelFamily"][kind]);
        let Some(mut models) = self.catalog(EVO) else { return "" };
        if !current.is_empty() && models.any(|s| s["family"] == current) { return current; }
        let selected = &self.form["image"][EVO]["model"];
        if selected.is_string() && let Some(spec) = self.catalog(EVO).and_then(|mut it| it.find(|s| s["model"] == *selected)) {
            return label(&spec["family"]);
        }
        self.catalog(EVO).and_then(|mut it| it.next()).map_or("", |s| label(&s["family"]))
    }

    pub(super) fn family_catalog(&self, provider: &str) -> Option<impl Iterator<Item = &Value>> {
        let family = self.family(self.model_kind()?);
        Some(self.catalog(provider)?.filter(move |s| provider != EVO || s["family"] == family))
    }

    // Recompute demand after an in-flight read. Never query a partially typed model ID.
    fn image_query(&self) -> Option<(&'static str, Option<String>)> {
        if self.page != CreationPage::Images || !self.ready() || self.jobs_visible() || self.hover.models.busy() { return None; }
        let provider = match label(&self.form["provider"]) { JIMENG => JIMENG, EVO => EVO, _ => return None };
        let read = &self.form["catalogRead"];
        if read["provider"] != provider { return Some((provider, None)); }
        let model = self.form["image"][provider]["model"].as_str()?;
        if provider != JIMENG || read["model"] == model { return None; }
        let spec = self.catalog(provider)?.find(|s| s["model"] == model);
        if spec.is_some_and(|s| ["ratios", "resolutions", "efforts"].iter().all(|key| s[*key].is_array())) { return None; }
        Some((provider, Some(model.to_owned())))
    }

    pub(super) fn sync_image_models(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.form["catalogRead"].is_object() && self.form["catalogRead"]["provider"] != self.form["provider"] {
            self.form["catalogRead"] = Value::Null;
        }
        if self.image_query().is_some() {
            cx.defer_in(window, |this, _, cx| {
                if let Some((provider, model)) = this.image_query() {
                    this.request_catalog(provider, "image", model, cx);
                }
            });
        }
    }

    pub(super) fn family_bar(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        let kind = self.model_kind()?;
        let mut families = Vec::new();
        for name in self.catalog(EVO)?.filter_map(|s| s["family"].as_str()) {
            if !families.contains(&name) { families.push(name); }
        }
        if families.len() < 2 { return None; }
        let choices = families.into_iter().map(|name| style::PickerChoice {
            value: name.to_owned(), label: name.to_owned(),
        }).collect();
        let picker = self.studio_picker("creation-model-family", self.family(kind), choices, window, cx,
            move |this, name| this.form["modelFamily"][kind] = json!(name));
        Some(style::actions().child("筛选家族").child(picker))
    }
}

#[cfg(test)]
#[test]
fn catalog_follows_the_page_and_filters_by_output_not_reference_type() {
    let mut panel = CreationPanel::new(Default::default());
    panel.page = CreationPage::Images;
    panel.data["imageModels"][EVO] = json!({"provider":EVO, "kind":"image", "models":[
        {"mode":"image"}, {"mode":"i2v"}, {"mode":"t2v"}, {"mode":"m2v"}, {"mode":"audio"}
    ]});
    let modes = |p: &CreationPanel| p.catalog(EVO).unwrap().map(|m| m["mode"].clone()).collect::<Vec<_>>();
    assert_eq!(modes(&panel), [json!("image")]);
    panel.page = CreationPage::Video;
    assert!(panel.catalog(EVO).is_none());
    panel.data["videoModels"][EVO] = panel.data["imageModels"][EVO].take();
    panel.data["videoModels"][EVO]["kind"] = json!("video");
    assert_eq!(modes(&panel), [json!("i2v"), json!("t2v"), json!("m2v")]);
    assert!(panel.catalog(JIMENG).is_none());
    panel.data["videoModels"][EVO]["models"] = json!([
        {"mode":"i2v","family":"Kling"}, {"mode":"m2v","family":"Wan"}, {"mode":"image","family":"Wan"}
    ]);
    panel.form["modelFamily"]["video"] = json!("Wan");
    let wan = panel.family_catalog(EVO).unwrap().collect::<Vec<_>>();
    assert_eq!(wan.len(), 1);
    assert_eq!(wan[0]["mode"], "m2v");
    panel.page = CreationPage::Images;
    assert!(panel.catalog(EVO).is_none());
}
