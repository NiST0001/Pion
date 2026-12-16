//! One control renderer for image drafts and saved video clips. The catalog owns the values.
use super::*;

pub(in crate::creation) fn option_name(key: &str) -> &str {
    match key {
        "ratio" => "画面比例", "resolution" => "分辨率", "quality" => "质量", "size" => "尺寸", "effort" => "推理档位",
        "background" => "背景", "output_format" => "输出格式", "speed" => "生成速度", "thinking_level" => "思考等级",
        "dynamic_range" => "动态范围", "prompt_extend" => "扩写提示", "keep_original_sound" => "保留原声",
        "n" => "请求张数", "prompt_priority" => "提示优化", "shot_type" => "镜头结构",
        "draft" => "480p 付费草稿", other => other,
    }
}

pub(in crate::creation) fn option_caption(value: &str) -> &str {
    match value {
        "true" => "开", "false" => "关", "transparent" => "透明", "opaque" => "不透明",
        "adaptive" => "自适应", "auto" => "自动", "draft" => "草图", "fast" => "快速", "turbo" => "极速",
        "standard" => "标准", "hd" => "高清", "min" => "最低", "low" => "低", "medium" => "中",
        "single" => "单镜头", "multi" => "多镜头",
        "high" => "高", "xhigh" => "超高", "max" => "最高", other => other,
    }
}

pub(in crate::creation) fn accepts_video(spec: &Value) -> bool {
    let types = &spec["references"]["types"];
    if types.is_array() { return rows(types).iter().any(|v| v["mediaType"] == "video"); }
    matches!(label(&spec["mode"]), "m2v" | "video")
}

pub(in crate::creation) fn reset_video_model(track: &mut Value) {
    let fields = track.as_object_mut().unwrap();
    for key in ["model", "modelSpec", "resolution", "ratio", "options", "seed", "generateAudio"] { fields.remove(key); }
}

fn selected<'a>(state: &'a Value, key: &str) -> &'a str {
    state["options"][key].as_str().unwrap_or_else(|| label(&state[key]))
}

fn reference_counts(state: &Value, assets: &[Value]) -> (usize, usize) {
    let mut ids = std::collections::BTreeSet::new();
    let animatic = state["mode"] == "animatic";
    let director = &state["director"];
    if animatic {
        ids.extend(rows(&director["animaticAssetIds"]).iter().filter_map(Value::as_str));
    } else {
        let marks = std::iter::once(director).chain(rows(&state["shots"])).chain(rows(&state["frames"]));
        for mark in marks {
            ids.extend(rows(&mark["assetIds"]).iter().filter_map(Value::as_str));
            if mark["submit"] == true && let Some(id) = mark["assetId"].as_str() { ids.insert(id); }
        }
    }
    let mut counts = (0, usize::from(animatic));
    for asset in assets.iter().filter(|a| ids.contains(label(&a["id"]))) {
        if asset["kind"] == "image" { counts.0 += 1; }
        if asset["kind"] == "video" { counts.1 += 1; }
    }
    counts
}

fn compatible(spec: &Value, state: &Value, key: &str, value: &str, facts: &[(&str, &str)]) -> bool {
    let other = |name: &str| facts.iter().find(|(k, _)| *k == name).map_or_else(|| selected(state, name), |(_, v)| *v);
    !rows(&spec["conflicts"]).iter().any(|rule| {
        (rule[0] == key && rule[1] == value && rule[3] == other(label(&rule[2])))
            || (rule[2] == key && rule[3] == value && rule[1] == other(label(&rule[0])))
    })
}

#[cfg(test)]
#[test]
fn choices_follow_the_clip_and_mutually_exclusive_fields() {
    let mut track = json!({"kind":"aiVideo","duration":240,"provider":EVO,"model":"wan3.0-text-to-video",
        "modelSpec":{"ratios":["16:9"]},"seed":0,"generateAudio":false,"resolution":"720p","ratio":"16:9",
        "options":{"output_format":"mov"}});
    reset_video_model(&mut track);
    assert_eq!(track, json!({"kind":"aiVideo","duration":240,"provider":EVO}));
    let spec = json!({"conflicts":[["speed","draft","quality","hd"]]});
    assert!(!compatible(&spec, &json!({"quality":"hd"}), "speed", "draft", &[]));
    assert!(!compatible(&spec, &json!({"options":{"speed":"draft"}}), "quality", "hd", &[]));
    assert!(compatible(&spec, &json!({}), "quality", "hd", &[]));
    assert_eq!(reference_counts(&json!({"mode":"animatic"}), &[]), (0, 1));
    assert!(!accepts_video(&json!({"mode":"m2v","references":{"types":[{"mediaType":"image"}]}})));
}

impl CreationPanel {
    pub(in crate::creation) fn model_options(&self, spec: &Value, state: &Value, seconds: &str,
        window: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut controls = div().flex().flex_col().gap_2().flex_none();
        let standard = [("ratio", "ratios"), ("resolution", "resolutions"), ("quality", "qualities"),
            ("size", "sizes"), ("effort", "efforts")];
        let extra = spec["options"].as_object().into_iter().flat_map(|map| map.iter());
        let groups = standard.iter().map(|&(k, list)| (k, &spec[list], false))
            .chain(extra.map(|(key, values)| (key.as_str(), values, true)));
        let video = self.page == CreationPage::Video;
        let node = self.page == CreationPage::Nodes;
        let service = if spec["provider"] == EVO { EVO } else { JIMENG };
        let counts = if (video || node) && rows(&spec["conflicts"]).iter().any(|c| label(&c[2]).ends_with("Count")) {
            reference_counts(state, rows(&self.data["project"]["assets"]))
        } else { (0, 0) };
        let images = counts.0.to_string();
        let videos = counts.1.to_string();
        let facts = [("duration", seconds), ("imageCount", images.as_str()), ("videoCount", videos.as_str())];
        for (key, values, nested) in groups {
            if rows(values).is_empty() { continue; }
            let mut line = style::actions().gap_1().child(option_name(key).to_owned());
            for value in rows(values).iter().filter_map(Value::as_str) {
                let active = selected(state, key) == value;
                if !active && !compatible(spec, state, key, value, &facts) { continue; }
                let reset: Vec<_> = rows(&spec["conflicts"]).iter().filter(|r|
                    active && r[2] == key && r[3] == "" && r[1] == selected(state, label(&r[0])))
                    .map(|r| label(&r[0]).to_owned()).collect();
                let field = key.to_owned();
                let target = value.to_owned();
                let button = self.action(format!("option-{service}-{key}-{value}"), option_caption(value), window, cx, move |this, cx| {
                    let apply = |state: &mut Value| {
                        if let Some(options) = state.get_mut("options").and_then(Value::as_object_mut) {
                            for key in &reset { options.remove(key); }
                        }
                        let slot = if nested { &mut state["options"] } else { state };
                        if active { if let Some(obj) = slot.as_object_mut() { obj.remove(&field); } }
                        else { slot[&field] = json!(target); }
                    };
                    if video { this.track_edit(cx, |t| { apply(t); Ok(()) }); }
                    else if node { this.node_settings(cx, apply); }
                    else { apply(&mut this.form["image"][service]); }
                }).px_2().text_size(px(15.));
                line = line.child(studio::active(button, active, self.palette, window, cx));
            }
            controls = controls.child(line);
        }
        controls
    }
}
