//! CPU-only, atomic display projection of the proposed session.entries envelope.
//! The producer is not wired yet. The service/caller must verify source provenance,
//! connection/backend/branch ownership and the request ticket before calling this.
//! Matching JSON target fields is not authorization. Decode bytes with
//! agent_wire::parse_json first (in particular, Value cannot detect duplicate keys).
//! No SDK revision, ID, clock, execution, permission, task or usage is synthesized.
use std::collections::{BTreeMap, BTreeSet};
use crate::conversation_time::MessageTime;
use serde_json::Value;
use crate::chat_state::{ChatScope, Entry, EntryId, HistoryWindow, Role};

const SAFE_INTEGER: u64 = 9_007_199_254_740_991;

/// Pane-local row admission only. Time is monotonic elapsed milliseconds, never
/// a message timestamp. Membership/geometry is supplied by the owning pane.
/// Keep this separate from the immutable entry/source identity and parser tree.
#[derive(Clone, Copy, Debug)]
#[doc(hidden)]
pub struct VisibleRowReveal {
    live: bool,
    queued: u64,
    start: Option<u64>,
    complete: bool,
}
impl VisibleRowReveal {
    pub fn pending(live: bool, now: u64) -> Self {
        Self { live, queued: now, start: None, complete: false }
    }
    pub fn finish(&mut self) { self.complete = true; }
    pub fn pending_admission(&self) -> bool { !self.complete && self.start.is_none() }
    pub fn start(&self) -> Option<u64> { self.start }
    pub fn tail(&self) -> Option<u64> {
        if self.complete { None } else { self.start.map(|start| start.saturating_add(if self.live { 40 } else { 20 })) }
    }
    pub fn admit(&mut self, now: u64, tail: u64) -> u64 {
        if self.complete { return now; }
        let cap = if self.live { 360 } else { 180 };
        // Actual waiting uses the original origin, including frame-budget waits.
        // Expired budgets admit immediately, without renewing a delay per frame.
        let start = *self.start.get_or_insert(tail.min(self.queued.saturating_add(cap)).max(now));
        start.saturating_add(if self.live { 40 } else { 20 })
    }
    pub fn opacity(&self, now: u64) -> f32 {
        if self.complete { return 1.; }
        let Some(start) = self.start else { return 0.; };
        (now.saturating_sub(start) as f32 / if self.live { 560. } else { 280. }).clamp(0., 1.)
    }
    pub fn retire_finished(&mut self, now: u64) -> bool {
        if self.start.is_some() && self.opacity(now) >= 1. { self.complete = true; }
        self.complete
    }
}


/// Local display capability, captured from an admitted SDK history row. These
/// counters are UI incarnations, never SDK clocks/revisions or authorization.
/// Keep this receipt private to the native process; only target/url enter G1.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResourceReceipt {
    pub target: Value,
    pub entry_id: String,
    pub branch_leaf: Option<String>,
    pub source_revision: String,
    pub connection_epoch: u64,
    pub view_epoch: u64,
    pub selection: u64,
    pub row_key: u64,
    pub row_revision: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HistoryResourceIntent {
    PreviewImage { receipt: ResourceReceipt, url: String },
    OpenLink { receipt: ResourceReceipt, url: String },
}
impl HistoryResourceIntent {
    pub fn receipt(&self) -> &ResourceReceipt {
        match self { Self::PreviewImage { receipt, .. } | Self::OpenLink { receipt, .. } => receipt }
    }
}
/// Conservative UI admission only. The host rechecks URL parsing, selected
/// owner and private-fetch destination policy before any actual request.
pub fn resource_url(url: &str) -> bool {
    let authority = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"))
        .and_then(|rest| rest.split(['/', '?', '#']).next());
    url.len() <= 4096 && !url.chars().any(|c| c.is_control() || c.is_whitespace() || c == '\\')
        && authority.is_some_and(|host| !host.is_empty() && !host.contains('@'))
}

