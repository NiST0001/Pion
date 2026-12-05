use super::*;
use gpui::{AnyWindowHandle, MouseDownEvent, PlatformInput, TouchEvent, TouchId, WindowOptions, point};

const TOKEN: u64 = 19;
const REVISION: u64 = 47;
const LOW: WorkspaceAction = WorkspaceAction::Model(TOKEN, ModelAction::Choose(6));
const MIDDLE: WorkspaceAction = WorkspaceAction::Model(TOKEN, ModelAction::Choose(9));
const HIGH: WorkspaceAction = WorkspaceAction::Model(TOKEN, ModelAction::Choose(2));

struct DrawerFixture {
    panel: Entity<InteractionPanel>,
    editor: FocusHandle,
    interactive: bool,
    clipped: bool,
    block_press: bool,
}

impl Render for DrawerFixture {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let block_press = self.block_press;
        div().size_full().flex().flex_col().p_3()
            .child(div().id("editor-focus").track_focus(&self.editor).child("Editing"))
            .child(div().w(px(280.)).overflow_hidden()
                .when(self.clipped, |d| d.h(px(1.)))
                // Same capture contract as the Composer shell: prevent default
                // focusing on every primary press; stop rejected presses.
                .capture_any_mouse_down(move |e, window, cx| {
                    if e.button == MouseButton::Left {
                        window.prevent_default();
                        if block_press { cx.stop_propagation(); }
                    }
                })
                .child(CommandDrawer { panel: self.panel.clone(), interactive: self.interactive }))
    }
}

fn down(p: Point<Pixels>) -> PlatformInput {
    PlatformInput::MouseDown(MouseDownEvent { button: MouseButton::Left, position: p, click_count: 1, ..Default::default() })
}

fn up(p: Point<Pixels>) -> PlatformInput {
    PlatformInput::MouseUp(MouseUpEvent { button: MouseButton::Left, position: p, click_count: 1, ..Default::default() })
}

fn drag(p: Point<Pixels>) -> PlatformInput {
    PlatformInput::MouseMove(MouseMoveEvent { position: p, pressed_button: Some(MouseButton::Left), ..Default::default() })
}

fn touch(phase: TouchPhase, p: Point<Pixels>) -> PlatformInput {
    PlatformInput::Touch(TouchEvent { id: TouchId(1), phase, position: p, ..Default::default() })
}

#[test]
fn thinking_ruler_aligns_actual_stops_to_label_centres() {
    for count in [1, 2, 3, 7, 32] {
        let ruler = Ruler(count);
        for i in 0..count {
            let label = (i as f32 + 0.5) / count as f32;
            let tick = (1. - ruler.width()) * 0.5 + ruler.width() * ruler.fraction(i);
            assert!((label - tick).abs() < 1e-6);
        }
    }
}

