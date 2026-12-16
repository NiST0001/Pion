//! Display and row identity projection of Main's queue snapshots. The caller owns the
//! connection/selection lease and only passes correlated SessionInfo here.
use super::{live_source, BTreeMap, ConversationTarget, Path, Value};

#[derive(Default)]
pub(super) struct QueueProjection {
    latest: Option<Sample>,
    staged: Option<Sample>,
}

struct Sample {
    backend: String,
    path: String,
    revision: u64,
    lines: Option<Vec<String>>,
    identities: Option<RowIdentities>,
}

struct RowIdentities {
    // One slot per display row; duplicates, native rows and nulls have no ID.
    rows: Vec<Option<String>>,
    // Absolute display row and number of images, in queue order.
    images: Vec<(usize, usize)>,
    complete: bool,
}

impl Sample {
    fn parse(queue: &Value, cwd: &str) -> Option<Self> {
        let scope = &queue["queueScope"];
        let source = live_source(scope)?;
        let path = scope["sessionPath"].as_str()?;
        if scope["cwd"].as_str() != Some(cwd) || path.contains('\0') || !Path::new(path).is_absolute() {
            return None;
        }
        let mut lines = summaries(queue);
        let identities = lines.as_mut().and_then(|lines| row_identities(queue, lines));
        Some(Self { backend: source.backend, path: path.to_owned(), revision: source.revision,
            lines, identities })
    }

    fn belongs(&self, path: &str, backend: &str) -> bool {
        self.path == path && self.backend == backend
    }
}

impl QueueProjection {
    pub(super) fn lines(&self, path: &str, backend: &str) -> Option<&[String]> {
        self.latest.as_ref().filter(|sample| sample.belongs(path, backend))?.lines.as_deref()
    }

    pub(super) fn row_identity(&self, path: &str, backend: &str, index: usize) -> Option<(u64, &str)> {
        let sample = self.latest.as_ref().filter(|sample| sample.belongs(path, backend))?;
        Some((sample.revision, sample.identities.as_ref()?.rows.get(index)?.as_deref()?))
    }

    pub(super) fn image_rows(&self, path: &str, backend: &str) -> &[(usize, usize)] {
        self.latest.as_ref().filter(|s| s.belongs(path, backend))
            .and_then(|s| s.identities.as_ref()).map_or(&[], |ids| &ids.images)
    }

    // Missing/ambiguous local IDs leave absence unknown.
    pub(super) fn run_status(&self, path: &str, backend: &str, run: &str) -> Option<(u64, bool)> {
        let sample = self.latest.as_ref().filter(|sample| sample.belongs(path, backend))?;
        let ids = sample.identities.as_ref()?;
        let present = ids.rows.iter().flatten().any(|id| id == run);
        (present || ids.complete).then_some((sample.revision, present))
    }

    pub(super) fn unavailable(&mut self) {
        self.staged = None;
        // Keep the last queue revision as a fence even when its display retires.
        if let Some(sample) = &mut self.latest {
            sample.lines = None;
            sample.identities = None;
        }
    }

    pub(super) fn discard_staged(&mut self) { self.staged = None; }

    pub(super) fn observe_info(&mut self, target: &ConversationTarget, backend: &str, info: &Value) -> Option<u64> {
        let path = target.session_path.as_deref()?;
        let staged = self.staged.take();
        if self.latest.as_ref().is_some_and(|old| !old.belongs(path, backend)) {
            self.latest = None;
        }
        let sample = Sample::parse(&info["queuedMessages"], &target.cwd)
            .filter(|sample| sample.belongs(path, backend))?;
        let revision = sample.revision;
        self.publish(sample);
        if let Some(staged) = staged.filter(|sample| sample.belongs(path, backend)) {
            self.publish(staged);
        }
        Some(revision)
    }

    pub(super) fn observe_event(&mut self, target: &ConversationTarget, pinned: Option<&str>,
        may_stage: bool, awaiting_allocation: bool, event: &Value) -> bool
    {
        // The SDK-forwarded form also carries _pionLive. Main's local queue
        // updates carry only the top-level snapshot, including queueScope.
        let Some(sample) = Sample::parse(event, &target.cwd) else { return false; };
        if let Some(metadata) = event.get("_pionLive") {
            if metadata["cwd"].as_str() != Some(target.cwd.as_str())
                || metadata["sessionPath"].as_str() != Some(sample.path.as_str())
                || live_source(metadata).is_none_or(|source| source.backend != sample.backend) {
                return false;
            }
        }
        match target.session_path.as_deref() {
            Some(path) if sample.path != path => return false,
            None if !awaiting_allocation => return false,
            _ => {}
        }
        if pinned == Some(sample.backend.as_str()) && target.session_path.is_some() {
            return self.publish(sample);
        }
        // Await a correlated receipt before adopting an unpinned producer.
        if may_stage && self.staged.as_ref().is_none_or(|old|
            !old.belongs(&sample.path, &sample.backend) || old.revision < sample.revision) {
            self.staged = Some(sample);
        }
        false
    }

