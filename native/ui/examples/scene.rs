//! Pure composition example: no window, GPU, timers or preset dependency.
use std::sync::Arc;
use pion_ui::{BackgroundScene, effects::{
    appearance::Appearance, curve::{Curve, CurveLayer, CurveTrack}, geometry::{DesignSize, Point},
    fog::{FogCloud, FogLayer}, light::GlowSource, motion::{Cycle, Orbit},
    particle::{Particle, ParticleMotion, ParticleSystem}, scene::{LayerContent, SceneLayer},
}};

fn main() {
    let mut scene = BackgroundScene::new(DesignSize { width:800.0,height:600.0 },0x101d25);
    let cyan = scene.add_appearance(Appearance::new(0x68bacb));
    let track = Arc::new(CurveTrack::cubic([
        Point { x:0.0,y:450.0 },Point { x:250.0,y:450.0 },
        Point { x:400.0,y:120.0 },Point { x:780.0,y:180.0 },
    ],64,Cycle::default()).expect("valid cubic"));
    let mut dust = Particle::new(ParticleMotion::AlongCurve { track:track.clone(),offset:8.0 },cyan);
    dust.progress = 0.4;
    let fog = FogLayer::cloud(FogCloud { center:Point { x:600.0,y:300.0 },radius:100.0,noise_scale:35.0,
        density:0.3,lobes:12,seed:7,appearance:cyan,drift:Orbit::default() }).expect("valid cloud");
    scene.layers = vec![
        SceneLayer::new(LayerContent::Curves(CurveLayer { curves:vec![Curve::new(track,cyan)] })),
        SceneLayer::new(LayerContent::Particles(ParticleSystem { particles:vec![dust] })),
        SceneLayer::new(LayerContent::Fog(fog)),
        SceneLayer::new(LayerContent::Lights(vec![GlowSource::new(Point { x:600.0,y:260.0 },18.0,cyan)])),
    ];
    scene.layers[2].opacity = 0.6;
    let appearance = scene.appearance_mut(cyan).unwrap();
    appearance.emission = 0.8;
    appearance.halo.radius = 10.0;
    appearance.halo.intensity = 0.35;
    println!("{} layers, {} appearances",scene.layers.len(),scene.appearances().len());
}
