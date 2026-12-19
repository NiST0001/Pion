//! Keep edits tied to the actual track, clip, shot, frame or cue, even when
//! scrubbing changes the selection. Continuous edits share one revision.
use super::*;
use crate::controls::StatusHint;

mod autosave;
pub(super) use autosave::Autosave;
mod director;
mod effects;
pub(super) use effects::{EFFECTS, EffectAction};
mod color;
mod retime;
mod transitions;
mod cue;

const DELTA: &str = "video-fine-delta";
const FINE_EDITS: &[(&str, &str, &str)] = &[
    ("clip.ripple", "波纹", "调整右端，后续片段同向移动，保留间隙。"),
    ("clip.roll", "滚动", "与右侧紧邻片段共用的切点移动，两段总长保持。"),
    ("clip.slip", "滑移", "只移动素材入点和出点，时间轴位置与时长保持。"),
    ("clip.slide", "滑动", "整段移动，同步调整左右紧邻片段，三段总长保持。"),
];

fn hint(text: &str, p: NativePalette) -> Div {
    creation_hint(text, p).text_size(type_px(14.)).line_height(px(20.)).flex_none()
}

fn linked_tracks(seq: &Value, track: &Value, link: &str) -> String {
    rows(&seq["tracks"]).iter().filter(|t| id(t) != id(track) &&
        (owns(t, link) || rows(&t["clips"]).iter().any(|c| c["link"] == link)))
        .map(|t| format!("{}{}", label(&t["name"]), if t["locked"] == true { "（已锁定）" } else { "" }))
        .collect::<Vec<_>>().join("、")
}

fn ai_duration(source: &Value, track: &mut Value, old: i64, ui: &VideoState) -> Result<(), String> {
    if track["modelSpec"]["model"] != track["model"] { track.as_object_mut().unwrap().remove("modelSpec"); }
    let mut length = duration(track);
    if length == old { return Ok(()); }
    if ui.snap { length = snap_track_duration(source, track, length); }
    track["duration"] = json!(old);
    resize(track, length, ui.scale)
}

#[test]
fn shot_names_use_the_saved_name_or_the_current_shot_number() {
    assert_eq!(shot_name(&json!({"name":" "}), 1), "镜头 2");
    assert_eq!(shot_name(&json!({"name":"过桥"}), 0), "过桥");
}

fn shot_name(shot: &Value, index: usize) -> String {
    let name = label(&shot["name"]).trim();
    if name.is_empty() { format!("镜头 {}", index + 1) } else { name.to_owned() }
}

const VIDEO_MODES: &[(&str, &str)] = &[("references", "多素材参考"), ("animatic", "预演视频参考")];
pub(super) const AUDIO_MODES: &[(&str, &str)] = &[("tts", "配音"), ("music", "配乐"), ("sfx", "音效")];

impl CreationPanel {
    pub(super) fn prop_prefix(&self, subject: &Value) -> String {
        let group = if subject["kind"].is_string() { "track" } else if subject["text"].is_string() { "cue" }
            else if subject["at"].is_number() { "frame" } else if subject["prompt"].is_string() { "shot" } else { "clip" };
        let owner = if group == "track" { id(subject) } else { &self.video.track };
        format!("video:{}/", json!([self.video.project, self.video.sequence, owner, group, id(subject)]))
    }

    // The monitor renders before the inspector rebinds its fields after a save.
    pub(super) fn placement_number(&self, prefix: &str, clip: &Value, path: &str, cx: &App) -> Option<f64> {
        let key = format!("{prefix}{path}");
        let original = self.video.originals.get(&key)?;
        if *original != Self::prop_text(clip, path, self.sequence().map_or(1., fps)) { return None; }
        let value = self.fields.get(&key)?.read(cx).value();
        if value.trim().is_empty() { return Some(if matches!(path, "scale" | "opacity") { 1. } else { 0. }); }
        effects::number(path, &value).ok()
    }

    fn prop_text(subject: &Value, path: &str, rate: f64) -> String {
        if ai(subject) && matches!(path, "start" | "duration") {
            return ai_seconds(frame(&subject[path]), rate, path == "duration").to_string();
        }
        match path.split('/').fold(subject, |v, part| &v[part]) {
            Value::String(s) => s.clone(),
            Value::Number(n) => n.to_string(),
            _ if matches!(path, "volume" | "scale" | "opacity") => "1".into(),
            _ if matches!(path, "pan" | "bass" | "treble" | "x" | "y" | "rotation") => "0".into(),
            _ => String::new(),
        }
    }

