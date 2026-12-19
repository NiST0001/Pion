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
use crate::history_user_images;
pub use crate::history_user_images::{ProjectedUserImage, ProjectedUserImages};

use crate::agent_wire::SAFE_INTEGER;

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
/// Share display parsing; the host owns private-fetch policy and request scope.
pub fn resource_url(url: &str) -> bool { external_url(url) }

/// Parse display links here; the host owns the actual open policy.
pub fn external_url(value: &str) -> bool {
    url::Url::parse(value).is_ok_and(|u| u.has_host() && matches!(u.scheme(), "http" | "https"))
}

/// Display aliases for saved SDK calls. Keep the original identity for pairing and live receipts.
pub fn display_tool_name(name: &str) -> &str {
    match name {
        "pion_task" => "oneiron_task",
        "pion_ask_user" => "oneiron_ask_user",
        "pion_subagents" => "oneiron_subagents",
        "pion_generate_image" => "oneiron_generate_image",
        "pion_creation" => "oneiron_creation",
        "pion_sessions" => "oneiron_sessions",
        "pion_plugin_tool" => "oneiron_plugin_tool",
        "pion_cognition_memory_search" => "oneiron_cognition_memory_search",
        "pion_cognition_memory_request" => "oneiron_cognition_memory_request",
        _ => name,
    }
}

#[test]
fn saved_tool_labels_use_current_names_without_renaming_other_tools() {
    for suffix in ["task", "ask_user", "subagents", "generate_image", "creation", "sessions",
        "plugin_tool", "cognition_memory_search", "cognition_memory_request"] {
        let new = format!("oneiron_{suffix}");
        assert_eq!(display_tool_name(&format!("pion_{suffix}")), new);
        assert_eq!(display_tool_name(&new), new);
    }
    assert_eq!(display_tool_name("pion_other"), "pion_other");
    assert_eq!(display_tool_name("mcp__external__pion_task"), "mcp__external__pion_task");
}

/// Display-only SDK identities. Call and result source entries stay distinct;
/// no tool invocation, completion, permission or usage is inferred from text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolCallReceipt {
    pub entry_id: String, pub call_id: String, pub name: String,
    pub result_entry_id: Option<String>, pub result: Option<String>, pub is_error: Option<bool>,
    /// Optional exact original path; never derived from output, command, or a clipped path.
    pub path: Option<String>,
    pub parameters: Option<String>,
    pub result_truncated: bool,
}

const TOOL_OUTPUT_OMITTED: &str = "\n…（其余输出已省略）";

pub(crate) fn tool_id(value: &Value) -> Option<&str> {
    value.as_str().filter(|value| nonempty_string(value))
}

pub(crate) fn root_tool(value: &Value) -> bool {
    value.get("parentToolCallId").is_none_or(Value::is_null)
        && value.get("widgetKey").is_none() && value.get("widgetLines").is_none()
}

pub(crate) fn tool_input<'a>(part: &'a Value, name: &str) -> (Option<&'a str>, Option<&'a str>) {
    let file = matches!(name, "read" | "edit" | "write" | "ls" | "grep" | "find");
    if !file && !matches!(display_tool_name(name), "bash" | "powershell" | "oneiron_ask_user") { return (None, None); }
    let input = &part["_pionToolInput"];
    let known = input["version"] == 1;
    let path = if !file { None } else if known { tool_id(&input["path"]) }
        else { tool_id(part.get("path").unwrap_or(&part["arguments"]["path"])) };
    (path, if known { tool_id(&input["parameters"]) } else { None })
}

/// Preserve the host's narrow input across append receipts and retained page seams.
pub(crate) fn compact_tool_call(part: &Value) -> Option<Value> {
    if part["type"] != "toolCall" || !root_tool(part) { return None; }
    let (id, name) = (tool_id(&part["id"])?, tool_id(&part["name"])?);
    let mut call = serde_json::json!({"type":"toolCall","id":id,"name":name});
    let (path, parameters) = tool_input(part, name);
    if path.is_some() || parameters.is_some() {
        call["_pionToolInput"] = serde_json::json!({"version":1,"path":path,"parameters":parameters});
    }
    Some(call)
}

