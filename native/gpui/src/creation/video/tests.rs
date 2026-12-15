use super::*;

#[test]
fn storyboard_holds_each_image_only_inside_its_shot_and_preserves_trimmed_marks() {
    let mut track = new_track("aiVideo", 30, 450);
    for cut in [150, 300] { put_marker(&mut track, "shots", cut, "").unwrap(); }
    for (at, image) in [(0, "first"), (90, "second"), (165, "third"), (300, "last")] {
        put_marker(&mut track, "frames", at, image).unwrap();
    }
    track["frames"][1]["submit"] = json!(false);
    assert_eq!(preview_asset(&track, 119), Some("first"));
    assert_eq!(preview_asset(&track, 120), Some("second"));
    assert_eq!(preview_asset(&track, 180), None);
    track["shots"][1]["extendFirst"] = json!(true);
    assert_eq!(preview_asset(&track, 180), Some("third"));
    resize(&mut track, 300, false).unwrap();
    assert_eq!(preview_asset(&track, 330), None);
    resize(&mut track, 450, false).unwrap();
    assert_eq!(preview_asset(&track, 330), Some("last"));
    resize(&mut track, 900, true).unwrap();
    assert_eq!(track["shots"][2]["start"], 600);
    assert_eq!(track["frames"][1]["at"], 180);
    assert_eq!(preview_asset(&track, 630), Some("last"));
}

#[test]
fn video_pairs_and_trims_all_streams_with_the_same_clock() {
    let mut seq = json!({"fps":30000, "fpsDen":1001, "tracks":[], "extra":17});
    let asset = json!({"id":"a", "kind":"video", "name":"剪辑", "duration":10.01, "audioStreams":2});
    let track = insert_asset(&mut seq, "", &asset, 20);
    assert_eq!(rows(&seq["tracks"]).len(), 3);
    assert_eq!(seq["tracks"][0]["id"], track);
    assert_eq!(seq["tracks"][0]["duration"], 300);
    let key = id(&seq["tracks"][0]["clips"][0]).to_owned();
    set_range(&mut seq, &track, Some(&key), 32, 280, Some(json!(12))).unwrap();
    for i in 1..=2 {
        let audio = &seq["tracks"][i];
        assert_eq!(kind(audio), "audio");
        let clip = &audio["clips"][0];
        assert_eq!(clip["link"], seq["tracks"][0]["clips"][0]["link"]);
        assert_eq!(clip["stream"], i - 1);
        assert_eq!((start(clip), duration(clip), frame(&clip["offset"])), (32, 280, 12));
    }
    assert_eq!(seq["extra"], 17);
    assert_eq!(snap_duration(&seq, 1802), 1798);
    seq["tracks"][2]["locked"] = json!(true);
    let error = set_range(&mut seq, &track, Some(&key), 33, 280, Some(json!(12))).unwrap_err();
    assert!(error.contains("原声 2"));
}

#[test]
fn fine_edits_share_a_signed_frame_delta_and_the_actual_selected_clip() {
    for op in ["clip.ripple", "clip.roll", "clip.slip", "clip.slide"] {
        for (input, delta) in [(" -3 ", -3), ("+5", 5), ("0", 0)] {
            assert_eq!(fine_command("sound", "stream-2", op, input).unwrap(),
                json!({"op":op,"args":{"trackId":"sound","clipId":"stream-2","delta":delta}}));
        }
    }
    for input in ["", "1.5"] { assert!(fine_command("v", "c", "clip.roll", input).is_err()); }
}

#[test]
fn ordinary_split_is_absolute_but_drop_and_cut_use_one_local_frame() {
    let mut track = json!({"id":"v","kind":"video","start":80,"duration":90,
        "clips":[{"id":"c","start":80,"duration":90,"link":"group"}]});
    assert_eq!(cut_edits(&track, 100, None, true).unwrap(),
        vec![json!({"op":"clip.split","args":{"trackId":"v","id":"c","at":100}})]);
    assert!(cut_edits(&track, 80, None, true).is_err());
    track["linkedTrackId"] = json!("ai");
    assert!(cut_edits(&track, 100, None, true).is_err());
    let mut ai = new_track("aiVideo", 80, 90);
    let image = json!({"op":"frame.set","args":{"trackId":id(&ai),"at":20,"assetId":"photo"}});
    assert_eq!(cut_edits(&ai, 100, Some("photo"), false).unwrap(), vec![image.clone()]);
    assert_eq!(cut_edits(&ai, 100, Some("photo"), true).unwrap(),
        vec![json!({"op":"shot.set","args":{"trackId":id(&ai),"start":20}}), image]);
    assert!(cut_edits(&ai, 170, Some("photo"), true).is_err());
    ai["locked"] = json!(true);
    assert!(cut_edits(&ai, 100, Some("photo"), true).is_err());
}
