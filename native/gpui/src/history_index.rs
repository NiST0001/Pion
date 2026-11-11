//! Atomic, display-only projection of NativeHistoryIndexResponse.
//! The server verifies the actual header ID and source; target matching here is
//! display provenance, not filesystem authority. Callers must first validate the
//! live ChatScope/request ticket (including A→B→A epochs), then use the selected
//! page's frozen revision/cursor. Local epochs never come from response JSON.
//! Decode raw bytes with agent_wire::parse_json to reject duplicate JSON keys.
//! No IDs, revisions, SDK clocks or execution state are synthesized.
use std::collections::BTreeSet;
use serde_json::Value;
use crate::chat_state::ChatScope;
use crate::history_projection::HistoryCursor;

const SAFE_INTEGER: u64 = 9_007_199_254_740_991;
const RESPONSE_BYTES: usize = 1024 * 1024 - 16 * 1024;
// The reader supplies a display snippet of at most 160 UTF-16 units. Oversized
// snippets reject the entire projection; identities and text are never clipped.
const SNIPPET_UNITS: usize = 160;
const DATE_LIMIT: f64 = 8_640_000_000_000_000.0;

#[derive(Clone, Debug)]
pub struct HistoryIndex {
    pub landmarks: Vec<Landmark>,
    /// Physical selected-branch entries, including unsupported/non-user entries.
    pub total: u64,
    pub leaf_id: Option<String>,
    pub source_revision: String,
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

fn text(value: &str, limit: usize, empty: bool) -> bool {
    (empty || !value.is_empty()) && !value.contains('\0') && value.encode_utf16().count() <= limit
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
    if [expected.connection, expected.selection, expected.backend, expected.branch].contains(&0)
        || !text(&expected.cwd, 4096, false) || !text(&expected.session_path, 4096, false)
        || !text(session_id, 512, false) || selection == 0 || selection > SAFE_INTEGER
        || !text(revision, 512, false)
        || cursor.start > cursor.end || cursor.end > cursor.total || cursor.total > SAFE_INTEGER
        || match &cursor.leaf_id {
            None => cursor.total != 0,
            Some(id) => cursor.total == 0 || !text(id, 512, false),
        }
    {
        return Err(IndexError::InvalidExpectation);
    }
    // encode also applies the shared frame budget to callers supplying a Value.
    let frame = crate::agent_wire::encode(value).map_err(|_| IndexError::Budget)?;
    if frame.len().saturating_sub(4) > RESPONSE_BYTES { return Err(IndexError::Budget); }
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
        .filter(|s| text(s, 512, false)).ok_or(IndexError::MissingSourceRevision)?;
    if source_revision != revision { return Err(IndexError::SourceRevisionMismatch); }
    let index = envelope.get("index").and_then(Value::as_object).ok_or(IndexError::InvalidIndex)?;
    if index.get("sessionPath").and_then(Value::as_str) != Some(expected.session_path.as_str()) {
        return Err(IndexError::TargetMismatch);
    }
    let total = index.get("totalEntries").and_then(integer).ok_or(IndexError::InvalidIndex)?;
    let leaf_id = match index.get("leafId") {
        Some(Value::Null) if total == 0 => None,
        Some(Value::String(id)) if total > 0 && text(id, 512, false) => Some(id.clone()),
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
            .filter(|s| text(s, 512, false)).ok_or(IndexError::InvalidLandmark)?;
        if !ids.insert(id) { return Err(IndexError::DuplicateEntryId); }
        let entry_index = item.get("entryIndex").and_then(integer).ok_or(IndexError::InvalidLandmark)?;
        let ordinal = item.get("ordinal").and_then(integer).ok_or(IndexError::InvalidLandmark)?;
        if entry_index >= total || previous.is_some_and(|p| entry_index <= p)
            || ordinal != position as u64 + 1 || ordinal > entry_index + 1
        {
            return Err(IndexError::InvalidLandmark);
        }
        let snippet = item.get("snippet").and_then(Value::as_str)
            .filter(|s| text(s, SNIPPET_UNITS, true)).ok_or(IndexError::InvalidLandmark)?;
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
    Ok(HistoryIndex { landmarks, total, leaf_id, source_revision: source_revision.to_owned() })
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
    fn utf16_nul_and_response_budgets_are_enforced() {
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
        assert_eq!(project(&value).unwrap_err(), IndexError::MissingSourceRevision);
        value = response();
        value["ignored"] = json!("x".repeat(RESPONSE_BYTES));
        assert_eq!(project(&value).unwrap_err(), IndexError::Budget);
    }
}
