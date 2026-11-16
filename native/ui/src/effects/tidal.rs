//! The existing tidal composition expressed entirely as a reusable scene preset.

use std::{f32::consts::{PI, TAU}, sync::Arc};
use super::{
    appearance::Appearance,
    bezier::BezierSpline,
    curve::{Curve, CurveLayer, CurveLuminance, CurveNode, CurveTrack, FlowHighlight},
    fog::{FogCloud, FogLayer, FogPatch}, geometry::{DesignSize, Point}, light::{Flare, GlowSource},
    motion::{Cycle, Orbit, Pulse, seed},
    particle::{Particle, ParticleKind, ParticleMotion, ParticleSystem},
    ribbon_surface::RibbonSurface,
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
    &[(0.00,0.75),(0.22,0.76),(0.42,0.62),(0.49,0.66),
      (0.57,0.70),(0.60,0.70),(0.56,0.63),
      (0.52,0.57),(0.48,0.53),(0.55,0.51),
      (0.63,0.48),(0.76,0.57),(0.82,0.49),
      (0.89,0.43),(0.96,0.34),(0.90,0.27)],
    &[(0.48,0.64),(0.60,0.54),(0.84,0.62),(0.90,0.43),
      (0.96,0.24),(0.94,0.22),(0.86,0.23),
      (0.78,0.24),(0.68,0.34),(0.63,0.41)],
    &[(0.25,0.73),(0.41,0.64),(0.42,0.34),(0.68,0.21),
      (0.94,0.08),(1.04,0.22),(0.91,0.48),
      (0.78,0.74),(0.57,0.39),(0.35,0.31)],
    &[(0.08,0.82),(0.36,0.80),(0.64,0.77),(0.89,0.755),
      (0.99,0.749),(1.06,0.76),(1.08,0.79),
      (1.10,0.82),(1.08,0.84),(1.04,0.85)],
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
    (0.889,0.755,16.0,0.60,Channel::Gold,true),
    (0.800,0.360,100.0,0.40,Channel::Cyan,false),
    (0.590,0.570,90.0,0.32,Channel::Cyan,false),
    (0.780,0.690,70.0,0.20,Channel::Gold,false),
];

// Two shared boundary guides determine the entire bundle. Their controls are
// derived once from the composition spine; every lane is an exact isoline.
fn ribbon_surface(bundle: usize) -> RibbonSurface {
    let pivot = Point { x: DESIGN_WIDTH*0.73, y: DESIGN_HEIGHT*0.55 };
    let boundary = |side: f32| {
        let angle = side*0.10;
        let (sin, cos) = angle.sin_cos();
        let sx = 1.0+side*0.14;
        let sy = 1.0+side*[0.26,0.32,0.40,0.16,0.35][bundle];
        let controls: Vec<_> = SPINES[bundle].iter().map(|&(x,y)| {
            let x = x*DESIGN_WIDTH-pivot.x;
            let y = y*DESIGN_HEIGHT-pivot.y;
            Point { x:pivot.x+x*sx*cos-y*sy*sin, y:pivot.y+x*sx*sin+y*sy*cos }
        }).collect();
        BezierSpline::from_cubics(&controls).expect("finite boundary")
    };
    RibbonSurface::new(boundary(-1.0), boundary(1.0)).expect("compatible boundaries")
}

