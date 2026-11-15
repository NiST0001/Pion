//! Stable categories and sections for the instance-local parameter panel.
use crate::panel::Control;
use Control::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Category { Scene, Curves, Particles, Glass, Render, Sampling }

pub const CATEGORIES: [Category; 6] = [Category::Scene, Category::Curves, Category::Particles, Category::Glass, Category::Render, Category::Sampling];

impl Category {
    pub fn index(self) -> usize {
        match self { Self::Scene => 0, Self::Curves => 1, Self::Particles => 2, Self::Glass => 3, Self::Render => 4, Self::Sampling => 5 }
    }

    pub fn label(self) -> &'static str {
        match self { Self::Scene => "场景", Self::Curves => "曲线", Self::Particles => "粒子", Self::Glass => "玻璃", Self::Render => "渲染", Self::Sampling => "采样" }
    }
}

pub const SECTION_COUNT: usize = 13;

pub struct Section {
    pub id: usize,
    pub label: &'static str,
    pub controls: &'static [Control],
}

const SCENE: &[Section] = &[
    Section { id: 0, label: "动画", controls: &[Paused, MotionSpeed] },
    Section { id: 1, label: "操作", controls: &[Resample, Defaults] },
];
const CURVES: &[Section] = &[
    Section { id: 2, label: "整体倍率", controls: &[CurveBrightness, CurveWidth, CurveSaturation] },
    Section { id: 3, label: "随机分布", controls: &[CurveBrightnessRamp, CurveWidthRamp, CurveSaturationRamp] },
];
const PARTICLES: &[Section] = &[
    Section { id: 4, label: "整体倍率", controls: &[ParticleBrightness, ParticleSize, ParticleSaturation] },
    Section { id: 5, label: "随机分布", controls: &[ParticleBrightnessRamp, ParticleSizeRamp, ParticleSaturationRamp] },
];
const GLASS: &[Section] = &[
    Section { id: 6, label: "材质", controls: &[Glass, EdgeWidth, GlassRed, GlassGreen, GlassBlue, Opacity] },
    Section { id: 7, label: "反射与模糊", controls: &[ReflectionStrength, ReflectionRoughness, BackgroundBlur] },
];
const RENDER: &[Section] = &[
    Section { id: 8, label: "光效", controls: &[Bloom, GlowRamp, Exposure] },
    Section { id: 9, label: "清晰度", controls: &[Sharpen, Denoise] },
    Section { id: 10, label: "抗锯齿", controls: &[AntiAlias, AaStrength, AaThreshold, AaRadius] },
];
const SAMPLING: &[Section] = &[
    Section { id: 11, label: "路径预算", controls: &[AaSamples, GlassSamples] },
    Section { id: 12, label: "路径终止", controls: &[Roulette, RouletteStart, RouletteVariance] },
];

pub fn sections(category: Category) -> &'static [Section] {
    match category { Category::Scene => SCENE, Category::Curves => CURVES, Category::Particles => PARTICLES, Category::Glass => GLASS, Category::Render => RENDER, Category::Sampling => SAMPLING }
}

#[cfg(test)]
pub fn category_for(control: Control) -> Category {
    CATEGORIES.into_iter().find(|&category| sections(category).iter().any(|section| section.controls.contains(&control)))
        .expect("every control belongs to a panel category")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn controls_form_a_bijection() {
        let expected = [CurveBrightnessRamp, CurveWidthRamp, CurveSaturationRamp, ParticleBrightnessRamp, ParticleSizeRamp, ParticleSaturationRamp, GlowRamp, Paused, CurveBrightness, CurveWidth, CurveSaturation, ParticleBrightness, ParticleSize, ParticleSaturation, MotionSpeed, AntiAlias, AaSamples, AaStrength, AaThreshold, AaRadius, Glass, EdgeWidth, GlassRed, GlassGreen, GlassBlue, Opacity, ReflectionStrength, ReflectionRoughness, BackgroundBlur, Bloom, Denoise, Exposure, Sharpen, GlassSamples, Roulette, RouletteStart, RouletteVariance, Resample, Defaults];
        let actual: Vec<_> = CATEGORIES.iter().flat_map(|&category| sections(category).iter().flat_map(move |section| section.controls.iter().map(move |&control| (category, control)))).collect();
        assert_eq!(actual.len(), expected.len());
        for control in expected {
            let matching: Vec<_> = actual.iter().filter(|(_, item)| *item == control).collect();
            assert_eq!(matching.len(), 1, "{control:?}");
            assert_eq!(category_for(control), matching[0].0);
        }
    }

    #[test]
    fn category_and_section_ids_are_stable() {
        let ids: Vec<_> = CATEGORIES.iter().enumerate().flat_map(|(index, &category)| {
            assert_eq!(category.index(), index);
            sections(category).iter().map(|section| section.id)
        }).collect();
        assert_eq!(ids, (0..SECTION_COUNT).collect::<Vec<_>>());
    }

    #[test]
    fn ramps_belong_to_their_categories() {
        for (control, category) in [(CurveBrightnessRamp, Category::Curves), (CurveWidthRamp, Category::Curves), (CurveSaturationRamp, Category::Curves), (ParticleBrightnessRamp, Category::Particles), (ParticleSizeRamp, Category::Particles), (ParticleSaturationRamp, Category::Particles), (GlowRamp, Category::Render)] {
            assert_eq!(category_for(control), category);
        }
    }
}
