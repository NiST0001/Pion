// SPDX-License-Identifier: MIT

/// Samples cover both ends of the normalized brightness-response coordinate:
/// x=0 is bright and x=1 is dark. Values are glow weights, not spatial directions.
/// The shader maps source luminance to this coordinate.
pub const GLOW_RAMP_SAMPLES: usize = 257;

/// Sample the display-only bloom intensity response for upload as 257 contiguous f32 values.
pub fn samples(ramp: &pion_ui::ScalarRamp) -> [f32; GLOW_RAMP_SAMPLES] {
    std::array::from_fn(|i| {
        let value = ramp.evaluate(i as f32 / 256.0);
        if value.is_finite() { value.clamp(0.0, 1.0) } else { 0.0 }
    })
}
