//! Subtitle positions are sequence frames. Keep the editor on its chosen cue while scrubbing.
use pion_native_dev::scroll::SmoothViewport;
use super::*;

fn number(input: &str, minimum: i64) -> Result<i64, String> {
    input.trim().parse().ok().filter(|&n| n >= minimum)
        .ok_or_else(|| "起帧请填非负整数，时长和字号请填正整数".into())
}

fn caption_style(value: impl Fn(&str) -> String) -> Result<Value, String> {
    let mut style = json!({});
    let size = value("size");
    if !size.trim().is_empty() { style["size"] = json!(number(&size, 1)?); }
    let color = value("color");
    let color = color.trim();
    if !color.is_empty() {
        if !color.strip_prefix('#').is_some_and(|s| s.len() == 6 && s.bytes().all(|c| c.is_ascii_hexdigit())) {
            return Err("字幕颜色请用 #RRGGBB，例如 #FFFFFF".into());
        }
        style["color"] = json!(color);
    }
    Ok(style)
}

fn apply_style(cue: &mut Value, style: &Value) {
    for key in ["size", "color"] {
        if style[key].is_null() { cue.as_object_mut().unwrap().remove(key); }
        else { cue[key] = style[key].clone(); }
    }
}

// Build the palette on open. Saved cues are the project's reusable styles, even after reopening it.
fn caption_templates(seq: &Value, sequences: &Value) -> Value {
    let edge = frame(&seq["width"]).min(frame(&seq["height"]));
    let size = |lines: i64| ((edge + lines / 2) / lines).max(1);
    let presets = [
        ("默认对白", json!({})), ("双语小字", json!({"size":size(26)})),
        ("旁白蓝", json!({"size":size(22), "color":"#ACE4FF"})),
        ("强调金", json!({"size":size(16), "color":"#FFD45C"})),
    ];
    let mut templates = json!(presets);
    let mut used = BTreeMap::new();
    for cue in rows(sequences).iter().flat_map(|seq| rows(&seq["captions"])) {
        used.entry((cue["size"].as_i64(), cue["color"].as_str())).or_insert(cue);
    }
    for ((size, color), cue) in used {
        let mut style = json!({});
        apply_style(&mut style, cue);
        if presets.iter().any(|(_, preset)| preset == &style) { continue; }
        let size = size.map_or_else(|| "自动".to_owned(), |n| format!("{n} px"));
        let title = format!("{size} · {}", color.unwrap_or("默认白"));
        templates.as_array_mut().unwrap().push(json!([title, style]));
    }
    templates
}

fn edited_caption(mut cue: Value, value: impl Fn(&str) -> String) -> Result<Value, String> {
    let text = value("text");
    if text.trim().is_empty() { return Err("请填写字幕正文".into()); }
    cue["text"] = json!(text);
    cue["start"] = json!(number(&value("start"), 0)?);
    cue["duration"] = json!(number(&value("duration"), 1)?);
    apply_style(&mut cue, &caption_style(value)?);
    Ok(cue)
}

fn field_text(v: &Value) -> String {
    match v { Value::Number(n) => n.to_string(), _ => label(v).to_owned() }
}

// Alignment changes the draft. The out point, like SRT/VTT's end, is exclusive.
enum Fill { Move, In, Out, Fit(i64, i64), Style(Value) }

