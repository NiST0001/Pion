//! Host-driven, bounded animation mathematics. Times are in seconds.

use std::f32::consts::FRAC_PI_2;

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

/// Selected glyphs, fills and lights share the same reversible brightness curve.
#[derive(Default)]
pub struct SelectionFade {
    selected: bool,
    displayed: f32,
    curve: ScalarTransition,
}

impl SelectionFade {
    pub fn displayed(&self) -> f32 { self.displayed }

    pub fn advance(&mut self, now: f64, selected: bool, immediate: bool) -> (f32, bool) {
        let target = if selected { 1. } else { 0. };
        if immediate {
            self.curve = ScalarTransition::new(target);
        } else if self.selected != selected {
            // Start at the last rendered amount, even if the next frame is late.
            self.curve = ScalarTransition::new(self.displayed);
            self.curve.retarget(now, target, if selected { 0.160 } else { 0.220 });
        }
        self.selected = selected;
        self.displayed = self.curve.sample(now);
        (self.displayed, self.curve.active(now))
    }
}

/// A fold pose advanced only by the frame time admitted by its host.
#[derive(Clone, Debug, Default)]
pub struct Disclosure {
    /// The requested open state.
    pub open: bool,
    /// The displayed fraction, from closed (0) to open (1).
    pub amount: f32,
    curve: ScalarTransition,
    elapsed: f64,
}

impl Disclosure {
    pub fn new(open: bool) -> Self {
        let amount = Self::target(open);
        Self { open, amount, curve: ScalarTransition::new(amount), elapsed: 0.0 }
    }

    fn target(open: bool) -> f32 {
        if open { 1.0 } else { 0.0 }
    }

    pub fn set_open(&mut self, open: bool, immediate: bool) {
        if immediate {
            *self = Self::new(open);
        } else if open != self.open {
            self.open = open;
            self.elapsed = 0.0;
            // Rebase on the displayed pose; shorter trips settle sooner.
            self.curve = ScalarTransition::new(self.amount);
            let target = Self::target(open);
            let travel = f64::from((target - self.amount).abs()).sqrt();
            let full_duration = if open { 0.135 } else { 0.085 };
            self.curve.retarget(0.0, target, travel * full_duration);
        }
    }

    pub fn toggle(&mut self, immediate: bool) {
        self.set_open(!self.open, immediate);
    }

    pub fn moving(&self) -> bool {
        self.amount != Self::target(self.open)
    }

    /// Spend the supplied presentation time, in seconds, and report a pose change.
    pub fn advance(&mut self, dt: f64, immediate: bool) -> bool {
        let before = self.amount;
        if immediate {
            self.set_open(self.open, true);
        } else if self.moving() && dt.is_finite() && dt > 0.0 {
            self.elapsed += dt;
            self.amount = self.curve.sample(self.elapsed);
        }
        self.amount != before
    }
}

/// Values shared by a button's glass geometry and icon.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ButtonFrame {
    pub scale: [f32; 2],
    pub rotation: f32,
    /// Whether another host frame is useful under the supplied preferences.
    pub active: bool,
}

