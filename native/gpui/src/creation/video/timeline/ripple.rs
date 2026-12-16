//! Downstream cuts belong to the picture lane, even when the user grabbed
//! one of its soundtracks. The timeline service expands each linked group.
use super::*;

fn pictures(seq: &Value) -> impl Iterator<Item = (&str, (&Value, &Value))> {
    rows(&seq["tracks"]).iter().filter(|t| kind(t) == "video").flat_map(|t|
        blocks(t).filter_map(move |c| Some((clips::link(c)?, (t, c)))))
}

// After clips.remove, move only surviving cuts. Count each removed span once
// per lane, including overlapping selections, and keep pre-existing gaps.
pub(super) fn close_gaps(seq: &Value, ids: &[String]) -> Vec<Value> {
    let linked: BTreeMap<_, _> = pictures(seq).collect();
    let picture = |c: &Value| c["link"].as_str().and_then(|key| linked.get(key));
    let removed: std::collections::BTreeSet<_> = clips::members(seq, ids)
        .map(|(_, c)| id(picture(c).map_or(c, |&(_, video)| video))).collect();
    let mut moves: BTreeMap<i64, Vec<String>> = BTreeMap::new();
    for track in rows(&seq["tracks"]) {
        let mut closed = 0;
        let mut until = 0;
        let mut ordered: Vec<_> = blocks(track).collect();
        ordered.sort_by_key(|c| start(c));
        for c in ordered {
            if audio(track) && picture(c).is_some() { continue; }
            if removed.contains(id(c)) {
                closed += (end(c) - start(c).max(until)).max(0);
                until = until.max(end(c));
            } else if closed > 0 && start(c) >= until {
                moves.entry(closed).or_default().push(id(c).to_owned());
            }
        }
    }
    moves.into_iter().map(|(frames, ids)| clips::edit("clips.move", &ids, Some(-frames), None)).collect()
}

pub(super) fn trim(original: &Value, preview: &mut Value, track_id: &str, key: &str, edge: Edge,
    mut args: Value) -> Result<Vec<Value>, String> {
    let track = find(&original["tracks"], track_id).ok_or("请选择轨道")?;
    let clip = find(&track["clips"], key).ok_or("请选择片段")?;
    let delta = duration(&args) - duration(clip);
    let (lane, source) = if audio(track) && let Some(link) = clip["link"].as_str() {
        pictures(original).find_map(|(key, pair)| (key == link).then_some(pair)).unwrap_or((track, clip))
    } else { (track, clip) };
    let mut later: Vec<_> = blocks(lane).filter(|c| start(c) >= end(source))
        .map(|c| id(c).to_owned()).collect();
    clips::move_preview(preview, &later, delta, None)?;
    if edge == Edge::Tail {
        return Ok(vec![command(track_id, "clip.ripple", json!({"clipId":key, "delta":delta}))]);
    }
    // Keep the timeline start fixed while the source in-point changes. Extend
    // by making room first (also at frame zero); shorten by closing up last.
    later.push(key.to_owned());
    let shift = clips::edit("clips.move", &later, Some(delta), None);
    if delta > 0 { args["start"] = clip["start"].clone(); }
    let trim = command(track_id, "clip.trim", args);
    Ok(if delta > 0 { vec![shift, trim] } else { vec![trim, shift] })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cut() -> Value {
        json!({"tracks":[
            {"kind":"video","id":"picture","clips":[
                {"id":"a","link":"first","start":0,"duration":30,"offset":8},
                {"id":"b","link":"next","start":35,"duration":15,"offset":1},
                {"id":"c","start":50,"duration":5,"offset":0}]},
            {"kind":"audio","id":"audio","clips":[{"id":"sound","link":"first","start":0,"duration":30,"offset":8}]},
            {"kind":"audio","id":"next-audio","clips":[{"id":"other","link":"next","start":35,"duration":15,"offset":1}]},
            {"kind":"audio","id":"music","clips":[{"id":"score","start":35,"duration":10,"offset":0}]}
        ]})
    }

    #[test]
    fn ripple_delete_closes_only_removed_spans_per_lane_and_counts_paired_audio_once() {
        let mut seq = cut();
        let close = |seq: &Value, ids: &[&str]| close_gaps(seq, &ids.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        let shift = |ids: &[&str], delta| json!({"op":"clips.move","args":{"ids":ids,"delta":delta}});
        assert_eq!(close(&seq, &["sound"]), [shift(&["b","c"], -30)]);
        assert_eq!(close(&seq, &["a","sound","other"]), [shift(&["c"], -45)]);
        list(&mut seq["tracks"][0], "clips").push(json!({"id":"d","start":65,"duration":10}));
        list(&mut seq["tracks"][3], "clips").push(json!({"id":"end","start":45,"duration":10}));
        assert_eq!(close(&seq, &["score","a","c"]), [
            shift(&["end"], -10), shift(&["b"], -30), shift(&["d"], -35),
        ]);
        seq["tracks"][0]["clips"][1]["start"] = json!(25);
        assert_eq!(close(&seq, &["a","b"]), [shift(&["c","d"], -40)]);
    }

    #[test]
    fn dragging_linked_audio_ripples_the_picture_cut_and_preserves_gaps_and_unrelated_music() {
        let mut ui = VideoState { track:"audio".into(), ..Default::default() };
        ui.desk.pointer = Pointer::Ripple;
        for (edge, drag, change) in [(Edge::Head, 6, -6), (Edge::Head, -4, 4), (Edge::Tail, -6, -6), (Edge::Tail, 4, 4)] {
            let (seq, edits, cursor) = edge_drag(Some("sound"), edge, drag).project(&cut(), &ui).unwrap();
            let tracks = &seq["tracks"];
            for t in [0, 1] {
                let c = &tracks[t]["clips"][0];
                assert_eq!((start(c), duration(c)), (0, 30 + change));
                assert_eq!(c["offset"], if edge == Edge::Head { 8 + drag } else { 8 });
            }
            assert_eq!(start(&tracks[0]["clips"][1]), 35 + change);
            assert_eq!(start(&tracks[2]["clips"][0]), 35 + change);
            assert_eq!(start(&tracks[3]["clips"][0]), 35);
            if edge == Edge::Head {
                assert_eq!(cursor, 0);
                let i = usize::from(change > 0);
                assert_eq!(edits[i]["op"], "clip.trim");
                assert_eq!(edits[i]["args"]["start"], drag.max(0));
                assert_eq!(edits[1-i], json!({"op":"clips.move","args":{"ids":["b","c","sound"],"delta":change}}));
            } else {
                assert_eq!(cursor, 29 + change);
                assert_eq!(edits, [command("audio", "clip.ripple", json!({"clipId":"sound","delta":change}))]);
            }
        }
        let mut locked = cut();
        locked["tracks"][2]["locked"] = json!(true);
        assert!(edge_drag(Some("sound"), Edge::Tail, -3).project(&locked, &ui).is_err());
    }
}
