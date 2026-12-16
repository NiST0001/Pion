use super::*;
use gpui::{AnyWindowHandle, FocusHandle, WindowBounds, WindowOptions, bounds, size};

use crate::controls::content_glass;

struct RequestLayers(content_glass::Frame);
impl gpui::Global for RequestLayers {}

struct Page(Entity<MainView>);
impl Render for Page {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The headless platform reports Hidden by design. Exercise the visible
        // page's actual layout; all input and animation gates retain their owners.
        let pane = self.0.read(cx).pane_height;
        let layout = self.0.update(cx, |main, cx| main.layout_page(true, window, cx));
        let layout = match cx.try_global::<RequestLayers>() {
            Some(layers) => content_glass::collect(layout, layers.0.clone(), true).into_any_element(),
            None => layout.into_any_element(),
        };
        let top = TOPBAR_RESERVE + if pane.is_some() { 32. } else { 0. };
        div().size_full().flex().flex_col().child(div().h(px(top)).flex_none()).child(layout)
            .when_some(pane, |d, height| {
                d.child(div().h(px(window.viewport_size().height.as_f32() - top - height)).flex_none())
            })
            .when(self.0.read(cx).headless_picker_input.is_some(), |page| page.capture_key_down(cx.listener(
                |this, event: &gpui::KeyDownEvent, window, cx| {
                    this.0.update(cx, |main, cx| main.model_search_key(event, window, cx));
                }
            )))
    }
}

mod editor;
mod focus;
mod history_navigation_test;
mod overlays;
mod picker;

#[test]
fn run_indicator_click_toggles_activity_from_either_style_and_drag_only_resizes() {
    use crate::{backend_chat::RunPhase, chat_view::SessionControls};
    use gpui::{MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput};
    with_composer_options(WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds(point(px(0.), px(0.)), size(px(1024.), px(760.))))),
        ..Default::default()
    }, |main, window, cx| {
        let route = "session:run-indicator";
        main.update(cx, |view, cx| {
            view.set_chat_context(false, route, CHAT_TAB, window, cx);
            view.set_oneiron(true, false, window, cx);
            view.set_session_controls(route, SessionControls { revision: 1, phase: RunPhase::Thinking, ..Default::default() });
            view.set_backend_status(route, "", true);
            view.chat.advance_status(0., false, true, None);
        });
        let press = |moves: &[f32], window: &mut Window, cx: &mut App| {
            window.refresh(); window.draw(cx).clear(cx);
            let shell = main.read(cx).bounds.borrow().unwrap().bounds;
            let position = point(shell.center().x, shell.top() + px(14.));
            let button = MouseButton::Left;
            window.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { position, ..Default::default() }), cx);
            window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent { position, button, click_count: 1, ..Default::default() }), cx);
            assert!(main.read(cx).sizing.drag.is_some());
            window.refresh(); window.draw(cx).clear(cx);
            let start = position;
            let mut position = start;
            for &dy in moves {
                position = start - point(px(0.), px(dy));
                window.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { position, pressed_button: Some(button), ..Default::default() }), cx);
                window.refresh(); window.draw(cx).clear(cx);
            }
            window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent { position, button, click_count: 1, ..Default::default() }), cx);
            assert!(main.read(cx).sizing.drag.is_none());
        };
        press(&[1.], window, cx);
        assert!(main.read(cx).chat.backend_drawer_open());
        press(&[], window, cx);
        assert!(!main.read(cx).chat.persistent_detail_requested());
        assert!(main.read(cx).sizing.editor.is_none());
        main.update(cx, |view, cx| {
            view.set_run_style(RunStyle::Pixels, cx);
            view.toggle_queue(window, cx);
        });
        // Even a drag released right back on the button must leave the queue selected.
        press(&[10., 0.], window, cx);
        assert!(main.read(cx).chat.queue_selected());
        press(&[], window, cx);
        assert!(main.read(cx).chat.backend_drawer_open() && !main.read(cx).chat.queue_selected());
        press(&[], window, cx);
        assert!(!main.read(cx).chat.persistent_detail_requested());
        press(&[48.], window, cx);
        assert!(!main.read(cx).chat.persistent_detail_requested());
        assert!(main.read(cx).sizing.editor.is_some_and(|height| height > COMPOSER_MIN_HEIGHT));
    });
}

fn with_backend_composer(test: impl FnOnce(&Entity<MainView>, &mut Window, &mut App) + 'static) {
    with_composer_options(WindowOptions::default(), test)
}

fn with_composer_options(options: WindowOptions, test: impl FnOnce(&Entity<MainView>, &mut Window, &mut App) + 'static) {
    with_composer_page(options, true, test);
}

fn with_composer_page(options: WindowOptions, backend: bool, test: impl FnOnce(&Entity<MainView>, &mut Window, &mut App) + 'static) {
    gpui_platform::headless().run(move |cx| {
        gpui_base::init(cx);
        let mut main = None;
        let win = cx.open_window(options, |window, cx| {
            let view = cx.new(|cx| MainView::new(window, cx, Default::default(), Default::default(), Picker::default(), false, Default::default()));
            view.update(cx, |view, cx| {
                view.headless_picker_input = Some(true);
                if backend { view.enable_backend_composer(window, cx); }
            });
            main = Some(view.clone());
            let root = cx.new(|_| Page(view));
            cx.new(|cx| gpui_base::Root::new(root, window, cx))
        }).unwrap();
        AnyWindowHandle::from(win).update(cx, |_, window, cx| test(&main.unwrap(), window, cx)).unwrap();
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}
