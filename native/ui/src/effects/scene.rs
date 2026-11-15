//! Composable background scene. The host owns time; the scene owns retained data.

use super::{appearance::{Appearance, AppearanceId, unit, positive}, curve::CurveLayer,
    fog::FogLayer, geometry::DesignSize, light::GlowSource,
    light_accumulation::LightAccumulation, particle::ParticleSystem};

#[derive(Clone, Copy, Debug)]
pub struct Shade { pub angle: f32, pub opacity: f32 }
#[derive(Clone, Copy, Debug)]
pub struct Backdrop { pub color: u32, pub shade: Option<Shade> }

#[derive(Clone, Copy, Debug)]
pub struct SceneLook {
    pub color_gain: f32,
    pub curve_exposure: f32,
    pub particle_gain: f32,
    /// Extra-light spread, independent of the solid core geometry.
    pub glow_radius: f32,
    pub flare_length: f32,
    pub flare_width: f32,
    pub flare_gain: f32,
    pub light_accumulation: LightAccumulation,
}
impl Default for SceneLook {
    fn default() -> Self { Self { color_gain:1.0, curve_exposure:1.0, particle_gain:1.0,
        glow_radius:1.0, flare_length:1.0, flare_width:1.0, flare_gain:1.0,
        light_accumulation:LightAccumulation::default() } }
}
impl SceneLook {
    pub fn expose(self, energy: f32) -> f32 { 1.0-(-positive(self.curve_exposure)*positive(energy)).exp() }
}

#[derive(Clone, Debug)]
pub enum LayerContent {
    Curves(CurveLayer),
    Particles(ParticleSystem),
    Fog(FogLayer),
    Lights(Vec<GlowSource>),
}
#[derive(Clone, Debug)]
pub struct SceneLayer {
    pub enabled: bool,
    /// Multiplies each primitive's coverage, without an offscreen group surface.
    pub opacity: f32,
    pub content: LayerContent,
}
impl SceneLayer {
    pub fn new(content: LayerContent) -> Self { Self { enabled:true, opacity:1.0, content } }
    pub fn coverage(&self) -> f32 { if self.enabled { unit(self.opacity) } else { 0.0 } }
}

#[derive(Clone, Debug)]
pub struct BackgroundScene {
    pub design: DesignSize,
    pub backdrop: Backdrop,
    pub look: SceneLook,
    pub layers: Vec<SceneLayer>,
    appearances: Vec<Appearance>,
}
impl BackgroundScene {
    pub fn new(design: DesignSize, background: u32) -> Self {
        Self { design, backdrop:Backdrop { color:background, shade:None },
            look:SceneLook::default(), layers:Vec::new(), appearances:Vec::new() }
    }
    /// IDs remain stable for this scene; adding layers never renumbers materials.
    pub fn add_appearance(&mut self, appearance: Appearance) -> AppearanceId {
        let id = AppearanceId(self.appearances.len());
        self.appearances.push(appearance);
        id
    }
    pub fn appearances(&self) -> &[Appearance] { &self.appearances }
    pub fn appearances_mut(&mut self) -> &mut [Appearance] { &mut self.appearances }
    pub fn appearance_mut(&mut self, id: AppearanceId) -> Option<&mut Appearance> { self.appearances.get_mut(id.0) }
    pub fn frame(&self, seconds: f64) -> SceneFrame<'_> {
        SceneFrame { scene:self, seconds:if seconds.is_finite() { seconds } else { 0.0 } }
    }
}
#[derive(Clone, Copy)]
pub struct SceneFrame<'a> { pub scene: &'a BackgroundScene, pub seconds: f64 }
