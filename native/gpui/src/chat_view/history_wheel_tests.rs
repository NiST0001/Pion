use super::*;
use gpui::{AnyWindowHandle, Context, PlatformInput, Point, Render, ScrollDelta, ScrollSource,
    TouchPhase, WindowBounds, WindowOptions, point, size};
use gpui_base::input::{Textarea, TextareaState};
use crate::sidebar::SidebarView;

struct WheelProbe {
    history: HistoryScrollInput,
    draft: Entity<TextareaState>,
    editor: SmoothScrollHandle,
    lower: ScrollHandle,
    tool: ScrollHandle,
    menu_glass: OverlayGlass,
    show_editor: bool,
    show_status: bool,
    status_scroll: ScrollHandle,
    show_menu: bool,
}

impl Render for WheelProbe {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let tool = div().id("wheel-probe-tool").absolute().top(px(50.)).left(px(32.))
            .w(px(280.)).h(px(160.)).occlude().overflow_y_scroll().track_scroll(&self.tool)
            .child(div().h(px(800.)).flex_none());
        let lower = scroll_region("wheel-probe-native", &self.lower, false,
            div().relative().h(px(800.)).flex_none().child(tool))
            .h(px(320.)).flex_none();
        let history = scroll_region_with_reading("wheel-probe-history", &self.history.handle, false,
            div().w_full().h(px(1200.)).flex_none().flex().flex_col().child(lower),
            Some(self.history.clone()));
        let handoff = self.history.clone();
        let (listener, witness) = crate::controls::wheel_boundary(move || {
            retire_history_wheel(&handoff.viewport, &handoff.smooth, handoff.scope);
        });
        let status = div().relative().w(px(200.)).h(px(60.)).flex().flex_col()
            .child(listener).child(div().h(px(25.)).flex_none())
            .child(div().id("wheel-probe-drawer").w_full().flex_1().min_h_0().occlude()
                .overflow_y_scroll().track_scroll(&self.status_scroll).child(div().h(px(180.)).flex_none()))
            .child(witness);
        div().relative().size_full().flex().flex_col().child(history)
            .when(self.show_status, |d| d.child(div().absolute().top(px(100.)).left(px(64.))
                .w(px(120.)).overflow_hidden().child(status)))
            .when(self.show_editor, |d| d.child(div().absolute().top(px(100.)).left(px(64.))
                .w(px(120.)).overflow_hidden().block_mouse_except_scroll()
                .child(div().relative().w(px(200.)).text_size(px(18.)).line_height(px(22.))
                    .child(self.editor.editor_wheel_boundary())
                    .child(Textarea::new(&self.draft))
                    .child(self.editor.wheel_listener(false, {
                        let draft = self.draft.clone();
                        move |cx| draft.read(cx).line_height()
                    })))))
            .when(self.show_menu, |d| d.child(SidebarView::row_menu_frame("Test session",
                Bounds::new(point(px(64.), px(95.)), size(px(180.), px(50.))), false, &self.menu_glass)))
    }
}

fn lines(position: Point<Pixels>, y: f32) -> ScrollEvent {
    ScrollEvent { position, delta: ScrollDelta::Lines(point(0., y)), ..Default::default() }
}

