//! Adjacent keys nudge one cut directly, leaving the arrows in navigation mode.
use super::*;

pub(super) const FINE_HINT: &str = "时间轴单选精剪（−1 帧 / +1 帧）：Q/W 波纹，E/R 滚动，Z/X 滑移，C/V 滑动。";

enum Key {
    Cancel, Clip(ClipAction), Seek(i64), Zoom(Zoom), Split, Play, Mark(monitor::Mark),
    Fine(&'static str, &'static str),
}

fn shortcut(event: &KeyDownEvent, seq: &Value, ui: &VideoState) -> Option<Key> {
    let key = event.keystroke.key.as_str();
    let mods = event.keystroke.modifiers;
    if event.prefer_character_input || mods.alt || mods.function { return None; }
    let clipboard = (mods.control ^ mods.platform) && !mods.shift && !event.is_held;
    let step = if mods.shift { seconds_to_frames(seq, 1.).max(1) } else { 1 };
    Some(match key {
        "escape" if !mods.modified() && !mods.shift && !event.is_held => Key::Cancel,
        _ if ui.drag.is_some() || ui.scrub.is_some() => return None,
        "c" if clipboard => Key::Clip(ClipAction::Copy),
        "v" if clipboard => Key::Clip(ClipAction::Paste),
        _ if mods.control || mods.platform => return None,
        "left" => Key::Seek(ui.cursor - step),
        "right" => Key::Seek(ui.cursor + step),
        _ if mods.shift => return None,
        "up" | "down" => {
            let points = snap_points(seq);
            let last = (extent(seq) - 1).max(0);
            let at = if key == "up" {
                points.into_iter().rev().find(|&n| n < ui.cursor).unwrap_or(0).min(last)
            } else {
                points.into_iter().find(|&n| n > ui.cursor).unwrap_or(last).min(last).max(ui.cursor)
            };
            Key::Seek(at)
        }
        "home" => Key::Seek(0),
        "end" => Key::Seek(extent(seq) - 1),
        "-" => Key::Zoom(Zoom::Step(-1)),
        "+" | "=" => Key::Zoom(Zoom::Step(1)),
        "0" => Key::Zoom(Zoom::Fit),
        _ if event.is_held => return None,
        "delete" => Key::Clip(ClipAction::Remove),
        "s" => Key::Split,
        "space" => Key::Play,
        "i" => Key::Mark(monitor::Mark::In),
        "o" => Key::Mark(monitor::Mark::Out),
        "q" | "w" => Key::Fine("clip.ripple", if key == "q" { "-1" } else { "+1" }),
        "e" | "r" => Key::Fine("clip.roll", if key == "e" { "-1" } else { "+1" }),
        "z" | "x" => Key::Fine("clip.slip", if key == "z" { "-1" } else { "+1" }),
        "c" | "v" => Key::Fine("clip.slide", if key == "c" { "-1" } else { "+1" }),
        _ => return None,
    })
}

