//! Oneiron theme IDs and pure RGB fixture palettes.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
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

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum NativePalette {
    #[default]
    DivisionDark,
    Contrast,
}

pub const DEEP_BLACK: u32 = 0x080808;
pub const GRAPHITE: u32 = 0x303030;
pub const WHITE: u32 = 0xf5f5f5;
pub const LABEL_COLORS: [(&str, u32); 8] = [("白", WHITE), ("橙", SIGNAL_ORANGE), ("金", 0xffd36b), ("绿", 0x81dc91),
    ("青", 0x55ded7), ("蓝", 0x7db8ff), ("紫", 0xc4a0ff), ("粉", 0xff90ae)];

pub fn label_rgb(value: &str) -> Option<u32> {
    let value = value.trim();
    let hex = value.strip_prefix('#').unwrap_or(value);
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) { return None; }
    u32::from_str_radix(hex, 16).ok()
}

pub use pion_raytrace_lab::ui_material::UI_ORANGE_SRGB as SIGNAL_ORANGE;

/// Shared by continuous sliders, the thinking ruler and context meters.
#[derive(Clone, Copy)]
pub struct SliderColors {
    pub fill: u32,
    pub track: u32,
    pub core: u32,
    pub readout: u32,
    pub alert: u32,
}

impl NativePalette {
    pub fn slider_colors(self) -> SliderColors {
        if self == Self::Contrast {
            return SliderColors { fill: 0xffffff, track: 0, core: 0, readout: 0xffffff, alert: 0xffffff };
        }
        SliderColors { fill: WHITE, track: GRAPHITE, core: DEEP_BLACK,
            readout: if self.is_light() { DEEP_BLACK } else { WHITE }, alert: SIGNAL_ORANGE }
    }

    pub fn label(self) -> &'static str {
        match self { Self::Contrast => "高对比", Self::DivisionDark => "信号橙" }
    }

    pub fn from_theme_id(id: &str) -> Option<Self> {
        match id {
            "terracotta-dark" | "terracotta-light" | "plain-dark" | "plain-light" | "division-dark" => Some(Self::DivisionDark),
            _ => None,
        }
    }
    pub fn is_light(self) -> bool { false }
    pub fn selection_ink(self) -> u32 { self.colors().accent }


    pub fn colors(self) -> NativeColors {
        match self {

            Self::DivisionDark => NativeColors { background: 0x1c1c1c, panel: 0x242424, surface: 0x2c2c2c,
                raised: 0x343434, border: 0x565656, text: 0xf2f2f2, muted: 0xcccccc, accent: 0xff7a1a, warm: 0xf4cb78 },
            Self::Contrast => NativeColors {
                background: 0x000000, panel: 0x000000, surface: 0x000000,
                raised: 0x202020, border: 0xffffff, text: 0xffffff,
                muted: 0xe0e0e0, accent: 0xffffff, warm: 0xffffff,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slider_fill_stays_white_across_theme_accents() {
        use NativePalette::*;
        for palette in [DivisionDark] {
            let c = palette.slider_colors();
            assert_eq!((c.fill, c.track, c.core, c.alert), (0xf5f5f5, 0x303030, 0x080808, 0xff681f));
            assert_eq!(c.readout, if palette.is_light() { c.core } else { c.fill });
        }
        let c = Contrast.slider_colors();
        assert_eq!((c.fill, c.track, c.alert), (0xffffff, 0, 0xffffff));
    }

    #[test]
    fn legacy_ids_use_the_single_workspace_palette() {
        for id in ["terracotta-dark", "terracotta-light", "plain-dark", "plain-light", "division-dark"] {
            assert_eq!(NativePalette::from_theme_id(id), Some(NativePalette::default()));
        }
        assert_eq!(NativePalette::from_theme_id("unknown"), None);
    }
}
