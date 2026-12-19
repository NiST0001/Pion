//! Shortcuts edit the same track-local drafts as the director and timing inputs.
use super::*;
use gpui::Focusable;

#[derive(Clone, Copy, PartialEq)]
enum Align { Second, Duration, Cut, Keyframe }

// Clip edges already use sequence time. Storyboard and camera marks use their block's clock.
fn picture_start(seq: &Value, origin: i64, length: i64, at: i64, cuts: bool) -> Option<i64> {
    let mut nearest = None;
    let mut offer = |time: i64| {
        let local = time - origin;
        let choice = (local.abs_diff(at), local);
        if (0..length).contains(&local) && nearest.is_none_or(|best| choice < best) { nearest = Some(choice); }
    };
    let tracks = rows(&seq["tracks"]);
    let clips = tracks.iter().filter(|t| matches!(kind(t), "video" | "image")).flat_map(|t| rows(&t["clips"]));
    for clip in clips {
        if cuts {
            offer(start(clip));
            offer(end(clip));
            continue;
        }
        // Match the inspector's animation and effect key navigation across trims.
        let offset = animation_origin(clip).round() as i64;
        let keys = effects::VISUAL.iter().flat_map(|&(name, _)| rows(&clip["animation"][name]))
            .chain(rows(&clip["effects"]).iter().flat_map(|effect| rows(&effect["keys"])));
        for key in keys {
            let local = frame(&key["at"]) - offset;
            if (0..duration(clip)).contains(&local) { offer(start(clip) + local); }
        }
    }
    let storyboards = tracks.iter().flat_map(|t| std::iter::once(t).chain(rows(&t["generations"]))).filter(|t| kind(t) == "aiVideo");
    for block in storyboards.chain(rows(&seq["compositions"])) {
        if cuts {
            offer(start(block));
            offer(end(block));
        }
        let (group, field) = if !cuts { ("frames", "at") } else if kind(block) == "aiVideo" { ("shots", "start") } else { ("cuts", "at") };
        for mark in rows(&block[group]) {
            let local = frame(&mark[field]);
            if (0..duration(block)).contains(&local) { offer(start(block) + local); }
        }
    }
    nearest.map(|(_, local)| local)
}

impl CreationPanel {
    // Read pending positions too: two adjacent cues can be adjusted before one Save.
    fn cue_time(&self, cue_id: &str, align: Align, cx: &App) -> Result<i64, String> {
        let seq = self.sequence().ok_or("请选择视频")?;
        let track = subject(seq, &self.video.track).ok_or("请选择音频片段")?;
        let read = |subject: &Value, field: &str| -> Result<i64, String> {
            let key = format!("{}{field}", self.prop_prefix(subject));
            if !self.fields.contains_key(&key) { return Ok(frame(&subject[field])); }
            self.value(&key, cx).trim().parse().map_err(|_| "请填写整数帧数".into())
        };
        let at = read(find(&track["cues"], cue_id).ok_or("请选择音频标记")?, "at")?;
        let mut end = read(track, "duration")?;
        if !(0..end).contains(&at) { return Err("请将起点移到片段内".into()); }
        match align {
            Align::Second => {
                let second = (at as f64 / fps(seq)).round();
                let snapped = seconds_to_frames(seq, second);
                Ok(if snapped < end { snapped } else { seconds_to_frames(seq, second - 1.) })
            }
            Align::Duration => {
                for cue in rows(&track["cues"]) {
                    let next = read(cue, "at")?;
                    if next > at { end = end.min(next); }
                }
                Ok(end - at)
            }
            Align::Cut | Align::Keyframe => {
                let cuts = align == Align::Cut;
                picture_start(seq, read(track, "start")?, end, at, cuts).ok_or_else(|| {
                    if cuts { "段内没有画面切点" } else { "段内没有画面关键帧" }.into()
                })
            }
        }
    }

