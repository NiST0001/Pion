use pion_ui::ScalarRamp;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RampTarget {
    CurveBrightness,
    CurveWidth,
    CurveSaturation,
    ParticleBrightness,
    ParticleSize,
    ParticleSaturation,
    Glow,
}

pub const ALL_RAMP_TARGETS: [RampTarget; 7] = [
    RampTarget::CurveBrightness,
    RampTarget::CurveWidth,
    RampTarget::CurveSaturation,
    RampTarget::ParticleBrightness,
    RampTarget::ParticleSize,
    RampTarget::ParticleSaturation,
    RampTarget::Glow,
];

impl RampTarget {
    pub fn label(self) -> &'static str {
        match self {
            Self::CurveBrightness => "曲线亮度分布Ramp",
            Self::CurveWidth => "曲线粗细分布Ramp",
            Self::CurveSaturation => "曲线饱和度分布Ramp",
            Self::ParticleBrightness => "粒子亮度分布Ramp",
            Self::ParticleSize => "粒子大小分布Ramp",
            Self::ParticleSaturation => "粒子饱和度分布Ramp",
            Self::Glow => "辉光Ramp",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::Glow => "横轴：亮→暗；纵轴：辉光强度。",
            Self::CurveWidth | Self::ParticleSize => "横轴：原始尺寸；纵轴：输出尺寸；全局倍率另乘。",
            _ => "横轴：固定随机分位；纵轴：额外倍率 0–2，乘以全局倍率。",
        }
    }

    /// Maps a normalized ramp output to a normalized geometry value, glow
    /// weight, or extra brightness/saturation multiplier. Invalid values map to zero.
    pub fn factor(self, value: f32) -> f32 {
        let y = if value.is_finite() { value.clamp(0.0, 1.0) } else { 0.0 };
        match self {
            Self::CurveWidth | Self::ParticleSize | Self::Glow => y,
            _ => 2.0 * y,
        }
    }

    /// Stable per-object quantile for brightness and saturation. Geometry uses
    /// normalized baseline radius directly; glow instead uses luminance response
    /// (x=0 bright, x=1 dark) in the shader. Its seed is unused there.
    pub fn random_input(self, object_id: u32) -> f32 {
        let seed = match self {
            Self::CurveBrightness => 0x9e37_79b9,
            Self::CurveWidth => 0x243f_6a88,
            Self::CurveSaturation => 0xb7e1_5162,
            Self::ParticleBrightness => 0x8aed_2a6b,
            Self::ParticleSize => 0xc6ef_3720,
            Self::ParticleSaturation => 0xa54f_f53a,
            Self::Glow => 0x3c6e_f372,
        };
        let mut x = object_id ^ seed;
        x ^= x >> 16;
        x = x.wrapping_mul(0x7feb_352d);
        x ^= x >> 15;
        x = x.wrapping_mul(0x846c_a68b);
        x ^= x >> 16;
        (x >> 8) as f32 * (1.0 / 16_777_216.0)
    }

    pub fn sample(self, ramp: &ScalarRamp, id: u32) -> f32 {
        self.factor(ramp.evaluate(self.random_input(id)))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SceneRamps {
    pub curve_brightness: ScalarRamp,
    pub curve_width: ScalarRamp,
    pub curve_saturation: ScalarRamp,
    pub particle_brightness: ScalarRamp,
    pub particle_size: ScalarRamp,
    pub particle_saturation: ScalarRamp,
}

impl Default for SceneRamps {
    fn default() -> Self {
        Self {
            curve_brightness: ScalarRamp::flat(0.5),
            curve_width: ScalarRamp::linear(),
            curve_saturation: ScalarRamp::flat(0.5),
            particle_brightness: ScalarRamp::flat(0.5),
            particle_size: ScalarRamp::linear(),
            particle_saturation: ScalarRamp::flat(0.5),
        }
    }
}

impl SceneRamps {
    pub fn get(&self, target: RampTarget) -> Option<&ScalarRamp> {
        match target {
            RampTarget::CurveBrightness => Some(&self.curve_brightness),
            RampTarget::CurveWidth => Some(&self.curve_width),
            RampTarget::CurveSaturation => Some(&self.curve_saturation),
            RampTarget::ParticleBrightness => Some(&self.particle_brightness),
            RampTarget::ParticleSize => Some(&self.particle_size),
            RampTarget::ParticleSaturation => Some(&self.particle_saturation),
            RampTarget::Glow => None,
        }
    }

    pub fn set(&mut self, target: RampTarget, ramp: ScalarRamp) -> bool {
        if !ramp.validate() {
            return false;
        }
        let slot = match target {
            RampTarget::CurveBrightness => &mut self.curve_brightness,
            RampTarget::CurveWidth => &mut self.curve_width,
            RampTarget::CurveSaturation => &mut self.curve_saturation,
            RampTarget::ParticleBrightness => &mut self.particle_brightness,
            RampTarget::ParticleSize => &mut self.particle_size,
            RampTarget::ParticleSaturation => &mut self.particle_saturation,
            RampTarget::Glow => return false,
        };
        if *slot == ramp {
            return false;
        }
        *slot = ramp;
        true
    }

    pub fn validate(&self) -> bool {
        ALL_RAMP_TARGETS.iter().filter_map(|&target| self.get(target)).all(ScalarRamp::validate)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RampSet {
    pub scene: SceneRamps,
    pub glow: ScalarRamp,
}

impl Default for RampSet {
    fn default() -> Self {
        Self { scene: SceneRamps::default(), glow: ScalarRamp::flat(1.0) }
    }
}

impl RampSet {
    pub fn get(&self, target: RampTarget) -> &ScalarRamp {
        match target {
            RampTarget::Glow => &self.glow,
            _ => self.scene.get(target).expect("scene ramp target"),
        }
    }

    pub fn set(&mut self, target: RampTarget, ramp: ScalarRamp) -> bool {
        if target != RampTarget::Glow {
            return self.scene.set(target, ramp);
        }
        if !ramp.validate() || self.glow == ramp {
            return false;
        }
        self.glow = ramp;
        true
    }

    pub fn validate(&self) -> bool {
        self.scene.validate() && self.glow.validate()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_neutral_and_valid() {
        let ramps = RampSet::default();
        assert!(ramps.validate());
        for target in ALL_RAMP_TARGETS {
            match target {
                RampTarget::CurveWidth | RampTarget::ParticleSize => {
                    assert_eq!(*ramps.get(target), ScalarRamp::linear());
                    for x in [0.0, 0.25, 0.5, 0.75, 1.0] {
                        assert_eq!(target.factor(ramps.get(target).evaluate(x)), x);
                    }
                }
                _ => assert_eq!(target.sample(ramps.get(target), 42), 1.0),
            }
        }
    }

    #[test]
    fn stable_quantiles_are_target_specific_and_bounded() {
        for id in [0, 1, 42, u32::MAX] {
            for target in ALL_RAMP_TARGETS {
                let x = target.random_input(id);
                assert!((0.0..1.0).contains(&x));
                assert_eq!(x, target.random_input(id));
            }
            assert_ne!(RampTarget::CurveWidth.random_input(id), RampTarget::ParticleSize.random_input(id));
        }
    }

    #[test]
    fn output_domains_and_flat_geometry() {
        for target in ALL_RAMP_TARGETS {
            assert_eq!(target.factor(0.0), 0.0);
            assert_eq!(target.factor(f32::NAN), 0.0);
        }
        for target in [RampTarget::CurveWidth, RampTarget::ParticleSize] {
            assert_eq!(target.factor(1.0), 1.0);
            assert_eq!(target.factor(2.0), 1.0);
            let flat = ScalarRamp::flat(0.4);
            for baseline_x in [0.0, 0.25, 0.5, 1.0] {
                assert_eq!(target.factor(flat.evaluate(baseline_x)), 0.4);
            }
        }
        assert_eq!(RampTarget::ParticleBrightness.factor(1.0), 2.0);
        assert_eq!(RampTarget::Glow.factor(1.0), 1.0);
    }

    #[test]
    fn glow_hint_and_weights_describe_brightness_response() {
        let hint = RampTarget::Glow.hint();
        assert_eq!(hint, "横轴：亮→暗；纵轴：辉光强度。");
        for direction in ["方向", "中心", "外缘", "轴向"] {
            assert!(!hint.contains(direction));
        }
        let ramp = ScalarRamp::linear();
        assert_eq!(RampTarget::Glow.factor(ramp.evaluate(0.0)), 0.0);
        assert_eq!(RampTarget::Glow.factor(ramp.evaluate(1.0)), 1.0);
        assert_eq!(RampSet::default().glow, ScalarRamp::flat(1.0));
    }

    #[test]
    fn set_rejects_unchanged_and_scene_glow() {
        let mut ramps = RampSet::default();
        assert!(!ramps.scene.set(RampTarget::Glow, ScalarRamp::flat(0.0)));
        assert!(!ramps.set(RampTarget::Glow, ScalarRamp::flat(1.0)));
        assert!(ramps.set(RampTarget::Glow, ScalarRamp::flat(0.5)));
        assert_eq!(*ramps.get(RampTarget::Glow), ScalarRamp::flat(0.5));
    }
}
