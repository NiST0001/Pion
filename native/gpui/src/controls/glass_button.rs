//! Shared host-clock adapter for a layout-bound glass button.
use std::time::Instant;
use gpui::{Bounds, Pixels, point, size};
use pion_ui::{animation::{ButtonFrame, ButtonMotion}, effects::motion::MotionClock};

/// One prepaint snapshot shared by foreground icons, glass and emission.
#[derive(Clone, Copy, Debug)]
pub struct ButtonGeometry {
    pub glass: Bounds<Pixels>,
    pub icon: Bounds<Pixels>,
    pub frame: ButtonFrame,
}
impl ButtonGeometry {
    pub fn new(anchor: Bounds<Pixels>, icon_size: Pixels, frame: ButtonFrame) -> Self {
        let center = point(anchor.origin.x + anchor.size.width * 0.5, anchor.origin.y + anchor.size.height * 0.5);
        let width = anchor.size.width * frame.scale[0];
        let height = anchor.size.height * frame.scale[1];
        Self {
            glass: Bounds { origin: point(center.x - width * 0.5, center.y - height * 0.5), size: size(width, height) },
            icon: Bounds { origin: point(center.x - icon_size * 0.5, center.y - icon_size * 0.5), size: size(icon_size, icon_size) },
            frame,
        }
    }
}

pub struct GlassButtonState {
    pub geometry: Option<ButtonGeometry>,
    pub frame: ButtonFrame,
    motion: ButtonMotion,
    clock: MotionClock,
    started: Instant,
    running: bool,
}
impl Default for GlassButtonState {
    fn default() -> Self {
        let mut motion = ButtonMotion::default();
        Self { geometry: None, frame: motion.sample(0.0, false, false), motion,
            clock: MotionClock::default(), started: Instant::now(), running: false }
    }
}
impl GlassButtonState {
    fn time(&mut self) -> f64 { self.clock.advance(self.started.elapsed(), self.running) }
    pub fn advance(&mut self, visible: bool, active: bool, pending: bool, unknown: bool, reduced: bool, forced: bool) {
        self.running = visible && (active || pending) && !unknown && !reduced && !forced;
        let now = self.time();
        if !visible || (!active && !pending) || unknown || reduced || forced { self.motion.cancel_press(now); }
        self.frame = self.motion.sample(now, reduced, forced);
    }
    pub fn hover(&mut self, hovered: bool) {
        let now = self.time(); self.motion.set_hovered(now, hovered);
    }
    pub fn press(&mut self) { let now = self.time(); self.motion.press(now); }
    pub fn release(&mut self) { let now = self.time(); self.motion.release(now); }
    pub fn cancel_press(&mut self) { let now = self.time(); self.motion.cancel_press(now); }
    pub fn selection_started(&mut self) {
        let now = self.time();
        self.motion.click(now);
        self.motion.selection_started(now);
        self.motion.set_hovered(now, false);
    }
    pub fn selection_finished(&mut self) {
        let now = self.time(); self.motion.selection_finished(now);
    }
    pub fn needs_frame(&self) -> bool { self.running && self.frame.active }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn icon_and_glass_keep_the_measured_slot_center_through_every_pose() {
        use gpui::px;
        for (x, y, side) in [(31.25, 47.75, 57.0), (1200.375, 700.125, 61.5)] {
            let anchor = Bounds { origin: point(px(x), px(y)), size: size(px(side), px(side)) };
            for (scale, rotation) in [([1.0, 1.0], 0.0), ([1.045, 1.045], 0.43), ([1.025, 0.93], 1.57)] {
                let frame = ButtonFrame { scale, rotation, emission: 1.8, active: true };
                let geometry = ButtonGeometry::new(anchor, px(36.0), frame);
                for bounds in [geometry.glass, geometry.icon] {
                    assert!((f32::from(bounds.origin.x + bounds.size.width * 0.5) - (x + side * 0.5)).abs() < 0.0002);
                    assert!((f32::from(bounds.origin.y + bounds.size.height * 0.5) - (y + side * 0.5)).abs() < 0.0002);
                }
                assert_eq!(geometry.frame, frame);
                assert_eq!(anchor.size, size(px(side), px(side)), "the interaction slot stays fixed");
            }
        }
    }

    #[test]
    fn picker_activity_and_preferences_bound_the_host_clock() {
        let mut button = GlassButtonState::default();
        button.advance(true, true, false, false, false, false);
        button.selection_started();
        button.advance(true, false, true, false, false, false);
        assert!(button.needs_frame(), "the visible chooser's parent can shimmer while inactive");
        button.advance(false, false, true, false, false, false);
        assert!(!button.needs_frame());
        button.advance(true, true, false, true, false, false);
        assert!(!button.needs_frame(), "an unknown result retains state without a busy animation loop");
        button.advance(true, false, true, false, true, false);
        assert_eq!(button.frame.emission, 1.8);
        assert!(!button.needs_frame());
        button.advance(true, false, true, false, false, true);
        assert_eq!(button.frame.emission, 0.0);
        assert!(!button.needs_frame());
    }
}
