//! Sequence edits work on a copy of the complete, currently displayed revision.
//! Project time and media offsets are frames; storyboard marks are local to one generation.
use super::*;

pub(super) fn frame(v: &Value) -> i64 { v.as_i64().unwrap_or_default() }
pub(super) fn ai(t: &Value) -> bool { matches!(kind(t), "aiVideo" | "aiAudio") }
pub(super) fn audio(t: &Value) -> bool { matches!(kind(t), "audio" | "aiAudio") }
pub(super) fn fps(seq: &Value) -> f64 { frame(&seq["fps"]) as f64 / frame(&seq["fpsDen"]).max(1) as f64 }
pub(super) fn curve_weight(ease: &str, t: f64) -> f64 {
    match ease { "hold" => 0., "smooth" => t * t * (3. - 2. * t), _ => t }
}
pub(super) fn seconds_to_frames(seq: &Value, seconds: f64) -> i64 {
    (seconds * frame(&seq["fps"]) as f64 / frame(&seq["fpsDen"]).max(1) as f64).round() as i64
}

// Compare in seconds, then convert the single chosen step at the sequence's exact rate.
fn seconds(seq: &Value, length: i64) -> f64 {
    length as f64 * frame(&seq["fpsDen"]).max(1) as f64 / frame(&seq["fps"]) as f64
}

pub(super) fn ai_seconds(frames: i64, rate: f64, length: bool) -> i64 {
    ((frames as f64 / rate).round() as i64).max(i64::from(length))
}

pub(super) fn second_at(seq: &Value, at: i64) -> i64 {
    seconds_to_frames(seq, seconds(seq, at).round().max(0.))
}

pub(super) fn snap_duration(seq: &Value, length: i64) -> i64 {
    seconds_to_frames(seq, seconds(seq, length).round().max(1.)).max(1)
}

pub(super) fn model_fits(track: &Value, spec: &Value) -> bool {
    if let Some(key) = spec["provider"].as_str() && key != providers::clip(track) { return false; }
    if track["kind"] == "aiVideo" && spec["mode"].is_string() && providers::output_kind(spec) != "video" { return false; }
    if track["mode"] == "animatic" { return providers::accepts_video(spec); }
    if spec["mode"] != "t2v" || spec["references"]["max"].as_i64().is_some_and(|n| n > 0) { return true; }
    let has_refs = |v: &Value| !rows(&v["assetIds"]).is_empty();
    !has_refs(&track["director"])
        && !rows(&track["shots"]).iter().any(|s| start(s) < duration(track) && has_refs(s))
        && !rows(&track["frames"]).iter().any(|f| frame(&f["at"]) < duration(track)
            && (f["submit"] == true || rows(&f["assetIds"]).iter().any(|item| *item != f["assetId"])))
}

pub(super) fn snap_track_duration(seq: &Value, track: &Value, length: i64) -> i64 {
    if matches!(label(&track["mode"]), "tts" | "sfx") { return snap_duration(seq, length); }
    let spec = &track["modelSpec"];
    if spec["model"] == track["model"] && model_fits(track, spec) {
        let target = seconds(seq, length);
        if let Some(step) = rows(&spec["durations"]).iter().filter_map(Value::as_f64)
            .min_by(|a, b| (a - target).abs().total_cmp(&(b - target).abs())) {
            return seconds_to_frames(seq, step);
        }
    }
    snap_duration(seq, length)
}
// Same signed integration and half-open frame selection as creation/retime.ts.
pub(super) struct SpeedSpan { pub at: f64, source: f64, pub speed: f64 }

impl SpeedSpan {
    pub fn source_at(&self, local: f64) -> f64 { self.source + (local - self.at) * self.speed }

    pub fn picture(&self, local: i64) -> i64 {
        let value = self.source_at(local as f64);
        let at = if (value - value.round()).abs() <= 1e-9 { value.round() } else { value };
        if self.speed < 0. { at.ceil() as i64 - 1 } else { at.floor() as i64 }
    }
}

