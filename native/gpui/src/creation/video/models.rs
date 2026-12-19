//! The account catalog is transient. Only a selected model and mode travel with the track.
use super::*;

pub(in crate::creation) fn model_title(spec: &Value) -> String {
    let mode = match label(&spec["mode"]) {
        "image" => "图像", "t2i" => "文生图", "i2i" => "参考图编辑",
        "t2v" => "文生视频", "m2v" => "参考视频", "i2v" if spec["references"]["max"] == 1 => "首帧",
        "i2v" => "图生视频", "video" => "视频", other => other,
    };
    let model = label(&spec["model"]);
    if let Some(name) = spec["name"].as_str().filter(|s| *s != model) { format!("{name} · {model}") }
    else { format!("{mode} · {model}") }
}

fn material(kind: &Value) -> &str {
    match label(kind) { "image" => "图片", "video" => "视频", "audio" => "音频", other => other }
}

pub(in crate::creation) fn model_details(spec: &Value) -> String {
    let mut parts = Vec::new();
    let times = rows(&spec["durations"]);
    if let [first, second, .., last] = times && let (Some(a), Some(b)) = (first.as_i64(), second.as_i64())
        && times.iter().enumerate().all(|(i, v)| v.as_i64() == Some(a + (b - a) * i as i64)) {
        parts.push(format!("{a}–{last} 秒，每档 {} 秒", b - a));
    } else if !times.is_empty() {
        parts.push(format!("{} 秒", times.iter().map(Value::to_string).collect::<Vec<_>>().join("、")));
    }
    let sizes = rows(&spec["resolutions"]);
    if !sizes.is_empty() { parts.push(sizes.iter().map(label).collect::<Vec<_>>().join(" / ")); }
    let refs = &spec["references"];
    if refs.is_object() {
        let count = |rule: &Value| if rule["min"] == rule["max"] { rule["max"].to_string() }
            else { format!("{}–{}", rule["min"], rule["max"]) };
        parts.push(format!("参考共 {} 项", count(refs)));
        for rule in rows(&refs["types"]) { parts.push(format!("{} {}", material(&rule["mediaType"]), count(rule))); }
        let required = rows(&refs["requireAnyOfTypes"]);
        if !required.is_empty() { parts.push(format!("须含{}", required.iter().map(material).collect::<Vec<_>>().join("或"))); }
    }
    parts.join(" · ")
}

const MODEL: &str = "video-model";

fn choices(t: &Value, catalog: &Value) -> Vec<style::PickerChoice<(usize, String)>> {
    let mut options = Vec::new();
    for (i, spec) in rows(&catalog["models"]).iter().enumerate() {
        if !model_fits(t, spec) { continue; }
        let mut detail = model_details(spec);
        if let Some(family) = spec["family"].as_str() { detail = format!("{family}  {detail}"); }
        let mark = if spec == &t["modelSpec"] { "✓ " } else { "" };
        options.push(style::PickerChoice { label: format!("{mark}{}", model_title(spec)), value: (i, detail) });
    }
    if providers::clip(t) == providers::JIMENG {
        options.push(style::PickerChoice { label: "手填模型 ID".into(), value: (rows(&catalog["models"]).len(), String::new()) });
    }
    options
}

impl CreationPanel {
    fn video_model_picker(&self, t: &Value, window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let provider = providers::clip(t);
        let prefix = self.prop_prefix(t);
        let focus = window.use_keyed_state("video-model-focus", cx, |_, cx| cx.focus_handle().tab_stop(true)).read(cx).clone();
        let spec = &t["modelSpec"];
        let title = spec["name"].as_str().or(t["model"].as_str()).unwrap_or("选择模型").to_owned();
        let choices = if self.picker.is_open(MODEL) { choices(t, &self.data["videoModels"][provider]) } else { vec![] };
        let track = id(t).to_owned();
        self.picker.render_with_search(style::PickerView {
            kind: MODEL, id: MODEL, title, choices: choices.into(), enabled: self.ready(), focus: &focus,
            palette: self.palette, group: |(_, details)| Some(details),
        }, Some("搜索名称、ID、家族或规格"), move |this: &mut Self| {
            (this.ready() && this.video.track == track).then_some(&mut this.picker)
        }, |_| {}, move |this, (index, _), cx| {
            this.picker.retire();
            let spec = this.data["videoModels"][provider]["models"][index].clone();
            if spec.is_null() { this.form["videoManual"] = json!(prefix); }
            else { this.form["videoManual"] = Value::Null; }
            if this.sequence().and_then(|s| subject(s, &this.video.track)).is_some_and(|t|
                t["modelSpec"] == spec && (spec.is_null() || model_fits(t, &spec))) { cx.notify(); return; }
            for field in ["model", "resolution", "seed"] { this.fields.remove(&format!("{prefix}{field}")); }
            this.track_edit(cx, |t| {
                providers::reset_video_model(t);
                if !spec.is_null() {
                    t["provider"] = json!(provider);
                    t["model"] = spec["model"].clone();
                    t["modelSpec"] = spec;
                }
                Ok(())
            });
        }, window, cx)
    }

