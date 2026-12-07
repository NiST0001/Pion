//! Frame-wide opt-in for glyphs; no backdrop texture or pixel readback.

/// WGPU-private tag in the high bit of the returned monochrome tile's unused
/// padding word. The cached tile and allocator retain their original values.
pub const MONO_GLYPH_TAG: u32 = 1 << 31;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TitleGlow {
    /// Half-open [left, top, right, bottom] in physical framebuffer pixels.
    pub bounds: [f32; 4],
    /// Blend from the standard outline (0) to the full title effect (1).
    pub strength: f32,
    /// Rim RGB, sRGB-encoded like the glyph's HSLA-to-RGBA color.
    pub color: [f32; 3],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SenderGlow {
    /// The label's exact snapped content mask, as half-open [left, top, right,
    /// bottom] in physical framebuffer pixels.
    pub bounds: [f32; 4],
    /// Blend from the standard outline (0) to the full sender effect (1).
    pub strength: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextOutline {
    /// Physical pixels; the host supplies one logical pixel scaled by its DPI.
    pub radius: f32,
    pub title_glow: Option<TitleGlow>,
    pub sender_glow: Option<SenderGlow>,
}

pub const PARAMS_SIZE: usize = 64;

fn valid_glow(bounds: [f32; 4], strength: f32) -> bool {
    strength.is_finite() && strength > 0.0 && bounds.iter().all(|v| v.is_finite())
        && bounds[0] < bounds[2] && bounds[1] < bounds[3]
}

/// WGSL ABI: radius/title strength/sender strength/padding, title bounds,
/// title RGB/padding, sender bounds. Invalid scopes retire independently.
pub fn params_bytes(outline: Option<TextOutline>) -> [u8; PARAMS_SIZE] {
    let mut words = [0.0f32; PARAMS_SIZE / 4];
    if let Some(TextOutline { radius, title_glow, sender_glow }) = outline {
        if radius.is_finite() && radius > 0.0 {
            words[0] = radius.min(4.0);
            if let Some(TitleGlow { bounds, strength, color }) = title_glow
                && valid_glow(bounds, strength) && color.iter().all(|v| v.is_finite())
            {
                words[1] = strength.min(1.0);
                words[4..8].copy_from_slice(&bounds);
                words[8..11].copy_from_slice(&color.map(|v| v.clamp(0.0, 1.0)));
            }
            if let Some(SenderGlow { bounds, strength }) = sender_glow
                && valid_glow(bounds, strength)
            {
                words[2] = strength.min(1.0);
                words[12..16].copy_from_slice(&bounds);
            }
        }
    }
    let mut bytes = [0; PARAMS_SIZE];
    for (slot, word) in bytes.chunks_exact_mut(4).zip(words) {
        slot.copy_from_slice(&word.to_ne_bytes());
    }
    bytes
}
