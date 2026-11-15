//! Artistic glow parameters derived from linearized sRGB luminance.

/// Luminance and bounded glow parameters for a packed RGB color.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glow {
    pub luminance: f32,
    pub opacity: f32,
    pub radius_scale: f32,
}

/// Maps the low 24 bits of `rgb` to glow parameters.
///
/// This is an artistic mapping: the square root of linear luminance determines
/// energy, which scales opacity and diffusion. Finite strength is clamped to
/// 0..=1; non-finite strength is treated as zero. Black emits no glow.
pub fn derive_glow(rgb: u32, strength: f32) -> Glow {
    let luminance = crate::color::relative_luminance(rgb).clamp(0.0, 1.0);
    let strength = if strength.is_finite() {
        strength.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let energy = luminance.sqrt();
    let radius_scale = if energy == 0.0 {
        0.0
    } else {
        (0.55 + 1.45 * energy) * strength.sqrt()
    };
    Glow {
        luminance,
        opacity: energy * strength,
        radius_scale,
    }
}

/// Shared point/ribbon halo controls in design-space units. The source RGB and
/// emission still go through `derive_glow`; coverage is applied by the caller.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlowProfile { pub radius: f32, pub intensity: f32 }
impl Default for GlowProfile {
    fn default() -> Self { Self { radius: 8.0, intensity: 0.45 } }
}
impl GlowProfile {
    pub fn spread(self, glow: Glow, softness: f32) -> f32 {
        super::appearance::positive(self.radius)*glow.radius_scale*super::appearance::unit(softness)
    }
    pub fn peak(self, energy: f32) -> f32 {
        super::appearance::unit(energy)*super::appearance::unit(self.intensity)
    }
    /// Gaussian falloff at distance measured in standard deviations.
    /// Signed distances are symmetric; non-finite distances produce zero.
    pub fn falloff(distance: f32) -> f32 {
        if !distance.is_finite() { return 0.0; }
        let distance = distance.abs();
        (-0.5*distance*distance).exp()
    }
}

#[cfg(test)]
mod tests {
    use super::{derive_glow, GlowProfile};

    #[test]
    fn luminance_and_glow_follow_color_brightness() {
        let black = derive_glow(0, 1.0);
        let gray = derive_glow(0x808080, 1.0);
        let white = derive_glow(0xffffff, 1.0);
        assert_eq!(black.opacity, 0.0);
        assert_eq!(black.radius_scale, 0.0);
        assert!((gray.luminance - 0.2158605).abs() < 0.000001);
        assert!((white.luminance - 1.0).abs() < 0.000001);
        assert!(black.opacity < gray.opacity && gray.opacity < white.opacity);
        assert!(black.radius_scale < gray.radius_scale && gray.radius_scale < white.radius_scale);
        let red = derive_glow(0xff0000, 1.0);
        let green = derive_glow(0x00ff00, 1.0);
        let blue = derive_glow(0x0000ff, 1.0);
        assert!(green.luminance > red.luminance && red.luminance > blue.luminance);
        assert!(green.opacity > red.opacity && red.opacity > blue.opacity);
        assert!(green.radius_scale > red.radius_scale && red.radius_scale > blue.radius_scale);
        assert_eq!(derive_glow(0xab123456, 0.5), derive_glow(0x123456, 0.5));
    }

    #[test]
    fn gaussian_falloff_is_symmetric_and_monotone() {
        assert_eq!(GlowProfile::falloff(0.0), 1.0);
        let mut previous = 1.0;
        for distance in [0.25, 0.5, 1.0, 2.0, 4.0, 8.0] {
            let value = GlowProfile::falloff(distance);
            assert!(value > 0.0 && value < previous);
            assert_eq!(value, GlowProfile::falloff(-distance));
            previous = value;
        }
        assert!((GlowProfile::falloff(1.0) - (-0.5_f32).exp()).abs() < 0.000001);
        assert!(GlowProfile::falloff(8.0) < 0.000001);
        for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!(GlowProfile::falloff(value), 0.0);
        }
    }

    #[test]
    fn profile_keeps_emission_and_coverage_separate() {
        let profile = GlowProfile::default();
        let glow = derive_glow(0xffffff, 1.0);
        assert_eq!(profile.spread(glow, 0.5), 8.0);
        assert_eq!(profile.peak(glow.opacity), 0.45);
        let coverage = 0.25;
        assert_eq!(profile.peak(glow.opacity) * coverage, 0.45 * coverage);
        assert_eq!(profile.spread(derive_glow(0xffffff, 0.0), 1.0), 0.0);
        assert_eq!(profile.spread(glow, f32::NAN), 0.0);
        assert_eq!(profile.peak(f32::NAN), 0.0);
    }

    #[test]
    fn strength_is_bounded_and_non_finite_is_zero() {
        let off = derive_glow(0xffffff, 0.0);
        let half = derive_glow(0xffffff, 0.5);
        let full = derive_glow(0xffffff, 1.0);
        assert_eq!(off.opacity, 0.0);
        assert_eq!(off.radius_scale, 0.0);
        assert!(off.opacity < half.opacity && half.opacity < full.opacity);
        assert!(off.radius_scale < half.radius_scale && half.radius_scale < full.radius_scale);
        assert_eq!(derive_glow(0xffffff, -1.0), off);
        assert_eq!(derive_glow(0xffffff, 2.0), full);
        for strength in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!(derive_glow(0xffffff, strength), off);
        }
    }
}
