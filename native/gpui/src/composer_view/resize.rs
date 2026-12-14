//! A grip on the existing shell; the editor and detail keep separate sizes.
use super::*;
use gpui::{MouseButton, MouseMoveEvent, MouseUpEvent, MouseExitEvent};

#[derive(Default)]
pub(super) struct Sizing {
    pub editor: Option<f32>,
    detail: Option<f32>,
    pub drag: Option<Drag>,
}

#[derive(Clone, Copy)]
pub(super) struct Drag { expanded: bool, scope: u64, y: Pixels, initial: f32 }

impl Sizing {
    pub fn detail(&self, default: f32, spare: f32) -> f32 {
        if default > 0. { self.detail.unwrap_or(default).min(spare) } else { 0. }
    }

    fn update(&mut self, y: Pixels, min: f32, max: f32) {
        let Some(drag) = self.drag else { return };
        let value = (drag.initial + (drag.y - y).as_f32()).clamp(min, max);
        if drag.expanded { self.detail = Some(value); } else { self.editor = Some(value); }
    }

    pub fn handle(&mut self, expanded: bool, current: f32, min: f32, max: f32, scope: u64,
        forced: bool, indicator: Option<run_indicator::Indicator>, window: &mut Window, cx: &mut Context<MainView>) -> impl IntoElement + use<> {
        if self.drag.is_some_and(|drag| drag.scope != scope || drag.expanded != expanded) { self.drag = None; }
        let id = ElementId::from("composer-resize");
        let palette = if forced { crate::theme::NativePalette::Contrast } else { crate::theme::NativePalette::DivisionDark };
        let grip = div().id(id.clone()).relative().w(px(92.))
            .when(indicator.is_some(), |grip| grip.w(gpui::relative(0.78)).max_w(px(320.)))
            .h(px(indicator.map_or(10., |i| i.height))).flex().items_center().justify_center().cursor(gpui::CursorStyle::ResizeUpDown)
            .on_mouse_down(MouseButton::Left, cx.listener(move |view, e: &gpui::MouseDownEvent, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
                view.status_press = None;
                view.sizing.drag = Some(Drag { expanded, scope, y: e.position.y, initial: current });
                cx.notify();
            }));
        let (grip, gain) = crate::p4_models::panel_style::feedback(grip, id, scope, true, palette, window, cx);
        let owner = cx.weak_entity();
        let grip = grip.when_some(indicator, |grip, i| grip
                .role(gpui::Role::Group).aria_label(if i.busy { "会话运行中，拖动调整高度" } else { "会话空闲，拖动调整高度" })
                .child(i.paint(gain, forced)))
            .when(indicator.is_none(), |grip| grip.child(div().rounded_full().w(px(48.)).h(px(3.))
                .bg(rgb(0xffffff).opacity(if forced { 1. } else { 0.32 + 0.58 * gain }))))
            .child(canvas(|_, _, _| (), move |_, _, window, _| {
                let change = move |y: Option<Pixels>, end: bool, cx: &mut App| owner.update(cx, |view, cx| {
                    if view.sizing.drag.is_none() { return false; }
                    if let Some(y) = y { view.sizing.update(y, min, max); }
                    if end { view.sizing.drag = None; }
                    cx.notify();
                    true
                }).unwrap_or(false);
                let motion = change.clone();
                window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                    if phase.capture() && motion(e.dragging().then_some(e.position.y), !e.dragging(), cx) { cx.stop_propagation(); }
                });
                let release = change.clone();
                window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
                    if phase.capture() && e.button == MouseButton::Left && release(Some(e.position.y), true, cx) { cx.stop_propagation(); }
                });
                window.on_mouse_event(move |_: &MouseExitEvent, phase, _, cx| {
                    if phase.capture() { change(None, true, cx); }
                });
            }).absolute().inset_0());
        div().absolute().top_0().left_0().w_full().flex().justify_center().child(grip)
    }
}

#[test]
fn independent_heights_respect_available_space_without_losing_the_drag() {
    let mut sizing = Sizing::default();
    for (expanded, initial, dy) in [(false, 58., 80.), (true, 288., 140.)] {
        sizing.drag = Some(Drag { expanded, scope: 1, y: px(500.), initial });
        sizing.update(px(500. - dy), 58., 600.);
    }
    assert_eq!(sizing.editor, Some(138.));
    assert_eq!(sizing.detail(180., 180.), 180.);
    assert_eq!(sizing.detail(288., 500.), 428.);
    assert_eq!(sizing.detail(0., 24.), 0.);
}
