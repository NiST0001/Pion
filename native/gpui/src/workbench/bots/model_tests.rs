use super::*;
use gpui::{AnyWindowHandle, App, Bounds, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, PlatformInput,
    WindowBounds, WindowOptions, canvas, point, size};
use pion_native_dev::agent_wire::AgentMethod;
use std::cell::RefCell;

#[derive(Default)]
struct Faces(RefCell<Vec<(bool, Bounds<Pixels>, gpui::Hsla)>>);
impl gpui::Global for Faces {}

fn face(option: bool) -> gpui::AnyElement {
    canvas(move |bounds, window, cx| {
        cx.global::<Faces>().0.borrow_mut().push((option, bounds, window.text_style().color));
    }, |_, _, _, _| {})
        .absolute().inset_0().into_any_element()
}

#[test]
fn local_instances_join_all_profile_choices_without_blocking_or_overwriting_the_editor() {
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        cx.set_global(Faces::default());
        cx.set_global(style::PanelGlass {
            picker: |_, _, _| Some(style::PickerGlass { plate: div().absolute().inset_0().into_any_element(),
                option: Rc::new(|_, _| face(true)) }),
            regular: |r, _| if r == 10. { face(false) } else { div().absolute().inset_0().into_any_element() },
            selection: |_, _| face(false), menu: |_, _, _| None, menu_item: |_, _| unreachable!(),
        });
        let tickets = Rc::new(Cell::new(0));
        let panel = cx.new(|_| BotPanel::new(tickets.clone(), false));
        let win = cx.open_window(WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(0.), px(0.)), size(px(880.), px(800.))))),
            ..Default::default()
        }, |window, cx| cx.new(|cx| gpui_base::Root::new(panel.clone(), window, cx))).unwrap();
        let win = AnyWindowHandle::from(win);
        let respond = |payload: Value, cx: &mut App| panel.update(cx, |p, cx| {
            let ticket = tickets.get();
            p.receive(&Response { connection_epoch: 1, ticket, id: ticket, method: AgentMethod::BusinessRequest,
                result: Ok(json!({"payload":payload})) }, cx);
        });
        let draw = |cx: &mut App| win.update(cx, |_, window, cx| {
            cx.global::<Faces>().0.borrow_mut().clear();
            window.refresh(); window.draw(cx).clear(cx);
            cx.global::<Faces>().0.take()
        }).unwrap();
        let click = |b: Bounds<Pixels>, cx: &mut App| win.update(cx, |_, window, cx| {
            let position = b.center();
            window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left, position, click_count: 1, ..Default::default() }), cx);
            window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent {
                button: MouseButton::Left, position, click_count: 1, ..Default::default() }), cx);
        }).unwrap();
        panel.update(cx, |p, cx| p.set_scope(BusinessScope { epoch: 1, target: None, selection: 1, active: true }, cx));
        let remote = json!({"provider":"sdk","id":"same"});
        let local = json!({"provider":"pion-lmstudio-local","id":"same"});
        respond(json!({"items":[],"models":[remote],"draft":{"model":null,"settings":{"mode":"direct"}}}), cx);
        panel.update(cx, |p, cx| {
            p.edit_profile(p.template.clone(), cx);
            assert_eq!(p.models.flight, Some((2, CHAT_PORT)));
            assert!(p.ready());
            p.edit_profile(json!({"model":remote,"name":"草稿","embedding":{"port":2345},"settings":{"mode":"cognition","mainThinkingLevel":null}}), cx);
        });
        respond(json!({"models":[{"provider":"pion-lmstudio-local","id":"stale"}]}), cx);
        assert_eq!(panel.read(cx).models.explicit.len(), 1);
        assert_eq!(panel.read(cx).models.flight, Some((3, CHAT_PORT)));
        let accent = gpui::Hsla::from(gpui::rgb(panel.read(cx).palette.selection_ink()));
        let (_, trigger, ink) = draw(cx).into_iter().find(|(option, ..)| !option).unwrap();
        assert_eq!(ink, accent);
        click(trigger, cx);
        assert!(panel.read(cx).picker.is_open("/model"));
        respond(json!({"models":[local],"embeddings":[]}), cx);
        assert_eq!(panel.read(cx).models.flight, Some((4, 2345)));
        respond(json!({"embeddings":[{"identifier":"bge-m3","port":2345}]}), cx);
        let p = panel.read(cx);
        assert_eq!(p.models.embeddings[0]["port"], 2345);
        assert_eq!(p.models.inherited[1].value, local);
        assert_eq!(p.form["model"], remote);
        assert!(p.picker.is_open("/model"));
        let mut choices: Vec<_> = draw(cx).into_iter().filter(|(option,b,_)| *option && b.size.height == px(46.)).collect();
        choices.sort_by_key(|(_, b, _)| b.top());
        // A new first row has the keyboard cursor; only the saved provider is orange.
        assert_ne!(choices[0].2, accent);
        assert_eq!(choices[1].2, accent);
        click(choices[0].1, cx);
        assert_eq!(panel.read(cx).form["model"], local);
        assert!(!panel.read(cx).picker.is_open("/model"));
        let (_, thinking, _) = draw(cx).into_iter().filter(|(option, ..)| !option).nth(1).unwrap();
        click(thinking, cx);
        assert!(panel.read(cx).picker.is_open("/settings/mainThinkingLevel"));
        let mut levels: Vec<_> = draw(cx).into_iter().filter(|(option, ..)| *option).collect();
        levels.sort_by_key(|(_, b, _)| b.top());
        click(levels[1].1, cx);
        assert_eq!(panel.read(cx).form["settings"]["mainThinkingLevel"], "off");
        assert_eq!(panel.read(cx).form["model"], local);
        panel.update(cx, |p, cx| p.models.refresh(CHAT_PORT, cx));
        respond(json!({"error":"offline"}), cx);
        let p = panel.read(cx);
        assert_eq!(p.models.explicit.len(), 1);
        assert_eq!(p.form["model"], local);
        assert_eq!(p.form["name"], "草稿");
        assert!(p.ready());
        assert_eq!(draw(cx).into_iter().find(|(option, ..)| !option).unwrap().2, accent);

        panel.update(cx, |p, cx| { p.form["model"] = Value::Null; cx.notify(); });
        let (_, trigger, ink) = draw(cx).into_iter().find(|(option, ..)| !option).unwrap();
        assert_ne!(ink, accent);
        click(trigger, cx);
        let (_, _, ink) = draw(cx).into_iter().find(|(option,b,_)| *option && b.size.height == px(46.)).unwrap();
        assert_ne!(ink, accent);
        cx.to_async().spawn(async |cx| cx.update(|cx| cx.quit())).detach();
    });
}
