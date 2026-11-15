//! Color calculations for packed sRGB values.

/// Converts one finite, normalized sRGB channel to linear light.
pub fn srgb_to_linear(value: f32) -> f32 {
    let value = if value.is_finite() { value.clamp(0.0,1.0) } else { 0.0 };
    if value <= 0.04045 { value/12.92 } else { ((value+0.055)/1.055).powf(2.4) }
}
/// Encodes one normalized linear-light channel for drawing.
pub fn linear_to_srgb(value: f32) -> f32 {
    let value = if value.is_finite() { value.clamp(0.0,1.0) } else { 0.0 };
    if value <= 0.0031308 { value*12.92 } else { 1.055*value.powf(1.0/2.4)-0.055 }
}

/// Returns the relative luminance of `0xRRGGBB` after sRGB linearization.
/// Bits above the low 24 are ignored.
pub fn relative_luminance(rgb: u32) -> f32 {
    let red = srgb_to_linear(((rgb >> 16) & 0xff) as f32/255.0);
    let green = srgb_to_linear(((rgb >> 8) & 0xff) as f32/255.0);
    let blue = srgb_to_linear((rgb & 0xff) as f32/255.0);
    0.2126 * red + 0.7152 * green + 0.0722 * blue
}

/// Adjusts saturation around the Rec.709 linear-light gray axis, returning packed sRGB.
/// Finite factors are clamped to 0..=2; non-finite factors leave the color unchanged.
pub fn saturate_rgb(rgb: u32, factor: f32) -> u32 {
    let rgb = rgb & 0x00ff_ffff;
    let factor = if factor.is_finite() { factor.clamp(0.0, 2.0) } else { 1.0 };
    if factor == 1.0 { return rgb; }
    let channels = [16, 8, 0].map(|shift| srgb_to_linear(((rgb >> shift) & 0xff) as f32 / 255.0));
    let y = 0.2126 * channels[0] + 0.7152 * channels[1] + 0.0722 * channels[2];
    let encoded = channels.map(|channel| (linear_to_srgb(y + factor * (channel - y)) * 255.0).round() as u32);
    (encoded[0] << 16) | (encoded[1] << 8) | encoded[2]
}

#[cfg(test)]
mod tests {
    use super::{relative_luminance, saturate_rgb};

    #[test]
    fn srgb_transfer_and_primary_weights() {
        for (color, expected) in [
            (0x000000, 0.0),
            (0xffffff, 1.0),
            (0xff0000, 0.2126),
            (0x00ff00, 0.7152),
            (0x0000ff, 0.0722),
            (0x0a0a0a, 0.00303527),
            (0x808080, 0.2158605),
        ] {
            assert!((relative_luminance(color) - expected).abs() < 0.000001);
        }
        assert_eq!(relative_luminance(0xab123456), relative_luminance(0x123456));
    }

    #[test]
    fn saturation_uses_linear_luminance_and_bounds() {
        assert_eq!(saturate_rgb(0xab123456, 1.0), 0x123456);
        for factor in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!(saturate_rgb(0xab123456, factor), 0x123456);
        }
        assert_eq!(saturate_rgb(0xff0000, 0.0), 0x7f7f7f);
        assert_eq!(saturate_rgb(0xff0000, -3.0), saturate_rgb(0xff0000, 0.0));
        assert_eq!(saturate_rgb(0x8080a0, 3.0), saturate_rgb(0x8080a0, 2.0));
        assert_ne!(saturate_rgb(0x8080a0, 2.0), 0x8080a0);
        for value in 0..=255 {
            let gray = value * 0x010101;
            for factor in [0.0, 0.5, 1.0, 2.0] { assert_eq!(saturate_rgb(gray, factor), gray); }
        }
    }

    #[test]
    fn grayscale_luminance_increases() {
        let mut previous = relative_luminance(0);
        for value in 1..=255 {
            let current = relative_luminance(value * 0x010101);
            assert!(current > previous);
            previous = current;
        }
    }
}