pub(super) fn speed_points(clip: &Value) -> BTreeMap<i64, f64> {
    let mut keys = BTreeMap::from([(0, clip["speed"].as_f64().unwrap_or(1.))]);
    for key in rows(&clip["speedKeys"]) {
        if let Some(speed) = key["speed"].as_f64() { keys.insert(frame(&key["at"]), speed); }
    }
    keys
}

pub(super) fn speed_spans(timing: &Value, length: i64) -> Vec<SpeedSpan> {
    let mut keys = speed_points(timing);
    keys.retain(|at, _| *at < length);
    // Offset names the lowest source boundary, which may occur after a turn.
    let mut spans = Vec::with_capacity(keys.len());
    let (mut source, mut low) = (0., 0_f64);
    let mut keys = keys.into_iter().peekable();
    while let Some((at, speed)) = keys.next() {
        spans.push(SpeedSpan { at: at as f64, source, speed });
        let end = keys.peek().map_or(length, |&(next, _)| next);
        source += (end - at) as f64 * speed;
        low = low.min(source);
    }
    let offset = timing["offset"].as_f64().unwrap_or_default();
    for span in &mut spans { span.source = offset + (span.source - low); }
    spans
}

pub(super) fn start(v: &Value) -> i64 { frame(&v["start"]) }
pub(super) fn duration(v: &Value) -> i64 { frame(&v["duration"]) }
pub(super) fn end(v: &Value) -> i64 { start(v) + duration(v) }
pub(super) fn contains(v: &Value, at: i64) -> bool { (start(v)..end(v)).contains(&at) }
pub(super) fn list<'a>(v: &'a mut Value, key: &str) -> &'a mut Vec<Value> {
    if v[key].is_null() { v[key] = json!([]); }
    v[key].as_array_mut().unwrap()
}

pub(super) fn track_name(k: &str) -> &'static str {
    match k { "aiVideo" => "AI 视频", "aiAudio" => "AI 音频", "audio" => "音频", "image" => "图像", _ => "视频" }
}

pub(super) fn new_track(k: &str, at: i64, length: i64) -> Value {
    let mut t = json!({"id":uid(), "kind":k, "name":track_name(k), "start":at, "duration":length, "clips":[]});
    if ai(&t) {
        t["director"] = json!({"prompt":""});
        if audio(&t) {
            t["mode"] = json!("tts");
            t["cues"] = json!([]);
        } else {
            t["mode"] = json!("references");
            t["shots"] = json!([{"id":uid(), "start":0, "prompt":""}]);
            t["frames"] = json!([]);
        }
    }
    t
}

// A lane is also the editing target on a media cut or in a gap. A storyboard
// carries its own stable ID for the inspector, markers, jobs and paired sound.
pub(super) fn blocks(t: &Value) -> impl DoubleEndedIterator<Item = &Value> {
    rows(&t["clips"]).iter().chain(rows(&t["generations"]))
}

pub(super) fn owns(t: &Value, key: &str) -> bool {
    id(t) == key || find(&t["generations"], key).is_some()
}

pub(super) fn owner<'a>(seq: &'a Value, key: &str) -> Option<&'a Value> {
    rows(&seq["tracks"]).iter().find(|t| owns(t, key))
}

pub(super) fn subject<'a>(seq: &'a Value, key: &str) -> Option<&'a Value> {
    let lane = owner(seq, key)?;
    Some(find(&lane["generations"], key).unwrap_or(lane))
}

pub(super) fn subject_mut<'a>(seq: &'a mut Value, key: &str) -> Option<&'a mut Value> {
    let lane = list(seq, "tracks").iter_mut().find(|t| owns(t, key))?;
    if id(lane) == key { return Some(lane); }
    list(lane, "generations").iter_mut().find(|g| id(g) == key)
}

pub(super) fn generation_at(lane: &Value, at: i64) -> Option<&Value> {
    rows(&lane["generations"]).iter().rev().find(|g| contains(g, at))
}