    pub(super) fn prop(&mut self, subject: &Value, path: &str, title: &str, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let key = format!("{}{path}", self.prop_prefix(subject));
        let initial = Self::prop_text(subject, path, self.sequence().map_or(1., fps));
        if self.video.originals.get(&key) != Some(&initial) {
            self.fields.remove(&key);
            self.bodies.remove(&key);
            self.video.originals.insert(key.clone(), initial.clone());
        }
        if path.ends_with("prompt") || path == "text" {
            if title.is_empty() { return self.body_input(&key, &initial, window, cx).flex_none(); }
            self.body_field(&key, title, &initial, window, cx).flex_none()
        } else {
            let new = !self.fields.contains_key(&key);
            let editor = self.field(&key, title, &initial, window, cx).flex_none();
            if matches!(path, "x" | "y" | "scale" | "rotation" | "opacity") {
                use gpui_base::input::InputEvent;
                if new {
                    cx.subscribe(&self.fields[&key], |this, _, event: &InputEvent, cx| {
                        if matches!(event, InputEvent::Change) {
                            // Typing returns from the saved still to the local poster.
                            this.video.preview_revision = None;
                            cx.notify();
                        }
                    }).detach();
                }
                // Keep the real input mounted: removing a focused field would blur and cancel the drag.
                if let Some(value) = self.placement_readout(subject, path, window, cx) {
                    let readout = div().absolute().inset_0().flex().flex_col().gap_1().child(title.to_owned())
                        .child(div().flex_1().min_w_0().flex().items_center().px_2().text_size(type_px(18.))
                            .child(div().min_w_0().truncate().child(value)));
                    return div().relative().min_w_0().flex_none().child(editor.opacity(0.)).child(readout);
                }
            }
            editor
        }
    }

    fn prop_row(&mut self, v: &Value, params: &[(&str, &str)], window: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut row = style::actions().flex_none();
        for &(path, title) in params {
            row = row.child(self.prop(v, path, title, window, cx).w(px(82.)).flex_grow(1.)
                .text_size(type_px(14.)).line_height(px(18.)));
        }
        row
    }

    fn clip_time(&mut self, clip: &Value, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let fields = self.prop_row(clip, &[("start", "起点 / 秒"), ("duration", "时长 / 秒")], window, cx);
        let read = |key: &str| self.value(&format!("{}{key}", self.prop_prefix(clip)), cx).trim().parse::<i64>().ok();
        let summary = match (read("start"), read("duration")) {
            (Some(a), Some(n)) if a >= 0 && n > 0 => a.saturating_add(n).to_string(),
            _ => "—".to_owned(),
        };
        div().flex().items_center().gap_2().min_w_0().flex_none()
            .child(fields.flex_1().min_w_0().gap_1())
            .child(div().flex_none().flex().flex_col().min_w(px(58.)).text_right().line_height(px(18.))
                .child(studio::caption("结束 / 秒", self.palette)).child(style::CodeText(div().child(summary))))
    }

    fn collect_props(&self, subject: &mut Value, cx: &App) -> Result<(), String> {
        let prefix = self.prop_prefix(subject);
        let seq = self.sequence().ok_or("请选择视频")?;
        self.collect_direction(&prefix, subject, cx)?;
        for (key, original) in self.video.originals.range(prefix.clone()..).take_while(|(k, _)| k.starts_with(&prefix)) {
            if !self.fields.contains_key(key) && !self.bodies.contains_key(key) { continue; }
            let value = self.value(key, cx);
            let path = &key[prefix.len()..];
            if value == *original || *original != Self::prop_text(subject, path, fps(seq)) { continue; }
            if ai(subject) && matches!(path, "start" | "duration") {
                let n = value.trim().parse::<i64>().map_err(|_| "请填写整数秒")?;
                if n < 0 || (path == "duration" && n == 0) { return Err("起点至少为 0 秒，时长至少为 1 秒".into()); }
                subject[path] = json!(seconds_to_frames(seq, n as f64));
                continue;
            }
            if path == "duration" && subject["text"].is_string() && value.trim().is_empty() {
                subject.as_object_mut().unwrap().remove("duration");
                continue;
            }
            let (parent, field) = match path.rsplit_once('/') {
                Some((base, field)) => (base.split('/').fold(&mut *subject, |v, part| &mut v[part]), field),
                None => (&mut *subject, path),
            };
            if value.trim().is_empty() && !matches!(field, "name" | "text" | "prompt" | "at" | "start" | "duration" | "offset") {
                if let Some(obj) = parent.as_object_mut() { obj.remove(field); }
                continue;
            }
            parent[field] = match field {
                "offset" => {
                    let n = effects::number(field, &value)?;
                    if n < 0. { return Err("源入点至少为 0 帧".into()); }
                    if parent[field].as_f64() == Some(n) { continue; }
                    json!(n)
                }
                "seed" => json!(value.trim().parse::<i64>().map_err(|_| "随机种子请填写整数")?),
                "at" | "start" | "duration" | "fadeIn" | "fadeOut" => {
                    let n = value.trim().parse::<i64>().map_err(|_| "请填写整数帧数")?;
                    if n < 0 || (field == "duration" && n == 0) { return Err("起点至少为 0，时长至少为 1 帧".into()); }
                    json!(n)
                }
                "volume" | "scale" | "opacity" | "x" | "y" | "rotation" | "pan" | "bass" | "treble" => {
                    json!(effects::number(field, &value)?)
                }
                _ => json!(value),
            };
        }
        Ok(())
    }

