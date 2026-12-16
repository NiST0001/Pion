use super::*;
use gpui::{AnyWindowHandle, App, Bounds, Context, KeyDownEvent, KeyUpEvent, Keystroke, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, PlatformInput, Render, Window,
    WindowBounds, WindowOptions, bounds, canvas, point, size};
use std::{cell::{Cell, RefCell}, rc::Rc};

const GENERATION: u64 = 11;
const BUTTONS: [SessionControl; 7] = [
    SessionControl::Project,
    SessionControl::Build, SessionControl::Plan, SessionControl::Yolo, SessionControl::Subagents,
    SessionControl::Model, SessionControl::Thinking,
];

#[derive(Default)]
struct Header {
    controls: SessionControls,
    active_picker: Option<SessionControl>,
    forced: bool,
    project: Rc<Cell<Bounds<Pixels>>>,
    buttons: Rc<Cell<[Option<Bounds<Pixels>>; BUTTONS.len()]>>,
    lanes: Rc<Cell<[Bounds<Pixels>; 2]>>,
    actions: Rc<RefCell<Vec<StatusAction>>>,
}

impl Render for Header {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let project = self.project.clone();
        let lanes = self.lanes.clone();
        let actions = self.actions.clone();
        self.buttons.set([None; BUTTONS.len()]);
        let buttons = self.buttons.clone();
        let controls = row(&self.controls, &[GENERATION; CONTROL_COUNT], &Feedback::default(), self.active_picker, true, self.forced, false, None,
            move |id, action, enabled| {
                let StatusAction::Session(control, GENERATION) = action else {
                    panic!("unexpected session button action: {action:?}");
                };
                let index = BUTTONS.iter().position(|&slot| slot == control).unwrap();
                let buttons = buttons.clone();
                let actions = actions.clone();
                // Stress sizing with factory padding/flex. The row zeros padding and border,
                // so this out-of-flow, non-interactive probe fills the actual relative Button.
                Button::new(id).disabled(!enabled).tab_stop(enabled).flex_1().p(px(18.))
                    .child(canvas(move |bounds, window, _| {
                        let clipped = bounds.intersect(&window.content_mask().bounds)
                            .intersect(&Bounds::new(Default::default(), window.viewport_size()));
                        assert!(clipped.size.width > px(0.) && clipped.size.height > px(0.),
                            "{control:?} should be in view: {bounds:?}");
                        let mut measured = buttons.get();
                        measured[index] = Some(bounds);
                        buttons.set(measured);
                    }, |_, (), _, _| {}).absolute().inset_0())
                    .on_click(move |_, _, _| actions.borrow_mut().push(action))
            }, |_, _, _, _| {})
            .on_children_prepainted(move |children, _, _| project.set(children[0]));
        div().w_full().h(px(40.)).flex().gap(px(2.)).overflow_hidden().text_size(px(17.))
            .child(controls).child(div().flex_1().min_w_0().h_full().child("详情"))
            .on_children_prepainted(move |children, _, _| lanes.set([children[0], children[1]]))
    }
}

#[derive(Debug, PartialEq)]
struct Geometry {
    row: Bounds<Pixels>,
    project: (Pixels, Pixels),
    buttons: [Bounds<Pixels>; BUTTONS.len()],
    neighbor: Bounds<Pixels>,
}

fn measure(header: &Header) -> Geometry {
    let [row, neighbor] = header.lanes.get();
    let measured = header.buttons.get();
    let buttons = std::array::from_fn(|index| {
        measured[index].unwrap_or_else(|| panic!("missing prepaint for {:?}", BUTTONS[index]))
    });
    let project = header.project.get();
    Geometry { row, project: (project.left(), project.size.width), buttons, neighbor }
}

