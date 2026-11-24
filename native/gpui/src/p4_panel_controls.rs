use crate::theme::NativePalette;
use gpui::{prelude::*, px, rgb, ElementId, SharedString};
use gpui_base::Button;

// Settings overlays reuse the established focusable control on the existing glass surface.
pub(super) fn button(id: impl Into<ElementId>, label: impl Into<SharedString>, palette: NativePalette) -> Button {
    let c = palette.colors();
    let label = label.into();
    Button::new(id).accessibility_label(label.clone())
        .h(px(32.)).px_3().rounded(px(16.)).border_1().border_color(rgb(c.border))
        .text_color(rgb(c.text)).text_size(px(12.))
        .focus_visible(move |style| style.border_color(rgb(c.accent)))
        .child(label)
}
