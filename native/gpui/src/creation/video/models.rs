//! The account catalog is transient. Only a selected model and mode travel with the track.
use super::*;

fn model_title(spec: &Value) -> String {
    let mode = match label(&spec["mode"]) {
        "t2v" => "文生视频", "m2v" => "多模态视频", "music" => "配乐", other => other,
    };
    format!("{mode} · {}", label(&spec["model"]))
}

fn material(kind: &Value) -> &str {
    match label(kind) { "image" => "图片", "video" => "视频", "audio" => "音频", other => other }
}

fn model_details(spec: &Value) -> String {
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

impl CreationPanel {
    pub(in crate::creation) fn model_controls(&mut self, t: &Value, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut body = div().min_w_0().flex().flex_col().flex_none().gap_1();
        if matches!(label(&t["mode"]), "tts" | "sfx") { return body; }
        let kind = if audio(t) { "audio" } else { "video" };
        let p = self.palette;
        let catalog = &self.data["modelCatalog"];
        let open = catalog["kind"] == kind;
        let mut bar = style::actions().gap_1().child(self.action(format!("video-read-models-{kind}"), "联网读取即梦模型", window, cx,
            move |this, cx| {
                this.data["modelCatalog"] = Value::Null;
                this.send("providers.models", json!({"kind":kind}), cx);
            }).px_2().text_size(px(15.)));
        if open {
            bar = bar.child(self.action("video-hide-models", "收起", window, cx,
                |this, _| this.data["modelCatalog"] = Value::Null).px_2().text_size(px(15.)));
        }
        body = body.child(bar);
        let saved = &t["modelSpec"];
        let fits = |spec: &Value| model_fits(t, spec);
        let current = saved["model"].is_string() && t["model"] == saved["model"] && fits(saved);
        let hint = |s: &str| style::settings_hint(s, p).text_size(px(14.)).line_height(px(20.)).w_full();
        if current {
            body = body.child(format!("已选 {}", model_title(saved)));
            let details = model_details(saved);
            if !details.is_empty() { body = body.child(hint(&details)); }
            if let Some(seq) = self.sequence() {
                let steps = rows(&saved["durations"]).iter().filter_map(Value::as_f64)
                    .map(|s| (s, seconds_to_frames(seq, s)));
                let shorter = steps.clone().rev().find(|&(_, n)| n > 0 && n < duration(t));
                let longer = steps.into_iter().find(|&(_, n)| n > duration(t));
                let mut times = style::actions().gap_1();
                for (title, step) in [("缩至", shorter), ("延至", longer)] {
                    let Some((seconds, length)) = step else { continue };
                    times = times.child(self.action(format!("video-seconds-{seconds}"), &format!("{title} {seconds} 秒"), window, cx,
                        move |this, cx| this.timeline_command("track.resize", json!({"duration":length,"scale":this.video.scale,"snap":false}), cx))
                        .px_2().text_size(px(15.)));
                }
                if shorter.is_some() || longer.is_some() { body = body.child(times); }
            }
            let mut sizes = style::actions().gap_1();
            for size in rows(&saved["resolutions"]).iter().filter_map(Value::as_str) {
                let value = size.to_owned();
                sizes = sizes.child(self.action(format!("video-size-{size}"), size, window, cx, move |this, cx| {
                    this.track_edit(cx, |track| { track["resolution"] = json!(value); Ok(()) });
                }).selected(t["resolution"] == size).px_2().text_size(px(15.)));
            }
            if !rows(&saved["resolutions"]).is_empty() { body = body.child(sizes); }
        }
        if !open { return body; }
        let enabled = self.ready();
        let mut any = false;
        for spec in rows(&catalog["models"]).iter().filter(|s| fits(s)) {
            any = true;
            let selected = current && saved == spec;
            let title = model_title(spec);
            let details = model_details(spec);
            let key = ElementId::from(format!("video-model-{}-{title}", id(t)));
            let card = style::selection_card(Button::new(key.clone()).disabled(!enabled)
                .when(enabled, |b| b.cursor_pointer()).focus_visible(|s| s.underline())
                .accessibility_label(format!("{title}，{details}")), selected, p)
                .h_auto().flex_none().p_2().text_left().whitespace_normal()
                .child(div().w_full().text_color(rgb(if selected { p.selection_ink() } else { p.colors().text }))
                    .when(selected, |d| d.child("✓ ")).child(title))
                .when(!details.is_empty(), |b| b.child(hint(&details)));
            let choice = spec.clone();
            body = body.child(style::selection_feedback(card, key, self.wire.scope().epoch, enabled, 15., p, window, cx)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.ready() { return; }
                    this.track_edit(cx, |track| {
                        track["model"] = choice["model"].clone();
                        track["modelSpec"] = choice.clone();
                        Ok(())
                    });
                    cx.stop_propagation();
                })));
        }
        if !any { body = body.child(hint("即梦目录中暂无适用模型。")); }
        body
    }
}