/// Display-only SDK identities. Call and result source entries stay distinct;
/// no tool invocation, completion, permission or usage is inferred from text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolCallReceipt {
    pub entry_id: String, pub call_id: String, pub name: String,
    pub result_entry_id: Option<String>, pub result: Option<String>, pub is_error: Option<bool>,
}
/// Pure projection, called only after the owning history ticket is accepted.
/// The producer keeps original SDK content[].id and toolResult.toolCallId.
pub fn tool_receipts(envelope: &Value) -> Result<Vec<ToolCallReceipt>> {
    let Some(entries) = envelope["page"]["entries"].as_array() else { return Ok(Vec::new()); };
    let mut results = BTreeMap::new();
    let mut bytes = 0usize;
    for entry in entries {
        let message = &entry["message"];
        if message["role"].as_str() != Some("toolResult") { continue; }
        let Some(call) = message["toolCallId"].as_str().filter(|id| bounded_string(id, 512)) else { continue; };
        let Some(id) = entry["id"].as_str().filter(|id| bounded_string(id, 512)) else { continue; };
        // Duplicate call receipts are ambiguous, never last-writer-wins.
        if results.contains_key(call) { results.insert(call, None); continue; }
        let body = match &message["content"] {
            Value::String(text) => text.clone(),
            Value::Array(parts) => parts.iter().filter(|part| part["type"].as_str() == Some("text"))
                .filter_map(|part| part["text"].as_str()).collect::<String>(),
            _ => continue,
        };
        bytes = bytes.checked_add(body.len()).ok_or(ProjectionError::Budget)?;
        if body.len() > 256 * 1024 || bytes > 1024 * 1024 { return Err(ProjectionError::Budget); }
        results.insert(call, Some((id.to_owned(), body, message["isError"].as_bool())));
    }
    let mut calls = Vec::new();
    let mut seen = BTreeSet::new();
    for entry in entries {
        if entry["message"]["role"].as_str() != Some("assistant") { continue; }
        let Some(id) = entry["id"].as_str().filter(|id| bounded_string(id, 512)) else { continue; };
        let Some(parts) = entry["message"]["content"].as_array() else { continue; };
        for part in parts {
            if part["type"].as_str() != Some("toolCall") { continue; }
            let (Some(call), Some(name)) = (part["id"].as_str().filter(|id| bounded_string(id, 512)),
                part["name"].as_str().filter(|name| bounded_string(name, 512))) else { continue; };
            if !seen.insert(call) { continue; }
            let result = results.get(call).and_then(Option::as_ref);
            calls.push(ToolCallReceipt { entry_id: id.to_owned(), call_id: call.to_owned(), name: name.to_owned(),
                result_entry_id: result.map(|result| result.0.clone()), result: result.map(|result| result.1.clone()),
                is_error: result.and_then(|result| result.2) });
            if calls.len() > 2048 { return Err(ProjectionError::Budget); }
        }
    }
    Ok(calls)
}