    fn edited_sequence(&self, cx: &App) -> Result<(Value, Vec<Value>), String> {
        let source = self.sequence().ok_or("请选择视频")?;
        let key = &self.video.track;
        let original = subject(source, key).ok_or("请选择片段或轨道")?;
        let mut seq = source.clone();
        if ai(original) && let Some(lane) = list(&mut seq, "tracks").iter_mut().find(|t| owns(t, key)) {
            self.collect_props(lane, cx)?;
        }
        let track = subject_mut(&mut seq, key).ok_or("请选择片段或轨道")?;
        self.collect_props(track, cx)?;
        let mut edits = Vec::new();
        for group in ["shots", "frames", "cues", "clips"] {
            let Some(items) = track.get_mut(group).and_then(Value::as_array_mut) else { continue };
            for (before, item) in rows(&original[group]).iter().zip(items) {
                self.collect_props(item, cx)?;
                if group == "clips" {
                    self.collect_effects(item, cx)?;
                    self.collect_color(item, cx)?;
                    self.collect_transition(item, cx)?;
                    if let Some(stream) = self.stream_choice(item) { item["stream"] = json!(stream); }
                    retime::clip_edits(&self.video.track, before, item, self.edited_rates(before, cx)?, &mut edits);
                }
            }
        }
        if ai(track) {
            if kind(track) == "aiVideo" && track["model"] != original["model"] && original["model"].is_string() {
                for key in ["modelSpec", "options", "resolution", "ratio", "seed", "generateAudio"] {
                    if track[key] == original[key] { track.as_object_mut().unwrap().remove(key); }
                }
            }
            self.collect_effects(track, cx)?;
            ai_duration(source, track, duration(original), &self.video)?;
            if kind(track) == "aiVideo" && (start(track), duration(track)) != (start(original), duration(original)) {
                let (at, length) = (start(track), duration(track));
                set_range(&mut seq, &self.video.track, None, at, length, None)?;
            }
        }
        Ok((seq, edits))
    }

    pub(super) fn track_actions(&self, track: &Value, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut actions = style::actions().gap_1().flex_none();
        for (prop, title, inverse) in [("locked", "锁定", "解锁"), ("hidden", "隐藏", "显示"),
            ("muted", "静音", "取消静音"), ("solo", "独奏", "取消独奏")] {
            if (prop == "hidden" && audio(track)) || (matches!(prop, "muted" | "solo") && !audio(track)) { continue; }
            let value = track[prop] == true;
            actions = actions.child(self.action(format!("video-toggle-{prop}"), if value { inverse } else { title }, window, cx,
                move |this, cx| this.timeline_command("track.set", json!({(prop):!value}), cx))
                .selected(value).px_2());
        }
        if track["locked"] == true { return actions; }
        for (step, title) in [(-1isize, "上移"), (1, "下移")] {
            let key = id(track).to_owned();
            actions = actions.child(self.action(format!("video-order-{step}"), title, window, cx, move |this, cx| {
                this.video_edit(cx, |seq| {
                    let tracks = list(seq, "tracks");
                    let i = tracks.iter().position(|t| id(t) == key).ok_or("请选择轨道")?;
                    let j = i.saturating_add_signed(step).min(tracks.len() - 1);
                    tracks.swap(i, j);
                    Ok(())
                });
            }).px_2());
        }
        actions.child(self.action("video-remove-track", "移除轨道", window, cx,
            |this, cx| this.timeline_command("track.remove", json!({}), cx)).px_2())
    }

