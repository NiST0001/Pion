//! Graphics settings categories; persistence keeps the full legacy control key space.
use crate::panel::Control;
use Control::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Category { Scene, Glass, Render }

pub const CATEGORIES: [Category; 3] = [Category::Scene, Category::Glass, Category::Render];

impl Category {
    pub fn index(self) -> usize { self as usize }

    pub fn label(self) -> &'static str {
        match self { Self::Scene => "场景", Self::Glass => "玻璃", Self::Render => "渲染" }
    }
}

pub struct Section {
    pub label: &'static str,
    pub controls: &'static [Control],
}

const SCENE: &[Section] = &[
    Section { label: "动画", controls: &[Paused, MotionSpeed] },
];
const GLASS: &[Section] = &[
    Section { label: "材质", controls: &[Glass, EdgeWidth, Opacity, GlassBrightness, GlassDispersion] },
    Section { label: "玻璃颜色", controls: &[GlassRed, GlassGreen, GlassBlue] },
    Section { label: "反射与模糊", controls: &[ReflectionStrength, ReflectionRoughness, ReflectionExposure, ReflectionAttenuation, BackgroundBlur] },
];
const RENDER: &[Section] = &[
    Section { label: "效果", controls: &[UiLights, GlassReflections] },
    Section { label: "清晰度与采样", controls: &[Sharpen, BlurQuality] },
    Section { label: "抗锯齿", controls: &[AntiAlias, AaStrength, AaThreshold, AaRadius] },
    Section { label: "曝光", controls: &[Exposure, UiBrightness, LightExposure, LightAttenuation] },
    Section { label: "光源颜色", controls: &[UiRed, UiGreen, UiBlue] },
];

pub fn sections(category: Category) -> &'static [Section] {
    match category { Category::Scene => SCENE, Category::Glass => GLASS, Category::Render => RENDER }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_live_controls_are_listed_once() {
        let actual: Vec<_> = CATEGORIES.iter().flat_map(|&category| sections(category).iter().flat_map(|section| section.controls.iter().copied())).collect();
        for &control in crate::appearance::persistent_controls().iter() {
            let matching = actual.iter().filter(|&&item| item == control).count();
            assert_eq!(matching, (!control.is_legacy_background()) as usize, "{control:?}");
        }
    }

}
