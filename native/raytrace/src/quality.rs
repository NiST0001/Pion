//! In-memory per-pixel path budget and roulette controls.

pub const DEFAULT_STATIC_SAMPLES: u32 = 512;

#[derive(Clone, Copy, Debug)]
pub struct TraceQuality {
    samples: u32,
    roulette_enabled: bool,
    roulette_start: u32,
    roulette_variance: f32,
}

impl Default for TraceQuality {
    fn default() -> Self {
        Self { samples: 40, roulette_enabled: true, roulette_start: 1, roulette_variance: 0.0 }
    }
}

impl TraceQuality {
    pub fn glass_samples(&self) -> u32 { self.samples }
    pub fn roulette_enabled(&self) -> bool { self.roulette_enabled }
    pub fn roulette_start(&self) -> u32 { self.roulette_start }
    pub fn roulette_variance(&self) -> f32 { self.roulette_variance }
    pub fn set_roulette_variance(&mut self, value: f32) -> bool {
        if !value.is_finite() { return false; }
        let value = value.clamp(0.0, 1.0);
        let changed = self.roulette_variance != value;
        self.roulette_variance = value;
        changed
    }
    pub fn active_roulette_start(&self) -> u32 {
        if self.roulette_enabled { self.roulette_start } else { 0 }
    }
    /// Reject values outside 1..=512.
    pub fn set_samples(&mut self, value: u32) -> bool {
        if !(1..=512).contains(&value) { return false; }
        let changed = self.samples != value;
        self.samples = value;
        changed
    }
    pub fn set_roulette_enabled(&mut self, value: bool) -> bool {
        let changed = self.roulette_enabled != value;
        self.roulette_enabled = value;
        changed
    }
    /// Reject bounce counts outside 1..=12.
    pub fn set_roulette_start(&mut self, value: u32) -> bool {
        if !(1..=12).contains(&value) { return false; }
        let changed = self.roulette_start != value;
        self.roulette_start = value;
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quality_bounds_and_toggle() {
        let mut q = TraceQuality::default();
        assert_eq!((q.glass_samples(), q.active_roulette_start()), (40, 1));
        assert_eq!(q.roulette_variance(), 0.0);
        assert!(!q.set_roulette_variance(f32::NAN));
        assert!(q.set_roulette_variance(2.0));
        assert_eq!(q.roulette_variance(), 1.0);
        assert!(q.set_roulette_variance(-1.0));
        assert_eq!(q.roulette_variance(), 0.0);
        assert!(q.roulette_enabled());
        for n in 1..=512 {
            q.set_samples(n);
            assert_eq!(q.glass_samples(), n);
        }
        assert!(!q.set_samples(0));
        assert!(!q.set_samples(513));
        assert_eq!(q.glass_samples(), 512);
        assert!(!q.set_roulette_start(0));
        assert!(!q.set_roulette_start(13));
        assert!(q.set_roulette_start(12));
        assert!(q.set_roulette_enabled(false));
        assert_eq!(q.active_roulette_start(), 0);
        assert_eq!(q.roulette_start(), 12);
        assert!(q.set_roulette_enabled(true));
        assert_eq!(q.active_roulette_start(), 12);
    }

    #[test]
    fn dispatch_budgets_and_glass_target() {
        assert_eq!(DEFAULT_STATIC_SAMPLES, 512);
        let aa = crate::antialias::AntiAliasing::default();
        assert_eq!(aa.frame_budget(0, 512), 8);
        assert_eq!(aa.glass_target(DEFAULT_STATIC_SAMPLES, TraceQuality::default().glass_samples()), 2560);
        for remaining in 1..=7 {
            assert_eq!(aa.frame_budget(512 - remaining, 512), remaining);
        }
        assert_eq!(aa.frame_budget(512, 512), 0);
        assert_eq!(aa.glass_target(0, 512), 0);
        assert_eq!(aa.glass_target(5, 16), 16);
        assert_eq!(aa.glass_target(4096, 512), 262144);
    }
}
