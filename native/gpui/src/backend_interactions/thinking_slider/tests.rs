use super::*;
use gpui::{AnyWindowHandle, KeyDownEvent, KeyUpEvent, MouseDownEvent, PlatformInput, TouchEvent, TouchId, WindowOptions, point};
use std::cell::RefCell;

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
                .child(CommandDrawer { panel: self.panel.clone(), interactive: self.interactive, viewport_height: 180. }))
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
fn filament_rises_with_real_levels_and_sleeps_at_off() {
    let scale = ThinkingScale { token: TOKEN, snapshot: "runtime".into(),
        levels: ["off", "low", "high", "max"].into_iter().enumerate().map(|(i, s)| (i, s.into())).collect(),
        current: Some(0), desired: None, confirmed: None };
    let ruler = Ruler::new(&scale);
    let stops = [0, 1, 2, 3].map(|i| Filament::new(&scale, ruler.fraction(i), 0., true));
    assert_eq!(stops[0].power(), 0.);
    assert!(stops.windows(2).all(|p| p[0].height() < p[1].height() && p[0].power() < p[1].power()));
    let hot = Filament::new(&scale, 1., 1., true);
    assert!(hot.height() < 36. && hot.ink().g > stops[3].ink().g);
    assert!(hot.power() > stops[3].power() && hot.power() <= 0.071);
    assert!((stops[3].power() - 0.056).abs() < 1e-6);
    assert_eq!(hot.heat(), 1.);
    let bounds = Bounds::new(gpui::point(px(42.), px(0.)), gpui::size(px(90.), px(36.)));
    assert_eq!(stops[1].center(bounds), gpui::point(px(72.), px(18.)));
    let only = ThinkingScale { levels: vec![(0, "off".into())], ..scale };
    assert_eq!(Filament::new(&only, 0.5, 1., true).power(), 0.);
}

#[test]
fn dust_advances_toward_the_displayed_star_and_stays_in_the_lit_span() {
    use star_track::dust;
    assert_eq!(dust(0., 1.).count(), 0);
    for span in [11., 180., 870.] {
        let frame: Vec<_> = dust(span, 0.).collect();
        assert_eq!(frame, dust(span, 0.).collect::<Vec<_>>());
        for ((x, y, side, gain), (next, ..)) in frame.into_iter().zip(dust(span, 0.01)) {
            assert!(x >= side * 0.5 && x + side * 0.5 <= span && next > x);
            assert!(y.abs() < 16. && (0. ..=1.).contains(&gain));
        }
    }
    // Moving the handle reveals or conceals pixels; it never moves the surviving ones.
    let full: Vec<_> = dust(540., 3.).collect();
    let short: Vec<_> = dust(239., 3.).collect();
    assert!(short.len() >= 2);
    for (x, y, side, _) in short {
        assert!(full.iter().any(|&(a, b, c, _)| (a,b,c) == (x,y,side)));
    }
    assert_eq!(rail_height(0.), px(36.));
    assert_eq!(rail_height(240.), px(108.));
}