pub(super) fn extent(seq: &Value) -> i64 {
    rows(&seq["tracks"]).iter().map(|t| blocks(t).map(end).max().unwrap_or_else(|| end(t)))
        .chain(rows(&seq["compositions"]).iter().map(end))
        .max().unwrap_or_default()
}

pub(super) fn animation_origin(clip: &Value) -> f64 {
    clip["offset"].as_f64().unwrap_or_default() + clip["animationShift"].as_f64().unwrap_or_default()
}

pub(super) fn clip_at(track: &Value, at: i64) -> Option<&Value> {
    rows(&track["clips"]).iter().find(|c| contains(c, at))
}

pub(super) fn shot_at(track: &Value, local: i64) -> Option<&Value> {
    rows(&track["shots"]).iter().filter(|s| start(s) <= local).max_by_key(|s| start(s))
}

pub(super) fn held_frame(track: &Value, local: i64) -> Option<&Value> {
    let shot = shot_at(track, local)?;
    let next = rows(&track["shots"]).iter().map(start).filter(|&s| s > local).min()
        .unwrap_or(duration(track)).min(duration(track));
    let frames = rows(&track["frames"]).iter().filter(|f| (start(shot)..next).contains(&frame(&f["at"])));
    frames.clone().filter(|f| frame(&f["at"]) <= local).max_by_key(|f| frame(&f["at"]))
        .or_else(|| if shot["extendFirst"] == true { frames.min_by_key(|f| frame(&f["at"])) } else { None })
}

pub(super) fn preview_asset(t: &Value, cursor: i64) -> Option<&str> {
    if audio(t) || t["hidden"] == true { return None; }
    if !ai(t) {
        if let Some(key) = generation_at(t, cursor).and_then(|g| preview_asset(g, cursor)) { return Some(key); }
        return clip_at(t, cursor)?["assetId"].as_str();
    }
    if !contains(t, cursor) { return None; }
    if t["preview"] != true && t["selectedId"].is_string() { return t["selectedId"].as_str(); }
    Some(label(&held_frame(t, cursor - start(t))?["assetId"]))
}

pub(super) fn refresh_extent(track: &mut Value) {
    for group in ["clips", "generations"] {
        if let Some(items) = track.get_mut(group).and_then(Value::as_array_mut) { items.sort_by_key(start); }
    }
    let at = blocks(track).map(start).min().unwrap_or_default();
    let until = blocks(track).map(end).max().unwrap_or(at);
    track["start"] = json!(at);
    track["duration"] = json!(until - at);
}

pub(super) fn lane_kind(k: &str) -> &'static str {
    if matches!(k, "audio" | "aiAudio") { "audio" } else { "video" }
}

pub(super) fn asset_length(seq: &Value, asset: &Value) -> i64 {
    seconds_to_frames(seq, asset["duration"].as_f64().unwrap_or(5.)).max(1)
}

// Find the first fitting gap at or after the playhead on the chosen lane.
pub(super) fn insertion_time(lane: &Value, at: i64, length: i64) -> i64 {
    free_slot(lane, at, length, |end| end)
}

fn free_slot(lane: &Value, mut at: i64, length: i64, align: impl Fn(i64) -> i64) -> i64 {
    let mut cuts = blocks(lane).collect::<Vec<_>>();
    cuts.sort_by_key(|c| start(c));
    for cut in cuts {
        if start(cut) >= at + length { break; }
        if end(cut) > at { at = align(end(cut)); }
    }
    at
}

fn empty_lane(t: &Value, media: &str) -> bool {
    kind(t) == media && t["locked"] != true && duration(t) == 0 && blocks(t).next().is_none()
}

fn insertion_lane(seq: &mut Value, target: &str, k: &str, at: i64) -> usize {
    let tracks = list(seq, "tracks");
    let media = lane_kind(k);
    if let Some(i) = tracks.iter().position(|t| owns(t, target) && lane_kind(kind(t)) == media && t["locked"] != true) {
        return i;
    }
    if let Some(i) = tracks.iter().position(|t| empty_lane(t, media)) {
        return i;
    }
    tracks.push(new_track(media, at, 0));
    tracks.len() - 1
}

