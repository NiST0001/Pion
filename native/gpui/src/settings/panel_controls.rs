use crate::theme::NativePalette;
use gpui::{ElementId, SharedString, prelude::*, px, rgb};
use gpui_base::Button;

// Settings overlays reuse the established focusable control on the existing glass surface.
pub(super) fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    palette: NativePalette,
) -> Button {
    let c = palette.colors();
    let label = label.into();
    Button::new(id)
        .accessibility_label(label.clone())
        .h(px(32.))
        .px_3()
        .rounded(px(16.))
        .border_0()
        .when(palette == NativePalette::Contrast, |b| {
            b.border_1().border_color(rgb(c.border))
        })
        .text_color(rgb(c.text))
        .text_size(px(16.))
        .focus_visible(move |style| style.border_1().border_color(rgb(c.accent)).underline())
        .child(label)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn button_resting_outline_is_reserved_for_high_contrast() {
        for (palette, width) in [(NativePalette::DivisionDark, 0.), (NativePalette::Contrast, 1.)] {
            let mut control = button("panel-button", "设置", palette);
            let style = control.style();
            assert_eq!(style.border_widths.top, Some(px(width).into()));
            assert_eq!(
                style.border_color,
                (width > 0.).then(|| rgb(palette.colors().border).into())
            );
        }
    }
}
