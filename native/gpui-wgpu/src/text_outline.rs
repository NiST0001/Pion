//! Opt-in glyph outline geometry; no backdrop texture or pixel readback.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TextOutlineRegion {
    pub origin: [u32; 2],
    pub size: [u32; 2],
}
impl TextOutlineRegion {
    pub fn clipped(self, target: [u32; 2]) -> Option<Self> {
        let end = [self.origin[0].saturating_add(self.size[0]).min(target[0]),
            self.origin[1].saturating_add(self.size[1]).min(target[1])];
        (end[0] > self.origin[0] && end[1] > self.origin[1]).then(|| Self {
            origin: self.origin, size: [end[0] - self.origin[0], end[1] - self.origin[1]],
        })
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextOutline {
    pub region: TextOutlineRegion,
    /// Physical pixels; the host supplies one logical pixel scaled by its DPI.
    pub radius: f32,
}
/// Exact 32 B WGSL ABI. Non-finite/zero radii disable the opt-in effect.
pub fn params_bytes(region: Option<TextOutlineRegion>, radius: f32) -> [u8; 32] {
    let Some(region) = region.filter(|r| r.size[0] > 0 && r.size[1] > 0 && radius.is_finite() && radius > 0.0) else {
        return [0; 32];
    };
    let words = [region.origin[0], region.origin[1], region.size[0], region.size[1],
        1, radius.min(4.0).to_bits(), 0, 0];
    let mut bytes = [0; 32];
    for (chunk, word) in bytes.chunks_exact_mut(4).zip(words) { chunk.copy_from_slice(&word.to_ne_bytes()); }
    bytes
}
