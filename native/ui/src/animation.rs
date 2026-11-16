//! Host-driven, bounded animation mathematics. Times are in seconds.

use std::f32::consts::{FRAC_PI_2, TAU};

/// A smooth scalar transition which can be retargeted without a discontinuity.
#[derive(Clone, Debug)]
pub struct ScalarTransition {
    from: f32,
    target: f32,
    start: f64,
    duration: f64,
    last_time: f64,
}

impl ScalarTransition {
    pub fn new(value: f32) -> Self {
        let value = if value.is_finite() { value } else { 0.0 };
        Self { from: value, target: value, start: 0.0, duration: 0.0, last_time: 0.0 }
    }

    fn time(&mut self, now: f64) -> f64 {
        if now.is_finite() && now > self.last_time {
            self.last_time = now;
        }
        self.last_time
    }

    fn value_at(&self, now: f64) -> f32 {
        if self.duration <= 0.0 {
            return self.target;
        }
        let t = ((now - self.start) / self.duration).clamp(0.0, 1.0) as f32;
        let eased = t * t * (3.0 - 2.0 * t);
        // f64 interpolation avoids overflow for finite f32 endpoints.
        (self.from as f64 + (self.target as f64 - self.from as f64) * eased as f64) as f32
    }

    pub fn sample(&mut self, now: f64) -> f32 {
        let now = self.time(now);
        self.value_at(now)
    }

    pub fn retarget(&mut self, now: f64, target: f32, duration: f64) {
        let now = self.time(now);
        if !target.is_finite() || target == self.target {
            return;
        }
        self.from = self.value_at(now);
        self.target = target;
        self.start = now;
        self.duration = if duration.is_finite() { duration.max(0.0) } else { 0.0 };
    }

    pub fn active(&mut self, now: f64) -> bool {
        let now = self.time(now);
        self.from != self.target && self.duration > 0.0 && now - self.start < self.duration
    }
}

impl Default for ScalarTransition {
    fn default() -> Self { Self::new(0.0) }
}

/// Values shared by a button's glass geometry, icon and contour glow.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ButtonFrame {
    pub scale: [f32; 2],
    pub rotation: f32,
    pub emission: f32,
    /// Whether another host frame is useful under the supplied preferences.
    pub active: bool,
}

#[derive(Clone, Debug, Default)]
pub struct ButtonMotion {
    hover_scale: ScalarTransition,
    hover_rotation: ScalarTransition,
    selection: ScalarTransition,
    pressure: ScalarTransition,
    pressed: bool,
    hovered: bool,
    selecting: bool,
    click_start: Option<f64>,
    last_time: f64,
}

impl ButtonMotion {
    fn time(&mut self, now: f64) -> f64 {
        if now.is_finite() && now > self.last_time {
            self.last_time = now;
        }
        self.last_time
    }

    pub fn set_hovered(&mut self, now: f64, hovered: bool) {
        let now = self.time(now);
        if self.hovered == hovered { return; }
        self.hovered = hovered;
        self.hover_scale.retarget(now, if hovered { 1.0 } else { 0.0 }, 0.16);
        self.hover_rotation.retarget(now, if hovered { 1.0 } else { 0.0 }, 0.22);
    }

    pub fn press(&mut self, now: f64) {
        let now = self.time(now);
        if self.pressed { return; }
        self.pressed = true;
        self.pressure.retarget(now, 1.0, 0.045);
    }

    pub fn release(&mut self, now: f64) {
        let now = self.time(now);
        if !self.pressed { return; }
        self.pressed = false;
        self.pressure.retarget(now, 0.0, 0.19);
    }

    pub fn cancel_press(&mut self, now: f64) {
        self.time(now);
        self.pressed = false;
        self.pressure = ScalarTransition::default();
        self.click_start = None;
    }

    pub fn click(&mut self, now: f64) {
        let now = self.time(now);
        self.release(now);
        self.click_start = Some(now);
    }

    pub fn selection_started(&mut self, now: f64) {
        let now = self.time(now);
        if self.selecting { return; }
        self.selecting = true;
        self.selection.retarget(now, 1.0, 0.12);
    }

    pub fn selection_finished(&mut self, now: f64) {
        let now = self.time(now);
        if !self.selecting { return; }
        self.selecting = false;
        self.selection.retarget(now, 0.0, 0.20);
    }

    pub fn selecting(&self) -> bool { self.selecting }

