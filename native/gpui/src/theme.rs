//! Pion theme IDs and pure RGB fixture palettes.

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
    Tidal,
    Pearl,
    Contrast,
    TerracottaDark, TerracottaLight, PlainDark, PlainLight, DivisionDark,
}

impl NativePalette {
    pub fn label(self) -> &'static str {
        match self { Self::Tidal => "光潮", Self::Pearl => "珍珠", Self::Contrast => "高对比",
            Self::TerracottaDark => "陶土深色", Self::TerracottaLight => "陶土浅色",
            Self::PlainDark => "极简深色", Self::PlainLight => "极简浅色", Self::DivisionDark => "Division 深色" }
    }

    pub fn alternate(self) -> Self {
        match self { Self::Tidal => Self::Pearl, Self::Pearl | Self::Contrast => Self::Tidal,
            Self::TerracottaDark => Self::TerracottaLight, Self::TerracottaLight => Self::TerracottaDark,
            Self::PlainDark => Self::PlainLight, Self::PlainLight => Self::PlainDark, Self::DivisionDark => Self::TerracottaDark }
    }

    pub fn from_theme_id(id: &str) -> Option<Self> {
        Some(match id { "terracotta-dark" => Self::TerracottaDark, "terracotta-light" => Self::TerracottaLight,
            "plain-dark" => Self::PlainDark, "plain-light" => Self::PlainLight, "division-dark" => Self::DivisionDark, _ => return None })
    }
    pub fn is_light(self) -> bool { matches!(self, Self::TerracottaLight | Self::PlainLight) }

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
            // Shared base.css / themes/division.css tokens, kept independent of fixture IDs.
            Self::TerracottaDark => NativeColors { background: 0x262624, panel: 0x1f1f1d, surface: 0x34322f,
                raised: 0x373532, border: 0x403d38, text: 0xeeeae4, muted: 0xb6afa7, accent: 0xd97757, warm: 0xe1b36f },
            Self::TerracottaLight => NativeColors { background: 0xffffff, panel: 0xffffff, surface: 0xffffff,
                raised: 0xe8e4de, border: 0xd8d1c8, text: 0x2f2b28, muted: 0x706961, accent: 0xc96748, warm: 0xa36f2b },
            Self::PlainDark => NativeColors { background: 0x171717, panel: 0x1f1f1f, surface: 0x262626,
                raised: 0x2d2d2d, border: 0x383838, text: 0xf2f2f2, muted: 0xb7b7b7, accent: 0xf1f1ef, warm: 0xd4aa6a },
            Self::PlainLight => NativeColors { background: 0xffffff, panel: 0xffffff, surface: 0xffffff,
                raised: 0xe9e9e9, border: 0xd8d8d8, text: 0x202020, muted: 0x686868, accent: 0x202020, warm: 0x956d34 },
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
    fn saved_ids_keep_their_palettes_and_appearance() {
        for (id, palette, light, background) in [
            ("terracotta-dark", NativePalette::TerracottaDark, false, 0x262624),
            ("terracotta-light", NativePalette::TerracottaLight, true, 0xffffff),
            ("plain-dark", NativePalette::PlainDark, false, 0x171717),
            ("plain-light", NativePalette::PlainLight, true, 0xffffff),
            ("division-dark", NativePalette::DivisionDark, false, 0x1c1c1c),
        ] {
            assert_eq!(NativePalette::from_theme_id(id), Some(palette));
            assert_eq!(palette.is_light(), light);
            assert_eq!(palette.colors().background, background);
        }
        assert_eq!(NativePalette::from_theme_id("tidal"), None);
        assert_eq!(NativePalette::from_theme_id("unknown"), None);
    }

    #[test]
    fn fixture_palettes_and_alternates_remain_available() {
        let initial = NativePalette::default();
        assert_eq!(initial, NativePalette::Tidal);
        assert_eq!(initial.alternate(), NativePalette::Pearl);
        assert_eq!(initial.alternate().alternate(), initial);
        assert_eq!(initial.colors().background, 0x101d25);
        assert_eq!(NativePalette::Pearl.colors().background, 0x191621);
        assert_eq!(NativePalette::Contrast.colors().border, 0xffffff);
        assert_eq!(NativePalette::DivisionDark.alternate(), NativePalette::TerracottaDark);
    }
}
