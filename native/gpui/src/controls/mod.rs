pub(crate) mod content_glass;
mod corner_lights;
mod glass_button;
mod icons;
mod row_band;
mod scroll;

pub(crate) use row_band::RowBand;

pub use pion_native_dev::activation::primary_activation;

pub(crate) use corner_lights::{chamfered_rect_points, orange_corner_lights, orange_corner_lights_scaled};
pub use glass_button::{ButtonGeometry, GlassButtonState};
pub use icons::{ControlIcon, control_icon, paint_icon};
pub use scroll::{SmoothScrollHandle, precise_scroll};
pub(crate) use scroll::wheel_boundary;

use crate::theme::NativePalette;
use gpui::{Div, Rgba, div, prelude::*, px, relative, rgb};

// GPUI's hover callback needs an entity; the popup itself is the shared Tooltip.
pub(crate) struct StatusHint(pub gpui::SharedString, pub bool);
impl gpui::Render for StatusHint {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl gpui::IntoElement {
        gpui_base::Tooltip::new("composer-status-tooltip").rounded(px(4.)).px(px(8.)).py(px(4.))
            .bg(if self.1 { rgb(0x000000) } else { rgb(0x303030) })
            .text_color(rgb(if self.1 { 0xffffff } else { 0xf5f5f5 })).text_size(px(13.)).child(self.0.clone())
    }
}

pub(crate) fn slider_track(palette: NativePalette, fraction: Option<f32>, fill: Rgba) -> Div {
    let colors = palette.slider_colors();
    div().rounded_full().bg(rgb(colors.track))
        .when(palette.is_light() || palette == NativePalette::Contrast, |d| d.border_1().border_color(rgb(colors.readout)))
        .when_some(fraction.filter(|&n| n > 0.), |d, n| d.child(
            div().h_full().w(relative(n.min(1.))).rounded_full().bg(fill)))
}

pub(crate) fn slider_thumb(palette: NativePalette, fraction: f32, fill: Rgba) -> Div {
    div().absolute().left(relative(fraction)).ml(px(-7.)).top(relative(0.5)).mt(px(-7.))
        .size(px(14.)).rounded_full().bg(fill)
        .when(palette.is_light(), |d| d.border_1().border_color(rgb(palette.slider_colors().core)))
}
