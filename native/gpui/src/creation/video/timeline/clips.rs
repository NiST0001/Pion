//! Selections and the local clipboard hold clip identities, never media or edited copies.
use super::*;
use std::collections::BTreeSet;

pub(super) const CLIPS: &str = "videoClips";

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Action { Copy, Paste, PasteHere, Move, MoveHere, Nudge(i64), Remove, RippleRemove }

fn available(track: &Value) -> bool { track["locked"] != true }

fn belongs_to(state: &Value, project: &Value, seq: &Value) -> bool {
    state["project"] == project["id"] && state["sequence"] == seq["id"]
}

fn bind(state: &mut Value, project: &Value, seq: &Value) {
    if !belongs_to(state, project, seq) {
        *state = json!({"project":project["id"], "sequence":seq["id"], "revision":project["revision"]});
    } else if state["revision"] != project["revision"] {
        let live: BTreeSet<_> = rows(&seq["tracks"]).iter().filter(|t| available(t))
            .flat_map(blocks).map(id).collect();
        if let Some(ids) = state["ids"].as_array_mut() { ids.retain(|key| live.contains(label(key))); }
        if rows(&state["clipboard"]).iter().any(|key| !live.contains(label(key))) { state["clipboard"] = Value::Null; }
        state["revision"] = project["revision"].clone();
    }
}

pub(super) fn members<'a>(seq: &'a Value, ids: &'a [String]) -> impl Iterator<Item = (&'a Value, &'a Value)> {
    let keys: BTreeSet<_> = ids.iter().map(String::as_str).collect();
    rows(&seq["tracks"]).iter().flat_map(|t| blocks(t).map(move |c| (t, c)))
        .filter(move |(_, c)| keys.contains(id(c)))
}

// Project the same explicit picks and implicit audio links as editGroup.
// Collect first, then append: dragging down must not move a cut twice.
pub(super) fn move_preview(seq: &mut Value, ids: &[String], delta: i64, target: Option<&str>) -> Result<(), String> {
    let links: BTreeSet<_> = members(seq, ids).filter_map(|(_, c)| link(c).map(str::to_owned)).collect();
    let dest = target.and_then(|key| find(&seq["tracks"], key));
    if let Some(t) = dest {
        editable(t)?;
        if members(seq, ids).any(|(lane, c)| audio(lane) != audio(t) && !(audio(lane) && c["link"].is_string())) {
            return Err("片段和目标轨道类型不匹配".into());
        }
    }
    let ids: BTreeSet<_> = ids.iter().map(String::as_str).collect();
    let sound = dest.map(audio);
    let mut moved = Vec::new();
    for track in list(seq, "tracks") {
        let mut changed = false;
        let soundtrack = audio(track);
        let same_kind = sound == Some(soundtrack);
        let change_lane = target.is_some_and(|dest| id(track) != dest);
        for group in ["clips", "generations"] {
            let Some(items) = track.get_mut(group).and_then(Value::as_array_mut) else { continue };
            items.retain_mut(|block| {
                let explicit = ids.contains(id(block));
                if !explicit && !link(block).is_some_and(|key| links.contains(key)) { return true; }
                block["start"] = json!(start(block) + delta);
                changed = true;
                if change_lane && same_kind && (explicit || !soundtrack) {
                    moved.push((group, block.take()));
                    return false;
                }
                true
            });
        }
        if changed {
            editable(track)?;
            refresh_extent(track);
        }
    }
    if let Some(key) = target {
        let to = list(seq, "tracks").iter_mut().find(|t| id(t) == key).ok_or("请选择目标轨道")?;
        for (group, block) in moved { list(to, group).push(block); }
        refresh_extent(to);
    }
    Ok(())
}

pub(super) fn link(block: &Value) -> Option<&str> {
    if kind(block) == "aiVideo" { Some(id(block)) } else { block["link"].as_str() }
}

