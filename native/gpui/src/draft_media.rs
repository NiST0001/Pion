//! Owned display projection of native draft media receipts, in receipt order.

use pion_native_dev::draft_persistence::uuid_v4;
use serde_json::Value;
use std::collections::HashSet;

// Receipt numbers originate in JavaScript and retain its exact integer range.
use crate::agent_wire::SAFE_INTEGER as MAX_SAFE_INTEGER;

const ATTACHMENT_FIELDS: &[&str] = &["id", "name", "mimeType", "width", "height", "byteLength"];
const REFERENCE_FIELDS: &[&str] = &["id", "name", "path", "mimeType", "byteLength"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DraftMediaItem {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DraftMedia {
    pub attachments: Vec<DraftMediaItem>,
    pub references: Vec<DraftMediaItem>,
}

impl DraftMedia {
    /// Reject a malformed receipt as a whole. Keep only opaque IDs and display names.
    pub fn parse(attachments: &Value, references: &Value) -> Option<Self> {
        let attachments = parse_items(attachments, "attachment-", ATTACHMENT_FIELDS, |item| {
            if !pion_native_dev::image_attachment::is_image_attachment_mime(item["mimeType"].as_str()?) {
                return None;
            }
            let width = bounded_int(&item["width"], 0, MAX_SAFE_INTEGER)?;
            let height = bounded_int(&item["height"], 0, MAX_SAFE_INTEGER)?;
            if (width == 0) != (height == 0) {
                return None;
            }
            bounded_int(&item["byteLength"], 1, MAX_SAFE_INTEGER)?;
            Some(())
        })?;
        let references = parse_items(references, "reference-", REFERENCE_FIELDS, |item| {
            if item["mimeType"].as_str()? != "text/plain" || !reference_path(item["path"].as_str()?) {
                return None;
            }
            bounded_int(&item["byteLength"], 0, MAX_SAFE_INTEGER)?;
            Some(())
        })?;
        Some(Self { attachments, references })
    }

    /// Merge validated receipts, retaining unique opaque IDs.
    pub fn append(&mut self, added: DraftMedia, text: &str) -> bool {
        if text.contains('\0') { return false; }
        let mut ids = HashSet::new();
        for item in self.attachments.iter().chain(&self.references).chain(&added.attachments).chain(&added.references) {
            if !ids.insert(&item.id) { return false; }
        }
        self.attachments.extend(added.attachments);
        self.references.extend(added.references);
        true
    }

    pub fn is_empty(&self) -> bool {
        self.attachments.is_empty() && self.references.is_empty()
    }

    pub fn attachment_ids(&self) -> Vec<String> {
        self.attachments.iter().map(|item| item.id.clone()).collect()
    }

    pub fn reference_ids(&self) -> Vec<String> {
        self.references.iter().map(|item| item.id.clone()).collect()
    }
}

fn parse_items(
    value: &Value,
    prefix: &str,
    fields: &[&str],
    mut validate: impl FnMut(&Value) -> Option<()>,
) -> Option<Vec<DraftMediaItem>> {
    let items = value.as_array()?;
    let mut seen = HashSet::with_capacity(items.len());
    items.iter().map(|item| {
        let object = item.as_object()?;
        if object.len() != fields.len() || !fields.iter().all(|key| object.contains_key(*key)) {
            return None;
        }
        let id = item["id"].as_str()?;
        let name = item["name"].as_str()?;
        if !uuid_v4(id.strip_prefix(prefix)?) || !seen.insert(id)
            || name.is_empty() || name.contains('\0')
        {
            return None;
        }
        validate(item)?;
        Some(DraftMediaItem { id: id.to_owned(), name: name.to_owned() })
    }).collect()
}

fn bounded_int(value: &Value, min: u64, max: u64) -> Option<u64> {
    value.as_u64().filter(|n| (min..=max).contains(n))
}

pub(crate) fn reference_path(path: &str) -> bool {
    // Draft restore uses isNativeReferencePath, independently of the prepare extension allowlist.
    !path.is_empty()
        && !path.chars().any(|c| c.is_control() || matches!(c,
            '\\' | ':' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{fffd}'
        ))
        && path.split('/').all(|part| !part.is_empty() && part != "." && part != ".." && !part.eq_ignore_ascii_case(".git"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn image(id: u32, bytes: u64) -> Value {
        json!({ "id": format!("attachment-00000000-0000-4000-8000-{id:012x}"),
            "name": "image.png", "mimeType": "image/png", "width": 4000, "height": 4000, "byteLength": bytes })
    }

    fn reference(id: u32, bytes: u64) -> Value {
        json!({ "id": format!("reference-00000000-0000-4000-8000-{id:012x}"),
            "name": "notes.txt", "path": "private/notes.txt", "mimeType": "text/plain", "byteLength": bytes })
    }

    #[test]
    fn projects_in_order_and_allows_empty_text_reference() {
        let a = json!([image(2, 100), image(1, 100)]);
        let r = json!([reference(1, 0)]);
        let media = DraftMedia::parse(&a, &r).unwrap();
        assert!(!media.is_empty());
        assert_eq!(media.attachment_ids(), vec![a[0]["id"].as_str().unwrap().to_owned(), a[1]["id"].as_str().unwrap().to_owned()]);
        assert_eq!(media.reference_ids(), vec![r[0]["id"].as_str().unwrap().to_owned()]);
        assert_eq!(media.references[0].name, "notes.txt");
        assert_eq!(DraftMedia::parse(&json!([]), &json!([])), Some(DraftMedia::default()));
    }

    #[test]
    fn rejects_malformed_receipts_and_duplicate_ids() {
        let empty = json!([]);
        assert!(DraftMedia::parse(&Value::Null, &empty).is_none());
        assert!(DraftMedia::parse(&json!([image(1, 100), image(1, 100)]), &empty).is_none());
        for (field, value) in [("width", json!(4000.5)), ("height", json!(0)), ("name", json!("\0")),
            ("mimeType", json!("image/unsupported")), ("byteLength", json!(0)), ("id", json!("attachment-123")), ("data", json!(""))]
        {
            let mut a = image(1, 100);
            a[field] = value;
            assert!(DraftMedia::parse(&json!([a]), &empty).is_none(), "{field}");
        }
        let mut r = reference(1, 0);
        r["path"] = json!("dir/.GiT/notes.txt");
        assert!(DraftMedia::parse(&empty, &json!([r])).is_none());
    }

    #[test]
    fn projects_all_original_formats_with_undecoded_dimensions() {
        for (_, mime) in pion_native_dev::image_attachment::IMAGE_ATTACHMENT_TYPES {
            let mut item = image(1, 100);
            item["mimeType"] = json!(mime);
            item["width"] = json!(0);
            item["height"] = json!(0);
            assert!(DraftMedia::parse(&json!([item]), &json!([])).is_some(), "{mime}");
        }
    }

    #[test]
    fn append_accepts_large_media_and_preserves_existing_on_duplicate_ids() {
        let empty = json!([]);
        let mut existing = DraftMedia::parse(&json!([image(1, 32 * 1024 * 1024)]), &empty).unwrap();
        let added = DraftMedia::parse(&json!([image(2, 32 * 1024 * 1024), image(3, 32 * 1024 * 1024)]), &empty).unwrap();
        assert!(existing.append(added, ""));
        let before = existing.clone();
        assert!(!existing.append(before.clone(), "unchanged"));
        assert_eq!(existing, before);
    }

    #[test]
    fn projects_receipts_beyond_old_item_bytes_and_metadata_quotas() {
        let empty = json!([]);
        let images = Value::Array((0..40).map(|id| image(id, 32 * 1024 * 1024)).collect());
        let refs = Value::Array((0..40).map(|id| {
            let mut item = reference(id, 32 * 1024 * 1024);
            item["name"] = json!("界".repeat(513));
            item["path"] = json!(format!("{}notes.md", "path/".repeat(205)));
            item
        }).collect());
        let mut media = DraftMedia::parse(&images, &refs).unwrap();
        let added = DraftMedia::parse(&json!([image(50, 100)]), &empty).unwrap();
        assert!(media.append(added, ""));
        assert_eq!(media.attachments.len(), 41);
        assert_eq!(media.references.len(), 40);
        assert!(DraftMedia::parse(&json!([image(1, MAX_SAFE_INTEGER + 1)]), &empty).is_none());
    }
}
