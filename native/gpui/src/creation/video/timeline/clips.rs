//! Selections and the local clipboard hold clip identities, never media or edited copies.
use super::*;
use std::collections::BTreeSet;

pub(super) const CLIPS: &str = "videoClips";

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Action { Copy, Paste, PasteHere, Move, MoveHere, Remove }

fn ordinary(track: &Value) -> bool {
    !ai(track) && track["locked"] != true && !track["linkedTrackId"].is_string()
}

fn belongs_to(state: &Value, project: &Value, seq: &Value) -> bool {
    state["project"] == project["id"] && state["sequence"] == seq["id"]
}

fn bind(state: &mut Value, project: &Value, seq: &Value) {
    if !belongs_to(state, project, seq) {
        *state = json!({"project":project["id"], "sequence":seq["id"], "revision":project["revision"]});
    } else if state["revision"] != project["revision"] {
        let live: BTreeSet<_> = rows(&seq["tracks"]).iter().filter(|t| ordinary(t))
            .flat_map(|t| rows(&t["clips"])).map(id).collect();
        if let Some(ids) = state["ids"].as_array_mut() { ids.retain(|key| live.contains(label(key))); }
        if rows(&state["clipboard"]).iter().any(|key| !live.contains(label(key))) { state["clipboard"] = Value::Null; }
        state["revision"] = project["revision"].clone();
    }
}

pub(super) fn members<'a>(seq: &'a Value, ids: &'a [String]) -> impl Iterator<Item = (&'a Value, &'a Value)> {
    let keys: BTreeSet<_> = ids.iter().map(String::as_str).collect();
    rows(&seq["tracks"]).iter().flat_map(|t| rows(&t["clips"]).iter().map(move |c| (t, c)))
        .filter(move |(_, c)| keys.contains(id(c)))
}

// A missing trackId preserves all original lanes. The backend expands linked audio once.
pub(super) fn edit(op: &str, ids: &[String], delta: Option<i64>, track: Option<&str>) -> Value {
    let mut args = json!({"ids":ids});
    if let Some(n) = delta { args["delta"] = json!(n); }
    if let Some(key) = track { args["trackId"] = json!(key); }
    json!({"op":op, "args":args})
}

fn command_at(action: Action, seq: &Value, ids: &[String], playhead: i64, track: &str) -> Option<Value> {
    let op = match action {
        Action::Remove => return Some(edit("clips.remove", ids, None, None)),
        Action::MoveHere => return Some(edit("clips.move", ids, None, Some(track))),
        Action::Paste | Action::PasteHere => "clips.copy",
        Action::Move => "clips.move",
        Action::Copy => return None,
    };
    let first = members(seq, ids).map(|(_, c)| start(c)).min()?;
    Some(edit(op, ids, Some(playhead - first), (action == Action::PasteHere).then_some(track)))
}

impl CreationPanel {
    pub(super) fn clip_sequence(&self) -> Option<&Value> {
        self.sequence().filter(|seq| belongs_to(&self.form[CLIPS], &self.data["project"], seq))
    }

    pub(super) fn selected_clip_ids(&self, seq: &Value) -> Vec<String> {
        let selected = &self.form[CLIPS]["ids"];
        if selected.is_array() { return rows(selected).iter().map(|key| label(key).to_owned()).collect(); }
        find(&seq["tracks"], &self.video.track).filter(|t| ordinary(t))
            .and_then(|t| clip_at(t, self.video.cursor)).map(|c| id(c).to_owned()).into_iter().collect()
    }

    pub(super) fn clip_action(&mut self, action: Action, cx: &mut Context<Self>) {
        let Some(seq) = self.clip_sequence() else { return };
        let paste = matches!(action, Action::Paste | Action::PasteHere);
        let ids = if paste { rows(&self.form[CLIPS]["clipboard"]).iter().map(|key| label(key).to_owned()).collect() }
            else { self.selected_clip_ids(seq) };
        if ids.is_empty() { return; }
        if action == Action::Copy {
            self.form[CLIPS]["clipboard"] = json!(ids);
        } else if let Some(edit) = command_at(action, seq, &ids, self.video.cursor, &self.video.track) {
            self.timeline_batch(vec![edit], cx);
        }
    }

    pub(super) fn clip_actions(&mut self, seq: &Value, window: &mut Window, cx: &mut Context<Self>) -> Div {
        bind(&mut self.form[CLIPS], &self.data["project"], seq);
        let count = self.selected_clip_ids(seq).len();
        let copied = rows(&self.form[CLIPS]["clipboard"]).len();
        let here = find(&seq["tracks"], &self.video.track).is_some_and(ordinary);
        // Keep a single row even in gaps: cursor movement must not resize the program view.
        let mut bar = style::actions().gap_1().min_h(px(32.)).flex_shrink_0();
        for (action, title, enabled) in [
            (Action::Copy, "复制", count > 0), (Action::Paste, "粘贴到播放头", copied > 0),
            (Action::Move, "移到播放头", count > 0), (Action::PasteHere, "粘贴至当前轨", here && copied > 0),
            (Action::MoveHere, "仅换至当前轨", here && count > 0), (Action::Remove, "删除所选", count > 0),
        ] {
            if !enabled { continue; }
            let button = self.action(format!("video-clips-{title}"), title, window, cx,
                move |this, cx| this.clip_action(action, cx)).px_2().h(px(32.)).text_size(px(15.))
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
    assert_eq!(at(Action::Paste), json!({"op":"clips.copy","args":{"ids":ids,"delta":-8}}));
    assert_eq!(at(Action::PasteHere)["args"], json!({"ids":ids,"delta":-8,"trackId":"dest"}));
    assert_eq!(at(Action::MoveHere)["args"], json!({"ids":ids,"trackId":"dest"}));
    let drag = Drag { target: Target::Block { clip: Some("b".into()), edge: Edge::Body },
        anchor: 52, delta: -32, snap: false, scale_key: false, points: vec![], edges: vec![50,55,20,30], ids, revision: json!(1) };
    let ui = VideoState { track: "v".into(), ..Default::default() };
    let (preview, edit, cursor) = drag.project(&seq, &ui).unwrap();
    assert_eq!(edit, json!({"op":"clips.move","args":{"ids":["b","a"],"delta":-20}}));
    assert_eq!(cursor, 30);
    assert_eq!(preview["tracks"][0]["clips"][1]["start"], 30);
    for track in rows(&preview["tracks"]) { assert_eq!(start(&track["clips"][0]), 0); }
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
