//! Numeric ranges for active F12 sliders and their authored values.
use crate::panel::Control;
use pion_ui::ValueRange;

pub(crate) const GLASS_DISPERSION: ValueRange = ValueRange { min: 0.0, max: 1.0, step: 0.01 };

pub(crate) fn slider_range(control: Control) -> Option<ValueRange> {
    use Control::*;
    let (min, max, step) = match control {
        UiBrightness | GlassBrightness => (0.0, 4.0, 0.05),
        MotionSpeed => (0.0, 3.0, 0.05),
        AaStrength => (0.0, 1.0, 0.05),
        AaThreshold => (0.01, 0.25, 0.005),
        AaRadius => (0.5, 2.0, 0.1),
        EdgeWidth => (0.004, 0.070, 0.001),
        GlassRed | GlassGreen | GlassBlue | UiRed | UiGreen | UiBlue => (0.0, 1.0, 1.0 / 255.0),
        Opacity => (0.0, 1.0, 0.01),
        Sharpen => (0.0, 10.0, 0.05),
        ReflectionStrength => (0.0, 4.0, 0.01),
        ReflectionRoughness => (0.0, 0.35, 0.01),
        BackgroundBlur => (0.0, 1.0, 0.01),
        GlassDispersion => return Some(GLASS_DISPERSION),
        Exposure => (-6.0, 6.0, 0.1),
        _ => return None,
    };
    Some(ValueRange { min, max, step })
}

/// Authored values use inclusive bounds.
pub(crate) fn accepts_continuous(control: Control, value: f32) -> bool {
    slider_range(control).is_some_and(|range| (range.min..=range.max).contains(&value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authored_values_preserve_non_step_values() {
        assert!(accepts_continuous(Control::AaThreshold, 0.0625));
        assert!(!accepts_continuous(Control::AaThreshold, f32::NAN));
    }
}
