//! Graphics preferences shared by GPUI, persistence and the renderer.
use pion_ui::ScalarRamp;
use crate::control_spec::GLASS_DISPERSION;
pub use crate::control_spec::slider_range;
use crate::ramps::{RampSet, RampTarget};

// Keep the legacy discriminants as well as the keys in appearance.rs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Control { CurveBrightnessRamp, CurveWidthRamp, CurveSaturationRamp, ParticleBrightnessRamp, ParticleSizeRamp, ParticleSaturationRamp, Paused, CurveBrightness, CurveWidth, CurveSaturation, ParticleBrightness, ParticleSize, ParticleSaturation, MotionSpeed, AntiAlias, AaStrength, AaThreshold, AaRadius, Glass, EdgeWidth, GlassRed, GlassGreen, GlassBlue, Opacity, ReflectionStrength, ReflectionRoughness, BackgroundBlur, Exposure, Sharpen, UiRed, UiGreen, UiBlue, Defaults, Target, UiBrightness, GlassBrightness, GlassDispersion, UiLights, GlassReflections, BlurQuality, LightExposure = 40, LightAttenuation = 41, ReflectionExposure = 42, ReflectionAttenuation = 43 }
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PanelValues {
    pub ramps: RampSet,
    pub paused: bool, pub curve_brightness: f32, pub curve_width: f32, pub curve_saturation: f32,
    pub particle_brightness: f32, pub particle_size: f32, pub particle_saturation: f32, pub motion_speed: f32,
    pub anti_alias: bool, pub aa_strength: f32, pub aa_threshold: f32, pub aa_radius: f32,
    pub glass: bool, pub reflection_strength: f32, pub reflection_roughness: f32,
    pub background_blur: f32, pub glass_dispersion: f32, pub exposure: f32,
    pub glass_edge_width: f32, pub glass_color: [f32; 3], pub glass_opacity: f32, pub sharpen: f32,
    pub ui_brightness: f32, pub ui_color: [f32; 3], pub glass_brightness: f32,
    pub ui_lights: bool, pub glass_reflections: bool,
    pub blur_quality: u32,
    pub light_exposure: f32, pub light_attenuation: f32,
    pub reflection_exposure: f32, pub reflection_attenuation: f32,
    /// Selected global or measured element target.
    pub target_index: u32,
    // Fields authored at this target (theme-sensitive fields for the global target).
    pub override_mask: u64,
}
impl PanelValues {
    pub(crate) const BLUR_QUALITY_DEFAULT: u32 = 3;
    pub(crate) const BACKGROUND_BLUR_DEFAULT: f32 = 0.0;
    pub(crate) const GLASS_DISPERSION_DEFAULT: f32 = 1.0;
    pub fn has_override(&self, control: Control) -> bool { self.override_mask & control.bit() != 0 }
}
impl Default for PanelValues {
    fn default() -> Self {
        let aa = crate::antialias::AntiAliasing::default();
        Self { ramps: RampSet::default(), paused: false, curve_brightness: 1.0, curve_width: 1.0, curve_saturation: 1.0,
            particle_brightness: 1.0, particle_size: 1.0, particle_saturation: 1.0, motion_speed: 1.0,
            anti_alias: aa.enabled, aa_strength: aa.strength, aa_threshold: aa.threshold, aa_radius: aa.radius,
            glass: true, reflection_strength: crate::scene::GLASS_REFLECTANCE_DEFAULT, reflection_roughness: crate::scene::GLASS_ROUGHNESS_DEFAULT,
            background_blur: Self::BACKGROUND_BLUR_DEFAULT, glass_dispersion: Self::GLASS_DISPERSION_DEFAULT,
            exposure: 0.0, light_exposure: 0.0, light_attenuation: 0.0,
            // Preserve the exact f32 values saved by the 4.50 EV and 3.65 slider ticks.
            reflection_exposure: 4.500_001, reflection_attenuation: 3.650_000_8,
            glass_edge_width: crate::scene::GLASS_EDGE_WIDTH_DEFAULT,
            glass_color: [1.0; 3], glass_opacity: 0.0, sharpen: 0.0, ui_brightness: 4.0, ui_color: [1.0; 3],
            glass_brightness: 1.0, ui_lights: true, glass_reflections: true, blur_quality: Self::BLUR_QUALITY_DEFAULT, target_index: 0, override_mask: 0 }
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PanelEdit { pub control: Control, pub value: f32, pub ramp: Option<ScalarRamp>, pub inherit: bool }
impl PanelEdit {
    pub fn scalar(control: Control, value: f32) -> Self { Self { control, value, ramp: None, inherit: false } }
    pub fn ramp(control: Control, curve: ScalarRamp) -> Self { Self { control, value: 0.0, ramp: Some(curve), inherit: false } }
    pub fn inherit(control: Control) -> Self { Self { control, value: 0.0, ramp: None, inherit: true } }
}
impl Control {
    /// Unitless slider strength. The GPU receives the derived IOR half-spread.
    pub const GLASS_DISPERSION_RANGE: std::ops::RangeInclusive<f32> = GLASS_DISPERSION.min..=GLASS_DISPERSION.max;
    // Only the tint and frost differ from the shared glass defaults.
    pub(crate) const THEMED_GLASS: [(Self, f32); 4] = [(Self::GlassRed, 0.18), (Self::GlassGreen, 0.17),
        (Self::GlassBlue, 0.155), (Self::BackgroundBlur, 0.40)];
    pub(crate) fn bit(self) -> u64 { 1u64 << self as u32 }
    pub(crate) fn has_theme_default(self) -> bool { Self::THEMED_GLASS.iter().any(|&(c, _)| c == self) }
    pub fn has_sparse_default(self) -> bool {
        self.has_theme_default() || matches!(self, Self::Opacity | Self::ReflectionStrength | Self::ReflectionRoughness
            | Self::GlassBrightness | Self::GlassDispersion | Self::LightExposure | Self::LightAttenuation
            | Self::ReflectionExposure | Self::ReflectionAttenuation)
    }

    #[cfg(test)]
    pub(crate) fn is_legacy_background(self) -> bool {
        matches!(self, Self::CurveBrightness | Self::CurveWidth | Self::CurveSaturation
            | Self::ParticleBrightness | Self::ParticleSize | Self::ParticleSaturation)
            || self.ramp_target().is_some()
    }

    pub fn ramp_target(self) -> Option<RampTarget> { Some(match self {
        Self::CurveBrightnessRamp => RampTarget::CurveBrightness, Self::CurveWidthRamp => RampTarget::CurveWidth,
        Self::CurveSaturationRamp => RampTarget::CurveSaturation, Self::ParticleBrightnessRamp => RampTarget::ParticleBrightness,
        Self::ParticleSizeRamp => RampTarget::ParticleSize, Self::ParticleSaturationRamp => RampTarget::ParticleSaturation,
        _ => return None,
    }) }
}

pub fn label(c: Control) -> &'static str { match c {
    Control::Paused => "暂停", Control::MotionSpeed => "运动速度",
    Control::CurveBrightness | Control::CurveWidth | Control::CurveSaturation | Control::ParticleBrightness | Control::ParticleSize | Control::ParticleSaturation
    | Control::CurveBrightnessRamp | Control::CurveWidthRamp | Control::CurveSaturationRamp | Control::ParticleBrightnessRamp | Control::ParticleSizeRamp | Control::ParticleSaturationRamp
        => unreachable!("legacy preference is not a panel row"),
    Control::AntiAlias => "边缘抗锯齿", Control::AaStrength => "AA 强度",
    Control::AaThreshold => "AA 阈值", Control::AaRadius => "AA 半径",
    Control::Glass => "玻璃", Control::EdgeWidth => "光学边宽",
    Control::GlassRed => "玻璃颜色 R", Control::GlassGreen => "玻璃颜色 G", Control::GlassBlue => "玻璃颜色 B",
    Control::Opacity => "玻璃不透明度", Control::Sharpen => "锐化", Control::ReflectionStrength => "反射强度",
    Control::ReflectionRoughness => "反射粗糙度", Control::BackgroundBlur => "毛玻璃模糊", Control::GlassDispersion => "色散强度",
    Control::Exposure => "曝光", Control::Defaults => "恢复默认",
    Control::LightExposure => "光源曝光(EV)", Control::LightAttenuation => "光源衰减",
    Control::ReflectionExposure => "反光曝光(EV)", Control::ReflectionAttenuation => "反光衰减",
    Control::Target => "对象", Control::UiBrightness => "光源亮度", Control::UiRed => "光源颜色 R (倍率)", Control::UiGreen => "光源颜色 G (倍率)", Control::UiBlue => "光源颜色 B (倍率)", Control::GlassBrightness => "透射亮度",
    Control::UiLights => "动态灯光", Control::GlassReflections => "玻璃反射", Control::BlurQuality => "模糊质量",
} }
fn value(c: Control, v: &PanelValues) -> f32 { match c {
    Control::CurveBrightnessRamp | Control::CurveWidthRamp | Control::CurveSaturationRamp | Control::ParticleBrightnessRamp | Control::ParticleSizeRamp | Control::ParticleSaturationRamp => 0.0,
    Control::Paused => v.paused as u8 as f32, Control::MotionSpeed => v.motion_speed,
    Control::CurveBrightness => v.curve_brightness, Control::CurveWidth => v.curve_width, Control::CurveSaturation => v.curve_saturation,
    Control::ParticleBrightness => v.particle_brightness, Control::ParticleSize => v.particle_size, Control::ParticleSaturation => v.particle_saturation,
    Control::AntiAlias => v.anti_alias as u8 as f32,
    Control::AaStrength => v.aa_strength, Control::AaThreshold => v.aa_threshold, Control::AaRadius => v.aa_radius,
    Control::Glass => v.glass as u8 as f32,
    Control::EdgeWidth => v.glass_edge_width, Control::GlassRed => v.glass_color[0],
    Control::GlassGreen => v.glass_color[1], Control::GlassBlue => v.glass_color[2],
    Control::Opacity => v.glass_opacity, Control::Sharpen => v.sharpen,
    Control::ReflectionStrength => v.reflection_strength, Control::ReflectionRoughness => v.reflection_roughness,
    Control::BackgroundBlur => v.background_blur, Control::GlassDispersion => v.glass_dispersion,
    Control::Exposure => v.exposure,
    Control::LightExposure => v.light_exposure, Control::LightAttenuation => v.light_attenuation,
    Control::ReflectionExposure => v.reflection_exposure, Control::ReflectionAttenuation => v.reflection_attenuation,
    Control::Defaults => 0.0,
    Control::Target => v.target_index as f32, Control::UiBrightness => v.ui_brightness,
    Control::UiRed => v.ui_color[0], Control::UiGreen => v.ui_color[1], Control::UiBlue => v.ui_color[2],
    Control::GlassBrightness => v.glass_brightness,
    Control::UiLights => v.ui_lights as u8 as f32,
    Control::GlassReflections => v.glass_reflections as u8 as f32,
    Control::BlurQuality => v.blur_quality as f32,
} }
impl PanelValues { pub fn get(&self, control: Control) -> f32 { value(control, self) } }