// A missing trackId preserves all original lanes. The backend expands linked audio once.
pub(super) fn edit(op: &str, ids: &[String], delta: Option<i64>, track: Option<&str>) -> Value {
    let mut args = json!({"ids":ids});
    if let Some(n) = delta { args["delta"] = json!(n); }
    if let Some(key) = track { args["trackId"] = json!(key); }
    json!({"op":op, "args":args})
}

// One group delta preserves relative offsets and linked sound. Only an AI block sets the grid.
pub(super) fn aligned_delta(seq: &Value, ids: &[String], delta: i64, first: i64, nudge: bool) -> i64 {
    let Some(at) = members(seq, ids).filter(|(_, block)| ai(block)).map(|(_, block)| start(block)).min()
        else { return delta };
    if delta == 0 { return 0; }
    let target = if nudge {
        seconds_to_frames(seq, ((at as f64 / fps(seq)).round() + delta as f64).max(0.))
    } else { second_at(seq, at + delta) };
    (target - at).max(-first)
}

fn command_at(action: Action, seq: &Value, ids: &[String], playhead: i64, track: &str) -> Option<Value> {
    let op = match action {
        Action::Remove | Action::RippleRemove => return Some(edit("clips.remove", ids, None, None)),
        Action::Nudge(_) => "clips.move",
        Action::MoveHere => return Some(edit("clips.move", ids, None, Some(track))),
        Action::Paste | Action::PasteHere => "clips.copy",
        Action::Move => "clips.move",
        Action::Copy => return None,
    };
    let first = members(seq, ids).map(|(_, c)| start(c)).min()?;
    let delta = if let Action::Nudge(step) = action { step } else { playhead - first };
    let delta = aligned_delta(seq, ids, delta, first, matches!(action, Action::Nudge(_)));
    Some(edit(op, ids, Some(delta), (action == Action::PasteHere).then_some(track)))
}

impl CreationPanel {
    pub(in crate::creation::video) fn clear_clip_selection(&mut self) {
        self.form[CLIPS]["ids"] = Value::Null;
    }

    pub(super) fn clip_sequence(&self) -> Option<&Value> {
        self.sequence().filter(|seq| belongs_to(&self.form[CLIPS], &self.data["project"], seq))
    }

    // Keep the explicitly picked cut on top when several blocks cover the same frame.
    pub(in crate::creation::video) fn picked_block<'a>(&self, lane: &'a Value) -> Option<&'a Value> {
        let [key] = rows(&self.form[CLIPS]["ids"]) else { return None };
        blocks(lane).find(|c| id(c) == label(key) && contains(c, self.video.cursor))
    }

    pub(super) fn selected_clip_ids(&self, seq: &Value) -> Vec<String> {
        let selected = &self.form[CLIPS]["ids"];
        if selected.is_array() { return rows(selected).iter().map(|key| label(key).to_owned()).collect(); }
        owner(seq, &self.video.track).filter(|t| available(t))
            .and_then(|t| generation_at(t, self.video.cursor).or_else(|| clip_at(t, self.video.cursor))).map(|c| id(c).to_owned()).into_iter().collect()
    }

    pub(super) fn clip_action(&mut self, action: Action, cx: &mut Context<Self>) {
        let Some(seq) = self.clip_sequence() else { return };
        let paste = matches!(action, Action::Paste | Action::PasteHere);
        let ids = if paste { rows(&self.form[CLIPS]["clipboard"]).iter().map(|key| label(key).to_owned()).collect() }
            else { self.selected_clip_ids(seq) };
        if ids.is_empty() { return; }
        if action == Action::Copy {
            self.form[CLIPS]["clipboard"] = json!(ids);
        } else if let Some(lane) = owner(seq, &self.video.track)
            && let Some(edit) = command_at(action, seq, &ids, self.video.cursor, id(lane)) {
            let mut edits = vec![edit];
            if action == Action::RippleRemove { edits.extend(ripple::close_gaps(seq, &ids)); }
            if matches!(action, Action::Nudge(_)) { self.form[CLIPS]["ids"] = json!(ids); }
            self.timeline_batch(edits, cx);
        }
    }

    pub(super) fn clip_actions(&mut self, seq: &Value, window: &mut Window, cx: &mut Context<Self>) -> Div {
        bind(&mut self.form[CLIPS], &self.data["project"], seq);
        let count = self.selected_clip_ids(seq).len();
        let copied = rows(&self.form[CLIPS]["clipboard"]).len();
        let here = owner(seq, &self.video.track).is_some_and(available);
        // Keep a single row even in gaps: cursor movement must not resize the program view.
        let mut bar = style::actions().gap_1().min_h(px(32.)).flex_shrink_0();
        for (action, title, enabled) in [
            (Action::Copy, "复制", count > 0), (Action::Paste, "粘贴到播放头", copied > 0),
            (Action::Move, "移到播放头", count > 0), (Action::PasteHere, "粘贴至当前轨", here && copied > 0),
            (Action::MoveHere, "仅换至当前轨", here && count > 0), (Action::Remove, "删除所选", count > 0),
            (Action::RippleRemove, "波纹删除", count > 0),
        ] {
            if !enabled { continue; }
            let button = self.action(format!("video-clips-{title}"), title, window, cx,
                move |this, cx| this.clip_action(action, cx)).px_2().h(px(32.)).text_size(type_px(15.))
                .on_any_mouse_down(|_, window, _| window.prevent_default());
            bar = bar.child(button);
        }
        let mut summary = format!("第 {} 帧", self.video.cursor);
        if count > 0 { summary.push_str(&format!(" · 选中 {count} 段")); }
        if copied > 0 { summary.push_str(&format!(" · 已复制 {copied} 段")); }
        bar.child(studio::caption(&summary, self.palette).ml_auto().truncate())
    }
}

