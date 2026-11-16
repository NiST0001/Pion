//! Opt-in ScrollHandle adapter. Keep Textarea's caret/IME scroll owner intact.
use std::{cell::RefCell, rc::Rc, time::Instant};
use gpui::{App, Div, InteractiveElement, IntoElement, ParentElement, Point, ScrollEvent, ScrollHandle, ScrollSource, Styled, Window, WindowId, point, px};
use pion_ui::scroll::SmoothScroll;

pub fn precise_scroll(event: &ScrollEvent) -> bool {
    event.delta.precise() || event.source == ScrollSource::Touch
}
struct State {
    native: ScrollHandle,
    axes: [SmoothScroll; 2],
    last_written: Point<gpui::Pixels>,
    enabled: bool,
    pending: bool,
    last_time: Option<Instant>,
    window: Option<WindowId>,
}
impl State {
    fn sync(&mut self) {
        let current = self.native.offset();
        let max = self.native.max_offset();
        for (i, (offset, extent)) in [(current.x, max.x), (current.y, max.y)].into_iter().enumerate() {
            self.axes[i].set_bounds(-f64::from(f32::from(extent).max(0.0)), 0.0);
            if current != self.last_written { self.axes[i].jump_to(f64::from(f32::from(offset))); }
        }
        self.write();
    }
    fn write(&mut self) {
        self.last_written = point(px(self.axes[0].position() as f32), px(self.axes[1].position() as f32));
        self.native.set_offset(self.last_written);
    }
    fn cancel(&mut self) {
        self.sync();
        for axis in &mut self.axes { axis.cancel(); }
        self.last_time = None;
    }
    fn active(&self) -> bool { self.axes.iter().any(SmoothScroll::is_animating) }
}
#[derive(Clone)]
pub struct SmoothScrollHandle(Rc<RefCell<State>>);
impl SmoothScrollHandle {
    pub fn new(native: ScrollHandle) -> Self {
        let current = native.offset();
        Self(Rc::new(RefCell::new(State {
            native, axes: [SmoothScroll::new(f64::from(f32::from(current.x))), SmoothScroll::new(f64::from(f32::from(current.y)))],
            last_written: current, enabled: true, pending: false, last_time: None, window: None,
        })))
    }
    pub fn native(&self) -> ScrollHandle { self.0.borrow().native.clone() }
    pub fn cancel(&self) { self.0.borrow_mut().cancel(); }
    pub fn jump_to(&self, offset: Point<gpui::Pixels>) {
        let mut s = self.0.borrow_mut(); s.sync();
        s.axes[0].jump_to(f64::from(f32::from(offset.x)));
        s.axes[1].jump_to(f64::from(f32::from(offset.y))); s.write();
    }
    pub fn set_animation_enabled(&self, enabled: bool) {
        let mut s = self.0.borrow_mut(); s.enabled = enabled;
        if !enabled { for axis in &mut s.axes { axis.advance(0.0, false); } s.write(); }
    }
    /// Place this content inside the Div that tracks `native()`. Its child
    /// listener runs before the parent's built-in scroll handler in bubble order.
    /// Handled input stops propagation, so the offset is written exactly once.
    pub fn content(&self, content: impl IntoElement) -> Div {
        let scroll = self.clone(); let cancel = self.clone();
        gpui::div().w_full().min_h_full()
            .on_any_mouse_down(move |_, _, _| cancel.cancel())
            .on_scroll(move |event, window, cx| { if scroll.scroll_event(event, window) { cx.stop_propagation(); } })
            .child(content)
    }
    pub fn scroll_event(&self, event: &ScrollEvent, window: &mut Window) -> bool {
        let delta = event.delta.pixel_delta(window.line_height());
        let handled = {
            let mut s = self.0.borrow_mut();
            let id = window.window_handle().window_id();
            if s.window.is_some_and(|owner| owner != id) { return false; }
            s.window = Some(id); s.sync();
            let direct = precise_scroll(event) || !s.enabled || !window.is_window_active();
            let x = s.axes[0].scroll_by(f64::from(f32::from(delta.x)), direct);
            let y = s.axes[1].scroll_by(f64::from(f32::from(delta.y)), direct);
            if !s.active() { s.write(); }
            if s.last_time.is_none() { s.last_time = Some(Instant::now()); }
            x || y || (s.active() && (delta.x != px(0.) || delta.y != px(0.)))
        };
        if handled { window.refresh(); Self::schedule(&self.0, window); }
        handled
    }
    fn schedule(owner: &Rc<RefCell<State>>, window: &Window) {
        { let mut s = owner.borrow_mut(); if s.pending || !s.active() { return; } s.pending = true; }
        let weak = Rc::downgrade(owner);
        window.on_next_frame(move |window, _: &mut App| {
            let Some(owner) = weak.upgrade() else { return; };
            let active = {
                let mut s = owner.borrow_mut(); s.pending = false;
                if s.window != Some(window.window_handle().window_id()) { return; }
                if !window.is_visible() || !window.is_window_active() { s.cancel(); return; }
                s.sync(); let now = Instant::now();
                let dt = s.last_time.replace(now).map_or(0.0, |last| now.duration_since(last).as_secs_f64());
                let enabled = s.enabled;
                let moved = s.axes[0].advance(dt, enabled) | s.axes[1].advance(dt, enabled);
                s.write(); if moved { window.refresh(); }
                let active = s.active(); if !active { s.last_time = None; } active
            };
            if active { Self::schedule(&owner, window); }
        });
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use gpui::ScrollDelta;
    #[test]
    fn precise_touch_and_pixel_scroll_do_not_get_extra_inertia() {
        let event = |delta, source| ScrollEvent { delta, source, ..Default::default() };
        assert!(precise_scroll(&event(ScrollDelta::Pixels(point(px(0.),px(1.))), ScrollSource::Pointer)));
        assert!(precise_scroll(&event(ScrollDelta::Lines(point(0.,1.)), ScrollSource::Touch)));
        assert!(!precise_scroll(&event(ScrollDelta::Lines(point(0.,1.)), ScrollSource::Pointer)));
    }
}
