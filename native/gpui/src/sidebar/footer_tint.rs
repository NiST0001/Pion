use pion_raytrace_lab::ui_material::{UI_BLUE, UI_GOLD};
use pion_ui::{animation::ScalarTransition, sidebar::SidebarMode};

const DURATION: f64 = 0.36;

pub(super) struct FooterTint {
    transition: ScalarTransition,
    mix: f32,
    target: f32,
}

impl Default for FooterTint {
    fn default() -> Self {
        Self { transition: ScalarTransition::default(), mix: 0.0, target: 0.0 }
    }
}

impl FooterTint {
    /// Update from the committed chat target on the sidebar's host clock (seconds).
    /// Returns whether the displayed mix changed, including on the settling frame.
    pub(super) fn update(&mut self, now: f64, chat_target: SidebarMode, immediate: bool) -> bool {
        let target = match chat_target {
            SidebarMode::Bots => 0.0,
            SidebarMode::Sessions => 1.0,
            SidebarMode::Settings => self.target,
        };
        let before = self.mix;
        if immediate {
            self.transition = ScalarTransition::new(target);
            self.mix = target;
        } else {
            if target != self.target {
                // Rebase on the last displayed sample, as with other sidebar poses.
                self.transition = ScalarTransition::new(before);
                self.transition.retarget(now, target, DURATION);
            }
            self.mix = self.transition.sample(now).clamp(before.min(target), before.max(target));
        }
        self.target = target;
        self.mix != before
    }

    pub(super) fn color(&self) -> [f32; 3] {
        if self.mix == 0.0 {
            return UI_GOLD;
        }
        if self.mix == 1.0 {
            return UI_BLUE;
        }
        std::array::from_fn(|i| {
            let gold = f64::from(UI_GOLD[i]);
            (gold + (f64::from(UI_BLUE[i]) - gold) * f64::from(self.mix)) as f32
        })
    }

    pub(super) fn moving(&self, now: f64) -> bool {
        self.transition.clone().active(now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use SidebarMode::{Bots, Sessions, Settings};

    #[test]
    fn eases_monotonically_to_exact_linear_palette_endpoint() {
        let mut tint = FooterTint::default();
        assert_eq!(tint.color(), UI_GOLD);
        assert!(!tint.moving(0.0));
        assert!(!tint.update(0.0, Sessions, false));
        assert!(tint.moving(0.0));
        for step in 1..=4 {
            let before = tint.color();
            assert!(tint.update(DURATION * f64::from(step) / 4.0, Settings, false));
            let [r, g, b] = tint.color();
            assert!(r < before[0] && g > before[1] && b > before[2]);
            if step == 1 {
                assert!(tint.mix < 0.25); // Eased progress, shared by all three channels.
            }
        }
        assert_eq!(tint.color(), UI_BLUE);
        assert!(!tint.moving(DURATION));
    }

    #[test]
    fn reverses_from_displayed_color_and_snaps_in_static_mode() {
        let mut tint = FooterTint::default();
        tint.update(0.0, Sessions, false);
        tint.update(0.18, Sessions, false);
        let before = tint.color();
        assert!(!tint.update(0.20, Bots, false));
        assert_eq!(tint.color(), before);
        assert!(tint.update(0.30, Bots, false));
        assert!(tint.color()[0] > before[0]);
        assert!(tint.moving(0.30));
        assert!(tint.update(0.30, Settings, true));
        assert_eq!(tint.color(), UI_GOLD);
        assert!(!tint.moving(0.30));
        assert!(tint.update(0.30, Sessions, true));
        assert_eq!(tint.color(), UI_BLUE);
        assert!(!tint.update(1.0, Settings, false));
        assert!(!tint.moving(1.0));
    }
}
