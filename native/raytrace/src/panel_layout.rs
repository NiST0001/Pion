//! Visible F12 categories; persistence keeps the full legacy control key space.
use crate::panel::Control;
use Control::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Category { Scene, Glass, Render }

pub const CATEGORIES: [Category; 3] = [Category::Scene, Category::Glass, Category::Render];

impl Category {
    pub fn index(self) -> usize { self as usize }

    pub fn label(self) -> &'static str {
        match self { Self::Scene => "场景", Self::Glass => "玻璃", Self::Render => "渲染" }
    }
}

pub const SECTION_COUNT: usize = 9;

pub struct Section {
    pub id: usize,
    pub label: &'static str,
    pub controls: &'static [Control],
}

const SCENE: &[Section] = &[
    Section { id: 0, label: "动画", controls: &[Paused, MotionSpeed] },
    Section { id: 1, label: "操作", controls: &[Defaults] },
];
const GLASS: &[Section] = &[
    Section { id: 2, label: "材质", controls: &[Glass, EdgeWidth, GlassRed, GlassGreen, GlassBlue, Opacity, GlassBrightness, GlassDispersion] },
    Section { id: 3, label: "反射与模糊", controls: &[ReflectionStrength, ReflectionRoughness, ReflectionExposure, ReflectionAttenuation, BackgroundBlur] },
];
const RENDER: &[Section] = &[
    Section { id: 4, label: "曝光", controls: &[Exposure, UiBrightness, LightExposure, LightAttenuation, UiRed, UiGreen, UiBlue] },
    Section { id: 5, label: "清晰度", controls: &[Sharpen] },
    Section { id: 6, label: "抗锯齿", controls: &[AntiAlias, AaStrength, AaThreshold, AaRadius] },
    Section { id: 7, label: "效果", controls: &[UiLights, GlassReflections] },
    Section { id: 8, label: "采样质量", controls: &[BlurQuality] },
];

pub fn sections(category: Category) -> &'static [Section] {
    match category { Category::Scene => SCENE, Category::Glass => GLASS, Category::Render => RENDER }
}

#[cfg(test)]
pub fn category_for(control: Control) -> Category {
    CATEGORIES.into_iter().find(|&category| sections(category).iter().any(|section| section.controls.contains(&control)))
        .expect("visible control belongs to a panel category")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_live_controls_are_listed_once() {
        let actual: Vec<_> = CATEGORIES.iter().flat_map(|&category| sections(category).iter().flat_map(|section| section.controls.iter().copied())).collect();
        for &control in crate::appearance::persistent_controls().iter().chain([&Defaults]) {
            let matching = actual.iter().filter(|&&item| item == control).count();
            assert_eq!(matching, (!control.is_legacy_background()) as usize, "{control:?}");
        }
    }

    #[test]
    fn category_and_section_ids_are_dense() {
        let ids: Vec<_> = CATEGORIES.iter().enumerate().flat_map(|(index, &category)| {
            assert_eq!(category.index(), index);
            sections(category).iter().map(|section| section.id)
        }).collect();
        assert_eq!(ids, (0..SECTION_COUNT).collect::<Vec<_>>());
    }
}
