//! Transactional simulation time derived solely from the host's scene clock.

#[derive(Default)]
pub(crate) struct FlowClock {
    committed_time: Option<f64>,
    epoch: u64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct FlowStep {
    pub dt: f32,
    pub phase: f32,
    pub reset: bool,
    source_time: f64,
    base_time: Option<f64>,
    epoch: u64,
}

impl FlowClock {
    /// Prepare a seed or one bounded advection step without changing the clock.
    pub(crate) fn plan(&self, seconds: f64) -> Option<FlowStep> {
        if !seconds.is_finite() || seconds < 0.0 {
            return None;
        }
        let dt = match self.committed_time {
            None => 0.0,
            Some(previous) if seconds > previous => (seconds - previous).min(0.1) as f32,
            Some(_) => return None,
        };
        Some(FlowStep {
            dt,
            phase: (seconds % 240.0) as f32,
            reset: self.committed_time.is_none(),
            source_time: seconds,
            base_time: self.committed_time,
            epoch: self.epoch,
        })
    }

    /// Accept only a plan based on the currently committed state.
    pub(crate) fn commit(&mut self, step: FlowStep) {
        if step.epoch == self.epoch && step.base_time == self.committed_time {
            self.committed_time = Some(step.source_time);
        }
    }

    pub(crate) fn reset(&mut self) {
        self.committed_time = None;
        self.epoch = self.epoch.wrapping_add(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seed_and_uncommitted_plans() {
        let mut clock = FlowClock::default();
        let seed = clock.plan(2.0).unwrap();
        assert!(seed.reset);
        assert_eq!((seed.dt, seed.phase), (0.0, 2.0));
        assert_eq!(clock.plan(2.0), Some(seed));
        assert!(clock.plan(3.0).unwrap().reset);
        clock.commit(seed);
        assert!(clock.plan(2.0).is_none());
        let step = clock.plan(2.05).unwrap();
        assert!(!step.reset);
        assert!((step.dt - 0.05).abs() < 1e-6);
        assert_eq!(clock.plan(2.05), Some(step));
    }

    #[test]
    fn scene_time_controls_freezing_and_speed() {
        let mut clock = FlowClock::default();
        clock.commit(clock.plan(5.0).unwrap());
        // Pause, loss of focus, reduced motion and zero speed hold scene time.
        assert!(clock.plan(5.0).is_none());
        assert!(clock.plan(4.0).is_none());
        // A slower scene clock naturally produces a proportionally smaller step.
        let slow = clock.plan(5.02).unwrap();
        assert!((slow.dt - 0.02).abs() < 1e-6);
        clock.commit(slow);
        assert!((clock.plan(5.06).unwrap().dt - 0.04).abs() < 1e-6);
    }

    #[test]
    fn invalid_and_large_times() {
        let mut clock = FlowClock::default();
        for time in [-1.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(clock.plan(time).is_none());
        }
        clock.commit(clock.plan(0.0).unwrap());
        for time in [-1.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(clock.plan(time).is_none());
        }
        let step = clock.plan(1000.0).unwrap();
        assert_eq!(step.dt, 0.1);
        clock.commit(step);
        assert!((clock.plan(1000.01).unwrap().dt - 0.01).abs() < 1e-6);
    }

    #[test]
    fn phase_wraps_at_240_seconds() {
        let clock = FlowClock::default();
        assert_eq!(clock.plan(239.5).unwrap().phase, 239.5);
        assert_eq!(clock.plan(240.0).unwrap().phase, 0.0);
        assert_eq!(clock.plan(481.25).unwrap().phase, 1.25);
    }

    #[test]
    fn reset_and_stale_steps() {
        let mut clock = FlowClock::default();
        let seed = clock.plan(1.0).unwrap();
        clock.commit(seed);
        let old = clock.plan(1.05).unwrap();
        let newer = clock.plan(1.08).unwrap();
        clock.commit(newer);
        clock.commit(old);
        clock.commit(newer);
        assert!(clock.plan(1.08).is_none());
        assert!((clock.plan(1.1).unwrap().dt - 0.02).abs() < 1e-6);
        let pending = clock.plan(1.1).unwrap();
        clock.reset();
        clock.commit(pending);
        let reseed = clock.plan(1.08).unwrap();
        assert!(reseed.reset);
        assert_eq!(reseed.dt, 0.0);
        clock.commit(seed);
        assert_eq!(clock.plan(1.08), Some(reseed));
        clock.commit(reseed);
        assert!(clock.plan(1.08).is_none());
    }
}
