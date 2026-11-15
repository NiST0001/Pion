//! Stateless history decisions; the caller owns timing, motion and history validity.

pub const DYNAMIC_HISTORY_PATHS: u32 = 128;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HistoryPlan {
    pub reset: bool,
    pub mode: u32,
    pub retention: f32,
}

pub fn history_plan(
    has_history: bool,
    moving: bool,
    was_moving: bool,
    hard_reset: bool,
    denoise: bool,
    elapsed_seconds: f64,
    motion_pixels: f32,
) -> HistoryPlan {
    let reset = HistoryPlan { reset: true, mode: 0, retention: 0.0 };
    if !has_history || hard_reset || moving != was_moving {
        return reset;
    }
    if !moving {
        return HistoryPlan { reset: false, mode: 1, retention: 1.0 };
    }
    if !denoise || !elapsed_seconds.is_finite() || !(0.0..=0.25).contains(&elapsed_seconds)
        || !motion_pixels.is_finite() || !(0.0..0.75).contains(&motion_pixels)
    {
        return reset;
    }
    let decay = (elapsed_seconds / 0.08).max(f64::from(motion_pixels) / 0.75);
    HistoryPlan { reset: false, mode: 2, retention: (-decay).exp().clamp(0.0, 1.0) as f32 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moving_history_uses_bounded_decay_and_fresh_samples() {
        for frame in 1..100 {
            let plan = history_plan(true, true, true, false, true, 1.0 / 60.0, frame as f32 * 0.001);
            assert!(!plan.reset);
            assert_eq!(plan.mode, 2);
            assert!(plan.retention > 0.0 && plan.retention < 1.0);
        }
        let plan = history_plan(true, true, true, false, true, 0.01, 0.3);
        assert!((plan.retention - (-0.4_f32).exp()).abs() < 1e-6);
        assert_eq!(DYNAMIC_HISTORY_PATHS, 128);
    }

    #[test]
    fn transitions_and_explicit_resets_discard_history() {
        for (has, moving, was, hard, denoise) in [
            (false, false, false, false, true),
            (true, true, false, false, true),
            (true, false, true, false, true),
            (true, true, true, false, false),
            (true, true, true, true, true),
            (true, false, false, true, true),
        ] {
            let plan = history_plan(has, moving, was, hard, denoise, 0.016, 0.1);
            assert!(plan.reset);
            assert_eq!(plan.mode, 0);
            assert_eq!(plan.retention, 0.0);
        }
    }

    #[test]
    fn moving_rejects_invalid_or_large_gaps_and_displacement() {
        for dt in [f64::NAN, f64::INFINITY, -0.001, 0.250_001] {
            assert!(history_plan(true, true, true, false, true, dt, 0.0).reset);
        }
        for motion in [f32::NAN, f32::INFINITY, -0.001, 0.75, 1.0] {
            assert!(history_plan(true, true, true, false, true, 0.016, motion).reset);
        }
        assert!(!history_plan(true, true, true, false, true, 0.25, 0.0).reset);
    }

    #[test]
    fn static_history_survives_wait_even_if_timing_is_invalid() {
        for dt in [1e9, f64::NAN, f64::INFINITY, -1.0] {
            let plan = history_plan(true, false, false, false, false, dt, f32::NAN);
            assert_eq!(plan, HistoryPlan { reset: false, mode: 1, retention: 1.0 });
        }
    }
}