    fn versions(&self, t: &Value, rate: f64, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut bar = style::actions().flex_none();
        let locked = self.sequence().and_then(|s| owner(s, id(t))).is_some_and(|lane| lane["locked"] == true);
        if !locked && t["selectedId"].is_string() {
            let preview = t["preview"] == true;
            if !audio(t) {
                bar = bar.child(self.action("video-preview", if preview { "使用生成结果" } else { "使用分镜" }, window, cx,
                    move |this, cx| this.track_edit(cx, |t| { t["preview"] = json!(!preview); Ok(()) })));
            }
            bar = bar.child(self.action("video-convert", "转为素材片段", window, cx,
                |this, cx| this.timeline_command("version.convert", json!({}), cx)));
        }
        let versions = rows(&t["versions"]);
        let (mut bar, items) = if kind(t) == "aiVideo" && !versions.is_empty() && contains(t, self.video.cursor) {
            self.compare_controls(bar, compare::Target::Versions, rate, window, cx)
        } else { (bar, &Value::Null) };
        for (i, version) in versions.iter().enumerate() {
            let key = label(version).to_owned();
            let item = find(items, &key);
            let chosen = *version == t["selectedId"] && t["preview"] != true;
            let mut label = format!("{}版本 {}", if chosen { "✓ " } else { "" }, i + 1);
            if item.is_none() && let Some(seconds) = find(&self.data["project"]["assets"], &key).and_then(|a| a["duration"].as_f64()) {
                label.push_str(&format!(" · {seconds:.3} 秒"));
            }
            if locked {
                bar = compare::readonly(bar, item, label);
                continue;
            }
            let mut button = self.action(format!("video-version-{i}"), &label, window, cx,
                move |this, cx| this.timeline_command("version.select", json!({"assetId":key}), cx)).selected(chosen);
            if chosen {
                let detail = if audio(t) { "拖至音频轨" } else { "拖至视频轨，关联原声同步移动" };
                let forced = self.palette == NativePalette::Contrast;
                button = self.video_asset_source(button, t, cx).accessibility_label(format!("{label} · {detail}"))
                    .tooltip(move |_, cx| cx.new(|_| StatusHint(detail.into(), forced)).into());
            }
            if let Some(asset) = find(&self.data["project"]["assets"], super::label(version)) {
                button = self.asset_source(button, asset, cx);
            }
            bar = compare::choice(bar, item, button);
        }
        bar
    }

    fn mark_actions(&self, group: &'static str, mark: &Value, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut actions = style::actions().flex_none();
        let key = id(mark).to_owned();
        let remove = match group {
            "shots" => "移除切点",
            "frames" => "移除预览帧",
            _ => "移除音频标记",
        };
        if group == "frames" {
            let current = mark["submit"] == true;
            let id = key.clone();
            actions = actions.child(self.action("video-mark-submit", if current { "仅本机预演" } else { "加入参考" }, window, cx,
                move |this, cx| this.track_edit(cx, |t| {
                    if let Some(m) = list(t, group).iter_mut().find(|m| m["id"] == id) { m["submit"] = json!(!current); }
                    Ok(())
                })).px_2());
        }
        actions.child(self.action(format!("video-remove-{group}-{key}"), remove, window, cx,
            move |this, cx| this.track_edit(cx, |t| { list(t, group).retain(|m| id(m) != key); Ok(()) })).px_2())
    }

