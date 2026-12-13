//! Atomic, display-only projection of NativeHistoryIndexResponse.
//! The server verifies the actual header ID and source; target matching here is
//! display provenance, not filesystem authority. Callers must first validate the
//! live ChatScope/request ticket (including A→B→A epochs), then use the selected
//! page's frozen revision/cursor. Local epochs never come from response JSON.
//! Decode raw bytes with agent_wire::parse_json to reject duplicate JSON keys.
//! No IDs, revisions, SDK clocks or execution state are synthesized.
use std::{collections::BTreeSet, sync::Arc};
use serde_json::Value;
use crate::chat_state::ChatScope;
use crate::history_projection::HistoryCursor;

const SAFE_INTEGER: u64 = 9_007_199_254_740_991;
// The reader supplies a display snippet of at most 160 UTF-16 units. Oversized
// snippets reject the entire projection; identities and text are never clipped.
const SNIPPET_UNITS: usize = 160;
const DATE_LIMIT: f64 = 8_640_000_000_000_000.0;

#[derive(Clone, Debug)]
pub struct HistoryIndex {
    /// Immutable after publication; a reticketed rail may share all row data.
    pub landmarks: Arc<[Landmark]>,
    /// Physical selected-branch entries, including unsupported/non-user entries.
    pub total: u64,
    pub leaf_id: Option<String>,
    pub source_revision: String,
}

impl HistoryIndex {
    pub(crate) fn physical_prefix(&self, end: u64) -> &[Landmark] {
        &self.landmarks[..self.landmarks.partition_point(|item| item.entry_index < end)]
    }

    /// The caller supplies certified prefix landmarks and only the remaining
    /// projected rows, or an empty prefix and every row on a fresh read.
    pub(crate) fn from_complete(rows: &[crate::chat_state::Entry], positions: &std::collections::BTreeMap<String, u64>,
        times: &std::collections::BTreeMap<crate::chat_state::EntryId, crate::conversation_time::MessageTime>,
        cursor: &HistoryCursor, source_revision: String, prefix: &[Landmark]) -> Self {
        use crate::chat_state::{EntryId, Role};
        let suffix = rows.iter().filter(|row| row.role == Role::User).filter_map(|row| {
            let EntryId::Sdk(id) = &row.id else { return None; };
            let entry_index = *positions.get(id)?;
            let mut units = 0;
            let snippet = row.text.chars().take_while(|ch| { units += ch.len_utf16(); units <= SNIPPET_UNITS }).collect();
            Some((row, id, entry_index, snippet))
        }).enumerate().map(|(ordinal, (row, id, entry_index, snippet))| Landmark {
            entry_id: id.clone(), entry_index, ordinal: prefix.len() as u64 + ordinal as u64 + 1,
            snippet, message_timestamp: times.get(&row.id).and_then(|time| time.timestamp),
        });
        let mut landmarks = prefix.to_vec();
        landmarks.extend(suffix);
        Self { landmarks: landmarks.into(), total: cursor.total, leaf_id: cursor.leaf_id.clone(), source_revision }
    }
}

