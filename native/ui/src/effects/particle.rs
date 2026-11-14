//! Lightweight particles with shared tracks or independent velocity motion.

use std::sync::Arc;
use super::{appearance::{AppearanceId, unit, positive}, curve::CurveTrack, geometry::Point,
    motion::{Cycle, Pulse, envelope}};

#[derive(Clone, Debug)]
pub enum ParticleMotion {
    AlongCurve { track: Arc<CurveTrack>, offset: f32 },
    Velocity { origin: Point, velocity: Point },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParticleKind { Dust, Defocused, Sparkle }

#[derive(Clone, Debug)]
pub struct Particle {
    pub motion: ParticleMotion,
    pub appearance: AppearanceId,
    pub radius: f32,
    pub opacity: f32,
    /// Initial fraction of a repeating lifetime.
    pub progress: f32,
    /// Seconds per loop; zero keeps the initial progress along the motion source.
    pub lifetime: f32,
    pub fade_edges: bool,
    pub twinkle: Pulse,
    pub kind: ParticleKind,
}
impl Particle {
    pub fn new(motion: ParticleMotion, appearance: AppearanceId) -> Self {
        Self { motion, appearance, radius: 1.0, opacity: 1.0, progress: 0.0, lifetime: 240.0,
            fade_edges: false, twinkle: Pulse::default(), kind: ParticleKind::Dust }
    }
    pub fn sample(&self, seconds: f64) -> ParticleSample {
        let start = if self.progress.is_finite() { self.progress } else { 0.0 };
        let progress = (start + Cycle { period:self.lifetime, phase:0.0 }.progress(seconds)).rem_euclid(1.0);
        let (position, tangent) = match &self.motion {
            ParticleMotion::AlongCurve { track, offset } => {
                let (position, tangent) = track.travel(progress, seconds);
                (position.add(tangent.normal().scale(*offset)), tangent)
            }
            ParticleMotion::Velocity { origin, velocity } => {
                let tangent = if velocity.x == 0.0 && velocity.y == 0.0 { Point { x:1.0, y:0.0 } }
                    else { velocity.normalized() };
                (origin.add(velocity.scale(progress*positive(self.lifetime))), tangent)
            }
        };
        ParticleSample { position, tangent, radius:positive(self.radius),
            opacity:unit(self.opacity)*self.twinkle.sample(seconds)*if self.fade_edges { envelope(progress) } else { 1.0 } }
    }
}
#[derive(Clone, Copy, Debug)]
pub struct ParticleSample { pub position: Point, pub tangent: Point, pub radius: f32, pub opacity: f32 }
#[derive(Clone, Debug, Default)]
pub struct ParticleSystem { pub particles: Vec<Particle> }
