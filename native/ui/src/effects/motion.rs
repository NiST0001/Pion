use std::{f32::consts::TAU, time::Duration};
use super::{appearance::unit, geometry::Point};

/// Host-time cycle: period in seconds, phase in radians. Invalid/zero periods
/// provide a stationary phase.
#[derive(Clone, Copy, Debug, Default)]
pub struct Cycle { pub period: f32, pub phase: f32 }
impl Cycle {
    pub fn progress(self, seconds: f64) -> f32 {
        if seconds.is_finite() && self.period.is_finite() && self.period > 0.0 {
            (seconds.rem_euclid(self.period as f64)/self.period as f64) as f32
        } else { 0.0 }
    }
    pub fn angle(self, seconds: f64) -> f32 {
        self.progress(seconds)*TAU + if self.phase.is_finite() { self.phase } else { 0.0 }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Orbit { pub cycle: Cycle, pub amplitude: Point }
impl Orbit {
    pub fn offset(self, seconds: f64) -> Point {
        let angle = self.cycle.angle(seconds);
        Point { x: angle.sin()*self.amplitude.x, y: angle.cos()*self.amplitude.y }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Pulse { pub cycle: Cycle, pub floor: f32, pub power: i32 }
impl Default for Pulse {
    fn default() -> Self { Self { cycle: Cycle::default(), floor: 1.0, power: 1 } }
}
impl Pulse {
    pub fn sample(self, seconds: f64) -> f32 {
        let floor = unit(self.floor);
        floor + (1.0-floor)*(0.5+0.5*self.cycle.angle(seconds).sin()).powi(self.power.max(1))
    }
}
pub(crate) fn envelope(t: f32) -> f32 {
    let edge = (t/0.10).min((1.0-t)/0.10).clamp(0.0, 1.0);
    edge*edge*(3.0-2.0*edge)
}
/// Unit peak with a smooth taper to zero at the given positive radius.
pub fn bump(distance: f32, radius: f32) -> f32 {
    (1.0-(distance/radius).powi(2)).max(0.0).powi(3)
}

/// Repeatable scalar noise used while constructing cached effects.
pub(crate) fn seed(index: usize, salt: u32) -> f32 {
    let mut x = (index as u32).wrapping_mul(0x9e37_79b9) ^ salt.wrapping_mul(0x85eb_ca6b);
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^= x >> 16;
    (x >> 8) as f32 / 16_777_216.0
}

/// Accumulates active animation time from host-supplied monotonic timestamps.
#[derive(Debug, Default)]
pub struct MotionClock {
    elapsed: Duration,
    last_running: Option<Duration>,
}

impl MotionClock {
    /// Settles the preceding active interval and returns total active seconds.
    /// A backwards timestamp during a run leaves its anchor unchanged.
    pub fn advance(&mut self, now: Duration, running: bool) -> f64 {
        if let Some(last) = self.last_running {
            self.elapsed = self.elapsed.saturating_add(now.saturating_sub(last));
        }
        self.last_running = if running {
            Some(self.last_running.map_or(now, |last| last.max(now)))
        } else {
            None
        };
        self.elapsed.as_secs_f64()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seconds(value: u64) -> Duration {
        Duration::from_secs(value)
    }

    #[test]
    fn advances_and_freezes_across_hidden_interval() {
        let mut clock = MotionClock::default();
        assert_eq!(clock.advance(seconds(10), true), 0.0);
        assert_eq!(clock.advance(seconds(11), true), 1.0);
        assert_eq!(clock.advance(seconds(12), true), 2.0);
        assert_eq!(clock.advance(seconds(13), false), 3.0);
        assert_eq!(clock.advance(seconds(100), false), 3.0);
        assert_eq!(clock.advance(seconds(200), true), 3.0);
        assert_eq!(clock.advance(seconds(201), true), 4.0);
    }

    #[test]
    fn toggles_and_backwards_running_timestamps_do_not_double_count() {
        let mut clock = MotionClock::default();
        assert_eq!(clock.advance(seconds(10), true), 0.0);
        assert_eq!(clock.advance(seconds(12), true), 2.0);
        assert_eq!(clock.advance(seconds(11), true), 2.0);
        assert_eq!(clock.advance(seconds(12), true), 2.0);
        assert_eq!(clock.advance(seconds(13), false), 3.0);
        assert_eq!(clock.advance(seconds(13), true), 3.0);
        assert_eq!(clock.advance(seconds(13), false), 3.0);
        assert_eq!(clock.advance(seconds(20), true), 3.0);
        assert_eq!(clock.advance(seconds(22), false), 5.0);
    }

    #[test]
    fn accumulated_duration_saturates() {
        let mut clock = MotionClock::default();
        clock.advance(Duration::ZERO, true);
        clock.advance(Duration::MAX, false);
        clock.advance(Duration::ZERO, true);
        clock.advance(seconds(1), true);
        assert_eq!(clock.elapsed, Duration::MAX);
    }
}
