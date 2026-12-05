//! Pure layout and metadata for the renderer's native-pixel lamp cache.
//! The storage ABI is `[tiles_x, tiles_y, 0, 0]`, a row-major tile table, then
//! payloads. Zero entries use the original path. Nonzero entries hold absolute
//! word offsets to 64 × 6 f32 words, with bit 31 set for READ and clear for FILL.

use std::{borrow::Cow, ops::Range};

const TILE: u32 = 8;
const HEADER_WORDS: u32 = 4;
const WORDS_PER_TILE: u32 = TILE * TILE * 6;
const WORD_BYTES: u64 = 4;
const READ: u32 = 1 << 31;
const MAX_BYTES: u64 = 32 * 1024 * 1024;

/// A header with no addressable tiles, for a disabled storage binding.
pub(super) const DISABLED_METADATA: [u32; 4] = [0; 4];

#[derive(Default)]
pub(super) enum LampDirty<'a> {
    /// Cold data, unknown damage, or unproven geometry/visibility changes.
    #[default]
    All,
    /// The host has accepted the fills and verified the cached inputs are unchanged.
    Warm,
    /// Conservative affected receiver bounds, half-open in physical pixels.
    /// Use exact damage only with a valid prior cache and proven old + new support.
    ExactPixels(&'a [[u32; 4]]),
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct LampAtlas {
    size: (u32, u32),
    bytes: u64,
    cold: Vec<u32>,
    warm: Vec<u32>,
}

impl LampAtlas {
    /// Select from the union of supplied physical-pixel regions, in tile row-major order.
    /// `max_bytes` is the host's remaining checked frame budget (and binding limit).
    /// The 32..=8192 extent gate bounds the dense table; the payload covers at most
    /// a quarter of physical pixels, charging full tiles even at a partial frame edge.
    pub(super) fn plan(size: (u32, u32), regions: &[[u32; 4]], max_bytes: u64) -> Option<LampAtlas> {
        let (w, h) = size;
        if !(32..=8192).contains(&w) || !(32..=8192).contains(&h) || regions.is_empty() {
            return None;
        }
        let (tx, ty) = (w.div_ceil(TILE), h.div_ceil(TILE));
        let meta_words = tx.checked_mul(ty)?.checked_add(HEADER_WORDS)?;
        let budget_words = max_bytes.min(MAX_BYTES) / WORD_BYTES;
        let budget_tiles = budget_words.checked_sub(u64::from(meta_words))? / u64::from(WORDS_PER_TILE);
        let coverage_tiles = u64::from(w).checked_mul(u64::from(h))? / u64::from(4 * TILE * TILE);
        let mut remaining = budget_tiles.min(coverage_tiles);
        if remaining == 0 {
            return None;
        }

        let len = usize::try_from(meta_words).ok()?;
        let mut cold = Vec::new();
        cold.try_reserve_exact(len).ok()?;
        cold.resize(len, 0);
        cold[..4].copy_from_slice(&[tx, ty, 0, 0]);
        for &rect in regions {
            if let Some(tiles) = tile_rect(rect, size, TILE) {
                for row in table_rows(tx, tiles) {
                    cold[row].fill(1);
                }
            }
        }

        let mut end = meta_words;
        for entry in cold[HEADER_WORDS as usize..].iter_mut().filter(|entry| **entry != 0) {
            if remaining == 0 {
                *entry = 0;
            } else {
                *entry = end;
                end = end.checked_add(WORDS_PER_TILE)?;
                remaining -= 1;
            }
        }
        if end == meta_words || end > READ {
            return None;
        }
        let bytes = u64::from(end).checked_mul(WORD_BYTES)?;
        let mut warm = copy_words(&cold)?;
        for entry in &mut warm[HEADER_WORDS as usize..] {
            if *entry != 0 {
                *entry |= READ;
            }
        }
        Some(Self { size, bytes, cold, warm })
    }

    /// Bytes of the single storage buffer: header, table and full tile payloads.
    pub(super) fn byte_size(&self) -> u64 {
        self.bytes
    }

    /// Complete header + table only. FILL must initialize every in-frame pixel
    /// of its tile before promotion to READ. Reuse the installed warm table on
    /// unchanged frames. Mixed tables keep the offsets; allocation failure uses cold.
    pub(super) fn metadata(&self, dirty: LampDirty<'_>) -> Cow<'_, [u32]> {
        let rects = match dirty {
            LampDirty::All => return Cow::Borrowed(&self.cold),
            LampDirty::Warm => return Cow::Borrowed(&self.warm),
            LampDirty::ExactPixels(rects) => rects,
        };

        let mut mixed: Option<Vec<u32>> = None;
        for &rect in rects {
            let Some(tiles) = tile_rect(rect, self.size, TILE) else { continue };
            for row in table_rows(self.cold[0], tiles) {
                if mixed.is_none() {
                    if self.warm[row.clone()].iter().all(|&entry| entry == 0) {
                        continue;
                    }
                    mixed = copy_words(&self.warm);
                }
                let Some(words) = &mut mixed else { return Cow::Borrowed(&self.cold) };
                for entry in &mut words[row] {
                    *entry &= !READ;
                }
            }
        }
        mixed.map_or(Cow::Borrowed(&self.warm), Cow::Owned)
    }
}

fn tile_rect([x0, y0, x1, y1]: [u32; 4], (w, h): (u32, u32), unit: u32) -> Option<[u32; 4]> {
    let (x1, y1) = (x1.min(w), y1.min(h));
    (x0 < x1 && y0 < y1).then(|| [x0 / unit, y0 / unit, x1.div_ceil(unit), y1.div_ceil(unit)])
}

fn table_rows(tx: u32, [x0, y0, x1, y1]: [u32; 4]) -> impl Iterator<Item = Range<usize>> {
    (y0..y1).map(move |y| {
        // Rects are clipped; this range ends at or before the checked table length.
        let row = HEADER_WORDS + y * tx;
        (row + x0) as usize..(row + x1) as usize
    })
}

fn copy_words(words: &[u32]) -> Option<Vec<u32>> {
    let mut copy = Vec::new();
    copy.try_reserve_exact(words.len()).ok()?;
    copy.extend_from_slice(words);
    Some(copy)
}

#[cfg(test)]
#[path = "lamp_cache/tests.rs"]
mod tests;
