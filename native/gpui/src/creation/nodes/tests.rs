#![cfg(target_os = "linux")]
use super::*;
use gpui::{AnyWindowHandle, KeyDownEvent, Keystroke, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    PlatformInput, ScrollDelta, ScrollEvent, WindowBounds, WindowOptions, bounds, size};
use std::cell::RefCell;

#[derive(Default)]
struct Faces { cards: RefCell<Vec<Bounds<Pixels>>>, buttons: RefCell<Vec<Bounds<Pixels>>> }
impl gpui::Global for Faces {}

#[test]
fn canvas_tracks_real_plates_pins_and_committed_prompts() {
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        cx.set_global(Faces::default());
        cx.set_global(style::PanelGlass {
            regular: |_, _| div().absolute().into_any_element(),
            selection: |_, _| canvas(|b, _, cx| cx.global::<Faces>().cards.borrow_mut().push(b), |_, _, _, _| ())
                .absolute().inset_0().size_full().into_any_element(),
            picker: |_, _, _| Some(style::PickerGlass {
                plate: div().absolute().into_any_element(),
                option: Rc::new(|r, _| canvas(move |b, _, cx| {
                    if r == 19. { cx.global::<Faces>().buttons.borrow_mut().push(b); }
                }, |_, _, _, _| ()).absolute().inset_0().size_full().into_any_element()),
            }),
            menu: |_, _, _| None, menu_item: |_, _| div().absolute().into_any_element(),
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
                        {"id":"v","kind":"video","x":290,"y":0,"inputs":[],"prompt":"","settings":{"provider":"evolink"}},
                        {"id":"a","kind":"audio","x":580,"y":0,"inputs":[],"prompt":"","settings":{"provider":"local","mode":"music"}}
                    ]},"videoModels":{"evolink":{"models":[]}}});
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
                cx.global::<Faces>().cards.borrow_mut().clear();
                cx.global::<Faces>().buttons.borrow_mut().clear();
                window.refresh(); window.draw(cx).clear(cx);
                let viewport = panel.read(cx).board.rect.get();
                cx.global::<Faces>().cards.take().into_iter().filter(|b| viewport.contains(&b.center())).collect::<Vec<_>>()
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
            let drag = |from, to, cancel: bool, cx: &mut App| win.update(cx, |_, window, cx| {
                window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent {
                    button: MouseButton::Left, position: from, click_count: 1, ..Default::default()
                }), cx);
                if from != to {
                    window.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent {
                        position: to, pressed_button: Some(MouseButton::Left), ..Default::default()
                    }), cx);
                }
                if panel.read(cx).board.waiting_for_save() {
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
                    button: MouseButton::Left, position: to, click_count: 1, ..Default::default()
                }), cx);
            }).unwrap();
            draw(cx);
            let cards = draw(cx);
            let rect = panel.read(cx).board.rect.get();
            assert!(rect.size.height >= px(340.) && rect.right() <= px(w), "{rect:?}");
            assert_eq!(cards.len(), 3, "{rect:?} {cards:?}");
            assert!(cards.iter().all(|b| rect.contains(&b.center())), "{rect:?} {cards:?}");
            let out = point(cards[0].right(), cards[0].center().y);
            let input = point(cards[1].left(), cards[1].center().y);
            drag(out, input, true, cx);
            assert!(requests.borrow().is_empty());
            draw(cx);
            drag(out, input, false, cx);
            let link = take("nodes.edit");
            assert_eq!(link.params["args"]["edits"], json!([{"op":"connect", "from":"i", "id":"v"}]));
            let mut project = panel.read(cx).data["project"].clone();
            project["nodes"][1]["inputs"] = json!(["i"]);
            project["revision"] = json!(2);
            finish(link, json!({"project":project}), cx);
            draw(cx);
            assert_eq!(panel.read(cx).selected, "v");
            let center = cards[0].center();
            drag(center, center, false, cx);
            draw(cx);
            assert_eq!(panel.read(cx).selected, "i");
            let editor = panel.read(cx).bodies["node:i"].clone();
            let type_text = |s, cx: &mut App| win.update(cx, |_, window, cx| {
                editor.update(cx, |input, cx| input.replace_text_in_range(None, s, window, cx));
            }).unwrap();
            type_text("雨", cx);
            let k = panel.read(cx).board.camera.scale;
            drag(center, center + point(px(20. * k), px(32. * k)), false, cx);
            let req = take("nodes.edit");
            let edits = &req.params["args"]["edits"];
            assert_eq!(edits[0], json!({"op":"set","id":"i","prompt":"雨"}));
            assert_eq!(edits[1]["op"], "move");
            assert!((edits[1]["x"].as_f64().unwrap() - 20.).abs() < 0.01);
            type_text("过天晴", cx);
            project["revision"] = json!(3);
            project["nodes"][0]["prompt"] = json!("雨");
            project["nodes"][0]["x"] = json!(20);
            project["nodes"][0]["y"] = json!(32);
            finish(req, json!({"project":project}), cx);
            win.update(cx, |_, window, cx| panel.update(cx, |p, cx| p.open_review(window, cx))).unwrap();
            let save = take("nodes.edit");
            assert_eq!(save.params["args"]["edits"][0]["prompt"], "雨过天晴");
            project["revision"] = json!(4);
            project["nodes"][0]["prompt"] = json!("雨过天晴");
            finish(save, json!({"project":project}), cx);
            let preview = take("generate.preview");
            let args = preview.params["args"].clone();
            assert_eq!(args, json!({"projectId":"project","revision":4,"nodeId":"i","provider":"codex"}));
            finish(preview, json!({"generationPreview":{"input":{"kind":"image","provider":"codex","prompt":"雨过天晴","assetIds":[]}}}), cx);
            draw(cx);
            let buttons = cx.global::<Faces>().buttons.take();
            assert_eq!(buttons.len(), 2);
            drag(buttons[1].center(), buttons[1].center(), false, cx);
            let confirm = take("generate.confirm");
            assert_eq!(confirm.params["args"], args);
            finish(confirm, json!({"project":project}), cx);
            let first = draw(cx).pop().unwrap();
            win.update(cx, |_, window, cx| {
                window.dispatch_event(PlatformInput::Scroll(ScrollEvent {
                    position: first.center(), delta: ScrollDelta::Pixels(point(px(0.), px(60.))), ..Default::default()
                }), cx);
            }).unwrap();
            let zoomed = draw(cx).pop().unwrap();
            assert!(zoomed.size.width > first.size.width, "{rect:?}: {first:?} -> {zoomed:?}");
            assert!((zoomed.center().x - first.center().x).abs() < px(2.));
            let empty = rect.origin + point(px(20.), px(20.));
            drag(empty, empty + point(px(12.), px(17.)), false, cx);
            let panned = draw(cx).pop().unwrap();
            assert!((panned.left() - zoomed.left() - px(12.)).abs() < px(2.));
            assert!(requests.borrow().is_empty());
            panel.update(cx, |p, cx| p.add_node("audio", cx));
            let add = take("nodes.edit");
            assert_eq!(add.params["args"]["edits"][0]["kind"], "audio");
        }
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}
