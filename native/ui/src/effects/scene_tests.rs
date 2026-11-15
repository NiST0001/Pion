use std::sync::Arc;
use super::{
    appearance::Appearance, curve::{Curve, CurveLayer, CurveNode, CurveTrack},
    fog::{FogCloud, FogLayer}, geometry::{DesignSize, Point, Viewport}, light::GlowSource,
    motion::{Cycle, Orbit}, particle::{Particle, ParticleMotion, ParticleSystem},
    scene::{BackgroundScene, LayerContent, SceneLayer},
};

#[test]
fn independent_elements_compose_without_a_preset_and_reordering_keeps_track_identity() {
    let mut scene = BackgroundScene::new(DesignSize { width:640.0, height:480.0 }, 0x182030);
    let color = scene.add_appearance(Appearance::new(0x68bacb));
    let track = Arc::new(CurveTrack::cubic([
        Point { x:0.0,y:0.0 },Point { x:30.0,y:0.0 },Point { x:70.0,y:0.0 },Point { x:100.0,y:0.0 },
    ], 16, Cycle::default()).unwrap());
    let mut attached = Particle::new(ParticleMotion::AlongCurve { track:track.clone(), offset:10.0 }, color);
    attached.progress = 0.5;
    let before = attached.sample(0.0);
    assert!((before.position.x-50.0).abs() < 0.001 && (before.position.y-10.0).abs() < 0.001);
    let mut free = Particle::new(ParticleMotion::Velocity {
        origin:Point { x:10.0,y:20.0 },velocity:Point { x:1.0,y:-2.0 },
    }, color);
    free.lifetime = 4.0;
    free.progress = 0.25;
    assert_eq!(free.sample(0.0).position,Point { x:11.0,y:18.0 });
    let cloud = FogCloud { center:Point { x:120.0,y:90.0 },radius:40.0,noise_scale:12.0,
        density:0.6,lobes:8,seed:7,appearance:color,drift:Orbit::default() };
    let fog = FogLayer::cloud(cloud).unwrap();
    let copy = FogLayer::cloud(cloud).unwrap();
    assert_eq!(fog.patches.len(),8);
    for (a,b) in fog.patches.iter().zip(&copy.patches) {
        assert_eq!(a.center,b.center);
        assert_eq!(a.radius,b.radius);
    }
    scene.layers = vec![
        SceneLayer::new(LayerContent::Curves(CurveLayer { curves:vec![Curve::new(track.clone(),color)] })),
        SceneLayer::new(LayerContent::Particles(ParticleSystem { particles:vec![attached,free] })),
        SceneLayer::new(LayerContent::Fog(fog)),
        SceneLayer::new(LayerContent::Lights(vec![GlowSource::new(Point { x:100.0,y:80.0 },15.0,color)])),
    ];
    scene.layers.swap(0,3);
    let LayerContent::Particles(system) = &scene.layers[1].content else { panic!("particle system"); };
    let ParticleMotion::AlongCurve { track:retained, .. } = &system.particles[0].motion else { panic!("track"); };
    assert!(Arc::ptr_eq(retained,&track));
    assert_eq!(system.particles[0].sample(0.0).position,before.position);
    scene.layers[1].opacity = 0.5;
    assert_eq!(scene.layers[1].coverage(),0.5);
    scene.layers[1].enabled = false;
    assert_eq!(scene.layers[1].coverage(),0.0);
    let appearance = scene.appearance_mut(color).unwrap();
    appearance.halo.radius = 12.0;
    appearance.halo.intensity = 0.35;
    appearance.emission = 0.0;
    assert_eq!(scene.appearances()[color.index()].glow().opacity,0.0);
    assert_eq!(scene.appearances()[color.index()].halo.spread(scene.appearances()[color.index()].glow(),1.0),0.0);
    assert!(scene.appearances()[color.index()].body().opacity > 0.0);
    assert_eq!(scene.frame(f64::INFINITY).seconds,0.0);
    let viewport = Viewport::new(scene.design,1280.0,960.0).unwrap();
    assert_eq!(viewport.project(Point { x:640.0,y:480.0 }),Point { x:1280.0,y:960.0 });
}

#[test]
fn track_cache_rejects_degenerate_input_and_keeps_width_profiles() {
    assert!(CurveTrack::new(vec![],Cycle::default()).is_none());
    let a = CurveNode::new(Point::default());
    assert!(CurveTrack::new(vec![a,a],Cycle::default()).is_none());
    let mut b = CurveNode::new(Point { x:10.0,y:0.0 });
    b.width_scale = 2.0;
    let track = CurveTrack::new(vec![a,b],Cycle::default()).unwrap();
    assert_eq!(track.distances(),&[0.0,1.0]);
    assert_eq!(track.samples(0.0).last().unwrap().width_scale,2.0);
    b.position.x = f32::NAN;
    assert!(CurveTrack::new(vec![a,b],Cycle::default()).is_none());
}
