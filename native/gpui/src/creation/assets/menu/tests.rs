use super::*;
use crate::controls::content_glass::{self, Frame, SurfaceLevel};
use pion_raytrace_lab::ui_material::{UiLightShape, corner_light_plane};
use gpui::{AnyWindowHandle, Bounds, Keystroke, MouseButton, MouseUpEvent, PlatformInput, WindowBounds, WindowOptions, bounds};
use std::cell::RefCell;

#[derive(Default)]
struct Faces {
    menu: Cell<Option<Bounds<Pixels>>>,
    buttons: RefCell<Vec<Bounds<Pixels>>>,
    folders: RefCell<Vec<Bounds<Pixels>>>,
}
impl gpui::Global for Faces {}

#[test]
fn right_click_and_f2_edit_the_hit_card_and_keep_the_batch() {
    struct Host(Entity<CreationPanel>, Frame);
    impl Render for Host {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let inner = content_glass::collect(self.0.clone(), self.1.clone(), true);
            if self.0.read(cx).form["testDrop"] != true { return inner.into_any_element(); }
            self.0.update(cx, |p, cx| {
                let field = p.body_input("image.prompt", "", window, cx);
                let outer = p.asset_destination(div().absolute().top(px(8.)).left(px(20.)).w(px(400.)).child(field), "image".into(), cx);
                div().relative().size_full().child(inner).child(outer).into_any_element()
            })
        }
    }
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        let frame = Frame::default();
        frame.borrow_mut().lighting = true;
        cx.set_global(Faces::default());
        cx.set_global(style::PanelGlass {
            regular: |_, _| div().absolute().into_any_element(),
            // Force a tilted card even on the inactive headless platform.
            // Only collect asset faces; toolbar buttons share their Frost material.
            selection: |radius, _| if radius == 15. {
                content_glass::selection_card(radius, 1., false).into_any_element()
            } else if radius == 12. {
                canvas(|b, _, cx| cx.global::<Faces>().folders.borrow_mut().push(b), |_, _, _, _| ())
                    .absolute().inset_0().size_full().into_any_element()
            } else { div().absolute().into_any_element() },
            picker: |_, _, _| Some(style::PickerGlass {
                plate: div().absolute().into_any_element(),
                option: Rc::new(|_, _| canvas(|b, _, cx| cx.global::<Faces>().buttons.borrow_mut().push(b), |_, _, _, _| ())
                    .absolute().inset_0().size_full().into_any_element()),
            }),
            menu: |_, _, _| Some(canvas(|b, _, cx| cx.global::<Faces>().menu.set(Some(b)), |_, _, _, _| ())
                .absolute().inset_0().size_full().into_any_element()),
            menu_item: |_, _| div().absolute().into_any_element(),
        });
        let mut view = None;
        let win = cx.open_window(WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds(Point::default(), size(px(1080.), px(880.))))),
            ..Default::default()
        }, |window, cx| {
            let panel = cx.new(|_| {
                let mut p = CreationPanel::new(Default::default());
                p.wire.set_scope(BusinessScope { target: None, epoch: 1, selection: 1, active: true });
                p.enabled = true;
                p.settings = json!({"installed":true,"enabled":true});
                p.page = CreationPage::Assets;
                p.data = json!({"assetFolders":[{"id":"image","name":"图像/素材"},{"id":"video:a","name":"视频/海/素材"}],
                    "assetDirectories":{"image":"assets/图像/素材","video:a":"assets/视频/海/素材"},
                    "assetTree":[{"id":"group:image","name":"图像","parent":"","group":true,"destination":"image"},
                        {"id":"video:","name":"视频","parent":"","group":true},
                        {"id":"group:video:a","name":"海","parent":"video:","group":true,"destination":"video:a"},
                        {"id":"video:a","name":"素材","parent":"group:video:a","group":false},
                        {"id":"outputs:video:a","name":"输出","parent":"group:video:a","group":true}],
                    "project":{"id":"p","name":"海","revision":3,"assets":[
                    {"id":"sky","name":"天空.png","kind":"image","path":"assets/a.png"},
                    {"id":"sea","name":"旧显示名","kind":"image","path":"assets/海浪.01.png"},
                    {"id":"music","name":"主题曲","kind":"audio","path":"assets/c.wav"}
                ]}});
                p.data["project"]["assets"].as_array_mut().unwrap().extend((0..16)
                    .map(|i| json!({"id":format!("extra-{i}"), "name":"远景", "kind":"image"})));
                p.form["assetIds"] = json!({"sky":true,"sea":true});
                p
            });
            view = Some(panel.clone());
            let host = cx.new(|_| Host(panel, frame.clone()));
            cx.new(|cx| gpui_base::Root::new(host, window, cx))
        }).unwrap();
        let win = AnyWindowHandle::from(win);
        let panel = view.unwrap();
        let requests = Rc::new(RefCell::new(Vec::new()));
        let sink = requests.clone();
        let _sub = cx.subscribe(&panel, move |_, req: &BusinessRequest, _| sink.borrow_mut().push(req.clone()));
        let finish = |op: &str, expected: Value, payload: Value, cx: &mut App| {
            let req = requests.borrow_mut().pop().unwrap_or_else(|| panic!("missing {op}"));
            assert!(requests.borrow().is_empty());
            assert_eq!(req.params["operation"], op);
            assert_eq!(req.params["args"], expected);
            panel.update(cx, |p, cx| p.receive(&Response {
                connection_epoch: 1, ticket: req.ticket, id: req.ticket, method: req.method, result: Ok(json!({"payload":payload}))
            }, cx));
        };
        let draw = |cx: &mut App| win.update(cx, |_, window, cx| {
            let faces = cx.global::<Faces>();
            faces.buttons.borrow_mut().clear();
            faces.folders.borrow_mut().clear();
            faces.menu.set(None);
            window.refresh();
            window.draw(cx).clear(cx);
        }).unwrap();
        let click = |button, position, cx: &mut App| win.update(cx, |_, window, cx| {
            window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent { button, position, click_count: 1, ..Default::default() }), cx);
            window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent { button, position, click_count: 1, ..Default::default() }), cx);
        }).unwrap();
        let key = |key, cx: &mut App| win.update(cx, |_, window, cx| {
            window.dispatch_event(PlatformInput::KeyDown(KeyDownEvent {
                keystroke: Keystroke::parse(key).unwrap(), is_held: false, prefer_character_input: false,
            }), cx);
        }).unwrap();
        let card = |i: usize| content_glass::visible_bounds(frame.borrow().surfaces[i].0).unwrap();
        let menu = |i: usize, cx: &mut App| {
            draw(cx);
            let at = card(i).center();
            click(MouseButton::Right, at, cx);
            draw(cx);
            assert!(requests.borrow().is_empty());
            let rect = cx.global::<Faces>().menu.get().unwrap();
            assert!(rect.bottom() <= px(880.) && rect.size.height >= px(300.), "{rect:?}");
            rect
        };
        let choose = |rect: Bounds<Pixels>, index: i32, cx: &mut App| {
            let base = if index < 0 { rect.bottom() + px(14.) } else { rect.top() + px(58.) };
            click(MouseButton::Left, point(rect.center().x, base + px(index as f32 * 40.)), cx);
            draw(cx);
        };
        let type_text = |text, cx: &mut App| win.update(cx, |_, window, cx| {
            let input = panel.read(cx).fields[QUICK].clone();
            input.update(cx, |s, cx| s.replace_text_in_range(None, text, window, cx));
        }).unwrap();

        draw(cx);
        let sky = card(0);
        let sea = card(1);
        let audio = card(2);
        let play = point(audio.right() - px(30.), audio.top() + px(22.));
        click(MouseButton::Left, play, cx);
        assert_eq!(panel.read(cx).audition.id.as_deref(), Some("music"));
        assert_eq!(panel.read(cx).form["assetIds"], json!({"sky":true,"sea":true}));
        click(MouseButton::Left, play, cx);
        assert!(panel.read(cx).audition.id.is_none());
        {
            let frame = frame.borrow();
            assert!(frame.poses[0].1.lifted());
            assert_eq!(frame.lights.len(), 8);
            let plane = corner_light_plane(SurfaceLevel::Raised.depth().unwrap(), 880.);
            for (face, lamps) in [sky, sea].into_iter().zip(frame.lights.chunks_exact(4)) {
                let expected = crate::controls::orange_corner_lights(face, px(9.), face, size(px(1080.), px(880.)), 0, 1.);
                for (lamp, corner) in lamps.iter().zip(expected) {
                    assert_eq!((lamp.center, lamp.color, lamp.power), (corner.center, corner.color, corner.power));
                    assert!(matches!(lamp.shape, UiLightShape::MountedSegment { plane_z, .. } if plane_z == plane));
                }
            }
        }
        let wheel = |position, delta, modifiers, cx: &mut App| {
            win.update(cx, |_, window, cx| {
                window.dispatch_event(PlatformInput::Scroll(ScrollEvent { position, delta, modifiers, ..Default::default() }), cx);
            }).unwrap();
            draw(cx);
        };
        let ctrl = gpui::Modifiers::control();
        let larger = ScrollDelta::Lines(point(0., 1.));
        let grid = |cx: &App| panel.read(cx).asset_grid.measured.unwrap().0;
        let before = grid(cx);
        let position = point(before.bounds(7).center().x, px(440.));
        panel.read(cx).scroll.set_offset(point(px(0.), position.y - before.bounds(7).center().y));
        draw(cx);
        wheel(position, larger, ctrl, cx);
        let enlarged = grid(cx);
        assert!(enlarged.columns < before.columns && enlarged.bounds(0).size.width > before.bounds(0).size.width);
        assert!((enlarged.bounds(7).center().y - position.y).abs() <= px(1.));
        let half = ScrollDelta::Pixels(point(px(0.), px(-16.)));
        wheel(position, half, ctrl, cx);
        assert_eq!(grid(cx).columns, enlarged.columns);
        wheel(position, half, ctrl, cx);
        assert_eq!(grid(cx).bounds(0).size, before.bounds(0).size);
        let prior = panel.read(cx).scroll.offset().y;
        wheel(position, half, Default::default(), cx);
        assert!(panel.read(cx).scroll.offset().y < prior);
        assert_eq!(grid(cx).bounds(0).size, before.bounds(0).size);
        assert_eq!(panel.read(cx).selected_assets(), ["sky", "sea"]);

        panel.read(cx).scroll.set_offset(Point::default());
        draw(cx);
        let smaller = ScrollDelta::Lines(point(0., -1.));
        wheel(sky.center(), smaller, ctrl, cx);
        let small = card(0);
        assert!(small.size.width < sky.size.width && grid(cx).columns > before.columns);
        wheel(small.center(), smaller, ctrl, cx);
        let smallest = card(0);
        assert!(smallest.size.width < small.size.width);
        assert_eq!(frame.borrow().lights.len(), 8);
        wheel(smallest.center(), smaller, ctrl, cx);
        assert_eq!(card(0), smallest);
        wheel(smallest.center(), larger, ctrl, cx);
        assert_eq!(card(0).size, small.size);
        wheel(card(0).center(), larger, ctrl, cx);
        assert_eq!(grid(cx).bounds(0).size, before.bounds(0).size);

        panel.read(cx).scroll.set_offset(point(px(0.), -sky.top() - px(40.)));
        draw(cx);
        assert_eq!(frame.borrow().lights.len(), 4, "only the two bottom corners of each selected asset remain");
        panel.read(cx).scroll.set_offset(Point::default());
        draw(cx);
        click(MouseButton::Left, sky.center(), cx);
        draw(cx);
        assert_eq!(panel.read(cx).selected_assets(), ["sea"]);
        assert_eq!(frame.borrow().lights.len(), 4);
        click(MouseButton::Left, card(0).center(), cx);
        frame.borrow_mut().lighting = false;
        draw(cx);
        assert!(frame.borrow().lights.is_empty());
        frame.borrow_mut().lighting = true;

        let blank_menu = |at, cx: &mut App| {
            click(MouseButton::Right, at, cx);
            draw(cx);
            assert!(panel.read(cx).asset_menu.as_ref().unwrap().target.is_none());
            cx.global::<Faces>().menu.get().unwrap()
        };
        let gap = point((sky.right() + sea.left()) * 0.5, sky.center().y);
        blank_menu(gap, cx);
        key("f2", cx);
        assert!(!panel.read(cx).fields.contains_key(QUICK));
        key("escape", cx);
        assert!(panel.read(cx).asset_menu.is_none());
        assert_eq!(panel.read(cx).selected_assets(), ["sky", "sea"]);

        let rect = menu(1, cx);
        wheel(rect.center(), larger, ctrl, cx);
        assert_eq!(grid(cx).bounds(0).size, before.bounds(0).size);
        assert_eq!(frame.borrow().lights.len(), 8);
        assert!(!panel.read(cx).fields.contains_key("creation-transfer"));
        choose(rect, 0, cx);
        let input = panel.read(cx).fields[QUICK].clone();
        assert_eq!(input.read(cx).selected_text().to_string(), "海浪.01");
        type_text("落日", cx);
        assert_eq!(panel.read(cx).value(QUICK, cx), "落日.png");
        key("escape", cx);
        draw(cx);
        assert!(panel.read(cx).asset_menu.is_none());
        key("f2", cx);
        draw(cx);
        key("enter", cx);
        assert!(panel.read(cx).asset_menu.is_none() && requests.borrow().is_empty());
        draw(cx);
        key("f2", cx);
        draw(cx);
        let input = panel.read(cx).fields[QUICK].clone();
        assert_eq!(input.read(cx).value().as_ref(), "海浪.01.png");
        win.update(cx, |_, window, cx| input.update(cx, |s, cx| {
            s.select_all(window, cx);
            s.replace_text_in_range(None, "  ", window, cx);
        })).unwrap();
        key("enter", cx);
        assert!(requests.borrow().is_empty());
        win.update(cx, |_, window, cx| input.update(cx, |s, cx| {
            s.replace_and_mark_text_in_range(None, "hai", None, window, cx);
        })).unwrap();
        key("enter", cx);
        assert!(requests.borrow().is_empty());
        type_text("海面", cx);
        key("enter", cx);
        let mut project = panel.read(cx).data["project"].clone();
        project["revision"] = json!(4);
        project["assets"][1]["name"] = json!("海面.png");
        project["assets"][1]["path"] = json!("assets/海面.png");
        finish("assets.update", json!({"projectId":"p","revision":3,"ids":["sea"],"name":"海面"}), json!({"project":project}), cx);
        assert!(panel.read(cx).asset_menu.is_none());
        assert_eq!(panel.read(cx).selected_assets(), ["sky", "sea"]);

        choose(menu(1, cx), -4, cx);
        let sub = cx.global::<Faces>().menu.get().unwrap();
        click(MouseButton::Left, point(sub.center().x, sub.top() + px(24.)), cx);
        draw(cx);
        type_text("水面", cx);
        draw(cx);
        let blue = cx.global::<Faces>().buttons.borrow()[5].center();
        click(MouseButton::Left, blue, cx);
        assert_eq!(panel.read(cx).value(COLOR, cx), "#7DB8FF");
        draw(cx);
        let save = cx.global::<Faces>().buttons.borrow().last().unwrap().center();
        click(MouseButton::Left, save, cx);
        finish("assets.update", json!({"projectId":"p","revision":4,"ids":["sky","sea"],"tag":"水面","tagAction":"add","tagColor":"#7DB8FF"}), json!({}), cx);
        panel.update(cx, |p, _| p.data["project"]["assets"][0]["tags"] = json!(["水面"]));
        let rect = menu(0, cx);
        let at = point(rect.center().x, rect.bottom() - px(146.));
        win.update(cx, |_, window, cx| {
            window.dispatch_event(PlatformInput::MouseMove(gpui::MouseMoveEvent { position: at, ..Default::default() }), cx);
        }).unwrap();
        draw(cx);
        panel.update(cx, |p, _| {
            let state = &mut p.asset_menu.as_mut().unwrap().tags;
            assert!(!state.open);
            *state.since.as_mut().unwrap() -= std::time::Duration::from_millis(200);
        });
        draw(cx);
        assert!(panel.read(cx).asset_menu.as_ref().unwrap().tags.open);
        let sub = cx.global::<Faces>().menu.get().unwrap();
        click(MouseButton::Right, point(sub.center().x, sub.top() + px(66.)), cx);
        draw(cx);
        assert_eq!(panel.read(cx).asset_menu.as_ref().unwrap().tags.manage.as_deref(), Some("水面"));
        let actions = cx.global::<Faces>().menu.get().unwrap();
        click(MouseButton::Left, point(actions.center().x, actions.top() + px(66.)), cx);
        draw(cx);
        assert_eq!(panel.read(cx).value(QUICK, cx), "水面");
        type_text("海浪", cx);
        win.update(cx, |_, window, cx| {
            panel.read(cx).fields[COLOR].clone().update(cx, |s, cx| {
                s.set_value("00aa88", window, cx);
                s.focus(window, cx);
            });
        }).unwrap();
        key("enter", cx);
        finish("assets.update", json!({"projectId":"p","revision":4,"tagAction":"rename","tag":"水面","newTag":"海浪","tagColor":"#00AA88"}), json!({}), cx);
        choose(menu(0, cx), -5, cx);
        win.update(cx, |_, window, cx| {
            panel.read(cx).fields["creation-transfer"].clone().update(cx, |s, cx| {
                s.set_value("./assets/视频/海/素材/", window, cx);
            });
        }).unwrap();
        draw(cx);
        key("enter", cx);
        finish("assets.move", json!({"projectId":"p","revision":4,"ids":["sky","sea"],"from":null,"folderId":"video:a"}), json!({}), cx);
        draw(cx);
        click(MouseButton::Left, point(px(2.), px(2.)), cx);
        assert!(panel.read(cx).asset_menu.is_none());
        for field in ["link", "unlink"] {
            choose(menu(1, cx), -6, cx);
            assert_eq!(panel.read(cx).form["creation-transfer"]["links"], true);
            let at = cx.global::<Faces>().buttons.borrow()[0].center();
            click(MouseButton::Left, at, cx);
            for asset in &mut project["assets"].as_array_mut().unwrap()[..2] {
                asset["links"] = if field == "link" { json!(["image"]) } else { Value::Null };
            }
            finish("assets.update", json!({"projectId":"p","revision":4,"ids":["sky","sea"], (field):"image"}),
                json!({"project":project}), cx);
            assert_eq!(panel.read(cx).selected_assets(), ["sky", "sea"]);
        }
        choose(menu(1, cx), -2, cx);
        assert_eq!(panel.read(cx).form["creation-transfer"]["args"], json!({"assetIds":["sky","sea"]}));
        key("escape", cx);
        choose(menu(2, cx), -3, cx);
        finish("previews.rebuild", json!({"projectId":"p","revision":4,"ids":["music"]}), json!({}), cx);
        choose(menu(2, cx), 3, cx);
        type_text("/音乐/配乐.wav", cx);
        key("enter", cx);
        finish("assets.relink", json!({"projectId":"p","revision":4,"id":"music","path":"/音乐/配乐.wav"}), json!({}), cx);
        choose(menu(0, cx), 1, cx);
        assert_eq!(panel.read(cx).form["assetReference"], "sky");
        assert_eq!(panel.read(cx).form["assetPanel"], "references");
        assert!(requests.borrow().is_empty());

        panel.update(cx, |p, cx| {
            p.switch_page(CreationPage::Assets, "", None);
            p.data["project"]["assets"][2]["folderId"] = json!("video:a");
            p.form["assetIds"] = json!({"sky":true,"sea":true});
            p.scroll.set_offset(Default::default());
            cx.notify();
        });
        draw(cx);
        menu(0, cx);
        key("ctrl-c", cx);
        draw(cx);
        key("ctrl-v", cx);
        finish("assets.copy", json!({"projectId":"p","revision":4,"folderId":"folder:","ids":["sky","sea"]}), json!({}), cx);
        draw(cx);
        menu(0, cx);
        key("ctrl-x", cx);
        assert!(requests.borrow().is_empty());
        draw(cx);
        let first_folder = cx.global::<Faces>().folders.borrow()[0].center();
        let video = cx.global::<Faces>().folders.borrow()[1].center();
        panel.update(cx, |p, _| {
            p.data["project"]["assets"][0]["links"] = json!(["video:a"]);
            p.form["assetKind"] = json!("video");
        });
        click(MouseButton::Left, video, cx);
        draw(cx);
        assert_eq!(panel.read(cx).form["assetGroup"], "video:");
        let project_folder = cx.global::<Faces>().folders.borrow()[0].center();
        assert_eq!(project_folder, first_folder, "切换分类后保持路径条与首张目录卡位置");
        click(MouseButton::Left, project_folder, cx);
        draw(cx);
        assert_eq!(panel.read(cx).form["assetGroup"], "group:video:a");
        let shared = cx.global::<Faces>().folders.borrow()[0].center();
        assert_eq!(shared, first_folder);
        click(MouseButton::Left, shared, cx);
        draw(cx);
        assert_eq!(panel.read(cx).asset_folder().as_deref(), Some("video:a"));
        key("ctrl-v", cx);
        finish("assets.move", json!({"projectId":"p","revision":4,"folderId":"video:a","from":null,"ids":["sky","sea"]}), json!({}), cx);
        draw(cx);
        key("ctrl-v", cx);
        assert!(requests.borrow().is_empty());
        assert_eq!(panel.read(cx).page_assets().map(|(i, _)| i).collect::<Vec<_>>(), [0, 2]);
        assert_eq!(panel.read(cx).asset_grid.measured.unwrap().1, 2);
        let mut after = panel.read(cx).data["project"].clone();
        let original = studio::id(&after["assets"][2]).to_owned();
        panel.update(cx, |p, _| p.form["assetIds"] = json!({"sky":true, (original.clone()):true}));
        choose(menu(0, cx), -2, cx);
        after["assets"][0]["links"] = json!([]);
        finish("assets.update", json!({"projectId":"p","revision":4,"ids":["sky"],"unlink":"video:a"}),
            json!({"project":after}), cx);
        assert_eq!(panel.read(cx).selected_assets(), [original]);
        panel.update(cx, |p, cx| {
            p.visit_asset_folder("");
            p.form["assetIds"] = json!({"sky":true,"sea":true});
            cx.notify();
        });
        draw(cx);
        let drag_batch = |end, cx: &mut App| {
            let start = card(0).center();
            win.update(cx, |_, window, cx| {
            let button = MouseButton::Left;
            window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent { button, position:start, click_count:1, ..Default::default() }), cx);
            window.dispatch_event(PlatformInput::MouseMove(gpui::MouseMoveEvent {
                position:end, pressed_button:Some(button), ..Default::default()
            }), cx);
            assert!(crate::creation::dragging_asset(window, cx));
            window.draw(cx).clear(cx);
            window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent { button, position:end, ..Default::default() }), cx);
            assert!(!cx.has_active_drag());
            }).unwrap();
        };
        panel.update(cx, |p, _| p.form["testDrop"] = json!(true));
        draw(cx);
        drag_batch(point(px(64.), px(32.)), cx);
        assert!(requests.borrow().is_empty());
        assert_eq!(panel.read(cx).value("image.prompt", cx), "@【天空.png#sky】 @【海面.png#sea】 ");
        panel.update(cx, |p, _| p.form["testDrop"] = Value::Null);
        draw(cx);
        drag_batch(card(2).center(), cx);
        finish("assets.update", json!({"projectId":"p","revision":4,"ids":["sky","sea"],"link":"video:a"}), json!({}), cx);

        choose(menu(1, cx), -1, cx);
        assert!(requests.borrow().is_empty());
        let confirmation = cx.global::<Faces>().menu.get().unwrap();
        choose(confirmation, -1, cx);
        finish("assets.delete", json!({"projectId":"p","revision":4,"ids":["sky","sea"]}), json!({"project":{
            "id":"p","revision":5,"assets":[],"deletedAssets":[{"id":"sky","name":"天空.png"}],
            "entities":[{"id":"hero","name":"主角","coverId":"sky"}]
        }}), cx);
        assert!(panel.read(cx).data.get("missingMedia").is_none());
        assert_eq!(panel.read(cx).data["project"]["entities"][0]["coverId"], "sky");
        // The hit area extends to the bottom of an empty library, even before any grid rows exist.
        panel.update(cx, |p, _| {
            p.switch_page(CreationPage::Assets, "", None);
            p.data["project"]["assets"] = json!([]);
        });
        draw(cx);
        let blank = point(px(760.), px(820.));
        choose(blank_menu(blank, cx), -2, cx);
        key("enter", cx);
        assert!(requests.borrow().is_empty());
        type_text("  远景  ", cx);
        key("enter", cx);
        finish("assets.createFolder", json!({"projectId":"p","revision":5,"name":"远景"}), json!({
            "project":{"id":"p","name":"海","revision":6,"assets":[],"libraryFolders":["远景"]},
            "assetFolders":[{"id":"folder:远景","name":"远景"}]
        }), cx);
        assert!(panel.read(cx).asset_menu.is_none());
        assert_eq!(panel.read(cx).form["assetFolder"], "folder:远景");
        panel.update(cx, |p, _| {
            p.data["assetTree"] = json!([{"id":"folder:远景","name":"远景","parent":"","group":false}]);
            p.visit_asset_folder("");
        });
        draw(cx);
        let at = cx.global::<Faces>().folders.borrow()[0].center();
        click(MouseButton::Right, at, cx);
        draw(cx);
        key("ctrl-c", cx);
        draw(cx);
        key("ctrl-v", cx);
        finish("assets.copy", json!({"projectId":"p","revision":6,"folderId":"folder:","sourceFolder":"folder:远景"}), json!({}), cx);
        draw(cx);
        click(MouseButton::Right, at, cx);
        draw(cx);
        key("f2", cx);
        assert_eq!(panel.read(cx).value(QUICK, cx), "远景");
        type_text("山景", cx);
        key("enter", cx);
        finish("folders.edit", json!({"projectId":"p","revision":6,"action":"rename","id":"folder:远景","name":"山景"}), json!({}), cx);
        assert!(panel.read(cx).asset_menu.is_none());
        use crate::system::file_picker::{LocalFilePicker, Mode, WindowPicker};
        let picker = Rc::new(RefCell::new(LocalFilePicker::default()));
        cx.set_global(WindowPicker(picker.clone()));
        draw(cx);
        choose(blank_menu(blank, cx), -1, cx);
        assert!(panel.read(cx).asset_menu.is_none() && requests.borrow().is_empty());
        assert!(matches!(picker.borrow().pending(), Some((_, Mode::Files))));
        picker.borrow_mut().begin_close();
        cx.to_async().spawn(async |cx| cx.update(|cx| cx.quit())).detach();
    });
}
