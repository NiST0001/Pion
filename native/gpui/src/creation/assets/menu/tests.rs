use super::*;
use gpui::{AnyWindowHandle, Bounds, Keystroke, MouseButton, MouseUpEvent, PlatformInput, WindowBounds, WindowOptions, bounds};
use std::cell::RefCell;

#[derive(Default)]
struct Faces {
    cards: RefCell<Vec<Bounds<Pixels>>>,
    menu: Cell<Option<Bounds<Pixels>>>,
    buttons: RefCell<Vec<Bounds<Pixels>>>,
}
impl gpui::Global for Faces {}

#[test]
fn right_click_and_f2_edit_the_hit_card_and_keep_the_batch() {
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        cx.set_global(Faces::default());
        cx.set_global(style::PanelGlass {
            regular: |_, _| div().absolute().into_any_element(),
            selection: |_, _| canvas(|b, _, cx| cx.global::<Faces>().cards.borrow_mut().push(b), |_, _, _, _| ())
                .absolute().inset_0().size_full().into_any_element(),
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
                p.data = json!({"project":{"id":"p","name":"海","revision":3,"assets":[
                    {"id":"sky","name":"天空.png","kind":"image","path":"assets/a.png"},
                    {"id":"sea","name":"海浪.01.png","kind":"image","path":"assets/b.png"},
                    {"id":"music","name":"主题曲","kind":"audio","path":"assets/c.wav"}
                ]}});
                p.form["assetIds"] = json!({"sky":true,"sea":true});
                p
            });
            view = Some(panel.clone());
            cx.new(|cx| gpui_base::Root::new(panel, window, cx))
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
            faces.cards.borrow_mut().clear();
            faces.buttons.borrow_mut().clear();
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
        let menu = |i: usize, cx: &mut App| {
            draw(cx);
            let at = cx.global::<Faces>().cards.borrow()[i].center();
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

        let rect = menu(1, cx);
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
        project["assets"][1]["name"] = json!("海面");
        finish("assets.update", json!({"projectId":"p","revision":3,"ids":["sea"],"name":"海面"}), json!({"project":project}), cx);
        assert!(panel.read(cx).asset_menu.is_none());
        assert_eq!(panel.read(cx).selected_assets(), ["sky", "sea"]);

        choose(menu(1, cx), -3, cx);
        type_text("水面，近景、 夕阳 ", cx);
        draw(cx);
        let save = cx.global::<Faces>().buttons.borrow().last().unwrap().center();
        click(MouseButton::Left, save, cx);
        finish("assets.update", json!({"projectId":"p","revision":4,"ids":["sky","sea"],"tags":["水面","近景","夕阳"]}), json!({}), cx);
        choose(menu(0, cx), -4, cx);
        type_text("海边", cx);
        key("enter", cx);
        finish("assets.update", json!({"projectId":"p","revision":4,"ids":["sky","sea"],"folder":"海边"}), json!({"error":"保存失败"}), cx);
        draw(cx);
        assert_eq!(panel.read(cx).value(QUICK, cx), "海边");
        click(MouseButton::Left, point(px(2.), px(2.)), cx);
        assert!(panel.read(cx).asset_menu.is_none());
        choose(menu(1, cx), -1, cx);
        assert_eq!(panel.read(cx).form["creation-transfer"]["args"], json!({"assetIds":["sky","sea"]}));
        key("escape", cx);
        choose(menu(2, cx), -2, cx);
        finish("previews.rebuild", json!({"projectId":"p","revision":4,"ids":["music"]}), json!({}), cx);
        choose(menu(2, cx), 3, cx);
        type_text("/音乐/配乐.wav", cx);
        key("enter", cx);
        finish("assets.relink", json!({"projectId":"p","revision":4,"id":"music","path":"/音乐/配乐.wav"}), json!({}), cx);
        choose(menu(0, cx), 2, cx);
        assert_eq!(panel.read(cx).form["assetReference"], "sky");
        assert_eq!(panel.read(cx).form["assetPanel"], "references");
        choose(menu(1, cx), 1, cx);
        finish("open", json!({"projectId":"p"}), json!({"project":project}), cx);
        assert_eq!(panel.read(cx).page(), CreationPage::Images);
        assert_eq!(panel.read(cx).selected, "sea");
        cx.to_async().spawn(async |cx| cx.update(|cx| cx.quit())).detach();
    });
}
