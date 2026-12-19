//! One editable speed per interval. The first point represents the clip's base rate.
use super::*;

fn at(point: &Value) -> i64 { frame(&point["at"]) }
pub(super) fn points(clip: &Value) -> Vec<Value> {
    speed_points(clip).into_iter().map(|(at, speed)| json!({"at":at,"speed":speed})).collect()
}

fn rate(raw: &str) -> Result<f64, String> {
    let speed = effects::number("speed", raw)?;
    if speed == 0. { return Err("倍速请填写非零数值，负值表示倒放".into()); }
    Ok(speed)
}

// Keep the base snapshot at its original timing. Moving the block and trimming its
// tail are distinct edits; Node's retimeRange owns the source phase and linked lanes.
pub(super) fn clip_edits(owner: &str, before: &Value, clip: &mut Value, rates: Option<Vec<Value>>, edits: &mut Vec<Value>) {
    if start(clip) != start(before) {
        edits.push(command(owner, "clip.move", json!({"id":id(clip),"start":start(clip)})));
        clip["start"] = before["start"].clone();
    }
    let length = duration(clip);
    let mut trim = Value::Null;
    for key in ["duration", "offset"] {
        if clip[key] != before[key] {
            trim[key] = std::mem::replace(&mut clip[key], before[key].clone());
        }
    }
    if let Some(rates) = rates {
        trim["speed"] = rates[0]["speed"].clone();
        trim["speedKeys"] = Value::Array(rates.into_iter().skip(1).take_while(|p| at(p) < length).collect());
    }
    if !trim.is_null() {
        trim["id"] = before["id"].clone();
        edits.push(command(owner, "clip.trim", trim));
    }
}

impl CreationPanel {
    pub(super) fn edited_rates(&self, clip: &Value, cx: &App) -> Result<Option<Vec<Value>>, String> {
        let scope = format!("retime:{}", self.prop_prefix(clip));
        let Some(state) = self.form.get(&scope) else { return Ok(None) };
        let source = points(clip);
        if rows(&state["source"]) != source { return Ok(None); }
        let mut edited = rows(&state["draft"]).to_vec();
        for point in &mut edited {
            let field = format!("{scope}{}", at(point));
            if self.fields.contains_key(&field) { point["speed"] = json!(rate(&self.value(&field, cx))?); }
        }
        Ok((edited != source).then_some(edited))
    }

    pub(super) fn clip_retime(&mut self, clip: &Value, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let scope = format!("retime:{}", self.prop_prefix(clip));
        let open = self.form[&scope]["open"] == true;
        let owner = scope.clone();
        let mut body = div().flex().flex_col().gap_1().flex_none().child(style::actions().child(
            self.action(format!("{scope}toggle"), if open { "▾ 变速与倒放" } else { "▸ 变速与倒放" }, window, cx,
                move |this, _| this.form[&owner]["open"] = json!(!open)).selected(open).px_2().h(px(32.)).text_size(type_px(15.))));
        if !open { return body; }
        let source = points(clip);
        if rows(&self.form[&scope]["source"]) != source {
            self.fields.retain(|key, _| !key.starts_with(&scope));
            self.form[&scope] = json!({"source":source, "draft":source, "open":true});
        }
        let cursor = self.video.cursor;
        let local = cursor - start(clip);
        let keys = rows(&self.form[&scope]["draft"]);
        let i = keys.partition_point(|p| at(p) <= local) - 1;
        let first = at(&keys[i]);
        let field = format!("{scope}{first}");
        let initial = keys[i]["speed"].to_string();
        let mut bar = style::actions().gap_1();
        for (title, point) in [("上一点", keys.iter().rev().find(|p| at(p) < local)), ("下一点", keys.get(i + 1))] {
            if let Some(point) = point {
                let time = start(clip) + at(point);
                bar = bar.child(self.action(format!("{scope}seek-{time}"), &format!("{title} · {time} 帧"), window, cx,
                    move |this, _| this.timeline_seek(time)).px_2().text_size(type_px(15.)));
            }
        }
        body = body.child(self.field(&field, &format!("从片段第 {first} 帧起 · 倍速（负值倒放）"), &initial, window, cx));
        if first != local {
            bar = bar.child(self.property_action(format!("{scope}add-{local}"), "＋ 在播放头变速", window, cx, move |this, cx| {
                match rate(&this.value(&field, cx)) {
                    Ok(speed) => {
                        this.timeline_seek(cursor);
                        list(&mut this.form[&scope], "draft").insert(i + 1, json!({"at":local, "speed":speed}));
                    }
                    Err(error) => this.error = Some(error),
                }
            }).px_2().text_size(type_px(15.)));
        } else if i > 0 {
            bar = bar.child(self.property_action(format!("{scope}remove-{local}"), "删除变速点", window, cx, move |this, _| {
                this.fields.remove(&field);
                list(&mut this.form[&scope], "draft").remove(i);
            }).px_2().text_size(type_px(15.)));
        }
        body.child(bar).child(hint("时长按时间线帧数设置，源入点取所用素材的最早位置，可填小数帧。", self.palette))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_readout_follows_reverse_edges_turns_and_fractional_steps() {
        let clip = json!({"offset":1.5, "speed":-0.5, "speedKeys":[{"at":3,"speed":2}]});
        let spans = speed_spans(&clip, 6);
        let pictures = (0..6).map(|at| spans.iter().rfind(|s| s.at <= at as f64).unwrap().picture(at));
        assert_eq!(pictures.collect::<Vec<_>>(), [2, 2, 1, 1, 3, 5]);
        assert_eq!(spans[1].source_at(3.), 1.5);
        let backwards = speed_spans(&json!({"speed":-0.1}), 21);
        assert_eq!(backwards[0].picture(11), 0);
    }

    #[test]
    fn mix_and_tail_edits_leave_reverse_phase_and_linked_timing_to_the_timeline() {
        let before = json!({"id":"c","link":"v","start":8,"duration":14,"offset":10.5,"speed":-1.5,
            "speedKeys":[{"at":6,"speed":0.5}],"stream":0});
        let mut clip = before.clone();
        clip["stream"] = json!(1);
        clip["volume"] = json!(0.7);
        let mut edits = Vec::new();
        clip_edits("a", &before, &mut clip, None, &mut edits);
        assert!(edits.is_empty());
        let mix = clip.clone();
        clip["start"] = json!(12);
        clip["duration"] = json!(4);
        clip_edits("a", &before, &mut clip, None, &mut edits);
        assert_eq!(clip, mix);
        assert_eq!(edits, [command("a", "clip.move", json!({"id":"c","start":12})),
            command("a", "clip.trim", json!({"id":"c","duration":4}))]);
    }

    #[test]
    fn explicit_fractional_in_point_and_rate_reset_share_the_trim() {
        let before = json!({"id":"c","duration":20,"offset":1.5,"speed":-2,"speedKeys":[{"at":8,"speed":2}]});
        let mut clip = before.clone();
        clip["offset"] = json!(0.25);
        clip["duration"] = json!(8);
        let mut rates = points(&before);
        rates[0]["speed"] = json!(1.0);
        let mut edits = Vec::new();
        clip_edits("v", &before, &mut clip, Some(rates), &mut edits);
        assert_eq!(clip, before);
        assert_eq!(edits, [command("v", "clip.trim", json!({"id":"c","duration":8,"offset":0.25,"speed":1.0,"speedKeys":[]}))]);
    }
}
