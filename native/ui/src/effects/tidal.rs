//! The existing tidal composition expressed entirely as a reusable scene preset.

use std::{f32::consts::{PI, TAU}, sync::Arc};
use super::{
    appearance::Appearance,
    curve::{Curve, CurveLayer, CurveNode, CurveTrack, FlowHighlight},
    fog::{FogLayer, FogPatch}, geometry::{DesignSize, Point}, light::{Flare, GlowSource},
    motion::{Cycle, Orbit, Pulse, envelope, seed},
    particle::{Particle, ParticleKind, ParticleMotion, ParticleSystem},
    scene::{BackgroundScene, LayerContent, SceneLayer, SceneLook, Shade},
};

pub const DESIGN_WIDTH: f32 = 1600.0;
pub const DESIGN_HEIGHT: f32 = 1000.0;
pub const STRAND_COUNT: usize = 168;
pub const PARTICLE_COUNT: usize = 3600;
pub const PATH_STEPS: usize = 128;
const BUNDLE_SIZES: [usize; 5] = [64, 40, 24, 24, 16];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Channel { Mist, Cyan, Ice, Gold }

#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub background: u32,
    pub mist: u32,
    pub cyan: u32,
    pub ice: u32,
    pub gold: u32,
}

impl Default for Palette {
    fn default() -> Self {
        Self { background: 0x101d25, mist: 0x254859, cyan: 0x3e91ac, ice: 0xd5eef1, gold: 0xdcb98a }
    }
}
impl Palette {
    pub fn color(self, channel: Channel) -> u32 {
        match channel {
            Channel::Mist => self.mist,
            Channel::Cyan => self.cyan,
            Channel::Ice => self.ice,
            Channel::Gold => self.gold,
        }
    }
}

// Separate breaker, crown, orbit, reflection and distant wisps. Adjacent
// cubics share tangent direction; local light reveals only parts of each arc.
const SPINES: [&[(f32, f32)]; 5] = [
    &[(0.00,0.78),(0.25,0.78),(0.42,0.62),(0.58,0.69),
      (0.74,0.76),(0.76,0.73),(0.68,0.65),
      (0.60,0.57),(0.47,0.50),(0.55,0.48),
      (0.63,0.46),(0.72,0.61),(0.83,0.53),
      (0.94,0.45),(0.95,0.31),(0.90,0.27)],
    &[(0.48,0.64),(0.64,0.57),(0.80,0.71),(0.88,0.52),
      (0.96,0.33),(0.95,0.24),(0.87,0.22),
      (0.79,0.20),(0.69,0.30),(0.64,0.40)],
    &[(0.25,0.73),(0.41,0.64),(0.42,0.34),(0.68,0.21),
      (0.94,0.08),(1.04,0.22),(0.91,0.48),
      (0.78,0.74),(0.57,0.39),(0.35,0.31)],
    &[(0.12,0.83),(0.36,0.79),(0.71,0.72),(0.86,0.78),
      (1.01,0.84),(0.70,0.85),(0.54,0.81),
      (0.38,0.77),(0.51,0.71),(0.68,0.72)],
    &[(0.26,0.70),(0.50,0.71),(0.38,0.25),(0.72,0.10),
      (1.06,-0.05),(1.12,0.14),(1.02,0.39)],
];

// Local caustics concentrate exposure instead of illuminating an entire cable.
const LIGHTS: [(f32, f32, f32, f32, Channel, bool); 12] = [
    (0.897,0.282,32.0,0.78,Channel::Gold,true),
    (0.745,0.583,22.0,0.65,Channel::Gold,true),
    (0.545,0.657,14.0,0.67,Channel::Ice,true),
    (0.673,0.653,9.0,0.78,Channel::Ice,true),
    (0.828,0.213,8.0,0.75,Channel::Ice,true),
    (0.630,0.510,11.0,0.50,Channel::Ice,true),
    (0.462,0.397,5.0,0.55,Channel::Ice,true),
    (0.912,0.472,10.0,0.40,Channel::Gold,true),
    (0.886,0.785,16.0,0.60,Channel::Gold,true),
    (0.800,0.360,100.0,0.40,Channel::Cyan,false),
    (0.590,0.570,90.0,0.32,Channel::Cyan,false),
    (0.780,0.690,70.0,0.20,Channel::Gold,false),
];
fn illumination(position: Point) -> f32 {
    LIGHTS.iter().filter(|light| light.5).map(|&(x,y,r,_,_,_)| {
        let distance = position.distance(Point { x: x*DESIGN_WIDTH, y: y*DESIGN_HEIGHT });
        (-(distance / (140.0+r*2.0)).powi(2)).exp()*0.68
    }).sum::<f32>().min(1.0)
}

