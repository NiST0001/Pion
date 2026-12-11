//! Display-only image slots for owned SDK pages.
use serde_json::Value;

use crate::private_preview::{MediaPreview, Thumbnail};

pub(crate) const FIELD: &str = "_pionUserImages";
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

/// Keeps the page projection interface; decoding follows actual descriptor data.
#[derive(Default)]
pub(crate) struct ImageBudget;

impl ImageBudget {
    pub(crate) fn project(&mut self, descriptor: &Value) -> Option<ProjectedUserImages> {
        self.project_slots(descriptor)
    }

    pub(crate) fn project_slots(&mut self, descriptor: &Value) -> Option<ProjectedUserImages> {
        descriptor.as_object()?;
        if descriptor["version"].as_u64()? != 1 { return None; }
        let items = descriptor["items"].as_array()?;
        let omitted = descriptor["omitted"].as_u64()?;
        if omitted > SAFE_INTEGER { return None; }

        // Validate all identities before decoding. Missing, repeated and
        // out-of-order positions invalidate the receipt, never remap a slot.
        let mut parts = Vec::with_capacity(items.len());
        for item in items {
            item.as_object()?;
            let part_index = item["partIndex"].as_u64()?;
            if part_index > SAFE_INTEGER || parts.last().is_some_and(|(last, _)| *last >= part_index) {
                return None;
            }
            parts.push((part_index, item.get("thumbnail")?));
        }
        let items = parts.into_iter().map(|(part_index, thumbnail)| ProjectedUserImage {
            part_index,
            thumbnail: Thumbnail::parse(thumbnail).and_then(|preview| preview.decode()),
        }).collect();
        Some(ProjectedUserImages { items, omitted })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGNIOSH3HwAFKAJKziYU3QAAAABJRU5ErkJggg==";

    #[test]
    fn history_decoding_has_no_page_byte_raster_or_count_quota() {
        let mut budget = ImageBudget;
        let descriptor = |thumbnail| json!({"version": 1, "items": [{"partIndex": 0, "thumbnail": thumbnail}], "omitted": 0});
        // Bad codec content keeps its slot without exhausting later decode authority.
        for thumbnail in [json!({"mimeType": "image/png", "width": 1, "height": 1, "data": "A".repeat(96 * 1024 + 4)}),
            json!({"mimeType": "image/png", "width": 2048, "height": 2048, "data": PNG})] {
            assert!(budget.project(&descriptor(thumbnail)).unwrap().items[0].thumbnail.is_none());
        }
        let valid = descriptor(json!({"mimeType": "image/png", "width": 1, "height": 1, "data": PNG}));
        for _ in 0..40 {
            assert!(budget.project(&valid).unwrap().items[0].thumbnail.is_some());
        }
    }

    #[test]
    fn consumers_final_host_tool_descriptor_allows_its_five_properties() {
        let descriptor = json!({"version":1,"kind":"inline","assistantEntryId":"actual-assistant",
            "items":[{"partIndex":9000,"thumbnail":null,"extra":true}],"omitted":1000});
        let projected = ImageBudget.project_slots(&descriptor).unwrap();
        assert_eq!(projected.items[0].part_index, 9000);
        assert_eq!(projected.omitted, 1000);
        assert!(ImageBudget.project(&json!({"version":1,"items":[],"omitted":0})).is_some());
        let mut invalid = descriptor.clone();
        invalid["version"] = json!(2);
        assert!(ImageBudget.project_slots(&invalid).is_none());
        invalid = descriptor;
        invalid["items"][0]["partIndex"] = json!(SAFE_INTEGER + 1);
        assert!(ImageBudget.project_slots(&invalid).is_none());
    }
    #[test]
    fn slots_follow_actual_array_and_keep_index_arithmetic() {
        let mut budget = ImageBudget;
        let items: Vec<_> = (0..40).map(|part| json!({"partIndex": part, "thumbnail": null})).collect();
        let mut value = json!({"version": 1, "items": items, "omitted": 1});
        assert_eq!(budget.project(&value).unwrap().items.len(), 40);
        value["extra"] = json!(true);
        value["items"][0]["extra"] = json!(true);
        assert_eq!(budget.project(&value).unwrap().items.len(), 40);
        value["omitted"] = json!(SAFE_INTEGER);
        assert!(budget.project(&value).is_some());
        value["items"][1]["partIndex"] = json!(0);
        assert!(budget.project(&value).is_none());
    }
}
