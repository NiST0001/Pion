//! Background-only host: retained geometry, monotonic time and window-scoped frames.

use std::{ffi::OsStr, sync::Arc, time::Instant};
use gpui::{Context, IntoElement, Render, Subscription, Window};
use pion_ui::{BackgroundScene, effects::{motion::MotionClock, tidal::{Palette, TidalPreset}}};

pub const BACKGROUND_RGB: u32 = 0x101d25;

/// Explicit development preferences; no OS probing or persisted settings.
#[derive(Clone, Copy, Debug, Default)]
pub struct Preferences {
    pub reduced_motion: bool,
    pub forced_colors: bool,
    pub diagnostics: bool,
}
impl Preferences {
    pub fn from_env() -> Result<Self, String> {
        let flag = |name| development_flag(std::env::var_os(name).as_deref())
            .ok_or_else(|| format!("{name} must be 0 or 1 when provided"));
        Ok(Self {
            reduced_motion: flag("PION_NATIVE_REDUCED_MOTION")?,
            forced_colors: flag("PION_NATIVE_FORCED_COLORS")?,
            diagnostics: flag("PION_NATIVE_BACKGROUND_DIAGNOSTICS")?,
        })
    }
}
fn development_flag(value: Option<&OsStr>) -> Option<bool> {
    match value {
        None => Some(false),
        Some(value) if value == "0" => Some(false),
        Some(value) if value == "1" => Some(true),
        _ => None,
    }
}

pub struct Background {
    scene: Arc<BackgroundScene>,
    clock: MotionClock,
    origin: Instant,
    preferences: Preferences,
    _visibility: Subscription,
    cadence: Option<crate::gpu_diagnostics::FrameCadence>,
}
impl Background {
    pub fn new(window: &mut Window, cx: &mut Context<Self>, preferences: Preferences) -> Self {
        let visibility = cx.observe_window_visibility(window, |this, visibility, _, cx| {
            let running = visibility.is_visible() && !cx.reduce_motion() && !this.preferences.forced_colors;
            this.clock.advance(this.origin.elapsed(), running);
            if let Some(cadence) = &mut this.cadence { if !running { cadence.pause(); } }
            cx.notify();
        });
        if preferences.diagnostics {
            eprintln!("[pion-native/gpu] window adapter: {:?}", window.gpu_specs());
        }
        Self {
            scene: Arc::new(TidalPreset {
                palette: Palette { background: BACKGROUND_RGB, ..Palette::default() },
            }.build()),
            clock: MotionClock::default(),
            origin: Instant::now(),
            preferences,
            _visibility: visibility,
            cadence: preferences.diagnostics.then(crate::gpu_diagnostics::FrameCadence::default),
        }
    }
}
impl Render for Background {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let running = window.is_visible() && !cx.reduce_motion() && !self.preferences.forced_colors;
        let elapsed = self.clock.advance(self.origin.elapsed(), running);
        if let Some(cadence) = &mut self.cadence { cadence.observe(running, window); }
        if running { window.request_animation_frame(); }
        if self.preferences.forced_colors {
            return pion_ui::background::background(0x000000);
        }
        pion_ui::background::scene_background(self.scene.clone(), elapsed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preferences_are_explicit_boolean_values() {
        assert_eq!(development_flag(None), Some(false));
        assert_eq!(development_flag(Some(OsStr::new("0"))), Some(false));
        assert_eq!(development_flag(Some(OsStr::new("1"))), Some(true));
        for invalid in ["", "true", "yes", " 1", "2"] {
            assert_eq!(development_flag(Some(OsStr::new(invalid))), None);
        }
    }
}
