use super::*;
use gpui::{AnyElement, AnyWindowHandle, Bounds, Context, Pixels, Render, WindowBounds, WindowOptions, bounds, point, size};

struct PreviewOrder {
    state: Rc<RefCell<State>>,
    order: Rc<RefCell<Vec<&'static str>>>,
}
impl Render for PreviewOrder {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let crop = bounds(point(px(120.), px(191.)), size(px(280.), px(112.)));
        let before = self.order.clone();
        let body = self.order.clone();
        let end = self.order.clone();
        let composer = self.order.clone();
        let preview = self.order.clone();
        let state = self.state.clone();
        div().relative().size_full()
            .child(canvas(|_, _, _| (), move |_, _, window, _| {
                before.borrow_mut().push("begin");
                gpui_wgpu::paint_foreground_glass_barrier(window, crop, false);
            }).absolute().inset_0())
            .child(canvas(|_, _, _| (), move |_, _, _, _| body.borrow_mut().push("body")).absolute().inset_0())
            .child(gpui::deferred(canvas(move |_, window, cx| {
                let mut element = preview_overlay(state.clone()).into_any_element();
                let viewport = window.viewport_size();
                element.prepaint_as_root(point(px(0.), px(0.)),
                    size(gpui::AvailableSpace::Definite(viewport.width), gpui::AvailableSpace::Definite(viewport.height)), window, cx);
                element
            }, move |_, mut element: AnyElement, window, cx| {
                preview.borrow_mut().push("preview");
                element.paint(window, cx);
            }).absolute().inset_0().size_full()))
            .child(canvas(|_, _, _| (), move |_, _, window, _| {
                end.borrow_mut().push("end");
                gpui_wgpu::paint_foreground_glass_barrier(window, crop, true);
            }).absolute().inset_0())
            .child(canvas(|_, _, _| (), move |_, _, _, _| composer.borrow_mut().push("composer")).absolute().inset_0())
    }
}

#[test]
fn deferred_preview_paints_after_popup_donor_span_and_sharp_composer() {
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        let state = Rc::new(RefCell::new(State::default()));
        state.borrow_mut().pane_bounds = Some(Bounds::<Pixels>::new(point(px(120.), px(91.)), size(px(560.), px(389.))));
        state.borrow_mut().preview = Some(Preview { ordinal: 5, count: 25, snippet: "synthetic preview text".into(),
            top: 100., width: 280., height: 112., forced: false });
        let order = Rc::new(RefCell::new(Vec::new()));
        let draw_order = order.clone();
        let draw_state = state.clone();
        let window = cx.open_window(WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds(point(px(0.), px(0.)), size(px(680.), px(480.))))),
            ..Default::default()
        }, |_, cx| cx.new(|_| PreviewOrder { state, order })).unwrap();
        AnyWindowHandle::from(window).update(cx, |_, window, cx| {
            for _ in 0..2 {
                draw_order.borrow_mut().clear();
                window.refresh(); window.draw(cx).clear(cx);
                assert_eq!(&*draw_order.borrow(), &["begin", "body", "end", "composer", "preview"]);
            }
            // The headless platform is explicitly hidden; it publishes no optical
            // face. Retirement still clears the bound cell rather than replacing it.
            draw_state.borrow_mut().retire_effects();
            assert!(draw_state.borrow().preview.is_none());
            assert!(draw_state.borrow().preview_glass.get().is_none());
        }).unwrap();
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}