/// A stripped content array and SDK details have no preview authority.
/// Only the host-owned field can supply inert text; legacy summaries remain
/// valid on their own. This check runs after the original identity join.
pub fn tool_detail(value: &Value) -> (Option<String>, bool) {
    let output = &value["_pionToolOutput"];
    if root_tool(value)
        && output["version"].as_u64() == Some(1)
        && let (Some(text), Some(omitted)) = (output["text"].as_str(), output["omitted"].as_bool())
    {
        let mut detail = text.to_owned();
        if omitted { detail.push_str(TOOL_OUTPUT_OMITTED); }
        return (Some(detail), omitted);
    }
    tool_summary(value)
}

/// Validate the host's optional metadata-only summary.
pub(crate) fn tool_summary(value: &Value) -> (Option<String>, bool) {
    // Only the correlated output can be an answer, never a status label.
    if value["toolName"].as_str().map(display_tool_name) == Some("oneiron_ask_user") { return (None, false); }
    let Some(text) = value["_pionToolSummary"].as_str() else {
        return (None, false);
    };
    let omitted = text == "输出已省略" || text.strip_prefix("输出已省略（").and_then(|rest| rest.strip_suffix(" 段文本）"))
        .is_some_and(|count| count.parse::<usize>().is_ok());
    (Some(text.to_owned()), omitted)
}

#[test]
fn tool_detail_checks_preview_and_preserves_legacy_fallback() {
    let mut result = serde_json::json!({"toolName":"read", "isError":false, "_pionToolSummary":"输出已省略（1 段文本）",
        "_pionToolOutput":{"version":1,"text":"first\nsecond","omitted":true}});
    assert_eq!(tool_detail(&result), (Some(format!("first\nsecond{TOOL_OUTPUT_OMITTED}")), true));
    for invalid in ["bad\u{1b}[31m".to_owned(), "中".repeat(700), "line\n".repeat(24)] {
        result["_pionToolOutput"]["text"] = invalid.into();
        assert_eq!(tool_detail(&result), (Some(format!("{}{TOOL_OUTPUT_OMITTED}", result["_pionToolOutput"]["text"].as_str().unwrap())), true));
    }
}

/// The producer keeps original SDK content[].id and toolResult.toolCallId.
/// `toolResults` sidecars have no independent call/entry placement authority.
pub fn tool_receipts(envelope: &Value) -> Result<Vec<ToolCallReceipt>> {
    let Some(entries) = envelope["page"]["entries"].as_array() else { return Ok(Vec::new()); };
    Ok(collect_tool_receipts(entries, true)?.0)
}

/// Within a physical page, only results following their assistant in the same
/// run of slots can join. Live append notices are not a physical branch slice.
pub(crate) fn collect_tool_receipts(entries: &[Value], physical: bool) -> Result<(Vec<ToolCallReceipt>, BTreeSet<String>)> {
    collect_tool_receipts_inner(entries.iter(), physical, false, true)
}

/// The assembled transfer has already rejected duplicate physical entry IDs
/// within and across chunks. Cross-chunk joins still check tool ID ambiguity.
pub(crate) fn collect_complete_tool_receipts<'a>(entries: impl Iterator<Item = &'a Value> + Clone) -> Result<(Vec<ToolCallReceipt>, BTreeSet<String>)> {
    collect_tool_receipts_inner(entries, true, true, true)
}

