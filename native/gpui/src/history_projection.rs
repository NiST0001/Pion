//! CPU-only, atomic display projection of the proposed session.entries envelope.
//! The producer is not wired yet. The service/caller must verify source provenance,
//! connection/backend/branch ownership and the request ticket before calling this.
//! Matching JSON target fields is not authorization. Decode bytes with
//! agent_wire::parse_json first (in particular, Value cannot detect duplicate keys).
//! No SDK revision, ID, clock, execution, permission, task or usage is synthesized.
use std::collections::{BTreeMap, BTreeSet};
use crate::conversation_time::MessageTime;
use serde_json::Value;
use crate::chat_state::{ChatScope, Entry, EntryId, HistoryWindow, Role, ThinkingSummary};
use crate::history_user_images::{self, ImageBudget};
pub use crate::history_user_images::{ProjectedUserImage, ProjectedUserImages};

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

/// Ordinary system links have their own budget; private previews keep the
/// smaller resource URL and network policy. The host validates again.
pub fn external_url(value: &str) -> bool {
    let Some((scheme, rest)) = value.split_once("://") else { return false; };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    value.len() <= 8192 && (scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
        && !authority.is_empty() && !authority.contains('@')
        && !value.chars().any(|c| c.is_control() || c.is_whitespace() || c == '\\')
        && url::Url::parse(value).is_ok_and(|u| u.has_host() && u.username().is_empty() && u.password().is_none())
}

/// Display-only SDK identities. Call and result source entries stay distinct;
/// no tool invocation, completion, permission or usage is inferred from text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolCallReceipt {
    pub entry_id: String, pub call_id: String, pub name: String,
    pub result_entry_id: Option<String>, pub result: Option<String>, pub is_error: Option<bool>,
    /// Optional exact original path; never derived from output, command, or a clipped path.
    pub path: Option<String>,
    pub result_truncated: bool,
}

pub(crate) const TOOL_LIMIT: usize = 2048;
const TOOL_SUMMARY_BYTES: usize = 512;
const TOOL_OUTPUT_BYTES: usize = 2048;
const TOOL_OUTPUT_LINES: usize = 24;
const TOOL_OUTPUT_OMITTED: &str = "\n…（其余输出已省略）";
pub const TOOL_DETAIL_BYTES: usize = TOOL_OUTPUT_BYTES + TOOL_OUTPUT_OMITTED.len();

pub(crate) fn tool_id(value: &Value) -> Option<&str> {
    value.as_str().filter(|value| bounded_string(value, 512))
}

pub(crate) fn root_tool(value: &Value) -> bool {
    value.get("parentToolCallId").is_none_or(Value::is_null)
        && value.get("widgetKey").is_none() && value.get("widgetLines").is_none()
}

pub(crate) fn tool_path<'a>(part: &'a Value, name: &str) -> Option<&'a str> {
    if !matches!(name, "read" | "edit" | "write") { return None; }
    part.get("path").or_else(|| part["arguments"].get("path"))
        .and_then(Value::as_str).filter(|path| bounded_string(path, 1024))
}

/// A stripped content array and SDK details have no preview authority.
/// Only the host-owned field can supply inert text; legacy summaries remain
/// valid on their own. This check runs after the original identity join.
pub(crate) fn tool_detail(value: &Value) -> (Option<String>, bool) {
    let output = &value["_pionToolOutput"];
    let fallback = tool_summary(value);
    if root_tool(value)
        && fallback.0.as_deref().is_some_and(|summary| summary.starts_with("输出已省略（"))
        && matches!(value["toolName"].as_str(), Some("bash" | "powershell" | "read" | "grep" | "ls" | "find"))
        && value["isError"].as_bool().is_some_and(|error| !error || matches!(value["toolName"].as_str(), Some("bash" | "powershell")))
        && output.as_object().is_some_and(|object| object.len() == 3)
        && output["version"].as_u64() == Some(1)
        && let (Some(text), Some(omitted)) = (output["text"].as_str(), output["omitted"].as_bool())
        && text.len() <= TOOL_OUTPUT_BYTES && !text.trim().is_empty()
        && text.split('\n').count() <= TOOL_OUTPUT_LINES
        && !text.chars().any(|c| (c.is_control() && c != '\n') || matches!(c,
            '\u{00ad}' | '\u{061c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' |
            '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{fffd}' | '\u{fff9}'..='\u{fffb}'))
    {
        let mut detail = text.to_owned();
        if omitted { detail.push_str(TOOL_OUTPUT_OMITTED); }
        return (Some(detail), omitted);
    }
    fallback
}

/// Validate the host's optional metadata-only summary.
pub(crate) fn tool_summary(value: &Value) -> (Option<String>, bool) {
    let Some(text) = value["_pionToolSummary"].as_str().filter(|text| text.len() <= TOOL_SUMMARY_BYTES) else {
        return (None, false);
    };
    let omitted = text == "输出已省略" || text.strip_prefix("输出已省略（").and_then(|rest| rest.strip_suffix(" 段文本）"))
        .is_some_and(|count| count.parse::<u8>().is_ok_and(|n| (1..=128).contains(&n) && n.to_string() == count));
    let grep_no_match = text == "搜索报告：未找到匹配" && value["toolName"] == "grep" && value["isError"].as_bool() == Some(false);
    if omitted || text == "无输出" || grep_no_match { (Some(text.to_owned()), omitted) } else { (None, false) }
}