    fn storyboard(&mut self, t: &Value, rate: f64, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let local = self.video.cursor - start(t);
        let mut body = div().flex().flex_col().gap_2().flex_none();
        let mut navigation = style::actions().gap_1().flex_none();
        if audio(t) {
            let add = match label(&t["mode"]) { "tts" => "＋ 台词", "sfx" => "＋ 音效", _ => "＋ 音乐" };
            navigation = navigation.child(self.action("video-add-cue", add, window, cx, |this, cx| {
                // An explicit ID lets two cues begin on the same frame.
                let Some(t) = this.sequence().and_then(|seq| subject(seq, &this.video.track)) else { return };
                let at = this.video.cursor - start(t);
                if !(0..duration(t)).contains(&at) { this.error = Some("请把播放头移到选中片段内".into()); return; }
                this.timeline_command("cue.set", json!({"id":uid(), "at":at, "text":""}), cx);
            }));
        }
        let current_shot = shot_at(t, local);
        for (group, prefix) in [("shots", "镜"), ("frames", "帧"), ("cues", "音")] {
            for (i, mark) in rows(&t[group]).iter().enumerate() {
                let at = frame(&mark[if group == "shots" { "start" } else { "at" }]);
                let time = start(t) + at;
                let shot = group == "shots";
                let current = if shot { current_shot.is_some_and(|s| id(s) == id(mark)) } else { at == local };
                let name = if shot { shot_name(mark, i) } else { format!("{prefix}{}", i + 1) };
                let text = format!("{name} · {:.2}s{}", at as f64 / rate, if at >= duration(t) { " 段外" } else { "" });
                let mut button = self.action(format!("video-jump-{group}-{i}"), &text, window, cx,
                    move |this, _| this.timeline_seek(time)).selected(current).when(current, |b| b.underline());
                if shot {
                    let key = self.prop_prefix(mark);
                    button = button.h(px(42.)).px_3().text_size(type_px(18.)).truncate()
                        .on_mouse_down(gpui::MouseButton::Right, cx.listener(move |this, _, window, cx| {
                            if !this.ready() || this.settings_composing(window, cx) { return; }
                            this.timeline_seek(time);
                            this.form["renameShot"] = json!(key);
                            this.form["focusShotName"] = json!(true);
                            cx.stop_propagation();
                            cx.notify();
                        }));
                } else { button = button.px_1().text_size(type_px(14.)); }
                navigation = navigation.child(button);
            }
        }
        body = body.child(navigation);
        let mode = label(&t["mode"]);
        for (i, cue) in rows(&t["cues"]).iter().enumerate() {
            let at = frame(&cue["at"]);
            if local != at && !(at < local && local - at < duration(cue)) { continue; }
            let kind = match mode { "tts" => "台词", "sfx" => "音效", _ => "音乐" };
            let voice = if mode == "tts" { "指定音色 · 留空沿用实体" } else { "音色提示 · 留空沿用实体" };
            body = body.child(self.prop(cue, "text", &format!("{kind} {} · @名称·变体", i + 1), window, cx))
                .child(self.prop_row(cue, &[("at", "段内起帧"), ("duration", "时长（帧，可空）")], window, cx))
                .child(self.direction(cue, false, window, cx))
                .child(self.cue_presets(t, cue, window, cx))
                .child(self.prop(cue, "voice", voice, window, cx))
                .child(self.mark_actions("cues", cue, window, cx));
        }
        let materials = mode != "animatic";
        if let Some(shot) = current_shot {
            let index = rows(&t["shots"]).iter().position(|s| id(s) == id(shot)).unwrap_or_default();
            let prefix = self.prop_prefix(shot);
            if self.form["renameShot"] == prefix {
                let field = self.prop(shot, "name", "镜头名称", window, cx);
                if self.form["focusShotName"].take() == true {
                    self.fields[&format!("{prefix}name")].update(cx, |input, cx| {
                        input.set_selected_range(0..input.value().len(), cx);
                        input.focus(window, cx);
                    });
                }
                body = body.child(div().flex().items_end().gap_1().child(field.flex_1())
                    .child(self.action("shot-name-done", "完成", window, cx, |this, cx| {
                        this.form["renameShot"] = Value::Null;
                        this.flush_properties(cx);
                    })));
            }
            let title = format!("{}提示词", shot_name(shot, index));
            let prompt = self.prop(shot, "prompt", "", window, cx);
            body = body.child(self.section("shot-prompt", &title, false, prompt, window, cx));
            if start(shot) != 0 { body = body.child(self.prop(shot, "start", "切镜位置（段内帧）", window, cx)); }
            body = body.child(self.direction(shot, materials, window, cx))
                .when(start(shot) != 0, |d| d.child(self.mark_actions("shots", shot, window, cx)));
            let next = rows(&t["shots"]).iter().map(start).filter(|&s| s > local).min().unwrap_or(duration(t));
            for mark in rows(&t["frames"]) {
                let at = frame(&mark["at"]);
                if !(start(shot)..next).contains(&at) { continue; }
                let asset = find(&self.data["project"]["assets"], label(&mark["assetId"]));
                let name = asset.map(|a| label(&a["name"])).unwrap_or("失效图片");
                let title = div().child(format!("{:.2}s · {name}", at as f64 / rate));
                let title = if let Some(a) = asset {
                    self.linked(title.id(format!("frame-ref-{}", mark["id"])).underline(), crate::creation::links::asset_link(a), cx).into_any_element()
                } else { title.into_any_element() };
                body = body.child(div().flex().flex_col().gap_1().flex_none()
                    .child(title)
                    .child(self.reference_actions(t, mark, window, cx)));
            }
        }
        if let Some(f) = rows(&t["frames"]).iter().find(|f| frame(&f["at"]) == local) {
            let title = if f["submit"] == true { "关键帧 · 已加入参考" } else { "关键帧 · 主图仅本机预演" };
            body = body.child(self.prop(f, "prompt", title, window, cx))
                .child(self.prop(f, "at", "关键帧位置（段内帧）", window, cx))
                .child(self.direction(f, materials, window, cx))
                .child(self.mark_actions("frames", f, window, cx));
        }
        body
    }

