//! Shared appearance data; coverage and emitted light have independent controls.

use super::glow::{Glow, GlowProfile, derive_glow};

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
    pub halo: GlowProfile,
}
impl Appearance {
    pub fn new(color: u32) -> Self {
        Self { color, opacity: 1.0, emission: 1.0, softness: 1.0, highlight: 0.25, halo:GlowProfile::default() }
    }
    pub fn coverage(self) -> f32 { unit(self.opacity) }
    pub fn glow(self) -> Glow { derive_glow(self.color, self.emission) }
    pub fn body(self) -> Glow { derive_glow(self.color, 1.0) }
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
    fn coverage_and_emission_are_independent() {
        let mut appearance = Appearance::new(0x68bacb);
        let body = appearance.body();
        appearance.emission = 0.0;
        assert_eq!(appearance.coverage(), 1.0);
        assert_eq!(appearance.body(), body);
        assert_eq!(appearance.glow().opacity, 0.0);
        appearance.emission = 1.0;
        appearance.opacity = 0.0;
        assert_eq!(appearance.coverage(), 0.0);
        assert!(appearance.glow().opacity > 0.0);
        appearance.opacity = f32::NAN;
        assert_eq!(appearance.coverage(), 0.0);
    }
}