impl Fill {
    fn fields(&self, at: i64, value: impl Fn(&str) -> String) -> Result<[(&'static str, String); 2], String> {
        let from = || number(&value("start"), 0);
        let length = || number(&value("duration"), 1);
        let (start, duration) = match self {
            Self::Move => (at, length()?),
            Self::In => (at, from()? + length()? - at),
            Self::Out => { let start = from()?; (start, at - start) }
            Self::Fit(start, duration) => (*start, *duration),
            Self::Style(style) => return Ok(["size", "color"].map(|key| (key, field_text(&style[key])))),
        };
        if duration < 1 { return Err("字幕出点须晚于入点".into()); }
        Ok([("start", start.to_string()), ("duration", duration.to_string())])
    }
}

fn edit_texts(cues: &mut [Value], edit: impl Fn(&Value) -> Option<String>) -> Result<(), String> {
    let mut changed = false;
    for (i, cue) in cues.iter_mut().enumerate() {
        let Some(updated) = edit(cue) else { continue };
        if updated == label(&cue["text"]) { continue; }
        if updated.trim().is_empty() { return Err(format!("第 {} 条字幕正文为空", i + 1)); }
        cue["text"] = json!(updated);
        changed = true;
    }
    if !changed { return Err("没有改动的字幕正文".into()); }
    Ok(())
}

fn shift_all(cues: &mut [Value], delta: i64) -> Result<(), String> {
    for cue in cues {
        let at = start(cue) + delta;
        if at < 0 { return Err("整体前移超出视频起点".into()); }
        cue["start"] = json!(at);
    }
    Ok(())
}

impl CreationPanel {
    fn caption_tools(&self, scope: &str, prefix: &str, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let clipboard = format!("{scope}/style");
        let mut fills = vec![("移到播放头", Fill::Move), ("入点对齐播放头", Fill::In), ("出点对齐播放头", Fill::Out)];
        let seq = self.sequence();
        if let Some(track) = seq.and_then(|seq| subject(seq, &self.video.track)) {
            let local = self.video.cursor - start(track);
            if let Some(clip) = clip_at(track, self.video.cursor) {
                fills.push(("对齐片段", Fill::Fit(start(clip), duration(clip))));
            } else if contains(track, self.video.cursor) && let Some(shot) = shot_at(track, local) {
                let out = rows(&track["shots"]).iter().map(start).filter(|&n| n > local).min()
                    .unwrap_or(duration(track)).min(duration(track));
                fills.push(("对齐镜头", Fill::Fit(start(track) + start(shot), out - start(shot))));
            }
        }
        if self.form[&clipboard].is_object() { fills.push(("粘贴样式", Fill::Style(self.form[&clipboard].clone()))); }
        let fill_button = |title: &str, fill: Fill, window: &mut Window, cx: &mut Context<Self>| {
            let prefix = prefix.to_owned();
            style::action(format!("{prefix}/{title}"), title.to_owned(), self.ready(), self.wire.scope().epoch,
                self.palette, window, cx).px_2().text_size(type_px(15.)).on_click(cx.listener(move |this, _, window, cx| {
                if !this.ready() { return; }
                match fill.fields(this.video.cursor, |field| this.value(&format!("{prefix}/{field}"), cx)) {
                    Ok(changes) => {
                        this.video.stop();
                        this.error = None;
                        for (field, value) in changes {
                            this.fields[&format!("{prefix}/{field}")].update(cx, |input, cx| input.set_value(value, window, cx));
                        }
                    }
                    Err(error) => this.error = Some(error),
                }
                cx.stop_propagation();
                cx.notify();
            }))
        };
        let mut tools = style::actions().gap_1();
        for (title, fill) in fills { tools = tools.child(fill_button(title, fill, window, cx)); }
        for (all, title) in [(false, "复制样式"), (true, "应用样式到全部字幕")] {
            if all && seq.is_none_or(|seq| rows(&seq["captions"]).is_empty()) { continue; }
            let prefix = prefix.to_owned();
            let clipboard = clipboard.clone();
            tools = tools.child(self.action(format!("{prefix}/{title}"), title, window, cx, move |this, cx| {
                match caption_style(|field| this.value(&format!("{prefix}/{field}"), cx)) {
                    Ok(style) if all => this.video_edit(cx, |seq| {
                        for cue in list(seq, "captions") { apply_style(cue, &style); }
                        Ok(())
                    }),
                    Ok(style) => { this.form[&clipboard] = style; this.error = None; }
                    Err(error) => this.error = Some(error),
                }
            }).px_2().text_size(type_px(15.)));
        }
        let key = format!("{scope}/templates");
        let templates = rows(&self.form[&key]);
        let expanded = !templates.is_empty();
        tools = tools.child(self.action(format!("{prefix}/templates"), "样式模板", window, cx, move |this, _| {
            this.form[&key] = if expanded { Value::Null } else {
                caption_templates(this.sequence().unwrap(), &this.data["project"]["sequences"])
            };
        }).selected(expanded).px_2().text_size(type_px(15.)));
        if !expanded { return tools; }
        let mut choices = style::actions().gap_1();
        for item in templates {
            choices = choices.child(fill_button(label(&item[0]), Fill::Style(item[1].clone()), window, cx));
        }
        div().flex().flex_col().gap_1().child(tools).child(choices)
    }