    fn ai_props(&mut self, t: &Value, rate: f64, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut modes = style::actions().gap_1().flex_none();
        let mode = t["mode"].as_str().unwrap_or(if audio(t) { "music" } else { "references" });
        for &(value, name) in if audio(t) { AUDIO_MODES } else { VIDEO_MODES } {
            let active = mode == value;
            let clear = (value == "animatic" && t["modelSpec"].is_object() && !providers::accepts_video(&t["modelSpec"]))
                .then(|| self.prop_prefix(t));
            let title = if active { format!("✓ {name}") } else { name.to_owned() };
            modes = modes.child(self.action(format!("video-mode-{value}"), &title, window, cx,
                move |this, cx| {
                    if let Some(prefix) = &clear {
                        for key in ["model", "resolution", "seed"] { this.fields.remove(&format!("{prefix}{key}")); }
                    }
                    this.track_edit(cx, |t| {
                        t["mode"] = json!(value);
                        if clear.is_some() {
                            providers::reset_video_model(t);
                        }
                        Ok(())
                    });
                }).selected(active).px_2());
        }
        let note = match mode {
            "tts" | "music" | "sfx" => "本地编排，可关联录音或音频文件。",
            "animatic" => "将提交无声分镜视频、另附原件及实体的图片、声音和视频。",
            _ => "手选素材与实体的图片、声音和视频一起提交。",
        };
        let title = match mode {
            "tts" if rows(&t["cues"]).is_empty() => "台词 · @名称 或 @名称·变体",
            "tts" => "片段说明与默认角色 · 仅朗读分条台词",
            _ => "片段描述 · @名称 或 @名称·变体",
        };
        let mut body = div().flex().flex_col().gap_2().min_w_0().flex_none()
            .child(self.clip_time(t, window, cx))
            .child(modes);
        if !audio(t) { body = body.child(self.model_controls(t, window, cx)); }
        body = body.child(self.prop(t, "director/prompt", title, window, cx))
            .child(self.direction(t, mode == "references", window, cx))
            .child(studio::caption(note, self.palette))
            .child(self.storyboard(t, rate, window, cx));
        if t["selectedId"].is_string() || !rows(&t["versions"]).is_empty() {
            let versions = self.versions(t, rate, window, cx);
            body = body.child(self.section("video-versions", "生成版本", false, versions, window, cx));
        }
        body
    }

    pub(super) fn audio_switch(&self, t: &Value, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut sound = style::actions().gap_1().child("同步音频");
        for (value, name) in [(None, "默认"), (Some(true), "开"), (Some(false), "关")] {
            sound = sound.child(self.action(format!("video-sound-{name}"), name, window, cx, move |this, cx| {
                this.track_edit(cx, |track| {
                    if let Some(value) = value { track["generateAudio"] = json!(value); }
                    else { track.as_object_mut().unwrap().remove("generateAudio"); }
                    Ok(())
                });
            }).selected(t["generateAudio"].as_bool() == value).px_2());
        }
        sound
    }

    fn fine_controls(&mut self, t: &Value, clip: &Value, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut controls = style::actions().gap_1().flex_none().items_end()
            .child(self.field(DELTA, "精剪位移（帧）", "+1", window, cx).w(px(118.)).flex_grow(1.));
        for value in ["-1", "+1"] {
            controls = controls.child(style::action(format!("video-delta-{value}"), value, self.ready(),
                self.wire.scope().epoch, self.palette, window, cx).px_2().accessibility_label(format!("设为 {value} 帧"))
                .on_click(cx.listener(move |this, _, window, cx| {
                    if this.ready() { this.fields[DELTA].update(cx, |input, cx| input.set_value(value, window, cx)); }
                })));
        }
        let mut edits = style::actions().gap_1().flex_none();
        for &(op, title, detail) in FINE_EDITS {
            if op == "clip.slip" && self.is_still(t, clip) { continue; }
            let (track, key) = (id(t).to_owned(), id(clip).to_owned());
            let forced = self.palette == NativePalette::Contrast;
            edits = edits.child(self.action(format!("video-{op}-{track}-{key}"), title, window, cx, move |this, cx| {
                match fine_command(&track, &key, op, &this.value(DELTA, cx)) {
                    Ok(edit) => this.timeline_batch(vec![edit], cx),
                    Err(error) => this.error = Some(error),
                }
            }).px_2().text_size(type_px(16.)).accessibility_label(format!("{title} · {detail}"))
                .tooltip(move |_, cx| cx.new(|_| StatusHint(detail.into(), forced)).into()));
        }
        div().flex().flex_col().gap_1().flex_none().child(controls).child(edits)
            .child(hint("正值向后，负值向前。波纹和滚动调整右切点。", self.palette))
    }