fn ribbon_node(surface: &RibbonSurface, lane: f32, phase: f32, t: f32) -> CurveNode {
    let center = surface.sample(t,lane).expect("finite surface sample");
    let before = surface.sample((t-0.0001).max(0.0),lane).unwrap();
    let after = surface.sample((t+0.0001).min(1.0),lane).unwrap();
    let tangent = Point { x:after.x-before.x, y:after.y-before.y }.normalized();
    let normal = Point { x: -tangent.y, y: tangent.x };
    let wisps = (PI*t).sin() * (6.0*(TAU*t*1.7+phase).sin() + 9.0*(TAU*t*0.7+phase).sin());
    let position = center.add(normal.scale(wisps));
    CurveNode {
        position, width_scale: 1.0,
        drift: normal.scale((4.0 + (2.0*lane-1.0).abs()*4.0) * (PI*t).sin() * (PI*t + phase).cos()),
        energy: 0.55 + 0.45*(0.5 + 0.5*(TAU*t*1.4 + phase).sin()).powi(2),
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct TidalPreset { pub palette: Palette }
impl TidalPreset {
    pub fn build(self) -> BackgroundScene {
        let mut scene = BackgroundScene::new(DesignSize { width:DESIGN_WIDTH, height:DESIGN_HEIGHT }, self.palette.background);
        scene.backdrop.shade = Some(Shade { angle:110.0, opacity:0.48 });
        scene.look = SceneLook { color_gain:1.35, curve_exposure:3.8, particle_gain:1.45, ..SceneLook::default() };
        let materials = [Channel::Mist,Channel::Cyan,Channel::Ice,Channel::Gold].map(|channel| {
            let mut appearance = Appearance::new(self.palette.color(channel));
            if channel == Channel::Ice { appearance.highlight = 0.60; }
            scene.add_appearance(appearance)
        });
        let material = |channel: Channel| materials[channel as usize];
        let mut ribbons = Vec::with_capacity(STRAND_COUNT);
        for (bundle, count) in BUNDLE_SIZES.into_iter().enumerate() {
            // Neighbouring strands share broad light regions; only a small
            // stable phase offset keeps the bundle from looking mechanical.
            let surface = Arc::new(ribbon_surface(bundle));
            let light_phase = seed(bundle, 31)*TAU;
            let light_period = 180.0+seed(bundle, 32)*90.0;
            let light_cycles = 2.2+seed(bundle, 33);
            for lane_index in 0..count {
                let index = ribbons.len();
                let phase = seed(index, 6)*TAU;
                let period = 54.0+seed(index, 7)*70.0;
                let lane = (lane_index as f32+0.2+0.6*seed(index, 1))/count as f32;
                let nodes = (0..=PATH_STEPS).map(|i| ribbon_node(&surface, lane, phase, i as f32/PATH_STEPS as f32)).collect();
                let guide = surface.isoline(lane).expect("finite preset guide");
                let track = Arc::new(CurveTrack::new(nodes, Cycle { period, phase })
                    .expect("finite preset curve").with_bezier_guide(guide)
                    .with_surface(surface.clone(), lane).expect("finite lane"));
                ribbons.push(Curve {
                    track, appearance:material(if bundle == 1 && seed(index, 2) > 0.65 { Channel::Gold } else { channel(seed(index, 2)) }),
                    width:0.40+seed(index, 4).powi(2)*1.30, opacity:0.06+0.69*seed(index, 41),
                    intensity:(0.20+seed(index, 3).powi(2)*0.75)*[1.0,1.0,0.50,0.60,0.24][bundle],
                    light_taper:0.75, glow_spread:if index % 8 == 0 { 2.8 } else { 1.0 },
                    highlight:Some(FlowHighlight { cycle:Cycle { period:period*1.7, phase }, depth:0.18, width:0.22 }),
                    luminance:Some(CurveLuminance {
                        contrast:0.9, cycles:light_cycles, end_fade:0.12,
                        motion:Cycle { period:light_period, phase:light_phase+(seed(index, 34)-0.5)*0.4 },
                    }),
                    opacity_profile:Some(CurveLuminance { contrast:0.65, cycles:1.5+seed(index, 42), end_fade:0.08,
                        motion:Cycle { period:200.0+seed(index, 43)*80.0, phase:seed(index, 44)*TAU } }),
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
        // Overlapping center-lane wisps span multiple fog voxels; the left
        // side fades in gradually without per-strand cloud construction.
        let mut bundle_start = 0;
        for (bundle, count) in BUNDLE_SIZES.into_iter().enumerate().take(4) {
            let track = &ribbons[bundle_start + count/2].track;
            for anchor in 0..7 {
                let t = 0.18 + anchor as f32*(0.67/6.0);
                let node_index = (t*PATH_STEPS as f32).round() as usize;
                let center = track.nodes().nth(node_index).expect("preset track node").position;
                let left_fade = ((center.x/DESIGN_WIDTH-0.25)/0.15).clamp(0.0,1.0);
                let density = (0.12+0.06*seed(bundle*7+anchor, 71))*(PI*t).sin()*left_fade;
                let cloud = FogLayer::cloud(FogCloud {
                    center, radius:14.0+8.0*seed(bundle*7+anchor, 72),
                    noise_scale:40.0+15.0*seed(bundle*7+anchor, 73), density,
                    lobes:2, seed:(bundle*7+anchor) as u32+101,
                    appearance:material(if bundle == 3 { Channel::Mist } else { Channel::Cyan }),
                    drift:Orbit { cycle:Cycle { period:150.0, phase:bundle as f32 }, amplitude:Point { x:2.0, y:1.0 } },
                }).expect("finite preset cloud");
                fog.patches.extend(cloud.patches);
            }
            bundle_start += count;
        }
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
                light.flare = Some(Flare { direction:Point { x:0.80, y:-0.60 }, length:12.0+radius*0.5, width:3.5+radius*0.025, strength:0.4 });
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
    use crate::effects::{geometry::Viewport, motion::envelope};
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
    fn ribbon_clouds_follow_center_tracks_with_bounded_finite_lobes() {
        let scene = TidalPreset::default().build();
        let other = TidalPreset::default().build();
        fn fog(scene: &BackgroundScene) -> &[FogPatch] {
            scene.layers.iter().find_map(|layer| match &layer.content {
                LayerContent::Fog(layer) => Some(layer.patches.as_slice()), _ => None,
            }).unwrap()
        }
        let patches = fog(&scene);
        let copy = fog(&other);
        assert_eq!(patches.len(), 56+3);
        let mut start = 0;
        for (bundle, count) in BUNDLE_SIZES.into_iter().enumerate().take(4) {
            let track = &curves(&scene)[start+count/2].track;
            for anchor in 0..7 {
                let t = 0.18+anchor as f32*(0.67/6.0);
                let center = track.nodes().nth((t*PATH_STEPS as f32).round() as usize).unwrap().position;
                for index in (bundle*7+anchor)*2..(bundle*7+anchor+1)*2 {
                    let patch = patches[index];
                    assert_eq!(patch.center, copy[index].center);
                    assert_eq!(patch.radius, copy[index].radius);
                    assert_eq!(patch.density, copy[index].density);
                    assert!(patch.center.is_finite() && patch.center.distance(center) <= 22.001);
                    // Minimum Gaussian radius exceeds one XY voxel of the native fog grid.
                    assert!((26.0..=63.25).contains(&patch.radius));
                    assert!((0.0..=0.18).contains(&patch.density));
                    for time in [0.0, 17.0, f64::NAN, f64::INFINITY] {
                        let (position, density) = patch.sample(time);
                        assert!(position.is_finite() && density.is_finite());
                    }
                }
            }
            start += count;
        }
    }
    #[test]
    fn guides_preserve_ribbons_and_particle_track_identity() {
        let scene = TidalPreset::default().build();
        let ribbons = curves(&scene);
        let mut index = 0;
        for (bundle, count) in BUNDLE_SIZES.into_iter().enumerate() {
            let shared = ribbons[index].track.surface().unwrap().0.clone();
            for lane_index in 0..count {
                let track = &ribbons[index].track;
                let (surface, surface_lane) = track.surface().unwrap();
                assert!(Arc::ptr_eq(&shared, surface));
                let guide = track.bezier_guide().expect("guide for every ribbon");
                assert_eq!(guide.knots.len(), (SPINES[bundle].len()-1)/3+1);
                assert_eq!(track.nodes().len(), PATH_STEPS+1);
                let phase = seed(index, 6)*TAU;
                let lane = (lane_index as f32+0.2+0.6*seed(index, 1))/count as f32;
                assert_eq!(surface_lane, lane);
                let edited = guide.clone();
                let positions: Vec<_> = track.nodes().enumerate().map(|(i, node)| {
                    let t = i as f32/PATH_STEPS as f32;
                    let expected = ribbon_node(surface, lane, phase, t);
                    assert!(guide.sample(t).distance(surface.sample(t, lane).unwrap()) < 0.001);
                    assert_eq!(node.position, expected.position);
                    assert_eq!(node.drift, expected.drift);
                    assert_eq!(node.energy, expected.energy.clamp(0.0, 1.0));
                    assert_eq!(node.width_scale, expected.width_scale);
                    let reference = guide.sample(t);
                    let changed = edited.sample(t);
                    node.position.add(Point { x:changed.x-reference.x, y:changed.y-reference.y })
                }).collect();
                let unchanged = track.with_positions(&positions).unwrap();
                for (original, restored) in track.nodes().zip(unchanged.nodes()) {
                    assert_eq!(original.position, restored.position);
                    assert_eq!(original.drift, restored.drift);
                    assert_eq!(original.energy, restored.energy);
                    assert_eq!(original.width_scale, restored.width_scale);
                }
                assert!(guide.sample(0.0).distance(positions[0]) < 0.001);
                assert!(guide.sample(1.0).distance(positions[PATH_STEPS]) < 0.001);
                index += 1;
            }
        }
        assert_eq!(index, STRAND_COUNT);
        let low = ribbons.iter().map(|curve| curve.opacity).fold(f32::INFINITY, f32::min);
        let high = ribbons.iter().map(|curve| curve.opacity).fold(f32::NEG_INFINITY, f32::max);
        assert!(low >= 0.06 && high <= 0.75 && high-low > 0.4);
        for curve in ribbons {
            let samples: Vec<_> = curve.samples(0.0).collect();
            let max = samples.iter().map(|s| s.opacity).fold(0.0_f32, f32::max);
            assert_eq!(samples[0].opacity, 0.0);
            assert!(max > 0.0 && max <= curve.opacity);
        }
        for (i, particle) in particles(&scene).iter().enumerate() {
            let ParticleMotion::AlongCurve { track, .. } = &particle.motion else { panic!("expected ribbon particle"); };
            let index = (seed(i, 8)*STRAND_COUNT as f32) as usize;
            assert!(Arc::ptr_eq(track, &ribbons[index].track));
        }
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
            let surface = ribbon_surface(bundle);
            let segments = (SPINES[bundle].len()-1)/3;
            for join in 1..segments {
                for lane in [0.0,0.5,1.0] {
                    let t = join as f32/segments as f32;
                    let a = ribbon_node(&surface,lane,1.0,t-0.00001);
                    let b = ribbon_node(&surface,lane,1.0,t+0.00001);
                    assert!(a.position.distance(b.position) < 0.4);
                }
            }
        }
    }
    #[test]
    fn ribbon_light_regions_are_bundle_coherent_and_fade_at_the_ends() {
        let scene = TidalPreset::default().build();
        let ribbons = curves(&scene);
        let mut start = 0;
        for count in BUNDLE_SIZES {
            let bundle = &ribbons[start..start+count];
            let first = bundle[0].luminance.unwrap();
            assert!((2.2..=3.2).contains(&first.cycles));
            assert!((180.0..=270.0).contains(&first.motion.period));
            for curve in bundle {
                let light = curve.luminance.unwrap();
                assert_eq!(light.contrast, 0.9);
                assert_eq!(light.end_fade, 0.12);
                assert_eq!(light.cycles, first.cycles);
                assert_eq!(light.motion.period, first.motion.period);
                assert!((light.motion.phase-first.motion.phase).abs() <= 0.4);
                for time in [0.0, 17.0, f64::NAN, f64::INFINITY] {
                    let samples: Vec<_> = curve.samples(time).collect();
                    assert_eq!(samples[0].energy, 0.0);
                    assert_eq!(samples[PATH_STEPS].energy, 0.0);
                    assert!(samples.iter().all(|sample| sample.energy.is_finite()));
                }
            }
            start += count;
        }
        for particle in particles(&scene) {
            let ParticleMotion::AlongCurve { track, .. } = &particle.motion else { panic!("preset track"); };
            assert!(ribbons.iter().any(|curve| Arc::ptr_eq(track, &curve.track)));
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
