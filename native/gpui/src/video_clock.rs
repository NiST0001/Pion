use std::time::Duration;

/// Playback time advances only while the owning surface is running.
#[derive(Default)]
pub(crate) struct VideoClock {
    first_pts: Option<f64>,
    active_elapsed: Duration,
    last_running: Option<Duration>,
    last_observed: Duration,
}

impl VideoClock {
    /// The first valid frame establishes the origin, even when paused. Later
    /// calls only inspect eligibility; they never move the PTS origin.
    pub fn due(&mut self, now: Duration, playing: bool, pts_seconds: f64) -> Result<bool, String> {
        if !pts_seconds.is_finite() {
            return Err("video PTS must be finite".into());
        }
        if self.first_pts.is_some_and(|first| pts_seconds < first) {
            return Err("video PTS precedes the first frame".into());
        }
        self.settle(now, playing);
        match self.first_pts {
            None => {
                self.first_pts = Some(pts_seconds);
                self.active_elapsed = Duration::ZERO;
                Ok(true)
            }
            Some(first) => Ok(self.active_elapsed.as_secs_f64() >= pts_seconds - first),
        }
    }

    /// Settle the previous interval before recording the current running state.
    /// A backwards clock sample retains the most recent monotonic anchor.
    pub fn settle(&mut self, now: Duration, playing: bool) {
        let now = now.max(self.last_observed);
        if let Some(last) = self.last_running {
            self.active_elapsed = self.active_elapsed.saturating_add(now - last);
        }
        self.last_observed = now;
        self.last_running = playing.then_some(now);
    }
}

#[cfg(test)]
mod tests {
    use super::VideoClock;
    use std::time::Duration;

    fn ms(value: u64) -> Duration {
        Duration::from_millis(value)
    }

    #[test]
    fn variable_pts_pause_and_backward_clock() {
        let mut clock = VideoClock::default();
        assert!(clock.due(ms(100), false, 10.0).unwrap());
        assert!(!clock.due(ms(200), false, 10.25).unwrap());
        clock.settle(ms(300), true);
        assert!(!clock.due(ms(400), true, 10.25).unwrap());
        assert!(!clock.due(ms(350), true, 10.25).unwrap());
        clock.settle(ms(500), false);
        clock.settle(ms(2_000), true);
        assert!(!clock.due(ms(2_040), true, 10.25).unwrap());
        assert!(clock.due(ms(2_060), true, 10.25).unwrap());
        assert!(!clock.due(ms(2_060), true, 10.7).unwrap());
        assert!(clock.due(ms(2_500), true, 10.7).unwrap());
        assert!(clock.due(ms(2_500), true, 9.9).is_err());
    }

    #[test]
    fn non_finite_pts_is_rejected_without_establishing_origin() {
        let mut clock = VideoClock::default();
        assert!(clock.due(ms(0), true, f64::NAN).is_err());
        assert!(clock.due(ms(10), false, 3.0).unwrap());
        assert!(clock.due(ms(20), true, f64::INFINITY).is_err());
        assert!(!clock.due(ms(20), true, 3.1).unwrap());
    }
}