pub(super) fn insert_generation(seq: &mut Value, target: &str, mut block: Value) -> String {
    let key = id(&block).to_owned();
    let index = insertion_lane(seq, target, kind(&block), start(&block));
    let at = free_slot(&seq["tracks"][index], second_at(seq, start(&block)), duration(&block), |end| {
        let nearest = second_at(seq, end);
        if nearest >= end { nearest } else { seconds_to_frames(seq, seconds(seq, end).ceil()) }
    });
    let lane = &mut seq["tracks"][index];
    block["start"] = json!(at);
    list(lane, "generations").push(block);
    refresh_extent(lane);
    key
}

/// Return the lane and actual insertion frame. Each video stream keeps its own audio lane.
pub(super) fn insert_asset(seq: &mut Value, target: &str, asset: &Value, at: i64) -> (String, i64) {
    let k = kind(asset);
    let length = asset_length(seq, asset);
    let streams = if k == "video" { frame(&asset["audioStreams"]) } else { 0 };
    let index = insertion_lane(seq, target, k, at);
    let tracks = list(seq, "tracks");
    let at = insertion_time(&tracks[index], at, length);
    let mut clip = json!({"id":uid(), "assetId":asset["id"], "start":at, "duration":length, "offset":0});
    if streams > 0 { clip["link"] = json!(uid()); }
    list(&mut tracks[index], "clips").push(clip.clone());
    refresh_extent(&mut tracks[index]);
    for stream in 0..streams {
        let pos = index + 1 + stream as usize;
        if !tracks.get(pos).is_some_and(|t| empty_lane(t, "audio")) {
            let mut sound = new_track("audio", at, length);
            sound["name"] = json!(format!("原声 {} · {}", stream + 1, label(&asset["name"])));
            tracks.insert(pos, sound);
        }
        clip["stream"] = json!(stream);
        clip["id"] = json!(uid());
        list(&mut tracks[pos], "clips").push(clip.clone());
        refresh_extent(&mut tracks[pos]);
    }
    (id(&tracks[index]).to_owned(), at)
}

pub(super) fn editable(track: &Value) -> Result<(), String> {
    if track["locked"] == true { return Err(format!("请先解锁轨道：{}", label(&track["name"]))); }
    Ok(())
}

/// Clip IDs belong to one track. Only a real link (the AI owner's ID for generated audio) crosses lanes.
pub(super) fn set_range(seq: &mut Value, track_id: &str, clip_id: Option<&str>, at: i64, length: i64, offset: Option<Value>) -> Result<(), String> {
    let tracks = list(seq, "tracks");
    let lane = tracks.iter().find(|t| owns(t, track_id)).ok_or("请选择轨道")?;
    let owner = find(&lane["generations"], track_id).unwrap_or(lane);
    let take = &owner["resultTiming"];
    let speed = take["speed"].clone();
    let offset = if clip_id.is_some() { offset } else { Some(take.get("offset").cloned().unwrap_or(json!(0))) };
    let link = if let Some(key) = clip_id {
        find(&owner["clips"], key).ok_or("请选择片段")?["link"].as_str().map(str::to_owned)
    } else { Some(track_id.to_owned()) };
    for track in tracks {
        let selected = id(track) == track_id;
        let member = |c: &Value| (selected && Some(id(c)) == clip_id) || link.as_deref().is_some_and(|l| c["link"] == l);
        if !rows(&track["clips"]).iter().any(member) { continue; }
        editable(track)?;
        for c in list(track, "clips").iter_mut().filter(|c| member(c)) {
            c["start"] = json!(at);
            c["duration"] = json!(length);
            if let Some(offset) = &offset { c["offset"] = offset.clone(); }
            if clip_id.is_none() {
                if speed.is_null() { c.as_object_mut().unwrap().remove("speed"); }
                else { c["speed"] = speed.clone(); }
            }
        }
        refresh_extent(track);
    }
    Ok(())
}

