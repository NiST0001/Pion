//! Adjacent keys nudge one cut directly, leaving the arrows in navigation mode.
use super::*;

pub(super) const FINE_HINT: &str = "时间轴单选精剪（−1 帧 / +1 帧）：Q/W 波纹，E/R 滚动，Shift+Z/X 滑移，Shift+C/V 滑动。";

enum Key {
    Cancel, Tool(Pointer), Clip(ClipAction), Seek(i64), Zoom(Zoom), Split, Play, Mark(monitor::Mark),
    Fine(&'static str, &'static str), Page(i32), Snap, Project(&'static str),
}

fn shortcut(event: &KeyDownEvent, seq: &Value, ui: &VideoState) -> Option<Key> {
    let key = event.keystroke.key.as_str();
    let mods = event.keystroke.modifiers;
    if event.prefer_character_input || mods.function { return None; }
    let command = (mods.control ^ mods.platform) && !event.is_held;
    let step = if mods.shift { seconds_to_frames(seq, 1.).max(1) } else { 1 };
    Some(match key {
        "escape" if !mods.modified() && !mods.shift && !event.is_held => Key::Cancel,
        _ if ui.drag.is_some() || ui.scrub.is_some() => return None,
        "x" if mods.alt && !mods.control && !mods.platform && !mods.shift && !event.is_held => Key::Mark(monitor::Mark::Clear),
        _ if mods.alt => return None,
        "z" if command => Key::Project(if mods.shift { "redo" } else { "undo" }),
        _ if command && !mods.shift => match key {
            "c" => Key::Clip(ClipAction::Copy),
            "v" => Key::Clip(ClipAction::Paste),
            "b" => Key::Split,
            "s" => Key::Project("save"),
            "y" => Key::Project("redo"),
            _ => return None,
        },
        _ if mods.control || mods.platform => return None,
        "left" => Key::Seek(ui.cursor - step),
        "right" => Key::Seek(ui.cursor + step),
        "z" | "x" if mods.shift && !event.is_held => Key::Fine("clip.slip", if key == "z" { "-1" } else { "+1" }),
        "c" | "v" if mods.shift && !event.is_held => Key::Fine("clip.slide", if key == "c" { "-1" } else { "+1" }),
        "+" | "=" => Key::Zoom(Zoom::Step(1)),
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
        "pageup" => Key::Page(1),
        "pagedown" => Key::Page(-1),
        "home" => Key::Seek(0),
        "end" => Key::Seek(extent(seq) - 1),
        "-" => Key::Zoom(Zoom::Step(-1)),
        "0" => Key::Zoom(Zoom::Fit),
        _ if event.is_held => return None,
        "backspace" => Key::Clip(ClipAction::Remove),
        "delete" => Key::Clip(ClipAction::RippleRemove),
        "," => Key::Clip(ClipAction::Nudge(-1)),
        "." => Key::Clip(ClipAction::Nudge(1)),
        "n" => Key::Snap,
        "s" => Key::Split,
        "space" => Key::Play,
        "i" => Key::Mark(monitor::Mark::In),
        "o" => Key::Mark(monitor::Mark::Out),
        "q" | "w" => Key::Fine("clip.ripple", if key == "q" { "-1" } else { "+1" }),
        "e" | "r" => Key::Fine("clip.roll", if key == "e" { "-1" } else { "+1" }),
        "v" | "a" => Key::Tool(Pointer::Select),
        "c" | "b" => Key::Tool(Pointer::Cut),
        "x" => Key::Tool(Pointer::Ripple),
        _ => return None,
    })
}

impl CreationPanel {
    // Keep an explicit selection even if trimming moves the cut across the playhead.
    fn fine_target<'a>(&self, seq: &'a Value) -> Result<(&'a Value, &'a Value), String> {
        let track = find(&seq["tracks"], &self.video.track).ok_or("请选择轨道")?;
        editable(track)?;
        if ai(track) || track["linkedTrackId"].is_string() { return Err("请单选素材片段精剪".into()); }
        let ids = self.selected_clip_ids(seq);
        let [key] = ids.as_slice() else { return Err("精剪请单选一个片段".into()); };
        let clip = find(&track["clips"], key).ok_or("请在当前轨道单选片段精剪")?;
        if self.generated_sound(clip) { return Err("请编辑对应画面或先解除原声关联".into()); }
        Ok((track, clip))
    }

