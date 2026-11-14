//! Color calculations for packed sRGB values.

/// Returns the relative luminance of `0xRRGGBB` after sRGB linearization.
/// Bits above the low 24 are ignored.
pub fn relative_luminance(rgb: u32) -> f32 {
    fn linear(channel: u32) -> f32 {
        let value = channel as f32 / 255.0;
        if value <= 0.04045 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    }

    let red = linear((rgb >> 16) & 0xff);
    let green = linear((rgb >> 8) & 0xff);
    let blue = linear(rgb & 0xff);
    0.2126 * red + 0.7152 * green + 0.0722 * blue
}

#[cfg(test)]
mod tests {
    use super::relative_luminance;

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
    fn grayscale_luminance_increases() {
        let mut previous = relative_luminance(0);
        for value in 1..=255 {
            let current = relative_luminance(value * 0x010101);
            assert!(current > previous);
            previous = current;
        }
    }
}