pub(super) fn command(track: &str, op: &str, mut args: Value) -> Value {
    args["trackId"] = json!(track);
    json!({"op":op, "args":args})
}

pub(super) fn fine_command(track: &str, clip: &str, op: &str, input: &str) -> Result<Value, String> {
    let delta = input.trim().parse::<i64>().map_err(|_| "精剪位移请填整数帧，如 -3 或 +5")?;
    Ok(command(track, op, json!({"clipId":clip, "delta":delta})))
}

/// Ordinary cuts use absolute sequence time. AI shots and images share a local clock and one undo step.
pub(super) fn cut_edits(track: &Value, cursor: i64, image: Option<&str>, cut: bool) -> Result<Vec<Value>, String> {
    editable(track)?;
    let key = id(track);
    if kind(track) == "aiVideo" {
        if !contains(track, cursor) { return Err("请在视频生成片段内选择位置".into()); }
        let local = cursor - start(track);
        let mut edits = Vec::new();
        if cut { edits.push(command(key, "shot.set", json!({"start":local}))); }
        if let Some(asset) = image { edits.push(command(key, "frame.set", json!({"at":local,"assetId":asset}))); }
        return Ok(edits);
    }
    if image.is_some() { return Err("请将图片拖到视频生成片段上".into()); }
    if kind(track) == "aiAudio" { return Err("请先将配音版本转为素材片段".into()); }
    if track["linkedTrackId"].is_string() { return Err("请先解除原声关联，或编辑对应的视频生成片段".into()); }
    let clip = clip_at(track, cursor).filter(|c| cursor > start(c)).ok_or("请在片段内部切分")?;
    Ok(vec![command(key, "clip.split", json!({"id":id(clip), "at":cursor}))])
}

impl CreationPanel {
    pub(super) fn timeline_batch(&mut self, edits: Vec<Value>, cx: &mut Context<Self>) {
        self.video.stop();
        self.send("timeline.edit", json!({"sequenceId":self.video.sequence, "edits":edits}), cx);
    }

    pub(super) fn is_still(&self, lane: &Value, clip: &Value) -> bool {
        kind(lane) == "image" || find(&self.data["project"]["assets"], label(&clip["assetId"])).is_some_and(|a| kind(a) == "image")
    }

    pub(super) fn generated_sound(&self, clip: &Value) -> bool {
        let Some(link) = clip["link"].as_str() else { return false };
        self.sequence().and_then(|seq| subject(seq, link)).is_some_and(|g| kind(g) == "aiVideo")
    }

    pub(super) fn timeline_command(&mut self, op: &str, args: Value, cx: &mut Context<Self>) {
        let target = if matches!(op, "track.set" | "track.remove") {
            let Some(lane) = self.sequence().and_then(|s| owner(s, &self.video.track)) else { return };
            id(lane)
        } else { &self.video.track };
        self.timeline_batch(vec![command(target, op, args)], cx);
    }

    pub(super) fn cut_at_cursor(&mut self, image: Option<&str>, cut: bool, cx: &mut Context<Self>) {
        let Some(track) = self.sequence().and_then(|seq| subject(seq, &self.video.track)) else { return };
        match cut_edits(track, self.video.cursor, image, cut) {
            Ok(edits) => self.timeline_batch(edits, cx),
            Err(error) => self.error = Some(error),
        }
    }
}

pub(super) fn resize(t: &mut Value, length: i64, scale: bool) -> Result<(), String> {
    resize_track(t, length, scale, false)
}

