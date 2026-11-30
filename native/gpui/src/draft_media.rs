//! Owned display projection of native draft media receipts, in receipt order.

use pion_native_dev::draft_persistence::uuid_v4;
use serde_json::Value;
use std::collections::HashSet;

// Mirrors native-attachments.ts, native-text-references.ts and draft-store.ts.
pub(crate) const MAX_ITEMS: usize = 32;
const MAX_ATTACHMENT_BYTES: u64 = 8 * 1024 * 1024;
// A File.text()-decoded snapshot may expand each original byte to U+FFFD.
const MAX_REFERENCE_BYTES: u64 = 3 * 1024 * 1024;
const MAX_MESSAGE_BYTES: u64 = 24 * 1024 * 1024;
// Dimensions are optional display metadata; original image admission is byte-only.
const MAX_IMAGE_SIDE: u64 = 9_007_199_254_740_991;
const MAX_DISPLAY_METADATA: usize = 192 * 1024;

const ATTACHMENT_FIELDS: &[&str] = &["id", "name", "mimeType", "width", "height", "byteLength"];
const REFERENCE_FIELDS: &[&str] = &["id", "name", "path", "mimeType", "byteLength"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DraftMediaItem {
    pub id: String,
    pub name: String,
    bytes: u64,
    metadata: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DraftMedia {
    pub attachments: Vec<DraftMediaItem>,
    pub references: Vec<DraftMediaItem>,
}

impl DraftMedia {
    /// Reject a malformed receipt as a whole. Keep only opaque IDs and display names.
    pub fn parse(attachments: &Value, references: &Value) -> Option<Self> {
        let mut budget = 0;
        // Charge the media fields' share of the G1 display metadata budget.
        let mut metadata = 6 * ("attachments".len() + "references".len()) + 8;
        let attachments = parse_items(attachments, "attachment-", ATTACHMENT_FIELDS, &mut metadata, |item, _| {
            if !pion_native_dev::image_attachment::is_image_attachment_mime(item["mimeType"].as_str()?) {
                return None;
            }
            let width = bounded_int(&item["width"], 0, MAX_IMAGE_SIDE)?;
            let height = bounded_int(&item["height"], 0, MAX_IMAGE_SIDE)?;
            if (width == 0) != (height == 0) {
                return None;
            }
            let bytes = bounded_int(&item["byteLength"], 1, MAX_ATTACHMENT_BYTES)?;
            let bytes = bytes.div_ceil(3) * 4;
            budget += bytes;
            Some(bytes)
        })?;
        let references = parse_items(references, "reference-", REFERENCE_FIELDS, &mut metadata, |item, name| {
            if item["mimeType"].as_str()? != "text/plain" || !reference_path(item["path"].as_str()?) {
                return None;
            }
            let bytes = bounded_int(&item["byteLength"], 0, MAX_REFERENCE_BYTES)? + reference_overhead(name);
            budget += bytes;
            Some(bytes)
        })?;
        // The caller/host owns all non-media fields, including the draft text.
        (budget <= MAX_MESSAGE_BYTES && metadata <= MAX_DISPLAY_METADATA)
            .then_some(Self { attachments, references })
    }

    /// Merge the validated prefix without exceeding the combined journal budget.
    pub fn append(&mut self, added: DraftMedia, text: &str) -> bool {
        if self.attachments.len() + added.attachments.len() > MAX_ITEMS
            || self.references.len() + added.references.len() > MAX_ITEMS
            || text.contains('\0') { return false; }
        let mut budget = 0u64; // Media budget; editor text uses segmented transport.
        let mut metadata = 6 * ("attachments".len() + "references".len()) + 12;
        let mut ids = HashSet::new();
        for item in self.attachments.iter().chain(&self.references).chain(&added.attachments).chain(&added.references) {
            if !ids.insert(&item.id) { return false; }
            budget += item.bytes;
            metadata += item.metadata + 1;
        }
        if budget > MAX_MESSAGE_BYTES || metadata > MAX_DISPLAY_METADATA { return false; }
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
    metadata: &mut usize,
    mut validate: impl FnMut(&Value, &str) -> Option<u64>,
) -> Option<Vec<DraftMediaItem>> {
    let items = value.as_array().filter(|items| items.len() <= MAX_ITEMS)?;
    *metadata += 2 + items.len();
    let mut seen = HashSet::with_capacity(items.len());
    items.iter().map(|item| {
        let object = item.as_object()?;
        if object.len() != fields.len() || !fields.iter().all(|key| object.contains_key(*key)) {
            return None;
        }
        let id = item["id"].as_str()?;
        let name = item["name"].as_str()?;
        if !uuid_v4(id.strip_prefix(prefix)?) || !seen.insert(id)
            || name.is_empty() || name.contains('\0') || name.encode_utf16().count() > 512
        {
            return None;
        }
        let bytes = validate(item, name)?;
        // The host's nativeDisplayPayload charges keys and strings at 6x UTF-8
        // size, plus fixed costs for containers and number fields.
        let cost = 2 + object.iter().map(|(key, value)| {
            6 * key.len() + 4 + value.as_str().map_or(32, |s| 6 * s.len() + 2)
        }).sum::<usize>();
        *metadata += cost;
        (*metadata <= MAX_DISPLAY_METADATA).then(|| DraftMediaItem { id: id.to_owned(), name: name.to_owned(), bytes, metadata: cost })
    }).collect()
}

fn bounded_int(value: &Value, min: u64, max: u64) -> Option<u64> {
    value.as_u64().filter(|n| (min..=max).contains(n))
}

pub(crate) fn reference_path(path: &str) -> bool {
    // Draft restore uses isNativeReferencePath, independently of the prepare extension allowlist.
    !path.is_empty() && path.encode_utf16().count() <= 1024
        && !path.chars().any(|c| c.is_control() || matches!(c,
            '\\' | ':' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{fffd}'
        ))
        && path.split('/').all(|part| !part.is_empty() && part != "." && part != ".." && !part.eq_ignore_ascii_case(".git"))
}

fn reference_overhead(name: &str) -> u64 {
    // Draft-store charges the UTF-8 wrapper with ECMAScript /\s+/g replaced by
    // one underscore per run, plus two bytes for the separator.
    let mut previous_space = false;
    let mut name_bytes = 0;
    for ch in name.chars() {
        let space = matches!(ch, '\t'..='\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}'
            | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}');
        name_bytes += if space { (!previous_space) as usize } else { ch.len_utf8() };
        previous_space = space;
    }
    ("[文件参考 @]\n<reference-content>\n\n</reference-content>".len() + name_bytes + 2) as u64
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
    fn append_preserves_existing_media_on_combined_overflow() {
        let empty = json!([]);
        let mut existing = DraftMedia::parse(&json!([image(1, MAX_ATTACHMENT_BYTES)]), &empty).unwrap();
        let added = DraftMedia::parse(&json!([image(2, MAX_ATTACHMENT_BYTES), image(3, MAX_ATTACHMENT_BYTES)]), &empty).unwrap();
        let before = existing.clone();
        assert!(!existing.append(added, ""));
        assert_eq!(existing, before);
        assert!(!existing.append(before, "unchanged"));
        assert_eq!(existing.attachments.len(), 1);
    }

    #[test]
    fn enforces_media_budgets() {
        let empty = json!([]);
        let images = json!([image(1, MAX_ATTACHMENT_BYTES), image(2, MAX_ATTACHMENT_BYTES)]);
        assert!(DraftMedia::parse(&images, &json!([reference(1, 1024 * 1024)])).is_some());
        assert!(DraftMedia::parse(&empty, &json!([reference(1, MAX_REFERENCE_BYTES)])).is_some());
        assert!(DraftMedia::parse(&empty, &json!([reference(1, MAX_REFERENCE_BYTES + 1)])).is_none());
        let refs = Value::Array((0..3).map(|id| reference(id, MAX_REFERENCE_BYTES)).collect());
        assert!(DraftMedia::parse(&images, &refs).is_none());
        let refs = Value::Array((0..33).map(|id| reference(id, 0)).collect());
        assert!(DraftMedia::parse(&empty, &refs).is_none());
        let costly_metadata = Value::Array((0..32).map(|id| {
            let mut item = reference(id, 0);
            item["path"] = json!("界".repeat(1024));
            item
        }).collect());
        assert!(DraftMedia::parse(&empty, &costly_metadata).is_none());
    }
}