    fn stream_choice(&self, clip: &Value) -> Option<i64> {
        let draft = &self.form[&format!("stream:{}", self.prop_prefix(clip))];
        if draft["assetId"] != clip["assetId"] || draft["source"] != frame(&clip["stream"]) { return None; }
        draft["choice"].as_i64().filter(|&n| n != frame(&clip["stream"]))
    }

    fn stream_choices(&self, clip: &Value, count: i64, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let source = frame(&clip["stream"]);
        let current = self.stream_choice(clip).unwrap_or(source);
        let scope = format!("stream:{}", self.prop_prefix(clip));
        let mut bar = style::actions().gap_1().flex_none();
        for n in 0..count {
            let scope = scope.clone();
            let asset = clip["assetId"].clone();
            let title = format!("{}音流 {}", if current == n { "✓ " } else { "" }, n + 1);
            bar = bar.child(self.property_action(format!("{scope}{n}"), &title, window, cx, move |this, _| {
                this.form[&scope] = json!({"assetId":asset,"source":source,"choice":n});
            }).selected(current == n).px_2());
        }
        bar
    }

    fn clip_props(&mut self, t: &Value, clip: &Value, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut actions = style::actions().gap_1().flex_none();
        let mut body = div().flex().flex_col().gap_2().flex_none();
        let linked = clip["link"].is_string();
        let paired = self.generated_sound(clip);
        if !paired {
            let key = id(clip).to_owned();
            actions = actions.child(self.action(format!("video-clip.split-{key}"), "切分", window, cx,
                |this, cx| this.cut_at_cursor(None, true, cx)).px_2())
                .child(self.action(format!("video-clip.remove-{key}"), if linked { "移除关联片段" } else { "移除片段" }, window, cx,
                    move |this, cx| this.timeline_command("clip.remove", json!({"id":key}), cx)).px_2());
            let timing = [("start", "起帧"), ("duration", "时长 / 帧"), ("offset", "源入帧")];
            body = body.child(self.prop_row(clip, &timing[..if self.is_still(t, clip) { 2 } else { 3 }], window, cx));
        }
        if linked {
            let key = id(clip).to_owned();
            actions = actions.child(self.action(format!("video-unlink-{key}"), "解除音画关联", window, cx,
                move |this, cx| this.timeline_command("clip.unlink", json!({"id":key}), cx)).px_2());
        }
        body = body.child(actions);
        let fades = self.prop_row(clip, &[("fadeIn", "淡入（帧）"), ("fadeOut", "淡出（帧）")], window, cx);
        if audio(t) {
            body = body.child(self.prop(clip, "volume", "音量倍数", window, cx));
        } else {
            let transform = self.prop_row(clip, &[("scale", "缩放"), ("opacity", "不透明度"), ("rotation", "旋转角度"), ("x", "水平偏移"), ("y", "垂直偏移")], window, cx);
            body = body.child(self.section("clip-placement", "画面变换", true, transform, window, cx));
        }
        body = body.child(self.section("clip-fades", "淡入与淡出", false, fades, window, cx));
        if !paired {
            let fine = self.fine_controls(t, clip, window, cx);
            body = body.child(self.section("clip-trim", "精细剪辑", false, fine, window, cx));
            if !self.is_still(t, clip) { body = body.child(self.clip_retime(clip, window, cx)); }
        }
        if !audio(t) {
            body = body.child(self.clip_transition(clip, window, cx)).child(self.clip_color(clip, window, cx));
        }
        body
    }