    fn caption_text_draft(&self, scope: &str, cue: &Value, cx: &App) -> Option<String> {
        let key = format!("{scope}/{}/text", id(cue));
        let saved = label(&cue["text"]);
        if self.video.originals.get(&key)?.as_str() != saved { return None; }
        let draft = self.bodies.get(&key)?.read(cx).value().to_string();
        (draft != saved).then_some(draft)
    }

    fn caption_batch(&mut self, scope: &str, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let from = format!("{scope}/find");
        let to = format!("{scope}/replace");
        let delta = format!("{scope}/delta");
        let replace = style::actions().items_end()
            .child(self.body_field(&from, "查找 · 已保存字幕", "", window, cx).min_w(px(175.)).flex_1())
            .child(self.body_field(&to, "替换为", "", window, cx).min_w(px(175.)).flex_1())
            .child(self.action(format!("{scope}/replace-all"), "全部替换", window, cx, move |this, cx| {
                let from = this.value(&from, cx);
                let to = this.value(&to, cx);
                if from.is_empty() { this.error = Some("请填写查找内容".into()); return; }
                this.video_edit(cx, |seq| edit_texts(list(seq, "captions"), |cue| {
                    let text = label(&cue["text"]);
                    text.contains(&from).then(|| text.replace(&from, &to))
                }));
            }));
        // Switching rows keeps each textarea. Commit their text in one revision, leaving pending timing and style alone.
        let group = scope.to_owned();
        let save = self.action(format!("{scope}/save-texts"), "保存逐条修改的正文", window, cx, move |this, cx| {
            let Some(mut seq) = this.sequence().cloned() else { return };
            let result = edit_texts(list(&mut seq, "captions"), |cue| this.caption_text_draft(&group, cue, cx));
            match result {
                Ok(()) => this.video_save(seq, cx),
                Err(error) => this.error = Some(error),
            }
        });
        let shift = style::actions().items_end().child(save)
            .child(self.field(&delta, "整体偏移（帧）· 负数提前", "+1", window, cx).w(px(218.)))
            .child(self.action(format!("{scope}/shift"), "平移全部字幕", window, cx, move |this, cx| {
                match this.value(&delta, cx).trim().parse::<i64>() {
                    Ok(delta) => this.video_edit(cx, |seq| shift_all(list(seq, "captions"), delta)),
                    Err(_) => this.error = Some("请填写整数帧数".into()),
                }
            }));
        div().flex().flex_col().gap_2().child(replace).child(shift)
    }