pub fn display(c: Control, v: f32) -> String {
    match c {
        Control::GlassRed | Control::GlassGreen | Control::GlassBlue => format!("{:.0}", (v * 255.0).round()),
        Control::BlurQuality => match v as u32 { 1 => "低 · 4 taps", 3 => "高 · 16 taps", _ => "中 · 8 taps" }.into(),
        Control::AaThreshold => format!("{v:.4}"),
        Control::EdgeWidth => format!("{v:.3}"),
        _ => format!("{v:.2}"),
    }
}

#[cfg(test)]
mod numeric_tests {
    use super::*;
    #[test]
    fn factory_defaults_match_the_saved_graphics_controls() {
        use Control::*;
        let tick = |c, value| slider_range(c).unwrap().constrain(value).unwrap();
        assert_eq!(PanelValues::default(), PanelValues {
            ramps: RampSet::default(), paused: false, curve_brightness: 1.0, curve_width: 1.0, curve_saturation: 1.0,
            particle_brightness: 1.0, particle_size: 1.0, particle_saturation: 1.0, motion_speed: 1.0,
            anti_alias: false, aa_strength: 0.75, aa_threshold: 0.0625, aa_radius: 1.0,
            glass: true, glass_edge_width: 0.004, glass_color: [1.0; 3],
            glass_opacity: 0.0, reflection_strength: 4.0, reflection_roughness: tick(ReflectionRoughness, 0.05),
            background_blur: 0.0, glass_dispersion: 1.0, exposure: 0.0, sharpen: 0.0,
            light_exposure: 0.0, light_attenuation: 0.0, reflection_exposure: tick(ReflectionExposure, 4.5),
            reflection_attenuation: tick(ReflectionAttenuation, 3.65),
            ui_brightness: 4.0, ui_color: [1.0; 3], glass_brightness: 1.0,
            ui_lights: true, glass_reflections: true, blur_quality: 3, target_index: 0, override_mask: 0,
        });
    }
}
