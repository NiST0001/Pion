use super::*;

#[cfg(target_os = "linux")]
#[derive(Default)]
struct MenuFace(Cell<Option<gpui::Bounds<gpui::Pixels>>>);
#[cfg(target_os = "linux")]
impl gpui::Global for MenuFace {}

#[cfg(target_os = "linux")]
#[derive(Default)]
struct ReviewButtons(std::cell::RefCell<Vec<gpui::Bounds<gpui::Pixels>>>,
    std::cell::RefCell<Vec<gpui::Bounds<gpui::Pixels>>>);
#[cfg(target_os = "linux")]
impl gpui::Global for ReviewButtons {}

#[cfg(target_os = "linux")]
#[test]
fn studio_wraps_without_squeezing_the_preview_and_mounts_one_tool_at_a_time() {
    use gpui::{AnyWindowHandle, Bounds, KeyDownEvent, Keystroke, MouseButton, MouseDownEvent, MouseUpEvent,
        Pixels, PlatformInput, ScrollDelta, ScrollEvent, WindowBounds, WindowOptions, bounds, point, size};
    #[derive(Default)]
    struct Plates {
        full: std::cell::RefCell<Vec<Bounds<Pixels>>>,
        visible: std::cell::RefCell<Vec<Bounds<Pixels>>>,
        generate: Cell<Option<Bounds<Pixels>>>,
        history: Cell<Option<Bounds<Pixels>>>,
        section: Cell<Option<Bounds<Pixels>>>,
    }
    impl gpui::Global for Plates {}
    #[derive(Default)]
    struct Cards(std::cell::RefCell<Vec<Bounds<Pixels>>>);
    impl gpui::Global for Cards {}
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        cx.set_global(Plates::default());
        cx.set_global(Cards::default());
        cx.set_global(MenuFace::default());
        cx.set_global(ReviewButtons::default());
        cx.set_global(style::PanelGlass {
            selection: |radius, _| gpui::canvas(move |rect, _, cx| {
                if radius == 20. && rect.size.width > px(800.) && rect.size.height == px(34.) {
                    cx.global::<Plates>().section.set(Some(rect));
                }
                if radius == 15. && rect.size.width >= px(200.) && rect.size.width == rect.size.height {
                    cx.global::<Plates>().history.set(Some(rect));
                }
                if radius == 20. && rect.size.height == px(40.) && rect.size.width == px(96.) {
                    cx.global::<Plates>().generate.set(Some(rect));
                }
            }, |_, _, _, _| ()).absolute().inset_0().size_full().into_any_element(),
            regular: |radius, _| gpui::canvas(move |rect, window, cx| {
                if radius == 16. {
                    let plates = cx.global::<Plates>();
                    plates.full.borrow_mut().push(rect);
                    plates.visible.borrow_mut().push(rect.intersect(&window.content_mask().bounds));
                }
            }, |_, _, _, _| ()).absolute().inset_0().size_full().into_any_element(),
            picker: |_, _, _| Some(style::PickerGlass {
                plate: div().absolute().into_any_element(),
                option: Rc::new(|radius, _| gpui::canvas(move |rect, _, cx| {
                    if radius == 15. { cx.global::<Cards>().0.borrow_mut().push(rect); }
                    if radius == 19. { cx.global::<ReviewButtons>().0.borrow_mut().push(rect); }
                    if radius == 20. && rect.size.height == px(34.) { cx.global::<ReviewButtons>().1.borrow_mut().push(rect); }
                }, |_, _, _, _| ()).absolute().inset_0().size_full().into_any_element()),
            }),
            menu: |_, _, _| Some(gpui::canvas(|rect, _, cx| cx.global::<MenuFace>().0.set(Some(rect)),
                |_, _, _, _| ()).absolute().inset_0().size_full().into_any_element()),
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
                        "assets":[],
                        "sequences":[{"id":"s","name":"片段","fps":30,"fpsDen":1,"width":1920,"height":1080,"sampleRate":48000,"tracks":[]}]}});
                    panel
                });
                view = Some(panel.clone());
                cx.new(|cx| gpui_base::Root::new(panel, window, cx))
            }).unwrap();
            let win = AnyWindowHandle::from(win);
            let panel = view.unwrap();
            if width == 1260. && height == 1100. {
                let requests = Rc::new(std::cell::RefCell::new(Vec::new()));
                let sink = requests.clone();
                let _sub = cx.subscribe(&panel, move |_, r: &BusinessRequest, _| sink.borrow_mut().push(r.clone()));
                win.update(cx, |_, window, cx| {
                    use gpui::Focusable;
                    panel.update(cx, |p, _| p.data["project"]["assets"] = json!([
                        {"id":"one","kind":"image","name":"海","folder":"别处","links":["image"]},
                        {"id":"two","kind":"image","name":"山","folder":"视频/测试","links":["image"]}
                    ]));
                    window.refresh(); window.draw(cx).clear(cx);
                    let prompt = panel.read(cx).bodies["image.prompt"].clone();
                    window.focus(&prompt.focus_handle(cx), cx);
                    prompt.update(cx, |s, cx| s.replace_text_in_range(None, "🌊看@", window, cx));
                }).unwrap();
                for key in ["right", "enter"] {
                    win.update(cx, |_, window, cx| {
                        window.refresh(); window.draw(cx).clear(cx);
                        assert!(panel.read(cx).mention.is_some());
                        window.dispatch_event(PlatformInput::KeyDown(KeyDownEvent {
                            keystroke: Keystroke::parse(key).unwrap(), is_held: false, prefer_character_input: false,
                        }), cx);
                    }).unwrap();
                }
                assert_eq!(panel.read(cx).value("image.prompt", cx), "🌊看@【山#two】 ");
                assert!(requests.borrow().is_empty());
                panel.update(cx, |p, _| p.data["project"]["assets"] = json!([]));
                panel.update(cx, |p, cx| p.sync_jobs(&p.data["project"], cx));
                let prompt = win.update(cx, |_, window, cx| {
                    window.refresh();
                    window.draw(cx).clear(cx);
                    let prompt = panel.read(cx).bodies["image.prompt"].clone();
                    prompt.update(cx, |s, cx| s.set_value("落日", window, cx));
                    panel.update(cx, |p, _| p.form["image"]["assetIds"] = json!(["image"]));
                    window.refresh();
                    window.draw(cx).clear(cx);
                    let position = cx.global::<Plates>().generate.get().unwrap().center();
                    window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent {
                        position, button: MouseButton::Left, click_count: 1, ..Default::default()
                    }), cx);
                    window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent {
                        position, button: MouseButton::Left, click_count: 1, ..Default::default()
                    }), cx);
                    prompt
                }).unwrap();
                let req = requests.borrow_mut().pop().unwrap();
                assert!(requests.borrow().is_empty());
                assert_eq!(req.params["operation"], "generate.confirm");
                assert_eq!(req.params["args"], json!({"projectId":"p", "revision":1, "image":{
                    "kind":"image","provider":"codex","prompt":"落日","assetIds":["image"],"entities":[],
                    "size":"auto","quality":"auto","model":"gpt-image-2"}}));
                assert!(!panel.read(cx).ready() && !panel.read(cx).jobs_visible());
                win.update(cx, |_, window, cx| {
                    window.refresh();
                    window.draw(cx).clear(cx);
                    panel.update(cx, |p, cx| {
                        assert!(p.image_generation(cx).is_some());
                        assert!(p.node_generation("unrelated", cx).is_none());
                    });
                }).unwrap();
                panel.update(cx, |p, cx| p.receive(&Response { connection_epoch:1, ticket:req.ticket,
                    id:req.ticket, method:req.method, result:Ok(json!({"payload":{"imageOutputId":"new"}})) }, cx));
                assert!(panel.read(cx).ready() && !panel.read(cx).jobs_visible());
                assert_eq!(panel.read(cx).selected, "new");
                assert_eq!(panel.read(cx).bodies["image.prompt"], prompt);
                panel.update(cx, |p, _| p.select(""));
            }
            win.update(cx, |_, window, cx| {
                let measure = |window: &mut Window, cx: &mut App| {
                    cx.global::<Plates>().full.borrow_mut().clear();
                    cx.global::<Plates>().visible.borrow_mut().clear();
                    window.refresh();
                    window.draw(cx).clear(cx);
                    cx.global::<Plates>().full.take()
                };
                let draw = |window: &mut Window, cx: &mut App| {
                    let plates = measure(window, cx);
                    assert!(plates.iter().all(|r| r.right() <= px(width) && r.left() >= px(0.)), "{plates:?}");
                    plates
                };
                let press = |key, window: &mut Window, cx: &mut App| {
                    window.dispatch_event(PlatformInput::KeyDown(KeyDownEvent {
                        keystroke: Keystroke::parse(key).unwrap(), is_held: false, prefer_character_input: false,
                    }), cx);
                };
                let down = |position, count, window: &mut Window, cx: &mut App| {
                    window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent {
                        button: MouseButton::Left, position, click_count: count, ..Default::default()
                    }), cx);
                };
                let up = |position, window: &mut Window, cx: &mut App| {
                    window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent {
                        button: MouseButton::Left, position, click_count: 1, ..Default::default()
                    }), cx);
                };
                let drag = |position, window: &mut Window, cx: &mut App| {
                    window.dispatch_event(PlatformInput::MouseMove(gpui::MouseMoveEvent {
                        position, pressed_button: Some(MouseButton::Left), ..Default::default()
                    }), cx);
                };
                let empty = draw(window, cx);
                let [editor, canvas, empty_gallery] = empty[..] else { panic!("{empty:?}") };
                let prompt = panel.read(cx).bodies["image.prompt"].clone();
                if width > 800. {
                    assert!(canvas.left() > editor.right() && empty_gallery.bottom() == editor.bottom(), "{empty:?}");
                    let position = canvas.center();
                    let paths = gpui::ExternalPaths(["/山.png", "/海.jpg"].into_iter().map(std::path::PathBuf::from).collect());
                    window.dispatch_event(PlatformInput::FileDrop(gpui::FileDropEvent::Entered { position, paths: paths.clone() }), cx);
                    window.dispatch_event(PlatformInput::FileDrop(gpui::FileDropEvent::Submit { position }), cx);
                    let dropped = panel.update(cx, |p, _| p.import.take());
                    assert!(matches!(dropped, Some(AssetImport::Selected(files, Some(folder))) if files == paths.paths() && folder == "image"));
                } else { assert!(canvas.top() > editor.bottom() && canvas.size.width == editor.size.width, "{empty:?}"); }
                panel.update(cx, |p, _| p.data["project"]["assets"] = json!([{"kind":"image","name":"海","id":"image","folderId":"image","links":["video:s"]}]));
                let plates = draw(window, cx);
                assert_eq!(plates, empty, "首张图入库时保持画廊和预览尺寸");
                let [editor, stage, gallery] = plates[..] else { panic!("{plates:?}") };
                assert!(gallery.top() > stage.bottom() && gallery.left() == stage.left(), "{plates:?}");
                if width > 800. {
                    assert!(stage.left() > editor.right() && stage.size.width > editor.size.width, "{plates:?}");
                } else { assert!(stage.top() > editor.bottom(), "{plates:?}"); }

                let across = point(stage.center().x, (stage.bottom() + gallery.top()) * 0.5);
                let taller_gallery = across - point(px(0.), px(24.));
                down(across, 1, window, cx);
                drag(taller_gallery, window, cx);
                let resized = draw(window, cx);
                assert_eq!(resized[1].bottom(), stage.bottom() - px(24.), "{resized:?}");
                assert_eq!(resized[2].bottom(), gallery.bottom());
                up(taller_gallery, window, cx);
                assert_eq!(draw(window, cx), resized);
                down(taller_gallery, 2, window, cx);
                up(taller_gallery, window, cx);
                assert_eq!(draw(window, cx), plates);

                let title = |r: Bounds<Pixels>| r.origin + point(px(52.), px(30.));
                if width > 800. {
                    let seam = point((editor.right() + stage.left()) * 0.5, editor.center().y);
                    down(seam, 1, window, cx);
                    let wider = seam + point(px(48.), px(0.));
                    up(wider, window, cx);
                    let wider_plates = draw(window, cx);
                    assert_eq!(wider_plates[0].right(), editor.right() + px(48.));
                    assert_eq!(wider_plates[2].left(), stage.left() + px(48.));
                    down(wider, 2, window, cx);
                    up(wider, window, cx);
                    assert_eq!(draw(window, cx), plates);

                    // A cross-panel release re-splits the destination even without an intermediate move.
                    down(title(gallery), 1, window, cx);
                    up(point(stage.right() - px(10.), stage.center().y), window, cx);
                    let columns = draw(window, cx);
                    assert!(columns[0].right() < columns[1].left() && columns[1].right() < columns[2].left(), "{columns:?}");
                    assert_eq!(columns[2].top(), columns[0].top());
                    panel.update(cx, |p, _| p.image_desk.reset());
                    assert_eq!(draw(window, cx), plates);
                }
                for cancel in [true, false] {
                    down(title(editor), 1, window, cx);
                    drag(stage.center(), window, cx);
                    assert_eq!(draw(window, cx), plates);
                    if cancel { press("escape", window, cx); }
                    up(stage.center(), window, cx);
                    assert_eq!(draw(window, cx), if cancel { [editor, stage, gallery] } else { [stage, editor, gallery] });
                }
                panel.update(cx, |p, _| p.show_jobs(true));
                draw(window, cx);
                if width == 1260. && height == 1100. {
                    panel.update(cx, |p, _| {
                        p.data["project"]["jobs"] = json!([{"id":"record","status":"done",
                            "input":{"kind":"image","prompt":"落日","provider":"codex"}}]);
                    });
                    cx.global::<Plates>().section.set(None);
                    draw(window, cx);
                    let toggle = cx.global::<Plates>().section.get().unwrap().center();
                    down(toggle, 1, window, cx);
                    up(toggle, window, cx);
                    cx.global::<Plates>().history.set(None);
                    draw(window, cx);
                    let pos = cx.global::<Plates>().history.get().unwrap().center();
                    down(pos, 1, window, cx);
                    up(pos, window, cx);
                    assert_eq!(panel.read(cx).form["nodeJob"], "record");
                    draw(window, cx);
                    panel.update(cx, |p, _| {
                        p.show_jobs(true);
                        p.form["historyList"] = json!(true);
                    });
                    cx.global::<Plates>().history.set(None);
                    draw(window, cx);
                    assert!(cx.global::<Plates>().history.get().is_none());
                    panel.update(cx, |p, _| p.data["project"]["jobs"] = Value::Null);
                }
                panel.update(cx, |p, _| p.show_jobs(false));
                assert_eq!(draw(window, cx), [stage, editor, gallery]);
                assert_eq!(panel.read(cx).bodies["image.prompt"], prompt);

                panel.update(cx, |p, _| { p.clear_form(); p.page = CreationPage::Video; });
                draw(window, cx);
                let plates = draw(window, cx);
                let [a, b, c, d] = plates[..] else { panic!("{plates:?}") };
                if width > 800. {
                    assert!(b.left() > a.right() && c.left() > b.right() && d.top() > b.bottom(), "{plates:?}");
                    assert!(d.bottom() > px(height - 30.) && d.bottom() <= px(height), "{plates:?}");
                } else { assert!(b.top() > a.bottom() && c.top() > b.bottom() && d.top() > c.bottom(), "{plates:?}"); }
                if width == 1260. && height == 1100. {
                    cx.set_global(motion::TestForeground);
                    // The first frame retains the monitor, mounts only the new tool
                    // and clips its full-width content through the opening shelf.
                    panel.update(cx, |p, _| p.video.desk.tool = layout::Tool::Captions);
                    let first = measure(window, cx);
                    let [monitor, incoming, timeline] = first[..] else { panic!("{first:?}") };
                    assert_eq!((monitor, timeline), (b, d));
                    let visible = cx.global::<Plates>().visible.borrow()[1];
                    assert!(visible.left() > monitor.right() && visible.size.width < incoming.size.width);
                    assert_eq!(visible.right(), c.right());
                    panel.update(cx, |p, _| p.video.desk.tool = layout::Tool::Mix);
                    assert_eq!(measure(window, cx).len(), 3);
                    cx.set_reduce_motion(true);
                    let done = draw(window, cx);
                    assert_eq!(done[0].left(), a.left());
                    assert_eq!(done[2], d);
                    panel.update(cx, |p, _| p.video.desk.tool = layout::Tool::Edit);
                    assert_eq!(draw(window, cx), plates);
                    cx.set_reduce_motion(false);
                    let rail = panel.read(cx).video.program_rail.as_ref().unwrap().1.state.clone();
                    let normal = rail.read(cx).bounds().size.width;
                    panel.update(cx, |p, cx| {
                        p.set_palette(NativePalette::Contrast, cx);
                        p.video.desk.tool = layout::Tool::Captions;
                    });
                    measure(window, cx);
                    assert!(rail.read(cx).bounds().size.width > normal);
                    cx.remove_global::<motion::TestForeground>();
                    panel.update(cx, |p, cx| p.set_palette(Default::default(), cx));
                }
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
                    let source = json!({"id":"shot","name":"雨夜","kind":"video","folderId":"video:s","duration":10.,"audioStreams":1});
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
                let play = point(bar.center().x, bar.bottom() + px(20.));
                click(play, window, cx);
                assert!(panel.read(cx).video.playback.playing(), "{bar:?}");
                draw(window, cx);
                assert!(panel.read(cx).video.playback.playing());
                click(play, window, cx);
                assert!(!panel.read(cx).video.playback.playing());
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
                for key in ["o", "home", "i", "space"] { press(key, window, cx); }
                assert_eq!(panel.read(cx).monitor_marks(), &json!({"in":0,"out":2400}));
                assert_eq!(panel.read(cx).video.cursor, 0);
                // Mouse and space share the same program transport.
                panel.update(cx, |p, cx| {
                    assert!(p.video.playback.playing());
                    p.toggle_program(cx);
                    assert!(!p.video.playback.playing());
                });
                let stationary = draw(window, cx);
                let tracks = panel.read(cx).video.desk.tracks.clone();
                let lanes = panel.read(cx).video.timeline.clone();
                let aperture = tracks.bounds();
                // The horizontal divider reallocates real track space, not the track scale.
                let (monitor, timeline) = if width > 800. { (1, 3) } else { (0, 1) };
                let grip = point(stationary[timeline].center().x,
                    (stationary[monitor].bottom() + stationary[timeline].top()) * 0.5);
                cx.set_global(motion::TestForeground);
                if width == 1260. && height == 1100. {
                    panel.update(cx, |p, _| p.video.desk.timeline = Some(timeline::Controls::Generate));
                    draw(window, cx);
                    let entering = tracks.bounds().size.height;
                    cx.set_reduce_motion(true);
                    draw(window, cx);
                    assert!(tracks.bounds().size.height < entering);
                    panel.update(cx, |p, _| p.video.desk.timeline = None);
                    assert_eq!(draw(window, cx), stationary);
                    cx.set_reduce_motion(false);
                }
                // Both transparent side gaps still capture a release outside the gap.
                if width > 800. {
                    for i in [0, 1] {
                        let start = point((stationary[i].right() + stationary[i + 1].left()) * 0.5, stationary[i].center().y);
                        let end = start + point(px(24.), px(0.));
                        down(start, 1, window, cx);
                        up(end, window, cx);
                        assert_eq!(draw(window, cx)[i].right(), stationary[i].right() + px(24.));
                        down(end, 1, window, cx);
                        up(start, window, cx);
                        assert_eq!(draw(window, cx), stationary);
                    }
                }
                for cancel in [true, false] {
                    down(grip, 1, window, cx);
                    let position = grip - point(px(70.), px(48.));
                    drag(position, window, cx);
                    let resized = draw(window, cx);
                    let delta = tracks.bounds().size.height - aperture.size.height;
                    assert!((delta - px(48.)).abs() <= px(1.), "{stationary:?} -> {resized:?}");
                    assert_eq!(resized[monitor].bottom(), stationary[monitor].bottom() - delta);
                    assert_eq!(resized[timeline].bottom(), stationary[timeline].bottom());
                    assert_eq!(panel.read(cx).video.desk.lane_zoom, 0);
                    if cancel { press("escape", window, cx); }
                    up(position, window, cx);
                    if !cancel {
                        assert_eq!(draw(window, cx), resized);
                        let reset = grip - point(px(0.), delta);
                        down(reset, 2, window, cx);
                        up(reset, window, cx);
                    }
                    assert_eq!(draw(window, cx), stationary);
                }
                cx.remove_global::<motion::TestForeground>();
                let x = lanes.bounds().left() + px(96.);
                let wheel = |dx, dy, modifiers, window: &mut Window, cx: &mut App| {
                    window.dispatch_event(PlatformInput::Scroll(ScrollEvent {
                        position: point(x, aperture.center().y),
                        delta: ScrollDelta::Pixels(point(px(dx), px(dy))),
                        modifiers, ..Default::default()
                    }), cx);
                    assert_eq!(draw(window, cx), stationary);
                };
                assert!(tracks.max_offset().y > px(128.), "{aperture:?} {:?}", lanes.bounds());
                let shift = gpui::Modifiers { shift: true, ..Default::default() };
                let ctrl = gpui::Modifiers { control: true, ..Default::default() };
                let alt = gpui::Modifiers { alt: true, ..Default::default() };
                wheel(0., -128., gpui::Modifiers { shift: true, ..ctrl }, window, cx);
                assert_eq!(tracks.offset().y, px(-128.));
                assert_eq!(lanes.offset().x, px(0.));
                wheel(0., -80., Default::default(), window, cx);
                assert_eq!(lanes.offset().x, px(-80.));
                wheel(0., -48., shift, window, cx);
                wheel(-16., 0., shift, window, cx);
                assert_eq!(lanes.offset().x, px(-144.));
                wheel(0., 32., alt, window, cx);
                assert_eq!(panel.read(cx).video.zoom, 1);
                assert_eq!(lanes.offset().x, px(-384.));
                wheel(0., -32., alt, window, cx);
                let row = |h: f32| (aperture.size.height * 0.5 - tracks.offset().y).as_f32() / h;
                let before = row(64.);
                wheel(0., 32., ctrl, window, cx);
                assert_eq!(panel.read(cx).video.desk.lane_zoom, 1);
                assert!((before - row(72.)).abs() < 0.02);
                wheel(0., -32., ctrl, window, cx);
                assert_eq!(panel.read(cx).video.desk.lane_zoom, 0);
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
                // Keyboard focus must not inset the track viewport.
                let viewport = tracks.bounds();
                press("space", window, cx);
                assert!(panel.read(cx).video.playback.playing());
                assert_eq!(panel.read(cx).video.playback.requested_start(), Some(150));
                draw(window, cx);
                assert!(panel.read(cx).video.playback.playing());
                click(play, window, cx);
                assert!(!panel.read(cx).video.playback.playing());
                click(play, window, cx);
                assert_eq!(panel.read(cx).video.playback.requested_start(), Some(150));
                press("space", window, cx);
                assert!(!panel.read(cx).video.playback.playing());
                assert_eq!(tracks.bounds(), viewport);
                press("tab", window, cx);
                draw(window, cx);
                assert_eq!(tracks.bounds(), viewport);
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
                let open = |window: &mut Window, cx: &mut App| {
                    panel.update(cx, |p, cx| p.open_catalog(cx.focus_handle(), window, cx));
                    cx.global::<Cards>().0.borrow_mut().clear();
                    draw(window, cx);
                    cx.global::<Cards>().0.take()
                };
                let filter = |query: &str, window: &mut Window, cx: &mut App| {
                    let search = panel.read(cx).fields["video-catalog-search"].clone();
                    search.update(cx, |s, cx| s.set_value(query.to_owned(), window, cx));
                    cx.global::<Cards>().0.borrow_mut().clear();
                    draw(window, cx);
                    cx.global::<Cards>().0.take()
                };
                // The two-video popup grows from 500 × 316 to 1000 × 632, including its header.
                let entry = |i| json!({"id":format!("id-{i}"), "name":format!("Vid {i}"),
                    "fps":24, "fpsDen":1, "width":640, "height":360, "tracks":[]});
                panel.update(cx, |p, _| list(&mut p.data["project"], "sequences").insert(0, entry(0)));
                let pair = open(window, cx);
                assert_eq!(pair.len(), 2);
                if width > 1000. {
                    assert_eq!(pair[1].right() - pair[0].left(), px(1000. - 32.));
                    assert_eq!(pair[0].size.height, px(500.));
                    assert_eq!(pair[0].top(), pair[1].top());
                } else {
                    assert!(pair[0].bottom() < pair[1].top());
                }
                assert!(pair.iter().all(|r| r.top() >= px(0.) && r.bottom() <= px(height)), "{pair:?}");
                click(gpui::point(pair[0].right() - px(35.), pair[0].bottom() - px(44.)), window, cx);
                draw(window, cx);
                assert!(!gpui::Focusable::focus_handle(&panel.read(cx).fields["video-catalog-search"], cx).is_focused(window));
                press("escape", window, cx);
                draw(window, cx);
                assert!(panel.read(cx).video.catalog.is_some());
                press("escape", window, cx);

                // Opening at the end of a long catalog mounts the last rows, never all the cards.
                panel.update(cx, |p, _| {
                    let list = list(&mut p.data["project"], "sequences");
                    let current = list.pop().unwrap();
                    list.extend((1..2000).map(entry));
                    list.push(current);
                });
                let cards = open(window, cx);
                assert!(!cards.is_empty() && cards.len() <= 16, "{cards:?}");
                assert!(cards.iter().all(|b| b.left() >= px(0.) && b.right() <= px(width)), "{cards:?}");
                press("enter", window, cx);
                assert!(panel.read(cx).video.catalog.is_none());
                assert_eq!(panel.read(cx).video.sequence, "s");
                open(window, cx);
                assert!(filter("不存在", window, cx).is_empty());
                let cards = filter("  vID 1987  ", window, cx);
                assert_eq!(cards.len(), 1);
                click(cards[0].center(), window, cx);
                assert_eq!(panel.read(cx).video.sequence, "id-1987");
                assert_eq!(panel.read(cx).video.cursor, 0);
                open(window, cx);
                press("escape", window, cx);
                assert!(panel.read(cx).video.catalog.is_none());
                assert_eq!(panel.read(cx).video.sequence, "id-1987");
                open(window, cx);
                filter("片段", window, cx);
                press("enter", window, cx);
                assert_eq!(panel.read(cx).video.sequence, "s");
                assert_eq!(panel.read(cx).video.cursor, 2100);
                assert_eq!(panel.read(cx).video.desk.tracks.offset().y, tracks.offset().y);
                panel.update(cx, |p, _| { list(&mut p.data["project"], "sequences").drain(..2000); });

                for tool in [monitor::Controls::Range, monitor::Controls::Preview] {
                    panel.update(cx, |p, _| p.video.desk.monitor = Some(tool));
                    assert_eq!(draw(window, cx), selected);
                }
            }).unwrap();
            if width == 430. { catalog::check_poster_visits(&panel, win, cx); }
            if height == 768. {
                editing_keys(&panel, win, cx);
                property_inputs(&panel, win, cx);
            }
            if width == 1260. && height == 1100. { timeline_menus(&panel, win, cx); }
        }
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}

