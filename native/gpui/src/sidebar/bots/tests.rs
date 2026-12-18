use super::*;
use crate::{agent_wire::{AgentMethod, Response}, bots::BotOpen, business_wire::{BusinessRequest, BusinessScope},
    p4_models::panel_style::PanelGlass};
use gpui::{AnyWindowHandle, App, Bounds, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, PlatformInput,
    WindowBounds, WindowOptions, point, size};
use serde_json::{Value, json};

#[derive(Default)]
struct Faces(RefCell<Vec<(bool, Bounds<Pixels>)>>);
impl gpui::Global for Faces {}

fn face(card: bool) -> gpui::AnyElement {
    canvas(move |bounds, _, cx| cx.global::<Faces>().0.borrow_mut().push((card, bounds)), |_, _, _, _| {})
        .absolute().inset_0().into_any_element()
}

#[test]
fn bot_sidebar_selects_by_id_and_keeps_search_across_settings() {
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        cx.set_global(Faces::default());
        cx.set_global(PanelGlass {
            picker: |_, _, _| None, menu: |_, _, _| None, menu_item: |_, _| unreachable!(),
            regular: |_, _| face(false), selection: |radius, _| face(radius == 15.),
        });
        let panel = cx.new(|_| BotPanel::new(Default::default(), false));
        let requests = Rc::new(RefCell::new(Vec::new()));
        let opened = Rc::new(RefCell::new(Vec::new()));
        let mut rail = None;
        let win = cx.open_window(WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(0.), px(0.)), size(px(360.), px(680.))))),
            ..Default::default()
        }, |window, cx| {
            let view = cx.new(|cx| {
                let mut view = SidebarView::new(window, cx, Default::default(), false);
                view.set_bot_panel(panel.clone(), window, cx);
                let requests = requests.clone();
                cx.subscribe(&panel, move |_, _, request: &BusinessRequest, _| requests.borrow_mut().push(request.clone())).detach();
                let opened = opened.clone();
                cx.subscribe(&panel, move |_, _, bot: &BotOpen, _| opened.borrow_mut().push(bot.clone())).detach();
                view
            });
            rail = Some(view.clone());
            cx.new(|cx| gpui_base::Root::new(view, window, cx))
        }).unwrap();
        let rail = rail.unwrap();
        let win = AnyWindowHandle::from(win);
        let respond = |op: &str, args: Value, payload: Value, cx: &mut App| {
            let request = requests.borrow_mut().pop().expect("one directory action");
            assert_eq!(request.params["operation"], op);
            assert_eq!(request.params["args"], args);
            assert!(request.params["target"].is_null() && requests.borrow().is_empty());
            panel.update(cx, |p, cx| p.receive(&Response { connection_epoch: 1, ticket: request.ticket, id: request.ticket,
                method: AgentMethod::BusinessRequest, result: Ok(json!({"payload":payload})) }, cx));
        };
        let draw = |cx: &mut App| win.update(cx, |_, window, cx| {
            cx.global::<Faces>().0.borrow_mut().clear();
            window.refresh();
            window.draw(cx).clear(cx);
            cx.global::<Faces>().0.take()
        }).unwrap();
        let click = |bounds: Bounds<Pixels>, cx: &mut App| win.update(cx, |_, window, cx| {
            let position = bounds.center();
            window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left, position, click_count: 1, ..Default::default() }), cx);
            window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent {
                button: MouseButton::Left, position, click_count: 1, ..Default::default() }), cx);
        }).unwrap();
        panel.update(cx, |p, cx| p.set_scope(BusinessScope { epoch: 1, target: None, selection: 1, active: true }, cx));
        let mut items = json!([
            {"botId":"other","name":"其他","status":"active","mode":"direct"},
            {"botId":"old","name":"Echo","status":"archived","mode":"direct"},
            {"botId":"current","name":"Echo","status":"active","mode":"cognition"}
        ]);
        respond("list", json!({}), json!({"items":items,"draft":{}}), cx);
        rail.read(cx).shared.borrow_mut().session_hover_tick = true;
        assert_eq!(draw(cx).iter().filter(|(card, _)| *card).count(), 3);
        assert!(!rail.read(cx).shared.borrow().session_hover_tick);
        let search = rail.read(cx).bots.search().unwrap().clone();
        win.update(cx, |_, window, cx| search.update(cx, |s, cx| s.set_value("echo", window, cx))).unwrap();
        let faces = draw(cx);
        let cards: Vec<_> = faces.iter().filter_map(|(card, b)| card.then_some(*b)).collect();
        assert_eq!(cards.len(), 2);
        assert!(cards[0].size.width >= px(50.) && cards[0].bottom() < cards[1].top());
        click(cards[0], cx);
        assert!(opened.borrow().is_empty());
        respond("open", json!({"botId":"current"}), json!({"name":"Echo","cwd":"/bots/current/files",
            "sessionId":"permanent","sessionPath":"/bots/current/sessions/a.jsonl"}), cx);
        let bot = opened.borrow_mut().pop().unwrap();
        assert_eq!(bot.id, "current");
        assert_eq!(bot.target.session_id.as_deref(), Some("permanent"));
        rail.update(cx, |v, cx| v.set_active_bot(Some(&bot.id), cx));
        for settings in [true, false] {
            win.update(cx, |_, window, cx| rail.update(cx, |v, cx| v.set_settings(settings, window, cx))).unwrap();
            assert_eq!(draw(cx).iter().filter(|(card, _)| *card).count(), if settings { 0 } else { 2 });
        }
        assert_eq!(rail.read(cx).bots.active.as_deref(), Some("current"));
        assert_eq!(search.read(cx).value().as_ref(), "echo");
        assert!(panel.read(cx).chat_name("old").is_none());
        click(cards[0], cx);
        assert!(requests.borrow().is_empty(), "returning to the current chat reuses its session");
        let restore = draw(cx).into_iter().find(|(card, b)| !card && b.center().y == cards[1].center().y).unwrap().1;
        assert!(restore.left() >= cards[1].right() && restore.right() <= px(MIN_WIDTH + 1.));
        click(restore, cx);
        items[1]["status"] = json!("active");
        respond("archive", json!({"botId":"old","archived":false}), json!({"items":items}), cx);
        assert_eq!(panel.read(cx).chat_name("old"), Some("Echo"));
        assert!(opened.borrow().is_empty());
        cx.to_async().spawn(async |cx| cx.update(|cx| cx.quit())).detach();
    });
}
