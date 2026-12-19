//! A frame refers to one project image. Duplicating it copies its saved direction, not the media.
use super::*;

enum ReferenceEdit<'a> { CopyTo(i64), ReplaceWith(&'a str) }

fn edit_reference(track: &mut Value, key: &str, edit: ReferenceEdit<'_>) -> Result<(), String> {
    editable(track)?;
    let source = find(&track["frames"], key).ok_or("关键帧已移除或已裁去")?;
    let from = frame(&source["at"]);
    if !(0..duration(track)).contains(&from) { return Err("关键帧已在片段外，请先恢复片段长度".into()); }
    match edit {
        ReferenceEdit::ReplaceWith(image) => {
            if source["assetId"] == image { return Err("关键帧已使用这张图片".into()); }
            put_marker(track, "frames", from, image)
        }
        ReferenceEdit::CopyTo(cursor) => {
            let at = cursor - start(track);
            if !contains(track, cursor) || shot_at(track, at).map(start) != shot_at(track, from).map(start) {
                return Err("请把播放头移到本镜头内".into());
            }
            let frames = rows(&track["frames"]);
            let index = frames.partition_point(|m| frame(&m["at"]) < at);
            if frames.get(index).is_some_and(|m| frame(&m["at"]) == at) {
                return Err("播放头处已有关键帧，请移到空位后复制".into());
            }
            let mut copy = source.clone();
            copy["id"] = json!(uid());
            copy["at"] = json!(at);
            list(track, "frames").insert(index, copy);
            Ok(())
        }
    }
}

impl CreationPanel {
    // Insert from an image or entity without abandoning the editor or its unsaved text.
    pub(in crate::creation) fn frame_destinations(&self, key: &str, image: &Value, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let open = self.form["frameDestinations"] == key;
        let owner = key.to_owned();
        let mut bar = style::actions().child(self.action(format!("video-send-{key}"), "用于视频关键帧", window, cx,
            move |this, _| this.form["frameDestinations"] = if open { Value::Null } else { json!(owner) }).selected(open));
        if !open { return bar; }
        let mut found = false;
        for seq in rows(&self.data["project"]["sequences"]) {
            let sequence = id(seq);
            let cursor = self.video.stored_cursor(&self.data, sequence);
            for track in rows(&seq["tracks"]).iter().filter(|t| t["locked"] != true)
                .flat_map(|t| rows(&t["generations"])).filter(|g| kind(g) == "aiVideo") {
                let at = if contains(track, cursor) { cursor } else { start(track) };
                let replace = rows(&track["frames"]).iter().any(|f| frame(&f["at"]) == at - start(track));
                let verb = if replace { "替换" } else { "放入" };
                let title = format!("{verb}「{}」· {} · 第 {at} 帧", label(&seq["name"]), label(&track["name"]));
                let Ok(edits) = cut_edits(track, at, image.as_str(), false) else { continue };
                let args = json!({"sequenceId":sequence,"edits":edits});
                bar = bar.child(self.action(format!("video-send-{key}-{sequence}-{}", id(track)), &title, window, cx,
                    move |this, cx| {
                        this.form["frameDestinations"] = Value::Null;
                        this.send("timeline.edit", args.clone(), cx);
                    }));
                found = true;
            }
        }
        if !found { bar = bar.child(creation_hint("请先在视频页添加视频生成片段，或解锁所在轨道。", self.palette)); }
        bar
    }

    pub(super) fn reference_actions(&self, track: &Value, mark: &Value, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let scope = format!("video-reference-{}-{}", id(track), id(mark));
        let mut bar = style::actions().flex_none().gap_1();
        if find(&self.data["project"]["assets"], label(&mark["assetId"])).is_some_and(|a| kind(a) == "image") {
            let key = id(mark).to_owned();
            bar = bar.child(self.action(format!("{scope}-copy"), "复制到播放头", window, cx, move |this, cx| {
                let cursor = this.video.cursor;
                this.track_edit(cx, |t| edit_reference(t, &key, ReferenceEdit::CopyTo(cursor)));
            }).px_2().text_size(type_px(15.)));
        } else {
            bar = bar.child(creation_hint("原图已失效，请替换图片", self.palette).text_size(type_px(14.)));
        }
        let key = id(mark).to_owned();
        bar.child(self.action(format!("{scope}-replace"), "用当前素材替换", window, cx, move |this, cx| {
            let image = this.video.asset.clone();
            if !find(&this.data["project"]["assets"], &image).is_some_and(|a| kind(a) == "image") {
                this.error = Some("请先在素材库选择一张图片".into());
                return;
            }
            this.track_edit(cx, |t| edit_reference(t, &key, ReferenceEdit::ReplaceWith(&image)));
        }).px_2().text_size(type_px(15.)))
    }
}

#[cfg(test)]
#[test]
fn reference_edits_keep_direction_and_trimmed_frames_and_respect_cut_ownership() {
    use ReferenceEdit::*;
    let mut track = new_track("aiVideo", 100, 60);
    put_marker(&mut track, "shots", 30, "").unwrap();
    let source = json!({"id":"source","at":20,"assetId":"rain","submit":false,"prompt":"回头",
        "fields":{"景别":"特写"},"entities":[{"entityId":"actor"}],"assetIds":["light"]});
    track["frames"] = json!([{"id":"head","at":5},source,{"id":"tail","at":50}]);
    resize_track(&mut track, 50, false, true).unwrap();
    resize(&mut track, 35, false).unwrap();
    let before = track.clone();
    for cursor in [109, 120, 130, 145] {
        assert!(edit_reference(&mut track, "source", CopyTo(cursor)).is_err());
    }
    for key in ["head", "tail", "gone"] {
        assert!(edit_reference(&mut track, key, ReplaceWith("new")).is_err());
    }
    assert_eq!(track, before);
    edit_reference(&mut track, "source", CopyTo(110)).unwrap();
    let key = id(&track["frames"][0]).to_owned();
    assert_ne!(key, "source");
    assert_eq!(track["frames"][0]["assetId"], "rain");
    assert!(edit_reference(&mut track, "source", CopyTo(110)).is_err());
    edit_reference(&mut track, &key, ReplaceWith("new")).unwrap();
    resize(&mut track, 50, false).unwrap();
    resize_track(&mut track, 60, false, true).unwrap();
    let mut copy = source.clone();
    copy["id"] = json!(key);
    copy["at"] = json!(10);
    copy["assetId"] = json!("new");
    assert_eq!(track["frames"], json!([{"id":"head","at":5},copy,source,{"id":"tail","at":50}]));
}
