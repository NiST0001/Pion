//! Shared Appearance slider: measured track, pointer capture, keyboard and accessibility.
use crate::theme::NativePalette;
use gpui::{
    AccessibleAction, App, Bounds, Context, DispatchPhase, Entity, FocusHandle, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseExitEvent, MouseMoveEvent, MouseUpEvent, Orientation, Pixels, Role, Window,
    accesskit::ActionData, prelude::*, px, rgb,
};
use gpui_base::slider::{SliderIndicator, SliderState};
use pion_ui::ValueRange;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum SliderInput {
    Preview(Pixels),
    Release(Pixels),
    Cancel,
}

// Register before the press: down and up may arrive in the same frame. A
// workspace hitbox can be occluded by the very control that receives the up.
pub(crate) fn capture_slider(window: &mut Window, handle: impl Fn(SliderInput, &mut App) -> bool + Clone + 'static) {
    capture_pointer(window, move |input, _, cx| handle(input, cx));
}

pub(crate) fn capture_pointer(window: &mut Window, handle: impl Fn(SliderInput, gpui::Point<Pixels>, &mut App) -> bool + Clone + 'static) {
    capture_pointer_for(window, |_| Some(MouseButton::Left), handle);
}

// Read at dispatch: down and up can share a frame. None follows unpressed motion.
pub(crate) fn capture_pointer_for(window: &mut Window, button: impl Fn(&App) -> Option<MouseButton> + Clone + 'static,
    handle: impl Fn(SliderInput, gpui::Point<Pixels>, &mut App) -> bool + Clone + 'static) {
    let motion = handle.clone();
    let pressed = button.clone();
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
        if phase != DispatchPhase::Capture {
            return;
        }
        let input = if event.pressed_button == pressed(cx) {
            SliderInput::Preview(event.position.x)
        } else {
            SliderInput::Cancel
        };
        if motion(input, event.position, cx) {
            window.refresh();
        }
    });
    let release = handle.clone();
    window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
        if phase == DispatchPhase::Capture
            && Some(event.button) == button(cx)
            && release(SliderInput::Release(event.position.x), event.position, cx)
        {
            cx.stop_propagation();
            window.refresh();
        }
    });
    window.on_mouse_event(move |_: &MouseExitEvent, phase, window, cx| {
        if phase == DispatchPhase::Capture && handle(SliderInput::Cancel, window.mouse_position(), cx) {
            window.refresh();
        }
    });
}

// A zero-centred EV/attenuation scale must store exact zero at the neutral stop.
fn stepped(range: ValueRange, value: f32) -> Option<f32> {
    let value = range.constrain(value)?;
    Some(if range.min == -range.max && value.abs() < range.step * 0.5 { 0. } else { value })
}

pub(crate) fn adjustment(range: ValueRange, current: f32, key: &str) -> Option<f32> {
    let current = stepped(range, current)?;
    stepped(
        range,
        match key {
            "left" | "down" => current - range.step,
            "right" | "up" => current + range.step,
            "home" => range.min,
            "end" => range.max,
            _ => return None,
        },
    )
}

pub(crate) fn drag_value(range: ValueRange, bounds: Bounds<Pixels>, x: Pixels) -> Option<f32> {
    let fraction = (x - bounds.left()) / bounds.size.width;
    stepped(range, range.min + fraction * (range.max - range.min))
}

pub(crate) enum Edit {
    Begin(Bounds<Pixels>, Pixels),
    Set(f32),
    Reset,
}

pub(crate) struct Rail {
    pub state: Entity<SliderState>,
    focus: FocusHandle,
    range: ValueRange,
}

impl Rail {
    pub(crate) fn new(range: ValueRange, value: f32, cx: &mut App) -> Self {
        let state = cx.new(|_| SliderState::new().min(range.min).max(range.max).step(range.step).default_value(value));
        Self { state, focus: cx.focus_handle().tab_stop(true), range }
    }

    pub(crate) fn render<T: 'static>(
        &self,
        name: &'static str,
        value: f32,
        p: NativePalette,
        enabled: bool,
        resettable: bool,
        current: impl Fn(&T) -> Option<f32> + Copy + 'static,
        apply: impl Fn(&mut T, Edit, &mut Context<T>) + Copy + 'static,
        window: &mut Window,
        cx: &mut Context<T>,
    ) -> SliderIndicator {
        let r = self.range;
        let colors = p.slider_colors();
        let fill = rgb(colors.fill);
        let fraction = ((value - r.min) / (r.max - r.min)).clamp(0., 1.);
        let state = self.state.clone();
        if state.read(cx).value().start() != value {
            state.update(cx, |s, cx| s.set_value(value, window, cx));
        }
        let focus = self.focus.clone();
        let mut bar = SliderIndicator::new(&state)
            .role(Role::Slider)
            .aria_label(name)
            .aria_numeric_value(value as f64)
            .aria_min_numeric_value(r.min as f64)
            .aria_max_numeric_value(r.max as f64)
            .aria_numeric_value_step(r.step as f64)
            .aria_orientation(Orientation::Horizontal)
            .relative()
            .h(px(26.))
            .w_full()
            .rounded(px(6.))
            .child(crate::controls::slider_track(p, Some(fraction), fill).absolute().top(px(11.)).h(px(4.)).w_full())
            .child(crate::controls::slider_thumb(p, fraction, fill));
        if enabled {
            bar = bar
                .track_focus(&focus)
                .focus_visible(move |s| s.border_1().border_color(rgb(colors.readout)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |view, e: &MouseDownEvent, window, cx| {
                        if current(view).is_none() {
                            return;
                        }
                        window.focus(&focus, cx);
                        apply(view, Edit::Begin(state.read(cx).bounds(), e.position.x), cx);
                        cx.stop_propagation();
                    }),
                )
                .on_key_down(cx.listener(move |view, e: &KeyDownEvent, window, cx| {
                    if e.keystroke.modifiers.modified() || e.prefer_character_input {
                        return;
                    }
                    let Some(value) = current(view) else {
                        return;
                    };
                    let key = e.keystroke.key.as_str();
                    let edit = if key == "delete" && resettable {
                        Edit::Reset
                    } else if let Some(next) = adjustment(r, value, key) {
                        Edit::Set(next)
                    } else {
                        return;
                    };
                    apply(view, edit, cx);
                    cx.stop_propagation();
                    window.prevent_default();
                }));
            for action in [AccessibleAction::Increment, AccessibleAction::Decrement, AccessibleAction::SetValue] {
                let owner = cx.weak_entity();
                bar = bar.on_a11y_action(action, move |data, _, cx| {
                    let _ = owner.update(cx, |view, cx| {
                        let Some(value) = current(view) else {
                            return;
                        };
                        let next = match (action, data) {
                            (AccessibleAction::SetValue, Some(ActionData::NumericValue(x))) => stepped(r, *x as f32),
                            (AccessibleAction::Increment, _) => adjustment(r, value, "right"),
                            (AccessibleAction::Decrement, _) => adjustment(r, value, "left"),
                            _ => None,
                        };
                        if let Some(x) = next {
                            apply(view, Edit::Set(x), cx);
                        }
                    });
                });
            }
        }
        bar
    }
}
