//! Display-only image slots and shared decode budget for owned SDK pages.
use serde_json::Value;

use crate::private_preview::{MediaPreview, Thumbnail};

pub(crate) const FIELD: &str = "_pionUserImages";
const PER_MESSAGE: usize = 4;
const MAX_WIRE_BYTES: usize = 96 * 1024;
const MAX_RASTER_BYTES: usize = 4 * 1024 * 1024;
const MAX_DECODES: usize = 32;
const SAFE_INTEGER: u64 = 9_007_199_254_740_991;

#[derive(Debug)]
pub struct ProjectedUserImage {
    pub part_index: u64,
    pub thumbnail: Option<MediaPreview>,
}

#[derive(Debug)]
pub struct ProjectedUserImages {
    pub items: Vec<ProjectedUserImage>,
    pub omitted: u64,
}

/// Shared by every row in one physical page. At most 200 rows × 4 slots, and
/// actual decode work is independently charged by count, encoded and raster size.
#[derive(Default)]
pub(crate) struct ImageBudget {
    wire: usize,
    raster: usize,
    decodes: usize,
}

impl ImageBudget {
    pub(crate) fn project(&mut self, descriptor: &Value) -> Option<ProjectedUserImages> {
        if descriptor.as_object()?.len() != 3 || descriptor["version"].as_u64()? != 1 {
            return None;
        }
        self.project_slots(descriptor, SAFE_INTEGER, SAFE_INTEGER)
    }

    pub(crate) fn project_slots(&mut self, descriptor: &Value, max_part_index: u64, max_images: u64) -> Option<ProjectedUserImages> {
        let items = descriptor["items"].as_array()?;
        let omitted = descriptor["omitted"].as_u64()?;
        if items.is_empty() || items.len() > PER_MESSAGE || omitted > max_images.checked_sub(items.len() as u64)?
            || (omitted != 0 && items.len() != PER_MESSAGE) { return None; }

        // Validate all identities before decoding. Missing, repeated and
        // out-of-order positions invalidate the receipt, never remap a slot.
        let mut parts = Vec::with_capacity(items.len());
        for item in items {
            if item.as_object()?.len() != 2 { return None; }
            let part_index = item["partIndex"].as_u64()?;
            if part_index > max_part_index || parts.last().is_some_and(|(last, _)| *last >= part_index) {
                return None;
            }
            parts.push((part_index, item.get("thumbnail")?));
        }
        let items = parts.into_iter().map(|(part_index, thumbnail)| ProjectedUserImage {
            part_index,
            thumbnail: Thumbnail::parse(thumbnail).and_then(|preview| self.decode(preview)),
        }).collect();
        Some(ProjectedUserImages { items, omitted })
    }

    fn decode(&mut self, preview: Thumbnail<'_>) -> Option<MediaPreview> {
        let wire = self.wire.checked_add(preview.encoded_bytes())?;
        let raster = self.raster.checked_add(preview.raster_bytes())?;
        if wire > MAX_WIRE_BYTES || raster > MAX_RASTER_BYTES || self.decodes >= MAX_DECODES { return None; }
        // Failed decodes also consume work budget; keep their slots visible.
        self.wire = wire;
        self.raster = raster;
        self.decodes += 1;
        preview.decode()
    }
}