#[cfg(target_os = "linux")]
fn property_inputs(panel: &Entity<CreationPanel>, win: gpui::AnyWindowHandle, cx: &mut App) {
    let requests = Rc::new(std::cell::RefCell::new(Vec::new()));
    let sink = requests.clone();
    let _subscription = cx.subscribe(panel, move |_, req: &BusinessRequest, _| sink.borrow_mut().push(req.clone()));
    let (first, other) = panel.update(cx, |p, _| {
        p.video.desk = Default::default();
        p.video.stop();
        p.video.cursor = 0;
        p.clear_clip_selection();
        p.hover.set_scope(p.wire.scope().clone());
        let seq = &mut p.data["project"]["sequences"][0];
        seq["tracks"] = json!([]);
        p.video.track = insert_generation(seq, "", new_track("aiVideo", 0, 120));
        (p.video.track.clone(), insert_generation(seq, "", new_track("aiVideo", 120, 120)))
    });
    let draw = |cx: &mut App| win.update(cx, |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    }).unwrap();
    let take = |op: &str| {
        let req = requests.borrow_mut().pop().unwrap();
        assert!(requests.borrow().is_empty());
        assert_eq!(req.params["operation"], op);
        req
    };
    let finish = |req: BusinessRequest, payload, cx: &mut App| panel.update(cx, |p, cx| p.receive(&Response {
        connection_epoch: 1, ticket: req.ticket, id: req.ticket, method: req.method, result: Ok(json!({"payload":payload}))
    }, cx));
    draw(cx);
    let catalog = take("providers.models");
    assert_eq!(catalog.params["args"]["provider"], "jimeng-novel");
    assert!(panel.read(cx).ready());
    finish(catalog, json!({"modelCatalog":{"kind":"video","provider":"jimeng-novel","models":[]}}), cx);
    draw(cx);
    let p = panel.read(cx);
    let key = format!("{}director/prompt", p.prop_prefix(subject(p.sequence().unwrap(), &first).unwrap()));
    let editor = p.bodies[&key].clone();
    let name = p.fields[&format!("{}name", p.prop_prefix(subject(p.sequence().unwrap(), &first).unwrap()))].clone();
    win.update(cx, |_, window, cx| name.update(cx, |s, cx| s.set_value("雨夜", window, cx))).unwrap();
    let type_text = |text, cx: &mut App| win.update(cx, |_, window, cx| {
        editor.update(cx, |state, cx| state.replace_text_in_range(None, text, window, cx));
    }).unwrap();
    type_text("夕", cx);
    win.update(cx, |_, window, cx| {
        editor.update(cx, |state, cx| state.replace_and_mark_text_in_range(None, "yang", None, window, cx));
    }).unwrap();
    panel.update(cx, |p, cx| p.flush_properties(cx));
    assert!(requests.borrow().is_empty());
    type_text("阳", cx);
    assert!(requests.borrow().is_empty());
    panel.update(cx, |p, cx| p.flush_properties(cx));
    let save = take("sequences.save");
    let mut project = panel.read(cx).data["project"].clone();
    project["sequences"][0] = save.params["args"]["sequence"].clone();
    project["revision"] = json!(2);
    assert_eq!(subject(&project["sequences"][0], &first).unwrap()["director"]["prompt"], "夕阳");
    type_text("入海", cx);
    panel.update(cx, |p, cx| {
        p.flush_properties(cx);
        p.video.track = other.clone();
        p.video.cursor = 120;
    });
    assert!(requests.borrow().is_empty());
    finish(save, json!({"project":project}), cx);
    let next = take("sequences.save");
    assert_eq!(next.params["args"]["revision"], 2);
    let seq = &next.params["args"]["sequence"];
    assert_eq!(subject(seq, &first).unwrap()["name"], "雨夜");
    assert_eq!(subject(seq, &first).unwrap()["director"]["prompt"], "夕阳入海");
    assert_eq!(subject(seq, &other).unwrap()["director"]["prompt"], "");
    project["sequences"][0] = seq.clone();
    project["revision"] = json!(3);
    finish(next, json!({"project":project}), cx);
    assert_eq!(panel.read(cx).video.track, other);
    panel.update(cx, |p, _| { p.video.track = first; p.video.cursor = 0; });
    draw(cx);
    assert_eq!(panel.read(cx).bodies[&key], editor);
    assert!(requests.borrow().is_empty());

    use gpui::{KeyDownEvent, Keystroke, MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput};
    let review = |cx: &mut App| win.update(cx, |_, window, cx| {
        panel.update(cx, |p, cx| p.open_review(window, cx));
    }).unwrap();
    let press = |index: usize, cx: &mut App| {
        cx.global::<ReviewButtons>().0.borrow_mut().clear();
        cx.global::<ReviewButtons>().1.borrow_mut().clear();
        draw(cx);
        let buttons = cx.global::<ReviewButtons>().0.take();
        assert_eq!(buttons.len(), 2);
        let sections = cx.global::<ReviewButtons>().1.take();
        let position = if index < 2 { buttons[index] } else { sections[index - 2] }.center();
        win.update(cx, |_, window, cx| {
            window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left, position, click_count: 1, ..Default::default()
            }), cx);
            window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent {
                button: MouseButton::Left, position, click_count: 1, ..Default::default()
            }), cx);
        }).unwrap();
    };
    let plan = json!({"generationPreview":{"input":{"provider":"jimeng-novel","model":"fixture",
        "kind":"video","assetIds":[],"prompt":"夕阳入海","duration":4}}});
    review(cx);
    let old = take("generate.preview");
    assert_eq!(old.params["args"]["revision"], 3);
    assert!(panel.read(cx).ready());
    draw(cx);
    win.update(cx, |_, window, cx| {
        window.dispatch_event(PlatformInput::KeyDown(KeyDownEvent { keystroke: Keystroke::parse("escape").unwrap(),
            is_held: false, prefer_character_input: false }), cx);
    }).unwrap();
    assert!(panel.read(cx).video.review.is_none());
    review(cx);
    finish(old, plan.clone(), cx);
    let request = take("generate.preview");
    press(1, cx);
    assert!(requests.borrow().is_empty());
    finish(request, json!({"generationPreview":{"input":plan["generationPreview"]["input"],"issue":"请选择模型"}}), cx);
    press(1, cx);
    assert!(requests.borrow().is_empty());
    press(0, cx);
    assert!(panel.read(cx).video.review.is_none());
    type_text("。", cx);
    review(cx);
    let save = take("sequences.save");
    project["sequences"][0] = save.params["args"]["sequence"].clone();
    project["revision"] = json!(4);
    finish(save, json!({"project":project}), cx);
    let request = take("generate.preview");
    let args = request.params["args"].clone();
    assert_eq!(args["revision"], 4);
    assert_eq!(args["trackId"], panel.read(cx).video.track);
    finish(request, plan.clone(), cx);
    assert!(panel.read(cx).data["project"]["jobs"].is_null());
    press(2, cx);
    draw(cx);
    let closed = cx.global::<ReviewButtons>().1.take().last().unwrap().top();
    press(2, cx);
    draw(cx);
    assert!(cx.global::<ReviewButtons>().1.take().last().unwrap().top() > closed);
    press(3, cx);
    assert!(requests.borrow().is_empty());
    assert_eq!(panel.read(cx).bodies[&key], editor);
    type_text("浪花", cx);
    press(1, cx);
    assert!(requests.borrow().is_empty());
    panel.update(cx, |p, cx| p.flush_properties(cx));
    let save = take("sequences.save");
    project["sequences"][0] = save.params["args"]["sequence"].clone();
    project["revision"] = json!(5);
    finish(save, json!({"project":project}), cx);
    let fresh = take("generate.preview");
    let args = fresh.params["args"].clone();
    assert_eq!(args["revision"], 5);
    finish(fresh, plan, cx);
    press(1, cx);
    let confirm = take("generate.confirm");
    assert_eq!(confirm.params["args"], args);
    assert!(panel.read(cx).video.review.is_none());
    finish(confirm, json!({"project":project,"notice":"已提交"}), cx);
    assert!(!panel.read(cx).jobs_visible());
    assert!(panel.read(cx).page == CreationPage::Video);
    assert_eq!(panel.read(cx).bodies[&key], editor);
    assert!(requests.borrow().is_empty());

    // Play immediately after typing: wait for the new cut, never cancel the play intent.
    type_text("。", cx);
    panel.update(cx, |p, cx| p.toggle_monitor(cx));
    let save = take("sequences.save");
    draw(cx);
    assert!(panel.read(cx).video.playback.playing());
    project["sequences"][0] = save.params["args"]["sequence"].clone();
    project["revision"] = json!(6);
    finish(save, json!({"project":project}), cx);
    draw(cx);
    let live = take("playback.live");
    assert_eq!(live.params["args"]["revision"], 6);
    assert!(panel.read(cx).video.playback.playing());
    panel.update(cx, |p, _| p.video.stop());
    finish(live, json!({}), cx);

    // An external edit can replace the cut without a local input event.
    review(cx);
    let previous = take("generate.preview");
    panel.update(cx, |p, cx| p.refresh(cx));
    project["revision"] = json!(7);
    finish(take("open"), json!({"project":project}), cx);
    finish(previous, json!({"generationPreview":{"input":{"prompt":"旧版"}}}), cx);
    let fresh = take("generate.preview");
    assert_eq!(fresh.params["args"]["revision"], 7);
    press(1, cx);
    assert!(requests.borrow().is_empty());
    finish(fresh, json!({"error":"模型不可用"}), cx);
    press(0, cx);
    assert!(requests.borrow().is_empty());
}

