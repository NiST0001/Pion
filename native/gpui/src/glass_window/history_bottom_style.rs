use gpui::{ElementId, InteractiveElement, ParentElement, StatefulInteractiveElement, Styled, div, px, rgb};
use gpui_base::Button;

use crate::{controls::{ControlIcon, control_icon}, theme::NativePalette};

pub(super) const DIAMETER: f32 = 32.;

pub(super) fn button(
    id: impl Into<ElementId>, palette: NativePalette, disabled: bool,
    forced: bool, immediate: bool, hover: f32,
) -> Button {
    let colors = if forced { NativePalette::Contrast } else { palette }.colors();
    let ink = rgb(colors.text);
    let blue = rgb(pion_raytrace_lab::ui_material::UI_BLUE_SRGB);
    let rim = if disabled { rgb(colors.muted) } else { ink };
    let rim = if forced { rim } else { rim.blend(blue.opacity(hover)).opacity(0.35 + 0.60 * hover) };
    let mut button = Button::new(id).size_full().rounded_full().border_1()
        .accessibility_label("回到底部").disabled(disabled)
        .border_color(rim)
        .bg(rgb(if disabled { colors.raised } else { colors.panel }).opacity(if forced { 1. } else { 0.44 }))
        .child(div().opacity(if disabled { 0.55 } else { 1. }).child(control_icon(px(24.), ControlIcon::ChevronDown)));
    if !disabled {
        button = button.cursor_pointer()
            .focus_visible(move |s| s.border(px(3.)).border_color(ink))
            .active(move |s| s.bg(rgb(colors.raised)));
        if immediate {
            button = button.hover(move |s| s.border_2().border_color(if forced { ink } else { blue }));
        }
    }
    button
}