    fn fine_nudge(&self, seq: &Value, op: &str, delta: &str) -> Result<Value, String> {
        let (track, clip) = self.fine_target(seq)?;
        if op == "clip.slip" && self.is_still(track, clip) { return Err("静态图片没有可滑动的源入点".into()); }
        fine_command(id(track), id(clip), op, delta)
    }

    pub(in crate::creation::video) fn program_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let stroke = pion_native_dev::shortcuts::local_key(&event.keystroke);
        let key = stroke.key.as_str();
        if matches!(key, "space" | "i" | "o" | "left" | "right" | "home" | "end")
            || (key == "x" && stroke.modifiers.alt) {
            self.timeline_key(event, window, cx);
        }
    }

    pub(super) fn timeline_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.transport_ready() { return; }
        let event = &pion_native_dev::shortcuts::local_event(event);
        let Some(key) = self.sequence().and_then(|seq| shortcut(event, seq, &self.video)) else { return };
        if !self.ready() && !matches!(key, Key::Play | Key::Seek(_)) { return; }
        if self.settings_composing(window, cx) { return; }
        match key {
            Key::Cancel => {
                if self.video.drag.is_none() { self.form[CLIPS]["ids"] = json!([]); }
                self.video.stop();
            }
            Key::Tool(tool) => self.video.desk.pointer = tool,
            Key::Snap => self.video.snap = !self.video.snap,
            Key::Page(dir) => {
                let desk = &self.video.desk;
                desk.scroll_tracks(desk.tracks.bounds().size.height * dir as f32);
            }
            Key::Project(op) => {
                if op == "save" || (op == "undo" && self.data["canUndo"] == true)
                    || (op == "redo" && self.data["canRedo"] == true) {
                    self.send(op, json!({}), cx);
                }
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
        for (pair, expected) in [(["q","w"], "clip.ripple"), (["e","r"], "clip.roll"), (["shift-z","shift-x"], "clip.slip"), (["shift-c","shift-v"], "clip.slide")] {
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
        for (key_name, tool) in [("v", Pointer::Select), ("c", Pointer::Cut), ("x", Pointer::Ripple)] {
            assert!(matches!(key(key_name), Some(Key::Tool(actual)) if actual == tool));
        }
        assert!(matches!(key("ctrl-c"), Some(Key::Clip(ClipAction::Copy))));
        assert!(matches!(key("ctrl-v"), Some(Key::Clip(ClipAction::Paste))));
        assert!(matches!(key("space"), Some(Key::Play)));
        assert!(matches!(key("i"), Some(Key::Mark(monitor::Mark::In))));
        assert!(matches!(key("o"), Some(Key::Mark(monitor::Mark::Out))));
        assert!(matches!(key("s"), Some(Key::Split)));
        assert!(matches!(key("backspace"), Some(Key::Clip(ClipAction::Remove))));
        assert!(matches!(key("delete"), Some(Key::Clip(ClipAction::RippleRemove))));
        assert!(matches!(key("ctrl-z"), Some(Key::Project("undo"))));
        assert!(matches!(key("ctrl-shift-z"), Some(Key::Project("redo"))));
        assert!(matches!(key("ctrl-b"), Some(Key::Split)));
        assert!(matches!(key("shift-="), Some(Key::Zoom(Zoom::Step(1)))));
        assert!(matches!(key("n"), Some(Key::Snap)));
        assert!(matches!(key(","), Some(Key::Clip(ClipAction::Nudge(-1)))));
        assert!(matches!(key("."), Some(Key::Clip(ClipAction::Nudge(1)))));
        assert!(matches!(key("alt-x"), Some(Key::Mark(monitor::Mark::Clear))));
        for name in ["enter", "tab", "ctrl-q", "ctrl-left", "alt-right", "alt-shift-left", "shift-w", "ctrl-shift-v",
            "ctrl-x", "shift-delete", "alt-backspace"] {
            assert!(key(name).is_none());
        }
        for key in ["backspace", "delete", "v", "c", "x", "ctrl-z", "ctrl-b", "n", "q"] {
            assert!(shortcut(&KeyDownEvent { prefer_character_input: true, ..press(key) }, &seq, &ui).is_none());
            assert!(shortcut(&KeyDownEvent { is_held: true, ..press(key) }, &seq, &ui).is_none());
        }
        let dragging = VideoState { drag: Some(edge_drag(Some("a"), Edge::Tail, 1)), ..ui };
        assert!(shortcut(&press("w"), &seq, &dragging).is_none());
    }
}