#[test]
fn session_slots_keep_measured_positions_across_values_and_pending() {
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        let initial = SessionControls {
            project: "/work/Pion".into(), can_project: true, mode: Some(ConversationMode::Build), yolo: Some(false),
            model: "mini".into(), thinking: "medium".into(),
            can_mode: true, can_yolo: true, can_subagents: true, subagents: Some(true), can_model: true, can_think: true,
            ..SessionControls::default()
        };
        for width in [800., 960., 220.] {
            let window = cx.open_window(WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds(point(px(0.), px(0.)), size(px(width), px(100.))))),
                ..Default::default()
            }, |_, cx| cx.new(|_| Header { controls: initial.clone(), ..Header::default() })).unwrap();
            AnyWindowHandle::from(window).update(cx, |root, window, cx| {
                let header = root.downcast::<Header>().unwrap();
                let geometry = measure(header.read(cx));
                if width >= 800. {
                    assert_eq!(geometry.project, (geometry.row.left(), px(124.)));
                    assert_eq!(geometry.buttons.map(|b| b.size.width), [124., 46., 46., 24., 24., 176., 84.].map(px));
                    assert_eq!(geometry.buttons.map(|b| b.left() - geometry.row.left()), [0., 129., 177., 228., 254., 280., 458.].map(px));
                    assert_eq!(geometry.row.size.width, px(542.));
                } else {
                    assert!(geometry.project.1 < px(124.));
                    assert!(geometry.buttons[5].size.width < px(176.));
                    assert!(geometry.buttons[6].size.width < px(84.));
                    assert!(geometry.buttons.iter().all(|b| b.size.width >= px(17.)
                        && b.left() >= geometry.row.left() && b.right() <= geometry.row.right()));
                    assert!(geometry.buttons.windows(2).all(|pair| pair[0].right() <= pair[1].left()));
                    assert!(geometry.row.right() < geometry.neighbor.left() && geometry.neighbor.size.width > px(0.));
                }
                window.blur(cx);
                let focus: Vec<_> = BUTTONS.iter().map(|_| {
                    window.focus_next(cx);
                    window.focused(cx).expect("an enabled slot should be tabbable")
                }).collect();
                assert!(focus.iter().enumerate().all(|(i, f)| !focus[..i].contains(f)));
                let thinking = focus.last().unwrap();

                for (controls, forced, active_picker) in [
                    (SessionControls {
                        project: "很长的项目路径/".repeat(20), model: "provider/very-long-model-name-".repeat(12),
                        thinking: "max".into(), mode: Some(ConversationMode::Plan), yolo: Some(true), ..initial.clone()
                    }, false, Some(SessionControl::Model)),
                    (SessionControls {
                        project: String::new(), model: String::new(), thinking: String::new(), mode: None, yolo: None,
                        ..initial.clone()
                    }, false, Some(SessionControl::Thinking)),
                    (SessionControls {
                        switch_preview: Some(SwitchPreview::Yolo(true)),
                        can_mode: false, can_yolo: false, can_model: false, can_think: false, ..initial.clone()
                    }, true, None),
                    (initial.clone(), false, None),
                ] {
                    header.update(cx, |header, cx| {
                        header.controls = controls;
                        header.forced = forced;
                        header.active_picker = active_picker;
                        cx.notify();
                    });
                    window.refresh();
                    window.draw(cx).clear(cx);
                    assert_eq!(measure(header.read(cx)), geometry);
                    assert!(thinking.is_focused(window));
                }
                if width == 220. {
                    let actions = header.read(cx).actions.clone();
                    let enter = Keystroke::parse_with_os("enter", cx.platform_info().os).unwrap();
                    window.dispatch_event(PlatformInput::KeyDown(KeyDownEvent {
                        keystroke: enter.clone(), is_held: false, prefer_character_input: false,
                    }), cx);
                    window.dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke: enter }), cx);
                    click(geometry.buttons[5], window, cx);
                    click(geometry.buttons[0], window, cx);
                    assert_eq!(&*actions.borrow(), &[
                        StatusAction::Session(SessionControl::Thinking, GENERATION),
                        StatusAction::Session(SessionControl::Model, GENERATION),
                        StatusAction::Session(SessionControl::Project, GENERATION),
                    ]);
                }
            }).unwrap();
        }
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}

fn click(bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
    let position = bounds.center();
    window.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { position, ..Default::default() }), cx);
    window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent {
        position, button: MouseButton::Left, click_count: 1, ..Default::default()
    }), cx);
    window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent {
        position, button: MouseButton::Left, click_count: 1, ..Default::default()
    }), cx);
}