#[test]
fn mounted_textarea_owns_wheel_and_retires_only_its_chat_wheel_target() {
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        let mut fixture = None;
        let win = cx.open_window(WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(0.), px(0.)),
                size(px(500.), px(400.))))),
            ..Default::default()
        }, |window, cx| {
            let editor = SmoothScrollHandle::editor();
            let measure = editor.clone();
            let draft = cx.new(|cx| {
                let mut state = TextareaState::new(window, cx).rows(2);
                state.set_scrollbar_renderer(Some(Rc::new(move |context, window, _| {
                    let bar = Scrollbar::new(&context).axis(context.axis());
                    measure.measure_editor(context, window);
                    bar.into_any_element()
                })));
                state
            });
            let handle = ScrollHandle::new();
            let history = HistoryScrollInput {
                smooth: SmoothScrollHandle::new(handle.clone()), handle,
                owner: gpui::WeakEntity::new_invalid(),
                viewport: Rc::new(RefCell::new(HistoryViewport {
                    input_enabled: true, ..Default::default()
                })),
                editor_wheel: Some(editor.clone()), scope: 0, focus: None,
                focus_color: rgb(0xffffff), selection: None, top_inset: px(0.),
            };
            let view = cx.new(|_| WheelProbe { history, draft, editor, lower: ScrollHandle::new(),
                tool: ScrollHandle::new(), menu_glass: OverlayGlass::default(), show_editor: true, show_menu: false,
                show_status: false, status_scroll: ScrollHandle::new() });
            fixture = Some(view.clone());
            cx.new(|cx| gpui_base::Root::new(view, window, cx))
        }).unwrap();
        let fixture = fixture.unwrap();
        AnyWindowHandle::from(win).update(cx, |_, window, cx| {
            let redraw = |window: &mut Window, cx: &mut App| {
                window.refresh();
                window.draw(cx).clear(cx);
            };
            let send = |event, window: &mut Window, cx: &mut App| {
                window.dispatch_event(PlatformInput::Scroll(event), cx)
            };
            redraw(window, cx);
            let WheelProbe { history, draft, lower, tool, .. } = fixture.read(cx);
            let (history, draft, lower, tool) =
                (history.clone(), draft.clone(), lower.clone(), tool.clone());
            assert!(!history.viewport.borrow().show_metadata);
            for expected in [true, false] {
                let position = point(px(12.), px(24.));
                window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent {
                    position, button: gpui::MouseButton::Middle, click_count: 1, ..Default::default()
                }), cx);
                window.dispatch_event(PlatformInput::MouseUp(gpui::MouseUpEvent {
                    position, button: gpui::MouseButton::Middle, click_count: 1, ..Default::default()
                }), cx);
                redraw(window, cx);
                assert_eq!(history.viewport.borrow().show_metadata, expected);
            }
            let input = draft.read(cx).input_bounds();
            let inside = point(input.left() + px(24.), input.top() + px(8.));
            let clipped = point(input.left() + px(150.), inside.y);
            assert!(input.contains(&clipped), "probe must clip part of the measured Textarea");
            assert!(tool.bounds().contains(&inside) && tool.bounds().contains(&clipped));
            let seed = |window: &Window| {
                history.smooth.set_animation_enabled(true);
                assert!(history.smooth.host_wheel(&lines(inside, -3.), window));
                history.viewport.borrow_mut().wheel_to_bottom = true;
            };

            let initial = history.handle.offset();
            let gesture = history.viewport.borrow().gesture;
            seed(window);
            send(lines(inside, -1.), window, cx); // no overflow, Base normally leaves this unclaimed
            assert!(!history.viewport.borrow().wheel_to_bottom);
            assert_eq!(history.smooth.advance_host(true), (false, false));
            assert_eq!(history.handle.offset(), initial);
            assert_eq!(history.viewport.borrow().gesture, gesture);
            assert_eq!(tool.offset().y, px(0.));
            assert_eq!(lower.offset().y, px(0.));

            seed(window);
            send(lines(clipped, -1.), window, cx);
            assert!(history.viewport.borrow().wheel_to_bottom);
            assert!(tool.offset().y < px(0.), "visible tool owns the wheel outside the editor clip");
            assert_eq!(lower.offset().y, px(0.));
            let tool_y = tool.offset().y;

            draft.update(cx, |draft, cx| draft.set_value("line\n".repeat(40), window, cx));
            fixture.update(cx, |view, cx| { view.show_menu = true; cx.notify(); });
            redraw(window, cx);
            let before = draft.read(cx).scroll_offset();
            // The real menu frame covers the editor and part of the tool to
            // its right. In particular, Bubble alone would be too late to
            // prevent history's editor handoff in Capture.
            for event in [
                lines(inside, -1.),
                lines(clipped, -1.),
                ScrollEvent { position: inside, delta: ScrollDelta::Pixels(point(px(0.), px(-12.))),
                    touch_phase: TouchPhase::Moved, source: ScrollSource::Touch, ..Default::default() },
            ] {
                seed(window);
                assert!(!send(event, window, cx).propagate, "session menu consumes its wheel packets");
                assert!(history.viewport.borrow().wheel_to_bottom, "menu did not hand off to Textarea");
                assert_eq!(history.viewport.borrow().gesture, gesture);
                assert_eq!(history.handle.offset(), initial);
                assert_eq!(draft.read(cx).scroll_offset(), before);
                assert_eq!(tool.offset().y, tool_y);
                assert_eq!(lower.offset().y, px(0.));
            }
            fixture.update(cx, |view, cx| { view.show_menu = false; cx.notify(); });
            redraw(window, cx);
            for source in [ScrollSource::Pointer, ScrollSource::Touch] {
                let before = draft.read(cx).scroll_offset().y;
                seed(window);
                send(ScrollEvent { position: inside, delta: ScrollDelta::Pixels(point(px(0.), px(-12.))),
                    touch_phase: TouchPhase::Moved, source, ..Default::default() }, window, cx);
                assert_eq!(draft.read(cx).scroll_offset().y, before - px(12.));
                assert_eq!(history.smooth.advance_host(true), (false, false));
            }
            seed(window);
            send(lines(inside, 1_000.), window, cx); // clamp to the first line
            assert_eq!(draft.read(cx).scroll_offset().y, px(0.));
            seed(window);
            send(lines(inside, 1.), window, cx); // an outward packet at the edge
            assert_eq!(draft.read(cx).scroll_offset().y, px(0.));
            assert_eq!(history.smooth.advance_host(true), (false, false));
            assert_eq!(history.handle.offset(), initial);
            assert_eq!(tool.offset().y, tool_y);

            fixture.update(cx, |view, cx| { view.show_editor = false; cx.notify(); });
            redraw(window, cx);
            seed(window);
            send(lines(inside, -1.), window, cx);
            assert!(history.viewport.borrow().wheel_to_bottom, "parked editor's old bounds cannot claim input");
            assert!(tool.offset().y < tool_y);
            fixture.update(cx, |view, cx| { view.show_status = true; cx.notify(); });
            redraw(window, cx);
            let status = fixture.read(cx).status_scroll.clone();
            let header = point(px(88.), px(110.));
            let drawer = point(px(88.), px(139.));
            let status_clipped = point(px(205.), drawer.y);
            let tool_before = tool.offset();
            for (position, source, dy) in [
                (header, ScrollSource::Pointer, -12.),
                (drawer, ScrollSource::Pointer, -12.),
                (drawer, ScrollSource::Touch, -12.),
                (drawer, ScrollSource::Touch, 500.),
                (drawer, ScrollSource::Pointer, 12.),
            ] {
                seed(window);
                let packet = ScrollEvent { position, delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
                    touch_phase: TouchPhase::Moved, source, ..Default::default() };
                assert!(!send(packet, window, cx).propagate);
                assert_eq!(history.smooth.advance_host(true), (false, false));
                assert!(!history.viewport.borrow().wheel_to_bottom);
                assert_eq!(history.viewport.borrow().gesture, gesture);
                assert_eq!(tool.offset(), tool_before);
                assert_eq!(lower.offset().y, px(0.));
                if position == drawer && dy < 0. { assert!(status.offset().y < px(0.)); }
            }
            seed(window);
            send(lines(status_clipped, -1.), window, cx);
            assert!(history.viewport.borrow().wheel_to_bottom);
            assert!(tool.offset().y < tool_before.y);
            send(lines(point(px(350.), inside.y), -1.), window, cx);
            assert!(lower.offset().y < px(0.), "chat area outside editor and tool still scrolls");
        }).unwrap();
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}
