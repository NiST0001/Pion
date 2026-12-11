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
        BlurQuality => (1.0, 3.0, 1.0),
        GlassDispersion => return Some(GLASS_DISPERSION),
        Exposure => (-6.0, 6.0, 0.1),
        LightExposure | ReflectionExposure => (-50.0, 50.0, 0.1),
        LightAttenuation | ReflectionAttenuation => (-50.0, 50.0, 0.05),
        _ => return None,
    };
    Some(ValueRange { min, max, step })
}

/// Slider endpoints guide pointer operations; stored continuous values remain finite.
pub(crate) fn accepts_continuous(control: Control, value: f32) -> bool {
    value.is_finite() && slider_range(control).is_some() && match control {
        Control::BlurQuality => (1.0..=3.0).contains(&value) && value.fract() == 0.0,
        Control::Exposure | Control::LightExposure | Control::LightAttenuation
            | Control::ReflectionExposure | Control::ReflectionAttenuation => true,
        Control::EdgeWidth | Control::AaThreshold | Control::AaRadius => value > 0.0,
        _ => value >= 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authored_values_preserve_non_step_values() {
        assert!(accepts_continuous(Control::AaThreshold, 0.0625));
        assert!(accepts_continuous(Control::AaThreshold, 0.5));
        assert!(accepts_continuous(Control::ReflectionStrength, 6.0));
        assert!(!accepts_continuous(Control::AaThreshold, f32::NAN));
        assert!(accepts_continuous(Control::LightExposure, -12.0));
        assert!(accepts_continuous(Control::LightAttenuation, 8.0));
        for control in [Control::LightExposure, Control::LightAttenuation,
            Control::ReflectionExposure, Control::ReflectionAttenuation] {
            for value in [-75.0, -50.0, -0.1, 0.0, 50.0, 75.0] {
                assert!(accepts_continuous(control, value));
            }
            for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
                assert!(!accepts_continuous(control, value));
            }
        }
    }
}
