use std::{cell::Cell, rc::Rc};

use gpui::{
    App, Bounds, DispatchPhase, Hitbox, HitboxBehavior, MouseExitEvent, MouseMoveEvent,
    Pixels, Point, Window, px,
};

pub(super) type Sample = ([f32; 2], f32);

pub(crate) enum Pointer {
    Move(Option<(Bounds<Pixels>, Point<Pixels>)>),
    Retire,
}

#[derive(Clone, Copy, Default, PartialEq)]
struct Envelope {
    point: Option<(Bounds<Pixels>, Point<Pixels>)>,
    inside: bool,
    level: f32,
}

#[derive(Default, Clone)]
pub(super) struct Hover(Rc<Cell<Envelope>>);

impl Hover {
    pub(super) fn retire(&self) -> bool {
        self.0.replace(Envelope::default()) != Envelope::default()
    }

    pub(super) fn pointer(&self, event: &Pointer, immediate: bool) -> bool {
        let Pointer::Move(hit) = event else { return self.retire(); };
        let mut state = self.0.get();
        if let Some((bounds, position)) = *hit {
            if state.point.is_some_and(|(last, _)| last != bounds) { state = Envelope::default(); }
            state.point = Some((bounds, position));
        }
        state.inside = hit.is_some();
        if immediate { state.level = if state.inside { 1. } else { 0. }; }
        if !state.inside && state.level == 0. { state = Envelope::default(); }
        self.0.replace(state) != state
    }

    pub(super) fn advance(&self, dt: f64) {
        let mut state = self.0.get();
        let step = (dt / if state.inside { 0.18 } else { 0.24 }) as f32;
        state.level = if state.inside { (state.level + step).min(1.) } else { (state.level - step).max(0.) };
        if !state.inside && state.level == 0. { state = Envelope::default(); }
        self.0.set(state);
    }

    fn sample(&self, lane: Bounds<Pixels>, enabled: bool) -> Option<Sample> {
        let state = self.0.get();
        let (last, position) = state.point?;
        if !enabled || last != lane || !lane.contains(&position) {
            self.retire();
            return None;
        }
        let t = state.level;
        (t > 0.).then(|| ([position.x.into(), position.y.into()], t * t * (3. - 2. * t)))
    }

    /// The measured lane includes the labels, with the count, chevron and
    /// replay action outside it. A nonblocking hitbox preserves their handling.
    pub(super) fn prepaint(&self, bounds: Bounds<Pixels>, enabled: bool, window: &mut Window, cx: &App) -> (Option<Sample>, Option<Hitbox>) {
        let lane = bounds.intersect(&window.content_mask().bounds);
        let eligible = enabled && window.is_window_active() && window.is_visible()
            && lane.size.width >= px(2.) && lane.size.height > px(0.);
        // A plain pointer exit keeps the last source long enough to dim;
        // disappearing/reflowed lanes and input ownership changes retire it.
        let hover = self.sample(lane, eligible && gpui_base::active_focus_trap(window, cx).is_none()
            && !window.last_input_was_keyboard() && !window.last_input_was_touch() && !cx.has_active_drag());
        (hover, eligible.then(|| window.insert_hitbox(lane, HitboxBehavior::Normal)))
    }
}

pub(super) type PointerListener = Rc<dyn Fn(Pointer, &mut Window, &mut App)>;

pub(super) fn paint_pointer(hitbox: Option<Hitbox>, pointer: Option<PointerListener>, window: &mut Window) {
    let (Some(hitbox), Some(pointer)) = (hitbox, pointer) else { return; };
    let motion = pointer.clone();
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
        if phase != DispatchPhase::Capture { return; }
        if cx.has_active_drag() || event.pressed_button.is_some() {
            motion(Pointer::Retire, window, cx);
            return;
        }
        let inside = window.is_window_hovered() && hitbox.bounds.contains(&event.position);
        if inside && !hitbox.is_hovered(window) {
            motion(Pointer::Retire, window, cx);
            return;
        }
        motion(Pointer::Move(inside.then_some((hitbox.bounds, event.position))), window, cx);
    });
    window.on_mouse_event(move |event: &MouseExitEvent, phase, window, cx| {
        if phase != DispatchPhase::Capture { return; }
        let leave = if event.pressed_button.is_some() || cx.has_active_drag() { Pointer::Retire }
            else { Pointer::Move(None) };
        pointer(leave, window, cx);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, size};

    fn lane() -> Bounds<Pixels> { Bounds { origin: point(px(10.), px(20.)), size: size(px(200.), px(10.)) } }

    #[test]
    fn stage_hover_includes_labels_and_respects_the_layout_mask() {
        let track = Bounds { origin: point(px(10.), px(4.)), size: size(px(200.), px(26.)) };
        let mask = Bounds { origin: point(px(12.), px(0.)), size: size(px(180.), px(28.)) };
        let hit = track.intersect(&mask);
        assert!(hit.contains(&point(px(40.), px(16.))) && hit.contains(&point(px(40.), px(24.))));
        for pos in [(40., 3.), (11., 24.), (195., 24.), (40., 29.)] {
            assert!(!hit.contains(&point(px(pos.0), px(pos.1))));
        }
    }

    #[test]
    fn native_point_has_smooth_entry_and_exit_on_shared_clock() {
        let hover = Hover::default();
        let lane = lane();
        let pos = point(px(125.), px(24.));
        assert!(hover.pointer(&Pointer::Move(Some((lane, pos))), false));
        assert_eq!(hover.sample(lane, true), None);
        hover.advance(0.09);
        assert_eq!(hover.sample(lane, true), Some(([125., 24.], 0.5)));
        hover.advance(0.09);
        assert_eq!(hover.sample(lane, true), Some(([125., 24.], 1.)));
        hover.pointer(&Pointer::Move(None), false);
        hover.advance(0.12);
        assert_eq!(hover.sample(lane, true), Some(([125., 24.], 0.5)));
        hover.advance(0.12);
        assert_eq!(hover.sample(lane, true), None);
    }

    #[test]
    fn reduced_is_static_and_disabled_or_reflowed_samples_stay_retired() {
        let hover = Hover::default();
        let lane = lane();
        let enter = Pointer::Move(Some((lane, point(px(20.), px(25.)))));
        hover.pointer(&enter, true);
        assert_eq!(hover.sample(lane, true), Some(([20., 25.], 1.)));
        hover.pointer(&Pointer::Move(None), true);
        assert_eq!(hover.sample(lane, true), None);
        hover.pointer(&enter, true);
        assert_eq!(hover.sample(lane, false), None);
        assert_eq!(hover.sample(lane, true), None);
        hover.pointer(&enter, true);
        let mut shifted = lane;
        shifted.origin.y -= px(1.);
        assert_eq!(hover.sample(shifted, true), None);
        assert_eq!(hover.sample(lane, true), None);
    }
}
