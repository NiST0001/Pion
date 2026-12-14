use gpui::{Bounds, ElementId, Pixels, Rgba, div, point, prelude::*, px, rgb, size};
use gpui_base::Button;

use crate::{controls::{ControlIcon, control_icon}, theme::NativePalette};

pub(super) const DIAMETER: f32 = 44.;

pub(super) fn slot(clip: Bounds<Pixels>, composer_top: Option<Pixels>, slash: Option<Bounds<Pixels>>) -> Option<Bounds<Pixels>> {
    let diameter = px(DIAMETER);
    let gap = px(10.);
    let right = clip.right() - px(16.); // Keep the existing scrollbar exposed.
    let left = right - diameter;
    let mut floor = composer_top.map_or(clip.bottom(), |top| clip.bottom().min(top));
    if let Some(slash) = slash
        && left < slash.right() && right > slash.left()
        && floor - gap - diameter < slash.bottom() && floor - gap > slash.top()
    {
        floor = slash.top();
    }
    let top = floor - gap - diameter;
    (left >= clip.left() + gap && top >= clip.top() + gap)
        .then(|| Bounds::new(point(left, top), size(diameter, diameter)))
}

fn button_background(forced: bool, raised: bool) -> Rgba {
    // In normal colors the measured underlay owns the entire glass face.
    if !forced { return gpui::rgba(0x00000000); }
    let colors = NativePalette::Contrast.colors();
    rgb(if raised { colors.raised } else { colors.panel })
}

fn glyph_opacity(disabled: bool, forced: bool, hover: f32) -> f32 {
    if disabled { 0.55 } else if forced { 1. } else { 0.78 + 0.22 * hover }
}

pub(super) fn button(
    id: impl Into<ElementId>, palette: NativePalette, disabled: bool,
    forced: bool, immediate: bool, hover: f32,
) -> Button {
    let colors = if forced { NativePalette::Contrast } else { palette }.colors();
    let ink = rgb(colors.text);
    let rim = if disabled { rgb(colors.muted) } else { ink };
    let base = button_background(forced, disabled);
    let engaged = button_background(forced, true);
    let static_glyph = immediate && !forced && !disabled;
    let glyph = glyph_opacity(disabled, forced, hover);
    // Animated feedback only modulates the white chevron. Reduced motion uses
    // the Button's native hover and press styles with the same clear face.
    let mut button = Button::new(id).size_full().rounded_full().border_0()
        .accessibility_label("回到底部").disabled(disabled)
        .when(forced, |b| b.border_1().border_color(rim))
        .bg(base)
        .styles(move |s| s.disabled(move |s| s.bg(base)))
        .when(static_glyph, |b| b.opacity(glyph))
        .child(div().opacity(if static_glyph { 1. } else { glyph })
            .child(control_icon(px(32.), ControlIcon::ChevronDown)));
    if !disabled {
        button = button.cursor_pointer()
            .focus_visible(move |s| {
                let s = s.border(px(3.)).border_color(ink);
                if forced { s } else { s.bg(base) }
            })
            .hover(move |s| {
                let s = s.bg(engaged);
                if static_glyph { s.opacity(1.) } else { s }
            })
            .active(move |s| {
                let s = s.bg(engaged);
                if static_glyph { s.opacity(0.88) } else { s }
            });
    }
    button
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slot_follows_real_obstructions_at_fractional_origins() {
        let rect = |x, y, w, h| Bounds::new(point(px(x), px(y)), size(px(w), px(h)));
        let clip = rect(20.25, 10., 300., 270.);
        let hit = slot(clip, Some(px(260.5)), None).unwrap();
        assert_eq!(hit, rect(260.25, 206.5, 44., 44.));
        let slash = rect(180., 160.75, 110., 70.);
        assert_eq!(slot(clip, Some(px(260.5)), Some(slash)), Some(rect(260.25, 106.75, 44., 44.)));
        assert_eq!(slot(clip, Some(px(260.5)), Some(rect(100., 160.75, 150., 70.))), Some(hit));
        assert!(slot(clip, Some(px(64.)), None).is_none());
    }

    #[test]
    fn normal_button_has_no_face_paint_and_only_its_glyph_fades() {
        for raised in [false, true] {
            let clear = button_background(false, raised);
            assert_eq!([clear.r, clear.g, clear.b, clear.a], [0.; 4]);
            assert_eq!(button_background(true, raised).a, 1.);
        }
        let idle = glyph_opacity(false, false, 0.);
        let middle = glyph_opacity(false, false, 0.5);
        assert!(idle < middle && middle < glyph_opacity(false, false, 1.));
        assert_eq!(glyph_opacity(true, false, 1.), glyph_opacity(true, false, 0.));
    }

    #[test]
    fn optical_face_is_measured_inside_the_prepainted_button_slot() {
        // Root owns publication; guard the handoff to the existing measured
        // overlay, then to the same ordered optical list as the other controls.
        let host = include_str!("../glass_window.rs");
        let (_, control) = host.split_once("fn history_bottom_control(").unwrap();
        let (control, _) = control.split_once("fn sync_inline_references(").unwrap();
        assert!(control.contains(".relative().size_full().block_mouse_except_scroll()"));
        assert!(control.contains("(!forced).then(|| crate::chat_view::overlay_glass_layer(&glass, history_bottom_style::DIAMETER * 0.5))"));
        assert!(control.contains("prepaint_as_root(slot.origin, gpui::size(Definite(slot.size.width), Definite(slot.size.height))"));
        let frame = include_str!("graphics_frame.rs");
        assert!(frame.contains("self.history_preview_glass.get(), self.history_bottom_glass.get()"));
        let root = include_str!("root_render.rs");
        assert!(root.contains("&history_preview_glass, &bottom_glass]"));
        assert!(root.find(".children(popup_end)").unwrap() < root.find(".children(bottom)").unwrap());
        assert!(frame.contains("renderer.set_posed_layout_glass(ordinary, strips, front, cards, transcript, &poses)"));
        let measurement = include_str!("../chat_view/glass_frame.rs").split_once("fn overlay_glass_layer(").unwrap().1;
        let measurement = measurement.split_once("pub(super) fn edges(").unwrap().0;
        assert!(measurement.contains("canvas(move |bounds, window, _|"));
        assert!(measurement.contains("edges(bounds)"));
        assert!(measurement.contains("edges(window.content_mask().bounds)"));
        assert!(measurement.contains(".absolute().inset_0().size_full()"));
    }
}