fn collect_tool_receipts_inner<'a>(entries: impl Iterator<Item = &'a Value> + Clone, physical: bool,
    unique_entries: bool, include_detail: bool) -> Result<(Vec<ToolCallReceipt>, BTreeSet<String>)> {
    let mut repeated_entries = BTreeSet::new();
    if !unique_entries {
        let mut entry_ids = BTreeSet::new();
        for entry in entries.clone() {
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
                    let (Some(id), Some(name)) = (id, tool_id(&part["name"])) else { continue; };
                    if repeated_entries.contains(id) { ambiguous.insert(call.to_owned()); continue; }
                    let (path, parameters) = if include_detail { tool_input(part, name) } else { (None, None) };
                    calls.push(ToolCallReceipt { entry_id: id.to_owned(), call_id: call.to_owned(), name: name.to_owned(),
                        result_entry_id: None, result: None, is_error: None, path: path.map(str::to_owned),
                        parameters: parameters.map(str::to_owned), result_truncated: false });
                }
            },
            Some("toolResult") if root_tool(message) => {
                let Some(call) = tool_id(&message["toolCallId"]) else { continue; };
                if results.insert(call, (assistant, id, message)).is_some()
                    || id.is_none_or(|id| repeated_entries.contains(id)) {
                    ambiguous.insert(call.to_owned());
                }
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
    pub costs: BTreeMap<EntryId, crate::chat_state::MessageCost>,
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

/// A single disclosed result has its call on the already accepted page.
pub fn disclosed_tool_images(entry: &Value) -> Option<ProjectedToolImages> {
    project_tool_images(std::slice::from_ref(entry), &BTreeSet::new(), &[], &BTreeSet::new(), true)
        .remove(entry["id"].as_str()?)
}

fn project_tool_images(
    entries: &[Value], ids: &BTreeSet<&str>, calls: &[ToolCallReceipt], ambiguous: &BTreeSet<String>,
    starts_mid_branch: bool,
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
        if descriptor["version"].as_u64()? != 1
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
        if name.map(display_tool_name) == Some("oneiron_generate_image") || assistant == result { return None; }
        let images = history_user_images::project_slots(descriptor)?;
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
fn nonempty_string(value: &str) -> bool {
    !value.is_empty() && !value.contains('\0')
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
    receipt.as_object().ok_or(())?;
    let fields = receipt["fields"].as_array().ok_or(())?;
    if receipt["version"].as_u64() != Some(1)
        || receipt["displayOnly"].as_bool() != Some(true) || receipt["truncated"].as_bool() != Some(true)
        || fields.is_empty() { return Err(()); }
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
        "workspace-limit" => "工作区用量已达上限。请联系管理员调整额度，或切换提供商。",
        "timeout" => "等待模型响应超时。请检查网络连接后重试。",
        "interrupted" => "回复传输中断。请检查连接，再让模型继续回复。",
        "retryable" => "模型服务暂时出错。Pi 将此类错误标为可重试，请稍后重试。",
        "unknown" => "模型未返回具体原因。请检查当前模型和提供商设置。",
        _ => return None,
    })
}

/// Immutable logical response, assembled by the original G1 transport.
/// The browser still verifies the separated receipt against its pending request.
pub(crate) struct TransferPage(Value);
impl TransferPage {
    pub(crate) fn split(mut value: Value) -> std::result::Result<(Value, Self), &'static str> {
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
        || !nonempty_string(&expected.cwd) || !nonempty_string(&expected.session_path)
        || !nonempty_string(expected_session_id) || selection_revision == 0 || selection_revision > SAFE_INTEGER
        || expected_source_revision.is_some_and(|s| !nonempty_string(s))
        || expected_before.is_some_and(|n| n > SAFE_INTEGER)
        || expected_limit == Some(0) {
        return Err(ProjectionError::InvalidExpectation);
    }
    let (value, transfer, context) = match input {
        PageInput::Direct(value) => (value, false, false),
        PageInput::Transfer(bounded, context) => (&bounded.0, true, context),
    };
    if !transfer && value.get("context").is_some() { return Err(ProjectionError::InvalidEnvelope); }
    let envelope = value.as_object().ok_or(ProjectionError::InvalidEnvelope)?;
    let target = envelope.get("target").and_then(Value::as_object).ok_or(ProjectionError::InvalidEnvelope)?;
    if target.get("cwd").and_then(Value::as_str) != Some(expected.cwd.as_str())
        || target.get("sessionPath").and_then(Value::as_str) != Some(expected.session_path.as_str())
        || target.get("sessionId").and_then(Value::as_str) != Some(expected_session_id)
        || target.get("selectionRevision").and_then(integer) != Some(selection_revision) {
        return Err(ProjectionError::TargetMismatch);
    }
    let revision = envelope.get("sourceRevision").and_then(Value::as_str)
        .filter(|s| nonempty_string(s)).ok_or(ProjectionError::MissingSourceRevision)?;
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
        Some(Value::String(id)) if total > 0 && nonempty_string(id) => Some(id.clone()),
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
    let mut costs = BTreeMap::new();
    let mut assistant_errors = BTreeMap::new();
    let mut user_images = BTreeMap::new();
    let exact_page = entries.len() as u64 == end - start;
    let mut bytes = 0usize;
    let mut has_tool_images = false;
    let mut has_context_file_changes = false;
    for (index, raw) in entries.iter().enumerate() {
        // Even non-displayable entries participate in actual-ID collision checks.
        let id = match raw.get("id").and_then(Value::as_str).filter(|s| nonempty_string(s)) {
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
            .then(|| message.get(history_user_images::FIELD).and_then(history_user_images::project_slots))
            .flatten();
        // Only usage.cost.total enters the display cost table. User SDK clocks enter a separate display table;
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
                                    .all(|value| value.as_str().is_some_and(|s| nonempty_string(s)))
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
        let entry_id = EntryId::Sdk(id.to_owned());
        if role == Role::User { times.insert(entry_id.clone(), MessageTime::from_message(message)); }
        if let Some(images) = images { user_images.insert(entry_id.clone(), images); }
        if let Some(summary) = summary { thinking_summaries.insert(entry_id.clone(), summary); }
        if let Some(cost) = crate::chat_state::MessageCost::from_message(message) { costs.insert(entry_id.clone(), cost); }
        if let Some(error) = error { assistant_errors.insert(entry_id.clone(), error); }
        projected.push(Entry { id: entry_id, role, text, final_body, truncated });
    }
    // Full transfers derive tool details and files at the final whole-branch
    // join. Associate only admitted context entries for the first display;
    // ordinary chunks only need this pass for eligible chunk-local media.
    // Transfer counts are bounded by frame bytes, not the legacy page limit.
    let (tool_calls, ambiguous_tool_calls) = match (transfer, context, has_tool_images) {
        (false, _, _) | (true, true, _) => collect_tool_receipts_inner(entries.iter(), true, true, true)?,
        (true, false, true) => collect_tool_receipts_inner(entries.iter(), true, true, false)?,
        _ => (Vec::new(), BTreeSet::new()),
    };
    let tool_images = if exact_page && has_tool_images && !context {
        project_tool_images(entries, &ids, &tool_calls, &ambiguous_tool_calls, start > 0)
    } else { BTreeMap::new() };
    let skipped_entries = entries.len() - projected.len();
    let turn_file_changes = if !transfer || has_context_file_changes {
        crate::turn_file_changes::project_history_turns(entries.iter(), &projected, end == total && exact_page)
    } else { Vec::new() };
    Ok(ProjectedHistory {
        window: HistoryWindow { entries: projected, has_newer: end < total }, times, thinking_summaries, costs, assistant_errors, user_images, tool_images, tool_calls, ambiguous_tool_calls, turn_file_changes,
        cursor: HistoryCursor { start, end, total, leaf_id }, source_revision: revision.to_owned(),
        notices, input_entries: entries.len(), skipped_entries,
        omitted_suffix_entries: end - start - entries.len() as u64,
    })
}

#[cfg(test)]
mod tests;
