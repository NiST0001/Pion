//! Shared settings styling; the window host supplies the optical layer to the library panes.
use std::time::Duration;
use crate::theme::NativePalette;
use gpui::{AnyElement, App, Div, ElementId, Global, Hsla, Stateful, Window, div, prelude::*, px, rgb};
use gpui_base::{input::{Input, InputState}, motion::{Transition, transition}};

pub struct PanelGlass(pub fn(f32) -> AnyElement);
impl Global for PanelGlass {}

pub fn raised<E: Styled + ParentElement>(base: E, palette: NativePalette, solid: u32, radius: f32, cx: &App) -> E {
    raised_with(base, palette, solid, radius, cx.try_global::<PanelGlass>().map(|factory| factory.0))
}

fn raised_with<E: Styled + ParentElement>(base: E, palette: NativePalette, solid: u32, radius: f32, glass: Option<fn(f32) -> AnyElement>) -> E {
    let base = base.relative().rounded(px(radius));
    if palette == NativePalette::Contrast {
        base.bg(rgb(solid))
    } else {
        base.children(glass.map(|surface| surface(radius)))
    }
}

pub fn input(state: &gpui::Entity<InputState>, palette: NativePalette, cx: &App) -> Div {
    input_with(state, palette, cx.try_global::<PanelGlass>().map(|factory| factory.0))
}

pub fn input_with(state: &gpui::Entity<InputState>, palette: NativePalette, glass: Option<fn(f32) -> AnyElement>) -> Div {
    let c = palette.colors();
    raised_with(div().w_full().px_2().py_1().flex_shrink_0(), palette, c.surface, 8., glass)
        .when(palette == NativePalette::Contrast, |d| d.border_1().border_color(rgb(c.border)))
        .child(Input::new(state))
}

/// An interaction-only tint: zero gain leaves the underlying glass fully visible.
pub fn hover_tint(gain: f32) -> Hsla {
    let mut tint: Hsla = rgb(0xe9e2d9).into();
    tint.a = gain;
    tint
}

pub fn highlight(palette: NativePalette, gain: f32) -> Hsla {
    if palette == NativePalette::Contrast { rgb(palette.colors().raised).into() }
    else { hover_tint(gain) }
}

pub(crate) fn picker_row(row: Stateful<Div>, id: ElementId, selected: bool, palette: NativePalette, window: &mut Window, cx: &mut App) -> Stateful<Div> {
    let row = row.rounded(px(5.));
    if !window.is_window_active() || !window.is_visible() || cx.has_active_drag() {
        return row.when(selected, |row| row.bg(highlight(palette, 0.24)));
    }
    if palette == NativePalette::Contrast || cx.reduce_motion() {
        return row.when(selected, |row| row.bg(highlight(palette, 0.24)))
            .when(!selected, |row| row.hover(move |style| style.bg(highlight(palette, 0.16))));
    }
    // The open popup owns this keyed state. The shared GPUI transition resumes from
    // its current displayed value on reversal and asks the host only for active frames.
    let pointer = window.use_keyed_state((id.clone(), "picker-pointer"), cx, |_, _| false);
    let over = *pointer.read(cx);
    let target = if selected { 0.24 } else if over { 0.16 } else { 0. };
    let gain = transition((id, "picker-hover"), target,
        Transition::new(Duration::from_millis(if target > 0. { 160 } else { 220 })), window, cx);
    row.bg(hover_tint(gain))
        .on_hover(move |over, _, cx| pointer.update(cx, |previous, cx| {
            if *previous != *over { *previous = *over; cx.notify(); }
        }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_contrast_sets_a_solid_surface() {
        let solid = NativePalette::Contrast.colors().surface;
        let mut forced = raised_with(div(), NativePalette::Contrast, solid, 8., Some(|_| panic!("forced colors must skip glass")));
        let mut ordinary = raised_with(div(), NativePalette::Tidal, NativePalette::Tidal.colors().surface, 8., None);
        assert_eq!(forced.style().background, Some(rgb(solid).into()));
        assert!(ordinary.style().background.is_none());
    }

    #[test]
    fn ordinary_feedback_leaves_the_glass_visible_and_contrast_is_solid() {
        assert_eq!(hover_tint(0.).a, 0.);
        assert_eq!(highlight(NativePalette::Tidal, 0.20).a, 0.20);
        assert_eq!(highlight(NativePalette::Contrast, 0.20), Hsla::from(rgb(NativePalette::Contrast.colors().raised)));
    }
}