    pub(super) fn video_inspector(&mut self, seq: &Value, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let heading = studio::heading("属性").text_size(type_px(17.)).flex_none();
        let Some(lane) = owner(seq, &self.video.track) else {
            return pane(self.palette, cx).child(heading)
                .child(hint("添加轨道或插入片段后，在这里调整属性。", self.palette));
        };
        let t = find(&lane["generations"], &self.video.track).unwrap_or(lane);
        let mut panel = pane(self.palette, cx).child(div().min_w_0().flex().flex_none().items_center().gap_2()
            .child(heading).child(studio::caption(label(&t["name"]), self.palette).flex_1().min_w_0().truncate())
            .when(kind(t) == "aiVideo" && lane["locked"] != true, |d| d.child(self.preview_button(window, cx))));
        if kind(t) == "aiAudio" && lane["locked"] != true {
            panel = panel.child(self.action("video-audio-prepare", "创建本地编排", window, cx, Self::prepare_audio));
        }
        let clip = self.picked_block(lane).filter(|c| !ai(c)).or_else(|| clip_at(t, self.video.cursor));
        let block = clip.or_else(|| ai(t).then_some(t)).filter(|_| lane["locked"] != true);
        let front = block.filter(|c| self.form["videoEffectFocus"] == format!("fx:{}", self.prop_prefix(c)));
        let mut props = pane_scroll(format!("video-props-{}-{}", id(t), front.map(id).unwrap_or_default()), window, cx, None).gap_2().text_size(type_px(15.));
        if let Some(c) = block {
            props = props.child(self.prop(c, "name", "片段名称", window, cx));
        }
        if let Some(c) = front {
            props = props.child(self.clip_effects(c, audio(t), window, cx));
        }
        let source = clip.map(|c| &c["assetId"]).unwrap_or(&t["selectedId"]);
        if let Some(asset) = source.as_str().and_then(|key| find(&self.data["project"]["assets"], key)) {
            if let Some(seconds) = asset["duration"].as_f64() {
                let length = seconds_to_frames(seq, seconds).max(1);
                props = props.child(hint(&format!("原始时长 {seconds:.3} 秒 · 按视频帧率计 {length} 帧"), self.palette));
            }
            let block = clip.unwrap_or(t);
            if kind(asset) != "image" && t["preview"] != true && contains(block, self.video.cursor) {
                let local = self.video.cursor - start(block);
                let spans = speed_spans(clip.unwrap_or(&t["resultTiming"]), duration(block));
                if let Some(span) = spans.iter().rfind(|s| s.at <= local as f64) {
                    let source = if audio(t) { format!("源音频 {:.3} 秒", span.source_at(local as f64) / fps(seq)) }
                        else {
                            let n = span.picture(local);
                            format!("源画面第 {n} 帧（{:.3} 秒，按视频帧率）", n as f64 / fps(seq))
                        };
                    props = props.child(hint(&format!("第 {} 帧 → {source} · ×{}", self.video.cursor, span.speed), self.palette));
                }
            }
            let count = frame(&asset["audioStreams"]);
            if count > 1 && audio(t) && lane["locked"] != true && let Some(c) = clip {
                props = props.child(self.stream_choices(c, count, window, cx));
            }
        }
        let link = if kind(t) == "aiVideo" { Some(id(t)) } else { clip.and_then(|c| c["link"].as_str()) };
        if let Some(link) = link {
            let names = linked_tracks(seq, t, link);
            if !names.is_empty() {
                let text = if clip.is_some_and(|c| self.generated_sound(c)) { "AI 原声随画面同步，解除关联后可单独剪辑" }
                    else if ai(t) { "原声跟随该片段的时长和位置" } else { "音画同步剪辑；解除关联将拆开整组" };
                props = props.child(hint(&format!("{text}：{names}"), self.palette));
            }
        }
        if lane["locked"] == true {
            props = props.child(hint("轨道已锁定，解锁后可编辑。", self.palette));
            if ai(t) { props = props.child(self.versions(t, fps(seq), window, cx)); }
        } else {
            if ai(t) { props = props.child(self.ai_props(t, fps(seq), window, cx)); }
            else if let Some(c) = clip { props = props.child(self.clip_props(t, c, window, cx)); }
            if let Some(c) = block.filter(|_| front.is_none()) {
                props = props.child(self.clip_effects(c, audio(t), window, cx));
            }
        }
        if ai(t) {
            let args = json!({"sequenceId":id(seq), "trackId":id(t)});
            let transfer = self.transfer_row(args, window, cx);
            props = props.child(self.section("video-transfer", "发送当前生成片段", false, transfer, window, cx));
        }
        panel.child(props)
    }
}

#[cfg(test)]
#[test]
fn inspector_snaps_only_an_edited_length_to_the_current_model() {
    let seq = json!({"fps":30000,"fpsDen":1001});
    let ui = VideoState { snap:true, scale:true, ..Default::default() };
    let mut track = json!({"model":"m","modelSpec":{"model":"m","durations":[5,10]},"duration":205,"frames":[{"at":41}]});
    ai_duration(&seq, &mut track, 205, &ui).unwrap();
    assert_eq!(duration(&track), 205);
    track["duration"] = json!(240);
    ai_duration(&seq, &mut track, 205, &ui).unwrap();
    assert_eq!((duration(&track), frame(&track["frames"][0]["at"])), (300, 60));
    track["model"] = json!("custom");
    track["duration"] = json!(241);
    ai_duration(&seq, &mut track, 300, &ui).unwrap();
    assert!(track.get("modelSpec").is_none());
    assert_eq!(duration(&track), 240);
}
