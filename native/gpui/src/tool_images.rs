//! Metadata from the owner-private bound generated media list only. Neither a
//! tool result's display payload nor a render key can issue a retained document.
use serde_json::Value;
use crate::{agent_wire::{GeneratedImageBinding, generated_image_id}, private_preview::{decode_thumbnail, MediaPreview}};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RetainedToolImage {
    document: String,
    dimensions: (u64, u64),
}

fn exact(value: &Value, keys: &[&str]) -> bool {
    value.as_object().is_some_and(|o| o.len() == keys.len() && keys.iter().all(|k| o.contains_key(*k)))
}

impl RetainedToolImage {
    pub fn document_id(&self) -> &str { &self.document }
    pub fn dimensions(&self) -> (u64, u64) { self.dimensions }

    /// The host projects at most one image for the exact requested SDK row.
    pub fn list(value: &Value, target: &Value, binding: &GeneratedImageBinding) -> Option<Option<Self>> {
        if !exact(value, &["target", "images"]) || &value["target"] != target { return None; }
        let image = match value["images"].as_array()?.as_slice() {
            [] => return Some(None),
            [image] => image,
            _ => return None,
        };
        if !exact(image, &["id", "width", "height", "byteLength", "requestedModel", "resolvedModel", "binding"])
            || &GeneratedImageBinding::parse(&image["binding"])? != binding
            || !image["resolvedModel"].is_null()
            || !matches!(image["requestedModel"].as_str(), Some("gpt-image-2" | "gpt-image-2.5-flare" | "gpt-image-2.5-sunburst"))
            || !image["byteLength"].as_u64().is_some_and(|n| (1..=16 * 1024 * 1024).contains(&n))
        { return None; }
        let document = image["id"].as_str().filter(|id| generated_image_id(id))?;
        let side = |k: &str| image[k].as_u64().filter(|n| (1..=4096).contains(n));
        let (w, h) = (side("width")?, side("height")?);
        (w * h <= 16_000_000).then(|| Some(Self { document: document.into(), dimensions: (w, h) }))
    }

    /// Bound and gallery preview replies have the same shape. Binding is
    /// checked by the host and carried locally by the pending request, not echoed.
    pub fn decode_preview(&self, value: &Value, target: &Value) -> Option<MediaPreview> {
        if !exact(value, &["target", "id", "thumbnail"]) || &value["target"] != target
            || value["id"].as_str()? != self.document.as_str() { return None; }
        let thumbnail = &value["thumbnail"];
        if thumbnail["width"].as_u64()? > self.dimensions.0 || thumbnail["height"].as_u64()? > self.dimensions.1 { return None; }
        decode_thumbnail(thumbnail)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn target() -> Value {
        json!({"cwd":"/work","sessionPath":"/session","sessionId":"sid","selectionRevision":4})
    }

    #[test]
    fn bound_list_matches_only_its_requested_target_and_entire_binding() {
        let target = target();
        let binding = GeneratedImageBinding::new(Some("actual-assistant"), "actual-call", "actual-result").unwrap();
        let gallery = json!({"id":"00000000-0000-4000-8000-000000000001","width":512,"height":512,
            "byteLength":120,"requestedModel":"gpt-image-2","resolvedModel":null});
        let list = |entry: &Value| json!({"target": target, "images": [entry]});
        assert_eq!(RetainedToolImage::list(&json!({"target": target, "images": []}), &target, &binding), Some(None));
        assert!(RetainedToolImage::list(&list(&gallery), &target, &binding).is_none());
        let mut entry = gallery.clone();
        entry["source"] = binding.wire();
        assert!(RetainedToolImage::list(&list(&entry), &target, &binding).is_none());
        entry = gallery;
        entry["binding"] = binding.wire();
        assert_eq!(RetainedToolImage::list(&list(&entry), &target, &binding).unwrap().unwrap().dimensions(), (512, 512));
        let mut other = target.clone();
        other["selectionRevision"] = json!(5);
        assert!(RetainedToolImage::list(&list(&entry), &other, &binding).is_none());
        assert!(RetainedToolImage::list(&json!({"target":target,"images":[entry,entry]}), &target, &binding).is_none());
        for key in ["assistantEntryId", "toolCallId", "resultEntryId", "path"] {
            let mut other = entry.clone();
            other["binding"][key] = json!("different");
            assert!(RetainedToolImage::list(&list(&other), &target, &binding).is_none());
        }
        let partial = GeneratedImageBinding::new(None, "actual-call", "actual-result").unwrap();
        assert!(RetainedToolImage::list(&list(&entry), &target, &partial).is_none());
        entry["binding"] = partial.wire();
        assert!(RetainedToolImage::list(&list(&entry), &target, &binding).is_none());
        assert!(RetainedToolImage::list(&list(&entry), &target, &partial).unwrap().is_some());
    }

    #[test]
    fn preview_checks_exact_reply_without_binding_echo() {
        let target = target();
        let image = RetainedToolImage { document: "00000000-0000-4000-8000-000000000001".into(), dimensions: (2, 2) };
        let reply = json!({"target":target,"id":image.document_id(),"thumbnail":{
            "mimeType":"image/png","width":1,"height":1,
            "data":"iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGNIOSH3HwAFKAJKziYU3QAAAABJRU5ErkJggg=="}});
        assert!(image.decode_preview(&reply, &target).is_some());
        for (key, value) in [("id", json!("00000000-0000-4000-8000-000000000002")),
            ("binding", json!({"toolCallId":"call","resultEntryId":"result"})), ("target", json!({}))] {
            let mut wrong = reply.clone();
            wrong[key] = value;
            assert!(image.decode_preview(&wrong, &target).is_none());
        }
    }
}
