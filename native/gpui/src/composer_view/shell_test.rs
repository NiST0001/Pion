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