// Check actual GPUI dispatch through to the single timeline.edit request, without
// attaching a service. Dismiss each request so all edits use the same fixture.
#[cfg(target_os = "linux")]
fn editing_keys(panel: &Entity<CreationPanel>, win: gpui::AnyWindowHandle, cx: &mut App) {
    use gpui::{KeyDownEvent, Keystroke, MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput, point};
    let (track, first, second) = panel.update(cx, |p, _| {
        p.video.desk = Default::default();
        p.video.timeline = Default::default();
        p.video.cursor = 0;
        p.form["videoClips"] = Value::Null;
        let shot = p.data["project"]["assets"][1].clone();
        let seq = &mut p.data["project"]["sequences"][0];
        seq["tracks"] = json!([]);
        (p.video.track, p.video.cursor) = insert_asset(seq, "", &shot, 0);
        insert_asset(seq, &p.video.track, &shot, 320);
        let clips = &seq["tracks"][0]["clips"];
        (p.video.track.clone(), id(&clips[0]).to_owned(), id(&clips[1]).to_owned())
    });
    let requests = Rc::new(std::cell::RefCell::new(Vec::new()));
    let sink = requests.clone();
    let _subscription = cx.subscribe(panel, move |_, req: &BusinessRequest, _| sink.borrow_mut().push(req.clone()));
    let edit = |cx: &mut App| {
        let request = requests.borrow_mut().pop().unwrap();
        assert!(requests.borrow().is_empty());
        assert_eq!(request.params["operation"], "timeline.edit");
        panel.update(cx, |p, _| p.wire.rejected(request.ticket));
        request.params["args"]["edits"].clone()
    };
    let press = |key, cx: &mut App| win.update(cx, |_, window, cx| {
        window.dispatch_event(PlatformInput::KeyDown(KeyDownEvent {
            keystroke: Keystroke::parse(key).unwrap(), is_held: false, prefer_character_input: false,
        }), cx);
    }).unwrap();
    let move_to = |x, dx, dy, cx: &mut App| win.update(cx, |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let ui = &panel.read(cx).video;
        let position = point(ui.timeline.bounds().left() + px(x), ui.desk.tracks.bounds().top() + px(24.));
        window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left, position, click_count: 1, ..Default::default()
        }), cx);
        window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left, position: position + point(px(dx), px(dy)), click_count: 1, ..Default::default()
        }), cx);
    }).unwrap();

    let drag = |x, dx, cx: &mut App| move_to(x, dx, 0., cx);
    drag(96., 0., cx);
    press("backspace", cx);
    let remove = json!({"op":"clips.remove","args":{"ids":[first]}});
    assert_eq!(edit(cx), json!([remove]));
    press("delete", cx);
    assert_eq!(edit(cx), json!([remove, {"op":"clips.move","args":{"ids":[second],"delta":-300}}]));
    press("c", cx);
    drag(96., 0., cx);
    assert_eq!(edit(cx), json!([command(&track, "clip.split", json!({"id":first,"at":60}))]));
    drag(8., 16., cx);
    assert_eq!(edit(cx), json!([command(&track, "clip.trim", json!({"id":first,"start":10,"duration":290,"offset":10}))]));
    press("x", cx);
    drag(96., 16., cx);
    let ripple = edit(cx);
    assert_eq!(ripple[0]["op"], "clip.trim");
    assert_eq!(ripple[1], json!({"op":"clips.move","args":{"ids":[second,first],"delta":-10}}));
    // Drag the head grip past frame zero to restore 10 frames of source.
    panel.update(cx, |p, _| {
        let tracks = &mut p.data["project"]["sequences"][0]["tracks"];
        for i in [0, 2] {
            tracks[i]["clips"][0]["offset"] = json!(10);
            tracks[i]["clips"][0]["duration"] = json!(290);
        }
    });
    drag(8., -16., cx);
    assert_eq!(edit(cx), json!([
        {"op":"clips.move","args":{"ids":[second,first],"delta":10}},
        command(&track, "clip.trim", json!({"id":first,"start":0,"duration":300,"offset":0}))
    ]));
    press("v", cx);
    drag(96., 16., cx);
    assert_eq!(edit(cx), json!([{"op":"clips.move","args":{"ids":[first],"delta":10}}]));
    // Both edge drops create the right type of lane and move the clip in one undo step.
    for (dy, index) in [(-43., 0), (40., 1)] {
        move_to(96., 0., dy, cx);
        let args = requests.borrow()[0].params["args"].clone();
        let key = &args["position"]["trackId"];
        assert_ne!(key, &track);
        assert_eq!(edit(cx), json!([
            {"op":"track.add","args":{"kind":"video","index":index,"id":key}},
            {"op":"clips.move","args":{"trackId":key,"ids":[first],"delta":0}}
        ]));
    }
    // Even a press and release within one GPUI frame uses both coordinates.
    move_to(96., 16., 64., cx);
    assert!(requests.borrow().is_empty()); // sound is not a video destination
    panel.update(cx, |p, _| {
        let seq = &mut p.data["project"]["sequences"][0];
        list(seq, "tracks").insert(1, json!({"id":"dest","name":"V2","kind":"video","clips":[]}));
    });
    move_to(96., 0., 64., cx);
    assert_eq!(edit(cx), json!([{"op":"clips.move","args":{"ids":[first],"delta":0,"trackId":"dest"}}]));
    move_to(96., 16., 64., cx);
    assert_eq!(edit(cx), json!([{"op":"clips.move","args":{"ids":[first],"delta":10,"trackId":"dest"}}]));
    let story = panel.update(cx, |p, _| {
        let seq = &mut p.data["project"]["sequences"][0];
        seq["tracks"][0]["clips"] = json!([]);
        seq["tracks"][1]["locked"] = json!(true);
        insert_generation(seq, &track, new_track("aiVideo", 0, 150))
    });
    move_to(96., 0., 64., cx);
    assert!(requests.borrow().is_empty());
    panel.update(cx, |p, _| p.data["project"]["sequences"][0]["tracks"][1]["locked"] = json!(false));
    move_to(96., 0., 64., cx);
    assert_eq!(requests.borrow()[0].params["args"]["position"]["trackId"], story);
    assert_eq!(edit(cx), json!([{"op":"clips.move","args":{"ids":[story],"delta":0,"trackId":"dest"}}]));

    // The old cut remains on screen until the save returns. It must not reselect the first row.
    panel.update(cx, |p, cx| p.add_generation("aiVideo", cx));
    let save = requests.borrow_mut().pop().unwrap();
    let args = &save.params["args"];
    let added = &args["sequence"]["tracks"][0]["generations"][1];
    assert_eq!(args["position"]["trackId"], added["id"]);
    assert_eq!(args["position"]["frame"], 150);
    win.update(cx, |_, window, cx| { window.refresh(); window.draw(cx).clear(cx); }).unwrap();
    assert_eq!(panel.read(cx).video.track, id(added));
    panel.update(cx, |p, _| p.wire.rejected(save.ticket));
}

