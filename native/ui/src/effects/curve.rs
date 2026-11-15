//! Immutable sampled tracks shared by ribbons and particle systems.

use std::{f32::consts::TAU, sync::Arc};
use super::{appearance::{AppearanceId, unit}, bezier::BezierSpline, geometry::Point, motion::{Cycle, bump, envelope}, ribbon_surface::RibbonSurface};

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
    guide: Option<BezierSpline>,
    surface: Option<(Arc<RibbonSurface>, f32)>,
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
        Some(Self { nodes: cached, distances, motion, guide: None, surface: None })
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
    pub fn bezier_guide(&self) -> Option<&BezierSpline> { self.guide.as_ref() }
    pub fn with_bezier_guide(mut self, guide: BezierSpline) -> Self { self.guide = Some(guide); self }
    pub fn surface(&self) -> Option<(&Arc<RibbonSurface>, f32)> { self.surface.as_ref().map(|(surface, lane)| (surface, *lane)) }
    pub fn with_surface(mut self, surface: Arc<RibbonSurface>, lane: f32) -> Option<Self> {
        if !lane.is_finite() || !(0.0..=1.0).contains(&lane) { return None; }
        self.surface = Some((surface, lane));
        Some(self)
    }
    pub fn nodes(&self) -> impl ExactSizeIterator<Item = CurveNode> + '_ {
        self.nodes.iter().map(|cached| cached.node)
    }
    pub fn with_positions(&self, positions: &[Point]) -> Option<Self> {
        if positions.len() != self.nodes.len() { return None; }
        let nodes = self.nodes().zip(positions.iter().copied())
            .map(|(node, position)| CurveNode { position, ..node }).collect();
        let mut track = Self::new(nodes, self.motion)?;
        track.guide = self.guide.clone();
        track.surface = self.surface.clone();
        Some(track)
    }
    /// Drift at the uniform node parameter used by the guide, at host time.
    pub fn deformation_offset(&self, t: f32, seconds: f64) -> Point {
        let progress = unit(t)*(self.nodes.len()-1) as f32;
        let lower = (progress as usize).min(self.nodes.len()-2);
        let fraction = progress-lower as f32;
        self.nodes[lower].node.drift.lerp(self.nodes[lower+1].node.drift, fraction)
            .scale(self.motion.angle(seconds).sin())
    }
    pub fn samples(&self, seconds: f64) -> impl ExactSizeIterator<Item = CurveSample> + '_ {
        let sway = self.motion.angle(seconds).sin();
        self.nodes.iter().map(move |node| CurveSample {
            position: node.position(sway), normal: node.tangent.normal(),
            energy: node.node.energy, width_scale: node.node.width_scale, opacity: 1.0,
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
pub struct CurveSample { pub position: Point, pub normal: Point, pub energy: f32, pub width_scale: f32, pub opacity: f32 }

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

/// Smooth, arc-length brightness variation independent of curve geometry.
#[derive(Clone, Copy, Debug)]
pub struct CurveLuminance {
    pub contrast: f32,
    pub cycles: f32,
    pub end_fade: f32,
    pub motion: Cycle,
}
impl Default for CurveLuminance {
    fn default() -> Self {
        Self { contrast: 0.9, cycles: 2.6, end_fade: 0.12,
            motion: Cycle { period: 210.0, phase: 0.0 } }
    }
}
impl CurveLuminance {
    pub fn sample(self, distance: f32, seconds: f64) -> f32 {
        self.prepare(seconds)(distance)
    }
    fn prepare(self, seconds: f64) -> impl Fn(f32) -> f32 {
        let contrast = unit(self.contrast);
        let cycles = if self.cycles.is_finite() { self.cycles.clamp(0.25, 12.0) } else { 2.6 };
        let fade = if self.end_fade.is_finite() { self.end_fade.clamp(0.0, 0.45) } else { 0.0 };
        let phase = if self.motion.phase.is_finite() { self.motion.phase.rem_euclid(TAU) } else { 0.0 };
        let first = Cycle { phase, ..self.motion }.angle(seconds);
        let second_period = if self.motion.period.is_finite() && self.motion.period > 0.0 {
            ((self.motion.period as f64 * 1.618).min(f32::MAX as f64)) as f32
        } else { 0.0 };
        let second = Cycle { period: second_period, phase }.angle(seconds);
        move |distance| {
            let t = unit(distance);
            let edge = if fade > 0.0 {
                let x = (t / fade).min((1.0-t) / fade).clamp(0.0, 1.0);
                x*x*(3.0-2.0*x)
            } else { 1.0 };
            let a = (0.5+0.5*(TAU*cycles*t-first).cos()).powi(3);
            let b = (0.5+0.5*(TAU*cycles*0.57*t+second).cos()).powi(2);
            edge * (1.0-contrast + contrast*(0.65*a+0.35*b))
        }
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
    /// Multiplies the shared material halo radius, independently of core width.
    pub glow_spread: f32,
    pub highlight: Option<FlowHighlight>,
    pub luminance: Option<CurveLuminance>,
    pub opacity_profile: Option<CurveLuminance>,
}
impl Curve {
    pub fn new(track: Arc<CurveTrack>, appearance: AppearanceId) -> Self {
        Self { track, appearance, width: 1.0, opacity: 1.0, intensity: 1.0,
            light_taper: 0.0, glow_spread: 1.0, highlight: None, luminance: None, opacity_profile: None }
    }
    pub fn samples(&self, seconds: f64) -> impl ExactSizeIterator<Item = CurveSample> + '_ {
        let highlight = self.highlight.map(|flow| flow.prepare(seconds));
        let luminance = self.luminance.map(|value| value.prepare(seconds));
        let opacity_profile = self.opacity_profile.map(|value| value.prepare(seconds));
        let opacity = unit(self.opacity);
        self.track.samples(seconds).zip(self.track.distances().iter().copied()).map(move |(sample, distance)| CurveSample {
            energy: sample.energy * highlight.as_ref().map_or(1.0, |flow| flow(distance))
                * luminance.as_ref().map_or(1.0, |value| value(distance)),
            opacity: opacity * opacity_profile.as_ref().map_or(1.0, |value| value(distance)),
            ..sample
        })
    }
}
#[derive(Clone, Debug, Default)]
pub struct CurveLayer { pub curves: Vec<Curve> }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positions_preserve_metadata_and_original_arc() {
        let guide = BezierSpline::from_cubics(&[
            Point { x: 0.0, y: 0.0 }, Point { x: 1.0, y: 0.0 },
            Point { x: 2.0, y: 0.0 }, Point { x: 3.0, y: 0.0 },
        ]).unwrap();
        let motion = Cycle { period: 4.0, phase: 0.0 };
        let original = Arc::new(CurveTrack::new(vec![
            CurveNode { position: Point { x: 0.0, y: 0.0 }, drift: Point { x: 0.0, y: 2.0 }, energy: 0.3, width_scale: 0.5 },
            CurveNode { position: Point { x: 3.0, y: 0.0 }, drift: Point { x: 0.0, y: 4.0 }, energy: 0.8, width_scale: 2.0 },
        ], motion).unwrap().with_bezier_guide(guide.clone()));
        let shared = original.clone();
        let edited = original.with_positions(&[Point { x: 0.0, y: 1.0 }, Point { x: 3.0, y: 2.0 }]).unwrap();
        assert!(Arc::ptr_eq(&original, &shared));
        assert_eq!(original.nodes().next().unwrap().position.y, 0.0);
        assert_eq!(edited.bezier_guide(), Some(&guide));
        assert_eq!(edited.motion().period, motion.period);
        let nodes: Vec<_> = edited.nodes().collect();
        assert_eq!(nodes[0].energy, 0.3);
        assert_eq!(nodes[1].width_scale, 2.0);
        assert_eq!(nodes[1].drift.y, 4.0);
        assert!((edited.deformation_offset(0.5, 1.0).y - 3.0).abs() < 0.00001);
        assert!(original.with_positions(&[]).is_none());
        assert!(original.with_positions(&[Point { x: f32::NAN, y: 0.0 }; 2]).is_none());
    }

    #[test]
    fn luminance_fades_ends_and_varies_within_curve() {
        let luminance = CurveLuminance::default();
        assert_eq!(luminance.sample(0.0, 0.0), 0.0);
        assert_eq!(luminance.sample(1.0, 0.0), 0.0);
        let values: Vec<_> = (15..85).map(|i| luminance.sample(i as f32 / 100.0, 0.0)).collect();
        let low = values.iter().copied().fold(f32::INFINITY, f32::min);
        let high = values.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        assert!(high - low > 0.25);
        let flat = CurveLuminance { contrast: 0.0, ..luminance };
        assert_eq!(flat.sample(0.0, 0.0), 0.0);
        assert_eq!(flat.sample(0.5, 0.0), 1.0);
        assert!(flat.sample(0.06, 0.0) > 0.0 && flat.sample(0.06, 0.0) < 1.0);
        assert_eq!(CurveLuminance { end_fade: 0.0, ..flat }.sample(0.0, 0.0), 1.0);
    }

    #[test]
    fn arc_length_modulates_energy_without_changing_geometry() {
        let track = Arc::new(CurveTrack::new(vec![
            CurveNode::new(Point { x: 0.0, y: 0.0 }),
            CurveNode::new(Point { x: 1.0, y: 0.0 }),
            CurveNode::new(Point { x: 10.0, y: 0.0 }),
        ], Cycle::default()).unwrap());
        let luminance = CurveLuminance::default();
        let mut curve = Curve::new(track.clone(), AppearanceId(0));
        let original: Vec<_> = curve.samples(0.0).collect();
        let travel = track.travel(0.4, 0.0);
        curve.luminance = Some(luminance);
        let changed: Vec<_> = curve.samples(0.0).collect();
        assert!(Arc::ptr_eq(&track, &curve.track));
        assert_eq!(travel, curve.track.travel(0.4, 0.0));
        assert!((changed[1].energy-luminance.sample(0.1, 0.0)).abs() < 0.00001);
        assert!((changed[1].energy-luminance.sample(0.5, 0.0)).abs() > 0.01);
        for (a, b) in original.iter().zip(&changed) {
            assert_eq!(a.position, b.position);
            assert_eq!(a.normal, b.normal);
            assert_eq!(a.width_scale, b.width_scale);
        }
    }

    #[test]
    fn opacity_profile_is_independent_of_energy_and_geometry() {
        let track = Arc::new(CurveTrack::cubic([
            Point { x:0.0, y:0.0 }, Point { x:1.0, y:0.0 },
            Point { x:2.0, y:0.0 }, Point { x:3.0, y:0.0 },
        ], 32, Cycle::default()).unwrap());
        let mut curve = Curve::new(track.clone(), AppearanceId(0));
        let baseline: Vec<_> = curve.samples(0.0).collect();
        assert!(track.samples(0.0).all(|s| s.opacity == 1.0));
        curve.opacity = 0.7;
        curve.opacity_profile = Some(CurveLuminance::default());
        let varying: Vec<_> = curve.samples(0.0).collect();
        assert!(varying.iter().any(|s| s.opacity > 0.1));
        assert_eq!(varying[0].opacity, 0.0);
        for (a,b) in baseline.iter().zip(&varying) {
            assert_eq!(a.position, b.position);
            assert_eq!(a.energy, b.energy);
        }
        curve.opacity = 0.0;
        assert!(curve.samples(0.0).all(|s| s.opacity == 0.0 && s.energy == 1.0));
    }

    #[test]
    fn luminance_is_continuous_at_cycle_wrap_and_finite_for_invalid_inputs() {
        let luminance = CurveLuminance::default();
        for period in [210.0, 210.0*1.618] {
            let before = luminance.sample(0.37, period-0.001);
            let after = luminance.sample(0.37, period+0.001);
            assert!((before-after).abs() < 0.001);
        }
        let invalid = CurveLuminance { contrast: f32::NAN, cycles: f32::INFINITY,
            end_fade: f32::NAN, motion: Cycle { period: f32::MAX, phase: f32::MAX } };
        for seconds in [f64::NAN, f64::INFINITY, f64::MAX] {
            for distance in [f32::NAN, f32::INFINITY, 0.5] {
                assert!(invalid.sample(distance, seconds).is_finite());
            }
        }
    }
}