pub(super) fn resize_track(t: &mut Value, length: i64, scale: bool, head: bool) -> Result<(), String> {
    if length <= 0 { return Err("时长至少为一帧".into()); }
    let old = duration(t);
    if length == old { return Ok(()); }
    if head {
        let at = end(t) - length;
        if at < 0 { return Err("该时长会越过时间线起点".into()); }
        t["start"] = json!(at);
    }
    t["duration"] = json!(length);
    // Right trims keep all local marks in place, including those beyond the new end.
    if !head && !scale { return Ok(()); }
    if t["selectedId"].is_string() && t["preview"] != true {
        let take = &t["resultTiming"];
        let speed = take["speed"].as_f64().unwrap_or(1.);
        let offset = take["offset"].as_f64().unwrap_or(0.);
        let (offset, speed) = if scale { (offset, speed * old as f64 / length as f64) }
            else { ((offset + (old - length) as f64 * speed).max(0.), speed) };
        if speed != 1. { t["resultTiming"] = json!({"offset":offset, "speed":speed}); }
        else if offset != 0. { t["resultTiming"] = json!({"offset":offset}); }
        else { t.as_object_mut().unwrap().remove("resultTiming"); }
    }
    let mut prior = t.as_object_mut().unwrap().remove("headTrim").unwrap_or_default();
    let mut hidden = Value::Null;
    // Match Math.round on negative half-frames in headTrim as well.
    let map = |f: i64| (f as f64 * length as f64 / old as f64 + 0.5).floor() as i64;
    for (key, pos) in [("shots", "start"), ("frames", "at"), ("cues", "at")] {
        let Some(items) = t.get_mut(key).and_then(Value::as_array_mut) else { continue };
        // Only the original start is hidden for a shot spanning the head. Keep its edited direction.
        if key == "shots" && let Some(at) = prior["opening"].as_i64()
            && let Some(opening) = items.iter_mut().find(|s| start(s) == 0) {
            opening["start"] = json!(at);
        }
        if let Some(before) = prior.get_mut(key).and_then(Value::as_array_mut) { items.append(before); }
        items.sort_by_key(|m| frame(&m[pos]));
        let mut previous = -1;
        for item in items.iter_mut() {
            let at = frame(&item[pos]);
            let new = if !scale { at + length - old } else if at < 0 { map(at).min(-1) }
                else if at < old { map(at).min(length - 1) } else { map(at) };
            if key != "cues" && new >= 0 && new == previous { return Err("调整后标记重叠，请加长片段或移动标记".into()); }
            if scale && item["duration"].is_number() {
                item["duration"] = json!((map(at + duration(item)) - new).max(1));
            }
            item[pos] = json!(new);
            previous = new;
        }
        let mut count = items.partition_point(|m| frame(&m[pos]) < 0);
        if key == "shots" && items.get(count).is_none_or(|s| start(s) != 0) {
            if count > 0 {
                count -= 1;
                hidden["opening"] = items[count]["start"].take();
                items[count]["start"] = json!(0);
            } else if head {
                // The service assigns the implicit opening its permanent ID on commit.
                items.insert(0, json!({"id":"", "start":0, "prompt":""}));
            }
        }
        if count > 0 { hidden[key] = Value::Array(items.drain(..count).collect()); }
    }
    if !hidden.is_null() { t["headTrim"] = hidden; }
    Ok(())
}

pub(super) fn put_marker(track: &mut Value, group: &str, at: i64, image: &str) -> Result<(), String> {
    if !(0..duration(track)).contains(&at) { return Err("请把播放头移到选中片段内".into()); }
    let pos = if group == "shots" { "start" } else { "at" };
    let marks = list(track, group);
    if let Some(m) = marks.iter_mut().find(|m| frame(&m[pos]) == at) {
        if group == "frames" { m["assetId"] = json!(image); }
    } else {
        marks.push(match group {
            "shots" => json!({"id":uid(), "start":at, "prompt":""}),
            "frames" => json!({"id":uid(), "at":at, "assetId":image, "prompt":"", "submit":true}),
            _ => json!({"id":uid(), "at":at, "text":""}),
        });
        marks.sort_by_key(|m| frame(&m[pos]));
    }
    Ok(())
}
