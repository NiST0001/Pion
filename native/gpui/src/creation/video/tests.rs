use super::*;

#[cfg(target_os = "linux")]
#[test]
fn studio_wraps_without_squeezing_the_preview_and_mounts_one_tool_at_a_time() {
    use gpui::{AnyWindowHandle, Bounds, KeyDownEvent, Keystroke, MouseButton, MouseDownEvent, MouseUpEvent,
        Pixels, PlatformInput, ScrollDelta, ScrollEvent, WindowBounds, WindowOptions, bounds, point, size};
    #[derive(Default)]
    struct Plates(std::cell::RefCell<Vec<Bounds<Pixels>>>);
    impl gpui::Global for Plates {}
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        cx.set_global(Plates::default());
        cx.set_global(style::PanelGlass {
            regular: |radius, _| gpui::canvas(move |rect, _, cx| {
                if radius == 16. { cx.global::<Plates>().0.borrow_mut().push(rect); }
            }, |_, _, _, _| ()).absolute().inset_0().size_full().into_any_element(),
            selection: |_, _| div().absolute().into_any_element(),
            picker: |_, _, _| None, menu: |_, _, _| None,
            menu_item: |_, _| div().absolute().into_any_element(),
        });
        for (width, height) in [(1260., 1100.), (1260., 768.), (430., 1100.)] {
            let mut view = None;
            let win = cx.open_window(WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds(point(px(0.), px(0.)), size(px(width), px(height))))),
                ..Default::default()
            }, |window, cx| {
                let panel = cx.new(|_| {
                    let mut panel = CreationPanel::new(Default::default());
                    panel.wire.set_scope(BusinessScope { target: None, epoch: 1, selection: 1, active: true });
                    panel.enabled = true;
                    panel.settings = json!({"installed":true, "enabled":true});
                    panel.page = CreationPage::Images;
                    panel.data = json!({"project":{"id":"p","name":"雨停了","revision":1,
                        "assets":[{"kind":"image","name":"海","id":"image"}],
                        "sequences":[{"id":"s","name":"片段","fps":30,"fpsDen":1,"width":1920,"height":1080,"sampleRate":48000,"tracks":[]}]}});
                    panel
                });
                view = Some(panel.clone());
                cx.new(|cx| gpui_base::Root::new(panel, window, cx))
            }).unwrap();
            AnyWindowHandle::from(win).update(cx, |_, window, cx| {
                let panel = view.unwrap();
                let draw = |window: &mut Window, cx: &mut App| {
                    cx.global::<Plates>().0.borrow_mut().clear();
                    window.refresh();
                    window.draw(cx).clear(cx);
                    let plates = cx.global::<Plates>().0.take();
                    assert!(plates.iter().all(|r| r.right() <= px(width) && r.left() >= px(0.)), "{plates:?}");
                    plates
                };
                let plates = draw(window, cx);
                let [editor, stage, gallery] = plates[..] else { panic!("{plates:?}") };
                assert!(gallery.top() > stage.bottom() && gallery.left() == stage.left(), "{plates:?}");
                if width > 800. {
                    assert!(stage.left() > editor.right() && stage.size.width > editor.size.width, "{plates:?}");
                } else { assert!(stage.top() > editor.bottom(), "{plates:?}"); }
                let prompt = panel.read(cx).bodies["image.prompt"].clone();
                panel.update(cx, |p, _| p.show_jobs(true));
                draw(window, cx);
                panel.update(cx, |p, _| p.show_jobs(false));
                draw(window, cx);
                assert_eq!(panel.read(cx).bodies["image.prompt"], prompt);

                panel.update(cx, |p, _| { p.clear_form(); p.page = CreationPage::Video; });
                draw(window, cx);
                let plates = draw(window, cx);
                let [a, b, c, d] = plates[..] else { panic!("{plates:?}") };
                if width > 800. {
                    assert!(b.left() > a.right() && c.left() > b.right() && d.top() > b.bottom(), "{plates:?}");
                    assert!(d.bottom() > px(height - 30.) && d.bottom() <= px(height), "{plates:?}");
                } else { assert!(b.top() > a.bottom() && c.top() > b.bottom() && d.top() > c.bottom(), "{plates:?}"); }
                assert!(!panel.read(cx).fields.keys().any(|k| k.starts_with("export:")));
                panel.update(cx, |p, _| p.video.desk.tool = layout::Tool::Export);
                let tools = draw(window, cx);
                assert_eq!(tools.len(), 3, "{tools:?}");
                if width > 800. {
                    assert!(tools[1].left() > tools[0].right() && tools[2] == d, "{tools:?} {plates:?}");
                } else { assert_eq!(tools[0], a); }
                assert!(panel.read(cx).fields.keys().any(|k| k.starts_with("export:")));
                panel.update(cx, |p, _| p.video.desk.tool = layout::Tool::Captions);
                assert_eq!(draw(window, cx).len(), 3);
                assert!(panel.read(cx).fields.keys().any(|k| k.starts_with("caption:")));

                panel.update(cx, |p, _| {
                    p.video.desk.tool = layout::Tool::Edit;
                    let source = json!({"id":"shot","name":"雨夜","kind":"video","duration":10.,"audioStreams":1});
                    list(&mut p.data["project"], "assets").push(source.clone());
                    let seq = &mut p.data["project"]["sequences"][0];
                    seq["tracks"] = Value::Array((0..15)
                        .map(|i| new_track(if i % 2 == 0 { "video" } else { "audio" }, 0, 2401)).collect());
                    let target = id(&seq["tracks"][2]).to_owned();
                    insert_asset(seq, &target, &source, 120);
                });
                draw(window, cx);
                let (_, rail) = panel.read(cx).video.program_rail.as_ref().unwrap();
                let bar = rail.state.read(cx).bounds();
                assert!(bar.size.width > px(64.), "{bar:?}");
                let click = |position, window: &mut Window, cx: &mut App| {
                    window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent {
                        button: MouseButton::Left, position, click_count: 1, ..Default::default()
                    }), cx);
                    window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent {
                        button: MouseButton::Left, position, click_count: 1, ..Default::default()
                    }), cx);
                };
                click(point(bar.center().x, bar.bottom() + px(20.)), window, cx);
                assert!(panel.read(cx).video.playback.playing(), "{bar:?}");
                draw(window, cx);
                // A down and an up can land before repaint. Marks follow the same cursor.
                window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent {
                    button: MouseButton::Left, position: bar.center(), click_count: 1, ..Default::default()
                }), cx);
                assert_eq!(panel.read(cx).video.cursor, 1200);
                window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent {
                    button: MouseButton::Left, position: point(bar.right() + px(8.), bar.center().y),
                    click_count: 1, ..Default::default()
                }), cx);
                assert!(panel.read(cx).video.scrub.is_none());
                assert_eq!(panel.read(cx).video.cursor, 2400);
                assert!(panel.read(cx).video.timeline.offset().x < px(0.));
                for key in ["o", "home", "i", "space"] {
                    window.dispatch_event(PlatformInput::KeyDown(KeyDownEvent {
                        keystroke: Keystroke::parse(key).unwrap(), is_held: false, prefer_character_input: false,
                    }), cx);
                }
                assert_eq!(panel.read(cx).monitor_marks(), &json!({"in":0,"out":2400}));
                assert_eq!(panel.read(cx).video.cursor, 0);
                // Pause before the headless window's next inactive frame stops the visit.
                panel.update(cx, |p, cx| {
                    assert!(p.video.playback.playing());
                    p.toggle_program(cx);
                    assert!(!p.video.playback.playing());
                });
                let stationary = draw(window, cx);
                let tracks = panel.read(cx).video.desk.tracks.clone();
                let lanes = panel.read(cx).video.timeline.clone();
                let aperture = tracks.bounds();
                let x = lanes.bounds().left() + px(96.);
                let wheel = |dx, dy, shift, window: &mut Window, cx: &mut App| {
                    window.dispatch_event(PlatformInput::Scroll(ScrollEvent {
                        position: point(x, aperture.center().y),
                        delta: ScrollDelta::Pixels(point(px(dx), px(dy))),
                        modifiers: gpui::Modifiers { shift, ..Default::default() }, ..Default::default()
                    }), cx);
                    assert_eq!(draw(window, cx), stationary);
                };
                assert!(tracks.max_offset().y > px(128.), "{aperture:?} {:?}", lanes.bounds());
                wheel(0., -128., false, window, cx);
                assert_eq!(tracks.offset().y, px(-128.));
                assert_eq!(lanes.offset().x, px(0.));
                wheel(0., -144., true, window, cx);
                assert_eq!(lanes.offset().x, px(-144.));
                assert_eq!(tracks.offset().y, px(-128.));
                assert_eq!(panel.read(cx).scroll.offset().y, px(0.));

                // 96 px in view + 144 px pan is 5 seconds at 48 px/s.
                click(point(x, aperture.top() - px(12.)), window, cx);
                assert_eq!(panel.read(cx).video.cursor, 150);
                click(point(x, aperture.top() + px(24.)), window, cx);
                assert_eq!(panel.read(cx).video.cursor, 150);
                assert_eq!(panel.read(cx).video.track, panel.read(cx).sequence().unwrap()["tracks"][2]["id"]);
                assert_eq!(panel.read(cx).form["videoClips"]["ids"][0],
                    panel.read(cx).sequence().unwrap()["tracks"][2]["clips"][0]["id"]);
                let selected = draw(window, cx);
                assert_eq!(selected[0], stationary[0]);
                assert_eq!(tracks.bounds().top(), aperture.top());
                panel.update(cx, |p, _| {
                    p.video.track = id(&p.sequence().unwrap()["tracks"][15]).into();
                    p.video.cursor = 2100;
                    p.video.reveal_cursor(30.);
                });
                draw(window, cx);
                draw(window, cx);
                assert_eq!(tracks.offset().y, -tracks.max_offset().y);
                let needle = lanes.offset().x + px(2100. * 48. / 30.);
                assert!(needle >= px(0.) && needle < lanes.bounds().size.width);
                for tool in [monitor::Controls::Range, monitor::Controls::Preview] {
                    panel.update(cx, |p, _| p.video.desk.monitor = Some(tool));
                    assert_eq!(draw(window, cx), selected);
                }
            }).unwrap();
        }
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}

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
