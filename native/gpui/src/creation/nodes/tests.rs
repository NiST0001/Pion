#![cfg(target_os = "linux")]
use super::*;
use gpui::{AnyWindowHandle, Focusable, KeyDownEvent, Keystroke, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    PlatformInput, ScrollDelta, ScrollEvent, WindowBounds, WindowOptions, bounds, size};
use std::cell::RefCell;

#[derive(Default)]
struct Faces {
    cards: RefCell<Vec<Bounds<Pixels>>>,
    editor: Cell<Option<Bounds<Pixels>>>,
    menu: Cell<Option<Bounds<Pixels>>>,
    generate: Cell<Option<Bounds<Pixels>>>,
    choices: RefCell<Vec<Bounds<Pixels>>>,
    under_plate: Cell<bool>,
    connections: Cell<Option<Bounds<Pixels>>>,
    triggers: RefCell<Vec<Bounds<Pixels>>>,
    buttons: RefCell<Vec<Bounds<Pixels>>>,
    tools: RefCell<Vec<Bounds<Pixels>>>,
    canvases: RefCell<Vec<Bounds<Pixels>>>,
}
impl gpui::Global for Faces {}

#[test]
fn canvas_tracks_real_plates_pins_and_committed_prompts() {
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        cx.set_global(Faces::default());
        cx.set_global(style::PanelGlass {
            regular: |_, _| div().absolute().into_any_element(),
            selection: |_, _| canvas(|b, _, cx| {
                if b.size.height == px(34.) { cx.global::<Faces>().tools.borrow_mut().push(b); }
                if b.size.height == px(28.) { cx.global::<Faces>().under_plate.set(true); }
                // Searchable picker triggers share the card material.
                if b.size.height > px(40.) { cx.global::<Faces>().cards.borrow_mut().push(b); }
            }, |_, _, _, _| ()).absolute().inset_0().size_full().into_any_element(),
            picker: |_, _, _| Some(style::PickerGlass {
                plate: canvas(|b, _, cx| cx.global::<Faces>().editor.set(Some(b)), |_, _, _, _| ())
                    .absolute().inset_0().size_full().into_any_element(),
                option: Rc::new(|r, _| canvas(move |b, _, cx| {
                    if r == 20. && b.size.height == px(32.) { cx.global::<Faces>().generate.set(Some(b)); }
                    if r == 20. && b.size.height == px(28.) && b.size.width > px(28.) { cx.global::<Faces>().choices.borrow_mut().push(b); }
                    if r == 20. && b.size.height == px(34.) && b.size.width > px(180.) {
                        cx.global::<Faces>().connections.set(Some(b));
                    }
                    if r == 10. { cx.global::<Faces>().triggers.borrow_mut().push(b); }
                    if r == 19. { cx.global::<Faces>().buttons.borrow_mut().push(b); }
                    if r == 15. { cx.global::<Faces>().canvases.borrow_mut().push(b); }
                }, |_, _, _, _| ()).absolute().inset_0().size_full().into_any_element()),
            }),
            menu: |_, _, _| Some(canvas(|b, _, cx| cx.global::<Faces>().menu.set(Some(b)), |_, _, _, _| ())
                .absolute().inset_0().size_full().into_any_element()),
            menu_item: |_, _| div().absolute().into_any_element(),
        });
        for (w, h) in [(1240., 768.), (430., 1100.)] {
            let mut entity = None;
            let win = cx.open_window(WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds(Point::default(), size(px(w), px(h))))), ..Default::default()
            }, |window, cx| {
                let panel = cx.new(|_| {
                    let mut p = CreationPanel::new(Default::default());
                    let scope = BusinessScope { target: None, epoch: 1, selection: 1, active: true };
                    p.wire.set_scope(scope.clone()); p.hover.set_scope(scope);
                    p.enabled = true;
                    p.settings = json!({"installed":true,"enabled":true});
                    p.page = CreationPage::Nodes;
                    p.data = json!({"project":{"id":"project","name":"海","revision":1,"assets":[],"jobs":[],"nodes":[
                        {"id":"i","kind":"image","x":0,"y":0,"inputs":[],"prompt":"","settings":{"provider":"codex"}},
                        {"id":"v","kind":"video","x":290,"y":0,"inputs":[],"prompt":"",
                            "settings":{"provider":"evolink","model":"sample","resolution":"720p"}},
                        {"id":"a","kind":"audio","x":580,"y":0,"inputs":[],"prompt":"","settings":{"provider":"local","mode":"music"}}
                    ]},"videoModels":{"evolink":{"models":[{"provider":"evolink","model":"sample","family":"Seedance",
                        "mode":"i2v","resolutions":["480p","720p"],"durations":[5,10],"generateAudio":true,
                        "options":{"draft":["true","false"]},"conflicts":[["draft","true","resolution","720p"]]}]}}});
                    p
                });
                entity = Some(panel.clone());
                cx.new(|cx| gpui_base::Root::new(panel, window, cx))
            }).unwrap();
            let win = AnyWindowHandle::from(win);
            let panel = entity.unwrap();
            let requests = Rc::new(RefCell::new(Vec::new()));
            let sink = requests.clone();
            let _sub = cx.subscribe(&panel, move |_, req: &BusinessRequest, _| sink.borrow_mut().push(req.clone()));
            let draw = |cx: &mut App| win.update(cx, |_, window, cx| {
                cx.global::<Faces>().editor.set(None);
                cx.global::<Faces>().menu.set(None);
                cx.global::<Faces>().choices.borrow_mut().clear();
                cx.global::<Faces>().connections.set(None);
                cx.global::<Faces>().triggers.borrow_mut().clear();
                cx.global::<Faces>().under_plate.set(false);
                cx.global::<Faces>().cards.borrow_mut().clear();
                cx.global::<Faces>().buttons.borrow_mut().clear();
                cx.global::<Faces>().tools.borrow_mut().clear();
                cx.global::<Faces>().canvases.borrow_mut().clear();
                window.refresh(); window.draw(cx).clear(cx);
                let viewport = panel.read(cx).board.rect.get();
                cx.global::<Faces>().cards.take().into_iter().filter(|b| viewport.contains(&b.center())).collect::<Vec<_>>()
            }).unwrap();
            let wheel = |position, cx: &mut App| win.update(cx, |_, window, cx| {
                window.dispatch_event(PlatformInput::Scroll(ScrollEvent {
                    position, delta: ScrollDelta::Pixels(point(px(0.), px(60.))), ..Default::default()
                }), cx);
            }).unwrap();
            let take = |op: &str| {
                let req = requests.borrow_mut().pop().unwrap_or_else(|| panic!("missing {op}"));
                assert_eq!(req.params["operation"], op);
                assert!(requests.borrow().is_empty());
                req
            };
            let finish = |req: BusinessRequest, payload, cx: &mut App| panel.update(cx, |p, cx| p.receive(&Response {
                connection_epoch: 1, ticket: req.ticket, id: req.ticket, method: req.method, result: Ok(json!({"payload":payload}))
            }, cx));
            let gesture = |button, from, to, cancel: bool, cx: &mut App| win.update(cx, |_, window, cx| {
                window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent {
                    button, position: from, click_count: 1, ..Default::default()
                }), cx);
                if from != to {
                    window.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent {
                        position: to, pressed_button: Some(button), ..Default::default()
                    }), cx);
                }
                if panel.read(cx).board.drag.is_some() && panel.read(cx).board.waiting_for_save() {
                    // A pending debounce must not interrupt the gesture.
                    panel.update(cx, |p, cx| p.flush_properties(cx));
                    assert!(panel.read(cx).ready());
                }
                if cancel {
                    window.dispatch_event(PlatformInput::KeyDown(KeyDownEvent {
                        keystroke: Keystroke::parse("escape").unwrap(), is_held: false, prefer_character_input: false,
                    }), cx);
                }
                window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent {
                    button, position: to, click_count: 1, ..Default::default()
                }), cx);
            }).unwrap();
            let drag = |a, b, cancel, cx: &mut App| gesture(MouseButton::Left, a, b, cancel, cx);
            let key = |key, cx: &mut App| win.update(cx, |_, window, cx| {
                window.dispatch_event(PlatformInput::KeyDown(KeyDownEvent {
                    keystroke: Keystroke::parse(key).unwrap(), is_held: false, prefer_character_input: false,
                }), cx);
            }).unwrap();
            let pan = |a, b, cx: &mut App| gesture(MouseButton::Middle, a, b, false, cx);
            draw(cx);
            let cards = draw(cx);
            let rect = panel.read(cx).board.rect.get();
            assert!(rect.size.height >= px(340.) && rect.size.width >= px(w - 32.), "{rect:?}");
            assert!(cx.global::<Faces>().editor.get().is_none());
            assert_eq!(cards.len(), 3, "{rect:?} {cards:?}");
            assert!(cards.iter().all(|b| rect.contains(&b.center())), "{rect:?} {cards:?}");
            let out = point(cards[0].right(), cards[0].center().y);
            let input = point(cards[1].left(), cards[1].center().y);
            drag(out, input, true, cx);
            assert!(requests.borrow().is_empty());
            draw(cx);
            let follow = |from, to, cx: &mut App| {
                drag(from, from, false, cx);
                draw(cx);
                win.update(cx, |_, window, cx| {
                    window.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent {
                        position: to, pressed_button: None, ..Default::default()
                    }), cx);
                }).unwrap();
                draw(cx);
                assert!(cx.global::<Faces>().editor.get().is_none());
                assert!(requests.borrow().is_empty());
                let lines = panel.read(cx).wiring();
                assert_eq!(lines.len(), 1);
                let tip = if from == out { lines[0].1 } else { lines[0].0 };
                assert_eq!(tip, to - rect.origin);
            };
            let blank = rect.origin + point(px(16.), px(16.));
            follow(out, blank, cx);
            drag(blank, blank, false, cx);
            assert!(panel.read(cx).wiring().is_empty());
            assert!(requests.borrow().is_empty());
            draw(cx);
            if w > 800. {
                drag(out, input, false, cx);
            } else {
                follow(input, out, cx);
                drag(out, out, false, cx);
            }
            assert!(panel.read(cx).board.drag.is_none());
            let link = take("nodes.edit");
            assert_eq!(link.params["args"]["edits"], json!([{"op":"connect", "from":"i", "id":"v"}]));
            let mut project = panel.read(cx).data["project"].clone();
            project["nodes"][1]["inputs"] = json!(["i"]);
            project["revision"] = json!(2);
            finish(link, json!({"project":project}), cx);
            draw(cx);
            assert_eq!(panel.read(cx).selected, "v");
            let editor_bounds = |cx: &App| cx.global::<Faces>().editor.get().unwrap();
            let popup = editor_bounds(cx);
            assert_eq!(popup.size.width, (rect.size.width - px(20.)).min(px(800.)));
            assert!(popup.size.height >= editor_height(rect.size.height));
            let expected_top = |card: Bounds<Pixels>| (card.bottom() + px(10.)).min(rect.bottom() - px(10.) - editor_height(rect.size.height));
            assert!((popup.top() - expected_top(cards[1])).abs() < px(2.) && popup.bottom() <= rect.bottom(), "{popup:?} {cards:?}");
            assert!((popup.center().x - cards[1].center().x).abs() < px(2.));
            let choices = cx.global::<Faces>().choices.take();
            assert_eq!(choices.len(), 4, "{choices:?}");
            assert!(!cx.global::<Faces>().under_plate.get());
            assert_eq!(cx.global::<Faces>().triggers.borrow().len(), 2, "service and model");
            // Larger type can wrap the choices. Bring the section header into the editor viewport.
            let scroll = panel.read(cx).board.editor_scroll.clone();
            let toggle = cx.global::<Faces>().connections.get().unwrap();
            if toggle.bottom() > scroll.bounds().bottom() {
                scroll.set_offset(point(px(0.), scroll.bounds().bottom() - toggle.bottom()));
                draw(cx);
            }
            let toggle = cx.global::<Faces>().connections.get().unwrap().center();
            assert!(scroll.bounds().contains(&toggle), "{w} {toggle:?} {:?}", scroll.bounds());
            drag(toggle, toggle, false, cx);
            draw(cx);
            assert_eq!(cx.global::<Faces>().triggers.borrow().len(), 4, "service, model, connections and output");
            drag(toggle, toggle, false, cx);
            draw(cx);
            assert_eq!(cx.global::<Faces>().triggers.borrow().len(), 2);
            assert!(requests.borrow().is_empty());
            let draft = cx.global::<Faces>().choices.borrow()[3].center();
            assert!(popup.contains(&draft));
            drag(draft, draft, false, cx);
            draw(cx);
            assert_eq!(panel.read(cx).form["nodeOption"], "draft");
            let choices = cx.global::<Faces>().choices.take();
            assert_eq!(choices.len(), 5, "720p excludes draft=true: {choices:?}");
            let off = choices[4].center();
            drag(off, off, false, cx);
            let edit = take("nodes.edit");
            let setting = edit.params["args"]["edits"][0].clone();
            assert_eq!(setting["id"], "v");
            assert_eq!(setting["settings"]["options"], json!({"draft":"false"}));
            project["nodes"][1]["settings"] = setting["settings"].clone();
            project["revision"] = json!(3);
            finish(edit, json!({"project":project}), cx);
            draw(cx);
            let center = cards[0].center();
            drag(center, center, false, cx);
            draw(cx);
            assert_eq!(panel.read(cx).selected, "i");
            let editor = panel.read(cx).bodies["node:i"].clone();
            let popup = editor_bounds(cx);
            assert!(popup.left() >= rect.left() && popup.right() <= rect.right() && (popup.top() - expected_top(cards[0])).abs() < px(2.));
            let input = popup.origin + point(px(34.), px(21.));
            drag(input, input, false, cx);
            win.update(cx, |_, window, cx| assert!(editor.focus_handle(cx).is_focused(window))).unwrap();
            assert_eq!(panel.read(cx).selected, "i");
            let k = panel.read(cx).board.camera.scale;
            wheel(popup.center(), cx);
            key("f", cx);
            assert_eq!(panel.read(cx).board.camera.scale, k);
            let type_text = |s, cx: &mut App| win.update(cx, |_, window, cx| {
                editor.update(cx, |input, cx| input.replace_text_in_range(None, s, window, cx));
            }).unwrap();
            type_text("雨", cx);
            drag(center, center + point(px(20. * k), px(32. * k)), false, cx);
            let req = take("nodes.edit");
            let edits = &req.params["args"]["edits"];
            assert_eq!(edits[0], json!({"op":"set","id":"i","prompt":"雨"}));
            assert_eq!(edits[1]["op"], "move");
            assert!((edits[1]["x"].as_f64().unwrap() - 20.).abs() < 0.01);
            type_text("过天晴", cx);
            draw(cx);
            let moved = editor_bounds(cx);
            let mut shifted = cards[0];
            shifted.origin += point(px(20. * k), px(32. * k));
            let above = (shifted.top() - px(10.)).max(rect.top() + px(10.) + editor_height(rect.size.height));
            assert!((moved.top() - expected_top(shifted)).abs() < px(2.) || (moved.bottom() - above).abs() < px(2.), "{moved:?} {shifted:?}");
            project["revision"] = json!(4);
            project["nodes"][0]["prompt"] = json!("雨");
            project["nodes"][0]["x"] = json!(20);
            project["nodes"][0]["y"] = json!(32);
            finish(req, json!({"project":project}), cx);
            draw(cx);
            let generate = cx.global::<Faces>().generate.take().unwrap().center();
            drag(generate, generate, false, cx);
            let save = take("nodes.edit");
            assert_eq!(save.params["args"]["edits"][0]["prompt"], "雨过天晴");
            project["revision"] = json!(5);
            project["nodes"][0]["prompt"] = json!("雨过天晴");
            finish(save, json!({"project":project}), cx);
            let confirm = take("generate.confirm");
            assert_eq!(confirm.params["args"], json!({"projectId":"project","revision":5,"nodeId":"i","provider":"codex"}));
            finish(confirm, json!({"project":project}), cx);
            let first = draw(cx).pop().unwrap();
            wheel(first.center(), cx);
            let zoomed = draw(cx).pop().unwrap();
            assert!(zoomed.size.width > first.size.width, "{rect:?}: {first:?} -> {zoomed:?}");
            assert!((zoomed.center().x - first.center().x).abs() < px(2.));
            let popup = editor_bounds(cx);
            let gap = (popup.top() - zoomed.bottom()).max(zoomed.top() - popup.bottom());
            let room = (rect.bottom() - zoomed.bottom()).max(zoomed.top() - rect.top());
            let expected = px(10.).min(room - px(10.) - editor_height(rect.size.height));
            assert!((gap - expected).abs() < px(2.), "{popup:?} {zoomed:?} {rect:?}");
            // The editor can flip above the enlarged card; pan from the free top edge.
            let empty = rect.origin + point(rect.size.width / 2., px(4.));
            pan(empty, empty + point(px(12.), px(17.)), cx);
            let panned = draw(cx).pop().unwrap();
            assert!((panned.left() - zoomed.left() - px(12.)).abs() < px(2.));
            let popup = editor_bounds(cx);
            assert!(popup.bottom() <= rect.bottom() && popup.left() >= rect.left());
            pan(empty, empty + point(px(0.), rect.bottom() - panned.bottom() - px(40.)), cx);
            let near_bottom = draw(cx).pop().unwrap();
            let popup = editor_bounds(cx);
            let bottom = (near_bottom.top() - px(10.)).max(rect.top() + px(10.) + editor_height(rect.size.height));
            assert!(popup.top() >= rect.top() && (popup.bottom() - bottom).abs() < px(2.), "{popup:?} {near_bottom:?}");
            drag(empty, empty, false, cx);
            draw(cx);
            assert!(cx.global::<Faces>().editor.get().is_none());
            assert!(requests.borrow().is_empty());
            panel.update(cx, |p, _| p.fit_nodes());
            let cards = draw(cx);
            let from = point(cards[1].right() + px(8.), cards[1].bottom() + px(8.));
            let to = point(cards[0].left() - px(8.), cards[1].top() - px(8.));
            drag(from, to, false, cx);
            assert_eq!(panel.read(cx).selected_ids().collect::<Vec<_>>(), ["i", "v"]);
            assert_eq!(draw(cx), cards);
            assert!(cx.global::<Faces>().editor.get().is_none());
            key("f", cx);
            let focused = draw(cx);
            let group = focused[0].union(&focused[1]);
            assert!((group.center().x - rect.center().x).abs() < px(1.));
            assert!((group.center().y - rect.center().y).abs() < px(1.));
            assert!(focused[0].size.width > cards[0].size.width);
            key("0", cx);
            assert_eq!(draw(cx), cards);
            let start = cards[1].center();
            let step = point(px(8.), px(14.));
            gesture(MouseButton::Middle, start, start + step, true, cx);
            assert_eq!(draw(cx), cards);
            drag(start, start + step, false, cx);
            let moves = take("nodes.edit");
            let edits = moves.params["args"]["edits"].as_array().unwrap();
            assert_eq!(edits.len(), 2);
            assert_eq!(edits[0]["id"], "i");
            assert_eq!(edits[1]["id"], "v");
            let moved = draw(cx);
            assert_eq!(moved[0].origin, cards[0].origin + step);
            assert_eq!(moved[1].origin, cards[1].origin + step);
            assert_eq!(moved[2], cards[2]);
            finish(moves, json!({"project":project}), cx);
            // Hit the real menu surface, including the snapped position in a narrow viewport.
            let context = |at, cx: &mut App| {
                gesture(MouseButton::Right, at, at, false, cx);
                draw(cx);
                assert!(requests.borrow().is_empty());
                assert!(cx.global::<Faces>().editor.get().is_none(), "at {at:?}, selected {}, editor {:?}, viewport {w}",
                    panel.read(cx).selected, cx.global::<Faces>().editor.get());
                cx.global::<Faces>().menu.get().unwrap()
            };
            let choose = |bounds: Bounds<Pixels>, from_end: usize, cx: &mut App| {
                let at = point(bounds.center().x, bounds.bottom() - px(26. + 40. * from_end as f32));
                drag(at, at, false, cx);
                draw(cx);
            };
            let name = |text, cx: &mut App| win.update(cx, |_, window, cx| {
                let input = panel.read(cx).fields["node-item-name"].clone();
                input.update(cx, |s, cx| s.replace_text_in_range(None, text, window, cx));
                window.dispatch_event(PlatformInput::KeyDown(KeyDownEvent {
                    keystroke: Keystroke::parse("enter").unwrap(), is_held: false, prefer_character_input: false,
                }), cx);
            }).unwrap();
            let cards = draw(cx);
            choose(context(cards[1].center(), cx), 2, cx);
            name("镜头", cx);
            let batch = take("nodes.edit");
            let edits = &batch.params["args"]["edits"];
            let folder = edits[0]["id"].clone();
            assert_eq!(edits[0]["kind"], "folder");
            assert_eq!(edits[0]["name"], "镜头");
            assert_eq!(edits[1], json!({"op":"set","id":"i","folderId":folder}));
            assert_eq!(edits[2], json!({"op":"set","id":"v","folderId":folder}));
            project["nodeFolders"] = json!([edits[0]]);
            for i in 0..2 { project["nodes"][i]["folderId"] = folder.clone(); }
            finish(batch, json!({"project":project}), cx);
            let root = draw(cx);
            assert_eq!(root.len(), 2);
            let at = root[1].center();
            win.update(cx, |_, window, cx| {
                window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent {
                    button: MouseButton::Left, position: at, click_count: 2, ..Default::default()
                }), cx);
                window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent {
                    button: MouseButton::Left, position: at, click_count: 2, ..Default::default()
                }), cx);
            }).unwrap();
            assert_eq!(panel.read(cx).board.folder, folder);
            draw(cx);
            let inner = draw(cx);
            assert_eq!(inner.len(), 2);
            choose(context(inner[0].center(), cx), 3, cx);
            assert!(panel.read(cx).fields.contains_key("node-item-name"));
            key("escape", cx);
            draw(cx);
            assert!(!panel.read(cx).fields.contains_key("node-item-name"));
            key("f2", cx);
            draw(cx);
            name("起始帧", cx);
            let rename = take("nodes.edit");
            assert_eq!(rename.params["args"]["edits"], json!([{"op":"set","id":"i","name":"起始帧"}]));
            project["nodes"][0]["name"] = json!("起始帧");
            finish(rename, json!({"project":project}), cx);
            draw(cx);
            // A tall editor can flip above the node; use the exposed canvas margin.
            let blank = panel.read(cx).board.rect.get().origin + point(px(5.), px(20.));
            choose(context(blank, cx), 0, cx);
            name("特写", cx);
            let sub = take("nodes.edit");
            let child = sub.params["args"]["edits"][0].clone();
            assert_eq!(child["folderId"], folder);
            assert_eq!(child["name"], "特写");
            project["nodeFolders"].as_array_mut().unwrap().push(child.clone());
            finish(sub, json!({"project":project}), cx);
            let inside = draw(cx);
            assert_eq!(inside.len(), 3);
            choose(context(inside[2].center(), cx), 4, cx);
            draw(cx);
            assert_eq!(panel.read(cx).board.folder, child["id"]);
            let blank = panel.read(cx).board.rect.get().origin + point(px(20.), px(20.));
            choose(context(blank, cx), 1, cx);
            let add = take("nodes.edit");
            let audio = &add.params["args"]["edits"][0];
            assert_eq!(audio["kind"], "audio");
            assert_eq!(audio["folderId"], child["id"]);
            assert_eq!(audio["x"], -11.);
            assert_eq!(audio["y"], -14.);
            finish(add, json!({"project":project}), cx);

            // Job navigation must enter the right folder, and a node moved back out
            // must clear the folder card that took its old position.
            panel.update(cx, |p, cx| p.locate_node("i", cx));
            draw(cx);
            let inside = draw(cx);
            assert_eq!(panel.read(cx).board.folder, folder);
            assert!(cx.global::<Faces>().editor.get().is_some());
            choose(context(inside[0].center(), cx), 1, cx);
            let targets = cx.global::<Faces>().menu.get().unwrap();
            choose(targets, 1, cx);
            let place = take("nodes.edit");
            let edits = &place.params["args"]["edits"];
            assert_eq!(edits[0], json!({"op":"set","id":"v","folderId":""}));
            assert_eq!(edits[1]["op"], "move");
            assert!(edits[1]["x"].as_f64().unwrap() > 790.);
            project["nodes"][1].as_object_mut().unwrap().remove("folderId");
            project["nodes"][1]["x"] = edits[1]["x"].clone();
            finish(place, json!({"project":project}), cx);
            panel.update(cx, |p, _| p.visit_folder(""));
            draw(cx);
            let root = draw(cx);
            let rect = panel.read(cx).board.rect.get();
            let start = rect.origin + point(px(8.), px(8.));
            let end = rect.bottom_right() - point(px(8.), px(8.));
            context(root[0].center(), cx);
            drag(start, end, false, cx);
            draw(cx);
            assert!(panel.read(cx).board.menu.is_none());
            assert_eq!(panel.read(cx).selected_ids().count(), 3);
            choose(context(root[1].center(), cx), 0, cx);
            let delete = take("nodes.edit");
            let ids = rows(&delete.params["args"]["edits"]).iter().map(id).collect::<BTreeSet<_>>();
            assert_eq!(ids, BTreeSet::from(["a", "v", label(&folder)]));

            // Same coordinates on two canvases: hits, connections, selection and camera are local.
            let scene = json!({"id":"project","revision":8,"assets":[
                    {"id":"one","kind":"image","folderId":"canvas:default"},
                    {"id":"both","kind":"image","folderId":"canvas:b","links":["canvas:default"]},
                    {"id":"outside","kind":"image","folderId":"image"}],"jobs":[],
                "nodeCanvases":[{"id":"default","name":"原稿"},{"id":"b","name":"副本"}],
                "nodeFolders":[{"id":"box","kind":"folder","canvasId":"b","name":"特写","x":0,"y":0}],
                "nodes":[{"id":"first","kind":"image","inputs":[],"x":0,"y":0,"prompt":"","settings":{"provider":"codex"}},
                    {"id":"second","kind":"image","canvasId":"b","folderId":"box","inputs":[],"x":0,"y":0,
                     "prompt":"","settings":{"provider":"codex"}}]});
            finish(delete, json!({"project":scene}), cx);
            panel.update(cx, |p, cx| {
                p.locate_node("first", cx);
                assert_eq!(p.page_assets().map(|(_, a)| id(a)).collect::<Vec<_>>(), ["one", "both"]);
                p.fit_nodes();
                p.zoom_board(0.7);
                let scale = p.board.camera.scale;
                p.choose_canvas("b", cx);
                assert_eq!(p.visible_items().map(|(_, n)| id(n)).collect::<Vec<_>>(), ["box"]);
                assert_eq!(p.node_list().map(id).collect::<Vec<_>>(), ["second"]);
                p.locate_node("second", cx);
                assert_eq!(p.board.folder, "box");
                assert_eq!(p.asset_folder().as_deref(), Some("canvas:b"));
                assert_eq!(p.page_assets().map(|(_, a)| id(a)).collect::<Vec<_>>(), ["both"]);
                p.fit_nodes();
                p.choose_canvas("default", cx);
                assert_eq!(p.board.camera.scale, scale);
                assert_eq!(p.selected, "first");
                assert_eq!(p.visible_items().count(), 1);
                p.choose_canvas("b", cx);
                assert_eq!((&*p.board.folder, &*p.selected), ("box", "second"));
                p.add_node("image", cx);
            });
            let added = take("nodes.edit");
            let item = &added.params["args"]["edits"][0];
            assert_eq!(item["canvasId"], "b");
            assert_eq!(item["folderId"], "box");
            finish(added, json!({"project":scene}), cx);
            panel.update(cx, |p, cx| p.locate_node("first", cx));
            assert_eq!(panel.read(cx).board.canvas, "default");
            assert!(requests.borrow().is_empty());

            let click = |b: Bounds<Pixels>, cx: &mut App| { drag(b.center(), b.center(), false, cx); draw(cx); };
            let before = draw(cx)[0];
            click(before, cx);
            let start = before.origin + point(px(5.), px(5.));
            let shift = point(px(28.), px(22.));
            drag(start, start + shift, true, cx);
            assert!(requests.borrow().is_empty());
            assert_eq!(draw(cx)[0], before);
            drag(start, start + shift, false, cx);
            let resize = take("nodes.edit");
            let edit = &resize.params["args"]["edits"][0];
            assert_eq!(edit["id"], "first");
            assert_eq!(edit["op"], "move");
            let resized = draw(cx)[0];
            assert!((resized.left() - before.left() - shift.x).abs() < px(1.));
            assert!((resized.top() - before.top() - shift.y).abs() < px(1.));
            assert!((resized.right() - before.right()).abs() < px(1.));
            assert!((resized.bottom() - before.bottom()).abs() < px(1.));
            let mut scene = scene;
            for k in ["x", "y", "width", "height"] { scene["nodes"][0][k] = edit[k].clone(); }
            scene["assets"] = json!([
                {"id":"left","kind":"image","name":"初版","jobId":"legacy"},
                {"id":"mid","kind":"image","name":"定稿 2"},
                {"id":"right","kind":"image","name":"定稿 1"}
            ]);
            scene["jobs"] = json!([
                {"id":"legacy","nodeId":"first","status":"done","createdAt":10,"input":{"kind":"image","prompt":"旧稿"}},
                {"id":"pair","nodeId":"first","status":"done","createdAt":20,"outputId":"right","outputIds":["right","mid"],
                    "input":{"kind":"image","prompt":"海","provider":"codex","model":"demo"}},
                {"id":"other","nodeId":"second","status":"done","createdAt":30,"outputId":"mid"},
                {"id":"rejected","nodeId":"first","status":"failed","createdAt":40,"outputId":"left"}
            ]);
            finish(resize, json!({"project":scene,"nodeOutputs":{"first":"right"}}), cx);
            assert_eq!(draw(cx)[0], resized);
            let rect = panel.read(cx).board.rect.get();
            let at = rect.origin + point(px(10.), px(10.));
            pan(at, at - point(px(w), px(0.)), cx);
            assert!(draw(cx).is_empty());
            key("f", cx);
            let focused = draw(cx)[0];
            assert!((focused.center().x - rect.center().x).abs() < px(1.));
            assert!(focused.bottom() < editor_bounds(cx).top() && focused.top() >= rect.top());
            assert!(requests.borrow().is_empty());
            let tool = |i: usize, cx: &mut App| {
                draw(cx);
                // Take the row from the first toolbar action. Focus styling can inset the trigger's glass.
                let tools = cx.global::<Faces>().tools.take();
                let at = if i == 0 { point(px(26.), tools[5].center().y) }
                    else { tools[5..].iter().find(|b| b.left() > px(40.)).unwrap().center() };
                drag(at, at, false, cx);
                draw(cx);
            };
            let button = |i: usize, cx: &mut App| {
                let b = cx.global::<Faces>().buttons.borrow()[i];
                click(b, cx);
            };
            // Open the selected node's own takes. A selection only previews; only pinning writes.
            let history = point(focused.right() - px(49.), focused.top() + px(47.));
            drag(history, history, false, cx);
            draw(cx);
            assert!(panel.read(cx).board.history.is_some());
            assert_eq!(cx.global::<Faces>().buttons.borrow().len(), 3, "close, job and delete; newest take is already the output");
            key("down", cx);
            draw(cx);
            assert!(requests.borrow().is_empty());
            assert_eq!(cx.global::<Faces>().buttons.borrow().len(), 4);
            button(3, cx);
            let pin = take("nodes.edit");
            assert_eq!(pin.params["args"]["edits"], json!([{"op":"set","id":"first","assetId":"mid"}]));
            assert!(panel.read(cx).board.history.is_none());
            scene["nodes"][0]["assetId"] = json!("mid");
            finish(pin, json!({"project":scene,"nodeOutputs":{"first":"mid"}}), cx);
            draw(cx);
            button(0, cx); // History is available while the node has a fixed output.
            assert!(panel.read(cx).board.history.is_some());
            let row = cx.global::<Faces>().canvases.borrow()[1];
            click(row, cx);
            assert_eq!(cx.global::<Faces>().buttons.borrow().len(), 3);
            button(2, cx);
            assert_eq!(panel.read(cx).form["deleteHistory"]["assetId"], "mid");
            assert!(requests.borrow().is_empty());
            key("escape", cx);
            draw(cx);
            assert!(panel.read(cx).board.history.is_none());
            assert_eq!(panel.read(cx).selected, "first");
            assert!(requests.borrow().is_empty());

            let enter = |field: &str, text, cx: &mut App| {
                win.update(cx, |_, window, cx| {
                    let input = panel.read(cx).fields[field].clone();
                    assert!(input.focus_handle(cx).is_focused(window));
                    input.update(cx, |s, cx| s.replace_text_in_range(None, text, window, cx));
                    window.refresh(); window.draw(cx).clear(cx);
                    window.dispatch_event(PlatformInput::KeyDown(KeyDownEvent {
                        keystroke: Keystroke::parse("enter").unwrap(), is_held: false, prefer_character_input: false,
                    }), cx);
                }).unwrap();
                draw(cx);
            };
            tool(0, cx);
            assert_eq!(cx.global::<Faces>().canvases.borrow().len(), 2);
            tool(0, cx);
            assert!(!panel.read(cx).video.browsing());
            tool(0, cx);
            enter("video-catalog-search", "副本", cx);
            assert_eq!(panel.read(cx).board.canvas, "b");
            assert!(requests.borrow().is_empty());
            tool(0, cx);
            let card = cx.global::<Faces>().canvases.borrow()[0];
            click(card, cx);
            assert_eq!(panel.read(cx).board.canvas, "default");
            tool(1, cx);
            enter("canvas-name", "剪影", cx);
            let create = take("nodes.edit");
            let add = create.params["args"]["edits"][0].clone();
            assert_eq!(add["op"], "canvas.add");
            assert_eq!(add["name"], "剪影");
            let mut updated = scene.clone();
            updated["nodeCanvases"].as_array_mut().unwrap().push(add.clone());
            finish(create, json!({"project":updated}), cx);
            assert_eq!(panel.read(cx).board.canvas, id(&add));
            assert_eq!(panel.read(cx).visible_items().count(), 0);
            tool(0, cx);
            button(1, cx); // New, then Manage on the first card.
            enter("canvas-name", "日出", cx);
            let rename = take("nodes.edit");
            assert_eq!(rename.params["args"]["edits"][0], json!({"op":"canvas.rename","id":"default","name":"日出"}));
            updated["nodeCanvases"][0]["name"] = json!("日出");
            finish(rename, json!({"project":updated}), cx);
            tool(0, cx);
            button(1, cx);
            button(1, cx);
            enter("canvas-name", "黄昏", cx);
            let duplicate = take("nodes.edit");
            assert_eq!(duplicate.params["args"]["edits"][0]["from"], "default");
            finish(duplicate, json!({"error":"复制未完成"}), cx);
            assert_eq!(panel.read(cx).board.canvas, id(&add));
            tool(0, cx);
            button(1, cx);
            button(2, cx);
            assert!(requests.borrow().is_empty());
            button(1, cx);
            let delete = take("nodes.edit");
            assert_eq!(delete.params["args"]["edits"][0], json!({"op":"canvas.remove","id":"default"}));
        }
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}