    fn publish(&mut self, sample: Sample) -> bool {
        if self.latest.as_ref().is_some_and(|old|
            old.belongs(&sample.path, &sample.backend) && old.revision >= sample.revision) {
            return false;
        }
        self.latest = Some(sample);
        true
    }
}

pub(super) fn summaries(queue: &Value) -> Option<Vec<String>> {
    let steering = queue["steering"].as_array()?;
    let follow_up = queue["followUp"].as_array()?;
    if queue["nativeFollowUpCount"].as_u64()? > follow_up.len() as u64 { return None; }
    let clipped = queue["_pionQueueDisplayTruncation"]["fields"].as_array();
    let mut lines = Vec::with_capacity(steering.len() + follow_up.len());
    for (field, rows) in [("steering", steering), ("followUp", follow_up)] {
        let partial = clipped.is_some_and(|fields| fields.iter().any(|f| f.as_str() == Some(field)));
        for row in rows {
            let text = row.as_str()?;
            lines.push(if partial && text.is_empty() { "（无可显示摘要）".into() } else { summary(text) });
        }
    }
    Some(lines)
}

fn row_identities(queue: &Value, lines: &mut [String]) -> Option<RowIdentities> {
    let steering = queue["steering"].as_array()?;
    let follow_up = queue["followUp"].as_array()?;
    let native = usize::try_from(queue["nativeFollowUpCount"].as_u64()?).ok()?;
    let ids = queue["followUpRunIds"].as_array()?;
    if ids.len() != follow_up.len() || !ids.get(..native)?.iter().all(Value::is_null) {
        return None;
    }
    let mut counts = BTreeMap::new();
    let ids: Vec<_> = ids.iter().skip(native).map(|value| {
        let id = value.as_str().filter(|id| !id.trim().is_empty());
        if let Some(id) = id { *counts.entry(id).or_insert(0usize) += 1; }
        id
    }).collect();
    let image_counts = queue["followUpImageCounts"].as_array().filter(|v| v.len() == follow_up.len());
    let mut rows = vec![None; steering.len() + native];
    let mut images = Vec::new();
    let mut complete = true;
    for (index, id) in ids.into_iter().enumerate() {
        let unique = id.filter(|id| counts.get(id) == Some(&1));
        complete &= unique.is_some();
        if unique.is_some() && let Some(count) = image_counts.and_then(|v| v[native + index].as_u64())
            && count > 0 {
            // Leave image-only messages captionless; a literal placeholder typed by the user stays intact.
            if follow_up[native + index].as_str()?.trim().is_empty() { lines[rows.len()].clear(); }
            images.push((rows.len(), count as usize));
        }
        rows.push(unique.map(str::to_owned));
    }
    Some(RowIdentities { rows, images, complete })
}

