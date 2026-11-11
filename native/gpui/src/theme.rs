use gpui::{prelude::*, px, rgb, App, Hsla, SharedString};
use gpui_base::{Button, ColorTokens, Theme, ThemeAppearance};

pub const CARD_RADIUS: f32 = 12.;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum NativePalette {
    #[default]
    Tidal,
    Pearl,
    Contrast,
}

#[derive(Clone, Copy)]
pub struct NativeColors {
    pub background: u32,
    pub panel: u32,
    pub surface: u32,
    pub raised: u32,
    pub border: u32,
    pub text: u32,
    pub muted: u32,
    pub accent: u32,
    pub warm: u32,
}

impl NativePalette {
    pub fn label(self) -> &'static str {
        match self { Self::Tidal => "光潮", Self::Pearl => "珍珠", Self::Contrast => "高对比" }
    }

    pub fn alternate(self) -> Self {
        match self { Self::Tidal => Self::Pearl, Self::Pearl | Self::Contrast => Self::Tidal }
    }

    pub fn colors(self) -> NativeColors {
        match self {
            Self::Tidal => NativeColors {
                background: 0x101d25, panel: 0x12212a, surface: 0x172b35,
                raised: 0x254859, border: 0x304a57, text: 0xd5eef1,
                muted: 0x92aeb8, accent: 0x75bfd1, warm: 0xdcb98a,
            },
            Self::Pearl => NativeColors {
                background: 0x191621, panel: 0x201d29, surface: 0x2b2635,
                raised: 0x444057, border: 0x494153, text: 0xece5f1,
                muted: 0xb1a8bf, accent: 0xcd86bf, warm: 0x8dd8d4,
            },
            Self::Contrast => NativeColors {
                background: 0x000000, panel: 0x000000, surface: 0x000000,
                raised: 0x202020, border: 0xffffff, text: 0xffffff,
                muted: 0xe0e0e0, accent: 0xffffff, warm: 0xffffff,
            },
        }
    }
}

/// Appearance preview for the single-window host, independent of saved Pion theme IDs.
pub fn apply_input_theme(palette: NativePalette, cx: &mut App) {
    let c = palette.colors();
    let mut colors = ColorTokens::dark();
    colors.background = rgb(c.background).into();
    colors.foreground = rgb(c.text).into();
    colors.surface = rgb(c.surface).into();
    colors.surface_foreground = rgb(c.text).into();
    colors.primary = rgb(c.accent).into();
    colors.primary_foreground = rgb(c.background).into();
    colors.secondary = rgb(c.raised).into();
    colors.secondary_foreground = rgb(c.text).into();
    colors.muted = rgb(c.panel).into();
    colors.muted_foreground = rgb(c.muted).into();
    colors.accent = rgb(c.raised).into();
    colors.accent_foreground = rgb(c.text).into();
    colors.border = rgb(c.border).into();
    colors.input = rgb(c.surface).into();
    colors.ring = rgb(c.accent).into();
    colors.selection = Hsla::from(rgb(c.accent)).alpha(0.28);
    let theme = Theme::global_mut(cx);
    theme.appearance = ThemeAppearance::Dark;
    theme.tokens.colors = colors;
}

pub fn button(id: impl Into<gpui::ElementId>, label: impl Into<SharedString>, palette: NativePalette) -> Button {
    let c = palette.colors();
    let label: SharedString = label.into();
    Button::new(id).accessibility_label(label.clone())
        .h(px(32.)).px_3().rounded(px(8.)).border_1()
        .border_color(rgb(c.border)).bg(rgb(c.panel)).text_color(rgb(c.text))
        .text_size(px(12.)).cursor_pointer()
        .hover(move |style| style.bg(rgb(c.surface)))
        .focus_visible(move |style| style.border_color(rgb(c.accent)))
        .styles(|styles| styles.disabled(|style| style.opacity(if palette == NativePalette::Contrast { 1. } else { 0.45 })))
        .child(label)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palette_preview_cycles_without_persisted_theme_ids() {
        let initial = NativePalette::default();
        assert_eq!(initial.alternate().alternate(), initial);
        assert_ne!(initial.colors().background, initial.alternate().colors().background);
    }
}
