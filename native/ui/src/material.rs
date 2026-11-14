//! RGB-driven glass appearance parameters.

use crate::color::relative_luminance;

/// Opacity parameters for a glass-like surface, using an sRGB base color.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlassStyle {
    pub base_rgb: u32,
    pub base_opacity: f32,
    pub reflection_opacity: f32,
    pub edge_opacity: f32,
}

/// Derives a fixed design treatment from the base color and strength.
///
/// Finite strength is clamped to `0..=1`; non-finite values use zero.
/// This is an artistic approximation without physical lighting or sampling.
pub fn derive_glass_style(base_color: u32, strength: f32) -> GlassStyle {
    let base_rgb = base_color & 0x00ff_ffff;
    let s = if strength.is_finite() {
        strength.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let d = 1.0 - relative_luminance(base_rgb);
    GlassStyle {
        base_rgb,
        base_opacity: 1.0 - 0.22 * s,
        reflection_opacity: (0.04 + 0.12 * d) * s,
        edge_opacity: (0.08 + 0.20 * d) * s,
    }
}

#[cfg(test)]
mod tests {
    use super::derive_glass_style;

    #[test]
    fn strength_and_color_boundaries() {
        let off = derive_glass_style(0xab12_3456, 0.0);
        assert_eq!(off.base_rgb, 0x12_3456);
        assert_eq!(off.base_opacity, 1.0);
        assert_eq!(off.reflection_opacity, 0.0);
        assert_eq!(off.edge_opacity, 0.0);
        for strength in [-1.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!(derive_glass_style(0x12_3456, strength), off);
        }
        assert_eq!(derive_glass_style(0, 2.0), derive_glass_style(0, 1.0));

        let black = derive_glass_style(0, 1.0);
        let white = derive_glass_style(0xffffff, 1.0);
        for (actual, expected) in [
            (black.base_opacity, 0.78),
            (black.reflection_opacity, 0.16),
            (black.edge_opacity, 0.28),
            (white.reflection_opacity, 0.04),
            (white.edge_opacity, 0.08),
        ] {
            assert!((actual - expected).abs() < 0.000001);
        }
        let half = derive_glass_style(0, 0.5);
        assert!((half.base_opacity - 0.89).abs() < 0.000001);
        assert!((half.reflection_opacity - 0.08).abs() < 0.000001);
        assert!((half.edge_opacity - 0.14).abs() < 0.000001);
    }

    #[test]
    fn darker_grays_have_stronger_reflections_and_edges() {
        let mut previous = derive_glass_style(0, 1.0);
        for value in 1..=255 {
            let current = derive_glass_style(value * 0x010101, 1.0);
            assert!(current.reflection_opacity < previous.reflection_opacity);
            assert!(current.edge_opacity < previous.edge_opacity);
            previous = current;
        }
    }
}
