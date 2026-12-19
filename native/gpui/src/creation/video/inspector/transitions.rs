//! The incoming clip owns the transition. Its timing and the clips below stay independent.
use super::*;

const KINDS: &[(&str, &str)] = &[
    ("dissolve", "叠化"), ("pushLeft", "向左推入"), ("pushRight", "向右推入"), ("zoom", "缩放"),
];

// Count the union of the lower picture lanes. Only the first frame in each
// storyboard shot matters for coverage; cuts end the hold even on an empty shot.
fn covered(tracks: &[Value], first: i64, last: i64) -> i64 {
    let mut ranges = Vec::new();
    let mut add = |a: i64, b: i64| {
        let (a, b) = (a.max(first), b.min(last));
        if b > a { ranges.push((a, b)); }
    };
    for t in tracks.iter().filter(|t| !audio(t) && t["hidden"] != true)
        .flat_map(|lane| std::iter::once(lane).chain(rows(&lane["generations"]).iter().filter(|g| g["hidden"] != true))) {
        if !ai(t) {
            for c in rows(&t["clips"]) { add(start(c), end(c)); }
        } else if t["preview"] != true && t["selectedId"].is_string() {
            add(start(t), end(t));
        } else {
            let mut cuts = BTreeMap::from([(0, false)]);
            for shot in rows(&t["shots"]).iter().filter(|s| start(s) < duration(t)) {
                cuts.insert(start(shot), shot["extendFirst"] == true);
            }
            let frames: std::collections::BTreeSet<_> = rows(&t["frames"]).iter().map(|f| frame(&f["at"])).collect();
            let mut stop = duration(t);
            for (cut, extend) in cuts.into_iter().rev() {
                if let Some(&at) = frames.range(cut..stop).next() {
                    add(start(t) + if extend { cut } else { at }, start(t) + stop);
                }
                stop = cut;
            }
        }
    }
    ranges.sort_unstable();
    let mut edge = first;
    ranges.into_iter().map(|(a, b)| {
        let n = (b - edge.max(a)).max(0);
        edge = edge.max(b);
        n
    }).sum()
}

fn range_hint(clip: &Value, draft: &Value, frames: i64, lower: &[Value]) -> String {
    if frames < 1 { return "转场时长须为正整数帧".into(); }
    let original = &clip["transition"];
    let elapsed = if duration(original) == frames && kind(original) == kind(draft) { frame(&draft["elapsed"]) } else { 0 };
    let n = (frames - elapsed).min(duration(clip));
    if n <= 0 { return "入场已结束，修改时长可从本段开头重新开始。".into(); }
    let at = start(clip);
    let mut text = format!("第 {at}–{} 帧 · 实际 {n} 帧", at + n - 1);
    if elapsed > 0 { text.push_str(&format!(" · 已过 {elapsed} 帧")); }
    if frames - elapsed > n { text.push_str(" · 到片尾截断"); }
    let gaps = n - covered(lower, at, at + n);
    if gaps > 0 { text.push_str(&format!("。下层有 {gaps} 帧空白，转场会露出黑底。")); }
    text
}

impl CreationPanel {
    pub(super) fn collect_transition(&self, clip: &mut Value, cx: &App) -> Result<(), String> {
        let scope = format!("transition:{}", self.prop_prefix(clip));
        let Some(state) = self.form.get(&scope) else { return Ok(()) };
        if state["source"] != clip["transition"] { return Ok(()); }
        let mut draft = state["draft"].clone();
        if draft.is_null() {
            clip.as_object_mut().unwrap().remove("transition");
        } else {
            if let Some(field) = self.fields.get(&scope) {
                let frames = field.read(cx).value().trim().parse::<i64>().ok().filter(|&n| n > 0)
                    .ok_or("转场时长须为正整数帧")?;
                draft["duration"] = json!(frames);
            }
            clip["transition"] = draft;
        }
        Ok(())
    }