#[test]
fn tool_detail_checks_preview_and_preserves_legacy_fallback() {
    let mut result = serde_json::json!({"toolName":"read", "isError":false, "_pionToolSummary":"输出已省略（1 段文本）",
        "_pionToolOutput":{"version":1,"text":"first\nsecond","omitted":true}});
    assert_eq!(tool_detail(&result), (Some(format!("first\nsecond{TOOL_OUTPUT_OMITTED}")), true));
    for invalid in ["bad\u{1b}[31m".to_owned(), "中".repeat(700), "line\n".repeat(24)] {
        result["_pionToolOutput"]["text"] = invalid.into();
        assert_eq!(tool_detail(&result), tool_summary(&result));
    }
}

/// The producer keeps original SDK content[].id and toolResult.toolCallId.
/// `toolResults` sidecars have no independent call/entry placement authority.
pub fn tool_receipts(envelope: &Value) -> Result<Vec<ToolCallReceipt>> {
    check_frame_budget(envelope)?;
    let Some(entries) = envelope["page"]["entries"].as_array() else { return Ok(Vec::new()); };
    Ok(collect_tool_receipts(entries, true)?.0)
}

/// Within a physical page, only results following their assistant in the same
/// run of slots can join. Live append notices are not a physical branch slice.
pub(crate) fn collect_tool_receipts(entries: &[Value], physical: bool) -> Result<(Vec<ToolCallReceipt>, BTreeSet<String>)> {
    collect_tool_receipts_bounded(entries, physical, TOOL_LIMIT, false, true)
}

/// The assembled transfer has already rejected duplicate physical entry IDs
/// within and across chunks. Cross-chunk joins still check tool ID ambiguity.
pub(crate) fn collect_complete_tool_receipts(entries: &[Value]) -> Result<(Vec<ToolCallReceipt>, BTreeSet<String>)> {
    collect_tool_receipts_bounded(entries, true, usize::MAX, true, true)
}

fn collect_tool_receipts_bounded(entries: &[Value], physical: bool, limit: usize,
    unique_entries: bool, include_detail: bool) -> Result<(Vec<ToolCallReceipt>, BTreeSet<String>)> {
    let mut repeated_entries = BTreeSet::new();
    if !unique_entries {
        let mut entry_ids = BTreeSet::new();
        for entry in entries {
            if let Some(id) = tool_id(&entry["id"]) {
                if !entry_ids.insert(id) { repeated_entries.insert(id); }
            }
        }
    }
    let mut calls = Vec::new();
    let mut seen_calls = BTreeSet::new();
    let mut results = BTreeMap::new();
    let mut ambiguous = BTreeSet::new();
    let mut assistant = None;
    for entry in entries {
        let message = &entry["message"];
        let id = tool_id(&entry["id"]);
        if physical && entry["type"] != "message" {
            if matches!(entry["type"].as_str(), Some("compaction" | "branch_summary")) { assistant = None; }
            continue;
        }
        match message["role"].as_str() {
            Some("assistant") => {
                assistant = id;
                for part in message["content"].as_array().into_iter().flatten() {
                    if part["type"] != "toolCall" || !root_tool(message) || !root_tool(part) { continue; }
                    let Some(call) = tool_id(&part["id"]) else { continue; };
                    if !seen_calls.insert(call) { ambiguous.insert(call.to_owned()); }
                    if seen_calls.len() > limit { return Err(ProjectionError::Budget); }
                    let (Some(id), Some(name)) = (id, tool_id(&part["name"])) else { continue; };
                    if repeated_entries.contains(id) { ambiguous.insert(call.to_owned()); continue; }
                    // Only this narrow path field (or the original SDK path in a
                    // verified receipt) is allowed through; arguments stay opaque.
                    let path = include_detail.then(|| tool_path(part, name).map(str::to_owned)).flatten();
                    calls.push(ToolCallReceipt { entry_id: id.to_owned(), call_id: call.to_owned(), name: name.to_owned(),
                        result_entry_id: None, result: None, is_error: None, path, result_truncated: false });
                    if calls.len() > limit { return Err(ProjectionError::Budget); }
                }
            },
            Some("toolResult") if root_tool(message) => {
                let Some(call) = tool_id(&message["toolCallId"]) else { continue; };
                if results.insert(call, (assistant, id, message)).is_some()
                    || id.is_none_or(|id| repeated_entries.contains(id)) {
                    ambiguous.insert(call.to_owned());
                }
                if results.len() > limit { return Err(ProjectionError::Budget); }
            },
            _ if physical => assistant = None,
            _ => {},
        }
    }
    calls.retain_mut(|call| {
        if ambiguous.contains(&call.call_id) { return false; }
        if let Some((owner, id, message)) = results.get(call.call_id.as_str()) {
            if physical && *owner != Some(call.entry_id.as_str()) { return true; }
            if message.get("toolName").is_some_and(|name| tool_id(name) != Some(call.name.as_str())) {
                ambiguous.insert(call.call_id.clone());
                return false;
            }
            call.result_entry_id = id.map(str::to_owned);
            if include_detail { (call.result, call.result_truncated) = tool_detail(message); }
            call.is_error = message["isError"].as_bool();
        }
        true
    });
    Ok((calls, ambiguous))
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
    pub assistant_errors: BTreeMap<EntryId, &'static str>,
    /// User-only display evidence, admitted with the same successful history ticket.
    pub times: BTreeMap<EntryId, MessageTime>,
    pub thinking_summaries: BTreeMap<EntryId, ThinkingSummary>,
    pub user_images: BTreeMap<EntryId, ProjectedUserImages>,
    pub tool_images: BTreeMap<String, ProjectedToolImages>,
    pub tool_calls: Vec<ToolCallReceipt>,
    pub(crate) ambiguous_tool_calls: BTreeSet<String>,
    pub turn_file_changes: Vec<crate::turn_file_changes::HistoryTurnFileChanges>,
    pub cursor: HistoryCursor,
    /// Opaque producer receipt; neither parsed nor derived from leaf/offset/text.
    pub source_revision: String,
    pub notices: Vec<ProjectionNotice>,
    pub input_entries: usize,
    pub skipped_entries: usize,
    /// Compatibility for legacy sources omitting a metadata suffix on implicit latest.
    pub omitted_suffix_entries: u64,
}
/// Keyed by the enclosing SDK result entry, never an ID supplied in the DTO.
#[derive(Debug)]
pub struct ProjectedToolImages {
    pub assistant_entry_id: String,
    pub call_id: String,
    pub tool_name: Option<String>,
    pub images: ProjectedUserImages,
}