    pub(super) fn model_controls(&mut self, t: &Value, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut body = div().min_w_0().flex().flex_col().flex_none().gap_1();
        let provider = providers::clip(t);
        let p = self.palette;
        let prefix = self.prop_prefix(t);
        let catalog = &self.data["videoModels"][provider];
        if catalog.is_null() && self.ready() && !self.hover.models.busy() {
            cx.defer_in(window, move |this, _, cx| {
                if this.ready() && this.page == CreationPage::Video && !this.jobs_visible()
                    && this.data["videoModels"][provider].is_null() && this.video.desk.inspector_visible()
                    && this.sequence().and_then(|s| subject(s, &this.video.track))
                        .is_some_and(|t| kind(t) == "aiVideo" && providers::clip(t) == provider) {
                    this.request_video_models(provider, cx);
                }
            });
        }
        let mut services = style::actions().gap_1();
        for &(key, name) in providers::VIDEO {
            let prefix = prefix.clone();
            let button = self.action(format!("video-service-{key}"), name, window, cx, move |this, cx| {
                if key == provider { return; }
                this.picker.retire();
                this.form["videoManual"] = Value::Null;
                for field in ["model", "resolution", "seed"] { this.fields.remove(&format!("{prefix}{field}")); }
                this.track_edit(cx, |track| {
                    track["provider"] = json!(key);
                    providers::reset_video_model(track);
                    Ok(())
                });
            }).px_2().h(px(28.)).text_size(type_px(15.));
            services = services.child(studio::active(button, key == provider, p, window, cx));
        }
        let refresh = self.action("video-model-refresh", "↻", window, cx, move |this, cx| {
            this.picker.retire();
            this.data["videoModels"][provider] = Value::Null;
            this.request_video_models(provider, cx);
        }).w(px(28.)).h(px(28.)).px_0().accessibility_label("刷新模型")
            .tooltip(move |_, cx| cx.new(|_| crate::controls::StatusHint("刷新模型".into(), p == NativePalette::Contrast)).into());
        body = body.child(services.child(refresh));
        let expanded = self.form["videoParameters"] == true;
        let parameters = self.action("video-parameters", if expanded { "▾ 参数" } else { "▸ 参数" }, window, cx,
            move |this, _| this.form["videoParameters"] = json!(!expanded)).selected(expanded).px_1().text_size(type_px(14.));
        body = body.child(div().flex().min_w_0().items_center().gap_1()
            .child(div().min_w_0().flex_1().child(self.video_model_picker(t, window, cx))).child(parameters));
        if let Some(error) = catalog["error"].as_str() { body = body.child(studio::caption(error, p)); }
        let spec = &t["modelSpec"];
        let current = spec["model"].is_string() && t["model"] == spec["model"] && model_fits(t, spec);
        if !current && t["model"].is_string() && provider == providers::EVO {
            body = body.child(studio::caption("请按当前参考素材重新选模。", p));
        }
        if provider == providers::JIMENG && !spec.is_object() &&
            (self.form["videoManual"] == prefix || t["model"].is_string() || catalog["error"].is_string()) {
            body = body.child(self.prop(t, "model", "模型 ID", window, cx));
        }
        let details = expanded.then(|| (0, self.video_parameters(t, current, window, cx)));
        body.children(motion::drawer("video-model-details", details, p, window, cx))
    }

    fn video_parameters(&mut self, t: &Value, current: bool, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let spec = &t["modelSpec"];
        let mut body = div().flex().flex_col().gap_1();
        if current {
            let details = model_details(spec);
            if !details.is_empty() { body = body.child(studio::caption(&details, p)); }
            if let Some(seq) = self.sequence() {
                let steps = rows(&spec["durations"]).iter().filter_map(Value::as_f64)
                    .map(|s| (s, seconds_to_frames(seq, s)));
                if !rows(&spec["durations"]).is_empty() && !steps.clone().any(|(_, n)| n == duration(t)) {
                    body = body.child(studio::caption("时长超出模型档位，请调整片段长度。", p));
                }
                let shorter = steps.clone().rev().find(|&(_, n)| n > 0 && n < duration(t));
                let longer = steps.into_iter().find(|&(_, n)| n > duration(t));
                let mut times = style::actions().gap_1();
                for (title, step) in [("缩至", shorter), ("延至", longer)] {
                    let Some((seconds, length)) = step else { continue };
                    times = times.child(self.action(format!("video-seconds-{seconds}"), &format!("{title} {seconds} 秒"), window, cx,
                        move |this, cx| this.timeline_command("track.resize", json!({"duration":length,"scale":this.video.scale,"snap":false}), cx))
                        .px_2().text_size(type_px(15.)));
                }
                if shorter.is_some() || longer.is_some() { body = body.child(times); }
            }
            let seconds = self.sequence().map(|s| (duration(t) as f64 / fps(s)).round().to_string()).unwrap_or_default();
            body = body.child(self.model_options(spec, t, &seconds, None, window, cx));
        }
        let cli = providers::clip(t) == providers::JIMENG;
        if cli && !spec["resolutions"].is_array() {
            body = body.child(self.prop(t, "resolution", "分辨率", window, cx));
        }
        if cli || spec["seedRange"].is_array() {
            body = body.child(self.prop(t, "seed", "随机种子 · 可选", window, cx));
        }
        if spec["generateAudio"].as_bool().unwrap_or(cli) {
            body = body.child(self.audio_switch(t, window, cx));
        }
        body
    }
}

#[test]
fn model_results_keep_their_catalog_index_across_families_and_reference_modes() {
    let t = json!({"provider":"evolink","kind":"aiVideo","mode":"animatic","duration":120});
    let models = (0..2000).map(|i| json!({"model":format!("m{i}"),"family":format!("家族 {}",i/10),
        "provider":"evolink","mode":if i%2==0 {"t2v"} else {"m2v"}})).collect::<Vec<_>>();
    let options = choices(&t, &json!({"models":models}));
    assert_eq!(options.len(), 1000);
    assert_eq!(options[999].value.0, 1999);
    assert!(options[999].value.1.starts_with("家族 199"));
    assert!(options[999].label.contains("m1999"));
}