impl CreationPanel {
    // Keep an explicit selection even if trimming moves the cut across the playhead.
    fn fine_target<'a>(&self, seq: &'a Value) -> Result<(&'a Value, &'a Value), String> {
        let track = find(&seq["tracks"], &self.video.track).ok_or("请选择轨道")?;
        editable(track)?;
        if ai(track) || track["linkedTrackId"].is_string() { return Err("请在普通轨道上单选片段精剪".into()); }
        let ids = self.selected_clip_ids(seq);
        let [key] = ids.as_slice() else { return Err("精剪请单选一个片段".into()); };
        let clip = find(&track["clips"], key).ok_or("请在当前轨道单选片段精剪")?;
        Ok((track, clip))
    }

    pub(super) fn fine_hint(&self, seq: &Value) -> Div {
        let mut hint = FINE_HINT.to_owned();
        if let Ok((track, clip)) = self.fine_target(seq) {
            hint.push_str(&format!(" 起点 {} 帧 · 右切点 {} 帧", start(clip), end(clip)));
            if kind(track) != "image" { hint.push_str(&format!(" · 源入点 {} 帧", clip["offset"])); }
        }
        style::settings_hint(&hint, self.palette).text_size(px(14.)).line_height(px(20.))
    }

    fn fine_nudge(&self, seq: &Value, op: &str, delta: &str) -> Result<Value, String> {
        let (track, clip) = self.fine_target(seq)?;
        if op == "clip.slip" && kind(track) == "image" { return Err("静态图片没有可滑动的源入点".into()); }
        fine_command(id(track), id(clip), op, delta)
    }

    pub(in crate::creation::video) fn program_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(event.keystroke.key.as_str(), "space" | "i" | "o" | "left" | "right" | "home" | "end") {
            self.timeline_key(event, window, cx);
        }
    }

    pub(super) fn timeline_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.ready() { return; }
        let Some(key) = self.sequence().and_then(|seq| shortcut(event, seq, &self.video)) else { return };
        if self.settings_composing(window, cx) { return; }
        match key {
            Key::Cancel => {
                if self.video.drag.is_none() { self.form[CLIPS]["ids"] = json!([]); }
                self.video.stop();
            }
            Key::Clip(action) => self.clip_action(action, cx),
            Key::Seek(at) => self.timeline_seek(at),
            Key::Zoom(zoom) => self.timeline_zoom(zoom, None),
            Key::Split => self.cut_at_cursor(None, true, cx),
            Key::Play => self.toggle_program(cx),
            Key::Mark(mark) => self.set_mark(mark, cx),
            Key::Fine(op, delta) => {
                let Some(seq) = self.clip_sequence() else { return };
                match self.fine_nudge(seq, op, delta) {
                    Ok(edit) => self.timeline_batch(vec![edit], cx),
                    Err(error) => self.error = Some(error),
                }
            }
        }
        window.prevent_default();
        cx.stop_propagation();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(key: &'static str) -> KeyDownEvent {
        KeyDownEvent { keystroke: gpui::Keystroke::parse(key).unwrap(), is_held: false, prefer_character_input: false }
    }

    #[test]
    fn fine_pairs_nudge_one_selected_clip_even_after_the_cut_moves() {
        let seq = json!({"tracks":[{"id":"v","kind":"video","clips":[
            {"id":"a","start":0,"duration":9}, {"id":"b","start":9,"duration":18}
        ]}]});
        let mut panel = CreationPanel::new(Default::default());
        panel.video.track = "v".into();
        panel.video.cursor = 9;
        panel.form[CLIPS]["ids"] = json!(["a"]);
        for (pair, expected) in [(["q","w"], "clip.ripple"), (["e","r"], "clip.roll"), (["z","x"], "clip.slip"), (["c","v"], "clip.slide")] {
            for (letter, frames) in pair.into_iter().zip([-1, 1]) {
                let mut event = press(letter);
                let Some(Key::Fine(op, delta)) = shortcut(&event, &seq, &panel.video) else { panic!() };
                assert_eq!(panel.fine_nudge(&seq, op, delta).unwrap(),
                    json!({"op":expected, "args":{"trackId":"v", "clipId":"a", "delta":frames}}));
                event.is_held = true;
                assert!(shortcut(&event, &seq, &panel.video).is_none());
            }
        }
        panel.form[CLIPS]["ids"] = json!(["a", "b"]);
        assert!(panel.fine_nudge(&seq, "clip.roll", "+1").is_err());
        assert_eq!(panel.form[CLIPS]["ids"], json!(["a", "b"]));
        panel.form[CLIPS]["ids"] = Value::Null;
        assert_eq!(panel.fine_nudge(&seq, "clip.slip", "-1").unwrap()["args"]["clipId"], "b");
        for unavailable in [json!({"locked":true}), json!({"linkedTrackId":"ai"}), json!({"kind":"image"})] {
            let mut changed = seq.clone();
            changed["tracks"][0].as_object_mut().unwrap().extend(unavailable.as_object().unwrap().clone());
            assert!(panel.fine_nudge(&changed, "clip.slip", "-1").is_err());
        }
    }

    #[test]
    fn arrows_accept_shift_only_and_clipboard_chords_never_slide() {
        let seq = json!({"fps":30000,"fpsDen":1001});
        let ui = VideoState { cursor: 60, ..Default::default() };
        let key = |name| shortcut(&press(name), &seq, &ui);
        for (name, at) in [("left", 59), ("right", 61), ("shift-left", 30), ("shift-right", 90)] {
            assert!(matches!(key(name), Some(Key::Seek(frame)) if frame == at));
        }
        let cut = json!({"tracks":[{"kind":"video","clips":[{"start":10,"duration":50},{"start":60,"duration":150}]},
            {"kind":"aiVideo","start":22,"duration":80,"frames":[{"at":40}]}]});
        assert!(matches!(shortcut(&press("up"), &cut, &ui), Some(Key::Seek(22))));
        assert!(matches!(shortcut(&press("down"), &cut, &ui), Some(Key::Seek(62))));
        assert!(matches!(key("ctrl-c"), Some(Key::Clip(ClipAction::Copy))));
        assert!(matches!(key("ctrl-v"), Some(Key::Clip(ClipAction::Paste))));
        assert!(matches!(key("space"), Some(Key::Play)));
        assert!(matches!(key("i"), Some(Key::Mark(monitor::Mark::In))));
        assert!(matches!(key("o"), Some(Key::Mark(monitor::Mark::Out))));
        assert!(matches!(key("s"), Some(Key::Split)));
        for name in ["enter", "tab", "ctrl-z", "ctrl-q", "ctrl-left", "alt-right", "alt-shift-left", "shift-w", "ctrl-shift-v"] {
            assert!(key(name).is_none());
        }
        let composing = KeyDownEvent { prefer_character_input: true, ..press("q") };
        assert!(shortcut(&composing, &seq, &ui).is_none());
        let dragging = VideoState { drag: Some(edge_drag(Some("a"), Edge::Tail, 1)), ..ui };
        assert!(shortcut(&press("w"), &seq, &dragging).is_none());
    }
}