    pub fn sample(&mut self, now: f64, reduced_motion: bool, forced_colors: bool) -> ButtonFrame {
        let now = self.time(now);
        let hover = self.hover_scale.sample(now).clamp(0.0, 1.0);
        let rotation = self.hover_rotation.sample(now).clamp(0.0, 1.0);
        let selection = self.selection.sample(now).clamp(0.0, 1.0);
        let pressure = self.pressure.sample(now).clamp(0.0, 1.0);
        let age = self.click_start.map(|start| (now - start).max(0.0));
        if age.is_some_and(|age| age >= 0.36) { self.click_start = None; }
        if reduced_motion || forced_colors {
            return ButtonFrame {
                scale: [1.0, 1.0],
                rotation: if self.hovered { FRAC_PI_2 } else { 0.0 },
                emission: if !forced_colors && self.selecting { 1.8 } else { 0.0 },
                active: false,
            };
        }
        // Even a quick click or keyboard activation has a visible compressed
        // first frame, followed by a short hold and a smooth return.
        let click_pressure = age.filter(|age| *age < 0.30).map(|age| {
            let t = ((age - 0.08) / 0.22).clamp(0.0, 1.0) as f32;
            1.0 - t * t * (3.0 - 2.0 * t)
        }).unwrap_or(0.0);
        let squash = pressure.max(click_pressure);
        let click_glow = age.filter(|age| *age < 0.36)
            .map(|age| (1.0 - age as f32 / 0.36).powi(2)).unwrap_or(0.0);
        // Bounded low-amplitude multi-frequency shimmer, driven only by host time.
        let phase = (now % 1000.0) as f32;
        let jitter = 1.0 + 0.015 * (phase * TAU * 13.0).sin()
            + 0.015 * (phase * TAU * 19.0).sin();
        let scale = 1.0 + 0.045 * hover;
        ButtonFrame {
            scale: [scale * (1.0 + 0.06 * squash), scale * (1.0 - 0.18 * squash)],
            rotation: FRAC_PI_2 * rotation,
            emission: 1.8 * selection * jitter + 0.45 * click_glow * (1.0 - selection),
            active: self.selecting || self.click_start.is_some() || self.pressure.active(now)
                || self.hover_scale.active(now) || self.hover_rotation.active(now)
                || self.selection.active(now),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hover_click_and_retarget_settle() {
        let mut m = ButtonMotion::default();
        assert!(!m.sample(0.0, false, false).active);
        m.set_hovered(0.0, true);
        m.set_hovered(0.1, true);
        let f = m.sample(0.23, false, false);
        assert!((f.scale[0] - 1.045).abs() < 1e-5);
        assert!((f.rotation - FRAC_PI_2).abs() < 1e-5);
        m.click(0.3);
        let f = m.sample(0.43, false, false);
        assert!(f.scale[1] < 1.0 && f.emission > 0.0);
        assert!(!m.sample(0.8, false, false).active);
        m.set_hovered(0.8, false);
        assert_eq!(m.sample(1.1, false, false).rotation, 0.0);
    }

    #[test]
    fn selection_and_preferences_follow_real_events() {
        let mut m = ButtonMotion::default();
        m.selection_started(1.0);
        let f = m.sample(100.0, false, false);
        assert!(m.selecting() && f.active && (1.746..=1.854).contains(&f.emission));
        assert_eq!(m.sample(100.0, true, false).emission, 1.8);
        assert_eq!(m.sample(100.0, false, true).emission, 0.0);
        m.selection_finished(100.0);
        assert!(m.sample(100.1, false, false).emission > 0.0);
        assert!(!m.sample(100.3, false, false).active);
    }

    #[test]
    fn pointer_press_holds_and_fast_activation_starts_compressed() {
        let mut m = ButtonMotion::default();
        m.press(0.0);
        let held = m.sample(0.1, false, false);
        assert_eq!(held.scale, [1.06, 0.82]);
        assert_eq!(m.sample(1.0, false, false).scale, held.scale);
        m.release(1.0);
        m.release(1.1); // Repeated release does not restart the return.
        assert_eq!(m.sample(1.2, false, false).scale, [1.0, 1.0]);
        m.click(2.0);
        assert_eq!(m.sample(2.0, false, false).scale, held.scale);
        assert_eq!(m.sample(2.07, false, false).scale, held.scale);
        assert_eq!(m.sample(2.4, false, false).scale, [1.0, 1.0]);
        m.press(3.0);
        m.cancel_press(3.1);
        assert_eq!(m.sample(3.1, false, false).scale, [1.0, 1.0]);
        m.click(4.0);
        assert_eq!(m.sample(4.0, true, false).scale, [1.0, 1.0]);
        assert_eq!(m.sample(4.0, false, true).emission, 0.0);
    }

    #[test]
    fn transitions_ignore_backward_and_nonfinite_time() {
        let mut t = ScalarTransition::new(0.0);
        t.retarget(2.0, 1.0, 1.0);
        let middle = t.sample(2.5);
        assert_eq!(middle, t.sample(1.0));
        assert_eq!(middle, t.sample(f64::NAN));
        t.retarget(2.5, 0.0, 1.0);
        assert_eq!(middle, t.sample(2.5));
        assert_eq!(t.sample(3.5), 0.0);
    }
}
