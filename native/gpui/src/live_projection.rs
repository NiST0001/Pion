//! UI-independent projection of source-verified G1 `pion:agent-event` and
//! `SessionInfo.liveState`. No I/O, SDK startup, clock synthesis or execution.
//!
//! The caller pins the actual backend UUID at construction and supplies its
//! captured ChatScope on every delivery (including state responses). JSON fields
//! alone establish no provenance. Decode frames with agent_wire::parse_json.
//! A new selection requires fresh state verification, including A→B→A. The
//! explicit rebind path preserves same-backend associations only after that receipt.
use std::collections::{BTreeMap, BTreeSet};
use crate::history_projection::{collect_tool_receipts, compact_tool_call, root_tool, tool_id, tool_input, tool_detail, tool_summary, ToolCallReceipt};
use crate::tool_activity::{ToolActivityCall, ToolStatus};
use serde_json::Value;
use crate::chat_state::{ChatScope, ChatState, Entry, EntryId, Frozen, Role, ThinkingSummary};
use crate::conversation_time::{MessageTime, TurnTiming};

use crate::agent_wire::SAFE_INTEGER;

/// Separate, display-only append receipts. The native host annotation is minted
/// only after the real SDK append object/manager/branch check. Local live row IDs
/// and legacy `_pionLiveEntryId` associations never enter this collection.
#[derive(Clone, Debug)]
pub struct LiveToolReceipts {
    connection: u64, selection: u64, cwd: String, path: String,
    backend_id: String, revision: u64, entries: Frozen<Vec<Value>>,
    calls: Frozen<Vec<ToolCallReceipt>>, conflicts: Frozen<BTreeSet<String>>,
}
impl LiveToolReceipts {
    pub fn from_state(connection: u64, selection: u64, cwd: &str, path: &str, info: &Value) -> Result<Self> {
        let state = &info["liveState"];
        let backend = identity(&state["backendId"]).ok_or(LiveError::InvalidSource)?;
        if info["sessionFile"].as_str() != Some(path) || state["cwd"].as_str() != Some(cwd)
            || state["sessionPath"].as_str() != Some(path) { return Err(LiveError::InvalidSource); }
        let version = revision(&state["revision"]).ok_or(LiveError::InvalidSource)?;
        let events = state["events"].as_array().ok_or(LiveError::InvalidEvent)?;
        let mut next = Self { connection, selection, cwd: cwd.into(), path: path.into(), backend_id: backend.into(),
            revision: version, entries: Frozen::default(), calls: Frozen::default(), conflicts: Frozen::default() };
        for event in events { next.append(event)?; }
        Ok(next)
    }
    pub fn matches(&self, connection: u64, selection: u64, cwd: &str, path: &str) -> bool {
        self.connection == connection && self.selection == selection && self.cwd == cwd && self.path == path
    }
    pub fn accept_state(&mut self, info: &Value) -> Result<()> {
        let next = Self::from_state(self.connection, self.selection, &self.cwd, &self.path, info)?;
        if next.backend_id != self.backend_id || next.revision < self.revision { return Err(LiveError::Stale); }
        let mut staged = self.clone();
        for event in info["liveState"]["events"].as_array().unwrap() { staged.append(event)?; }
        staged.revision = next.revision; *self = staged; Ok(())
    }
    pub fn accept_event(&mut self, connection: u64, selection: u64, event: &Value) -> Result<()> {
        let source = &event["_pionLive"];
        if !self.matches(connection, selection, &self.cwd, &self.path)
            || source["backendId"].as_str() != Some(self.backend_id.as_str())
            || source["cwd"].as_str() != Some(self.cwd.as_str())
            || source["sessionPath"].as_str() != Some(self.path.as_str()) { return Err(LiveError::InvalidSource); }
        let version = revision(&source["revision"]).filter(|v| *v > self.revision).ok_or(LiveError::Stale)?;
        let mut staged = self.clone(); staged.append(event)?;
        staged.revision = version; *self = staged; Ok(())
    }
    fn append(&mut self, event: &Value) -> Result<()> {
        // Reserved envelopes and nested events are consumed first. The one host
        // identity notice exposes only its separately verified, narrow DTO.
        if event.get("widgetKey").is_some() || event.get("widgetLines").is_some()
            || event.get("parentToolCallId").is_some_and(|v| !v.is_null() && v.as_str() != Some(""))
            || event["type"].as_str() != Some("entry_appended")
            || event["entry"]["type"].as_str() != Some("custom")
            || event["entry"]["customType"].as_str() != Some("pion-message-identity") { return Ok(()); }
        let Some(entry) = event.get("_pionSdkToolEntry") else { return Ok(()); };
        let id = identity(&entry["id"]).ok_or(LiveError::InvalidEvent)?;
        if event["entry"]["data"]["entryId"].as_str() != Some(id) { return Err(LiveError::IdentityConflict); }
        let message = &entry["message"];
        if !root_tool(message) { return Ok(()); }
        validate_display_receipts(entry)?;
        let narrow = match message["role"].as_str() {
            Some("assistant") => {
                let Some(parts) = message["content"].as_array() else { return Ok(()); };
                let parts: Vec<_> = parts.iter().filter_map(compact_tool_call).collect();
                serde_json::json!({"role":"assistant","content":parts})
            },
            Some("toolResult") => {
                let Some(call) = tool_id(&message["toolCallId"]) else { return Ok(()); };
                let mut narrow = serde_json::json!({"role":"toolResult","toolCallId":call,
                    "isError":message["isError"].as_bool(),"_pionToolSummary":tool_summary(message).0});
                if let Some(name) = message.get("toolName") { narrow["toolName"] = serde_json::json!(tool_id(name)); }
                narrow
            },
            _ => return Ok(()),
        };
        let entry = serde_json::json!({"id":id,"message":narrow});
        if self.entries.contains(&entry) { return Ok(()); }
        self.entries.push(entry);
        // Exact replays coalesce; distinct claims to one entry stay ambiguous.
        if let Ok((calls, conflicts)) = collect_tool_receipts(&self.entries, false) {
            self.calls = calls.into();
            self.conflicts = conflicts.into();
        } else {
            self.entries.pop();
        }
        Ok(())
    }
    pub fn receipts(&self) -> Result<Vec<ToolCallReceipt>> {
        Ok((*self.calls).clone())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LiveError {
    InvalidSource, Stale, Retired, Budget, InvalidEvent, IdentityConflict,
    /// ChatState rejected display validation (for example a role conflict).
    /// Preserve the complete transaction; text/time matching is absent.
    Display(&'static str),
}
type Result<T> = std::result::Result<T, LiveError>;

/// Identity metadata is display-only. A local key is explicitly not a persisted
/// entry ID. Only `sdk_entry_id` can be used for history navigation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveIdentity {
    pub display_id: EntryId,
    pub live_message_id: Option<String>,
    pub sdk_entry_id: Option<String>,
    pub tool_call_id: Option<String>,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LiveOutcome {
    pub projected: usize,
    pub consumed_private: usize,
    pub unsupported: usize,
    /// Snapshot-level eviction/clipping; absence of a row never deletes display.
    pub truncated: bool,
}
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum RowKey { Message(String), Tool(String), Persisted(String) }
#[derive(Clone)]
struct Row {
    identity: LiveIdentity, entry_input_id: Option<String>, role: Role, text: String,
    final_body: bool, text_truncated: bool,
    time: MessageTime,
}
#[derive(Clone)]
pub struct LiveProjection {
    scope: ChatScope, backend_id: String, revision: u64,
    hydrated_revision: Option<u64>, serial: u64, display_revision: u64,
    // History workers borrow a read-only incarnation; token updates keep
    // previous bodies and tool tables shared and copy just the affected row.
    retired: bool, rows: Frozen<BTreeMap<RowKey, Frozen<Row>>>,
    tools: LiveToolReceipts,
    tool_claims: Frozen<BTreeMap<RowKey, Vec<ToolCallReceipt>>>,
    conflicting_claims: Frozen<BTreeSet<String>>,
    execution: Frozen<BTreeMap<String, Option<Execution>>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Execution {
    name: String,
    path: Option<String>,
    parameters: Option<String>,
    ended: bool,
    updates: usize,
    is_error: Option<bool>,
    summary: Option<String>,
    truncated: bool,
}
fn identity(value: &Value) -> Option<&str> { value.as_str().filter(|s| !s.is_empty()) }
fn revision(value: &Value) -> Option<u64> { value.as_u64().filter(|n| *n <= SAFE_INTEGER) }
fn private(event: &Value) -> bool {
    // Consume reserved UI envelopes before touching any body/tool/error fields,
    // including malformed widget requests and custom metadata entries.
    event.get("widgetKey").is_some() || event.get("widgetLines").is_some()
        || event["type"].as_str() == Some("extension_ui_request")
        || (event["type"].as_str() == Some("entry_appended") && event["entry"]["type"].as_str() != Some("message"))
}
/// Host display receipt only; never supplies a message identity or source scope.
/// Reject malformed flags before publishing any part of the display transaction.
fn display_clipped(value: &Value) -> Result<bool> {
    crate::history_projection::display_clipped(value).map_err(|_| LiveError::InvalidEvent)
}
fn validate_display_receipts(value: &Value) -> Result<()> {
    match value {
        Value::Object(object) => {
            if value["type"].as_str().is_some_and(crate::history_projection::opaque_reasoning_type) {
                // Some SDK events also carry a public assistant message. Its
                // summary is independently parsed by the message projector.
                return Ok(());
            }
            display_clipped(value)?;
            for (field, child) in object {
                match field.as_str() {
                    ThinkingSummary::FIELD | "thinking" | "thinkingSignature" | "textSignature" | "signature"
                    | "analysis" | "reasoning" | "reasoning_content" | "encrypted_content" | "redacted_thinking"
                    | "redactedThinking" | "encryptedContent" => {},
                    _ => validate_display_receipts(child)?,
                }
            }
        },
        Value::Array(array) => for child in array { validate_display_receipts(child)?; },
        _ => {},
    }
    Ok(())
}
fn body(message: &Value) -> Result<(String, bool)> {
    use crate::history_projection::{display_field_clipped, live_field_clipped};
    let mut text = String::new();
    let mut text_clipped = display_field_clipped(message, "content").map_err(|_| LiveError::InvalidEvent)?
        || live_field_clipped(message, "text");
    match message.get("content") {
        Some(Value::String(s)) => text.push_str(s),
        Some(Value::Array(parts)) => for part in parts {
            match part["type"].as_str() {
                Some("text") => {
                    text_clipped |= display_clipped(part)?;
                    if let Some(s) = part["text"].as_str() { text.push_str(s); } else { text_clipped = true; }
                },
                // Reasoning blocks and other non-text data stay opaque.
                Some("image" | "toolCall") => {},
                Some(kind) if crate::history_projection::opaque_reasoning_type(kind) => {},
                _ => { text_clipped = true; },
            }
        },
        None => {},
        _ => { text_clipped = true; },
    }
    Ok((text, text_clipped))
}
impl LiveProjection {
    /// `backend_id` is the real LiveSessionProjection UUID, separate from the
    /// caller's numeric ChatScope.backend epoch. No backend is inferred later.
    pub fn new(scope: ChatScope, backend_id: String) -> Result<Self> {
        ChatState::new(scope.clone()).map_err(LiveError::Display)?;
        if backend_id.is_empty() { return Err(LiveError::InvalidSource); }
        let tools = LiveToolReceipts { connection: scope.connection, selection: scope.selection, cwd: scope.cwd.clone(),
            path: scope.session_path.clone(), backend_id: backend_id.clone(), revision: 0,
            entries: Frozen::default(), calls: Frozen::default(), conflicts: Frozen::default() };
        Ok(Self { scope, backend_id, revision: 0, hydrated_revision: None, serial: 0,
            display_revision: 0, retired: false, rows: Frozen::default(), tools, tool_claims: Frozen::default(),
            conflicting_claims: Frozen::default(), execution: Frozen::default() })
    }
    pub fn scope(&self) -> &ChatScope { &self.scope }
    pub fn backend_id(&self) -> &str { &self.backend_id }
    pub fn revision(&self) -> u64 { self.revision }
    /// A selection change may reuse the applied event list. Source checks
    /// and the new selection binding still run on every State receipt.
    pub fn replay_applied(&self, scope: &ChatScope, state: &Value) -> bool {
        (scope.connection, scope.backend, scope.branch) == (self.scope.connection, self.scope.backend, self.scope.branch)
            && state["backendId"].as_str() == Some(&self.backend_id) && state.get("_pionReplayOmitted").is_none()
            && self.hydrated_revision == Some(self.revision) && revision(&state["revision"]) == Some(self.revision)
    }
    pub fn identities(&self) -> impl Iterator<Item = &LiveIdentity> {
        self.rows.values().map(|row| &row.identity)
    }
    /// Merge final assistant membership with positive SDK append receipts. A
    /// scoped execution event can enrich a call, never introduce an anchor.
    pub fn tool_calls(&self) -> (Vec<(EntryId, ToolCallReceipt)>, BTreeSet<String>) {
        let mut calls = Vec::new();
        let mut conflicts = (*self.tools.conflicts).clone();
        conflicts.extend(self.conflicting_claims.iter().cloned());
        let mut retained = BTreeMap::<&str, Vec<&ToolCallReceipt>>::new();
        for call in &self.tools.calls {
            retained.entry(&call.entry_id).or_default().push(call);
        }
        for (key, row) in &self.rows {
            if row.role != Role::Assistant { continue; }
            if let Some(verified) = row.identity.sdk_entry_id.as_deref().and_then(|id| retained.remove(id)) {
                for call in verified {
                    if self.tool_claims.get(key).is_some_and(|claims| claims.iter().any(|claim|
                        claim.call_id == call.call_id && (claim.name != call.name
                            || claim.path.as_ref().zip(call.path.as_ref()).is_some_and(|(a, b)| a != b)))) {
                        conflicts.insert(call.call_id.clone());
                    }
                    calls.push((row.identity.display_id.clone(), call.clone()));
                }
            } else if let Some(claims) = self.tool_claims.get(key) {
                calls.extend(claims.iter().map(|call| (row.identity.display_id.clone(), call.clone())));
            }
        }
        let mut ids = BTreeSet::new();
        for (_, call) in &calls {
            if !ids.insert(&call.call_id) { conflicts.insert(call.call_id.clone()); }
        }
        (calls, conflicts)
    }

    /// SDK identity/status and correlated display text come from separate
    /// events. A metadata-only append must not erase an observed tool final.
    pub fn display_tool_call(&self, receipt: &ToolCallReceipt) -> Option<ToolActivityCall> {
        if self.conflicting_claims.contains(&receipt.call_id) || self.tools.conflicts.contains(&receipt.call_id) {
            return None;
        }
        let mut call = ToolActivityCall::from(receipt);
        if let Some(execution) = self.execution.get(&receipt.call_id) {
            let execution = execution.as_ref().filter(|execution| execution.name == receipt.name)?;
            if call.path.is_none() { call.path.clone_from(&execution.path); }
            if call.parameters.is_none() { call.parameters.clone_from(&execution.parameters); }
            if call.result_entry_id.is_some() {
                if receipt.is_error.zip(execution.is_error).is_some_and(|(a, b)| a != b) { return None; }
                if execution.ended && execution.is_error.is_some() && receipt.is_error == execution.is_error
                    && (call.summary.is_none() || (call.has_deferred_text()
                        && !execution.truncated && execution.summary.is_some())) {
                    call.summary.clone_from(&execution.summary);
                    call.summary_truncated = execution.truncated;
                }
            } else {
                call.status = if execution.ended { ToolStatus::from_result(execution.is_error) } else { ToolStatus::Running };
                if !execution.ended && execution.updates > 0 {
                    call.summary = Some(format!("已收到 {} 次进度更新", execution.updates));
                } else {
                    call.summary.clone_from(&execution.summary);
                }
                call.summary_truncated = execution.truncated;
            }
        }
        Some(call)
    }

    fn observe_execution(&mut self, event: &Value, snapshot: bool) {
        if !root_tool(event) { return; }
        let (Some(id), Some(name)) = (tool_id(&event["toolCallId"]), tool_id(&event["toolName"])) else { return; };
        let (payload, started, ended) = match event["type"].as_str() {
            Some("tool_execution_start") => (&Value::Null, true, false),
            Some("tool_execution_update") => (&event["partialResult"], false, false),
            Some("tool_execution_end") => (&event["result"], false, true),
            _ => return,
        };
        let is_error = if ended { event["isError"].as_bool() } else { None };
        if !root_tool(payload) || payload.get("toolCallId").is_some_and(|other| tool_id(other) != Some(id))
            || payload.get("toolName").is_some_and(|other| tool_id(other) != Some(name))
            || payload.get("isError").is_some_and(|other| other.as_bool().is_none() || other.as_bool() != is_error) {
            if let Some(slot) = self.execution.get_mut(id) { *slot = None; }
            return;
        }
        let (summary, truncated) = if ended && !snapshot { tool_detail(event) } else if ended { tool_summary(event) } else { (None, false) };
        let (path, parameters) = if started && !snapshot { tool_input(event, name) } else { (None, None) };
        let next = Execution { name: name.to_owned(), ended, updates: usize::from(!started && !ended), is_error, summary, truncated,
            path: path.map(str::to_owned), parameters: parameters.map(str::to_owned) };
        if let Some(slot) = self.execution.get_mut(id) {
            let Some(prior) = slot else { return; };
            if prior.name != name || (started && !snapshot)
                || (prior.ended && ended && (prior.is_error.zip(is_error).is_some_and(|(a,b)| a != b)
                    || prior.summary.as_ref().zip(next.summary.as_ref()).is_some_and(|(a,b)| a != b))) {
                *slot = None;
            } else if !started && !ended && !snapshot && !prior.ended {
                prior.updates += 1;
            } else if ended && !prior.ended {
                prior.ended = true;
                prior.is_error = next.is_error;
                prior.summary = next.summary;
                prior.truncated = next.truncated;
            } else if ended {
                prior.is_error = prior.is_error.or(is_error);
                if prior.summary.is_none() && next.summary.is_some() {
                    prior.summary = next.summary;
                    prior.truncated = next.truncated;
                }
            }
        } else {
            self.execution.insert(id.to_owned(), Some(next));
        }
    }

    /// Actual SDK object input token, for joining a verified persisted receipt only.
    pub fn entry_inputs(&self) -> BTreeMap<&EntryId, &str> {
        self.rows.values().filter_map(|row| {
            Some((&row.identity.display_id, row.entry_input_id.as_deref()?))
        }).collect()
    }
    /// Permanent retirement on disconnect/selection replacement. Does not assert
    /// that any request, process, model call or billing has stopped.
    pub fn retire(&mut self) { self.retired = true; }
    fn source(&self, scope: &ChatScope, display: &ChatState, metadata: &Value) -> Result<u64> {
        if self.retired { return Err(LiveError::Retired); }
        if scope != &self.scope || display.scope() != scope { return Err(LiveError::Stale); }
        if metadata["backendId"].as_str() != Some(self.backend_id.as_str())
            || metadata["cwd"].as_str() != Some(self.scope.cwd.as_str())
            || metadata["sessionPath"].as_str() != Some(self.scope.session_path.as_str()) {
            return Err(LiveError::InvalidSource);
        }
        revision(&metadata["revision"]).ok_or(LiveError::InvalidSource)
    }
    /// Re-admit a retired source only through a newly selected, verified state.
    /// For the same real backend preserve actual message/entry associations and
    /// render identities across A→B→A; changed UUID gets a fresh projection.
    /// A same-scope state never revives a hidden/retired source.
    pub fn rebind_session_state(&mut self, scope: &ChatScope, display: &mut ChatState, info: &Value) -> Result<LiveOutcome> {
        if !self.retired || scope.selection <= self.scope.selection || scope.connection < self.scope.connection
            || scope.cwd != self.scope.cwd || scope.session_path != self.scope.session_path {
            return Err(LiveError::Stale);
        }
        let backend = info["liveState"]["backendId"].as_str().ok_or(LiveError::InvalidSource)?;
        let mut staged = if backend == self.backend_id {
            let mut next = self.clone(); next.scope = scope.clone(); next.retired = false;
            if !self.replay_applied(scope, &info["liveState"]) { next.hydrated_revision = None; }
            next.tools.connection = scope.connection;
            next.tools.selection = scope.selection;
            next
        } else { Self::new(scope.clone(), backend.to_owned())? };
        let out = staged.accept_session_state(scope, display, info)?;
        *self = staged; Ok(out)
    }
    /// Accept one actual root event with `_pionLive` metadata. Older/equal
    /// revisions are rejected atomically; unknown events still advance ordering.
    pub fn accept_event(&mut self, scope: &ChatScope, display: &mut ChatState, event: &Value) -> Result<LiveOutcome> {
        let version = self.source(scope, display, &event["_pionLive"])?;
        if version <= self.revision { return Err(LiveError::Stale); }
        validate_display_receipts(event)?;
        let mut staged = self.clone(); let mut chat = display.clone();
        let mut out = LiveOutcome::default();
        staged.project(&mut chat, event, false, false, &mut None, &mut out)?;
        staged.revision = version;
        *self = staged; *display = chat; Ok(out)
    }
    /// Accept a source-verified `SessionInfo` response (not just its liveState).
    /// Metadata-only State advances source ordering without adopting replay.
    /// Same-revision first hydration is allowed; repeated hydration is a no-op.
    /// Snapshot deltas without per-event identity are associated only with the
    /// immediately preceding actual message_start inside this bounded snapshot.
    pub fn accept_session_state(&mut self, scope: &ChatScope, display: &mut ChatState, info: &Value) -> Result<LiveOutcome> {
        let state = &info["liveState"];
        let version = self.source(scope, display, state)?;
        if info["sessionFile"].as_str() != Some(self.scope.session_path.as_str()) { return Err(LiveError::InvalidSource); }
        if version < self.revision { return Err(LiveError::Stale); }
        let omitted = state.get("_pionReplayOmitted");
        if omitted.is_none() && self.hydrated_revision == Some(version) { return Ok(LiveOutcome::default()); }
        validate_display_receipts(info)?;
        let events = state["events"].as_array().ok_or(LiveError::InvalidEvent)?;
        if let Some(omitted) = omitted {
            if omitted.as_bool() != Some(true) || !events.is_empty() || state["truncated"].as_bool() != Some(true) {
                return Err(LiveError::InvalidEvent);
            }
            self.revision = version;
            return Ok(LiveOutcome { truncated: true, ..Default::default() });
        }
        let mut staged = self.clone(); let mut chat = display.clone();
        let clipped = display_clipped(info)? | display_clipped(state)?;
        let mut out = LiveOutcome { truncated: clipped || state["truncated"].as_bool().unwrap_or(false), ..Default::default() };
        let mut current = None;
        for event in events { staged.project(&mut chat, event, true, clipped, &mut current, &mut out)?; }
        // Snapshot replay may rebuild a row from a clipped start/delta/final.
        // Reconcile against the pre-replay body, within this same verified source
        // and revision transaction, before publishing either projection.
        for (key, old) in &self.rows {
            if staged.rows.get(key).is_some_and(|row| row.text_truncated) {
                let row = staged.rows.get_mut(key).unwrap();
                if old.text.len() > row.text.len() { row.text.clone_from(&old.text); }
                row.final_body |= old.final_body;
                staged.emit(&mut chat, key, &mut out)?;
            }
        }
        staged.revision = version; staged.hydrated_revision = Some(version);
        *self = staged; *display = chat; Ok(out)
    }
    fn local_id(&mut self) -> Result<EntryId> {
        self.serial = self.serial.checked_add(1).ok_or(LiveError::Budget)?;
        Ok(EntryId::Live(format!("display:{}:{}:{}", self.scope.connection, self.scope.selection, self.serial)))
    }
    fn create(&mut self, key: &RowKey, role: Role) -> Result<()> {
        if self.rows.contains_key(key) { return Ok(()); }
        let display_id = self.local_id()?;
        self.rows.insert(key.clone(), Row { identity: LiveIdentity { display_id,
            live_message_id: match key { RowKey::Message(id) => Some(id.clone()), _ => None },
            sdk_entry_id: None, tool_call_id: match key { RowKey::Tool(id) => Some(id.clone()), _ => None } },
            entry_input_id: None, role, text: String::new(),
            final_body: false, text_truncated: false, time: MessageTime::default() }.into());
        Ok(())
    }
    fn emit(&mut self, display: &mut ChatState, key: &RowKey, out: &mut LiveOutcome) -> Result<()> {
        let row = self.rows.get(key).ok_or(LiveError::InvalidEvent)?;
        let entry = Entry { id: row.identity.display_id.clone(), role: row.role, text: row.text.clone(),
            final_body: row.final_body, truncated: row.text_truncated };
        self.display_revision = self.display_revision.checked_add(1).ok_or(LiveError::Budget)?;
        display.apply_live(&self.scope, self.display_revision, entry).map_err(LiveError::Display)?;
        out.projected += 1;
        if row.role == Role::User {
            let mut time = row.time.clone();
            // A live user clock is real SDK data; an ending additionally needs
            // the host's actual append identity receipt.
            if row.identity.sdk_entry_id.is_none() { time.turn = None; }
            display.apply_time(&self.scope, &row.identity.display_id, time);
        }
        Ok(())
    }
    fn bind(&mut self, display: &mut ChatState, key: &RowKey, sdk: &str) -> Result<()> {
        if self.rows.values().any(|r| r.identity.sdk_entry_id.as_deref() == Some(sdk)
            && &r.identity != &self.rows[key].identity) { return Err(LiveError::IdentityConflict); }
        let row = self.rows.get_mut(key).ok_or(LiveError::InvalidEvent)?;
        if let Some(old) = &row.identity.sdk_entry_id {
            return if old == sdk { Ok(()) } else { Err(LiveError::IdentityConflict) };
        }
        let id = EntryId::Sdk(sdk.to_owned());
        if display.entries().iter().any(|e| e.id == row.identity.display_id) {
            display.bind_live(&self.scope, &row.identity.display_id, id.clone()).map_err(LiveError::Display)?;
        }
        row.identity.display_id = id; row.identity.sdk_entry_id = Some(sdk.to_owned()); Ok(())
    }
    fn project(&mut self, display: &mut ChatState, event: &Value, snapshot: bool, inherited_clipped: bool,
        current: &mut Option<RowKey>, out: &mut LiveOutcome) -> Result<()> {
        if private(event) {
            // Optional activity evidence never blocks message/timing projection.
            let _ = self.tools.append(event);
            // Bind an assistant row only through the original SDK object token
            // and the separate positive append receipt, before generic private
            // consumption. No flattened display ID enters the SDK identity slot.
            let entry = &event["entry"];
            if event.get("widgetKey").is_none() && event.get("widgetLines").is_none()
                && event["type"].as_str() == Some("entry_appended")
                && entry["type"].as_str() == Some("custom")
                && entry["customType"].as_str() == Some("pion-message-identity")
                && !event.get("parentToolCallId").is_some_and(|v| !v.is_null() && v.as_str() != Some("")) {
                let receipt = &event["_pionSdkToolEntry"];
                if receipt["message"]["role"].as_str() == Some("assistant") {
                    if let (Some(input), Some(sdk)) = (identity(&entry["data"]["inputId"]), identity(&receipt["id"])) {
                        if entry["data"]["entryId"].as_str() == Some(sdk) {
                            let keys: Vec<_> = self.rows.iter().filter(|(_, row)| row.role == Role::Assistant
                                && row.entry_input_id.as_deref() == Some(input)).map(|(key, _)| key.clone()).collect();
                            if keys.len() == 1 { self.bind(display, &keys[0], sdk)?; }
                        }
                    }
                }
            }
            // Only the existing root host annotation associates a timing custom
            // append with a live row. Never match a body, position or SDK clock.
            let entry = &event["entry"];
            if event.get("widgetKey").is_none() && event.get("widgetLines").is_none()
                && event["type"].as_str() == Some("entry_appended")
                && entry["type"].as_str() == Some("custom")
                && entry["customType"].as_str() == Some("pion-turn-timing")
                && !event.get("parentToolCallId").is_some_and(|v| !v.is_null() && v.as_str() != Some("")) {
                if let Some(source) = identity(&entry["_pionLiveMessageId"]) {
                    let key = RowKey::Message(source.to_owned());
                    if let Some(row) = self.rows.get(&key).filter(|row| row.role == Role::User) {
                        let timestamp = row.time.timestamp;
                        let data = &entry["data"];
                        let turn = if entry["_pionTurnTimingRejected"].as_bool() == Some(true) {
                            None
                        } else {
                            let receipt = identity(&data["userEntryId"]).and_then(|sdk| {
                                (data["version"].as_u64() == Some(1) && identity(&entry["id"]).is_some()
                                    && identity(&data["inputId"]).is_some())
                                    .then(|| TurnTiming::parse(data)).flatten().map(|timing| (sdk, timing))
                            });
                            let Some((sdk, timing)) = receipt else {
                                out.consumed_private += 1;
                                return Ok(());
                            };
                            // The host only annotates a positive receipt after resolving
                            // its SDK input and append. It can bind a live-only row before
                            // any history page or snapshot arrives. The clock checks the
                            // receipt after association by live ID; it never selects a row.
                            if Some(timing.started_at) != timestamp { None } else {
                                match self.bind(display, &key, sdk) {
                                    Ok(()) => Some(timing),
                                    Err(LiveError::IdentityConflict) => None,
                                    Err(error) => return Err(error),
                                }
                            }
                        };
                        let row = self.rows.get_mut(&key).unwrap();
                        row.time.merge(MessageTime::with_turn(timestamp, turn));
                        display.apply_time(&self.scope, &row.identity.display_id, row.time.clone());
                    }
                }
            }
            out.consumed_private += 1; return Ok(());
        }
        if event.get("parentToolCallId").is_some_and(|v| !v.is_null() && v.as_str() != Some("")) {
            out.unsupported += 1; return Ok(());
        }
        // Tool UI is owned by the source-verified ToolCallReceipt lane. Generic
        // execution/message packets never add a second flattened result/error.
        if matches!(event["type"].as_str(), Some("tool_execution_start" | "tool_execution_update" | "tool_execution_end"))
            || (matches!(event["type"].as_str(), Some("message_start" | "message_end"))
                && event["message"]["role"].as_str() == Some("toolResult"))
            || (event["type"].as_str() == Some("entry_appended")
                && event["entry"]["message"]["role"].as_str() == Some("toolResult")) {
            self.observe_execution(event, snapshot);
            out.unsupported += 1; return Ok(());
        }
        let event_clipped = display_clipped(event)? || inherited_clipped;
        match event["type"].as_str() {
            Some("message_start" | "message_end") => {
                let message = &event["message"];
                let role = match message["role"].as_str() { Some("user") => Role::User,
                    Some("assistant") => Role::Assistant, Some("toolResult") => Role::Tool,
                    _ => { out.unsupported += 1; return Ok(()); } };
                let source = if role == Role::Tool { identity(&message["toolCallId"]) }
                    else { identity(&message["_pionLiveMessageId"]) };
                let Some(source) = source else { out.unsupported += 1; return Ok(()); };
                let key = if role == Role::Tool { RowKey::Tool(source.to_owned()) } else { RowKey::Message(source.to_owned()) };
                self.create(&key, role)?;
                if self.rows[&key].role != role { return Err(LiveError::IdentityConflict); }
                if let Some(input) = identity(&message["_pionEntryInputId"]) {
                    let row = self.rows.get_mut(&key).unwrap();
                    if row.entry_input_id.as_deref().is_some_and(|old| old != input) { return Err(LiveError::IdentityConflict); }
                    row.entry_input_id = Some(input.into());
                }
                let sdk = identity(&message["_pionLiveEntryId"]);
                if let Some(sdk) = sdk { self.bind(display, &key, sdk)?; }
                let row = self.rows.get_mut(&key).unwrap();
                if role == Role::User {
                    let mut time = MessageTime::from_message(message);
                    if sdk.is_none() && matches!(&time.turn, Some(Some(_))) { time.turn = None; }
                    row.time.merge(time);
                }
                let ended = event["type"].as_str() == Some("message_end");
                if ended && role == Role::Assistant && root_tool(message) && message["content"].is_array()
                    && !crate::history_projection::live_field_clipped(message, "toolCalls")
                    && !event_clipped && !display_clipped(message)? {
                    // Use the actual live source token only for the internal
                    // parser; the published anchor remains a typed EntryId.
                    let raw = serde_json::json!({"id":source,"message":message});
                    if let Ok((calls, conflicts)) = collect_tool_receipts(&[raw], false) {
                        if calls.is_empty() {
                            // A compact state replay can omit tool blocks.
                            if !snapshot { self.tool_claims.remove(&key); }
                        } else { self.tool_claims.insert(key.clone(), calls); }
                        self.conflicting_claims.extend(conflicts);
                    }
                }
                if !ended && row.final_body {
                    // A replayed start may only carry a timing update/retraction
                    // for a final user body. Apply it without replaying the body.
                    if role == Role::User {
                        display.apply_time(&self.scope, &row.identity.display_id, row.time.clone());
                    }
                    *current = Some(key);
                    return Ok(());
                }
                let (mut text, text_clipped) = body(message)?;
                let text_clipped = text_clipped || event_clipped;
                let row = self.rows.get_mut(&key).unwrap();
                // Snapshot starts rebuild their own deltas first; reconcile the
                // old row after replay to avoid appending a prefix twice.
                if !snapshot || ended {
                    if text_clipped && row.text.len() > text.len() { text.clone_from(&row.text); }
                }
                row.text = text; row.final_body = ended || role == Role::User;
                row.text_truncated = text_clipped;
                *current = Some(key.clone()); self.emit(display, &key, out)?;
                if ended && role == Role::Assistant {
                    let id = &self.rows[&key].identity.display_id;
                    display.set_assistant_error(id, crate::history_projection::assistant_error(message));
                    if let Some(cost) = crate::chat_state::MessageCost::from_message(message) {
                        display.apply_cost(&self.scope, id, cost);
                    }
                    if let Some(summary) = ThinkingSummary::from_message(message) {
                        display.apply_thinking_summary(&self.scope, id, summary);
                    }
                }
            },
            Some("message_update") => {
                let message = &event["message"];
                let event_id = event.get("_pionLiveMessageId");
                let message_id = message.get("_pionLiveMessageId");
                if event_id.zip(message_id).is_some_and(|(a, b)| a != b) {
                    out.unsupported += 1; return Ok(());
                }
                let source = event_id.or(message_id);
                let key = match source {
                    Some(source) => identity(source).map(|id| RowKey::Message(id.to_owned())),
                    None if snapshot => current.clone(),
                    None => None,
                };
                let Some(key) = key else { out.unsupported += 1; return Ok(()); };
                let Some(row) = self.rows.get(&key) else { out.unsupported += 1; return Ok(()); };
                if row.role != Role::Assistant || row.final_body { return Ok(()); }
                let sub = &event["assistantMessageEvent"];
                match sub["type"].as_str() {
                    Some("text_delta") => {
                        let delta = sub["delta"].as_str().ok_or(LiveError::InvalidEvent)?;
                        let row = &mut **self.rows.get_mut(&key).unwrap();
                        row.text.push_str(delta);
                        row.text_truncated |= display_clipped(sub)? || event_clipped;
                    },
                    // Stream diagnostics carry no final assistant identity or authority.
                    Some("error") => return Ok(()),
                    _ => { out.unsupported += 1; return Ok(()); },
                }
                self.emit(display, &key, out)?;
            },
            Some("entry_appended") => {
                let entry = &event["entry"]; let message = &entry["message"];
                let sdk = identity(&entry["id"]).ok_or(LiveError::InvalidEvent)?;
                let role = match message["role"].as_str() {
                    Some("user") => Role::User, Some("assistant") => Role::Assistant,
                    Some("toolResult") => Role::Tool,
                    _ => { out.unsupported += 1; return Ok(()); },
                };
                let key = if role == Role::Tool {
                    identity(&message["toolCallId"]).map(|s| RowKey::Tool(s.to_owned()))
                } else {
                    identity(&message["_pionLiveMessageId"]).map(|s| RowKey::Message(s.to_owned()))
                }.unwrap_or_else(|| RowKey::Persisted(sdk.to_owned()));
                if self.rows.contains_key(&key) {
                    if self.rows[&key].role != role { return Err(LiveError::IdentityConflict); }
                    self.bind(display, &key, sdk)?;
                } else if message.get("content").is_some() {
                    // Unpaired append has its actual SDK ID, with no guessed
                    // association to an earlier unbound live row.
                    self.create(&key, role)?;
                    self.bind(display, &key, sdk)?;
                    let (text, text_clipped) = body(message)?;
                    let row = self.rows.get_mut(&key).unwrap();
                    row.text = text;
                    let inherited = event_clipped || display_clipped(entry)?;
                    row.text_truncated = text_clipped || inherited;
                    row.final_body = role == Role::User || matches!(message["stopReason"].as_str(), Some("stop" | "length" | "toolUse" | "error" | "aborted"));
                    self.emit(display, &key, out)?;
                } else { out.unsupported += 1; }
                if role == Role::User {
                    if let Some(row) = self.rows.get_mut(&key) {
                        row.time.merge(MessageTime::from_message(message));
                        display.apply_time(&self.scope, &row.identity.display_id, row.time.clone());
                    }
                }
                // Snapshot entry_appended carries identity only. Its missing
                // content never replaces a prior body with an empty message.
            },
            Some("tool_execution_start" | "tool_execution_update" | "tool_execution_end") => {
                let Some(call) = identity(&event["toolCallId"]) else { out.unsupported += 1; return Ok(()); };
                let key = RowKey::Tool(call.to_owned()); self.create(&key, Role::Tool)?;
                let ended = event["type"].as_str() == Some("tool_execution_end");
                if self.rows[&key].final_body && !ended { return Ok(()); }
                let result = if ended { &event["result"] } else { &event["partialResult"] };
                let (text, clipped) = body(result)?;
                let row = self.rows.get_mut(&key).unwrap();
                let clipped = clipped || event_clipped;
                if !clipped || text.len() >= row.text.len() { row.text = text; }
                row.final_body = ended; row.text_truncated = clipped;
                self.emit(display, &key, out)?;
            },
            _ => out.unsupported += 1,
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn consumers_final_live_receipts_follow_actual_arrays_and_text() {
        let info = json!({"sessionFile":"/sdk/a.jsonl", "liveState":{"backendId":"actual-backend", "revision":0,
            "cwd":"/work", "sessionPath":"/sdk/a.jsonl", "events":vec![json!({"type":"notice"}); 2100]}});
        let mut tools = LiveToolReceipts::from_state(1, 2, "/work", "/sdk/a.jsonl", &info).unwrap();
        let parts: Vec<_> = (0..2100).map(|i| json!({"type":"toolCall","id":format!("call-{i}"),"name":"read"})).collect();
        let receipt = json!({"type":"entry_appended",
            "entry":{"type":"custom","customType":"pion-message-identity","data":{"entryId":"assistant-sdk"}},
            "_pionSdkToolEntry":{"id":"assistant-sdk","message":{"role":"assistant","content":parts}}});
        tools.accept_event(1, 2, &event(1, receipt)).unwrap();
        assert_eq!(tools.receipts().unwrap().len(), 2100);
        let message = json!({"content":vec![json!({"type":"text","text":"x".repeat(128)}); 3000]});
        assert_eq!(body(&message).unwrap().0.len(), 384000);
    }
    #[test]
    fn tools_wait_for_sdk_append_receipts_and_reject_stale_or_foreign_sources() {
        let info = json!({"sessionFile":"/sdk/a.jsonl", "liveState":{"backendId":"actual-backend", "revision":0,
            "cwd":"/work", "sessionPath":"/sdk/a.jsonl", "events":[]}});
        let mut tools = LiveToolReceipts::from_state(1, 2, "/work", "/sdk/a.jsonl", &info).unwrap();
        tools.accept_event(1, 2, &event(1, json!({"type":"message_end", "message":{"role":"assistant",
            "_pionLiveEntryId":"legacy-display-id", "content":[{"type":"toolCall","id":"call","name":"write"}]}}))).unwrap();
        assert!(tools.receipts().unwrap().is_empty());
        let receipt = |id: &str, message: Value| json!({"type":"entry_appended",
            "entry":{"type":"custom","customType":"pion-message-identity","data":{"entryId":id,"inputId":"input"}},
            "_pionSdkToolEntry":{"id":id,"message":message}});
        tools.accept_event(1, 2, &event(2, receipt("assistant-sdk", json!({"role":"assistant",
            "content":[{"type":"toolCall","id":"call","name":"write"}]})))).unwrap();
        assert_eq!(tools.receipts().unwrap()[0].entry_id, "assistant-sdk");
        assert_eq!(tools.receipts().unwrap()[0].result_entry_id, None);
        let result = event(3, receipt("result-sdk", json!({"role":"toolResult","toolCallId":"call","isError":true,
            "content":[{"type":"text","text":"original error"}]})));
        assert_eq!(tools.accept_event(1, 1, &result), Err(LiveError::InvalidSource));
        let mut foreign = result.clone(); foreign["_pionLive"]["backendId"] = json!("other");
        assert_eq!(tools.accept_event(1, 2, &foreign), Err(LiveError::InvalidSource));
        tools.accept_event(1, 2, &result).unwrap();
        let calls = tools.receipts().unwrap();
        assert_eq!(calls[0].result_entry_id.as_deref(), Some("result-sdk"));
        assert_eq!(calls[0].result, None); // generic activity uses host summary metadata only
        assert_eq!(calls[0].is_error, Some(true));
        assert_eq!(tools.accept_event(1, 2, &result), Err(LiveError::Stale));
        let (mut display, mut chat) = setup();
        accept(&mut display, &mut chat, 1, json!({"type":"message_end","message":{"role":"assistant",
            "_pionLiveMessageId":"row", "_pionEntryInputId":"input", "content":[]}})).unwrap();
        accept(&mut display, &mut chat, 2, receipt("assistant-sdk", json!({"role":"assistant",
            "content":[{"type":"toolCall","id":"call","name":"write"}]}))).unwrap();
        assert_eq!(chat.entries()[0].id, EntryId::Sdk("assistant-sdk".into()));
        let execution = |kind| json!({"type":kind,"toolName":"write","toolCallId":"call"});
        let mut start = execution("tool_execution_start");
        start["_pionToolInput"] = json!({"version":1,"path":"notes.md","parameters":"写入字节 63"});
        display.observe_execution(&start, false);
        let running = display.display_tool_call(&display.tool_calls().0[0].1).unwrap();
        assert_eq!(running.path.as_deref(), Some("notes.md"));
        assert_eq!(running.status, ToolStatus::Running);
        display.observe_execution(&execution("tool_execution_update"), false);
        display.observe_execution(&execution("tool_execution_update"), true);
        assert_eq!(display.execution["call"].as_ref().unwrap().updates, 1);
        accept(&mut display, &mut chat, 3, json!({"type":"tool_execution_end","toolCallId":"call","toolName":"write",
            "result":{"content":[]},"isError":true,"_pionToolOutput":{"version":1,"text":"write failed","omitted":false}})).unwrap();
        accept(&mut display, &mut chat, 4, json!({"type":"message_end","message":{"role":"toolResult",
            "toolCallId":"call","content":[{"type":"text","text":"original error"}]}})).unwrap();
        accept(&mut display, &mut chat, 5, receipt("result-sdk", json!({"role":"toolResult",
            "toolCallId":"call","isError":true,"content":[]}))).unwrap();
        let done = display.display_tool_call(&display.tool_calls().0[0].1).unwrap();
        assert_eq!(done.path.as_deref(), Some("notes.md"));
        assert_eq!(done.parameters.as_deref(), Some("写入字节 63"));
        assert_eq!(done.summary.as_deref(), Some("write failed"));
        assert_eq!(done.result_entry_id.as_deref(), Some("result-sdk"));
        let mut persisted = display.tool_calls().0.remove(0).1;
        persisted.result = Some("输出已省略（1 段文本）".into());
        persisted.result_truncated = true;
        assert_eq!(display.display_tool_call(&persisted).unwrap().summary, done.summary);
        persisted.result = Some("无输出".into());
        persisted.result_truncated = false;
        assert_eq!(display.display_tool_call(&persisted).unwrap().summary.as_deref(), Some("无输出"));
        assert_eq!(chat.entries().len(), 1);
    }
    fn setup() -> (LiveProjection, ChatState) {
        let scope = ChatScope { connection: 1, selection: 2, backend: 3, branch: 4,
            cwd: "/work".into(), session_path: "/sdk/a.jsonl".into() };
        (LiveProjection::new(scope.clone(), "actual-backend".into()).unwrap(), ChatState::new(scope).unwrap())
    }
    fn event(version: u64, mut event: Value) -> Value {
        event["_pionLive"] = json!({"backendId":"actual-backend","revision":version,"cwd":"/work","sessionPath":"/sdk/a.jsonl"}); event
    }
    fn accept(projection: &mut LiveProjection, chat: &mut ChatState, version: u64, value: Value) -> Result<LiveOutcome> {
        projection.accept_event(&chat.scope().clone(), chat, &event(version, value))
    }
    #[test]
    fn snapshot_shares_rows_and_tool_tables_until_the_changed_row_is_written() {
        let (mut p, mut chat) = setup();
        accept(&mut p, &mut chat, 1, json!({"type":"message_end","message":{"role":"assistant",
            "_pionLiveMessageId":"prior","content":[{"type":"text","text":"retained"},
                {"type":"toolCall","id":"call","name":"write"}]}})).unwrap();
        accept(&mut p, &mut chat, 2, json!({"type":"message_start","message":{"role":"assistant",
            "_pionLiveMessageId":"current","content":"partial"}})).unwrap();
        let snapshot = p.clone();
        let prior = RowKey::Message("prior".into());
        let current = RowKey::Message("current".into());
        assert!(std::ptr::eq(&*p.rows, &*snapshot.rows));
        assert_eq!(snapshot.tool_calls().0.len(), 1);
        accept(&mut p, &mut chat, 3, json!({"type":"message_update","_pionLiveMessageId":"current",
            "assistantMessageEvent":{"type":"text_delta","delta":" answer"}})).unwrap();
        assert!(std::ptr::eq(&*p.rows[&prior], &*snapshot.rows[&prior]));
        assert!(std::ptr::eq(&*p.tool_claims, &*snapshot.tool_claims));
        assert!(std::ptr::eq(&*p.tools.calls, &*snapshot.tools.calls));
        assert!(std::ptr::eq(&*p.execution, &*snapshot.execution));
        assert_eq!(snapshot.rows[&current].text, "partial");
        assert_eq!(p.rows[&current].text, "partial answer");
    }
    fn clip(field: &str) -> Value {
        json!({"version":1,"displayOnly":true,"truncated":true,"fields":[field]})
    }
    #[test]
    fn display_receipts_cover_message_parts_and_deltas_without_creating_identity_or_time() {
        for part in [false, true] {
            let (mut p, mut chat) = setup();
            accept(&mut p, &mut chat, 1, json!({"type":"message_start","message":{"role":"assistant","_pionLiveMessageId":"a","content":"complete body"}})).unwrap();
            let mut message = json!({"role":"assistant","_pionLiveMessageId":"a","content":"prefix"});
            if part {
                message["content"] = json!([{"type":"text","text":"prefix","_pionDisplayTruncation":clip("text")}]);
            } else {
                message["content"] = json!("");
                message["_pionDisplayTruncation"] = clip("content");
            }
            accept(&mut p, &mut chat, 2, json!({"type":"message_end","message":message})).unwrap();
            assert_eq!(chat.entries()[0].text, "complete body");
            assert!(chat.entries()[0].final_body);
            assert!(chat.message_time(&chat.entries()[0].id).is_none());
            assert!(p.identities().all(|id| id.sdk_entry_id.is_none()));
            // Unmarked empty final remains authoritative after a clipped final.
            accept(&mut p, &mut chat, 3, json!({"type":"message_end","message":{"role":"assistant","_pionLiveMessageId":"a","content":[]}})).unwrap();
            assert!(chat.entries()[0].text.is_empty());
        }
        let (mut p, mut chat) = setup();
        accept(&mut p, &mut chat, 1, json!({"type":"message_start","message":{"role":"assistant","_pionLiveMessageId":"a","content":[]}})).unwrap();
        accept(&mut p, &mut chat, 2, json!({"type":"message_update","_pionLiveMessageId":"a","assistantMessageEvent":{"type":"text_delta","delta":"prefix","_pionDisplayTruncation":clip("delta")}})).unwrap();
        assert_eq!(chat.entries()[0].text, "prefix");
        assert!(chat.entries()[0].truncated);
    }
    #[test]
    fn main_loss_markers_protect_only_the_named_body_field_and_keep_empty_finals() {
        for fields in [json!(["text"]), json!(["thinking"]), json!(["error", "diff", "outputText", "subagentBatch"]), json!([])] {
            let (mut p, mut chat) = setup();
            accept(&mut p, &mut chat, 1, json!({"type":"message_start","message":{"role":"assistant",
                "_pionLiveMessageId":"a","content":[{"type":"text","text":"draft"},{"type":"thinking","thinking":"reasoning"}]}})).unwrap();
            accept(&mut p, &mut chat, 2, json!({"type":"message_end","message":{"role":"assistant",
                "_pionLiveMessageId":"a","stopReason":"stop","content":[],"_pionLiveTruncatedFields":fields}})).unwrap();
            assert_eq!(chat.entries().len(), 1);
            let entry = &chat.entries()[0];
            let clipped = fields.as_array().unwrap().iter().any(|field| field.as_str() == Some("text"));
            assert_eq!(entry.text, if clipped { "draft" } else { "" });
            assert_eq!(entry.truncated, clipped);
            assert!(entry.final_body);
            assert!(chat.thinking_summary(&entry.id).is_none());
            accept(&mut p, &mut chat, 3, json!({"type":"message_end","message":{"role":"assistant",
                "_pionLiveMessageId":"a","content":[]}})).unwrap();
            assert!(chat.entries().iter().all(|entry| entry.text.is_empty() && !entry.truncated));
        }
    }
    #[test]
    fn main_auxiliary_error_marker_without_an_error_body_keeps_empty_final_authoritative() {
        let (mut p, mut chat) = setup();
        accept(&mut p, &mut chat, 1, json!({"type":"message_start","message":{"role":"assistant",
            "_pionLiveMessageId":"a","content":[{"type":"text","text":"draft"}]}})).unwrap();
        accept(&mut p, &mut chat, 2, json!({"type":"message_end","message":{"role":"assistant",
            "_pionLiveMessageId":"a","stopReason":"error","content":[],
            "_pionLiveTruncatedFields":["thinking","error","diff","outputText","subagentBatch"]}})).unwrap();
        assert!(chat.entries()[0].text.is_empty());
        assert!(chat.entries()[0].final_body); assert!(!chat.entries()[0].truncated);
    }
    #[test]
    fn main_clipped_snapshot_rebuilds_text_deltas_once_without_projecting_raw_thinking() {
        let (mut p, mut chat) = setup();
        accept(&mut p, &mut chat, 1, json!({"type":"message_start","message":{"role":"assistant",
            "_pionLiveMessageId":"a","content":[{"type":"text","text":"complete draft"},{"type":"thinking","thinking":"old thinking"}]}})).unwrap();
        let info = json!({"sessionFile":"/sdk/a.jsonl","liveState":{"backendId":"actual-backend","revision":2,
            "cwd":"/work","sessionPath":"/sdk/a.jsonl","events":[
                {"type":"message_start","message":{"role":"assistant","_pionLiveMessageId":"a","content":[],"_pionLiveTruncatedFields":["text"]}},
                {"type":"message_update","assistantMessageEvent":{"type":"text_delta","delta":"prefix"}}
            ]}});
        p.accept_session_state(&chat.scope().clone(), &mut chat, &info).unwrap();
        let body = chat.entries().iter().find(|entry| entry.role == Role::Assistant).unwrap();
        assert_eq!(body.text, "complete draft"); assert!(body.truncated);
        assert!(chat.thinking_summary(&body.id).is_none());
        assert_eq!(chat.entries().len(), 1);
        accept(&mut p, &mut chat, 3, json!({"type":"message_update","_pionLiveMessageId":"a",
            "assistantMessageEvent":{"type":"text_delta","delta":" suffix"}})).unwrap();
        let body = chat.entries().iter().find(|entry| entry.role == Role::Assistant).unwrap();
        assert_eq!(body.text, "complete draft suffix"); assert!(body.truncated);
    }
    #[test]
    fn native_thinking_clip_leaves_actual_empty_text_final_authoritative() {
        let (mut p, mut chat) = setup();
        accept(&mut p, &mut chat, 1, json!({"type":"message_start","message":{"role":"assistant",
            "_pionLiveMessageId":"a","content":[{"type":"text","text":"draft"},{"type":"thinking","thinking":"complete reasoning"}]}})).unwrap();
        accept(&mut p, &mut chat, 2, json!({"type":"message_end","message":{"role":"assistant",
            "_pionLiveMessageId":"a","content":[{"type":"thinking","thinking":"prefix","_pionDisplayTruncation":clip("thinking")}]}})).unwrap();
        let body = chat.entries().iter().find(|entry| entry.role == Role::Assistant).unwrap();
        assert!(body.text.is_empty()); assert!(!body.truncated);
        assert!(chat.thinking_summary(&body.id).is_none());
        assert_eq!(chat.entries().len(), 1);
    }
    #[test]
    fn public_summary_tracks_the_assistant_key_and_preserves_explicit_empty_final() {
        let (mut p, mut chat) = setup();
        accept(&mut p, &mut chat, 1, json!({"type":"message_start","message":{"role":"assistant",
            "_pionLiveMessageId":"a","content":[],"_pionThinkingSummary":{"source":"openai-responses","text":"visible draft","partial":false}}})).unwrap();
        let id = chat.entries()[0].id.clone();
        let key = chat.render_key(&id);
        assert!(chat.thinking_summary(&id).is_none());
        accept(&mut p, &mut chat, 2, json!({"type":"message_update","_pionLiveMessageId":"a",
            "message":{"role":"assistant","_pionThinkingSummary":{"source":"openai-responses","text":"draft update","partial":false}},
            "assistantMessageEvent":{"type":"thinking_delta","delta":"private"}})).unwrap();
        assert!(chat.thinking_summary(&id).is_none());
        accept(&mut p, &mut chat, 3, json!({"type":"message_end","message":{"role":"assistant",
            "_pionLiveMessageId":"a","content":[],"_pionThinkingSummary":{"source":"openai-responses","text":"visible","partial":true}}})).unwrap();
        let partial = chat.thinking_summary(&id).unwrap();
        assert_eq!(partial.text, "visible");
        assert!(partial.partial);
        accept(&mut p, &mut chat, 4, json!({"type":"message_end","message":{"role":"assistant",
            "_pionLiveMessageId":"a","_pionLiveEntryId":"verified","content":[],
            "_pionThinkingSummary":{"source":"openai-responses","text":"","partial":false}}})).unwrap();
        let sdk = EntryId::Sdk("verified".into());
        assert_eq!(chat.render_key(&sdk), key);
        assert!(chat.thinking_summary(&id).is_none());
        let final_summary = chat.thinking_summary(&sdk).unwrap();
        assert!(final_summary.text.is_empty());
        assert!(!final_summary.partial);
    }
    #[test]
    fn malformed_display_receipts_fail_atomically() {
        for marker in [json!(true), json!({"version":1,"displayOnly":false,"truncated":true,"fields":["content"]}),
            json!({"version":1,"displayOnly":true,"truncated":true,"fields":["_pionLiveEntryId"]}),
            json!({"version":1,"displayOnly":true,"truncated":true,"fields":["content","content"]})] {
            let (mut p, mut chat) = setup();
            assert_eq!(accept(&mut p, &mut chat, 1, json!({"type":"message_start","message":{"role":"user","_pionLiveMessageId":"a","content":"x","timestamp":1000,"_pionDisplayTruncation":marker}})), Err(LiveError::InvalidEvent));
            assert!(chat.entries().is_empty()); assert_eq!(p.revision(), 0);
        }
    }
    #[test]
    fn clipped_snapshot_replay_keeps_longer_body_and_source_revision_barriers() {
        let (mut p, mut chat) = setup();
        accept(&mut p, &mut chat, 1, json!({"type":"message_start","message":{"role":"assistant","_pionLiveMessageId":"a","content":"complete body"}})).unwrap();
        let info = json!({"sessionFile":"/sdk/a.jsonl","liveState":{"backendId":"actual-backend","revision":2,"cwd":"/work","sessionPath":"/sdk/a.jsonl","events":[
            {"type":"message_start","message":{"role":"assistant","_pionLiveMessageId":"a","content":[]}},
            {"type":"message_update","assistantMessageEvent":{"type":"text_delta","delta":"prefix","_pionDisplayTruncation":clip("delta")}}
        ]}});
        let scope = chat.scope().clone();
        p.accept_session_state(&scope, &mut chat, &info).unwrap();
        assert_eq!(chat.entries()[0].text, "complete body");
        accept(&mut p, &mut chat, 3, json!({"type":"message_update","_pionLiveMessageId":"a","assistantMessageEvent":{"type":"text_delta","delta":" suffix"}})).unwrap();
        assert_eq!(chat.entries()[0].text, "complete body suffix");
        assert_eq!(p.accept_session_state(&scope, &mut chat, &info), Err(LiveError::Stale));
        let mut retired_scope = scope.clone(); retired_scope.selection += 1;
        assert_eq!(p.accept_session_state(&retired_scope, &mut chat, &info), Err(LiveError::Stale));
    }
    #[test]
    fn user_clock_and_actual_annotated_turn_append_share_the_existing_row() {
        let (mut p, mut chat) = setup();
        accept(&mut p, &mut chat, 1, json!({"type":"message_start","message":{"role":"user","_pionLiveMessageId":"user-live","timestamp":1000,"content":"hello","_pionDisplayTruncation":clip("content")}})).unwrap();
        let key = chat.render_key(&chat.entries()[0].id);
        assert_eq!(chat.message_time(&chat.entries()[0].id).unwrap().timestamp, Some(1000.));
        assert!(matches!(&chat.entries()[0].id, EntryId::Live(_)));
        let id = EntryId::Sdk("user-entry".into());
        let receipt = json!({"type":"entry_appended","entry":{"type":"custom","id":"turn-receipt","customType":"pion-turn-timing","_pionLiveMessageId":"user-live",
            "data":{"version":1,"inputId":"runtime:1","userEntryId":"user-entry","startedAt":1000,"finishedAt":3000,"durationMs":2000,"outcome":"completed"}}});
        accept(&mut p, &mut chat, 3, receipt).unwrap();
        assert_eq!(chat.render_key(&id), key);
        assert_eq!(chat.turn_time(&id).unwrap().duration_ms, Some(2000.));
        assert_eq!(chat.entries().len(), 1);
        // Missing timing in an older-shaped snapshot never erases a known ending.
        let info = json!({"sessionFile":"/sdk/a.jsonl","liveState":{"backendId":"actual-backend","cwd":"/work","sessionPath":"/sdk/a.jsonl","revision":3,
            "events":[{"type":"message_end","message":{"role":"user","_pionLiveMessageId":"user-live","_pionLiveEntryId":"user-entry","timestamp":1000,"content":"hello"}}]}});
        p.accept_session_state(&chat.scope().clone(), &mut chat, &info).unwrap();
        assert_eq!(chat.turn_time(&id).unwrap().finished_at, 3000.);
        let retracted = json!({"sessionFile":"/sdk/a.jsonl","liveState":{"backendId":"actual-backend","cwd":"/work","sessionPath":"/sdk/a.jsonl","revision":4,
            "events":[{"type":"message_start","message":{"role":"user","_pionLiveMessageId":"user-live","timestamp":1000,"_pionTurnTiming":null,"content":"old snapshot body"}}]}});
        p.accept_session_state(&chat.scope().clone(), &mut chat, &retracted).unwrap();
        assert!(chat.turn_time(&id).is_none());
        assert_eq!(chat.entries()[0].text, "hello");
        assert_eq!(chat.render_key(&id), key);
    }
    #[test]
    fn actual_receipt_keeps_key_and_empty_final_clears_text_and_thinking() {
        let (mut p, mut chat) = setup();
        accept(&mut p, &mut chat, 1, json!({"type":"message_start","message":{"role":"assistant","_pionLiveMessageId":"actual-live","content":[]}})).unwrap();
        let live = chat.entries()[0].id.clone(); let key = chat.render_key(&live);
        accept(&mut p, &mut chat, 2, json!({"type":"message_update","_pionLiveMessageId":"actual-live","assistantMessageEvent":{"type":"text_delta","delta":"draft"}})).unwrap();
        accept(&mut p, &mut chat, 3, json!({"type":"entry_appended","entry":{"type":"message","id":"actual-entry","message":{"role":"assistant","_pionLiveMessageId":"actual-live"}}})).unwrap();
        assert_eq!(chat.render_key(&EntryId::Sdk("actual-entry".into())), key);
        accept(&mut p, &mut chat, 4, json!({"type":"message_end","message":{"role":"assistant","_pionLiveMessageId":"actual-live","content":[]}})).unwrap();
        assert!(chat.entries()[0].text.is_empty()); assert!(chat.entries()[0].final_body);
    }
    #[test]
    fn stale_backend_selection_and_disconnect_never_publish() {
        let (mut p, mut chat) = setup();
        let mut value = event(1, json!({"type":"agent_start"}));
        value["_pionLive"]["backendId"] = json!("old");
        assert_eq!(p.accept_event(&chat.scope().clone(), &mut chat, &value), Err(LiveError::InvalidSource));
        let mut old = chat.scope().clone(); old.selection += 1;
        assert_eq!(p.accept_event(&old, &mut chat, &event(1, json!({"type":"agent_start"}))), Err(LiveError::Stale));
        p.retire(); assert_eq!(accept(&mut p, &mut chat, 1, json!({"type":"agent_start"})), Err(LiveError::Retired));
    }
    #[test]
    fn snapshot_identity_deltas_hydrate_once_and_old_state_cannot_rewind() {
        let (mut p, mut chat) = setup();
        let info = json!({"sessionFile":"/sdk/a.jsonl", "liveState":{
            "backendId":"actual-backend","revision":3,"cwd":"/work","sessionPath":"/sdk/a.jsonl",
            "events":[
                {"type":"message_start","message":{"role":"assistant","_pionLiveMessageId":"actual-live","content":[]}},
                {"type":"message_update","assistantMessageEvent":{"type":"text_delta","delta":"snapshot"}},
                {"type":"entry_appended","entry":{"type":"message","id":"actual-entry","message":{"role":"assistant","_pionLiveMessageId":"actual-live"}}}
            ]}});
        let scope = chat.scope().clone();
        p.accept_session_state(&scope, &mut chat, &info).unwrap();
        assert_eq!(chat.entries()[0].text, "snapshot");
        assert_eq!(chat.entries()[0].id, EntryId::Sdk("actual-entry".into()));
        assert_eq!(p.accept_session_state(&scope, &mut chat, &info).unwrap().projected, 0);
        p.retire();
        let mut scope = scope;
        scope.selection += 2;
        chat.rebind(scope.clone()).unwrap();
        assert_eq!(p.rebind_session_state(&scope, &mut chat, &info).unwrap(), LiveOutcome::default());
        assert_eq!(p.scope(), &scope);
        accept(&mut p, &mut chat, 4, json!({"type":"message_update","_pionLiveMessageId":"actual-live","assistantMessageEvent":{"type":"text_delta","delta":" suffix"}})).unwrap();
        assert_eq!(p.accept_session_state(&scope, &mut chat, &info), Err(LiveError::Stale));
        assert_eq!(chat.entries()[0].text, "snapshot suffix");
    }
    #[test]
    fn metadata_only_state_can_be_followed_by_same_revision_replay_once() {
        let (mut p, mut chat) = setup();
        let scope = chat.scope().clone();
        let start = json!({"type":"message_start","message":{"role":"assistant","_pionLiveMessageId":"a","content":[]}});
        let delta = json!({"type":"message_update","_pionLiveMessageId":"a","assistantMessageEvent":{"type":"text_delta","delta":"draft"}});
        accept(&mut p, &mut chat, 1, start.clone()).unwrap();
        accept(&mut p, &mut chat, 2, delta.clone()).unwrap();
        let key = chat.render_key(&chat.entries()[0].id).unwrap();
        let metadata = json!({"sessionFile":"/sdk/a.jsonl", "liveState":{
            "backendId":"actual-backend","revision":3,"cwd":"/work","sessionPath":"/sdk/a.jsonl",
            "events":[],"truncated":true,"_pionReplayOmitted":true}});
        assert_eq!(p.accept_session_state(&scope, &mut chat, &metadata).unwrap(),
            LiveOutcome { truncated: true, ..Default::default() });
        assert_eq!(p.revision(), 3);
        assert_eq!(chat.entries().len(), 1);
        assert_eq!(chat.entries()[0].text, "draft");
        assert_eq!(accept(&mut p, &mut chat, 2, delta.clone()), Err(LiveError::Stale));

        let mut full = metadata.clone();
        full["liveState"].as_object_mut().unwrap().remove("_pionReplayOmitted");
        full["liveState"]["truncated"] = json!(false);
        full["liveState"]["events"] = json!([start, delta,
            {"type":"entry_appended","entry":{"type":"message","id":"sdk-a","message":{"role":"assistant","_pionLiveMessageId":"a"}}}
        ]);
        p.retire();
        let mut scope = scope;
        scope.selection += 2;
        chat.rebind(scope.clone()).unwrap();
        assert!(p.rebind_session_state(&scope, &mut chat, &full).unwrap().projected > 0);
        p.accept_session_state(&scope, &mut chat, &metadata).unwrap();
        assert_eq!(p.accept_session_state(&scope, &mut chat, &full).unwrap(), LiveOutcome::default());
        assert_eq!(chat.entries().len(), 1);
        assert_eq!(chat.entries()[0].text, "draft");
        assert_eq!(chat.entries()[0].id, EntryId::Sdk("sdk-a".into()));
        assert_eq!(chat.render_key(&chat.entries()[0].id), Some(key));
    }
    #[test]
    fn reselected_same_backend_retains_actual_message_association_and_key() {
        let (mut p, mut chat) = setup();
        accept(&mut p,&mut chat,1,json!({"type":"message_start","message":{
            "role":"assistant","_pionLiveMessageId":"actual-live","content":"draft"}})).unwrap();
        let id = chat.entries()[0].id.clone(); let key = chat.render_key(&id);
        p.retire(); let mut next = chat.scope().clone(); next.selection += 2;
        chat.rebind(next.clone()).unwrap();
        let info = json!({"sessionFile":"/sdk/a.jsonl","liveState":{
            "backendId":"actual-backend","cwd":"/work","sessionPath":"/sdk/a.jsonl","revision":2,
            "events":[{"type":"message_start","message":{"role":"assistant","_pionLiveMessageId":"actual-live","content":"resumed"}}]}});
        p.rebind_session_state(&next,&mut chat,&info).unwrap();
        assert_eq!(chat.entries().len(),1); assert_eq!(chat.entries()[0].text,"resumed");
        assert_eq!(chat.render_key(&id),key);
        p.retire(); assert_eq!(p.rebind_session_state(&next,&mut chat,&info),Err(LiveError::Stale));
    }
    #[test]
    fn clipped_final_preserves_body_and_unknown_live_delta_never_selects_last_row() {
        let (mut p, mut chat) = setup();
        accept(&mut p, &mut chat, 1, json!({"type":"message_start","message":{"role":"assistant","_pionLiveMessageId":"actual-live","content":[]}})).unwrap();
        accept(&mut p, &mut chat, 2, json!({"type":"message_update","_pionLiveMessageId":"actual-live","assistantMessageEvent":{"type":"text_delta","delta":"complete draft"}})).unwrap();
        let out = accept(&mut p, &mut chat, 3, json!({"type":"message_update","assistantMessageEvent":{"type":"text_delta","delta":"unowned"}})).unwrap();
        assert_eq!(out.unsupported, 1);
        accept(&mut p, &mut chat, 4, json!({"type":"message_end","message":{"role":"assistant","_pionLiveMessageId":"actual-live","content":[],"_pionLiveTruncatedFields":["text"]}})).unwrap();
        assert_eq!(chat.entries()[0].text, "complete draft");
        assert!(chat.entries()[0].final_body);
        assert!(p.identities().all(|id| id.sdk_entry_id.is_none()));
    }
    #[test]
    fn equal_text_is_distinct_private_and_images_stay_opaque() {
        let (mut p, mut chat) = setup();
        for (version, id) in [(1, "one"), (2, "two")] {
            accept(&mut p, &mut chat, version, json!({"type":"message_start","message":{"role":"user","_pionLiveMessageId":id,"content":[{"type":"text","text":"same"},{"type":"image","data":"secret"}]}})).unwrap();
        }
        let out = accept(&mut p, &mut chat, 3, json!({"type":"message_end","widgetKey":"private","message":{"content":"secret"}})).unwrap();
        assert_eq!(out.consumed_private, 1); assert_eq!(chat.entries().len(), 2);
        assert!(chat.entries().iter().all(|e| e.text == "same" && matches!(e.id, EntryId::Live(_))));
    }
}
