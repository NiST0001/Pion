//! Preserve Button's own layout (including the compact header buttons). Register
//! its focus, accessibility and pointer targets only within the scroll aperture.
use gpui::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId,
    IntoElement, LayoutId, Pixels, Window,
};
use gpui_base::Button;

pub(in crate::sidebar) trait ClipAction {
    fn in_scroll_clip(self) -> VisibleAction;
}

type VisibilityGate = fn(Bounds<Pixels>, Bounds<Pixels>) -> bool;

pub(in crate::sidebar) struct VisibleAction(AnyElement, Option<VisibilityGate>);

impl ClipAction for Button {
    fn in_scroll_clip(self) -> VisibleAction { VisibleAction(self.into_any_element(), None) }
}

impl VisibleAction {
    pub(in crate::sidebar) fn with_gate(mut self, gate: VisibilityGate) -> Self {
        self.1 = Some(gate);
        self
    }
}

impl IntoElement for VisibleAction {
    type Element = Self;
    fn into_element(self) -> Self { self }
}

impl Element for VisibleAction {
    type RequestLayoutState = ();
    type PrepaintState = bool;

    fn id(&self) -> Option<ElementId> { None }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> { None }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        (self.0.request_layout(window, cx), ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) -> bool {
        let clip = window.content_mask().bounds;
        let visible = !clip.intersect(&bounds).is_empty() && self.1.is_none_or(|gate| gate(bounds, clip));
        if visible { self.0.prepaint(window, cx); }
        visible
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), visible: &mut bool, window: &mut Window, cx: &mut App) {
        if *visible { self.0.paint(window, cx); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{AnyWindowHandle, Context, FocusHandle, WindowOptions, div, prelude::*, px};

    struct Actions([FocusHandle; 3], bool);
    impl Render for Actions {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let (height, ys, size) = if self.1 { (240., [8., 193., 130.], 48.) } else { (60., [0., 70., 32.], 24.) };
            let mut clip = div().relative().w(px(180.)).h(px(height)).overflow_hidden();
            for (i, y) in ys.into_iter().enumerate() {
                let action = Button::new(("action", i)).track_focus(&self.0[i])
                    .absolute().top(px(y)).size(px(size)).child("项").in_scroll_clip();
                clip = clip.child(if self.1 { action.with_gate(crate::sidebar::bot_button_visible) } else { action });
            }
            clip
        }
    }

    #[test]
    fn traversal_skips_the_action_outside_the_displayed_clip() { verify_traversal(false); }

    #[test]
    fn traversal_skips_the_dark_bot_but_keeps_a_partially_dimmed_one() { verify_traversal(true); }

    fn verify_traversal(fade: bool) {
        gpui_platform::headless().run(move |cx| {
            gpui_base::init(cx);
            let handles = [(); 3].map(|_| cx.focus_handle());
            let window = cx.open_window(WindowOptions::default(), |_, cx| cx.new(|_| Actions(handles.clone(), fade))).unwrap();
            AnyWindowHandle::from(window).update(cx, |_, window, cx| {
                window.draw(cx).clear(cx);
                window.focus(&handles[0], cx);
                window.focus_next(cx);
                assert!(handles[2].is_focused(window));
                window.focus_prev(cx);
                assert!(handles[0].is_focused(window));
            }).unwrap();
            cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
        });
    }
}