    fn caption_editor(&mut self, scope: &str, cue: &Value, saved: bool, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let key = id(cue).to_owned();
        let prefix = format!("{scope}/{key}");
        let mut editor = div().flex().flex_col().gap_2().w(px(460.)).flex_grow(2.).min_w_0();
        let mut params = style::actions();
        for (field, title) in [("text", "字幕正文"), ("start", "起帧"), ("duration", "时长（帧）"),
            ("size", "字号 px · 自动"), ("color", "颜色 #RRGGBB")] {
            let name = format!("{prefix}/{field}");
            let initial = field_text(&cue[field]);
            if self.video.originals.get(&name) != Some(&initial) {
                self.fields.remove(&name);
                self.bodies.remove(&name);
                self.video.originals.insert(name.clone(), initial.clone());
            }
            if field == "text" {
                editor = editor.child(self.body_field(&name, title, &initial, window, cx));
            } else {
                params = params.child(self.field(&name, title, &initial, window, cx).w(px(128.)).flex_grow(1.));
            }
        }
        let tools = self.caption_tools(scope, &prefix, window, cx);
        let cue = cue.clone();
        let save = self.action(format!("{prefix}/save"), "保存字幕", window, cx, move |this, cx| {
            let updated = match edited_caption(cue.clone(), |field| this.value(&format!("{prefix}/{field}"), cx)) {
                Ok(updated) => updated,
                Err(error) => { this.error = Some(error); return; }
            };
            this.timeline_seek(start(&updated));
            this.video_edit(cx, |seq| {
                let cues = list(seq, "captions");
                if saved {
                    let current = cues.iter_mut().find(|c| id(c) == id(&updated)).ok_or("字幕已移除")?;
                    *current = updated;
                } else { cues.push(updated); }
                cues.sort_by_key(start);
                Ok(())
            });
        });
        let scope = scope.to_owned();
        let remove = self.action(format!("caption-remove-{key}"), if saved { "删除字幕" } else { "取消新增" }, window, cx,
            move |this, cx| {
                if saved {
                    this.video_edit(cx, |seq| { list(seq, "captions").retain(|c| id(c) != key); Ok(()) });
                } else { this.form[&scope] = Value::Null; }
            });
        editor.child(params).child(tools).child(style::actions().child(save).child(remove))
    }