#[cfg(test)]
#[test]
fn group_gestures_share_one_offset_and_change_lanes_only_on_explicit_target() {
    let seq = json!({"tracks":[
        {"id":"v","kind":"video","clips":[{"id":"a","start":20,"duration":10,"offset":2,"link":"pair"},
            {"id":"b","start":50,"duration":5,"offset":0}]},
        {"id":"s","kind":"audio","clips":[{"id":"sound","start":20,"duration":10,"offset":2,"link":"pair"}]}
    ]});
    let ids = vec!["b".to_owned(), "a".to_owned()];
    let at = |action| command_at(action, &seq, &ids, 12, "dest").unwrap();
    assert_eq!(at(Action::Remove), json!({"op":"clips.remove","args":{"ids":ids}}));
    assert_eq!(at(Action::Nudge(-1)), json!({"op":"clips.move","args":{"ids":ids,"delta":-1}}));
    assert_eq!(at(Action::Paste), json!({"op":"clips.copy","args":{"ids":ids,"delta":-8}}));
    assert_eq!(at(Action::PasteHere)["args"], json!({"ids":ids,"delta":-8,"trackId":"dest"}));
    assert_eq!(at(Action::MoveHere)["args"], json!({"ids":ids,"trackId":"dest"}));
    let drag = Drag { target: Target::Block { clip: Some("b".into()), edge: Edge::Body },
        anchor: 52, origin_y: px(0.), delta: -32, destination: None, still: false, snap: false, scale_key: false, points: vec![], edges: vec![50,55,20,30], ids, revision: json!(1) };
    let ui = VideoState { track: "v".into(), ..Default::default() };
    let (preview, edit, cursor) = drag.project(&seq, &ui).unwrap();
    assert_eq!(edit, [json!({"op":"clips.move","args":{"ids":["b","a"],"delta":-20}})]);
    assert_eq!(cursor, 30);
    assert_eq!(preview["tracks"][0]["clips"][1]["start"], 30);
    for track in rows(&preview["tracks"]) { assert_eq!(start(&track["clips"][0]), 0); }
}