#[test]
fn star_track_measures_live_lights_only_on_the_covered_side_and_retires_them() {
    use crate::controls::content_glass;
    use pion_raytrace_lab::{glass_surface::GlassPose, ui_material::UiLightShape};
    struct Probe(content_glass::Frame, f64, f32);
    impl Render for Probe {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let cursor = Filament { x: self.2, level: self.2, hover: 0., lamp: true };
            let rail = Ruler(5).rail(div(), NativePalette::default(), Some(cursor), self.1, Vec::new()).h(rail_height(240.));
            content_glass::collect(div().w(px(400.)).ml(px(50.)).child(rail), self.0.clone(), true)
        }
    }
    gpui_platform::headless().run(|cx| {
        let frame = content_glass::Frame::default();
        let bounds = Bounds::new(point(px(0.), px(0.)), gpui::size(px(500.), px(128.)));
        let options = WindowOptions { window_bounds: Some(gpui::WindowBounds::Windowed(bounds)), ..Default::default() };
        let win = cx.open_window(options, |_, cx| cx.new(|_| Probe(frame.clone(), 0., 0.5))).unwrap();
        AnyWindowHandle::from(win).update(cx, |view, window, cx| {
            let view = view.downcast::<Probe>().ok().unwrap();
            let draw = |seconds, x, enabled, reduced, window: &mut Window, cx: &mut App| {
                view.update(cx, |probe, _| { probe.1 = seconds; probe.2 = x; });
                frame.borrow_mut().lighting = enabled;
                cx.set_reduce_motion(reduced);
                window.refresh();
                window.draw(cx).clear(cx);
            };
            draw(0., 0.5, true, false, window, cx);
            let lit = frame.borrow().lights.clone();
            let axis = lit.iter().find(|l| matches!(l.shape, UiLightShape::Segment { end, .. } if l.center[1] == end[1])).unwrap();
            let UiLightShape::Segment { end, stroke } = axis.shape else { unreachable!() };
            assert_eq!((axis.center[0] - stroke * 0.5, end[0] + stroke * 0.5), (50., 250.));
            let stops: Vec<_> = lit.iter().filter(|l| matches!(l.shape, UiLightShape::Disc { radius } if radius > 2.))
                .map(|l| l.center[0]).collect();
            assert_eq!(stops, [50., 150.]);
            assert!(lit.iter().all(|l| l.center[0] < 300. && l.power > 0.));
            let pose = frame.borrow().poses.clone();
            assert_eq!(pose[0].1, GlassPose::STAR);
            draw(2.875, 0.5, true, false, window, cx);
            assert_eq!(frame.borrow().poses, pose, "dust moves without changing the glass");
            assert_ne!(frame.borrow().lights, lit);
            draw(2.875, 0.5, false, false, window, cx);
            assert!(frame.borrow().lights.is_empty());
            assert_eq!(frame.borrow().poses, pose);
            draw(2.875, 0.5, true, true, window, cx);
            assert_eq!(frame.borrow().poses, pose);
            let fixed = frame.borrow().lights.clone();
            assert!(fixed.len() < lit.len());
            draw(4., 0.5, true, true, window, cx);
            assert_eq!(frame.borrow().lights, fixed);
            draw(4., 1. / 400., true, false, window, cx);
            let first = frame.borrow().lights[0];
            assert_eq!(first.center[0], 50.5);
            assert!(matches!(first.shape, UiLightShape::Disc { radius: 0.5 }));
            draw(4., 0., true, false, window, cx);
            assert!(frame.borrow().lights.is_empty());
        }).unwrap();
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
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
                    levels: vec![(6, "low".into()), (9, "medium".into()), (2, "high".into())], current: Some(0), desired: None, confirmed: None }), cx);
                panel.set_controls(Some(WorkspaceControls { revision: REVISION, auth_revision: 0, history_pending: false,
                    model_label: Some("选择思考等级".into()), model_actions_enabled: true, model_choices_enabled: true,
                    resume_label: None, auth_label: None, auth_text: None, queue_detail: None,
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
        let preview = |cx: &App| panel.read(cx).thinking_slider.as_ref().unwrap().preview();
        let displayed = |cx: &App| panel.read(cx).thinking_slider.as_ref().unwrap().display_position();
        let project = |cx: &mut App, current: Option<usize>, desired: Option<usize>| panel.update(cx, |panel, cx| {
            let mut scale = panel.thinking_scale.clone().unwrap();
            let mut controls = panel.controls.clone().unwrap();
            scale.current = current;
            scale.desired = desired;
            controls.actions.truncate(1);
            controls.actions.extend(scale.levels.iter().enumerate().map(|(position, (index, level))| {
                let action = if desired.is_none() && current == Some(position) {
                    ModelAction::Current(*index)
                } else { ModelAction::Choose(*index) };
                (WorkspaceAction::Model(TOKEN, action), level.clone().into())
            }));
            panel.set_controls(Some(controls), cx);
            panel.set_thinking_scale(Some(scale), cx);
        });
        let slider_node = |window: &mut Window, cx: &mut App| panel.update(cx, |panel, cx| {
            let slider = panel.thinking_slider.as_ref().unwrap();
            // Linux headless has no AccessKit adapter. Resolve the production
            // indicator and inspect the same Element metadata GPUI prepaints.
            let element = slider.indicator(rgb(0xffffff), cx)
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
        assert_eq!(bounds.size.height, px(55.), "short drawer fits the ruler on its first layout");
        let at = |fraction| point(bounds.left() + bounds.size.width * fraction, bounds.center().y);
        let low = at(0.12_f32);
        let middle = at(0.54_f32);
        let high = at(0.89_f32);
        let outside = at(1.35_f32);

        // Start on the outside halves of both end stars. The indicator still
        // maps the first and last centres to the exact min and max values.
        let left = point(bounds.left() - px(7.), bounds.center().y);
        let right = point(bounds.right() + px(7.), bounds.center().y);
        send(cx, down(left));
        assert_eq!(preview(cx), Some(0));
        send(cx, up(left));
        assert!(requests.borrow().is_empty());
        send(cx, down(left));
        send(cx, drag(middle));
        assert_eq!(preview(cx), Some(1));
        send(cx, up(right));
        assert_eq!(&*requests.borrow(), &[(REVISION, HIGH)]);
        project(cx, Some(2), None);
        redraw(cx);
        send(cx, down(right));
        assert_eq!(preview(cx), Some(2));
        send(cx, up(right));
        send(cx, touch(TouchPhase::Started, right));
        send(cx, touch(TouchPhase::Moved, middle));
        assert_eq!(preview(cx), Some(1));
        send(cx, touch(TouchPhase::Ended, left));
        assert_eq!(&*requests.borrow(), &[(REVISION, HIGH), (REVISION, LOW)]);
        requests.borrow_mut().clear();
        project(cx, Some(0), None);
        redraw(cx);

        let set_value = a11y(cx, AccessibleAction::SetValue);
        set_value(cx, numeric(0.)); // Already confirmed.
        send(cx, down(middle));
        set_value(cx, numeric(2.)); // A11y must leave the pointer gesture alone.
        assert_eq!(preview(cx), Some(1));
        assert!(requests.borrow().is_empty(), "Change only updates the local preview");
        win.update(cx, |_, window, cx| {
            assert!(root.read(cx).editor.is_focused(window));
            let node = slider_node(window, cx);
            assert_eq!(node.label(), Some("思考强度 · medium"));
            assert_eq!(node.numeric_value(), Some(1.));
            assert_eq!(panel.read(cx).thinking_slider.as_ref().unwrap().scale.current, Some(0));
        }).unwrap();
        win.update(cx, |_, window, cx| {
            window.dispatch_event(up(middle), cx);
            assert_eq!(displayed(cx), Some(1), "release holds before WorkspaceRequest adoption");
            window.dispatch_event(up(middle), cx);
        }).unwrap();
        assert_eq!(&*requests.borrow(), &[(REVISION, MIDDLE)]);
        assert_eq!(preview(cx), None);
        assert_eq!(displayed(cx), Some(1));
        project(cx, Some(0), None);
        assert_eq!(displayed(cx), Some(0), "unchanged host projection consumes a rejected local choice");

        // Multiple real packets may arrive inside one GPUI update. A queued
        // component Release from the first drag must leave the next one alone.
        redraw(cx);
        requests.borrow_mut().clear();
        win.update(cx, |_, window, cx| {
            for packet in [down(middle), up(middle), down(high)] { window.dispatch_event(packet, cx); }
            project(cx, Some(0), None); // Publication ahead of action delivery has yet to adopt the release.
        }).unwrap();
        assert_eq!(preview(cx), Some(2));
        assert_eq!(&*requests.borrow(), &[(REVISION, MIDDLE)]);
        send(cx, up(high));
        assert_eq!(&*requests.borrow(), &[(REVISION, MIDDLE), (REVISION, HIGH)]);
        assert_eq!(preview(cx), None);
        assert_eq!(displayed(cx), Some(2));
        project(cx, Some(0), None);

        // Retirement between the admitted release and effect delivery must
        // discard the choice even when the workspace token stays the same.
        requests.borrow_mut().clear();
        win.update(cx, |_, window, cx| {
            window.dispatch_event(down(high), cx);
            window.dispatch_event(up(high), cx);
            CommandDrawer::retire(&panel, cx);
        }).unwrap();
        assert!(requests.borrow().is_empty());
        redraw(cx);
        assert_eq!(preview(cx), None);
        send(cx, down(middle));
        send(cx, up(middle));
        assert_eq!(&*requests.borrow(), &[(REVISION, MIDDLE)]);

        redraw(cx);
        send(cx, down(low));
        redraw(cx); // a preview frame must keep ownership of the ongoing drag
        send(cx, drag(middle));
        assert_eq!(preview(cx), Some(1));
        assert_eq!(requests.borrow().len(), 1);
        send(cx, up(outside)); // release coordinate wins, even past the track's hitbox
        assert_eq!(&*requests.borrow(), &[(REVISION, MIDDLE), (REVISION, HIGH)]);
        requests.borrow_mut().clear();
        panel.update(cx, |panel, cx| {
            let mut scale = panel.thinking_scale.clone().unwrap();
            assert!(panel.thinking_slider.as_ref().unwrap().bursts.is_empty());
            scale.current = Some(2);
            scale.confirmed = Some(101);
            panel.set_thinking_scale(Some(scale.clone()), cx);
            panel.set_thinking_scale(Some(scale), cx);
        });
        project(cx, Some(2), None);
        redraw(cx);
        assert_eq!(panel.read(cx).thinking_slider.as_ref().unwrap().bursts.len(), 1);

        send(cx, touch(TouchPhase::Started, low));
        send(cx, touch(TouchPhase::Moved, middle));
        assert_eq!(preview(cx), Some(1));
        assert!(requests.borrow().is_empty());
        send(cx, touch(TouchPhase::Cancelled, middle));
        assert_eq!(preview(cx), None);
        assert_eq!(displayed(cx), Some(2));
        assert!(requests.borrow().is_empty());
        send(cx, touch(TouchPhase::Started, low));
        send(cx, touch(TouchPhase::Moved, middle));
        send(cx, touch(TouchPhase::Ended, middle));
        assert_eq!(&*requests.borrow(), &[(REVISION, MIDDLE)]);
        requests.borrow_mut().clear();
        project(cx, Some(0), None);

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
            assert_eq!(node.label(), Some("思考强度 · low"));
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

        panel.update(cx, |panel, cx| panel.set_model_search("model-test", Some(ModelSearch {
            opening: TOKEN, kind: ModelSearchKind::Thinking,
        }), cx));
        project(cx, None, None);
        redraw(cx);
        win.update(cx, |_, window, cx| {
            assert!(panel.read(cx).thinking_slider.as_ref().unwrap().readout().is_none());
            let node = slider_node(window, cx);
            assert_eq!(node.label(), Some("思考强度"));
            assert_eq!(node.numeric_value(), None);
        }).unwrap();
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
        requests.borrow_mut().clear();

        project(cx, Some(0), None);
        redraw(cx);
        let (state, focus, origin) = {
            let slider = panel.read(cx).thinking_slider.as_ref().unwrap();
            (slider.state.clone(), slider.focus.clone(), slider.origin())
        };
        win.update(cx, |_, window, cx| {
            root.read(cx).editor.clone().focus(window, cx);
            window.focus_next(cx);
            assert!(focus.is_focused(window));
        }).unwrap();
        redraw(cx);
        let right = Keystroke::parse_with_os("right", cx.platform_info().os).unwrap();
        let step = |cx: &mut App| {
            send(cx, PlatformInput::KeyDown(KeyDownEvent { keystroke: right.clone(), is_held: false, prefer_character_input: false }));
            send(cx, PlatformInput::KeyUp(KeyUpEvent { keystroke: right.clone() }));
        };
        // A/B/C: a key steps from the desired stop during A. C can even
        // reselect the SDK's old stop, and its drag survives A's ACK.
        step(cx);
        assert_eq!(displayed(cx), Some(1));
        project(cx, Some(0), Some(1));
        redraw(cx);
        step(cx);
        assert_eq!(displayed(cx), Some(2));
        project(cx, Some(0), Some(2));
        redraw(cx);
        send(cx, down(low));
        assert_eq!(preview(cx), Some(0));
        let hover = panel.read(cx).thinking_slider.as_ref().unwrap().hover.observed.clone();
        project(cx, Some(1), Some(2));
        redraw(cx);
        assert_eq!(preview(cx), Some(0));
        assert!(Rc::ptr_eq(&hover, &panel.read(cx).thinking_slider.as_ref().unwrap().hover.observed));
        send(cx, up(low));
        assert_eq!(displayed(cx), Some(0));
        project(cx, Some(1), Some(0));
        redraw(cx);
        assert_eq!(&*requests.borrow(), &[(REVISION, MIDDLE), (REVISION, HIGH), (REVISION, LOW)]);
        assert!(panel.read(cx).thinking_slider.as_ref().unwrap().is_origin(origin));
        assert_eq!(state.read(cx).bounds(), bounds);

        project(cx, Some(2), Some(0)); // B ACK leaves C onscreen.
        redraw(cx);
        win.update(cx, |_, window, cx| {
            assert!(focus.is_focused(window));
            let node = slider_node(window, cx);
            assert_eq!(node.label(), Some("思考强度 · low"));
            assert_eq!(node.numeric_value(), Some(0.));
            assert!(node.supports_action(AccessibleAction::SetValue));
        }).unwrap();
        assert_eq!(state.read(cx).value().end(), 0.);
        send(cx, down(middle));
        hover.set(true);
        win.update(cx, |_, window, cx| root.read(cx).editor.clone().focus(window, cx)).unwrap();
        redraw(cx);
        assert!(!panel.read(cx).thinking_slider.as_ref().unwrap().hover.observed.get());
        send(cx, up(middle));
        assert_eq!(preview(cx), None);
        assert_eq!(displayed(cx), Some(0)); // focus-out drops just the gesture
        assert_eq!(requests.borrow().len(), 3);

        project(cx, Some(2), None); // Ordinary C failure restores the actual SDK value.
        redraw(cx);
        assert_eq!(displayed(cx), Some(2));
        assert_eq!(state.read(cx).value().end(), 2.);
        win.update(cx, |_, window, cx| assert!(root.read(cx).editor.is_focused(window))).unwrap();
        step(cx);
        assert_eq!(requests.borrow().len(), 3);
        send(cx, down(low));
        send(cx, up(low)); // A deliberate new choice remains eligible after failure.
        assert_eq!(&*requests.borrow(), &[(REVISION, MIDDLE), (REVISION, HIGH), (REVISION, LOW), (REVISION, LOW)]);
        project(cx, Some(2), Some(0));
        project(cx, Some(0), None); // ACK adopts the same visible choice.
        redraw(cx);
        assert_eq!(displayed(cx), Some(0));
        let slider = panel.read(cx).thinking_slider.as_ref().unwrap();
        assert_eq!(slider.state, state);
        assert_eq!(slider.focus, focus);

        let stale_set_value = a11y(cx, AccessibleAction::SetValue);
        panel.update(cx, |panel, cx| {
            panel.pause_picker_input(); // Window loss or a masked drawer retires old inputs in place.
            cx.notify();
        });
        stale_set_value(cx, numeric(2.));
        redraw(cx);
        assert_eq!(displayed(cx), Some(0));
        assert_eq!(panel.read(cx).thinking_slider.as_ref().unwrap().focus, focus);
        assert_eq!(requests.borrow().len(), 4);

        panel.update(cx, |panel, cx| panel.set_model_search("model-test", Some(ModelSearch {
            opening: TOKEN + 2, kind: ModelSearchKind::Thinking,
        }), cx));
        redraw(cx);
        let reopened = panel.read(cx).thinking_slider.as_ref().unwrap().focus.clone();
        assert_ne!(reopened, focus);
        let mut changed_selection = panel.read(cx).controls.clone().unwrap();
        changed_selection.revision += 1;
        panel.update(cx, |panel, cx| panel.set_controls(Some(changed_selection), cx));
        redraw(cx);
        assert_ne!(panel.read(cx).thinking_slider.as_ref().unwrap().focus, reopened);

        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}