fn project_tool_images(
    entries: &[Value], ids: &BTreeSet<&str>, calls: &[ToolCallReceipt], ambiguous: &BTreeSet<String>,
    budget: &mut ImageBudget, starts_mid_branch: bool,
) -> BTreeMap<String, ProjectedToolImages> {
    let calls: BTreeMap<_, _> = calls.iter().map(|call| (call.call_id.as_str(), call)).collect();
    let mut before_boundary = starts_mid_branch;
    entries.iter().filter_map(|entry| {
        let message = &entry["message"];
        if matches!(entry["type"].as_str(), Some("compaction" | "branch_summary"))
            || (entry["type"] == "message" && message["role"] != "toolResult") {
            before_boundary = false;
        }
        if entry["type"] != "message" || message["role"] != "toolResult" || message["isError"].as_bool() != Some(false)
            || !root_tool(message) || !message["content"].as_array().is_some_and(Vec::is_empty) { return None; }
        let result = tool_id(&entry["id"])?;
        let call_id = tool_id(&message["toolCallId"])?;
        if ambiguous.contains(call_id) { return None; }
        let descriptor = message.get("_pionToolImages")?;
        // `generated-unavailable` supplies no pixels or private list authority;
        // the generated lane owns both its unavailable notice and retained media.
        if descriptor.as_object()?.len() != 5 || descriptor["version"].as_u64()? != 1
            || descriptor["kind"] != "inline" { return None; }
        let assistant = tool_id(&descriptor["assistantEntryId"])?;
        let name = match calls.get(call_id) {
            Some(call) if call.entry_id == assistant && call.result_entry_id.as_deref() == Some(result) => Some(call.name.as_str()),
            // Node can resolve a leading result against the full branch. Keep
            // its evidence only for a later exact join with a published SDK call.
            // The wire toolName may be absent if the optional summary was dropped.
            None if before_boundary && !ids.contains(assistant) => match message.get("toolName") {
                None => None,
                Some(name) => Some(tool_id(name)?),
            },
            _ => return None,
        };
        if name == Some("pion_generate_image") || assistant == result { return None; }
        // The host caps toolResult.content at 128 original parts before capture.
        let images = budget.project_slots(descriptor, 127, 128)?;
        Some((result.to_owned(), ProjectedToolImages { assistant_entry_id: assistant.to_owned(),
            call_id: call_id.to_owned(), tool_name: name.map(str::to_owned), images }))
    }).collect()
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

pub(crate) fn opaque_reasoning_type(kind: &str) -> bool {
    matches!(kind, "thinking" | "thinking_start" | "thinking_delta" | "thinking_end"
        | "redacted_thinking" | "analysis" | "reasoning" | "reasoning_text" | "summary_text" | "response.reasoning")
        || kind.starts_with("response.reasoning_")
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
        if !matches!(field, "content" | "text" | "body" | "delta" | "thinking" | "errorMessage" | "snapshotMessage" | "summary")
            || !seen.insert(field) || (field != "thinking" && !value.get(field).is_some_and(Value::is_string)) { return Err(()); }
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

pub(crate) const ASSISTANT_ERROR_FIELD: &str = "_pionAssistantError";

/// Canonical host categories only; never render arbitrary diagnostics as text.
pub(crate) fn assistant_error(message: &Value) -> Option<&'static str> {
    if message["role"].as_str() != Some("assistant") || message["stopReason"].as_str() != Some("error")
        || !root_tool(message) { return None; }
    Some(match message[ASSISTANT_ERROR_FIELD].as_str()? {
        "quota" => "用量额度不足。请检查账户额度或选择其他模型。",
        "context" => "上下文超出模型限制。请缩短输入或开启新会话。",
        "auth" => "模型认证失败。请检查提供商登录状态。",
        "permission" => "无权访问该模型。请检查账户权限。",
        "rate-limit" => "模型请求过于频繁。请稍后重试。",
        "model" => "模型不可用。请选择其他模型。",
        "network" => "模型连接失败。请检查网络后重试。",
        "service" => "模型服务暂时不可用。请稍后重试。",
        "policy" => "请求被模型服务的内容策略拒绝。请调整输入。",
        "request" => "模型服务拒绝了请求。请检查输入或模型设置。",
        "unknown" => "助手回复失败。请检查模型设置，或稍后重试。",
        _ => return None,
    })
}

/// Count the same compact JSON payload as G1 encode, including escapes and UTF-8,
/// without allocating a payload or its length-prefixed frame.
fn check_frame_budget(value: &Value) -> Result<()> {
    use std::io::{self, Write};
    struct Remaining(usize);
    impl Write for Remaining {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0 = self.0.checked_sub(bytes.len()).ok_or(io::ErrorKind::WriteZero)?;
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> { Ok(()) }
    }
    let mut remaining = Remaining(crate::agent_wire::FRAME_BYTES);
    serde_json::to_writer(&mut remaining, value).map_err(|_| ProjectionError::Budget)?;
    if remaining.0 == crate::agent_wire::FRAME_BYTES { return Err(ProjectionError::Budget); }
    Ok(())
}

/// Immutable remainder of a transfer whose *entire* response value fit one frame.
/// The browser still verifies the separated receipt against its pending request.
pub(crate) struct TransferPage(Value);
impl TransferPage {
    pub(crate) fn split(mut value: Value) -> std::result::Result<(Value, Self), &'static str> {
        check_frame_budget(&value).map_err(|_| "history transfer frame budget")?;
        let receipt = value.as_object_mut().and_then(|map| map.remove("transfer"))
            .ok_or("missing history transfer")?;
        Ok((receipt, Self(value)))
    }
    pub(crate) fn page(&self) -> &Value { &self.0["page"] }
    pub(crate) fn project(&self, scope: &ChatScope, session_id: &str, revision: Option<&str>, next: u64)
        -> Result<ProjectedHistory> {
        project_page(scope, session_id, scope.selection, revision, Some(next), None, PageInput::Transfer(self, false))
    }
    pub(crate) fn context(&self) -> Result<bool> {
        match self.0.get("context") {
            None => Ok(false),
            Some(Value::Bool(true)) => Ok(true),
            _ => Err(ProjectionError::InvalidEnvelope),
        }
    }
    pub(crate) fn project_context(&self, scope: &ChatScope, session_id: &str) -> Result<ProjectedHistory> {
        let end = integer(&self.page()["total"]).ok_or(ProjectionError::InvalidPage)?;
        project_page(scope, session_id, scope.selection, None, Some(end), None, PageInput::Transfer(self, true))
    }
}

