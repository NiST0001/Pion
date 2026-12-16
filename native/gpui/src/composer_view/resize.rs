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
pub(super) struct Drag { expanded: bool, scope: u64, start: gpui::Point<Pixels>, initial: f32, moved: bool }

impl Sizing {
    pub fn detail(&self, default: f32, spare: f32) -> f32 {
        if default > 0. { self.detail.unwrap_or(default).min(spare) } else { 0. }
    }

    fn update(&mut self, position: gpui::Point<Pixels>, min: f32, max: f32) -> bool {
        let Some(drag) = &mut self.drag else { return false; };
        // Match GPUI's drag threshold. Returning to the origin remains a drag.
        if !drag.moved && (position - drag.start).magnitude() <= 2. { return false; }
        drag.moved = true;
        let value = (drag.initial + (drag.start.y - position.y).as_f32()).clamp(min, max);
        if drag.expanded { self.detail = Some(value); } else { self.editor = Some(value); }
        true
    }

    pub fn handle(&mut self, expanded: bool, current: f32, min: f32, max: f32, scope: u64,
        forced: bool, indicator: Option<run_indicator::Frame>, window: &mut Window, cx: &mut Context<MainView>) -> impl IntoElement + use<> {
        if self.drag.is_some_and(|drag| drag.scope != scope || drag.expanded != expanded) { self.drag = None; }
        let id = ElementId::from("composer-resize");
        let palette = if forced { crate::theme::NativePalette::Contrast } else { crate::theme::NativePalette::DivisionDark };
        let clickable = indicator.is_some();
        let dragging = self.drag.is_some_and(|drag| drag.moved);
        let grip = div().id(id.clone()).relative().w(px(92.))
            .when(indicator.is_some(), |grip| grip.w(gpui::relative(0.78)).max_w(px(320.)))
            .h(px(indicator.as_ref().map_or(10., |i| i.height()))).flex().items_center().justify_center().cursor(gpui::CursorStyle::ResizeUpDown)
            .capture_any_mouse_down(cx.listener(move |view, e: &gpui::MouseDownEvent, window, cx| {
                if e.button != MouseButton::Left { return; }
                if clickable { view.press_status(scope, StatusAction::Detail, e, window, cx); }
                else { window.prevent_default(); view.status_press = None; }
                view.sizing.drag = Some(Drag { expanded, scope, start: e.position, initial: current, moved: !clickable });
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        let (grip, gain) = crate::p4_models::panel_style::feedback(grip, id, scope, true, palette, window, cx);
        let owner = cx.weak_entity();
        let grip = grip.when(indicator.is_none(), |grip| grip.child(div().rounded_full().w(px(48.)).h(px(3.))
                .bg(rgb(0xffffff).opacity(if forced { 1. } else { 0.32 + 0.58 * gain }))))
            .when_some(indicator, |grip, i| grip.child(Button::new(("composer-run-details", scope))
                .size_full().min_w_0().border_0().p(px(0.)).flex().items_center().justify_center().overflow_hidden()
                .cursor(if dragging { gpui::CursorStyle::ResizeUpDown } else { gpui::CursorStyle::PointingHand })
                .focus_visible(|s| s.border_1().border_color(rgb(0xffffff)))
                .accessibility_label(format!("{}，点击展开或收起思考和工具详情，拖动调整高度", i.label()))
                .on_click(cx.listener(move |view, event, window, cx| {
                    if view.take_status_press(scope, StatusAction::Detail, event, window, cx) {
                        view.request_status_detail(true, window, cx);
                        cx.stop_propagation();
                    }
                }))
                .child(i.paint(gain, forced))))
            .child(canvas(|_, _, _| (), move |_, _, window, _| {
                let change = move |position: Option<gpui::Point<Pixels>>, end: bool, cx: &mut App| owner.update(cx, |view, cx| {
                    if view.sizing.drag.is_none() { return false; }
                    let moved = position.is_none_or(|p| view.sizing.update(p, min, max));
                    if moved { view.status_press = None; }
                    if end { view.sizing.drag = None; }
                    if moved || end { cx.notify(); }
                    // Let the measured button receive an undragged release.
                    moved
                }).unwrap_or(false);
                let motion = change.clone();
                window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                    if phase.capture() && motion(e.dragging().then_some(e.position), !e.dragging(), cx) { cx.stop_propagation(); }
                });
                let release = change.clone();
                window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
                    if phase.capture() && e.button == MouseButton::Left && release(Some(e.position), true, cx) { cx.stop_propagation(); }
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
        let start = point(px(0.), px(500.));
        sizing.drag = Some(Drag { expanded, scope: 1, start, initial, moved: false });
        assert!(!sizing.update(start, 58., 600.));
        assert!(sizing.update(point(start.x, px(500. - dy)), 58., 600.));
    }
    assert_eq!(sizing.editor, Some(138.));
    assert_eq!(sizing.detail(180., 180.), 180.);
    assert_eq!(sizing.detail(288., 500.), 428.);
    assert_eq!(sizing.detail(0., 24.), 0.);
}