    pub(super) fn captions(&mut self, seq: &Value, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let scope = format!("caption:{}", json!([self.video.project, id(seq)]));
        let file = format!("{scope}/file");
        let cues = rows(&seq["captions"]);
        let length = seconds_to_frames(seq, 2.).max(1);
        let draft = scope.clone();
        let mut bar = style::actions().items_end()
            .child(self.action(format!("{scope}/new"), "＋ 在播放头加字幕", window, cx, move |this, _| {
                this.video.stop();
                this.form[&draft] = json!({"id":uid(), "start":this.video.cursor, "duration":length, "text":""});
            }))
            .child(self.field(&file, "字幕路径 · .srt / .vtt", "", window, cx).min_w(px(190.)).flex_1());
        for (op, title) in [("captions.import", "导入并替换字幕"), ("captions.export", "导出字幕")] {
            let file = file.clone();
            bar = bar.child(self.action(format!("{scope}/{op}"), title, window, cx, move |this, cx| {
                this.send(op, json!({"sequenceId":this.video.sequence, "file":this.value(&file, cx)}), cx);
            }));
        }
        let batch = format!("{scope}/batch");
        let expanded = !cues.is_empty() && self.form[&batch] == true;
        if !cues.is_empty() {
            bar = bar.child(self.action(format!("{scope}/toggle-batch"), if expanded { "收起批量编辑" } else { "批量编辑" },
                window, cx, move |this, _| this.form[&batch] = json!(!expanded)).selected(expanded));
        }
        let mut panel = pane(self.palette, cx).child(bar);
        let batch = expanded.then(|| (0, self.caption_batch(&scope, window, cx)));
        panel = panel.children(motion::drawer("caption-batch", batch, self.palette, window, cx));
        let choice = self.form[&scope].clone();
        if cues.is_empty() && !choice["start"].is_number() { return panel; }
        let mut content = div().w_full().min_w_0().flex().flex_wrap().gap_2();
        let saved = find(&seq["captions"], id(&choice));
        if !cues.is_empty() {
            let owner = cx.weak_entity();
            let group = scope.clone();
            let band = crate::controls::RowBand::new(cues.len(), 40., 4., move |visible, _, window, cx| {
                owner.update(cx, |view, cx| {
                    let Some(seq) = view.sequence() else { return Vec::new() };
                    let cues = rows(&seq["captions"]);
                    let seconds = |n: i64| (n as f64 * frame(&seq["fpsDen"]) as f64 * 1000. / frame(&seq["fps"]) as f64).round() / 1000.;
                    visible.map(|i| {
                        let cue = &cues[i];
                        let at = start(cue);
                        let key = id(cue).to_owned();
                        let active = key == id(&view.form[&group]);
                        let draft = view.caption_text_draft(&group, cue, cx);
                        let text = draft.as_deref().unwrap_or_else(|| label(&cue["text"]));
                        let title = format!("{}{:.3}–{:.3} s · {}", if draft.is_some() { "* " } else { "" },
                            seconds(at), seconds(end(cue)), text.replace('\n', " "));
                        let group = group.clone();
                        view.action(format!("{group}/{key}"), &title, window, cx, move |this, _| {
                            this.timeline_seek(at);
                            this.form[&group] = json!({"id":key});
                        }).selected(active).when(active, |b| b.text_color(rgb(view.palette.selection_ink())))
                            .when(contains(cue, view.video.cursor), |b| b.underline())
                            .w_full().justify_start().truncate().text_size(type_px(15.)).into_any_element()
                    }).collect()
                }).unwrap_or_default()
            });
            content = content.child(div().id(format!("{scope}/list")).flex().flex_col().w(px(290.)).flex_grow(1.)
                .min_w_0().h(px((cues.len().min(5) * 44 - 4) as f32)).smooth_y(window, cx, None).child(band));
        }
        if let Some(cue) = saved {
            // A successful save promotes the draft. Failed saves keep its original inputs.
            if choice["start"].is_number() { self.form[&scope] = json!({"id":id(cue)}); }
            content = content.child(self.caption_editor(&scope, cue, true, window, cx));
        } else if choice["start"].is_number() {
            content = content.child(self.caption_editor(&scope, &choice, false, window, cx));
        }
        panel.child(content)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn align_uses_the_edited_range_and_an_exclusive_out_point() {
        let input = |key: &str| if key == "start" { "8".to_owned() } else { "12".to_owned() };
        for (fill, expected) in [(Fill::Move, ["14", "12"]), (Fill::In, ["14", "6"]),
            (Fill::Out, ["8", "6"]), (Fill::Fit(27, 2), ["27", "2"])] {
            assert_eq!(fill.fields(14, input).unwrap().map(|(_, v)| v), expected);
        }
        assert!(Fill::In.fields(20, input).is_err());
        assert!(Fill::Out.fields(8, input).is_err());
    }

    #[test]
    fn templates_use_sequence_pixels_and_reuse_distinct_project_styles_without_copying_content() {
        let seq = json!({"width":1080, "height":1920, "captions":[{"text":"默认"}, {"size":42}]});
        let cue = json!({"id":"a", "start":3, "duration":9, "text":"你好\nHello", "color":"#112233"});
        let templates = caption_templates(&seq, &json!([seq, {"captions":[cue, cue]}]));
        assert_eq!(templates[1][1], json!({"size":42}));
        assert_eq!(rows(&templates).len(), 5);
        assert_eq!(templates[4][1], json!({"color":"#112233"}));
        let fields = Fill::Style(templates[4][1].clone()).fields(0, |_| unreachable!()).unwrap();
        assert_eq!(fields, [("size", String::new()), ("color", "#112233".to_owned())]);
    }

    #[test]
    fn batch_keeps_identity_spacing_and_multiline_text_when_reusing_auto_size() {
        let mut cues = [json!({"id":"a","start":2,"duration":3,"size":32,"text":"早\n安"}),
            json!({"id":"b","start":9,"duration":4,"text":"早早"})];
        edit_texts(&mut cues, |cue| Some(label(&cue["text"]).replace('早', "晚"))).unwrap();
        let style = caption_style(|key| if key == "color" { "#112233".to_owned() } else { String::new() }).unwrap();
        for cue in &mut cues { apply_style(cue, &style); }
        shift_all(&mut cues, -2).unwrap();
        assert_eq!(cues, [json!({"id":"a","start":0,"duration":3,"color":"#112233","text":"晚\n安"}),
            json!({"id":"b","start":7,"duration":4,"color":"#112233","text":"晚晚"})]);
        assert!(shift_all(&mut cues, -1).is_err());
    }
}
