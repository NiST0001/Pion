//! Immutable sampled tracks shared by ribbons and particle systems.

use std::{f32::consts::TAU, sync::Arc};
use super::{appearance::{AppearanceId, unit}, geometry::Point, motion::{Cycle, bump, envelope}};

#[derive(Clone, Copy, Debug)]
pub struct CurveNode {
    pub position: Point,
    pub drift: Point,
    pub energy: f32,
    pub width_scale: f32,
}
impl CurveNode {
    pub fn new(position: Point) -> Self {
        Self { position, drift: Point::default(), energy: 1.0, width_scale: 1.0 }
    }
}
#[derive(Clone, Copy, Debug)]
struct CachedNode { node: CurveNode, tangent: Point }
impl CachedNode {
    fn position(self, sway: f32) -> Point { self.node.position.add(self.node.drift.scale(sway)) }
}

/// Geometry, tangent and arc-length caches are built once. Particle references
/// hold this exact track even when unrelated scene layers are reordered.
#[derive(Debug)]
pub struct CurveTrack {
    nodes: Vec<CachedNode>,
    distances: Vec<f32>,
    motion: Cycle,
}
impl CurveTrack {
    pub fn new(nodes: Vec<CurveNode>, motion: Cycle) -> Option<Self> {
        if nodes.len() < 2 || nodes.iter().any(|n| !n.position.is_finite() || !n.drift.is_finite()
            || !n.energy.is_finite() || !n.width_scale.is_finite() || n.width_scale < 0.0) { return None; }
        let mut distances = vec![0.0; nodes.len()];
        for i in 1..nodes.len() { distances[i] = distances[i-1] + nodes[i].position.distance(nodes[i-1].position); }
        let length = *distances.last()?;
        if !length.is_finite() || length <= 0.0 { return None; }
        for distance in &mut distances { *distance /= length; }
        let cached = nodes.iter().enumerate().map(|(i, node)| {
            let a = nodes[i.saturating_sub(1)].position;
            let b = nodes[(i+1).min(nodes.len()-1)].position;
            CachedNode { node: CurveNode { energy: unit(node.energy), ..*node },
                tangent: Point { x:b.x-a.x, y:b.y-a.y }.normalized() }
        }).collect();
        Some(Self { nodes: cached, distances, motion })
    }
    pub fn cubic(points: [Point; 4], steps: usize, motion: Cycle) -> Option<Self> {
        if steps == 0 { return None; }
        Self::new((0..=steps).map(|i| {
            let t = i as f32/steps as f32;
            let u = 1.0-t;
            CurveNode::new(points[0].scale(u*u*u).add(points[1].scale(3.0*u*u*t))
                .add(points[2].scale(3.0*u*t*t)).add(points[3].scale(t*t*t)))
        }).collect(), motion)
    }
    pub fn distances(&self) -> &[f32] { &self.distances }
    pub fn motion(&self) -> Cycle { self.motion }
    pub fn samples(&self, seconds: f64) -> impl ExactSizeIterator<Item = CurveSample> + '_ {
        let sway = self.motion.angle(seconds).sin();
        self.nodes.iter().map(move |node| CurveSample {
            position: node.position(sway), normal: node.tangent.normal(),
            energy: node.node.energy, width_scale: node.node.width_scale,
        })
    }
    pub fn travel(&self, progress: f32, seconds: f64) -> (Point, Point) {
        let progress = unit(progress);
        let upper = self.distances.partition_point(|d| *d < progress).clamp(1, self.nodes.len()-1);
        let fraction = (progress-self.distances[upper-1])
            / (self.distances[upper]-self.distances[upper-1]).max(0.000001);
        let sway = self.motion.angle(seconds).sin();
        let a = self.nodes[upper-1];
        let b = self.nodes[upper];
        (a.position(sway).lerp(b.position(sway), fraction), a.tangent.lerp(b.tangent, fraction).normalized())
    }
}

#[derive(Clone, Copy, Debug)]
pub struct CurveSample { pub position: Point, pub normal: Point, pub energy: f32, pub width_scale: f32 }

#[derive(Clone, Copy, Debug)]
pub struct FlowHighlight { pub cycle: Cycle, pub depth: f32, pub width: f32 }
impl FlowHighlight {
    fn prepare(self, seconds: f64) -> impl Fn(f32) -> f32 {
        let phase = if self.cycle.phase.is_finite() { self.cycle.phase/TAU } else { 0.0 };
        let progress = (phase+self.cycle.progress(seconds)).rem_euclid(1.0);
        let valid = self.width.is_finite() && self.width > 0.0;
        let depth = if valid { unit(self.depth) } else { 0.0 };
        let width = if valid { self.width } else { 1.0 };
        let peak = depth*envelope(progress);
        move |t| 1.0-depth + peak*bump(t-progress, width)
    }
}

#[derive(Clone, Debug)]
pub struct Curve {
    pub track: Arc<CurveTrack>,
    pub appearance: AppearanceId,
    pub width: f32,
    pub opacity: f32,
    /// Energy before the scene's exposure curve; separate from coverage.
    pub intensity: f32,
    pub light_taper: f32,
    pub veil: bool,
    pub highlight: Option<FlowHighlight>,
}
impl Curve {
    pub fn new(track: Arc<CurveTrack>, appearance: AppearanceId) -> Self {
        Self { track, appearance, width: 1.0, opacity: 1.0, intensity: 1.0,
            light_taper: 0.0, veil: false, highlight: None }
    }
    pub fn samples(&self, seconds: f64) -> impl ExactSizeIterator<Item = CurveSample> + '_ {
        let steps = (self.track.nodes.len()-1) as f32;
        let highlight = self.highlight.map(|flow| flow.prepare(seconds));
        self.track.samples(seconds).enumerate().map(move |(i, sample)| CurveSample {
            energy: sample.energy*highlight.as_ref().map_or(1.0, |flow| flow(i as f32/steps)),
            ..sample
        })
    }
}
#[derive(Clone, Debug, Default)]
pub struct CurveLayer { pub curves: Vec<Curve> }