enum PageInput<'a> { Direct(&'a Value), Transfer(&'a TransferPage, bool) }

/// Explicit cursors require every physical slot. Legacy latest pages may omit a
/// metadata suffix. The caller owns the request bounds, revision and scope.
pub fn project_history(
    expected: &ChatScope,
    expected_session_id: &str,
    selection_revision: u64,
    expected_source_revision: Option<&str>,
    expected_before: Option<u64>,
    expected_limit: u64,
    value: &Value,
) -> Result<ProjectedHistory> {
    project_page(expected, expected_session_id, selection_revision, expected_source_revision,
        expected_before, Some(expected_limit), PageInput::Direct(value))
}

fn project_page(
    expected: &ChatScope, expected_session_id: &str, selection_revision: u64,
    expected_source_revision: Option<&str>, expected_before: Option<u64>, expected_limit: Option<u64>,
    input: PageInput<'_>,
) -> Result<ProjectedHistory> {
    if [expected.connection, expected.selection, expected.backend, expected.branch].contains(&0)
        || !bounded_string(&expected.cwd, 4096) || !bounded_string(&expected.session_path, 4096)
        || !bounded_string(expected_session_id, 512) || selection_revision == 0 || selection_revision > SAFE_INTEGER
        || expected_source_revision.is_some_and(|s| !bounded_string(s, 512))
        || expected_before.is_some_and(|n| n > SAFE_INTEGER)
        || expected_limit.is_some_and(|limit| !(1..=200).contains(&limit)) {
        return Err(ProjectionError::InvalidExpectation);
    }
    let (value, transfer, context) = match input {
        PageInput::Direct(value) => { check_frame_budget(value)?; (value, false, false) }
        PageInput::Transfer(bounded, context) => (&bounded.0, true, context),
    };
    if !transfer && value.get("context").is_some() { return Err(ProjectionError::InvalidEnvelope); }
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
    if start > end || end > total || entries.len() as u64 > end - start
        || expected_limit.is_some_and(|limit| end - start > limit) {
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
    extra_fields(value, &["target", "sourceRevision", "page", "context"], "envelope", None, &mut notices);
    extra_fields(page, &["entries", "toolResults", "taskSnapshot", "start", "end", "total", "leafId", "mode"], "page", None, &mut notices);
    if !tools.is_empty() { notice(&mut notices, None, Unsupported::ToolResults { count: tools.len() }); }
    if page.get("taskSnapshot").is_some() { notice(&mut notices, None, Unsupported::TaskSnapshot); }
    notice(&mut notices, None, Unsupported::Mode);
    let mut ids = BTreeSet::new();
    let mut projected = Vec::new();
    let mut times = BTreeMap::new();
    let mut thinking_summaries = BTreeMap::new();
    let mut assistant_errors = BTreeMap::new();
    let mut user_images = BTreeMap::new();
    let mut image_budget = ImageBudget::default();
    let exact_page = entries.len() as u64 == end - start;
    let mut bytes = 0usize;
    let mut has_tool_images = false;
    let mut has_context_file_changes = false;
    for (index, raw) in entries.iter().enumerate() {
        // Even non-displayable entries participate in actual-ID collision checks.
        let id = match raw.get("id").and_then(Value::as_str).filter(|s| bounded_string(s, 512)) {
            Some(id) => id,
            None => { notice(&mut notices, Some(index), Unsupported::MissingEntryId); continue; }
        };
        if !ids.insert(id) { return Err(ProjectionError::DuplicateEntryId); }
        let kind = raw["type"].as_str();
        if exact_page && matches!(kind, Some("compaction" | "branch_summary")) && raw["timestamp"].is_string()
            && raw.get("parentId").is_some_and(|parent| parent.is_null() || tool_id(parent).is_some()) {
            // Keep the SDK boundary in the internal timeline for tool/turn
            // ownership. It contributes neither a transcript row nor text.
            projected.push(Entry { id: EntryId::Sdk(id.to_owned()), role: Role::Compaction,
                text: String::new(), final_body: true, truncated: false });
            continue;
        }
        if kind != Some("message") {
            notice(&mut notices, Some(index), Unsupported::EntryType); continue;
        }
        extra_fields(raw, &["type", "id", "parentId", "timestamp", "message"], "entry", Some(index), &mut notices);
        let message = &raw["message"];
        let role = match message["role"].as_str() {
            Some("user") => Role::User,
            Some("assistant") => Role::Assistant,
            role => {
                if role == Some("toolResult") {
                    if context { has_context_file_changes |= message.get("_pionFileChange").is_some(); }
                    else { has_tool_images |= message.get("_pionToolImages").is_some(); }
                }
                notice(&mut notices, Some(index), Unsupported::MessageRole);
                continue;
            }
        };
        // The descriptor is neither a content block nor a live identity hint.
        // Legacy shortened slices lack exact page membership evidence.
        let images = (role == Role::User && exact_page && !context)
            .then(|| message.get(history_user_images::FIELD).and_then(|value| image_budget.project(value)))
            .flatten();
        // Usage remains opaque. User SDK clocks enter a separate display table;
        // entry.timestamp and assistant clocks never provide a user/turn clock.
        extra_fields(message, &["role", "content", "timestamp", "stopReason", ASSISTANT_ERROR_FIELD, "errorMessage", "api", "provider", "model", "usage", "_pionTurnTiming", "_pionDisplayTruncation", "_pionLiveTruncatedFields", history_user_images::FIELD, ThinkingSummary::FIELD], "message", Some(index), &mut notices);
        let final_body = if role == Role::User { true } else {
            match message["stopReason"].as_str() {
                Some("stop" | "length" | "toolUse" | "error" | "aborted") => true,
                _ => { notice(&mut notices, Some(index), Unsupported::Finality); false }
            }
        };
        // Older SDK records may lack stopReason; the host's verified terminal
        // item receipt does not depend on completeness of the reply body.
        let summary = ThinkingSummary::from_message(message);
        let error = assistant_error(message);
        let mut truncated = display_field_clipped(message, "content").map_err(|_| ProjectionError::InvalidDisplayReceipt)?
            || live_field_clipped(message, "text");
        let text = match message.get("content") {
            Some(Value::String(text)) => text.clone(),
            Some(Value::Array(parts)) => {
                let mut text = String::new();
                let mut text_blocks = 0usize;
                let mut has_tool_call = false;
                for part in parts {
                    if part["type"].as_str() == Some("text") {
                        truncated |= display_clipped(part).map_err(|_| ProjectionError::InvalidDisplayReceipt)?;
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
                        Some(kind) if opaque_reasoning_type(kind) => true,
                        Some("toolCall") => {
                            // The host strips SDK arguments before transport.
                            let call = role == Role::Assistant
                                && [&part["id"], &part["name"]].into_iter()
                                    .all(|value| value.as_str().is_some_and(|s| bounded_string(s, 512)))
                                && part.get("arguments").is_none_or(Value::is_object);
                            has_tool_call |= call;
                            call
                        },
                        Some("image") => part["data"].is_string() && part["mimeType"].is_string(),
                        _ => false,
                    };
                    if !known_non_text { truncated = true; }
                    notice(&mut notices, Some(index), Unsupported::ContentBlock);
                }
                // Keep a tool-only assistant as a real turn slot even though
                // it contributes no visible text bubble.
                if !parts.is_empty() && text_blocks == 0 && !has_tool_call && images.is_none() && summary.is_none() && error.is_none() {
                    notice(&mut notices, Some(index), Unsupported::Content); continue;
                }
                text
            }
            _ if summary.is_some() => { truncated = true; String::new() },
            _ => { notice(&mut notices, Some(index), Unsupported::Content); continue; }
        };
        bytes = bytes.checked_add(text.len() + summary.as_ref().map_or(0, |value| value.text.len())).ok_or(ProjectionError::Budget)?;
        if text.len() > 256 * 1024 || bytes > 1024 * 1024 { return Err(ProjectionError::Budget); }
        let entry_id = EntryId::Sdk(id.to_owned());
        if role == Role::User { times.insert(entry_id.clone(), MessageTime::from_message(message)); }
        if let Some(images) = images { user_images.insert(entry_id.clone(), images); }
        if let Some(summary) = summary { thinking_summaries.insert(entry_id.clone(), summary); }
        if let Some(error) = error { assistant_errors.insert(entry_id.clone(), error); }
        projected.push(Entry { id: entry_id, role, text, final_body, truncated });
    }
    // Full transfers derive tool details and files at the final whole-branch
    // join. Associate only admitted context entries for the first display;
    // ordinary chunks only need this pass for eligible chunk-local media.
    // Transfer counts are bounded by frame bytes, not the legacy page limit.
    let (tool_calls, ambiguous_tool_calls) = match (transfer, context, has_tool_images) {
        (false, _, _) => collect_tool_receipts_bounded(entries, true, TOOL_LIMIT, true, true)?,
        (true, true, _) => collect_tool_receipts_bounded(entries, true, usize::MAX, true, true)?,
        (true, false, true) => collect_tool_receipts_bounded(entries, true, usize::MAX, true, false)?,
        _ => (Vec::new(), BTreeSet::new()),
    };
    // Match the host's user-first allocation with exactly one budget per page.
    let tool_images = if exact_page && has_tool_images && !context {
        project_tool_images(entries, &ids, &tool_calls, &ambiguous_tool_calls, &mut image_budget, start > 0)
    } else { BTreeMap::new() };
    let skipped_entries = entries.len() - projected.len();
    let turn_file_changes = if !transfer || has_context_file_changes {
        crate::turn_file_changes::project_history_turns(entries, &projected, end == total && exact_page)
    } else { Vec::new() };
    Ok(ProjectedHistory {
        window: HistoryWindow { entries: projected, has_newer: end < total }, times, thinking_summaries, assistant_errors, user_images, tool_images, tool_calls, ambiguous_tool_calls, turn_file_changes,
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
                "content":[{"type":"toolCall","id":"sdk-call","name":"read"}]}},
            {"type":"message","id":"result-entry","message":{"role":"toolResult","toolCallId":"sdk-call",
                "isError":false,"content":[{"type":"text","text":"中文 result"}]}}
        ]));
        let projected = project(&value).unwrap();
        assert_eq!(projected.window.entries.len(), 1);
        assert_eq!(projected.tool_calls[0].entry_id, "assistant-entry");
        assert_eq!(projected.tool_calls[0].call_id, "sdk-call");
        assert_eq!(projected.tool_calls[0].result_entry_id.as_deref(), Some("result-entry"));
        assert_eq!(projected.tool_calls[0].result, None); // no raw output in the generic tool card
    }
    #[test]
    fn tool_projection_skips_duplicate_claims_and_does_not_join_across_boundaries() {
        let value = response(json!([
            {"type":"message","id":"assistant","message":{"role":"assistant","stopReason":"toolUse","content":[
                {"type":"toolCall","id":"duplicate","name":"read"}, {"type":"toolCall","id":"duplicate","name":"read"},
                {"type":"toolCall","id":"cross","name":"grep"}, {"type":"toolCall","id":"conflict","name":"grep"},
                {"type":"toolCall","id":"nested","name":"read","parentToolCallId":"cross"}]}},
            {"type":"message","id":"conflicting-result","message":{"role":"toolResult","toolCallId":"conflict","toolName":"read","isError":false,"content":[]}},
            {"type":"compaction","id":"compaction"},
            {"type":"message","id":"late","message":{"role":"toolResult","toolCallId":"cross","isError":false,"content":[]}},
            {"type":"message","id":"orphan","message":{"role":"toolResult","toolCallId":"unknown","isError":false,"content":[]}}
        ]));
        let history = project(&value).unwrap();
        assert_eq!(history.tool_calls.len(), 1);
        assert_eq!(history.tool_calls[0].call_id, "cross");
        assert_eq!(history.tool_calls[0].result_entry_id, None);
        assert!(history.ambiguous_tool_calls.contains("duplicate"));
        assert!(history.ambiguous_tool_calls.contains("conflict"));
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
    fn frame_budget_includes_transfer_even_when_the_page_alone_fits() {
        let mut value = response(json!([{ "type":"message", "id":"u", "message":{"role":"user","content":"行\n\"\\"} }]));
        value["transfer"] = json!({"snapshotId":"history-11111111-1111-4111-8111-111111111111","baseRevision":"r",
            "prefix":0,"offset":0,"next":1,"total":1,"done":true});
        value["page"]["padding"] = json!("");
        let padding = crate::agent_wire::FRAME_BYTES - serde_json::to_vec(&value).unwrap().len();
        value["page"]["padding"] = Value::String("x".repeat(padding));
        assert_eq!(serde_json::to_vec(&value).unwrap().len(), crate::agent_wire::FRAME_BYTES);
        let (receipt, bounded) = TransferPage::split(value.clone()).unwrap();
        assert_eq!(receipt, value["transfer"]);
        assert_eq!(bounded.page()["entries"], value["page"]["entries"]);
        let page = bounded.project(&ChatScope { selection: 7, ..scope() }, "actual-session", Some("opaque:branch-a"), 1).unwrap();
        assert_eq!(page.window.entries[0].text, "行\n\"\\");
        assert!(!page.notices.iter().any(|n| matches!(n.unsupported, Unsupported::Fields { location: "envelope", .. })));

        // Grow only the valid transfer receipt by one byte. Every raw envelope
        // entry point rejects the same value; the unchanged page still projects.
        value["transfer"]["baseRevision"] = json!("rr");
        assert_eq!(project(&value).unwrap_err(), ProjectionError::Budget);
        assert_eq!(tool_receipts(&value).unwrap_err(), ProjectionError::Budget);
        assert!(matches!(TransferPage::split(value.clone()), Err("history transfer frame budget")));
        value.as_object_mut().unwrap().remove("transfer");
        assert!(project(&value).is_ok());
        value["page"]["padding"] = Value::String("x".repeat(crate::agent_wire::FRAME_BYTES));
        assert_eq!(project(&value).unwrap_err(), ProjectionError::Budget);
        value["transfer"] = receipt;
        assert!(matches!(TransferPage::split(value), Err("history transfer frame budget")));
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
    const THUMB: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGNIOSH3HwAFKAJKziYU3QAAAABJRU5ErkJggg==";

    #[test]
    fn tool_images_use_sdk_result_and_owner_ids_with_one_user_first_page_budget() {
        let thumb = json!({"mimeType":"image/png","width":1,"height":1,"data":THUMB});
        let slots = json!([{ "partIndex":1, "thumbnail":thumb }, { "partIndex":3, "thumbnail":null },
            { "partIndex":8, "thumbnail":null }, { "partIndex":12, "thumbnail":null }]);
        let mut value = response(json!([
            {"type":"message","id":"assistant","message":{"role":"assistant","stopReason":"toolUse",
                "content":[{"type":"toolCall","id":"sdk-call","name":"mcp_images"}]}},
            {"type":"message","id":"result","message":{"role":"toolResult","toolCallId":"sdk-call","isError":false,"content":[],
                "_pionToolImages":{"version":1,"kind":"inline","assistantEntryId":"assistant","items":slots,"omitted":2}}}
        ]));
        let projected = project(&value).unwrap();
        let receipt = &projected.tool_images["result"];
        assert_eq!(receipt.assistant_entry_id, "assistant");
        assert_eq!(receipt.call_id, "sdk-call");
        assert_eq!(receipt.images.omitted, 2);
        assert_eq!(receipt.images.items.iter().map(|slot| slot.part_index).collect::<Vec<_>>(), [1, 3, 8, 12]);
        assert_eq!(receipt.images.items[0].thumbnail.as_ref().unwrap().rgba, [100, 200, 30, 255]);
        assert!(receipt.images.items[1].thumbnail.is_none());
        let mut wrong_owner = value.clone();
        wrong_owner["page"]["entries"][1]["message"]["_pionToolImages"]["assistantEntryId"] = json!("other");
        assert!(project(&wrong_owner).unwrap().tool_images.is_empty());
        let mut generated = value.clone();
        generated["page"]["entries"][1]["message"]["_pionToolImages"] = json!({"version":1,"kind":"generated-unavailable","assistantEntryId":"assistant"});
        assert!(project(&generated).unwrap().tool_images.is_empty());

        // An actual leading result may have no toolName or local assistant. The
        // DTO remains evidence only; it supplies no projected tool call.
        let mut leading = value.clone();
        leading["page"]["entries"].as_array_mut().unwrap().remove(0);
        leading["page"]["start"] = json!(1);
        let projected = project(&leading).unwrap();
        assert!(projected.tool_images.contains_key("result"));
        assert!(projected.tool_calls.is_empty());

        let entries = value["page"]["entries"].as_array_mut().unwrap();
        for n in 0..8 {
            entries.insert(0, json!({"type":"message","id":format!("user-{n}"),"message":{"role":"user","content":[],
                "_pionUserImages":{"version":1,"omitted":0,"items":[
                    {"partIndex":0,"thumbnail":thumb},{"partIndex":1,"thumbnail":thumb},
                    {"partIndex":2,"thumbnail":thumb},{"partIndex":3,"thumbnail":thumb}]}}}));
        }
        let projected = project(&response(Value::Array(entries.clone()))).unwrap();
        assert_eq!(projected.user_images.values().flat_map(|row| &row.items).filter(|slot| slot.thumbnail.is_some()).count(), 32);
        assert!(projected.tool_images["result"].images.items.iter().all(|slot| slot.thumbnail.is_none()));
    }

    fn clip(field: &str) -> Value {
        json!({"version":1,"displayOnly":true,"truncated":true,"fields":[field]})
    }
    #[test]
    fn sdk_context_boundaries_keep_their_slots_without_projecting_summary_text() {
        let scope = ChatScope { selection: 7, ..scope() };
        for kind in ["compaction", "branch_summary"] {
            let mut value = response(json!([
                {"type":"message","id":"user","message":{"role":"user","content":"上下文摘要"}},
                {"type":"message","id":"caller","message":{"role":"assistant","stopReason":"toolUse","content":[
                    {"type":"toolCall","id":"kept","name":"read"},{"type":"toolCall","id":"cut","name":"read"}]}},
                {"type":"message","id":"kept-result","message":{"role":"toolResult","toolCallId":"kept","isError":false}},
                {"type":kind,"id":"boundary","parentId":"kept-result","timestamp":"1970-01-01T00:00:00Z",
                    "summary":"**真实回复**","_pionDisplayTruncation":clip("summary")},
                {"type":"message","id":"cut-result","message":{"role":"toolResult","toolCallId":"cut","isError":false}},
                {"type":"message","id":"reply","message":{"role":"assistant","stopReason":"stop","content":"**真实回复**"}}
            ]));
            value["transfer"] = json!({});
            let (_, full) = TransferPage::split(value.clone()).unwrap();
            value["context"] = json!(true);
            let (_, context) = TransferPage::split(value).unwrap();
            let full_page = full.project(&scope, "actual-session", Some("opaque:branch-a"), 6).unwrap();
            let context_page = context.project_context(&scope, "actual-session").unwrap();
            for page in [&full_page, &context_page] {
                assert_eq!((page.cursor.start, page.cursor.end, page.cursor.total, page.input_entries), (0, 6, 6, 6));
                let [user, caller, boundary, reply] = page.window.entries.as_slice() else { panic!("unexpected timeline"); };
                assert_eq!((user.role, user.text.as_str()), (Role::User, "上下文摘要"));
                assert_eq!((caller.role, caller.text.as_str()), (Role::Assistant, ""));
                assert_eq!((boundary.role, boundary.text.as_str(), boundary.truncated), (Role::Compaction, "", false));
                assert_eq!(boundary.id, EntryId::Sdk("boundary".into()));
                assert_eq!((reply.role, reply.text.as_str()), (Role::Assistant, "**真实回复**"));
            }
            let (full_calls, _) = collect_complete_tool_receipts(full.page()["entries"].as_array().unwrap()).unwrap();
            for calls in [&full_calls, &context_page.tool_calls] {
                assert_eq!(calls.iter().map(|call| (call.call_id.as_str(), call.result_entry_id.as_deref())).collect::<Vec<_>>(),
                    [("kept", Some("kept-result")), ("cut", None)]);
            }
        }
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
    fn opaque_thinking_preserves_authoritative_empty_text_but_unknown_blocks_clip() {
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
        assert!(result.window.entries[1].truncated); assert!(!result.window.entries[2].truncated);
        assert_eq!(result.notices.iter().filter(|n| n.entry_index == Some(0)
            && n.unsupported == Unsupported::ContentBlock).count(), 3);
        assert!(!result.notices.iter().any(|n| n.entry_index == Some(0)
            && matches!(n.unsupported, Unsupported::Fields { location: "text block", .. })));
    }
    #[test]
    fn history_projects_only_explicit_bounded_assistant_summaries() {
        let value = response(json!([
            {"type":"message","id":"a","message":{"role":"assistant",
                "content":[{"type":"thinking","thinking":"private","thinkingSignature":"opaque"}],
                "_pionThinkingSummary":{"source":"openai-codex-responses","text":"Old public summary","partial":false}}},
            {"type":"message","id":"b","message":{"role":"assistant","stopReason":"stop","content":[],
                "_pionThinkingSummary":{"source":"openai-responses","text":"界".repeat(2731),"partial":false}}},
            {"type":"message","id":"c","message":{"role":"user","content":"ask",
                "_pionThinkingSummary":{"source":"openai-responses","text":"ignored","partial":true}}},
            {"type":"message","id":"d","message":{"role":"assistant","stopReason":"stop","content":[],
                "_pionThinkingSummary":{"source":"unsupported-alias","text":"ignored","partial":false}}}
        ]));
        let result = project(&value).unwrap();
        assert_eq!(result.thinking_summaries.len(), 1);
        let summary = &result.thinking_summaries[&EntryId::Sdk("a".into())];
        assert_eq!(summary.text, "Old public summary");
        assert!(!summary.partial);
        assert_eq!(result.window.entries.len(), 4);
        assert!(result.window.entries[0].text.is_empty());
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