    pub(super) fn clip_transition(&mut self, clip: &Value, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let scope = format!("transition:{}", self.prop_prefix(clip));
        let state = &mut self.form[&scope];
        if state["source"] != clip["transition"] {
            self.fields.remove(&scope);
            state["source"] = clip["transition"].clone();
            state["draft"] = clip["transition"].clone();
        }
        let draft = state["draft"].clone();
        let add = draft.is_null();
        let open = !add && state["open"] == true;
        let bypass = draft["enabled"] == false;
        let symbol = if add { "＋" } else if open { "▾" } else { "▸" };
        let mut title = format!("{symbol} 入场转场");
        if let Some((_, name)) = KINDS.iter().find(|(k, _)| *k == kind(&draft)) { title.push_str(&format!(" · {name}")); }
        if bypass { title.push_str(" · 旁路"); }
        let owner = scope.clone();
        let length = duration(clip);
        let toggle = self.property_action(format!("{scope}toggle"), &title, window, cx, move |this, _| {
            if add {
                let frames = this.sequence().map(|s| seconds_to_frames(s, 0.5)).unwrap_or(1).clamp(1, length);
                this.form[&owner]["draft"] = json!({"kind":"dissolve", "duration":frames});
            }
            this.form[&owner]["open"] = json!(!open);
        }).selected(open).px_2().h(px(32.)).text_size(type_px(15.));
        let body = div().flex().flex_col().gap_1().flex_none().child(style::actions().child(toggle));
        if !open { return body; }

        let mut choices = style::actions().gap_1();
        for &(mode, title) in KINDS {
            let owner = scope.clone();
            let selected = kind(&draft) == mode;
            choices = choices.child(self.property_action(format!("{scope}{mode}"), title, window, cx,
                move |this, _| this.form[&owner]["draft"]["kind"] = json!(mode))
                .px_2().text_size(type_px(15.)).selected(selected).when(selected, |b| b.underline()));
        }
        let owner = scope.clone();
        let field = self.live_field(&scope, "转场时长（帧）", &draft["duration"].to_string(), window, cx);
        let frames = self.value(&scope, cx).trim().parse().unwrap_or(0);
        let controls = style::actions().gap_1().items_end()
            .child(field.w(px(104.)).flex_grow(1.))
            .child(self.property_action(format!("{scope}bypass"), if bypass { "启用" } else { "旁路" }, window, cx,
                move |this, _| this.form[&owner]["draft"]["enabled"] = json!(bypass)).px_2())
            .child(self.property_action(format!("{scope}remove"), "移除", window, cx, move |this, _| {
                this.fields.remove(&scope);
                this.form[&scope]["draft"] = Value::Null;
            }).px_2());
        let tracks = self.sequence().map(|s| rows(&s["tracks"])).unwrap_or_default();
        let lower = tracks.iter().position(|t| id(t) == self.video.track).map_or(&[][..], |i| &tracks[i + 1..]);
        body.child(choices).child(controls).child(hint(&range_hint(clip, &draft, frames, lower), self.palette))
    }
}

#[cfg(test)]
#[test]
fn entrance_range_excludes_gaps_and_tracks_sliced_progress_until_retimed() {
    let layers = json!([
        {"kind":"audio","clips":[{"start":0,"duration":50}]},
        {"kind":"video","hidden":true,"clips":[{"start":0,"duration":50}]},
        {"kind":"image","clips":[{"start":1,"duration":3},{"start":3,"duration":2}]},
        {"kind":"aiVideo","start":4,"duration":9,"preview":true,"selectedId":"v",
         "shots":[{"start":0},{"start":3},{"start":5,"extendFirst":true}],
         "frames":[{"at":1,"submit":false},{"at":7}]}]);
    // [3,5) + [5,7) + [9,12)
    assert_eq!(covered(rows(&layers), 3, 12), 7);
    let clip = json!({"start":3,"duration":9,"transition":{"kind":"dissolve","duration":10,"elapsed":6}});
    let info = |n| range_hint(&clip, &clip["transition"], n, rows(&layers));
    assert!(info(10).contains("实际 4 帧 · 已过 6 帧"));
    assert!(info(12).contains("实际 9 帧 · 到片尾截断。下层有 2 帧空白"));
    assert!(info(3).contains("第 3–5 帧"));
}
