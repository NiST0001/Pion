pub(crate) mod appearance;
pub(crate) mod reference_link;
pub(crate) mod content_glass;
mod corner_lights;
pub(crate) mod ember;
mod glass_button;
mod icons;
pub(crate) mod slider;

pub(crate) use pion_native_dev::row_band::{RowBand, RowGrid};

pub use pion_native_dev::activation::primary_activation;

pub(crate) use corner_lights::{chamfered_rect_points, orange_corner_lights, orange_corner_lights_scaled};
#[cfg(feature = "creation")]
pub(crate) use corner_lights::selection_corners;
pub use glass_button::{ButtonGeometry, GlassButtonState};
pub use icons::{ControlIcon, control_icon, paint_icon};
pub use pion_native_dev::scroll::{SmoothScrollHandle, precise_scroll, wheel_boundary};

use crate::theme::NativePalette;
use gpui::{Div, Rgba, div, prelude::*, px, relative, rgb};

use std::time::Duration;

pub(crate) const MEDIA_THUMB_SIZE: f32 = 48.;

pub(crate) fn media_thumbnail(image: std::sync::Arc<gpui::RenderImage>) -> gpui::Img {
    gpui::img(image).size(px(MEDIA_THUMB_SIZE)).rounded(px(10.)).object_fit(gpui::ObjectFit::Cover)
}

// The Linux headless platform always reports a hidden, inactive window.
#[cfg(test)]
pub(crate) struct TestForeground;
#[cfg(test)]
impl gpui::Global for TestForeground {}

pub(crate) fn motion_timing(ms: u64, palette: NativePalette, window: &gpui::Window, cx: &gpui::App) -> gpui_base::motion::Transition {
    let foreground = window.is_visible() && window.is_window_active();
    #[cfg(test)]
    let foreground = foreground || cx.has_global::<TestForeground>();
    let live = foreground && palette != NativePalette::Contrast && !cx.reduce_motion() && !cx.has_active_drag();
    gpui_base::motion::Transition::new(if live { Duration::from_millis(ms) } else { Duration::ZERO })
}

// GPUI's hover callback needs an entity; the popup itself is the shared Tooltip.
pub(crate) struct StatusHint(pub gpui::SharedString, pub bool);
impl gpui::Render for StatusHint {
    fn render(&mut self, window: &mut gpui::Window, cx: &mut gpui::Context<Self>) -> impl gpui::IntoElement {
        const CORNER: f32 = 11.;
        let glass = if self.1 { None } else { crate::glass_window::RootView::deferred_layer(window, cx, CORNER, None) };
        let (title, detail) = self.0.split_once(" · ").map_or((self.0.as_ref(), None), |(a, b)| (a, Some(b)));
        // GPUI lays out tooltips at min-content. Give the wrapping pass a definite
        // inner width so its final line count also determines the glass height.
        // The tooltip is mounted outside the workspace's text-style stack.
        let mut style = window.text_style();
        if let Some((family, fallback)) = crate::glass_window::RootView::workspace_fonts(window, cx) {
            style.font_family = family;
            style.font_fallbacks = Some(fallback);
        }
        let natural = |text: &str, size: f32, weight| {
            let mut style = style.clone();
            style.font_weight = weight;
            window.text_system().shape_text(text.to_owned().into(), px(size), &[style.to_run(text.len())], None, None)
                .unwrap_or_default().iter().map(|line| line.size(px(size)).width).fold(px(0.), gpui::Pixels::max)
        };
        let title_width = natural(title, 15., gpui::FontWeight::SEMIBOLD);
        let detail_width = detail.map_or(px(0.), |s| natural(s, 13., gpui::FontWeight::NORMAL));
        let width = (title_width.max(detail_width) + px(32.)).min(px(380.)).min((window.viewport_size().width - px(24.)).max(px(0.)));
        let mut tip = gpui_base::Tooltip::new("workspace-tooltip").font_family(style.font_family);
        tip.text_style().font_fallbacks = style.font_fallbacks;
        tip.relative().w(width).max_h(window.viewport_size().height).overflow_hidden()
            .rounded(px(CORNER)).px(px(13.)).py(px(9.)).flex().flex_col().gap(px(3.)).whitespace_normal()
            .when(self.1, |tip| tip.bg(rgb(0x000000)).border_1().border_color(rgb(0xffffff)))
            .children(glass)
            .text_color(rgb(if self.1 { 0xffffff } else { 0xffede0 })).text_size(px(15.)).line_height(px(20.))
            .child(div().w_full().min_w_0().flex_none().font_weight(gpui::FontWeight::SEMIBOLD).child(title.to_owned()))
            .when_some(detail, |tip, detail| tip.child(div().w_full().min_w_0().flex_none().font_weight(gpui::FontWeight::NORMAL).text_size(px(13.)).line_height(px(18.))
                .text_color(rgb(if self.1 { 0xffffff } else { 0xd9d0c5 })).child(detail.to_owned())))
    }
}

pub(crate) use crate::p4_models::panel_style::slider_track;

pub(crate) fn slider_thumb(palette: NativePalette, fraction: f32, fill: Rgba) -> Div {
    div().absolute().left(relative(fraction)).ml(px(-7.)).top(relative(0.5)).mt(px(-7.))
        .size(px(14.)).rounded_full().bg(fill)
        .when(palette.is_light(), |d| d.border_1().border_color(rgb(palette.slider_colors().core)))
}