#[test]
fn command_drawer_thinking_slider_previews_and_commits_real_gpui_input() {
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        let requests = Rc::new(RefCell::new(Vec::new()));
        let mut entities = None;
        let win = cx.open_window(WindowOptions::default(), |window, cx| {
            let panel = cx.new(|cx| InteractionPanel::new(window, cx));
            panel.update(cx, |panel, cx| {
                panel.headless_input = true;
                panel.set_model_search("model-test", Some(ModelSearch { opening: TOKEN, kind: ModelSearchKind::Thinking }), cx);
                panel.set_thinking_scale(Some(ThinkingScale { token: TOKEN, snapshot: "runtime".into(),
                    levels: vec![(6, "low".into()), (9, "medium".into()), (2, "high".into())], current: Some(0) }), cx);
                panel.set_controls(Some(WorkspaceControls { revision: REVISION, auth_revision: 0, history_pending: false,
                    model_label: Some("选择思考等级".into()), resume_label: None, auth_label: None, auth_text: None, queue_detail: None,
                    actions: vec![(WorkspaceAction::Model(TOKEN, ModelAction::Close), "".into()), (MIDDLE, "medium".into()), (HIGH, "high".into())],
                }), cx);
            });
            let requests = requests.clone();
            cx.subscribe(&panel, move |_, request: &WorkspaceRequest, cx| {
                assert!(!cx.has_active_drag(), "workspace rejects global drag/drop");
                requests.borrow_mut().push((request.revision, request.action));
            }).detach();
            let root = cx.new(|cx| DrawerFixture { panel: panel.clone(), editor: cx.focus_handle().tab_stop(true),
                interactive: true, clipped: false, block_press: false });
            let editor = root.read(cx).editor.clone();
            editor.focus(window, cx);
            entities = Some((root.clone(), panel));
            cx.new(|cx| gpui_base::Root::new(root, window, cx))
        }).unwrap();
        let (root, panel) = entities.unwrap();
        let win = AnyWindowHandle::from(win);
        let redraw = |cx: &mut App| win.update(cx, |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        }).unwrap();
        let send = |cx: &mut App, event| win.update(cx, |_, window, cx| {
            window.dispatch_event(event, cx);
            assert!(!cx.has_active_drag(), "slider motion must stay local");
        }).unwrap();
        // Headless has no AT-SPI adapter; invoke the same callback registered on the indicator.
        let a11y = |cx: &mut App, action| {
            let listener = panel.update(cx, |panel, cx| {
                panel.thinking_slider.as_ref().unwrap().a11y_listener(action, cx.weak_entity())
            });
            move |cx: &mut App, data: Option<ActionData>| win.update(cx, |_, window, cx| {
                listener(data.as_ref(), window, cx);
            }).unwrap()
        };
        let numeric = |value| Some(ActionData::NumericValue(value));
        let preview = |cx: &App| panel.read(cx).thinking_slider.as_ref().unwrap().preview;
        let slider_node = |window: &mut Window, cx: &mut App| panel.update(cx, |panel, cx| {
            let slider = panel.thinking_slider.as_ref().unwrap();
            // Linux headless has no AccessKit adapter. Resolve the production
            // indicator and inspect the same Element metadata GPUI prepaints.
            let element = slider.indicator(&slider.readout(), rgb(0xffffff), cx)
                .render(window, cx).into_element();
            assert!(element.id().is_some(), "GPUI needs an ID to publish the node");
            let role = element.a11y_role().expect("the indicator must publish a role");
            assert_eq!(role, Role::Slider);
            let mut node = gpui::accesskit::Node::new(role);
            element.write_a11y_info(&mut node);
            node
        });
        redraw(cx);
        let bounds = panel.read(cx).thinking_slider.as_ref().unwrap().state.read(cx).bounds();
        assert!(bounds.size.width > px(100.));
        let at = |fraction| point(bounds.left() + bounds.size.width * fraction, bounds.center().y);
        let low = at(0.12_f32);
        let middle = at(0.54_f32);
        let outside = at(1.20_f32);

        let set_value = a11y(cx, AccessibleAction::SetValue);
        set_value(cx, numeric(0.)); // Already confirmed.
        send(cx, down(middle));
        set_value(cx, numeric(2.)); // A11y must leave the pointer gesture alone.
        assert_eq!(preview(cx), Some(1));
        assert!(requests.borrow().is_empty(), "Change only updates the local preview");
        win.update(cx, |_, window, cx| {
            assert!(root.read(cx).editor.is_focused(window));
            let node = slider_node(window, cx);
            assert_eq!(node.label(), Some("思考强度 · 预览：medium"));
            assert_eq!(node.numeric_value(), Some(1.));
            assert_eq!(panel.read(cx).thinking_slider.as_ref().unwrap().scale.current, Some(0));
        }).unwrap();
        send(cx, up(middle));
        send(cx, up(middle));
        assert_eq!(&*requests.borrow(), &[(REVISION, MIDDLE)]);
        assert_eq!(preview(cx), None);

        redraw(cx);
        send(cx, down(low));
        redraw(cx); // a preview frame must keep ownership of the ongoing drag
        send(cx, drag(middle));
        assert_eq!(preview(cx), Some(1));
        assert_eq!(requests.borrow().len(), 1);
        send(cx, up(outside)); // release coordinate wins, even past the track's hitbox
        assert_eq!(&*requests.borrow(), &[(REVISION, MIDDLE), (REVISION, HIGH)]);
        requests.borrow_mut().clear();

        send(cx, touch(TouchPhase::Started, low));
        send(cx, touch(TouchPhase::Moved, middle));
        assert_eq!(preview(cx), Some(1));
        assert!(requests.borrow().is_empty());
        send(cx, touch(TouchPhase::Cancelled, middle));
        assert_eq!(preview(cx), None);
        assert!(requests.borrow().is_empty());
        send(cx, touch(TouchPhase::Started, low));
        send(cx, touch(TouchPhase::Moved, middle));
        send(cx, touch(TouchPhase::Ended, middle));
        assert_eq!(&*requests.borrow(), &[(REVISION, MIDDLE)]);
        requests.borrow_mut().clear();

        root.update(cx, |root, cx| { root.block_press = true; cx.notify(); });
        redraw(cx);
        send(cx, down(middle));
        send(cx, up(middle));
        assert_eq!(preview(cx), None);
        root.update(cx, |root, cx| { root.block_press = false; root.interactive = false; cx.notify(); });
        redraw(cx);
        win.update(cx, |_, window, cx| {
            let node = slider_node(window, cx);
            for action in [AccessibleAction::Focus, AccessibleAction::Increment, AccessibleAction::Decrement, AccessibleAction::SetValue] {
                assert!(!node.supports_action(action), "disabled slider exposes {action:?}");
            }
        }).unwrap();
        send(cx, down(middle));
        send(cx, drag(outside));
        send(cx, up(outside));
        assert_eq!(preview(cx), None);
        assert!(requests.borrow().is_empty());

        root.update(cx, |root, cx| { root.interactive = true; cx.notify(); });
        redraw(cx);
        send(cx, down(middle));
        assert_eq!(preview(cx), Some(1));
        win.update(cx, |_, window, cx| window.blur(cx)).unwrap();
        send(cx, up(outside));
        assert_eq!(preview(cx), None);
        assert!(requests.borrow().is_empty());

        send(cx, down(middle));
        assert_eq!(preview(cx), Some(1));
        let clipped_set_value = a11y(cx, AccessibleAction::SetValue);
        root.update(cx, |root, cx| { root.clipped = true; cx.notify(); });
        redraw(cx);
        send(cx, up(outside));
        assert_eq!(preview(cx), None);
        clipped_set_value(cx, numeric(2.));
        assert!(requests.borrow().is_empty());

        root.update(cx, |root, cx| { root.clipped = false; cx.notify(); });
        redraw(cx);
        send(cx, down(middle));
        assert_eq!(preview(cx), Some(1));
        CommandDrawer::retire(&panel, cx);
        send(cx, up(outside)); // before the old listeners have been replaced
        assert!(requests.borrow().is_empty());

        redraw(cx);
        let focus = panel.read(cx).thinking_slider.as_ref().unwrap().focus.clone();
        let end = Keystroke::parse_with_os("end", cx.platform_info().os).unwrap();
        let key = |prefer_character_input, is_held| PlatformInput::KeyDown(gpui::KeyDownEvent {
            keystroke: end.clone(), is_held, prefer_character_input,
        });
        win.update(cx, |_, window, cx| {
            let editor = root.read(cx).editor.clone();
            editor.focus(window, cx);
            window.focus_next(cx);
            assert!(focus.is_focused(window), "the slider is the first drawer tab stop; no duplicate close row");
            let node = slider_node(window, cx);
            assert!(node.supports_action(AccessibleAction::Focus), "Role::Slider itself must be focusable");
            assert!(node.supports_action(AccessibleAction::Increment));
            assert!(node.supports_action(AccessibleAction::Decrement));
            assert!(node.supports_action(AccessibleAction::SetValue));
            assert_eq!(node.label(), Some("思考强度 · 当前：low"));
            assert_eq!(node.numeric_value(), Some(0.));
            assert_eq!(node.min_numeric_value(), Some(0.));
            assert_eq!(node.max_numeric_value(), Some(2.));
            assert_eq!(node.numeric_value_step(), Some(1.));
            assert_eq!(node.orientation(), Some(Orientation::Horizontal));
        }).unwrap();
        redraw(cx);
        send(cx, key(true, false));
        send(cx, key(false, true));
        assert!(requests.borrow().is_empty());
        send(cx, key(false, false));
        assert_eq!(&*requests.borrow(), &[(REVISION, HIGH)]);

        redraw(cx);
        let retired_set_value = a11y(cx, AccessibleAction::SetValue);
        send(cx, down(middle));
        assert_eq!(preview(cx), Some(1));
        panel.update(cx, |panel, cx| panel.set_model_search("model-test", Some(ModelSearch {
            opening: TOKEN + 1, kind: ModelSearchKind::Model,
        }), cx));
        send(cx, up(middle)); // old slider is still painted, but its gesture is retired
        retired_set_value(cx, numeric(2.));
        assert_eq!(&*requests.borrow(), &[(REVISION, HIGH)]);
        requests.borrow_mut().clear();

        panel.update(cx, |panel, cx| {
            let mut scale = panel.thinking_scale.clone().unwrap();
            scale.current = None;
            let mut controls = panel.controls.clone().unwrap();
            controls.actions.push((LOW, "low".into()));
            panel.set_model_search("model-test", Some(ModelSearch { opening: TOKEN, kind: ModelSearchKind::Thinking }), cx);
            panel.set_thinking_scale(Some(scale), cx);
            panel.set_controls(Some(controls), cx);
        });
        redraw(cx);
        let set_value = a11y(cx, AccessibleAction::SetValue);
        for invalid in [None, Some(ActionData::Value("0".into())), numeric(f64::NAN), numeric(1. + f64::EPSILON), numeric(-1.), numeric(3.)] {
            set_value(cx, invalid);
        }
        a11y(cx, AccessibleAction::Decrement)(cx, None); // Old endpoint behavior.
        retired_set_value(cx, numeric(2.)); // The replacement uses the same token.
        assert!(requests.borrow().is_empty());
        set_value(cx, numeric(0.));
        assert_eq!(&*requests.borrow(), &[(REVISION, LOW)]);
        a11y(cx, AccessibleAction::Increment)(cx, None);
        set_value(cx, numeric(2.));
        assert_eq!(&*requests.borrow(), &[(REVISION, LOW), (REVISION, MIDDLE), (REVISION, HIGH)]);
        assert_eq!(preview(cx), None);

        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}
