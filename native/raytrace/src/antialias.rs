/// Display-only edge anti-aliasing parameters.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AntiAliasing {
    pub enabled: bool,
    pub strength: f32,
    pub threshold: f32,
    pub radius: f32,
}

impl Default for AntiAliasing {
    fn default() -> Self {
        Self {
            enabled: false,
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

    /// [effective strength, threshold, radius, enabled as 0 or 1].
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
    fn toggling_display_aa_preserves_tuning() {
        let mut aa = AntiAliasing::default();
        assert_eq!(aa.uniform(), [0.0, 0.0625, 1.0, 0.0]);
        assert!(aa.set_enabled(true));
        assert_eq!(aa.uniform(), [0.75, 0.0625, 1.0, 1.0]);
        assert!(aa.set_enabled(false));
        assert!(!aa.set_enabled(false));
        assert!(aa.set_strength(0.5));
        assert!(aa.set_threshold(0.125));
        assert!(aa.set_radius(1.5));
        assert_eq!(aa.uniform(), [0.0, 0.125, 1.5, 0.0]);
        assert!(aa.set_enabled(true));
        assert_eq!(aa.uniform(), [0.5, 0.125, 1.5, 1.0]);
    }
}
