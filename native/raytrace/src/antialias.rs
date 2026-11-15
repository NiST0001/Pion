/// CPU-side sampling budget and post-process anti-aliasing parameters.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AntiAliasing {
    pub enabled: bool,
    pub samples: u32,
    pub strength: f32,
    pub threshold: f32,
    pub radius: f32,
}

impl Default for AntiAliasing {
    fn default() -> Self {
        Self {
            enabled: true,
            samples: 8,
            strength: 0.75,
            threshold: 0.0625,
            radius: 1.0,
        }
    }
}

impl AntiAliasing {
    pub fn set_enabled(&mut self, enabled: bool) -> bool {
        if self.enabled == enabled {
            return false;
        }
        self.enabled = enabled;
        true
    }

    pub fn set_samples(&mut self, samples: u32) -> bool {
        if !(1..=16).contains(&samples) || self.samples == samples {
            return false;
        }
        self.samples = samples;
        true
    }

    pub fn set_strength(&mut self, strength: f32) -> bool {
        if !strength.is_finite() || !(0.0..=1.0).contains(&strength) || self.strength == strength {
            return false;
        }
        self.strength = strength;
        true
    }

    pub fn set_threshold(&mut self, threshold: f32) -> bool {
        if !threshold.is_finite() || !(0.01..=0.25).contains(&threshold) || self.threshold == threshold {
            return false;
        }
        self.threshold = threshold;
        true
    }

    pub fn set_radius(&mut self, radius: f32) -> bool {
        if !radius.is_finite() || !(0.5..=2.0).contains(&radius) || self.radius == radius {
            return false;
        }
        self.radius = radius;
        true
    }

    pub fn effective_samples(&self) -> u32 {
        if self.enabled { self.samples.max(1) } else { 1 }
    }

    pub fn frame_budget(&self, completed: u32, target: u32) -> u32 {
        target.saturating_sub(completed).min(self.effective_samples())
    }

    pub fn glass_target(&self, base_target: u32, glass_batch: u32) -> u32 {
        let samples = self.effective_samples();
        let frames = (base_target / samples).saturating_add(u32::from(base_target % samples != 0));
        frames.saturating_mul(glass_batch)
    }

    pub fn uniform(&self) -> [f32; 4] {
        [
            if self.enabled { self.strength } else { 0.0 },
            self.threshold,
            self.radius,
            if self.enabled { 1.0 } else { 0.0 },
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::AntiAliasing;

    #[test]
    fn setters_enforce_bounds_and_finite_values() {
        let mut aa = AntiAliasing::default();
        assert!(!aa.set_samples(0));
        assert!(!aa.set_samples(17));
        assert!(aa.set_samples(1));
        assert!(aa.set_samples(16));
        assert!(!aa.set_strength(f32::NAN));
        assert!(!aa.set_strength(f32::INFINITY));
        assert!(!aa.set_strength(-0.01));
        assert!(aa.set_strength(0.0));
        assert!(aa.set_strength(1.0));
        assert!(!aa.set_threshold(0.009));
        assert!(!aa.set_threshold(f32::NEG_INFINITY));
        assert!(aa.set_threshold(0.01));
        assert!(aa.set_threshold(0.25));
        assert!(!aa.set_radius(2.01));
        assert!(!aa.set_radius(f32::NAN));
        assert!(aa.set_radius(0.5));
        assert!(aa.set_radius(2.0));
    }

    #[test]
    fn disabled_uses_one_sample_and_zero_strength() {
        let mut aa = AntiAliasing::default();
        assert!(aa.set_enabled(false));
        assert!(!aa.set_enabled(false));
        assert_eq!(aa.effective_samples(), 1);
        assert_eq!(aa.uniform(), [0.0, 0.0625, 1.0, 0.0]);
        assert_eq!(aa.glass_target(9, 3), 27);
    }

    #[test]
    fn budget_respects_last_partial_frame() {
        let aa = AntiAliasing::default();
        assert_eq!(aa.frame_budget(0, 19), 8);
        assert_eq!(aa.frame_budget(16, 19), 3);
        assert_eq!(aa.frame_budget(20, 19), 0);
    }

    #[test]
    fn glass_target_rounds_up_and_saturates() {
        let aa = AntiAliasing::default();
        assert_eq!(aa.glass_target(0, 7), 0);
        assert_eq!(aa.glass_target(8, 7), 7);
        assert_eq!(aa.glass_target(9, 7), 14);
        assert_eq!(aa.glass_target(u32::MAX, 1), 536_870_912);
        assert_eq!(aa.glass_target(u32::MAX, u32::MAX), u32::MAX);
    }
}
