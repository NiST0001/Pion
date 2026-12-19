//! Clip-local drafts share autosave with the other inspector fields. Key positions
//! stay in source frames across trims; effect inputs follow their slot on reorder.
use super::*;

pub(super) const VISUAL: &[(&str, &str)] = &[
    ("x", "水平"), ("y", "垂直"), ("scale", "缩放"), ("rotation", "旋转角度"), ("opacity", "不透明度"),
];
#[derive(Clone, Copy)]
pub(in crate::creation::video) enum EffectAction { Add(&'static str, f64), Denoise, Edit }

pub(in crate::creation::video) const EFFECTS: &[(&str, &str, f64)] = &[
    ("brightness", "亮度", 0.1), ("contrast", "对比度", 1.1), ("saturation", "饱和度", 1.2),
    ("grayscale", "灰度", 1.), ("blur", "模糊", 3.),
];

pub(super) fn number(field: &str, text: &str) -> Result<f64, String> {
    let n = text.trim().parse::<f64>().ok().filter(|v| v.is_finite()).ok_or("请填写数值参数")?;
    match field {
        "scale" if n <= 0. => Err("缩放需大于 0".into()),
        "opacity" if !(0.0..=1.).contains(&n) => Err("不透明度范围 0–1".into()),
        "pan" if !(-1.0..=1.).contains(&n) => Err("声像范围 -1（左）至 1（右）".into()),
        _ => Ok(n),
    }
}

fn source_frame(clip: &Value, cursor: i64) -> i64 { cursor - start(clip) + animation_origin(clip).round() as i64 }
fn sequence_frame(clip: &Value, at: i64) -> i64 { start(clip) + at - animation_origin(clip).round() as i64 }
fn key_at(key: &Value) -> i64 { frame(&key["at"]) }
fn effect_slot(effect: &Value) -> Value { json!({"id":uid(), "effect":effect}) }

fn append_effect(state: &mut Value, kind: &str, value: f64) {
    list(state, "effects").push(effect_slot(&json!({"kind":kind,"value":value})));
}

#[derive(Clone, Copy)]
enum Curve { Clip(&'static str), Effect(usize) }

impl Curve {
    fn keys(self, draft: &Value) -> &[Value] {
        match self {
            Self::Clip(name) => rows(&draft["animation"][name]),
            Self::Effect(i) => rows(&draft["effects"][i]["effect"]["keys"]),
        }
    }

    fn edit(self, draft: &mut Value) -> (&mut Value, &'static str) {
        match self {
            Self::Clip(name) => (&mut draft["animation"], name),
            Self::Effect(i) => (&mut draft["effects"][i]["effect"], "keys"),
        }
    }
}

// Match effects.ts: the outgoing key owns the interval. The two neighbours
// may be outside the trimmed part of the source and still affect this frame.
fn new_key(keys: &[Value], at: i64, read: impl Fn(Option<&Value>) -> Result<f64, String>) -> Result<Value, String> {
    let left = keys.iter().filter(|k| key_at(k) <= at).max_by_key(|k| key_at(k));
    let right = keys.iter().rev().filter(|k| key_at(k) > at).min_by_key(|k| key_at(k));
    let ease = left.and_then(|k| k["ease"].as_str()).unwrap_or("linear");
    let mut value = read(left.or(right))?;
    if let (Some(a), Some(b)) = (left, right) && ease != "hold" {
        let u = (at - key_at(a)) as f64 / (key_at(b) - key_at(a)) as f64;
        value += (read(Some(b))? - value) * curve_weight(ease, u);
    }
    Ok(json!({"at":at, "value":value, "ease":ease}))
}

fn apply_draft(clip: &mut Value, draft: &Value, read: impl Fn(&str) -> Option<String>) -> Result<(), String> {
    let update = |item: &mut Value, property: &str, field: &str| -> Result<(), String> {
        if let Some(raw) = read(field) && raw != item["value"].to_string() {
            item["value"] = json!(number(property, &raw)?);
        }
        Ok(())
    };
    let update_keys = |keys: &mut Value, property: &str, prefix: &str| -> Result<(), String> {
        if let Some(keys) = keys.as_array_mut() {
            for key in keys {
                let field = format!("{prefix}/{}", key_at(key));
                update(key, property, &field)?;
            }
        }
        Ok(())
    };
    // An off-screen editor may still belong to a prior project snapshot.
    if draft["source"]["animation"] == clip["animation"] && let Some(curves) = draft["animation"].as_object() {
        let mut curves = curves.clone();
        for (property, keys) in &mut curves {
            update_keys(keys, property, &format!("animation/{property}"))?;
        }
        if curves.is_empty() && draft["source"]["animation"] != draft["animation"] {
            clip.as_object_mut().unwrap().remove("animation");
        } else if !curves.is_empty() { clip["animation"] = Value::Object(curves); }
    }
    if draft["source"]["effects"] == clip["effects"] && let Some(slots) = draft["effects"].as_array() {
        let mut effects = Vec::with_capacity(slots.len());
        for slot in slots {
            let mut effect = slot["effect"].clone();
            let field = format!("effects/{}", id(slot));
            let name = kind(&slot["effect"]);
            update(&mut effect, name, &field)?;
            if let Some(keys) = effect.get_mut("keys") { update_keys(keys, name, &field)?; }
            effects.push(effect);
        }
        if effects != rows(&clip["effects"]) { clip["effects"] = Value::Array(effects); }
    }
    if draft["source"]["denoise"] == clip["denoise"] && draft["denoise"].is_boolean() {
        clip["denoise"] = draft["denoise"].clone();
    }
    Ok(())
}

// Plot the same outgoing segments used by the editor. Cropping the time axis
// keeps the original curve on both sides of a trim, even with no keys in view.
fn curve_plot(keys: &[Value], clip: &Value, at: i64, ink: u32, read: impl Fn(i64) -> Option<f64>) -> Div {
    use gpui::{PathBuilder, canvas};
    let first = source_frame(clip, start(clip));
    let span = (duration(clip) - 1).max(1) as f64;
    let mut points = keys.iter().map(|key| {
        let time = key_at(key);
        let value = read(time).or_else(|| key["value"].as_f64()).unwrap_or_default();
        (time, value, key["ease"].clone())
    }).collect::<Vec<_>>();
    points.sort_by_key(|p| p.0);
    let chart = canvas(|_, _, _| (), move |bounds, _, window, _| {
        let sample = |x: f64| {
            let time = first as f64 + x * span;
            let i = points.partition_point(|p| p.0 as f64 <= time);
            let a = &points[i.saturating_sub(1)];
            if i == 0 || i == points.len() { return a.1; }
            let b = &points[i];
            a.1 + (b.1 - a.1) * curve_weight(label(&a.2), (time - a.0 as f64) / (b.0 - a.0) as f64)
        };
        let x = |time: i64| (time - first) as f64 / span;
        let mut lo = sample(0.).min(sample(1.));
        let mut hi = sample(0.).max(sample(1.));
        for &(time, value, _) in &points {
            if (0.0..=1.).contains(&x(time)) { lo = lo.min(value); hi = hi.max(value); }
        }
        let pos = |x, value| color::screen(bounds, [x, if hi > lo { (hi - value) / (hi - lo) } else { 0.5 }]);
        let steps = (bounds.size.width / px(1.)).ceil().max(1.) as usize;
        let mut path = PathBuilder::stroke(px(1.5));
        path.move_to(pos(0., sample(0.)));
        for i in 1..=steps {
            let u = i as f64 / steps as f64;
            path.line_to(pos(u, sample(u)));
        }
        if let Ok(path) = path.build() { window.paint_path(path, rgb(ink)); }
        let mut previous = -1.;
        for &(time, value, _) in &points {
            let u = x(time);
            if (0.0..=1.).contains(&u) && (u - previous) * steps as f64 >= 9. {
                color::handle(window, pos(u, value), ink);
                previous = u;
            }
        }
        if (0.0..=1.).contains(&x(at)) { color::handle(window, pos(x(at), sample(x(at))), 0xffffff); }
    }).h(px(52.)).w_full();
    div().p_2().w_full().flex_none().child(chart)
}

impl CreationPanel {
    pub(super) fn collect_effects(&self, clip: &mut Value, cx: &App) -> Result<(), String> {
        let scope = format!("fx:{}", self.prop_prefix(clip));
        let Some(draft) = self.form.get(&scope) else { return Ok(()) };
        apply_draft(clip, draft, |field| {
            self.fields.get(&format!("{scope}{field}")).map(|input| input.read(cx).value().to_string())
        })
    }

    fn fx_action(&self, key: String, title: &str, window: &mut Window, cx: &mut Context<Self>,
        run: impl Fn(&mut Self, &mut Context<Self>) + 'static) -> style::Projected<Button> {
        self.property_action(key, title, window, cx, run).px_2().h(px(32.)).text_size(type_px(15.))
    }

    fn effect_draft(&mut self, scope: &str, clip: &Value) -> &mut Value {
        let state = &mut self.form[scope];
        for field in ["animation", "effects", "denoise"] {
            if state["source"][field] == clip[field] { continue; }
            let prefix = format!("{scope}{field}/");
            self.fields.retain(|key, _| !key.starts_with(&prefix));
            state["source"][field] = clip[field].clone();
            state[field] = if field == "effects" { Value::Array(rows(&clip[field]).iter().map(effect_slot).collect()) }
                else { clip[field].clone() };
        }
        state
    }

    pub(in crate::creation::video) fn open_effects(&mut self, action: EffectAction) {
        let Some(lane) = self.sequence().and_then(|s| owner(s, &self.video.track)) else { return };
        let Some(clip) = self.picked_block(lane).cloned() else { return };
        let sound = audio(lane);
        let scope = format!("fx:{}", self.prop_prefix(&clip));
        let state = self.effect_draft(&scope, &clip);
        state["open"] = json!(if sound { "mix" } else { "effects" });
        match action {
            EffectAction::Add(kind, value) => append_effect(state, kind, value),
            EffectAction::Denoise => state["denoise"] = json!(state["denoise"] != true),
            EffectAction::Edit => (),
        }
        self.form["videoEffectFocus"] = json!(scope);
        self.video.desk.reveal_inspector(&self.scroll);
    }

    pub(super) fn clip_effects(&mut self, clip: &Value, sound: bool, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let scope = format!("fx:{}", self.prop_prefix(clip));
        let mut tabs = style::actions().gap_1().flex_none();
        let second = if sound { ("mix", "混音") } else { ("effects", "效果链") };
        for (section, title) in [("animation", if sound { "音量关键帧" } else { "动画关键帧" }), second] {
            if ai(clip) && section == "animation" { continue; }
            let expanded = self.form[&scope]["open"] == section;
            let title = format!("{} {title}", if expanded { "▾" } else { "▸" });
            let owner = scope.clone();
            tabs = tabs.child(self.fx_action(format!("{scope}{section}"), &title, window, cx, move |this, _| {
                this.form[&owner]["open"] = json!(if expanded { "" } else { section });
            }).selected(expanded));
        }
        let options = (!label(&self.form[&scope]["open"]).is_empty()).then(|| {
            let state = self.effect_draft(&scope, clip);
            if state["open"] == "animation" { return (0, self.animation_keys(clip, &scope, sound, window, cx)); }
            if !sound { return (1, self.effect_chain(clip, &scope, window, cx)); }
            let on = state["denoise"] == true;
            let mix = div().flex().flex_col().gap_1()
                .child(self.prop_row(clip, &[("pan", "声像 -1 至 1"), ("bass", "低音 dB"), ("treble", "高音 dB")], window, cx))
                .child(style::actions().child(self.fx_action(format!("{scope}denoise"), if on { "✓ 降噪" } else { "降噪" }, window, cx,
                    move |this, _| this.form[&scope]["denoise"] = json!(!on)).selected(on)));
            (1, mix)
        });
        div().flex().flex_col().gap_1().flex_none().child(tabs)
            .children(motion::drawer("clip-effects", options, self.palette, window, cx))
    }

    fn animation_keys(&mut self, clip: &Value, scope: &str, sound: bool, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let state = &self.form[scope];
        let params = if sound { &[("volume", "音量倍数")][..] } else { VISUAL };
        let &(property, title) = params.iter().find(|(p, _)| state["param"] == *p).unwrap_or(&params[0]);
        let mut body = div().flex().flex_col().gap_1().flex_none();
        if !sound {
            let mut bar = style::actions().gap_1();
            for &(name, title) in params {
                let owner = scope.to_owned();
                let text = format!("{title} {}", rows(&state["animation"][name]).len());
                bar = bar.child(self.fx_action(format!("{scope}param-{name}"), &text, window, cx,
                    move |this, _| this.form[&owner]["param"] = json!(name))
                    .selected(name == property).when(name == property, |b| b.underline()));
            }
            body = body.child(bar);
        }
        body.child(self.curve_editor(clip, scope, Curve::Clip(property), title, window, cx))
    }

    fn curve_editor(&mut self, clip: &Value, scope: &str, curve: Curve, title: &str, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let cursor = self.video.cursor;
        let at = source_frame(clip, cursor);
        let state = &self.form[scope];
        let (prefix, base, property) = match curve {
            Curve::Clip(name) => (format!("{scope}animation/{name}"), format!("{}{name}", self.prop_prefix(clip)), name),
            Curve::Effect(i) => {
                let slot = &state["effects"][i];
                let field = format!("{scope}effects/{}", id(slot));
                (field.clone(), field, kind(&slot["effect"]))
            }
        };
        let property = property.to_owned();
        let mut body = div().flex().flex_col().gap_1().flex_none();
        let keys = curve.keys(state);
        if !keys.is_empty() {
            let ink = self.palette.colors().accent;
            body = body.child(curve_plot(keys, clip, at, ink, |time| {
                let input = self.fields.get(&format!("{prefix}/{time}"))?;
                number(&property, &input.read(cx).value()).ok()
            }));
        }
        let times = keys.iter().map(|k| sequence_frame(clip, key_at(k))).filter(|&time| contains(clip, time));
        let mut nav = style::actions().gap_1();
        for (time, label) in [(times.clone().filter(|&t| t < cursor).max(), "上一点"),
            (times.filter(|&t| t > cursor).min(), "下一点")] {
            if let Some(time) = time {
                nav = nav.child(self.fx_action(format!("{prefix}-jump-{time}"), &format!("{label} · {time} 帧"),
                    window, cx, move |this, _| this.timeline_seek(time)));
            }
        }
        let owner = scope.to_owned();
        let field = format!("{prefix}/{at}");
        let Some((i, current)) = keys.iter().enumerate().rev().find(|(_, k)| key_at(k) == at) else {
            let add = self.fx_action(format!("{prefix}-add-key"), &format!("＋ 在播放头打点 · {cursor} 帧"), window, cx, move |this, cx| {
                let key = new_key(curve.keys(&this.form[&owner]), at, |point| {
                    if let Some(point) = point {
                        let id = format!("{prefix}/{}", key_at(point));
                        if this.fields.contains_key(&id) { return number(&property, &this.value(&id, cx)); }
                        return number(&property, &point["value"].to_string());
                    }
                    let raw = this.value(&base, cx);
                    if matches!(curve, Curve::Clip(_)) && raw.trim().is_empty() {
                        return Ok(if matches!(property.as_str(), "x" | "y" | "rotation") { 0. } else { 1. });
                    }
                    number(&property, &raw)
                });
                match key {
                    Ok(key) => {
                        this.timeline_seek(cursor);
                        let (parent, name) = curve.edit(&mut this.form[&owner]);
                        let keys = list(parent, name);
                        keys.push(key);
                        keys.sort_by_key(key_at);
                    }
                    Err(error) => this.error = Some(error),
                }
            });
            return body.child(nav.child(add));
        };
        let ease = current["ease"].as_str().unwrap_or("linear");
        let mut easing = style::actions().gap_1().child(hint("到下一点", self.palette));
        for (mode, name) in [("hold", "保持"), ("linear", "线性"), ("smooth", "平滑")] {
            let owner = scope.to_owned();
            easing = easing.child(self.fx_action(format!("{field}-{mode}"), name, window, cx,
                move |this, _| {
                    let (parent, name) = curve.edit(&mut this.form[&owner]);
                    parent[name][i]["ease"] = json!(mode);
                })
                .selected(ease == mode).when(ease == mode, |b| b.underline()));
        }
        let initial = current["value"].to_string();
        let value = self.live_field(&field, &format!("{title} · {cursor} 帧"), &initial, window, cx).flex_1();
        let delete = self.fx_action(format!("{field}-delete"), "删除点", window, cx, move |this, _| {
            this.fields.remove(&field);
            let (parent, name) = curve.edit(&mut this.form[&owner]);
            let keys = list(parent, name);
            keys.retain(|key| key_at(key) != at);
            if keys.is_empty() { parent.as_object_mut().unwrap().remove(name); }
        });
        body.child(nav).child(style::actions().items_end().child(value).child(delete)).child(easing)
    }

    fn effect_chain(&mut self, clip: &Value, scope: &str, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut bar = style::actions().gap_1();
        for &(kind, title, value) in EFFECTS {
            let owner = scope.to_owned();
            bar = bar.child(self.fx_action(format!("{scope}add-{kind}"), &format!("＋{title}"), window, cx, move |this, _| {
                append_effect(&mut this.form[&owner], kind, value);
            }));
        }
        let mut body = div().flex().flex_col().gap_1().flex_none().child(bar);
        let count = rows(&self.form[scope]["effects"]).len();
        for i in 0..count {
            let slot = &self.form[scope]["effects"][i];
            let effect = &slot["effect"];
            let name = EFFECTS.iter().find(|(k, _, _)| *k == kind(effect)).map_or(kind(effect), |(_, title, _)| *title).to_owned();
            let field = format!("{scope}effects/{}", id(slot));
            let bypass = effect["enabled"] == false;
            let open = slot["open"] == true;
            let n = rows(&effect["keys"]).len();
            let keys = format!("{} 关键帧 {n}", if open { "▾" } else { "▸" });
            let title = format!("{} · {name}{}", i + 1, if n > 0 { "基值" } else { "" });
            let initial = effect["value"].to_string();
            let mut row = style::actions().items_end().gap_1()
                .child(self.field(&field, &title, &initial, window, cx).w(px(88.)).flex_grow(1.));
            for (op, label) in [("keys", keys.as_str()), ("bypass", if bypass { "已旁路" } else { "旁路" }),
                ("up", "上移"), ("down", "下移"), ("remove", "移除")] {
                if (op == "up" && i == 0) || (op == "down" && i + 1 == count) { continue; }
                let owner = scope.to_owned();
                let field = field.clone();
                row = row.child(self.fx_action(format!("{field}-{op}"), label, window, cx, move |this, _| {
                    let chain = list(&mut this.form[&owner], "effects");
                    match op {
                        "up" => chain.swap(i, i - 1),
                        "down" => chain.swap(i, i + 1),
                        "keys" => chain[i]["open"] = json!(!open),
                        "bypass" => chain[i]["effect"]["enabled"] = json!(bypass),
                        _ => {
                            chain.remove(i);
                            let prefix = format!("{field}/");
                            this.fields.retain(|key, _| key != &field && !key.starts_with(&prefix));
                        }
                    }
                }).px_1().selected((op == "bypass" && bypass) || (op == "keys" && open)));
            }
            body = body.child(row);
            if open { body = body.child(self.curve_editor(clip, scope, Curve::Effect(i), &name, window, cx)); }
        }
        body
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playhead_keys_sample_the_source_curve_across_trim_edges() {
        let clip = json!({"start":120,"duration":6,"offset":11});
        let at = source_frame(&clip, 121);
        assert_eq!(at, 12);
        assert_eq!(sequence_frame(&clip, at), 121);
        for (ease, expected) in [("hold", 0.), ("linear", 8.), ("smooth", 5.)] {
            let keys = [json!({"at":18,"value":32}), json!({"at":10,"value":0,"ease":ease})];
            let key = new_key(&keys, at, |k| Ok(k.unwrap()["value"].as_f64().unwrap())).unwrap();
            assert_eq!(key, json!({"at":12,"value":expected,"ease":ease}));
        }
    }

    #[test]
    fn one_save_follows_reordered_slots_and_keeps_the_other_clip_fields() {
        let mut clip = json!({"id":"c", "offset":10, "x":7, "effects":[{"kind":"blur","value":2}]});
        let draft = json!({"source":{"effects":clip["effects"]}, "animation":{"x":[{"at":12,"value":0}]},
            "effects":[{"id":"second","effect":{"kind":"blur","value":3,"enabled":false}},
                       {"id":"first","effect":clip["effects"][0]}]});
        apply_draft(&mut clip, &draft, |key| match key {
            "animation/x/12" => Some("-24".into()), "effects/first" => Some("4.5".into()), _ => None,
        }).unwrap();
        assert_eq!(clip, json!({"id":"c", "offset":10, "x":7, "animation":{"x":[{"at":12,"value":-24.0}]},
            "effects":[{"kind":"blur","value":3,"enabled":false},{"kind":"blur","value":4.5}]}));
    }

    #[test]
    fn same_kind_effects_keep_their_own_key_drafts_through_bypass_and_reorder() {
        let mut clip = json!({"start":20, "offset":2.5, "animationShift":2.5, "effects":[
            {"kind":"brightness", "value":0, "keys":[{"at":6,"value":0.1}]},
            {"kind":"brightness", "value":0, "keys":[{"at":6,"value":0.2,"ease":"smooth"}]}
        ]});
        assert_eq!(source_frame(&clip, 21), 6);
        let draft = json!({"source":{"effects":clip["effects"]}, "effects":[
            {"id":"b","open":true,"effect":{"enabled":false,"kind":"brightness","value":0,"keys":clip["effects"][1]["keys"]}},
            {"id":"a","effect":clip["effects"][0]}
        ]});
        apply_draft(&mut clip, &draft, |field| match field {
            "effects/b/6" => Some("0.4".into()), "effects/a/6" => Some("-0.1".into()), _ => None,
        }).unwrap();
        assert_eq!(clip["effects"], json!([
            {"enabled":false,"kind":"brightness","value":0,"keys":[{"at":6,"value":0.4,"ease":"smooth"}]},
            {"kind":"brightness","value":0,"keys":[{"at":6,"value":-0.1}]}
        ]));
    }

    #[test]
    fn audio_edits_keep_newer_curves_when_the_inspector_is_collapsed() {
        let mut clip = json!({"animation":{"volume":[{"at":22,"value":0.5}]}});
        let draft = json!({"animation":{"volume":[{"at":4,"value":1}]},"denoise":true});
        apply_draft(&mut clip, &draft, |_| None).unwrap();
        assert_eq!(clip["animation"]["volume"][0]["at"], 22);
        assert_eq!(clip["denoise"], true);
        assert_eq!(number("pan", "-1").unwrap(), -1.);
        assert_eq!(number("pan", "+1").unwrap(), 1.);
        assert!(number("pan", "1.01").is_err());
        assert_eq!(number("bass", "-3.5").unwrap(), -3.5);
    }
}