    pub(super) fn cue_presets(&mut self, track: &Value, cue: &Value, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let owner = self.prop_prefix(cue);
        let (names, note): (&[&str], _) = match label(&track["mode"]) {
            "tts" => (&["配音者", "语速", "情绪", "停顿"],
                "指定音色优先，其次用所选实体或配音者的 @名称·变体。语速、情绪和停顿只记在本地。"),
            "sfx" => (&["位置", "强度"], "音效与环境声仅在本地编排。起点可吸附到最近的画面切点或关键帧，再逐帧微调。"),
            _ => (&["曲风", "乐器", "节奏", "转折"], "按分段时间和字段编排本地音乐。"),
        };
        let mut bar = style::actions().gap_1();
        for &name in names {
            let key = owner.clone();
            bar = bar.child(style::action(format!("{owner}preset-{name}"), name, self.ready(), self.wire.scope().epoch,
                self.palette, window, cx).px_2().text_size(type_px(15.)).accessibility_label(format!("插入或定位{name}"))
                .on_click(cx.listener(move |this, _, window, cx| {
                    if !this.ready() { return; }
                    this.video.stop();
                    let slot = rows(&this.form[&key]["slots"]).iter().enumerate().find_map(|(i, slot)| {
                        (!slot.is_null() && this.value(&format!("{key}name-{i}"), cx).trim() == name).then_some(i)
                    });
                    if let Some(i) = slot {
                        this.bodies[&format!("{key}value-{i}")].focus_handle(cx).focus(window, cx);
                    } else {
                        list(&mut this.form[&key], "slots").push(json!([name, ""]));
                        this.property_changed(cx);
                    }
                    cx.stop_propagation();
                    cx.notify();
                })));
        }
        let mut timing = style::actions().gap_1();
        for (align, suffix, title) in [(Align::Second, "at", "起点吸附整秒"), (Align::Duration, "duration", "对齐下条或轨尾"),
            (Align::Cut, "cut", "起点吸附切点"), (Align::Keyframe, "keyframe", "起点吸附关键帧")] {
            if matches!(align, Align::Cut | Align::Keyframe) && track["mode"] != "sfx" { continue; }
            let field = if align == Align::Duration { "duration" } else { "at" };
            let key = format!("{owner}{field}");
            let cue_id = id(cue).to_owned();
            timing = timing.child(style::action(format!("{owner}align-{suffix}"), title, self.ready(), self.wire.scope().epoch,
                self.palette, window, cx).px_2().text_size(type_px(15.)).on_click(cx.listener(move |this, _, window, cx| {
                    if !this.ready() { return; }
                    this.video.stop();
                    match this.cue_time(&cue_id, align, cx) {
                        Ok(value) => {
                            this.error = None;
                            this.fields[&key].update(cx, |input, cx| input.set_value(value.to_string(), window, cx));
                            this.property_changed(cx);
                        }
                        Err(error) => this.error = Some(error),
                    }
                    cx.stop_propagation();
                    cx.notify();
                })));
        }
        div().flex().flex_col().flex_none().gap_1().child(timing).child(hint(note, self.palette)).child(bar)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cue_snap_compares_cuts_and_keys_on_the_sequence_clock() {
        let seq = json!({"tracks":[
            {"kind":"audio", "clips":[{"start":138,"duration":3}]},
            {"kind":"aiVideo", "start":110, "duration":80, "shots":[{"start":32}], "frames":[{"at":29,"submit":false}]},
            {"kind":"video", "start":91, "clips":[{"start":91,"duration":43}]}
        ], "compositions":[{"start":155,"duration":40,"cuts":[{"at":12}]}]});
        // At frame 138, the ordinary clip end and AI cut tie; earlier wins regardless of lane order.
        assert_eq!(picture_start(&seq, 120, 60, 18, true), Some(14));
        assert_eq!(picture_start(&seq, 120, 60, 19, true), Some(22));
        assert_eq!(picture_start(&seq, 120, 60, 18, false), Some(19));
        assert_eq!(picture_start(&seq, 120, 60, 48, true), Some(47));
    }

    #[test]
    fn cue_snap_skips_trimmed_keys_and_points_outside_the_sound_track() {
        let seq = json!({"tracks":[
            {"kind":"aiVideo", "start":40, "duration":20, "frames":[{"at":21}]},
            {"kind":"video", "clips":[{"start":62,"duration":20,"offset":3.25,"animationShift":1.75,
                "animation":{"x":[{"at":4},{"at":9},{"at":25}]}, "effects":[{"keys":[{"at":17}]}]}]}
        ]});
        assert_eq!(picture_start(&seq, 60, 30, 1, false), Some(6));
        assert_eq!(picture_start(&seq, 60, 30, 22, false), Some(14));
        assert_eq!(picture_start(&seq, 67, 7, 6, false), None);
        assert_eq!(picture_start(&seq, 67, 15, 14, true), None);
    }
}