fn summary(text: &str) -> String {
    let mut chars = text.trim().chars().map(|c| if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') { ' ' } else { c });
    let mut line: String = chars.by_ref().take(160).collect();
    if chars.next().is_some() { line.push('…'); }
    if line.trim().is_empty() { "（无文字）".into() } else { line }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn target() -> ConversationTarget {
        ConversationTarget { cwd: "/work".into(), session_path: Some("/sdk/a.jsonl".into()), session_id: Some("a".into()) }
    }

    fn event(backend: &str, revision: u64, follow_up: &[&str]) -> Value {
        json!({"type": "queue_update", "queueScope": {"cwd": "/work", "sessionPath": "/sdk/a.jsonl",
            "backendId": backend, "revision": revision}, "steering": [], "followUp": follow_up, "nativeFollowUpCount": 0})
    }

    #[test]
    fn queue_summaries_preserve_order_duplicates_and_proven_empty() {
        let mut queue = event("a", 1, &["same", "same", ""]);
        queue["steering"] = json!(["first\nline"]);
        queue["nativeFollowUpCount"] = json!(1);
        let lines = summaries(&queue).unwrap();
        assert!(lines.iter().map(String::as_str).eq(["first line", "same", "same", "（无文字）"]));
        assert_eq!(summaries(&event("a", 2, &[])), Some(vec![]));
        queue["followUp"] = json!([null]);
        assert_eq!(summaries(&queue), None);
        queue["followUp"] = json!([]);
        assert_eq!(summaries(&queue), None);
        assert_eq!(summaries(&json!({"steering": [], "followUp": []})), None);
        assert_eq!(summary(&"中".repeat(161)), format!("{}…", "中".repeat(160)));
    }

    #[test]
    fn only_verified_image_rows_can_skip_the_empty_summary() {
        let mut queue = event("a", 1, &["", "", "图文", "（图像消息）"]);
        queue["followUpRunIds"] = json!([null, "a", "b", "c"]);
        queue["followUpImageCounts"] = json!([1, 2, 1, 1]);
        let sample = Sample::parse(&queue, "/work").unwrap();
        assert_eq!(sample.lines.unwrap(), ["（无文字）", "", "图文", "（图像消息）"]);
        assert_eq!(sample.identities.unwrap().images, [(1, 2), (2, 1), (3, 1)]);
    }

    #[test]
    fn row_identity_preserves_display_offsets_and_rejects_ambiguous_ids() {
        let mut projection = QueueProjection::default();
        let target = target();
        let path = target.session_path.as_deref().unwrap();
        let mut queue = event("a", 1, &["same"; 6]);
        queue["steering"] = json!(["same"]);
        queue["nativeFollowUpCount"] = json!(1);
        queue["followUpRunIds"] = json!([null, "first", "dup", "dup", null, "last"]);
        queue["followUpImageCounts"] = json!([1, 2, 1, 1, 1, 3]);
        assert!(projection.observe_event(&target, Some("a"), false, false, &queue));
        assert_eq!(projection.image_rows(path, "a"), [(2, 2), (6, 3)]);
        let row = |index| projection.row_identity(path, "a", index);
        assert_eq!((0..8).map(row).collect::<Vec<_>>(),
            vec![None, None, Some((1, "first")), None, None, None, Some((1, "last")), None]);
        assert_eq!(projection.run_status(path, "a", "dup"), None);
        queue["queueScope"]["revision"] = json!(2);
        queue["followUpRunIds"] = json!([null, "first", "dup", "dup", "last"]);
        assert!(projection.observe_event(&target, Some("a"), false, false, &queue));
        assert_eq!(projection.row_identity(path, "a", 2), None);
        assert_eq!(projection.lines(path, "a").unwrap().len(), 7);
    }

    #[test]
    fn queue_uses_its_own_revision_and_rejects_other_producers() {
        let mut projection = QueueProjection::default();
        let target = target();
        let path = target.session_path.as_deref().unwrap();
        assert_eq!(projection.lines(path, "a"), None);
        projection.observe_info(&target, "a", &json!({"queuedMessages": event("a", 5, &["old"])}));
        let mut forwarded = event("a", 6, &[]);
        forwarded["_pionLive"] = json!({"cwd":"/work", "sessionPath":path, "backendId":"a", "revision":100});
        assert!(projection.observe_event(&target, Some("a"), false, false, &forwarded));
        projection.observe_info(&target, "a", &json!({"queuedMessages": event("a", 5, &["old"])}));
        assert!(!projection.observe_event(&target, Some("a"), false, false, &event("a", 6, &["duplicate"])));
        assert_eq!(projection.lines(path, "a").unwrap().len(), 0);
        forwarded["queueScope"]["revision"] = json!(7);
        forwarded["_pionLive"]["backendId"] = json!("b");
        assert!(!projection.observe_event(&target, Some("a"), false, false, &forwarded));
        projection.observe_info(&target, "b", &json!({"queuedMessages": event("b", 1, &["replacement"])}));
        assert!(!projection.observe_event(&target, Some("b"), false, false, &event("a", 9, &["retired"])));
        assert_eq!(projection.lines(path, "a"), None);
        let mut wrong = event("b", 3, &[]);
        wrong["queueScope"]["sessionPath"] = json!("/sdk/other.jsonl");
        assert!(!projection.observe_event(&target, Some("b"), false, false, &wrong));
        wrong["queueScope"]["sessionPath"] = json!(path);
        wrong["queueScope"]["cwd"] = json!("/other");
        assert!(!projection.observe_event(&target, Some("b"), false, false, &wrong));
        assert_eq!(projection.lines(path, "b").unwrap()[0], "replacement");
        assert!(projection.observe_event(&target, Some("b"), false, false, &event("b", 2, &["local"])));
        assert_eq!(projection.lines(path, "b").unwrap()[0], "local");
        let mut incomplete = event("b", 3, &[]);
        incomplete["followUp"] = Value::Null;
        assert!(projection.observe_event(&target, Some("b"), false, false, &incomplete));
        assert_eq!(projection.lines(path, "b"), None);
        assert!(!projection.observe_event(&target, Some("b"), false, false, &event("b", 2, &[])));
    }

    #[test]
    fn an_early_update_waits_for_a_matching_allocation_receipt() {
        let mut projection = QueueProjection::default();
        let draft = ConversationTarget::new_session("/work".into());
        let allocated = target();
        let path = allocated.session_path.as_deref().unwrap();
        let early = event("a", 2, &["after invocation"]);
        assert!(!projection.observe_event(&draft, None, true, true, &early));
        assert_eq!(projection.lines(path, "a"), None);
        projection.observe_info(&allocated, "a", &json!({"queuedMessages": event("a", 1, &[])}));
        assert_eq!(projection.lines(path, "a").unwrap()[0], "after invocation");
        projection.unavailable();
        assert!(!projection.observe_event(&allocated, Some("a"), false, false, &early));
        assert_eq!(projection.lines(path, "a"), None);
    }
}