fn spine(bundle: usize, t: f32) -> (Point, Point) {
    let segments = (SPINES[bundle].len()-1)/3;
    let progress = t*segments as f32;
    let segment = (progress as usize).min(segments-1);
    let (start, t) = (segment*3, progress-segment as f32);
    let p: [Point; 4] = std::array::from_fn(|i| {
        let (x, y) = SPINES[bundle][start + i];
        Point { x: x * DESIGN_WIDTH, y: y * DESIGN_HEIGHT }
    });
    let u = 1.0 - t;
    let position = p[0].scale(u*u*u).add(p[1].scale(3.0*u*u*t))
        .add(p[2].scale(3.0*u*t*t)).add(p[3].scale(t*t*t));
    let tangent = Point {
        x: u*u*(p[1].x-p[0].x) + 2.0*u*t*(p[2].x-p[1].x) + t*t*(p[3].x-p[2].x),
        y: u*u*(p[1].y-p[0].y) + 2.0*u*t*(p[2].y-p[1].y) + t*t*(p[3].y-p[2].y),
    };
    (position, tangent.scale(1.0 / tangent.x.hypot(tangent.y).max(0.001)))
}

fn ribbon_node(bundle: usize, lane: f32, phase: f32, t: f32) -> CurveNode {
    let (center, tangent) = spine(bundle, t);
    // Transform the whole curve before adding fine wisps. Pure normal offsets
    // beyond a tight bend's radius produce cusps and the old cable-like ridges.
    let angle = lane*0.10 + phase.cos()*0.035;
    let (sin, cos) = angle.sin_cos();
    let sx = 1.0 + lane*0.14;
    let sy = 1.0 + lane*[0.26,0.32,0.40,0.16,0.35][bundle];
    let transform = |p: Point| Point { x:p.x*sx*cos-p.y*sy*sin, y:p.x*sx*sin+p.y*sy*cos };
    let pivot = Point { x: DESIGN_WIDTH*0.73, y: DESIGN_HEIGHT*0.55 };
    let center = transform(Point { x:center.x-pivot.x, y:center.y-pivot.y }).add(pivot);
    let direction = transform(tangent);
    let tangent = direction.scale(1.0/direction.x.hypot(direction.y).max(0.001));
    let normal = Point { x: -tangent.y, y: tangent.x };
    let wisps = (PI*t).sin() * (6.0*(TAU*t*1.7+phase).sin() + 9.0*(TAU*t*0.7+phase).sin());
    let position = center.add(normal.scale(wisps));
    CurveNode {
        position, width_scale: 1.0,
        drift: normal.scale((4.0 + lane.abs()*4.0) * (PI*t).sin() * (PI*t + phase).cos()),
        energy: envelope(t) * (0.045 + 0.955*illumination(position))
            * (0.12 + 0.88*(0.5 + 0.5*(TAU*t*1.4 + phase).sin()).powi(4)),
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct TidalPreset { pub palette: Palette }
impl TidalPreset {
    pub fn build(self) -> BackgroundScene {
        let mut scene = BackgroundScene::new(DesignSize { width:DESIGN_WIDTH, height:DESIGN_HEIGHT }, self.palette.background);
        scene.backdrop.shade = Some(Shade { angle:110.0, opacity:0.48 });
        scene.look = SceneLook { color_gain:1.35, curve_exposure:3.8, particle_gain:1.45 };
        let materials = [Channel::Mist,Channel::Cyan,Channel::Ice,Channel::Gold].map(|channel| {
            let mut appearance = Appearance::new(self.palette.color(channel));
            if channel == Channel::Ice { appearance.highlight = 0.60; }
            scene.add_appearance(appearance)
        });
        let material = |channel: Channel| materials[channel as usize];
        let mut ribbons = Vec::with_capacity(STRAND_COUNT);
        for (bundle, count) in BUNDLE_SIZES.into_iter().enumerate() {
            for lane_index in 0..count {
                let index = ribbons.len();
                let phase = seed(index, 6)*TAU;
                let period = 54.0+seed(index, 7)*70.0;
                let lane = 2.0*(lane_index as f32+0.2+0.6*seed(index, 1))/count as f32-1.0;
                let nodes = (0..=PATH_STEPS).map(|i| ribbon_node(bundle, lane, phase, i as f32/PATH_STEPS as f32)).collect();
                let track = Arc::new(CurveTrack::new(nodes, Cycle { period, phase }).expect("finite preset curve"));
                ribbons.push(Curve {
                    track, appearance:material(if bundle == 1 && seed(index, 2) > 0.65 { Channel::Gold } else { channel(seed(index, 2)) }),
                    width:0.40+seed(index, 4).powi(2)*1.30, opacity:1.0,
                    intensity:(0.20+seed(index, 3).powi(2)*0.75)*[1.0,1.0,0.50,0.60,0.24][bundle],
                    light_taper:0.75, veil:index % 8 == 0,
                    highlight:Some(FlowHighlight { cycle:Cycle { period:period*1.7, phase }, depth:0.18, width:0.22 }),
                });
            }
        }
        let particles = (0..PARTICLE_COUNT).map(|i| {
            let defocused = i % 37 == 0;
            let flare = i % 131 == 0 && !defocused;
            let depth = seed(i, 11);
            let lifetime = 170.0+seed(i, 10)*190.0;
            Particle {
                motion:ParticleMotion::AlongCurve {
                    track:ribbons[(seed(i,8)*STRAND_COUNT as f32) as usize].track.clone(),
                    offset:(seed(i,14)+seed(i,15)-1.0)*if i % 4 == 0 { 210.0 } else { 55.0 },
                },
                appearance:material(if flare { Channel::Ice } else { channel(0.20+seed(i,17)*0.80) }),
                progress:seed(i,9), lifetime, fade_edges:true,
                radius:if defocused { 1.2+depth*1.8 } else if flare { 1.1+depth*0.5 } else { 0.38+depth.powi(2)*0.98 },
                opacity:if defocused { 0.08+seed(i,12)*0.10 } else { 0.25+seed(i,12)*0.75 },
                twinkle:Pulse { cycle:Cycle { period:8.0+lifetime*0.025, phase:seed(i,13)*TAU }, floor:0.44, power:4 },
                kind:if defocused { ParticleKind::Defocused } else if flare { ParticleKind::Sparkle } else { ParticleKind::Dust },
            }
        }).collect();
        let mut fog = FogLayer::default();
        let mut lights = Vec::new();
        for (i, (x,y,radius,intensity,channel,flare)) in LIGHTS.into_iter().enumerate() {
            let center = Point { x:x*DESIGN_WIDTH, y:y*DESIGN_HEIGHT };
            let cycle = Cycle { period:110.0, phase:i as f32*0.7 };
            let drift = Orbit { cycle, amplitude:Point { x:3.0, y:2.0 } };
            let pulse = Pulse { cycle, floor:0.80, power:1 };
            if flare {
                let mut light = GlowSource::new(center, radius, material(channel));
                light.intensity = intensity;
                light.drift = drift;
                light.pulse = pulse;
                light.flare = Some(Flare { direction:Point { x:0.80, y:-0.60 }, length:6.0+radius, width:0.65, strength:0.8 });
                lights.push(light);
            } else {
                fog.patches.push(FogPatch { center, radius, density:intensity, appearance:material(channel), drift, pulse });
            }
        }
        scene.layers = vec![
            SceneLayer::new(LayerContent::Lights(lights)),
            SceneLayer::new(LayerContent::Fog(fog)),
            SceneLayer::new(LayerContent::Curves(CurveLayer { curves:ribbons })),
            SceneLayer::new(LayerContent::Particles(ParticleSystem { particles })),
        ];
        scene
    }
}
fn channel(n: f32) -> Channel {
    if n < 0.20 { Channel::Mist } else if n < 0.87 { Channel::Cyan }
    else if n < 0.93 { Channel::Ice } else { Channel::Gold }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::effects::geometry::Viewport;
    fn curves(scene: &BackgroundScene) -> &[Curve] {
        scene.layers.iter().find_map(|layer| match &layer.content {
            LayerContent::Curves(layer) => Some(layer.curves.as_slice()), _ => None,
        }).unwrap()
    }
    fn particles(scene: &BackgroundScene) -> &[Particle] {
        scene.layers.iter().find_map(|layer| match &layer.content {
            LayerContent::Particles(system) => Some(system.particles.as_slice()), _ => None,
        }).unwrap()
    }
    #[test]
    fn cached_geometry_is_deterministic_continuous_and_finite() {
        let scene = TidalPreset::default().build();
        let other = TidalPreset::default().build();
        assert_eq!(curves(&scene).len(), STRAND_COUNT);
        assert_eq!(particles(&scene).len(), PARTICLE_COUNT);
        for (curve, copy) in curves(&scene).iter().zip(curves(&other)) {
            assert!(curve.track.distances().windows(2).all(|d| d[0] < d[1]));
            assert_eq!(curve.track.distances()[PATH_STEPS], 1.0);
            for time in [0.0,17.0,f64::NAN,f64::INFINITY,f64::MAX] {
                for (a,b) in curve.samples(time).zip(copy.samples(time)) {
                    assert_eq!(a.position,b.position);
                    assert!(a.position.is_finite());
                    assert!((0.0..=1.0).contains(&a.energy));
                }
            }
        }
        for bundle in 0..SPINES.len() {
            let segments = (SPINES[bundle].len()-1)/3;
            for join in 1..segments {
                for lane in [-1.0,0.0,1.0] {
                    let t = join as f32/segments as f32;
                    let a = ribbon_node(bundle,lane,1.0,t-0.00001);
                    let b = ribbon_node(bundle,lane,1.0,t+0.00001);
                    assert!(a.position.distance(b.position) < 0.4);
                }
            }
        }
    }
    #[test]
    fn dust_drifts_slowly_and_vanishes_at_wrap() {
        let scene = TidalPreset::default().build();
        for particle in particles(&scene) {
            for time in [0.0,37.0,f64::MAX,f64::INFINITY] {
                let sample = particle.sample(time);
                assert!(sample.position.is_finite());
                assert!((0.0..=1.0).contains(&sample.opacity));
            }
            let wrap = -(particle.progress as f64)*particle.lifetime as f64;
            assert!(particle.sample(wrap).opacity < 0.001);
            let ParticleMotion::AlongCurve { track, .. } = &particle.motion else { panic!("preset track"); };
            let crossing = (track.distances()[PATH_STEPS/2] as f64-particle.progress as f64)*particle.lifetime as f64;
            assert!(particle.sample(crossing-0.001).position.distance(particle.sample(crossing+0.001).position) < 0.25);
        }
        let curve = &curves(&scene)[0];
        let a = curve.samples(0.0).nth(PATH_STEPS/2).unwrap().position;
        let b = curve.samples(1.0).nth(PATH_STEPS/2).unwrap().position;
        assert!(a.distance(b) < 2.0);
        assert_eq!(envelope(0.0),0.0);
        assert_eq!(envelope(1.0),0.0);
    }
    #[test]
    fn resizing_preserves_geometry_aspect_and_right_anchor() {
        let design = DesignSize { width:DESIGN_WIDTH, height:DESIGN_HEIGHT };
        for (width,height) in [(1600.0,1000.0),(480.0,900.0),(2600.0,800.0)] {
            let viewport = Viewport::new(design,width,height).unwrap();
            let right = viewport.project(Point { x:DESIGN_WIDTH,y:DESIGN_HEIGHT*0.5 });
            assert!((right.x-width).abs() < 0.001 && (right.y-height*0.5).abs() < 0.001);
            let origin = viewport.project(Point::default());
            let bottom = viewport.project(Point { x:DESIGN_WIDTH,y:DESIGN_HEIGHT });
            assert!(origin.y.abs() < 0.001 && (bottom.y-height).abs() < 0.001);
            assert!((viewport.scale-height/DESIGN_HEIGHT).abs() < 0.001);
            assert!((origin.distance(viewport.project(Point { x:100.0,y:0.0 }))
                - origin.distance(viewport.project(Point { x:0.0,y:100.0 }))).abs() < 0.001);
        }
        for width in [0.0,-1.0,f32::NAN,f32::INFINITY] { assert!(Viewport::new(design,width,900.0).is_none()); }
    }
}