#[derive(Clone, Debug)]
pub struct Landmark {
    pub entry_id: String,
    pub entry_index: u64,
    pub ordinal: u64,
    pub snippet: String,
    /// Only the SDK user message clock; never the entry append timestamp.
    pub message_timestamp: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndexError {
    InvalidExpectation,
    InvalidEnvelope,
    TargetMismatch,
    MissingSourceRevision,
    SourceRevisionMismatch,
    InvalidIndex,
    CursorMismatch,
    InvalidLandmark,
    DuplicateEntryId,
    Budget,
}

fn text(value: &str) -> bool {
    !value.is_empty() && !value.contains('\0')
}
fn integer(value: &Value) -> Option<u64> {
    value.as_u64().filter(|n| *n <= SAFE_INTEGER)
}

/// `revision` and `cursor` must belong to the successfully accepted selected page.
/// This index covers the entire branch, independently of that page's start/end.
/// Empty landmarks retain `total`: a branch without user messages may be nonempty.
/// Unknown future fields are discarded, never copied into display/execution state.
pub fn project_index(
    expected: &ChatScope,
    session_id: &str,
    selection: u64,
    revision: &str,
    cursor: &HistoryCursor,
    value: &Value,
) -> Result<HistoryIndex, IndexError> {
    project_index_part(expected, session_id, selection, revision, cursor, value, 0).map(IndexPart::publish)
}

// Keep the legacy pager's growing collection mutable until its final receipt.
struct IndexPart {
    landmarks: Vec<Landmark>, total: u64, leaf_id: Option<String>, source_revision: String,
}
impl IndexPart {
    fn publish(self) -> HistoryIndex {
        HistoryIndex { landmarks: self.landmarks.into(), total: self.total,
            leaf_id: self.leaf_id, source_revision: self.source_revision }
    }
}

fn project_index_part(
    expected: &ChatScope, session_id: &str, selection: u64, revision: &str,
    cursor: &HistoryCursor, value: &Value, start: u64,
) -> Result<IndexPart, IndexError> {
    if [expected.connection, expected.selection, expected.backend, expected.branch].contains(&0)
        || !text(&expected.cwd) || !text(&expected.session_path)
        || !text(session_id) || selection == 0 || selection > SAFE_INTEGER
        || !text(revision)
        || cursor.start > cursor.end || cursor.end > cursor.total || cursor.total > SAFE_INTEGER
        || match &cursor.leaf_id {
            None => cursor.total != 0,
            Some(id) => cursor.total == 0 || !text(id),
        }
    {
        return Err(IndexError::InvalidExpectation);
    }
    // The wire reader already accounts for each physical G1 frame. This Value
    // may be an assembled logical response; the retired metadata reserve must
    // neither reject it nor re-encode the whole index on every page.
    let envelope = value.as_object().ok_or(IndexError::InvalidEnvelope)?;
    let target = envelope.get("target").and_then(Value::as_object).ok_or(IndexError::InvalidEnvelope)?;
    if target.len() != 4 || target.get("cwd").and_then(Value::as_str) != Some(expected.cwd.as_str())
        || target.get("sessionPath").and_then(Value::as_str) != Some(expected.session_path.as_str())
        || target.get("sessionId").and_then(Value::as_str) != Some(session_id)
        || target.get("selectionRevision").and_then(integer) != Some(selection)
    {
        return Err(IndexError::TargetMismatch);
    }
    let source_revision = envelope.get("sourceRevision").and_then(Value::as_str)
        .filter(|s| text(s)).ok_or(IndexError::MissingSourceRevision)?;
    if source_revision != revision { return Err(IndexError::SourceRevisionMismatch); }
    let index = envelope.get("index").and_then(Value::as_object).ok_or(IndexError::InvalidIndex)?;
    if index.get("sessionPath").and_then(Value::as_str) != Some(expected.session_path.as_str()) {
        return Err(IndexError::TargetMismatch);
    }
    let total = index.get("totalEntries").and_then(integer).ok_or(IndexError::InvalidIndex)?;
    let leaf_id = match index.get("leafId") {
        Some(Value::Null) if total == 0 => None,
        Some(Value::String(id)) if total > 0 && text(id) => Some(id.clone()),
        _ => return Err(IndexError::InvalidIndex),
    };
    if total != cursor.total || leaf_id != cursor.leaf_id { return Err(IndexError::CursorMismatch); }
    let raw = index.get("landmarks").and_then(Value::as_array).ok_or(IndexError::InvalidIndex)?;
    if raw.len() as u64 > total { return Err(IndexError::InvalidIndex); }
    let mut ids = BTreeSet::new();
    let mut previous = None;
    let mut landmarks = Vec::with_capacity(raw.len());
    for (position, item) in raw.iter().enumerate() {
        let item = item.as_object().ok_or(IndexError::InvalidLandmark)?;
        let id = item.get("entryId").and_then(Value::as_str)
            .filter(|s| text(s)).ok_or(IndexError::InvalidLandmark)?;
        if !ids.insert(id) { return Err(IndexError::DuplicateEntryId); }
        let entry_index = item.get("entryIndex").and_then(integer).ok_or(IndexError::InvalidLandmark)?;
        let ordinal = item.get("ordinal").and_then(integer).ok_or(IndexError::InvalidLandmark)?;
        if entry_index >= total || previous.is_some_and(|p| entry_index <= p)
            || ordinal != start + position as u64 + 1 || ordinal > entry_index + 1
        {
            return Err(IndexError::InvalidLandmark);
        }
        let snippet = item.get("snippet").and_then(Value::as_str)
            .filter(|s| !s.contains('\0') && s.encode_utf16().count() <= SNIPPET_UNITS).ok_or(IndexError::InvalidLandmark)?;
        let message_timestamp = match item.get("messageTimestamp") {
            None => None,
            Some(value) => Some(value.as_f64().filter(|n| n.is_finite() && n.abs() <= DATE_LIMIT)
                .ok_or(IndexError::InvalidLandmark)?),
        };
        // timestamp is the entry append clock; deliberately never read as a
        // fallback. responseSnippet/other metadata likewise have no projection.
        landmarks.push(Landmark { entry_id: id.to_owned(), entry_index, ordinal,
            snippet: snippet.to_owned(), message_timestamp });
        previous = Some(entry_index);
    }
    Ok(IndexPart { landmarks, total, leaf_id, source_revision: source_revision.to_owned() })
}

/// Private accumulation: only a complete, contiguous index is published to the rail.
/// The frame budget applies to each part, never to the assembled index.
#[derive(Default)]
pub struct IndexPager {
    index: Option<IndexPart>,
    ids: BTreeSet<String>,
    total: Option<u64>,
    next: u64,
}
impl IndexPager {
    pub fn cursor(&self) -> u64 { self.next }
    pub(crate) fn append_frozen(&mut self, expected: &ChatScope, session_id: &str, revision: &str,
        cursor: &HistoryCursor, value: &Value,
    ) -> Result<Option<HistoryIndex>, IndexError> {
        // This request always supplied an explicit page cursor. An old
        // unpaginated envelope cannot certify that we received the whole rail.
        if value.get("indexPage").is_none() { return Err(IndexError::InvalidIndex); }
        self.append(expected, session_id, expected.selection, revision, cursor, value)
    }
    pub fn append(&mut self, expected: &ChatScope, session_id: &str, selection: u64,
        revision: &str, cursor: &HistoryCursor, value: &Value,
    ) -> Result<Option<HistoryIndex>, IndexError> {
        let part = project_index_part(expected, session_id, selection, revision, cursor, value, self.next)?;
        // Older single-frame fixtures remain supported at offset zero.
        let (start, end, total) = match value.get("indexPage") {
            None if self.next == 0 => (0, part.landmarks.len() as u64, part.landmarks.len() as u64),
            Some(page) => (
                page.get("start").and_then(integer).ok_or(IndexError::InvalidIndex)?,
                page.get("end").and_then(integer).ok_or(IndexError::InvalidIndex)?,
                page.get("total").and_then(integer).ok_or(IndexError::InvalidIndex)?,
            ),
            _ => return Err(IndexError::InvalidIndex),
        };
        if start != self.next || end < start || end > total || total > cursor.total
            || end - start != part.landmarks.len() as u64 || (end < total && end == start)
            || self.total.is_some_and(|old| old != total)
            || self.index.as_ref().is_some_and(|old| old.source_revision != part.source_revision
                || old.total != part.total || old.leaf_id != part.leaf_id
                || old.landmarks.last().zip(part.landmarks.first()).is_some_and(|(a, b)| a.entry_index >= b.entry_index))
            || part.landmarks.iter().any(|item| self.ids.contains(&item.entry_id))
        { return Err(IndexError::InvalidIndex); }
        self.ids.extend(part.landmarks.iter().map(|item| item.entry_id.clone()));
        if let Some(index) = self.index.as_mut() { index.landmarks.extend(part.landmarks); }
        else { self.index = Some(part); }
        self.total = Some(total);
        self.next = end;
        Ok(if end == total { self.index.take().map(IndexPart::publish) } else { None })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn scope() -> ChatScope {
        ChatScope { connection: 1, selection: 2, backend: 3, branch: 4,
            cwd: "/work".into(), session_path: "/sdk/a.jsonl".into() }
    }
    fn cursor() -> HistoryCursor {
        HistoryCursor { start: 2, end: 4, total: 4, leaf_id: Some("real-leaf".into()) }
    }
    fn response() -> Value {
        json!({"target":{"cwd":"/work","sessionPath":"/sdk/a.jsonl","sessionId":"real-session","selectionRevision":7},
            "sourceRevision":"opaque:source", "index":{"sessionPath":"/sdk/a.jsonl","leafId":"real-leaf","totalEntries":4,
            "landmarks":[{"entryId":"real-user-a","entryIndex":0,"ordinal":1,"snippet":"a","timestamp":"append-clock"},
                {"entryId":"real-user-b","entryIndex":2,"ordinal":2,"snippet":"b","messageTimestamp":1234.5,"timestamp":"another-clock"}]}})
    }
    fn project(value: &Value) -> Result<HistoryIndex, IndexError> {
        project_index(&scope(), "real-session", 7, "opaque:source", &cursor(), value)
    }
    #[test]
    fn frozen_index_accepts_a_real_frame_above_the_retired_metadata_reserve() {
        let mut value = response();
        let mut rows: Vec<_> = (0..4096).map(|i| json!({
            "entryId": format!("user-{i}"), "entryIndex": i, "ordinal": i + 1,
            "snippet": "字".repeat(160),
        })).collect();
        value["index"]["totalEntries"] = json!(4096);
        value["index"]["leafId"] = json!("leaf");
        let (mut low, mut high) = (0, rows.len());
        while low < high {
            let mid = (low + high + 1) / 2;
            value["index"]["landmarks"] = json!(&rows[..mid]);
            if serde_json::to_vec(&value).unwrap().len() <= 1024 * 1024 - 1024 { low = mid; }
            else { high = mid - 1; }
        }
        rows.truncate(low);
        value["index"]["landmarks"] = json!(rows);
        let bytes = serde_json::to_vec(&value).unwrap().len();
        assert!(bytes > 1024 * 1024 - 16 * 1024);
        assert!(bytes < 1024 * 1024);
        value["indexPage"] = json!({"start":0,"end":rows.len(),"total":rows.len()});
        let cursor = HistoryCursor { start: 0, end: 4096, total: 4096, leaf_id: Some("leaf".into()) };
        let mut pager = IndexPager::default();
        let start = std::time::Instant::now();
        let index = pager.append_frozen(&scope(), "real-session", "opaque:source", &cursor, &{
            value["target"]["selectionRevision"] = json!(scope().selection);
            value
        }).unwrap().unwrap();
        eprintln!("frozen index: {bytes} bytes, {} rows, {:?}", index.landmarks.len(), start.elapsed());
        assert_eq!(index.landmarks.len(), rows.len());
    }

    #[test]
    fn private_pager_commits_only_complete_contiguous_real_landmarks() {
        let full = response();
        let mut first = full.clone();
        first["index"]["landmarks"] = json!([full["index"]["landmarks"][0]]);
        first["indexPage"] = json!({"start":0,"end":1,"total":2});
        let mut second = full.clone();
        second["index"]["landmarks"] = json!([full["index"]["landmarks"][1]]);
        second["indexPage"] = json!({"start":1,"end":2,"total":2});
        let mut pager = IndexPager::default();
        assert!(pager.append(&scope(), "real-session", 7, "opaque:source", &cursor(), &first).unwrap().is_none());
        assert_eq!(pager.cursor(), 1);
        let mut changed = second.clone();
        changed["sourceRevision"] = json!("changed-source");
        assert_eq!(pager.append(&scope(), "real-session", 7, "opaque:source", &cursor(), &changed).unwrap_err(), IndexError::SourceRevisionMismatch);
        let index = pager.append(&scope(), "real-session", 7, "opaque:source", &cursor(), &second).unwrap().unwrap();
        assert_eq!(index.landmarks.iter().map(|mark| mark.entry_id.as_str()).collect::<Vec<_>>(), vec!["real-user-a", "real-user-b"]);
        assert_eq!(index.landmarks[1].entry_index, 2);
        assert_eq!(index.landmarks[1].ordinal, 2);
    }
    #[test]
    fn exact_scope_and_aba_selection_are_required() {
        for field in ["cwd", "sessionPath", "sessionId"] {
            let mut value = response();
            value["target"][field] = json!("other");
            assert_eq!(project(&value).unwrap_err(), IndexError::TargetMismatch);
        }
        assert_eq!(project_index(&scope(), "real-session", 8, "opaque:source", &cursor(), &response()).unwrap_err(), IndexError::TargetMismatch);
        let mut expected = scope();
        expected.connection = 0;
        assert_eq!(project_index(&expected, "real-session", 7, "opaque:source", &cursor(), &response()).unwrap_err(), IndexError::InvalidExpectation);
        let mut value = response();
        value["index"]["sessionPath"] = json!("/sdk/b.jsonl");
        assert_eq!(project(&value).unwrap_err(), IndexError::TargetMismatch);
    }
    #[test]
    fn duplicate_unsafe_and_out_of_order_landmarks_reject_atomically() {
        let mut value = response();
        value["index"]["landmarks"][1]["entryId"] = json!("real-user-a");
        assert_eq!(project(&value).unwrap_err(), IndexError::DuplicateEntryId);
        for (field, number) in [("entryIndex", SAFE_INTEGER + 1), ("entryIndex", 0), ("entryIndex", 4), ("ordinal", 3)] {
            let mut value = response();
            value["index"]["landmarks"][1][field] = json!(number);
            assert_eq!(project(&value).unwrap_err(), IndexError::InvalidLandmark);
        }
    }
    #[test]
    fn selected_page_revision_leaf_and_total_must_match() {
        for (field, replacement) in [("leafId", json!("other-leaf")), ("totalEntries", json!(5))] {
            let mut value = response();
            value["index"][field] = replacement;
            assert_eq!(project(&value).unwrap_err(), IndexError::CursorMismatch);
        }
        let mut value = response();
        value["sourceRevision"] = json!("other-source");
        assert_eq!(project(&value).unwrap_err(), IndexError::SourceRevisionMismatch);
    }
    #[test]
    fn missing_sdk_clock_stays_unknown_and_empty_index_retains_total() {
        let mut value = response();
        let index = project(&value).unwrap();
        assert_eq!(index.landmarks[0].message_timestamp, None);
        assert_eq!(index.landmarks[1].message_timestamp, Some(1234.5));
        value["index"]["landmarks"] = json!([]);
        assert_eq!(project(&value).unwrap().total, 4);
        value["index"]["totalEntries"] = json!(0);
        value["index"]["leafId"] = Value::Null;
        let empty = HistoryCursor { start: 0, end: 0, total: 0, leaf_id: None };
        assert!(project_index(&scope(), "real-session", 7, "opaque:source", &empty, &value).unwrap().leaf_id.is_none());
        value = response();
        value["index"]["landmarks"][0]["messageTimestamp"] = Value::Null;
        assert_eq!(project(&value).unwrap_err(), IndexError::InvalidLandmark);
    }
    #[test]
    fn utf16_nul_and_source_identity_are_checked_without_a_logical_response_byte_gate() {
        let mut value = response();
        value["index"]["landmarks"][0]["snippet"] = json!("😀".repeat(80));
        assert!(project(&value).is_ok());
        value["index"]["landmarks"][0]["snippet"] = json!("😀".repeat(81));
        assert_eq!(project(&value).unwrap_err(), IndexError::InvalidLandmark);
        value = response();
        value["index"]["landmarks"][0]["entryId"] = json!("id\0hidden");
        assert_eq!(project(&value).unwrap_err(), IndexError::InvalidLandmark);
        value = response();
        value["sourceRevision"] = json!("😀".repeat(257));
        assert_eq!(project(&value).unwrap_err(), IndexError::SourceRevisionMismatch);
        value = response();
        value["index"]["landmarks"][0]["entryId"] = json!("id".repeat(500));
        assert!(project(&value).is_ok());
        value = response();
        value["ignored"] = json!("x".repeat(1024 * 1024));
        assert!(project(&value).is_ok(), "unknown logical response fields are discarded without re-encoding");
    }
}
