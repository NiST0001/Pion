//! Host-clock scrolling. No event loop, platform inertia, or presentation ownership.
#[derive(Clone, Debug)]
pub struct SmoothScroll {
    position: f64,
    target: f64,
    velocity: f64,
    min: f64,
    max: f64,
}
impl Default for SmoothScroll { fn default() -> Self { Self::new(0.0) } }
impl SmoothScroll {
    pub fn new(position: f64) -> Self {
        let position = if position.is_finite() { position } else { 0.0 };
        Self { position, target: position, velocity: 0.0, min: f64::MIN, max: f64::MAX }
    }
    pub fn position(&self) -> f64 { self.position }
    pub fn target(&self) -> f64 { self.target }
    /// A changed extent retires old momentum; identical layout keeps it.
    /// Returns whether clamping changed the displayed position.
    pub fn set_bounds(&mut self, min: f64, max: f64) -> bool {
        if !min.is_finite() || !max.is_finite() || min > max || (min == self.min && max == self.max) { return false; }
        self.min = min; self.max = max;
        self.jump_to(self.position)
    }
    /// The same visible content moved to a new scroll origin. Keep the
    /// remaining travel and velocity, including during a reversal.
    pub fn rebase(&mut self, position: f64, min: f64, max: f64) {
        let remaining = self.target - self.position;
        self.min = min;
        self.max = max;
        self.position = position.clamp(min, max);
        self.target = (self.position + remaining).clamp(min, max);
        if self.position == self.target { self.velocity = 0.; }
    }
    pub fn jump_to(&mut self, position: f64) -> bool {
        if !position.is_finite() { return false; }
        let position = position.clamp(self.min, self.max);
        let moved = self.position != position;
        self.position = position; self.target = position; self.velocity = 0.0;
        moved
    }
    pub fn cancel(&mut self) -> bool {
        let active = self.is_animating();
        self.target = self.position; self.velocity = 0.0; active
    }
    /// Returns whether the packet changed the position or pending motion.
    pub fn scroll_by(&mut self, delta: f64, precise: bool) -> bool {
        if !delta.is_finite() || delta == 0.0 { return false; }
        if precise {
            let next = self.position + delta;
            if !next.is_finite() { return false; }
            return self.cancel() | self.jump_to(next);
        }
        let reversed = (self.target - self.position) * delta < 0.0;
        if reversed { self.cancel(); }
        let next = (self.target + delta).clamp(self.min, self.max);
        let changed = next != self.target;
        self.target = next; changed || reversed
    }
    pub fn is_animating(&self) -> bool { self.position != self.target || self.velocity != 0.0 }
    /// Closed-form critical damping; resume gaps never become a large leap.
    pub fn advance(&mut self, dt_seconds: f64, animate: bool) -> bool {
        if !animate { return self.jump_to(self.target); }
        if !dt_seconds.is_finite() || dt_seconds <= 0.0 || !self.is_animating() { return false; }
        let dt = dt_seconds.min(0.1);
        let old = self.position;
        let displacement = old - self.target;
        let c = self.velocity + 24.0 * displacement;
        let decay = (-24.0 * dt).exp();
        let next = self.target + (displacement + c * dt) * decay;
        let velocity = (self.velocity - 24.0 * c * dt) * decay;
        if !next.is_finite() || !velocity.is_finite() || (next - self.target) * displacement < 0.0 {
            self.jump_to(self.target);
        } else {
            self.position = next.clamp(self.min, self.max);
            self.velocity = velocity;
            if self.position == self.target || ((self.position - self.target).abs() <= 0.05 && self.velocity.abs() <= 0.5) { self.jump_to(self.target); }
        }
        self.position != old
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wheel_settles_without_overshoot_and_precise_is_direct() {
        let mut s = SmoothScroll::default(); s.set_bounds(0.0, 200.0);
        s.scroll_by(120.0, false); assert_eq!(s.position(), 0.0);
        for _ in 0..100 { let old = s.position(); s.advance(1.0/60.0, true); assert!(s.position() >= old && s.position() <= 120.0); }
        assert_eq!(s.position(), 120.0); assert!(!s.is_animating());
        s.scroll_by(-20.0, true); assert_eq!(s.position(), 100.0); assert!(!s.is_animating());
        s.scroll_by(500.0, false); s.advance(0.0, false); assert_eq!(s.position(), 200.0);
    }
    #[test]
    fn reversal_external_position_and_extent_retire_old_targets() {
        let mut s = SmoothScroll::default(); s.set_bounds(-200.0, 0.0);
        s.scroll_by(-150.0, false); s.advance(0.02, true); let p = s.position();
        s.scroll_by(10.0, false); assert_eq!(s.target(), (p+10.0).min(0.0));
        s.advance(0.02, true); assert!(s.position() >= p);
        s.jump_to(-30.0); assert!(!s.is_animating());
        s.scroll_by(-70.0, false); s.set_bounds(-200.0, 0.0); assert!(s.is_animating());
        s.set_bounds(-20.0, 0.0); assert_eq!(s.position(), -20.0); assert!(!s.is_animating());
    }
    #[test]
    fn burst_accumulates_before_first_frame_and_new_extent_discards_the_burst() {
        let mut s = SmoothScroll::default();
        s.set_bounds(0.0, 200.0);
        for _ in 0..3 { assert!(s.scroll_by(20.0, false)); }
        assert_eq!((s.position(), s.target()), (0.0, 60.0));
        assert!(s.advance(0.016, true));
        let displayed = s.position();
        assert!(!s.set_bounds(0.0, 100.0));
        assert_eq!((s.position(), s.target()), (displayed, displayed));
        assert!(!s.advance(0.016, true));
    }
    #[test]
    fn opposing_packet_at_the_display_bound_retires_unpresented_motion() {
        for precise in [false, true] {
            let mut s = SmoothScroll::default();
            s.set_bounds(0.0, 100.0);
            assert!(s.scroll_by(40.0, false));
            assert!(s.scroll_by(-20.0, precise));
            assert_eq!(s.position(), 0.0);
            assert!(!s.is_animating());
        }
    }
    #[test]
    fn invalid_values_and_time_do_not_poison_state() {
        let mut s = SmoothScroll::default(); s.set_bounds(0.0, 100.0); s.scroll_by(80.0, false);
        for v in [f64::NAN, f64::INFINITY, -1.0, 0.0] { assert!(!s.advance(v, true)); }
        assert!(!s.scroll_by(f64::NAN, false)); assert!(!s.set_bounds(5.0, 2.0));
        assert!(!s.jump_to(f64::INFINITY)); assert_eq!(s.target(), 80.0);
        s.advance(100.0, true); assert!(s.position() > 0.0 && s.position() < 80.0);
        s.cancel(); assert!(!s.is_animating());
    }
}
