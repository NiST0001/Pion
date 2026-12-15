//! Stable, sparse per-element appearance overrides.
use std::collections::BTreeMap;
use crate::{control_spec, panel::{Control, PanelEdit, PanelValues}};
use Control::*;

pub const ASSISTANT_STRIP: u64 = 9200;
pub const USER_STRIP: u64 = 9201;

pub fn message_strip_color(target: u64) -> Option<u32> {
    match target {
        ASSISTANT_STRIP => Some(crate::ui_material::UI_ORANGE_SRGB),
        USER_STRIP => Some(crate::ui_material::UI_BLUE_SRGB),
        _ => None,
    }
}

// One persistent appearance per role, one distinct emitter per admitted glass slot.
pub(crate) fn message_strip_id(target: u64, slot: usize) -> u64 { (target << 32) | slot as u64 }

pub(crate) fn message_strip_target(id: u64) -> Option<u64> {
    match id >> 32 {
        role @ (ASSISTANT_STRIP | USER_STRIP) => Some(role),
        _ => None,
    }
}

pub const UI_TARGETS: &[(u64, &str)] = &[
    (0,"全局"), (3000,"输入框"), (3001,"附件"), (3002,"侧栏"), (3003,"顶栏"),
    (100,"侧栏点1"), (101,"侧栏点2"), (102,"侧栏点3"), (103,"侧栏点4"),
    (200,"侧栏连线1"), (201,"侧栏连线2"), (202,"侧栏连线3"), (250,"侧栏尾线"),
    (400,"侧栏底环"), (9000,"顶栏线"),
    (ASSISTANT_STRIP,"AI 消息光条"), (USER_STRIP,"用户消息光条"),
];

/// Preserve the stored ID table and its original panel indices.
pub fn visible_targets() -> impl Iterator<Item = (usize, u64, &'static str)> {
    UI_TARGETS.iter().enumerate().filter_map(|(index, &(id, name))|
        (!matches!(id, 100..=103 | 200..=202 | 250 | 400)).then_some((index, id, name)))
}

macro_rules! keys {
    ($($control:ident => $key:literal),+ $(,)?) => {
        impl Control {
            pub fn key(self) -> &'static str { match self { $(Self::$control => $key,)+ Self::Target => "target", Self::Defaults => "defaults" } }
            pub fn from_key(key: &str) -> Option<Self> { match key { $($key => Some(Self::$control),)+ "target" => Some(Self::Target), "defaults" => Some(Self::Defaults), _ => None } }
        }
        pub fn persistent_controls() -> &'static [Control] { &[$($control),+] }
    }
}
keys! {
    CurveBrightnessRamp => "curve_brightness_ramp", CurveWidthRamp => "curve_width_ramp", CurveSaturationRamp => "curve_saturation_ramp",
    ParticleBrightnessRamp => "particle_brightness_ramp", ParticleSizeRamp => "particle_size_ramp", ParticleSaturationRamp => "particle_saturation_ramp",
    Paused => "paused", CurveBrightness => "curve_brightness", CurveWidth => "curve_width", CurveSaturation => "curve_saturation",
    ParticleBrightness => "particle_brightness", ParticleSize => "particle_size", ParticleSaturation => "particle_saturation", MotionSpeed => "motion_speed",
    AntiAlias => "anti_alias", AaStrength => "aa_strength", AaThreshold => "aa_threshold", AaRadius => "aa_radius",
    Glass => "glass", EdgeWidth => "edge_width", GlassRed => "glass_red", GlassGreen => "glass_green", GlassBlue => "glass_blue", Opacity => "opacity",
    ReflectionStrength => "reflection_strength", ReflectionRoughness => "reflection_roughness", BackgroundBlur => "background_blur",
    Exposure => "exposure", Sharpen => "sharpen", GlassDispersion => "glass_dispersion",
    UiBrightness => "ui_brightness", UiRed => "ui_red", UiGreen => "ui_green", UiBlue => "ui_blue", GlassBrightness => "glass_brightness",
    UiLights => "ui_lights", GlassReflections => "glass_reflections", BlurQuality => "blur_quality",
    LightExposure => "light_exposure", LightAttenuation => "light_attenuation",
    ReflectionExposure => "reflection_exposure", ReflectionAttenuation => "reflection_attenuation",
}

