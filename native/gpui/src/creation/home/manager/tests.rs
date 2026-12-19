use super::*;
use crate::system::file_picker::{LocalFilePicker, Mode};
use gpui::{AnyWindowHandle, Bounds, KeyDownEvent, Keystroke, MouseButton, MouseUpEvent, Pixels, PlatformInput,
    WindowBounds, WindowOptions, bounds, canvas, point, size};
use std::cell::RefCell;

#[derive(Default, Clone, Debug)]
struct Faces {
    actions: Vec<Bounds<Pixels>>,
    home: Vec<Bounds<Pixels>>,
    plate: Option<Bounds<Pixels>>,
    options: Vec<Bounds<Pixels>>,
}
#[derive(Default)]
struct Capture(RefCell<Faces>);
impl gpui::Global for Capture {}

fn face(record: fn(&mut Faces, Bounds<Pixels>)) -> AnyElement {
    canvas(move |b, _, cx| record(&mut cx.global::<Capture>().0.borrow_mut(), b), |_, _, _, _| ())
        .absolute().inset_0().size_full().into_any_element()
}

#[test]
fn floating_cards_keep_home_in_place_and_route_open_and_manage_separately() {
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        cx.bind_keys(crate::glass_window::workspace_tab_bindings());
        cx.set_global(Capture::default());
        cx.set_global(style::PanelGlass {
            regular: |_, _| face(|f, b| f.actions.push(b)),
            selection: |r, _| if r == 15. { face(|f, b| f.home.push(b)) } else { face(|f, b| f.actions.push(b)) },
            picker: |_, _, _| Some(style::PickerGlass {
                plate: face(|f, b| f.plate = Some(b)),
                option: Rc::new(|_, _| face(|f, b| f.options.push(b))),
            }),
            menu: |_, _, _| None, menu_item: |_, _| div().into_any_element(),
        });
        for (width, height, count) in [(1220., 820., 26), (430., 520., 14), (430., 610., 1)] {
            let panel = cx.new(|_| {
                let mut p = CreationPanel::new(Default::default());
                p.wire.set_scope(BusinessScope { target: None, epoch: 1, selection: 1, active: true });
                p.enabled = true;
                p.settings = json!({"installed":true,"enabled":true,"recentLimit":16});
                let entries: Vec<_> = (1..=count).map(|i| json!({"id":format!("p{i}"),"name":"同名工程",
                    "openedAt":i, "file":format!("/film/{i}/project.oneironproj")})).collect();
                p.data = json!({"entries":entries,"recent":[{"projectId":"p1","kind":"video","id":"film","name":"短片"}]});
                p
            });
            let win = cx.open_window(WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds(Default::default(), size(px(width), px(height))))),
                ..Default::default()
            }, |window, cx| cx.new(|cx| gpui_base::Root::new(panel.clone(), window, cx))).unwrap();
            let win = AnyWindowHandle::from(win);
            let requests = Rc::new(RefCell::new(Vec::new()));
            let sink = requests.clone();
            let _sub = cx.subscribe(&panel, move |_, r: &BusinessRequest, _| sink.borrow_mut().push(r.clone()));
            let reply = |op: &str, payload: Value, cx: &mut App| {
                let req = requests.borrow_mut().pop().unwrap();
                assert_eq!(req.params["operation"], op);
                assert!(requests.borrow().is_empty());
                panel.update(cx, |p, cx| p.receive(&Response { connection_epoch: 1, ticket: req.ticket,
                    id: req.ticket, method: req.method, result: Ok(json!({"payload":payload})) }, cx));
                req.params["args"].clone()
            };
            let draw = |cx: &mut App| win.update(cx, |_, window, cx| {
                *cx.global::<Capture>().0.borrow_mut() = Faces::default();
                window.refresh();
                window.draw(cx).clear(cx);
                cx.global::<Capture>().0.borrow().clone()
            }).unwrap();
            let click = |position, cx: &mut App| win.update(cx, |_, window, cx| {
                let button = MouseButton::Left;
                window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent { button, position, click_count: 1, ..Default::default() }), cx);
                window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent { button, position, click_count: 1, ..Default::default() }), cx);
            }).unwrap();
            let key = |key, cx: &mut App| win.update(cx, |_, window, cx| {
                window.dispatch_event(PlatformInput::KeyDown(KeyDownEvent { keystroke: Keystroke::parse(key).unwrap(),
                    is_held: false, prefer_character_input: false }), cx);
            }).unwrap();
            let home = draw(cx);
            assert!(home.plate.is_none());
            let open = home.actions[1].center();
            if count == 1 {
                let picker = Rc::new(RefCell::new(LocalFilePicker::default()));
                cx.set_global(crate::system::file_picker::WindowPicker(picker.clone()));
                click(home.actions[2].center(), cx);
                let create = draw(cx);
                assert_eq!(panel.read(cx).form["homeAction"], "create");
                let directory = panel.read(cx).fields["homeDir"].clone();
                click(create.options[1].center(), cx);
                assert!(matches!(picker.borrow().pending(), Some((_, Mode::Directory))));
                assert!(draw(cx).plate.is_none());
                picker.borrow_mut().begin_close();
                assert!(draw(cx).plate.is_some());
                assert_eq!(directory, panel.read(cx).fields["homeDir"]);
                key("escape", cx);
                assert!(draw(cx).plate.is_none() && requests.borrow().is_empty());
            }
            click(open, cx);
            let grid = draw(cx);
            let plate = grid.plate.expect("floating project library");
            assert_eq!(home.home, grid.home);
            assert!(plate.left() >= px(12.) && plate.right() <= px(width - 12.) && plate.bottom() <= px(height - 12.), "{grid:?}");
            let cards = |f: &Faces| f.options.iter().copied().filter(|b| b.size.height > px(100.)).collect::<Vec<_>>();
            let tiles = cards(&grid);
            assert_eq!(tiles.len(), if width > 1000. { 8 } else { count.min(2) }, "{grid:?}");
            assert!(tiles.iter().all(|b| b.size.width == b.size.height && b.size.width <= px(245.)));
            if width > 1000. { assert!(tiles[1].left() > tiles[0].right() && tiles[1].top() == tiles[0].top()); }
            else { assert!((tiles[0].center().x - plate.center().x).abs() <= px(1.)); }
            let manage = grid.options.iter().find(|b| b.size.height == px(30.) && tiles[0].contains(&b.center())).unwrap();
            click(manage.center(), cx);
            let detail = draw(cx);
            assert!(detail.plate.is_some() && cards(&detail).is_empty());
            assert_eq!(panel.read(cx).form["homeProject"], format!("p{count}"));
            assert!(requests.borrow().is_empty());
            key("escape", cx);
            assert_eq!(cards(&draw(cx)), tiles);
            if width > 1000. {
                let search_focused = |cx: &mut App| win.update(cx, |_, window, cx| {
                    panel.read(cx).fields[SEARCH].focus_handle(cx).is_focused(window)
                }).unwrap();
                assert!(search_focused(cx));
                key("shift-tab", cx);
                assert!(!search_focused(cx));
                key("tab", cx);
                assert!(search_focused(cx));
                for _ in 0..24 { key("tab", cx); }
                key("escape", cx);
                assert!(draw(cx).plate.is_none());
                click(open, cx);
                draw(cx);
                let film = home.home[0];
                click(point(film.left() + px(8.), film.center().y), cx);
            } else { click(point(px(4.), px(4.)), cx); }
            assert!(draw(cx).plate.is_none() && requests.borrow().is_empty());
            click(open, cx);
            let tile = cards(&draw(cx))[0];
            if count == 1 { click(tile.center(), cx); }
            else {
                if width > 1000. {
                    click(manage.center(), cx);
                    let detail = draw(cx);
                    click(detail.options[2].center(), cx);
                    let project = json!({"id":"p26","name":"同名工程","revision":12});
                    assert_eq!(reply("open", json!({"project":project}), cx)["projectId"], "p26");
                    let edit = draw(cx);
                    let input = panel.read(cx).fields["homeName"].clone();
                    win.update(cx, |_, window, cx| {
                        assert!(input.focus_handle(cx).is_focused(window));
                        input.update(cx, |s, cx| s.set_value("雨停了", window, cx));
                    }).unwrap();
                    let args = json!({"projectId":"p26","revision":12,"name":"雨停了"});
                    click(edit.options.last().unwrap().center(), cx);
                    assert_eq!(reply("rename", json!({"error":"暂时无法保存"}), cx), args);
                    let retry = draw(cx);
                    assert_eq!(panel.read(cx).value("homeName", cx), "雨停了");
                    click(retry.options.last().unwrap().center(), cx);
                    assert_eq!(reply("rename", json!({"project":{"id":"p26","revision":13,"name":"雨停了"}}), cx), args);
                    assert_eq!(cards(&draw(cx)), tiles);
                    click(manage.center(), cx);
                    let detail = draw(cx);
                    click(detail.options[6].center(), cx);
                    let plan = json!({"projectId":"p26","revision":13,"file":"/film/26/project.oneironproj","videos":2,"assets":3});
                    assert_eq!(reply("deletePreview", json!({"deletion":plan}), cx)["projectId"], "p26");
                    let confirm = draw(cx);
                    assert!(requests.borrow().is_empty());
                    click(confirm.options.last().unwrap().center(), cx);
                    let mut entries = panel.read(cx).data["entries"].clone();
                    entries.as_array_mut().unwrap().retain(|e| e["id"] != "p26");
                    assert_eq!(reply("deleteProject", json!({"deletedProject":"p26","entries":entries,"recent":[]}), cx), plan);
                    assert!(!panel.read(cx).has_project());
                    draw(cx);
                }
                win.update(cx, |_, window, cx| {
                    let search = panel.read(cx).fields[SEARCH].clone();
                    assert!(search.focus_handle(cx).is_focused(window));
                    search.update(cx, |s, cx| s.replace_and_mark_text_in_range(None, "/film/3/", None, window, cx));
                }).unwrap();
                draw(cx);
                key("enter", cx);
                assert!(requests.borrow().is_empty());
                win.update(cx, |_, window, cx| {
                    panel.read(cx).fields[SEARCH].clone().update(cx, |s, cx| s.replace_text_in_range(None, "/film/3/", window, cx));
                }).unwrap();
                let filtered = draw(cx);
                assert_eq!(cards(&filtered).len(), 1);
                assert_eq!(filtered.plate, grid.plate);
                key("enter", cx);
            }
            let sent = requests.borrow();
            assert_eq!(sent.len(), 1);
            assert_eq!(sent[0].params["operation"], "open");
            assert_eq!(sent[0].params["args"]["projectId"], if count == 1 { "p1" } else { "p3" });
        }
        cx.to_async().spawn(async |cx| cx.update(|cx| cx.quit())).detach();
    });
}