/// Linear earliest-unused identity reconciliation, including merge/split pages.
/// A duplicated ID chooses the earliest old group once, in original order.
pub fn match_tool_groups(old: &[Vec<String>], new: &[Vec<String>]) -> Vec<Option<usize>> {
    let mut index: std::collections::HashMap<&str, std::collections::VecDeque<usize>> = std::collections::HashMap::new();
    for (group, ids) in old.iter().enumerate() { for id in ids {
        index.entry(id.as_str()).or_default().push_back(group);
    } }
    let mut used = vec![false; old.len()];
    new.iter().map(|ids| {
        let mut earliest = None;
        for id in ids {
            if let Some(queue) = index.get_mut(id.as_str()) {
                while queue.front().is_some_and(|group| used[*group]) { queue.pop_front(); }
                if let Some(group) = queue.front() { earliest = Some(earliest.map_or(*group, |prior: usize| prior.min(*group))); }
            }
        }
        if let Some(group) = earliest { used[group] = true; }
        earliest
    }).collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryCursor {
    pub start: u64,
    pub end: u64,
    pub total: u64,
    pub leaf_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unsupported {
    MissingEntryId,
    EntryType,
    MessageRole,
    Content,
    ContentBlock,
    Finality,
    /// Field values (including secrets or private widgets) are never retained.
    Fields { location: &'static str, count: usize },
    ToolResults { count: usize },
    TaskSnapshot,
    Mode,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectionNotice {
    /// Physical page-array index for diagnostics only; never an entry identity.
    pub entry_index: Option<usize>,
    pub unsupported: Unsupported,
}

#[derive(Debug)]
pub struct ProjectedHistory {
    pub window: HistoryWindow,
    /// User-only display evidence, admitted with the same successful history ticket.
    pub times: BTreeMap<EntryId, MessageTime>,
    pub tool_calls: Vec<ToolCallReceipt>,
    pub cursor: HistoryCursor,
    /// Opaque producer receipt; neither parsed nor derived from leaf/offset/text.
    pub source_revision: String,
    pub notices: Vec<ProjectionNotice>,
    pub input_entries: usize,
    pub skipped_entries: usize,
    /// Compatibility for legacy sources omitting a metadata suffix on implicit latest.
    pub omitted_suffix_entries: u64,
}
impl ProjectedHistory {
    /// A page consisting solely of unsupported entries remains distinguishable
    /// from a genuinely empty physical branch.
    pub fn is_empty_history(&self) -> bool { self.cursor.total == 0 }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProjectionError {
    InvalidExpectation,
    InvalidEnvelope,
    TargetMismatch,
    MissingSourceRevision,
    SourceRevisionMismatch,
    InvalidPage,
    InvalidDisplayReceipt,
    CursorMismatch,
    DuplicateEntryId,
    Budget,
}

type Result<T> = std::result::Result<T, ProjectionError>;
fn bounded_string(value: &str, limit: usize) -> bool {
    !value.is_empty() && !value.contains('\0') && value.encode_utf16().count() <= limit
}
fn integer(value: &Value) -> Option<u64> { value.as_u64().filter(|n| *n <= SAFE_INTEGER) }
fn notice(out: &mut Vec<ProjectionNotice>, index: Option<usize>, unsupported: Unsupported) {
    out.push(ProjectionNotice { entry_index: index, unsupported });
}
fn extra_fields(value: &Value, allowed: &[&str], location: &'static str, index: Option<usize>, out: &mut Vec<ProjectionNotice>) {
    if let Some(map) = value.as_object() {
        let count = map.keys().filter(|key| !allowed.contains(&key.as_str())).count();
        if count > 0 { notice(out, index, Unsupported::Fields { location, count }); }
    }
}

/// Strict host display receipt, shared with the live projection. It carries no
/// identity/finality authority; the listed fields must actually be string clips.
pub(crate) fn display_clipped(value: &Value) -> std::result::Result<bool, ()> {
    let Some(receipt) = value.get("_pionDisplayTruncation") else { return Ok(false); };
    let object = receipt.as_object().ok_or(())?;
    let fields = receipt["fields"].as_array().ok_or(())?;
    if object.len() != 4 || receipt["version"].as_u64() != Some(1)
        || receipt["displayOnly"].as_bool() != Some(true) || receipt["truncated"].as_bool() != Some(true)
        || fields.is_empty() || fields.len() > 8 { return Err(()); }
    let mut seen = BTreeSet::new();
    for field in fields {
        let field = field.as_str().ok_or(())?;
        if !matches!(field, "content" | "text" | "body" | "delta" | "thinking" | "errorMessage" | "snapshotMessage")
            || !seen.insert(field) || !value.get(field).is_some_and(Value::is_string) { return Err(()); }
    }
    Ok(true)
}

/// Main's display-loss marker names independent fields. Auxiliary tool/detail
/// loss leaves complete text (including an empty final) authoritative.
pub(crate) fn live_field_clipped(value: &Value, field: &str) -> bool {
    value["_pionLiveTruncatedFields"].as_array().is_some_and(|fields|
        fields.iter().any(|value| value.as_str() == Some(field)))
}
pub(crate) fn display_field_clipped(value: &Value, field: &str) -> std::result::Result<bool, ()> {
    Ok(display_clipped(value)? && value["_pionDisplayTruncation"]["fields"].as_array().unwrap()
        .iter().any(|value| value.as_str() == Some(field)))
}

/// `expected_before=None` means the implicit latest window; only legacy sources
/// may omit its metadata suffix. Explicit cursors require every physical slot.
/// Freeze `expected_limit` (1..=200) from the request alongside its cursor.
/// Pin the returned opaque source revision on
/// subsequent reads; a changed branch needs a new caller-owned request intent.
/// Local ChatScope epochs remain caller-owned and are never read from the page.
pub fn project_history(
    expected: &ChatScope,
    expected_session_id: &str,
    selection_revision: u64,
    expected_source_revision: Option<&str>,
    expected_before: Option<u64>,
    expected_limit: u64,
    value: &Value,
) -> Result<ProjectedHistory> {
    if [expected.connection, expected.selection, expected.backend, expected.branch].contains(&0)
        || !bounded_string(&expected.cwd, 4096) || !bounded_string(&expected.session_path, 4096)
        || !bounded_string(expected_session_id, 512) || selection_revision == 0 || selection_revision > SAFE_INTEGER
        || expected_source_revision.is_some_and(|s| !bounded_string(s, 512))
        || expected_before.is_some_and(|n| n > SAFE_INTEGER)
        || !(1..=200).contains(&expected_limit) {
        return Err(ProjectionError::InvalidExpectation);
    }
    // Reuse the wire frame byte ceiling even for callers supplying a Value.
    crate::agent_wire::encode(value).map_err(|_| ProjectionError::Budget)?;
    let envelope = value.as_object().ok_or(ProjectionError::InvalidEnvelope)?;
    let target = envelope.get("target").and_then(Value::as_object).ok_or(ProjectionError::InvalidEnvelope)?;
    if target.len() != 4 || target.get("cwd").and_then(Value::as_str) != Some(expected.cwd.as_str())
        || target.get("sessionPath").and_then(Value::as_str) != Some(expected.session_path.as_str())
        || target.get("sessionId").and_then(Value::as_str) != Some(expected_session_id)
        || target.get("selectionRevision").and_then(integer) != Some(selection_revision) {
        return Err(ProjectionError::TargetMismatch);
    }
    let revision = envelope.get("sourceRevision").and_then(Value::as_str)
        .filter(|s| bounded_string(s, 512)).ok_or(ProjectionError::MissingSourceRevision)?;
    if expected_source_revision.is_some_and(|expected| expected != revision) {
        return Err(ProjectionError::SourceRevisionMismatch);
    }
    let page = envelope.get("page").filter(|p| p.is_object()).ok_or(ProjectionError::InvalidPage)?;
    let entries = page["entries"].as_array().ok_or(ProjectionError::InvalidPage)?;
    let tools = page["toolResults"].as_array().ok_or(ProjectionError::InvalidPage)?;
    let start = integer(&page["start"]).ok_or(ProjectionError::InvalidPage)?;
    let end = integer(&page["end"]).ok_or(ProjectionError::InvalidPage)?;
    let total = integer(&page["total"]).ok_or(ProjectionError::InvalidPage)?;
    if start > end || end > total || end - start > expected_limit
        || entries.len() as u64 > end - start || entries.len() as u64 > expected_limit {
        return Err(ProjectionError::InvalidPage);
    }
    if end != expected_before.unwrap_or(total) { return Err(ProjectionError::CursorMismatch); }
    // Legacy-source compatibility only: implicit latest may omit a metadata suffix.
    if expected_before.is_some() && entries.len() as u64 != end - start {
        return Err(ProjectionError::CursorMismatch);
    }
    let leaf_id = match page.get("leafId") {
        Some(Value::Null) if total == 0 => None,
        Some(Value::String(id)) if total > 0 && bounded_string(id, 512) => Some(id.clone()),
        _ => return Err(ProjectionError::InvalidPage),
    };
    if !matches!(page["mode"].as_str(), Some("build" | "plan")) { return Err(ProjectionError::InvalidPage); }
    if page.get("taskSnapshot").is_some_and(|tasks| !tasks.is_array()) { return Err(ProjectionError::InvalidPage); }
    let mut notices = Vec::new();
    extra_fields(value, &["target", "sourceRevision", "page"], "envelope", None, &mut notices);
    extra_fields(page, &["entries", "toolResults", "taskSnapshot", "start", "end", "total", "leafId", "mode"], "page", None, &mut notices);
    if !tools.is_empty() { notice(&mut notices, None, Unsupported::ToolResults { count: tools.len() }); }
    if page.get("taskSnapshot").is_some() { notice(&mut notices, None, Unsupported::TaskSnapshot); }
    notice(&mut notices, None, Unsupported::Mode);
    let mut ids = BTreeSet::new();
    let mut projected = Vec::new();
    let mut times = BTreeMap::new();
    let mut bytes = 0usize;
    for (index, raw) in entries.iter().enumerate() {
        // Even non-displayable entries participate in actual-ID collision checks.
        let id = match raw.get("id").and_then(Value::as_str).filter(|s| bounded_string(s, 512)) {
            Some(id) => id,
            None => { notice(&mut notices, Some(index), Unsupported::MissingEntryId); continue; }
        };
        if !ids.insert(id) { return Err(ProjectionError::DuplicateEntryId); }
        if raw["type"].as_str() != Some("message") {
            notice(&mut notices, Some(index), Unsupported::EntryType); continue;
        }
        extra_fields(raw, &["type", "id", "parentId", "timestamp", "message"], "entry", Some(index), &mut notices);
        let message = &raw["message"];
        let role = match message["role"].as_str() {
            Some("user") => Role::User,
            Some("assistant") => Role::Assistant,
            _ => { notice(&mut notices, Some(index), Unsupported::MessageRole); continue; }
        };
        // Usage remains opaque. User SDK clocks enter a separate display table;
        // entry.timestamp and assistant clocks never provide a user/turn clock.
        extra_fields(message, &["role", "content", "timestamp", "stopReason", "errorMessage", "api", "provider", "model", "usage", "_pionTurnTiming", "_pionDisplayTruncation", "_pionLiveTruncatedFields"], "message", Some(index), &mut notices);
        let final_body = if role == Role::User { true } else {
            match message["stopReason"].as_str() {
                Some("stop" | "length" | "toolUse" | "error" | "aborted") => true,
                _ => { notice(&mut notices, Some(index), Unsupported::Finality); false }
            }
        };
        let mut truncated = display_field_clipped(message, "content").map_err(|_| ProjectionError::InvalidDisplayReceipt)?
            || live_field_clipped(message, "text");
        let text = match message.get("content") {
            Some(Value::String(text)) => text.clone(),
            Some(Value::Array(parts)) => {
                let mut text = String::new();
                let mut text_blocks = 0usize;
                for part in parts {
                    let part_clipped = display_clipped(part).map_err(|_| ProjectionError::InvalidDisplayReceipt)?;
                    if part["type"].as_str() == Some("text") {
                        truncated |= part_clipped;
                        if let Some(body) = part["text"].as_str() {
                            extra_fields(part, &["type", "text", "textSignature", "_pionDisplayTruncation"], "text block", Some(index), &mut notices);
                            text.push_str(body); text_blocks += 1;
                            continue;
                        }
                    }
                    // Known non-text payloads are unsupported display content,
                    // independent of whether the accompanying text is complete.
                    // Malformed/unknown blocks may conceal missing text.
                    let known_non_text = match part["type"].as_str() {
                        Some("thinking") => part["thinking"].is_string(),
                        Some("toolCall") => part["id"].is_string() && part["name"].is_string()
                            && part.get("arguments").is_none_or(Value::is_object),
                        Some("image") => part["data"].is_string() && part["mimeType"].is_string(),
                        _ => false,
                    };
                    if !known_non_text { truncated = true; }
                    notice(&mut notices, Some(index), Unsupported::ContentBlock);
                }
                // An explicit empty array is an actual empty body, including a
                // final empty assistant response. Image/tool-only is unsupported.
                if !parts.is_empty() && text_blocks == 0 && !parts.iter().any(|part|
                    part["type"].as_str() == Some("toolCall") && part["id"].is_string() && part["name"].is_string()) {
                    notice(&mut notices, Some(index), Unsupported::Content); continue;
                }
                text
            }
            _ => { notice(&mut notices, Some(index), Unsupported::Content); continue; }
        };
        bytes = bytes.checked_add(text.len()).ok_or(ProjectionError::Budget)?;
        if text.len() > 256 * 1024 || bytes > 1024 * 1024 { return Err(ProjectionError::Budget); }
        let entry_id = EntryId::Sdk(id.to_owned());
        if role == Role::User { times.insert(entry_id.clone(), MessageTime::from_message(message)); }
        projected.push(Entry { id: entry_id, role, text, final_body, truncated });
    }
    let tool_calls = tool_receipts(value)?;
    for call in &tool_calls {
        bytes = bytes.checked_add(call.result.as_ref().map_or(0, String::len)).ok_or(ProjectionError::Budget)?;
        if bytes > 1024 * 1024 { return Err(ProjectionError::Budget); }
    }
    let skipped_entries = entries.len() - projected.len();
    Ok(ProjectedHistory {
        window: HistoryWindow { entries: projected, has_newer: end < total }, times, tool_calls,
        cursor: HistoryCursor { start, end, total, leaf_id }, source_revision: revision.to_owned(),
        notices, input_entries: entries.len(), skipped_entries,
        omitted_suffix_entries: end - start - entries.len() as u64,
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn actual_tool_ids_join_results_and_keep_call_only_source_row() {
        let value = response(json!([
            {"type":"message","id":"assistant-entry","message":{"role":"assistant","stopReason":"toolUse",
                "content":[{"type":"toolCall","id":"sdk-call","name":"read","arguments":{}}]}},
            {"type":"message","id":"result-entry","message":{"role":"toolResult","toolCallId":"sdk-call",
                "isError":false,"content":[{"type":"text","text":"中文 result"}]}}
        ]));
        let projected = project(&value).unwrap();
        assert_eq!(projected.window.entries.len(), 1);
        assert_eq!(projected.tool_calls[0].entry_id, "assistant-entry");
        assert_eq!(projected.tool_calls[0].call_id, "sdk-call");
        assert_eq!(projected.tool_calls[0].result_entry_id.as_deref(), Some("result-entry"));
        assert_eq!(projected.tool_calls[0].result.as_deref(), Some("中文 result"));
    }
    #[test]
    fn earliest_unused_group_survives_merge_split_and_duplicate_call_ids() {
        let ids = |values: &[&str]| values.iter().map(|value| value.to_string()).collect::<Vec<_>>();
        let old = vec![ids(&["a", "shared"]), ids(&["b", "shared"]), ids(&["c"])];
        let new = vec![ids(&["shared", "c"]), ids(&["a", "b"]), ids(&["shared"]), ids(&["new"])];
        assert_eq!(super::match_tool_groups(&old, &new), vec![Some(0), Some(1), None, None]);
    }
    #[test]
    fn visible_row_clock_keeps_history_and_live_in_one_order() {
        let mut history = super::VisibleRowReveal::pending(false, 0);
        let mut live = super::VisibleRowReveal::pending(true, 0);
        let tail = history.admit(0, 0);
        assert_eq!(tail, 20);
        assert_eq!(live.admit(0, tail), 60);
        assert_eq!(history.opacity(140), 0.5);
        assert_eq!(live.opacity(300), 0.5);
        assert!(!live.retire_finished(579));
        assert!(live.retire_finished(580));
        assert_eq!(live.opacity(0), 1.);
    }
    #[test]
    fn visible_row_waiting_consumes_cap_without_shortening_the_fade() {
        let mut row = super::VisibleRowReveal::pending(false, 0);
        assert!(row.pending_admission());
        assert_eq!(row.opacity(1000), 0.);
        assert_eq!(row.admit(500, 800), 520);
        assert_eq!(row.opacity(640), 0.5);
        assert!(!row.retire_finished(779));
        assert!(row.retire_finished(780));
    }
    #[test]
    fn visible_row_readmission_preserves_existing_start_and_completion() {
        let mut row = super::VisibleRowReveal::pending(false, 10);
        assert_eq!(row.admit(20, 30), 50);
        assert_eq!(row.admit(100, 400), 50);
        assert_eq!(row.opacity(170), 0.5);
        row.finish();
        assert!(!row.pending_admission());
        assert_eq!(row.tail(), None);
    }

    use super::*;
    use serde_json::json;
    fn scope() -> ChatScope {
        ChatScope { connection: 1, selection: 2, backend: 3, branch: 4, cwd: "/work".into(), session_path: "/sdk/a.jsonl".into() }
    }
    fn response(entries: Value) -> Value {
        let count = entries.as_array().unwrap().len();
        json!({"target":{"cwd":"/work","sessionPath":"/sdk/a.jsonl","sessionId":"actual-session","selectionRevision":7},
            "sourceRevision":"opaque:branch-a", "page":{"entries":entries,"toolResults":[],"start":0,"end":count,"total":count,
            "leafId":if count == 0 { Value::Null } else { json!("actual-leaf") },"mode":"build"}})
    }
    fn project(value: &Value) -> Result<ProjectedHistory> {
        project_history(&scope(), "actual-session", 7, Some("opaque:branch-a"), None, 200, value)
    }
    #[test]
    fn sdk_user_clocks_are_separate_from_entry_and_assistant_clocks() {
        let value = response(json!([
            {"type":"message","id":"user","timestamp":"entry-clock","message":{"role":"user","timestamp":1000,"content":"hello",
                "_pionTurnTiming":{"startedAt":1000,"finishedAt":3000,"durationMs":2000,"outcome":"completed"}}},
            {"type":"message","id":"assistant","message":{"role":"assistant","timestamp":999999,"stopReason":"stop","content":"done"}}
        ]));
        let projected = project(&value).unwrap();
        assert_eq!(projected.times.len(), 1);
        let time = &projected.times[&EntryId::Sdk("user".into())];
        assert_eq!(time.timestamp, Some(1000.));
        assert_eq!(time.turn.as_ref().unwrap().as_ref().unwrap().finished_at, 3000.);
        assert!(!projected.times.contains_key(&EntryId::Sdk("assistant".into())));
    }
    fn clip(field: &str) -> Value {
        json!({"version":1,"displayOnly":true,"truncated":true,"fields":[field]})
    }
    #[test]
    fn display_clips_preserve_finality_and_user_time_without_authoritative_shortening() {
        for blocks in [false, true] {
            let mut message = json!({"role":"user","timestamp":1000,"content":"prefix",
                "_pionTurnTiming":{"startedAt":1000,"finishedAt":3000,"durationMs":2000,"outcome":"completed"}});
            if blocks { message["content"] = json!([{"type":"text","text":"prefix","_pionDisplayTruncation":clip("text")}]); }
            else { message["_pionDisplayTruncation"] = clip("content"); }
            let value = response(json!([{"type":"message","id":"user","message":message}]));
            let result = project(&value).unwrap();
            let row = &result.window.entries[0];
            assert_eq!(row.text, "prefix"); assert!(row.truncated); assert!(row.final_body);
            let time = &result.times[&row.id];
            assert_eq!(time.timestamp, Some(1000.));
            assert_eq!(time.turn.as_ref().unwrap().as_ref().unwrap().finished_at, 3000.);
            assert!(!result.notices.iter().any(|n| matches!(n.unsupported, Unsupported::Fields { .. })));
        }
    }
    #[test]
    fn main_display_loss_marks_text_only_and_preserves_actual_empty_finals() {
        for fields in [json!(["text", "error", "diff", "outputText", "subagentBatch"]),
            json!(["thinking"]), json!(["error", "diff", "outputText", "subagentBatch"]), json!([])] {
            let value = response(json!([{"type":"message","id":"assistant","message":{
                "role":"assistant","stopReason":"stop","content":[],"_pionLiveTruncatedFields":fields}}]));
            let projected = project(&value).unwrap();
            let entry = &projected.window.entries[0];
            assert!(entry.text.is_empty()); assert!(entry.final_body);
            assert_eq!(entry.truncated, fields.as_array().unwrap().iter().any(|field| field.as_str() == Some("text")));
            assert!(!projected.notices.iter().any(|notice| matches!(notice.unsupported, Unsupported::Fields { .. })));
        }
        let value = response(json!([{"type":"message","id":"assistant","message":{
            "role":"assistant","stopReason":"stop","content":[{"type":"text","text":"complete"},
                {"type":"thinking","thinking":"prefix","_pionDisplayTruncation":clip("thinking")}],
            "_pionLiveTruncatedFields":["thinking"]}}]));
        let projected = project(&value).unwrap();
        assert_eq!(projected.window.entries[0].text, "complete");
        assert!(!projected.window.entries[0].truncated);
    }
    #[test]
    fn malformed_display_receipts_reject_the_whole_page() {
        for marker in [Value::Null, json!({"version":2,"displayOnly":true,"truncated":true,"fields":["text"]}),
            json!({"version":1,"displayOnly":false,"truncated":true,"fields":["text"]}),
            json!({"version":1,"displayOnly":true,"truncated":false,"fields":["text"]}),
            json!({"version":1,"displayOnly":true,"truncated":true,"fields":["text","text"]}),
            json!({"version":1,"displayOnly":true,"truncated":true,"fields":["unknown"]}),
            json!({"version":1,"displayOnly":true,"truncated":true,"fields":[]}), clip("content")] {
            let value = response(json!([
                {"type":"message","id":"first","message":{"role":"user","content":"valid"}},
                {"type":"message","id":"bad","message":{"role":"assistant","stopReason":"stop","content":[
                    {"type":"text","text":"prefix","_pionDisplayTruncation":marker}]}}
            ]));
            assert_eq!(project(&value).unwrap_err(), ProjectionError::InvalidDisplayReceipt);
        }
        // A message-level receipt naming its array content lacks an actual string clip.
        let value = response(json!([{"type":"message","id":"bad","message":{"role":"user","content":[],
            "_pionDisplayTruncation":clip("content")}}]));
        assert_eq!(project(&value).unwrap_err(), ProjectionError::InvalidDisplayReceipt);
    }
    #[test]
    fn exact_target_revision_and_cursor_are_required() {
        let mut value = response(json!([]));
        value["target"]["selectionRevision"] = json!(6);
        assert_eq!(project(&value).unwrap_err(), ProjectionError::TargetMismatch);
        value["target"]["selectionRevision"] = json!(7);
        value.as_object_mut().unwrap().remove("sourceRevision");
        assert_eq!(project(&value).unwrap_err(), ProjectionError::MissingSourceRevision);
        value["sourceRevision"] = json!("different");
        assert_eq!(project(&value).unwrap_err(), ProjectionError::SourceRevisionMismatch);
        value["sourceRevision"] = json!("opaque:branch-a");
        assert_eq!(project_history(&scope(), "actual-session", 7, None, Some(1), 200, &value).unwrap_err(), ProjectionError::CursorMismatch);
    }
    #[test]
    fn source_revision_uses_512_utf16_units() {
        let mut value = response(json!([]));
        let revision = "😀".repeat(256);
        value["sourceRevision"] = json!(revision);
        assert!(project_history(&scope(), "actual-session", 7, Some(&revision), None, 1, &value).is_ok());
        let oversized = format!("{revision}x");
        value["sourceRevision"] = json!(oversized);
        assert_eq!(project_history(&scope(), "actual-session", 7, None, None, 1, &value).unwrap_err(), ProjectionError::MissingSourceRevision);
        assert_eq!(project_history(&scope(), "actual-session", 7, Some(&oversized), None, 1, &value).unwrap_err(), ProjectionError::InvalidExpectation);
    }
    #[test]
    fn frozen_limit_bounds_physical_window_and_entries() {
        let mut value = response(json!([{ "type":"custom", "id":"metadata" }]));
        for limit in [0, 201] {
            assert_eq!(project_history(&scope(), "actual-session", 7, None, None, limit, &value).unwrap_err(), ProjectionError::InvalidExpectation);
        }
        assert!(project_history(&scope(), "actual-session", 7, None, Some(1), 1, &value).is_ok());
        value["page"]["end"] = json!(2);
        value["page"]["total"] = json!(2);
        assert_eq!(project_history(&scope(), "actual-session", 7, None, None, 1, &value).unwrap_err(), ProjectionError::InvalidPage);
        value["page"]["entries"] = json!([{ "type":"custom", "id":"a" }, { "type":"custom", "id":"b" }]);
        assert_eq!(project_history(&scope(), "actual-session", 7, None, Some(2), 1, &value).unwrap_err(), ProjectionError::InvalidPage);
    }
    #[test]
    fn known_non_text_preserves_authoritative_empty_text_but_bad_blocks_clip() {
        let value = response(json!([
            {"type":"message","id":"known","message":{"role":"assistant","stopReason":"stop","content":[
                {"type":"text","text":"","textSignature":"opaque"},
                {"type":"thinking","thinking":"hidden"},
                {"type":"toolCall","id":"call","name":"read","arguments":{}},
                {"type":"image","data":"hidden","mimeType":"image/png"}
            ]}},
            {"type":"message","id":"unknown","message":{"role":"assistant","stopReason":"stop","content":[
                {"type":"text","text":""},{"type":"future"}
            ]}},
            {"type":"message","id":"bad","message":{"role":"assistant","stopReason":"stop","content":[
                {"type":"text","text":""},{"type":"thinking","thinking":42}
            ]}}
        ]));
        let result = project(&value).unwrap();
        assert_eq!(result.window.entries.len(), 3);
        let known = &result.window.entries[0];
        assert!(known.final_body); assert!(known.text.is_empty()); assert!(!known.truncated);
        assert!(result.window.entries[1].truncated); assert!(result.window.entries[2].truncated);
        assert_eq!(result.notices.iter().filter(|n| n.entry_index == Some(0)
            && n.unsupported == Unsupported::ContentBlock).count(), 3);
        assert!(!result.notices.iter().any(|n| n.entry_index == Some(0)
            && matches!(n.unsupported, Unsupported::Fields { location: "text block", .. })));
    }
    #[test]
    fn actual_ids_preserve_equal_text_empty_final_and_unknown_finality() {
        let value = response(json!([
            {"type":"message","id":"u","message":{"role":"user","content":"same"}},
            {"type":"message","id":"a","message":{"role":"assistant","content":[{"type":"text","text":"same"}]}},
            {"type":"message","id":"empty","message":{"role":"assistant","content":[],"stopReason":"stop"}}
        ]));
        let result = project(&value).unwrap();
        assert_eq!(result.window.entries.len(), 3);
        assert_eq!(result.window.entries[0].id, EntryId::Sdk("u".into()));
        assert_eq!(result.window.entries[1].id, EntryId::Sdk("a".into()));
        assert!(!result.window.entries[1].final_body);
        assert!(result.window.entries[2].final_body);
        assert_eq!(result.window.entries[2].text, "");
    }
    #[test]
    fn unsupported_pages_are_visible_and_partial_text_is_clipped() {
        let value = response(json!([
            {"type":"custom","id":"widget","customType":"private","data":{"secret":"hidden"}},
            {"type":"message","id":"tool","message":{"role":"toolResult","content":"hidden"}},
            {"type":"message","message":{"role":"user","content":"missing id"}},
            {"type":"message","id":"image","message":{"role":"user","content":[{"type":"image","data":"hidden"}]}}
        ]));
        let result = project(&value).unwrap();
        assert!(result.window.entries.is_empty()); assert!(!result.is_empty_history());
        assert_eq!(result.skipped_entries, 4);
        assert!(result.notices.iter().any(|n| n.unsupported == Unsupported::MissingEntryId));
        let mixed = response(json!([{"type":"message","id":"a","message":{"role":"assistant","stopReason":"stop",
            "content":[{"type":"text","text":"visible"},{"type":"toolCall","name":"never execute"}]}}]));
        let result = project(&mixed).unwrap();
        assert_eq!(result.window.entries[0].text, "visible"); assert!(result.window.entries[0].truncated);
    }
    #[test]
    fn duplicate_ids_fail_atomically_and_latest_metadata_suffix_keeps_physical_cursor() {
        let duplicate = response(json!([
            {"type":"message","id":"a","message":{"role":"user","content":"first"}},
            {"type":"custom","id":"a"}
        ]));
        assert_eq!(project(&duplicate).unwrap_err(), ProjectionError::DuplicateEntryId);
        let mut suffix = response(json!([]));
        suffix["page"]["end"] = json!(2); suffix["page"]["total"] = json!(2); suffix["page"]["leafId"] = json!("metadata");
        let result = project(&suffix).unwrap();
        assert!(!result.is_empty_history()); assert!(!result.window.has_newer);
        assert_eq!(result.cursor.end, 2);
        assert_eq!(project_history(&scope(), "actual-session", 7, None, Some(2), 200, &suffix).unwrap_err(), ProjectionError::CursorMismatch);
    }
}