#[cfg(target_os = "linux")]
fn timeline_menus(panel: &Entity<CreationPanel>, win: gpui::AnyWindowHandle, cx: &mut App) {
    use gpui::{KeyDownEvent, Keystroke, MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput, point};
    panel.update(cx, |p, _| {
        p.video.desk = Default::default();
        p.video.timeline = Default::default();
        p.video.cursor = 0;
        p.video.asset.clear();
        p.form["videoClips"] = Value::Null;
        let project = &mut p.data["project"];
        list(project, "assets").push(json!({"kind":"audio","id":"song","name":"音乐","duration":4,"folderId":"video:s"}));
        list(project, "assets").push(json!({"kind":"audio","id":"other","name":"别处","folderId":"video:elsewhere"}));
        let seq = &mut project["sequences"][0];
        seq["tracks"] = json!([new_track("video", 0, 0), new_track("audio", 0, 0)]);
        p.video.track = id(&seq["tracks"][0]).to_owned();
    });
    let requests = Rc::new(std::cell::RefCell::new(Vec::new()));
    let sink = requests.clone();
    let _subscription = cx.subscribe(panel, move |_, req: &BusinessRequest, _| sink.borrow_mut().push(req.clone()));
    let take = |cx: &mut App| {
        let req = requests.borrow_mut().pop().unwrap();
        assert_eq!(req.params["operation"], "sequences.save");
        assert!(requests.borrow().is_empty());
        panel.update(cx, |p, _| p.wire.rejected(req.ticket));
        req.params["args"]["sequence"]["tracks"].clone()
    };
    let click = |button, position, window: &mut Window, cx: &mut App| {
        window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent { button, position, click_count: 1, ..Default::default() }), cx);
        window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent { button, position, click_count: 1, ..Default::default() }), cx);
    };
    let menu = |row: usize, pick: Option<f32>, cx: &mut App| win.update(cx, |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let ui = &panel.read(cx).video;
        let at = point(ui.timeline.bounds().left() + px(96.), ui.desk.tracks.bounds().top() + px(24. + row as f32 * 64.));
        cx.global::<MenuFace>().0.set(None);
        click(MouseButton::Right, at, window, cx);
        window.refresh();
        window.draw(cx).clear(cx);
        let bounds = cx.global::<MenuFace>().0.take().unwrap();
        assert_eq!(panel.read(cx).video.cursor, 60);
        if let Some(y) = pick {
            let y = if y < 0. { bounds.bottom() + px(y) } else { bounds.top() + px(y) };
            click(MouseButton::Left, point(bounds.center().x, y), window, cx);
        } else {
            window.dispatch_event(PlatformInput::KeyDown(KeyDownEvent {
                keystroke: Keystroke::parse("escape").unwrap(), is_held: false, prefer_character_input: false,
            }), cx);
        }
        assert!(panel.read(cx).video.menu.is_none());
    }).unwrap();
    menu(0, None, cx);
    assert!(requests.borrow().is_empty());
    menu(0, Some(56.), cx);
    let video = take(cx);
    assert_eq!(video[0]["generations"][0]["kind"], "aiVideo");
    assert_eq!(video[0]["generations"][0]["start"], 60);
    menu(1, Some(56.), cx);
    let audio = take(cx);
    assert_eq!(audio[1]["generations"][0]["mode"], "tts");
    menu(1, Some(-26.), cx);
    let music = take(cx);
    assert_eq!(music[1]["clips"][0]["assetId"], "song");
    assert_eq!(music[1]["clips"][0]["start"], 60);
    menu(0, Some(-62.), cx);
    let still = take(cx);
    assert_eq!(still[0]["clips"][0]["assetId"], "image");
    assert_eq!(still[0]["clips"][0]["start"], 60);

    // A right click always acts on the hit cut, regardless of tool or previous selection.
    let save = |cx: &mut App| {
        win.update(cx, |_, window, cx| { window.refresh(); window.draw(cx).clear(cx); }).unwrap();
        assert!(requests.borrow().is_empty());
        assert!(panel.read(cx).video.desk.inspector_visible());
        panel.update(cx, |p, cx| p.flush_properties(cx));
        take(cx)
    };
    panel.update(cx, |p, _| {
        p.video.desk.tool = layout::Tool::Mix;
        p.video.desk.pointer = timeline::Pointer::Cut;
        p.data["project"]["sequences"][0]["tracks"] = json!([still[0], music[1]]);
    });
    menu(0, Some(56.), cx);
    menu(0, Some(96.), cx);
    assert_eq!(panel.read(cx).form["videoClips"]["ids"], json!([still[0]["clips"][0]["id"]]));
    let edited = save(cx);
    assert_eq!(edited[0]["clips"][0]["effects"], json!([
        {"kind":"brightness","value":0.1},{"kind":"contrast","value":1.1}
    ]));
    assert_eq!(edited[1], music[1]);
    menu(1, Some(56.), cx);
    let edited = save(cx);
    assert_eq!(edited[1]["clips"][0]["denoise"], true);
    assert_eq!(edited[0], still[0]);
    panel.update(cx, |p, _| p.data["project"]["sequences"][0]["tracks"] = json!([video[0], audio[1]]));
    menu(0, Some(56.), cx);
    let edited = save(cx);
    assert_eq!(edited[0]["generations"][0]["effects"][0]["kind"], "brightness");
    assert_eq!(edited[0]["generations"][0]["shots"], video[0]["generations"][0]["shots"]);
    menu(1, Some(56.), cx);
    let edited = save(cx);
    assert_eq!(edited[1]["generations"][0]["denoise"], true);
    assert_eq!(edited[1]["generations"][0]["mode"], "tts");

    menu(0, Some(-64.), cx);
    let cut = requests.borrow_mut().pop().unwrap();
    assert_eq!(cut.params["args"]["edits"], json!([command(id(&video[0]["generations"][0]), "shot.set", json!({"start":60 - start(&video[0]["generations"][0])}))]));
    panel.update(cx, |p, _| p.wire.rejected(cut.ticket));

    for (row, asset) in [(0, "film"), (1, "song")] {
        panel.update(cx, |p, _| {
            let clip = &mut p.data["project"]["sequences"][0]["tracks"][row]["generations"][0];
            clip["selectedId"] = json!(asset);
            clip["versions"] = json!([asset]);
        });
        menu(row, Some(-24.), cx);
        let req = requests.borrow_mut().pop().unwrap();
        assert_eq!(req.params["operation"], "timeline.edit");
        let target = if row == 0 { &video[0] } else { &audio[1] };
        assert_eq!(req.params["args"]["edits"], json!([command(id(&target["generations"][0]), "version.convert", json!({}))]));
        panel.update(cx, |p, _| p.wire.rejected(req.ticket));
    }

    // Preview an audio lane below the last row. Escape drops the preview; release uses its exact ID.
    panel.update(cx, |p, _| p.video.desk.pointer = timeline::Pointer::Select);
    for cancel in [true, false] {
        let key = win.update(cx, |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            let p = panel.read(cx);
            let from = point(p.video.timeline.bounds().left() + px(144.), p.video.desk.tracks.bounds().top() + px(88.));
            let position = from + point(px(32.), px(64.));
            window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left, position: from, click_count: 1, ..Default::default()
            }), cx);
            window.dispatch_event(PlatformInput::MouseMove(gpui::MouseMoveEvent {
                position, pressed_button: Some(MouseButton::Left), ..Default::default()
            }), cx);
            let p = panel.read(cx);
            let seq = p.sequence().unwrap();
            let preview = p.video.drag.as_ref().unwrap().preview(seq, &p.video).unwrap();
            assert_eq!(rows(&seq["tracks"]).len(), 2);
            let lane = &preview["tracks"][2];
            assert_eq!(lane["kind"], "audio");
            assert_eq!(lane["generations"][0]["start"], 90);
            if cancel {
                window.dispatch_event(PlatformInput::KeyDown(KeyDownEvent {
                    keystroke: Keystroke::parse("escape").unwrap(), is_held: false, prefer_character_input: false,
                }), cx);
            }
            window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent {
                button: MouseButton::Left, position, click_count: 1, ..Default::default()
            }), cx);
            window.refresh();
            window.draw(cx).clear(cx);
            let p = panel.read(cx);
            assert!(p.video.drag.is_none());
            assert_eq!(p.pending_drop(), (!cancel).then_some(&preview));
            assert_eq!(rows(&p.sequence().unwrap()["tracks"]).len(), 2);
            id(lane).to_owned()
        }).unwrap();
        if cancel { assert!(requests.borrow().is_empty()); continue; }
        let req = requests.borrow_mut().pop().unwrap();
        let voice = &audio[1]["generations"][0]["id"];
        assert_eq!(req.params["args"]["position"]["trackId"], *voice);
        assert_eq!(req.params["args"]["edits"], json!([
            {"op":"track.add","args":{"kind":"audio","index":2,"id":key}},
            {"op":"clips.move","args":{"trackId":key,"ids":[voice],"delta":30}}
        ]));
        panel.update(cx, |p, cx| p.rejected(req.ticket, cx));
        assert!(panel.read(cx).video.pending_drop.is_none());
    }
}

