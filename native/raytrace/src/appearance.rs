//! Stable, sparse per-element appearance overrides.
use std::collections::BTreeMap;
use crate::panel::{Control, PanelEdit, PanelValues};
use Control::*;

pub const UI_TARGETS: &[(u64, &str)] = &[
    (0,"全局"), (3000,"输入框"), (3001,"附件"), (3002,"侧栏"), (3003,"顶栏"),
    (100,"侧栏点1"), (101,"侧栏点2"), (102,"侧栏点3"), (103,"侧栏点4"),
    (200,"侧栏连线1"), (201,"侧栏连线2"), (202,"侧栏连线3"), (250,"侧栏尾线"),
    (400,"侧栏底环"), (9000,"顶栏线"),
];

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
    Exposure => "exposure", Sharpen => "sharpen",
    UiBrightness => "ui_brightness", UiRed => "ui_red", UiGreen => "ui_green", UiBlue => "ui_blue", GlassBrightness => "glass_brightness",
}

pub fn supported(id: u64, control: Control) -> bool {
    if id == 0 { return persistent_controls().contains(&control); }
    if !UI_TARGETS.iter().any(|(target,_)| *target == id) { return false; }
    if (3000..=3003).contains(&id) {
        return matches!(control, Glass | EdgeWidth | GlassRed | GlassGreen | GlassBlue | Opacity | ReflectionStrength | ReflectionRoughness | BackgroundBlur | GlassBrightness)
            || (id == 3001 && matches!(control, UiBrightness | UiRed | UiGreen | UiBlue));
    }
    matches!(control, UiBrightness | UiRed | UiGreen | UiBlue)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SettingsSnapshot { pub globals: Vec<PanelEdit>, pub instances: Vec<(u64, Vec<PanelEdit>)> }

#[derive(Clone, Debug, Default, PartialEq)]
pub struct UiOverrides { values: BTreeMap<u64, BTreeMap<u32, f32>> }
impl UiOverrides {
    pub fn set(&mut self, id: u64, control: Control, value: f32) -> Result<bool, String> {
        if id == 0 || !supported(id, control) { return Err("unsupported target/control".into()); }
        let valid = match control {
            Glass => value == 0.0 || value == 1.0,
            EdgeWidth => (0.004..=0.070).contains(&value),
            GlassRed | GlassGreen | GlassBlue | UiRed | UiGreen | UiBlue | Opacity | BackgroundBlur => (0.0..=1.0).contains(&value),
            ReflectionStrength | UiBrightness | GlassBrightness => (0.0..=4.0).contains(&value),
            ReflectionRoughness => (0.0..=0.35).contains(&value),
            _ => false,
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
        if let Some(values) = self.values.get(&id) {
            for &c in persistent_controls() {
                let Some(&x) = values.get(&(c as u32)) else { continue; };
                v.override_mask |= 1u64 << c as u32;
                match c {
                    Glass => v.glass = x != 0.0, EdgeWidth => v.glass_edge_width = x,
                    GlassRed => v.glass_color[0] = x, GlassGreen => v.glass_color[1] = x, GlassBlue => v.glass_color[2] = x,
                    Opacity => v.glass_opacity = x, ReflectionStrength => v.reflection_strength = x,
                    ReflectionRoughness => v.reflection_roughness = x, BackgroundBlur => v.background_blur = x,
                    UiBrightness => v.ui_brightness = x, GlassBrightness => v.glass_brightness = x,
                    UiRed => v.ui_color[0] = x, UiGreen => v.ui_color[1] = x, UiBlue => v.ui_color[2] = x,
                    _ => {}
                }
            }
        }
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
            assert_eq!(overrides.resolve(id, &global).ui_color, global.ui_color);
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
        assert!(overrides.set(100, UiGreen, 1.1).is_err());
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