pub fn supported(id: u64, control: Control) -> bool {
    if id == 0 { return persistent_controls().contains(&control); }
    if !UI_TARGETS.iter().any(|(target,_)| *target == id) { return false; }
    if (3000..=3003).contains(&id) {
        return matches!(control, Glass | EdgeWidth | GlassRed | GlassGreen | GlassBlue | Opacity | ReflectionStrength | ReflectionRoughness | ReflectionExposure | ReflectionAttenuation | BackgroundBlur | GlassBrightness | GlassDispersion)
            || (id == 3001 && matches!(control, UiBrightness | UiRed | UiGreen | UiBlue | LightExposure | LightAttenuation));
    }
    matches!(control, UiBrightness | UiRed | UiGreen | UiBlue | LightExposure | LightAttenuation)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SettingsSnapshot { pub globals: Vec<PanelEdit>, pub instances: Vec<(u64, Vec<PanelEdit>)> }

impl PanelValues {
    /// Set the scalar part of a validated appearance edit; the caller owns its source mask.
    pub(crate) fn set_appearance(&mut self, c: Control, x: f32) {
        match c {
            Glass => self.glass = x != 0.0, EdgeWidth => self.glass_edge_width = x,
            GlassRed => self.glass_color[0] = x, GlassGreen => self.glass_color[1] = x, GlassBlue => self.glass_color[2] = x,
            Opacity => self.glass_opacity = x, ReflectionStrength => self.reflection_strength = x,
            ReflectionRoughness => self.reflection_roughness = x, BackgroundBlur => self.background_blur = x,
            GlassDispersion => self.glass_dispersion = x,
            BlurQuality => self.blur_quality = x as u32,
            UiBrightness => self.ui_brightness = x, GlassBrightness => self.glass_brightness = x,
            LightExposure => self.light_exposure = x, LightAttenuation => self.light_attenuation = x,
            ReflectionExposure => self.reflection_exposure = x, ReflectionAttenuation => self.reflection_attenuation = x,
            UiRed => self.ui_color[0] = x, UiGreen => self.ui_color[1] = x, UiBlue => self.ui_color[2] = x,
            UiLights => self.ui_lights = x != 0.0, GlassReflections => self.glass_reflections = x != 0.0,
            _ => unreachable!("validated appearance control"),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct UiOverrides { values: BTreeMap<u64, BTreeMap<u32, f32>> }
impl UiOverrides {
    pub fn set(&mut self, id: u64, control: Control, value: f32) -> Result<bool, String> {
        if id == 0 || !supported(id, control) { return Err("unsupported target/control".into()); }
        let valid = match control {
            Glass => value == 0.0 || value == 1.0,
            _ => control_spec::accepts_continuous(control, value),
        };
        if !value.is_finite() || !valid { return Err("invalid override value".into()); }
        Ok(self.values.entry(id).or_default().insert(control as u32, value) != Some(value))
    }
    pub fn clear(&mut self, id: u64, control: Control) -> bool {
        let Some(values) = self.values.get_mut(&id) else { return false; };
        let removed = values.remove(&(control as u32)).is_some();
        if values.is_empty() { self.values.remove(&id); }
        removed
    }
    pub fn clear_target(&mut self, id: u64) -> bool { self.values.remove(&id).is_some() }
    pub fn entries(&self) -> Vec<(u64, Vec<PanelEdit>)> {
        self.values.iter().map(|(&id, values)| (id, persistent_controls().iter().filter_map(|&c| values.get(&(c as u32)).map(|&v| PanelEdit::scalar(c,v))).collect())).collect()
    }
    pub fn resolve(&self, id: u64, global: &PanelValues) -> PanelValues {
        let mut v = *global;
        v.target_index = UI_TARGETS.iter().position(|(target,_)| *target == id).unwrap_or(0) as u32;
        v.override_mask = 0;
        if let Some(rgb) = message_strip_color(id) {
            // Start with the tinted role preset. Local RGB edits replace whole
            // channels, so even the orange strip can be turned fully blue.
            for (channel, shift) in v.ui_color.iter_mut().zip([16, 8, 0]) {
                *channel *= ((rgb >> shift) & 255) as f32 / 255.;
            }
            v.ui_brightness *= 0.5;
        }
        if let Some(values) = self.values.get(&id) {
            for &c in persistent_controls() {
                let Some(&x) = values.get(&(c as u32)) else { continue; };
                v.override_mask |= c.bit();
                v.set_appearance(c, x);
            }
        }
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn effect_keys_are_unique_and_global_only() {
        assert_eq!(GlassDispersion as u32, 36);
        let mut overrides = UiOverrides::default();
        for (control, key, ordinal, value) in [
            (UiLights, "ui_lights", 37, 1.0), (GlassReflections, "glass_reflections", 38, 1.0),
            (BlurQuality, "blur_quality", 39, 2.0),
        ] {
            assert_eq!(control as u32, ordinal);
            assert_eq!(control.key(), key);
            assert_eq!(Control::from_key(key), Some(control));
            assert_eq!(persistent_controls().iter().filter(|c| c.key() == key).count(), 1);
            assert!(supported(0, control));
            for &(id, _) in UI_TARGETS.iter().skip(1) {
                assert!(!supported(id, control));
                assert!(overrides.set(id, control, value).is_err());
            }
        }
        assert!(overrides.entries().is_empty());
    }
    #[test]
    fn light_parameters_are_sparse_source_overrides() {
        let mut overrides = UiOverrides::default();
        let global = PanelValues { light_exposure: -2.0, light_attenuation: 6.0, ..PanelValues::default() };
        for (control, ordinal, key) in [(LightExposure, 40, "light_exposure"), (LightAttenuation, 41, "light_attenuation")] {
            assert_eq!(control as u32, ordinal);
            assert_eq!(control.key(), key);
            assert_eq!(Control::from_key(key), Some(control));
            for &(id, _) in UI_TARGETS {
                let source = id == 0 || !(3000..=3003).contains(&id) || id == 3001;
                assert_eq!(supported(id, control), source);
                if id == 0 { continue; }
                assert_eq!(overrides.set(id, control, 0.0).is_ok(), source);
                if source {
                    let resolved = overrides.resolve(id, &global);
                    assert_eq!(resolved.get(control), 0.0);
                    assert!(resolved.has_override(control));
                    assert!(overrides.clear(id, control));
                    assert_eq!(overrides.resolve(id, &global).get(control), global.get(control));
                }
            }
        }
        overrides.set(100, LightExposure, -12.0).unwrap();
        overrides.set(3001, LightAttenuation, 8.0).unwrap();
        assert_eq!(overrides.resolve(100, &global).light_exposure, -12.0);
        assert_eq!(overrides.resolve(3001, &global).light_attenuation, 8.0);
        assert!(overrides.clear_target(100));
        assert_eq!(overrides.resolve(100, &global).light_exposure, -2.0);
    }
    #[test]
    fn reflection_parameters_are_sparse_glass_overrides() {
        let mut overrides = UiOverrides::default();
        let global = PanelValues { reflection_exposure: -2.0, reflection_attenuation: -6.0, ..PanelValues::default() };
        for (control, ordinal, key) in [(ReflectionExposure, 42, "reflection_exposure"), (ReflectionAttenuation, 43, "reflection_attenuation")] {
            assert_eq!(control as u32, ordinal);
            assert_eq!(control.key(), key);
            assert_eq!(Control::from_key(key), Some(control));
            assert_eq!(persistent_controls().iter().filter(|&&c| c == control).count(), 1);
            assert!(control.has_sparse_default());
            assert!(!control.has_theme_default());
            for &(id, _) in UI_TARGETS {
                let glass = id == 0 || (3000..=3003).contains(&id);
                assert_eq!(supported(id, control), glass);
                if id == 0 { continue; }
                assert_eq!(overrides.set(id, control, 0.0).is_ok(), glass);
                if glass {
                    let resolved = overrides.resolve(id, &global);
                    assert_eq!(resolved.get(control), 0.0);
                    assert!(resolved.has_override(control));
                    assert!(overrides.clear(id, control));
                    assert_eq!(overrides.resolve(id, &global).get(control), global.get(control));
                    overrides.set(id, control, -75.0).unwrap();
                    assert_eq!(overrides.resolve(id, &global).get(control), -75.0);
                    assert!(overrides.clear_target(id));
                }
            }
        }
    }
    #[test]
    fn source_color_is_independent_and_sparse() {
        let mut overrides = UiOverrides::default();
        let mut global = PanelValues::default();
        global.ui_color = [0.2, 0.4, 0.6];
        global.glass_color = [0.9, 0.8, 0.7];
        for &(id, _) in UI_TARGETS.iter().skip(1) {
            let is_source = !(3000..=3003).contains(&id) || id == 3001;
            assert_eq!(supported(id, UiRed), is_source);
            assert_eq!(supported(id, UiGreen), is_source);
            assert_eq!(supported(id, UiBlue), is_source);
            assert_eq!(supported(id, GlassRed), (3000..=3003).contains(&id));
            let color = overrides.resolve(id, &global).ui_color;
            match id {
                ASSISTANT_STRIP => assert_eq!(color, [0.2, 0.4 * (104. / 255.), 0.6 * (31. / 255.)]),
                USER_STRIP => assert_eq!(color, [0.2 * (149. / 255.), 0.4 * (231. / 255.), 0.6]),
                _ => assert_eq!(color, global.ui_color),
            }
        }
        overrides.set(100, UiRed, 0.75).unwrap();
        overrides.set(3001, UiBlue, 0.25).unwrap();
        global.glass_color = [0.1, 0.2, 0.3];
        global.ui_color = [0.3, 0.5, 0.7];
        assert_eq!(overrides.resolve(100, &global).ui_color, [0.75, 0.5, 0.7]);
        assert_eq!(overrides.resolve(3001, &global).ui_color, [0.3, 0.5, 0.25]);
        assert_eq!(overrides.resolve(100, &global).glass_color, global.glass_color);
        assert!(overrides.clear(100, UiRed));
        assert_eq!(overrides.resolve(100, &global).ui_color, global.ui_color);
        assert!(overrides.set(3002, UiRed, 0.5).is_err());
        assert!(overrides.set(100, GlassRed, 0.5).is_err());
        assert!(overrides.set(100, UiGreen, 1.1).is_ok());
        for &c in persistent_controls() { assert!((c as u32) < 64); }
    }
    #[test]
    fn sparse_overrides_follow_global_and_clear_individually() {
        let mut o = UiOverrides::default(); let mut g = PanelValues::default();
        o.set(3002, GlassBrightness, 1.0).unwrap();
        g.glass_brightness = 2.0; g.reflection_strength = 0.7;
        let v = o.resolve(3002, &g);
        assert_eq!(v.glass_brightness, 1.0); assert_eq!(v.reflection_strength, 0.7);
        assert_ne!(v.override_mask & (1 << GlassBrightness as u32), 0);
        assert!(o.clear(3002, GlassBrightness)); assert_eq!(o.resolve(3002, &g).glass_brightness, 2.0);
        assert!(o.set(3002, Exposure, 0.0).is_err()); assert!(o.set(3002, GlassBrightness, f32::NAN).is_err());
        for &c in persistent_controls() { assert_eq!(Control::from_key(c.key()), Some(c)); }
        for c in [Target, Defaults] { assert!(!persistent_controls().contains(&c)); }
        for c in [AntiAlias, AaStrength, AaThreshold, AaRadius, Sharpen] {
            assert!(supported(0, c));
            for &(id, _) in UI_TARGETS.iter().skip(1) { assert!(!supported(id, c)); assert!(o.set(id, c, 1.0).is_err()); }
        }
        assert_eq!(Control::from_key("hybrid_reflection"), None);
        o.set(3002, ReflectionStrength, 2.0).unwrap();
        assert_eq!(o.resolve(3002, &g).glass_brightness, 2.0);
    }
}
