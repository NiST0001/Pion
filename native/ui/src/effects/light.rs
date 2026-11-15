//! Local light sources and optional star-shaped highlights.

use super::{appearance::{AppearanceId, positive}, geometry::Point, motion::{Orbit, Pulse}};

/// Soft crossed lobes. Length and width are design-space semi-axes; the
/// renderer integrates directional Gaussian sources to soften both axes.
#[derive(Clone, Copy, Debug)]
pub struct Flare { pub direction: Point, pub length: f32, pub width: f32, pub strength: f32 }

#[derive(Clone, Copy, Debug)]
pub struct GlowSource {
    pub center: Point,
    pub radius: f32,
    pub hot_radius: f32,
    pub core_radius: f32,
    pub intensity: f32,
    pub opacity: f32,
    pub appearance: AppearanceId,
    pub drift: Orbit,
    pub pulse: Pulse,
    pub flare: Option<Flare>,
}
impl GlowSource {
    pub fn new(center: Point, radius: f32, appearance: AppearanceId) -> Self {
        Self { center, radius, hot_radius:radius*0.24+1.0, core_radius:1.2+radius*0.045,
            intensity:1.0, opacity:1.0, appearance, drift:Orbit::default(), pulse:Pulse::default(), flare:None }
    }
    pub fn sample(self, seconds: f64) -> (Point, f32) {
        (self.center.add(self.drift.offset(seconds)), positive(self.intensity)*self.pulse.sample(seconds))
    }
}