#[derive(Clone, Debug, Default)]
pub struct ButtonMotion {
    hover_scale: ScalarTransition,
    hover_rotation: ScalarTransition,
    hovered: bool,
    selecting: bool,
    returning_home: bool,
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
        if self.returning_home && !self.hover_rotation.active(now) { self.returning_home=false; }
        if self.selecting || self.returning_home || self.hovered == hovered { return; }
        self.hovered = hovered;
        self.hover_scale.retarget(now, if hovered { 1.0 } else { 0.0 }, 0.16);
        self.hover_rotation.retarget(now, if hovered { 1.0 } else { 0.0 }, 0.22);
    }

    pub fn selection_started(&mut self, now: f64) {
        let now = self.time(now);
        if self.selecting { return; }
        self.selecting = true;
        self.returning_home = false;
        self.hovered = false;
        self.hover_scale.retarget(now, 0.0, 0.16);
        self.hover_rotation.retarget(now, 2.0, 0.22);
    }

    pub fn selection_finished(&mut self, now: f64) {
        let now = self.time(now);
        if !self.selecting { return; }
        self.selecting = false;
        self.returning_home = true;
        self.hover_rotation.retarget(now, 0.0, 0.22);
    }

    pub fn selecting(&self) -> bool { self.selecting }

    pub fn sample(&mut self, now: f64, reduced_motion: bool, forced_colors: bool) -> ButtonFrame {
        let now = self.time(now);
        let hover = self.hover_scale.sample(now).clamp(0.0, 1.0);
        let rotation = self.hover_rotation.sample(now).clamp(0.0, 2.0);
        if self.returning_home && !self.hover_rotation.active(now) { self.returning_home=false; }
        if reduced_motion || forced_colors {
            self.returning_home=false;
            self.hover_scale = ScalarTransition::new(if self.hovered { 1.0 } else { 0.0 });
            self.hover_rotation=ScalarTransition::new(if self.selecting {2.0} else if self.hovered {1.0} else {0.0});
            return ButtonFrame {
                scale: [1.0, 1.0],
                rotation: if self.selecting { 2.0 * FRAC_PI_2 } else if self.hovered { FRAC_PI_2 } else { 0.0 },
                active: false,
            };
        }
        let scale = 1.0 + 0.045 * hover;
        ButtonFrame {
            scale: [scale; 2],
            rotation: FRAC_PI_2 * rotation,
            active: self.hover_scale.active(now) || self.hover_rotation.active(now),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hover_is_isotropic_and_retarget_settles() {
        let mut m = ButtonMotion::default();
        assert!(!m.sample(0.0, false, false).active);
        m.set_hovered(0.0, true);
        let moving = m.sample(0.08, false, false);
        assert_eq!(moving.scale[0], moving.scale[1]);
        assert!(moving.active);
        m.set_hovered(0.1, true);
        let f = m.sample(0.23, false, false);
        assert_eq!(f.scale, [1.045; 2]);
        assert!((f.rotation - FRAC_PI_2).abs() < 1e-5);
        assert!(!f.active);
        m.set_hovered(0.8, false);
        assert_eq!(m.sample(1.1, false, false).rotation, 0.0);
    }

    #[test]
    fn selection_and_preferences_follow_real_events() {
        let mut m = ButtonMotion::default();
        m.selection_started(1.0);
        assert!(m.sample(1.1, false, false).active);
        let f = m.sample(100.0, false, false);
        assert!(m.selecting() && !f.active);
        assert_eq!(f.scale, [1.0; 2]);
        assert_eq!(f.rotation, 2.0 * FRAC_PI_2);
        assert_eq!(m.sample(1000.0, false, false), f);
        assert!(!m.sample(100.0, true, false).active);
        assert!(!m.sample(100.0, false, true).active);
        m.selection_finished(1000.0);
        assert!(!m.selecting());
        let returned = m.sample(1000.3, false, false);
        assert_eq!(returned.rotation, 0.0);
        assert!(!returned.active);
    }

    #[test]
    fn picker_priority_repeat_and_return_ignore_picker_hover() {
        for _outcome in ["selected", "cancelled"] {
            let mut m = ButtonMotion::default();
            m.set_hovered(0.0, true);
            m.sample(0.3, false, false);
            m.selection_started(0.3);
            m.set_hovered(0.35, true);
            m.selection_started(0.4);
            assert_eq!(m.sample(0.53, false, false).rotation, 2.0 * FRAC_PI_2);
            assert_eq!(m.sample(100.0, false, false).rotation, 2.0 * FRAC_PI_2);
            assert_eq!(m.sample(100.0, true, false).rotation, 2.0 * FRAC_PI_2);
            assert_eq!(m.sample(100.0, false, true).rotation, 2.0 * FRAC_PI_2);
            m.selection_finished(100.0);
            assert_eq!(m.sample(100.0, true, false).rotation, 0.0);
            assert_eq!(m.sample(100.3, false, false).rotation, 0.0);
            m.set_hovered(100.4, true);
            assert_eq!(m.sample(100.7, false, false).rotation, FRAC_PI_2);
        }
    }

    #[test]
    fn picker_return_reaches_home_before_accepting_a_new_hover() {
        let mut motion=ButtonMotion::default();
        motion.selection_started(0.0);
        assert_eq!(motion.sample(1.0,false,false).rotation,2.0*FRAC_PI_2);
        motion.selection_finished(1.0);
        motion.set_hovered(1.01,true);
        motion.set_hovered(1.1,true);
        assert_eq!(motion.sample(1.23,false,false).rotation,0.0);
        motion.set_hovered(1.24,true);
        assert_eq!(motion.sample(1.5,false,false).rotation,FRAC_PI_2);
    }

    #[test]
    fn disclosure_uses_short_asymmetric_travel_and_reverses_from_the_displayed_pose() {
        let mut fold = Disclosure::default();
        assert!(!fold.open && !fold.moving());
        fold.toggle(false);
        fold.toggle(false);
        assert!(!fold.open && !fold.moving());
        fold.toggle(false);
        assert!(fold.advance(0.0675, false));
        assert_eq!(fold.amount, 0.5);
        fold.set_open(true, false);
        assert!(fold.advance(0.0665, false) && fold.moving());
        assert!(fold.advance(0.001, false) && !fold.moving());
        assert_eq!(fold.amount, 1.0);

        fold.toggle(false);
        assert!(fold.advance(0.0425, false));
        assert_eq!(fold.amount, 0.5);
        fold.toggle(false);
        assert_eq!(fold.amount, 0.5);
        assert!(fold.advance(0.096, false) && !fold.moving());
        assert_eq!(fold.amount, 1.0);

        fold.toggle(false);
        assert!(fold.advance(0.084, false) && fold.moving());
        assert!(fold.advance(0.001, false) && !fold.moving());
        assert_eq!(fold.amount, 0.0);
    }

    #[test]
    fn disclosure_ignores_invalid_deltas_and_honors_immediate_reapply() {
        let mut fold = Disclosure::new(true);
        fold.toggle(false);
        for dt in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert!(!fold.advance(dt, false));
            assert_eq!(fold.amount, 1.0);
        }
        assert!(fold.advance(0.0, true));
        assert_eq!(fold.amount, 0.0);
        assert!(!fold.advance(0.0, true));
        fold.set_open(true, false);
        fold.set_open(true, true);
        assert!(fold.open && !fold.moving());
        assert_eq!(fold.amount, 1.0);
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