#[cfg(test)]
#[test]
fn generation_edits_share_whole_seconds_on_both_lanes() {
    for kind in ["aiVideo", "aiAudio"] {
        let mut seq = json!({"fps":30000,"fpsDen":1001,"tracks":[]});
        let key = insert_generation(&mut seq, "", new_track(kind, 44, 90));
        let ids = vec![key.clone()];
        let ui = VideoState { track: key.clone(), ..Default::default() };
        assert_eq!(start(subject(&seq, &key).unwrap()), 30);
        let drag = Drag { ids: ids.clone(), snap: false, ..edge_drag(None, Edge::Body, 47) };
        let (preview, commands, _) = drag.project(&seq, &ui).unwrap();
        assert_eq!(start(subject(&preview, &key).unwrap()), 90);
        assert_eq!(commands[0]["args"]["delta"], 60);
        assert_eq!(command_at(Action::Nudge(1), &seq, &ids, 0, "").unwrap()["args"]["delta"], 30);
        assert_eq!(command_at(Action::Paste, &seq, &ids, 301, "").unwrap()["args"]["delta"], 270);
        let trim = Drag { snap: false, ..edge_drag(None, Edge::Tail, 20) };
        let (preview, commands, _) = trim.project(&seq, &ui).unwrap();
        assert_eq!(duration(subject(&preview, &key).unwrap()), 120);
        assert_eq!(commands[0]["args"]["duration"], 120);
    }
}

#[cfg(test)]
#[test]
fn vertical_preview_moves_media_and_storyboards_without_retiming_local_marks() {
    let mut seq = json!({"tracks":[
        {"id":"v","kind":"video","generations":[{"id":"g","kind":"aiVideo","start":0,"duration":20,"frames":[{"at":3}]}],
            "clips":[{"id":"c","start":20,"duration":30,"link":"l"}]},
        {"id":"a","kind":"audio","clips":[{"id":"s","start":0,"duration":20,"link":"g"},{"id":"b","start":20,"duration":30,"link":"l"}]},
        {"id":"to","kind":"video","clips":[]}
    ]});
    let ui = VideoState { track: "g".into(), ..Default::default() };
    let drag = Drag { destination: Some(Destination::Lane("to".into())), ids: vec!["g".into(),"c".into()],
        ..edge_drag(None, Edge::Body, 0) };
    let mut moved = drag.preview(&seq, &ui).unwrap();
    assert_eq!(blocks(&moved["tracks"][0]).count(), 0);
    assert_eq!(id(owner(&moved,"g").unwrap()), "to");
    assert_eq!(moved["tracks"][1]["clips"], seq["tracks"][1]["clips"]);
    move_preview(&mut moved, &drag.ids, 6, Some("v")).unwrap();
    assert_eq!(moved["tracks"][0]["generations"][0]["frames"][0]["at"], 3);
    assert_eq!(moved["tracks"][1]["clips"][0]["start"], 6);
    assert_eq!(moved["tracks"][1]["clips"][1]["start"], 26);
    seq["tracks"][2]["locked"] = json!(true);
    assert!(move_preview(&mut seq, &drag.ids, 2, Some("to")).is_err());
}

#[cfg(test)]
#[test]
fn clipboard_and_selection_are_local_to_the_current_project_and_sequence() {
    let mut state = Value::Null;
    let mut project = json!({"id":"p","revision":1});
    let mut seq = json!({"id":"s","tracks":[{"kind":"video","clips":[{"id":"a"}]}]});
    bind(&mut state, &project, &seq);
    for change in ["revision", "sequence", "project"] {
        state["ids"] = json!(["a", "b"]);
        state["clipboard"] = state["ids"].clone();
        match change {
            "revision" => project["revision"] = json!(2),
            "sequence" => seq["id"] = json!("next"),
            _ => project["id"] = json!("other"),
        }
        bind(&mut state, &project, &seq);
        assert!(state["clipboard"].is_null());
        if change == "revision" { assert_eq!(state["ids"], json!(["a"])); } else { assert!(state["ids"].is_null()); }
    }
}
