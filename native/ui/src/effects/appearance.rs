//! Shared appearance data; coverage and emitted light have independent controls.

/// Linear luminance and bounded core energy derived from a packed RGB color.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CoreLight {
    pub luminance: f32,
    pub opacity: f32,
}

fn core_light(rgb: u32, strength: f32) -> CoreLight {
    let luminance = crate::color::relative_luminance(rgb).clamp(0.0, 1.0);
    CoreLight { luminance, opacity: luminance.sqrt() * unit(strength) }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AppearanceId(pub(crate) usize);
impl AppearanceId { pub fn index(self) -> usize { self.0 } }

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Appearance {
    pub color: u32,
    pub opacity: f32,
    pub emission: f32,
    pub softness: f32,
    pub highlight: f32,
}
impl Appearance {
    pub fn new(color: u32) -> Self {
        Self { color, opacity: 1.0, emission: 1.0, softness: 1.0, highlight: 0.25 }
    }
    pub fn coverage(self) -> f32 { unit(self.opacity) }
    pub fn emitted_core(self) -> CoreLight { core_light(self.color, self.emission) }
    pub fn body(self) -> CoreLight { core_light(self.color, 1.0) }
}
pub(crate) fn unit(value: f32) -> f32 {
    if value.is_finite() { value.clamp(0.0, 1.0) } else { 0.0 }
}
pub(crate) fn positive(value: f32) -> f32 {
    if value.is_finite() { value.max(0.0) } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn core_energy_preserves_luminance_and_strength_bounds() {
        let black = core_light(0, 1.0);
        let gray = core_light(0x808080, 1.0);
        let white = core_light(0xffffff, 1.0);
        assert_eq!(black.opacity, 0.0);
        assert!((gray.luminance - 0.2158605).abs() < 0.000001);
        assert!(black.opacity < gray.opacity && gray.opacity < white.opacity);
        assert_eq!(core_light(0xab123456, 0.5), core_light(0x123456, 0.5));
        assert_eq!(core_light(0xffffff, -1.0).opacity, 0.0);
        assert_eq!(core_light(0xffffff, 2.0), white);
        for strength in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!(core_light(0xffffff, strength).opacity, 0.0);
        }
    }

    #[test]
    fn coverage_and_emission_are_independent() {
        let mut appearance = Appearance::new(0x68bacb);
        let body = appearance.body();
        appearance.emission = 0.0;
        assert_eq!(appearance.coverage(), 1.0);
        assert_eq!(appearance.body(), body);
        assert_eq!(appearance.emitted_core().opacity, 0.0);
        appearance.emission = 1.0;
        appearance.opacity = 0.0;
        assert_eq!(appearance.coverage(), 0.0);
        assert!(appearance.emitted_core().opacity > 0.0);
        appearance.opacity = f32::NAN;
        assert_eq!(appearance.coverage(), 0.0);
    }
}