#[test]
fn blank_starter_lanes_accept_either_media_and_the_first_soundtrack() {
    let mut seq = json!({"fps":30,"tracks":[new_track("video", 0, 0), new_track("audio", 0, 0)]});
    let (video, sound) = (id(&seq["tracks"][0]).to_owned(), id(&seq["tracks"][1]).to_owned());
    let mut audio_first = seq.clone();
    insert_generation(&mut audio_first, &video, new_track("aiAudio", 12, 30));
    assert_eq!(id(&audio_first["tracks"][1]), sound);
    assert_eq!(blocks(&audio_first["tracks"][1]).count(), 1);
    insert_asset(&mut seq, &video, &json!({"kind":"video","audioStreams":1,"id":"film"}), 24);
    assert_eq!(rows(&seq["tracks"]).len(), 2);
    assert_eq!(id(&seq["tracks"][1]), sound);
    assert_eq!(start(&seq["tracks"][1]), 24);
    assert_eq!(seq["tracks"][1]["clips"][0]["link"], seq["tracks"][0]["clips"][0]["link"]);
}

#[test]
fn a_lane_holds_multiple_generations_and_media_on_one_clock() {
    let mut seq = json!({"fps":24,"tracks":[]});
    let (lane, _) = insert_asset(&mut seq, "", &json!({"id":"still","kind":"image","duration":1}), 0);
    let first = insert_generation(&mut seq, &lane, new_track("aiVideo", 24, 48));
    let second = insert_generation(&mut seq, &first, new_track("aiVideo", 24, 24));
    assert_eq!(start(subject(&seq, &second).unwrap()), 72);
    put_marker(subject_mut(&mut seq, &second).unwrap(), "frames", 0, "poster").unwrap();
    let placed = insert_asset(&mut seq, &second, &json!({"id":"film","kind":"video","duration":1}), 24);
    assert_eq!(placed, (lane.clone(), 96));
    assert_eq!(rows(&seq["tracks"]).len(), 1);
    let row = &seq["tracks"][0];
    assert_eq!((kind(row), blocks(row).count(), extent(&seq)), ("video", 4, 120));
    assert_eq!(preview_asset(row, 23), Some("still"));
    assert_eq!(preview_asset(row, 71), None);
    assert_eq!(preview_asset(row, 72), Some("poster"));
    assert_eq!(preview_asset(row, 96), Some("film"));
    assert_eq!(owner(&seq, &first), Some(row));
    let sound = insert_generation(&mut seq, &lane, new_track("aiAudio", 0, 24));
    insert_asset(&mut seq, &sound, &json!({"id":"song","kind":"audio","duration":1}), 24);
    assert_eq!(rows(&seq["tracks"]).len(), 2);
    assert_eq!(blocks(owner(&seq, &sound).unwrap()).count(), 2);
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
    assert_eq!(preview_asset(&track, 194), None);
    assert_eq!(preview_asset(&track, 195), Some("third"));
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
    let (track, _) = insert_asset(&mut seq, "", &asset, 20);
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
