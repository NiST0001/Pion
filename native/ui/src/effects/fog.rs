//! Layered 2D fog: cached Gaussian lobes approximate depth, with host-timed drift.

use std::f32::consts::TAU;
use super::{appearance::{AppearanceId, unit}, geometry::Point, motion::{Orbit, Pulse, seed}};

#[derive(Clone, Copy, Debug)]
pub struct FogPatch {
    pub center: Point,
    pub radius: f32,
    pub density: f32,
    pub appearance: AppearanceId,
    pub drift: Orbit,
    pub pulse: Pulse,
}
impl FogPatch {
    pub fn sample(self, seconds: f64) -> (Point, f32) {
        (self.center.add(self.drift.offset(seconds)), unit(self.density)*self.pulse.sample(seconds))
    }
}
#[derive(Clone, Debug, Default)]
pub struct FogLayer { pub patches: Vec<FogPatch> }

/// Noise scale and lobe count are explicit build-time quality controls.
#[derive(Clone, Copy, Debug)]
pub struct FogCloud {
    pub center: Point,
    pub radius: f32,
    pub noise_scale: f32,
    pub density: f32,
    pub lobes: usize,
    pub seed: u32,
    pub appearance: AppearanceId,
    pub drift: Orbit,
}
impl FogLayer {
    pub fn cloud(config: FogCloud) -> Option<Self> {
        if !config.center.is_finite() || !config.radius.is_finite() || config.radius <= 0.0
            || !config.noise_scale.is_finite() || config.noise_scale <= 0.0 || config.lobes == 0 { return None; }
        let density = unit(config.density)/(config.lobes as f32).sqrt();
        let patches = (0..config.lobes).map(|i| {
            let angle = seed(i, config.seed)*TAU;
            let distance = seed(i, config.seed.wrapping_add(1)).sqrt()*config.radius;
            FogPatch {
                center:config.center.add(Point { x:angle.cos()*distance, y:angle.sin()*distance }),
                radius:config.noise_scale*(0.65+0.5*seed(i,config.seed.wrapping_add(2))),
                density, appearance:config.appearance, drift:config.drift, pulse:Pulse::default(),
            }
        }).collect();
        Some(Self { patches })
    }
}
