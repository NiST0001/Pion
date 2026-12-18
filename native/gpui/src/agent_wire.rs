//! G1 wire vocabulary and bounded in-memory decoding. No process or business dispatch.
use std::{collections::BTreeMap, fmt};
use serde::de::{self, DeserializeSeed, MapAccess, SeqAccess, Visitor};
use serde_json::{json, Map, Number, Value};

pub const FRAME_BYTES: usize = 1024 * 1024;
/// Largest integer represented exactly by both the native wire and JavaScript.
pub const SAFE_INTEGER: u64 = 9_007_199_254_740_991;
const HELLO: &str = r#"{"kind":"desktop-hello","bootstrap":1,"versions":[{"major":1,"minor":0,"supported":["control","agent"],"required":["control","agent"]}]}"#;
pub type WireResult<T> = Result<T, &'static str>;

// serde_json::Value alone loses duplicate keys. Preserve their rejection at every depth.
struct Seed;
impl<'de> DeserializeSeed<'de> for Seed {
    type Value = Value;
    fn deserialize<D: de::Deserializer<'de>>(self, decoder: D) -> Result<Value, D::Error> {
        decoder.deserialize_any(JsonVisitor)
    }
}
struct JsonVisitor;
impl JsonVisitor {
    fn child(&self) -> Seed { Seed }
}
impl<'de> Visitor<'de> for JsonVisitor {
    type Value = Value;
    fn expecting(&self, out: &mut fmt::Formatter) -> fmt::Result { out.write_str("bounded JSON") }
    fn visit_bool<E: de::Error>(self, v: bool) -> Result<Value, E> { Ok(Value::Bool(v)) }
    fn visit_i64<E: de::Error>(self, v: i64) -> Result<Value, E> { Ok(Value::Number(v.into())) }
    fn visit_u64<E: de::Error>(self, v: u64) -> Result<Value, E> { Ok(Value::Number(v.into())) }
    fn visit_f64<E: de::Error>(self, v: f64) -> Result<Value, E> {
        Number::from_f64(v).map(Value::Number).ok_or_else(|| E::custom("nonfinite number"))
    }
    fn visit_str<E: de::Error>(self, v: &str) -> Result<Value, E> { Ok(Value::String(v.into())) }
    fn visit_string<E: de::Error>(self, v: String) -> Result<Value, E> { Ok(Value::String(v)) }
    fn visit_unit<E: de::Error>(self) -> Result<Value, E> { Ok(Value::Null) }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Value, A::Error> {
        let mut values = Vec::new();
        while let Some(value) = seq.next_element_seed(self.child())? { values.push(value); }
        Ok(Value::Array(values))
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
        let mut values = Map::new();
        while let Some(key) = map.next_key::<String>()? {
            if values.contains_key(&key) { return Err(de::Error::custom("duplicate key")); }
            values.insert(key, map.next_value_seed(self.child())?);
        }
        Ok(Value::Object(values))
    }
}
pub fn parse_json(bytes: &[u8]) -> WireResult<Value> {
    if bytes.is_empty() || bytes.len() > FRAME_BYTES { return Err("frame budget"); }
    parse_logical_json(bytes)
}
fn parse_logical_json(bytes: &[u8]) -> WireResult<Value> {
    let text = std::str::from_utf8(bytes).map_err(|_| "invalid UTF-8")?;
    let mut decoder = serde_json::Deserializer::from_str(text);
    decoder.disable_recursion_limit();
    let value = Seed.deserialize(&mut decoder).map_err(|_| "invalid bounded JSON")?;
    decoder.end().map_err(|_| "trailing JSON")?;
    Ok(value)
}
pub fn encode(value: &impl serde::Serialize) -> WireResult<Vec<u8>> {
    let mut frame = vec![0; 4];
    serde_json::to_writer(&mut frame, value).map_err(|_| "JSON encoding")?;
    let size = frame.len() - 4;
    if size == 0 || size > FRAME_BYTES { return Err("frame budget"); }
    frame[..4].copy_from_slice(&(size as u32).to_be_bytes());
    Ok(frame)
}

#[derive(serde::Serialize)]
struct Request<'a> { kind: &'static str, id: u64, method: &'static str, params: &'a Value }

fn request(id: u64, method: AgentMethod, params: &Value) -> Request<'_> {
    Request { kind: "request", id, method: method.name(), params }
}

fn request_space(id: u64, method: AgentMethod, params: &Value) -> Option<usize> {
    let bytes = serde_json::to_vec(&request(id, method, params)).ok()?;
    FRAME_BYTES.checked_sub(bytes.len())
}

/// Bytes of the longest UTF-8 prefix fitting a serde_json string field, excluding quotes.
pub fn json_string_prefix(text: &str, mut available: usize) -> usize {
    for (offset, ch) in text.char_indices() {
        let bytes = match ch {
            '"' | '\\' | '\n' | '\r' | '\t' | '\x08' | '\x0c' => 2,
            '\0'..='\x1f' => 6,
            _ => ch.len_utf8(),
        };
        if bytes > available { return offset; }
        available -= bytes;
    }
    text.len()
}

/// Optional fields are packed before the guardian assigns the actual request ID.
pub fn request_headroom(method: AgentMethod, params: &Value) -> usize {
    request_space(SAFE_INTEGER, method, params).unwrap_or(0)
}
#[derive(Default)]
pub struct FrameDecoder { buffered: Vec<u8>, retired: bool }
impl FrameDecoder {
    pub fn push(&mut self, bytes: &[u8]) -> WireResult<Vec<Vec<u8>>> {
        let result = self.push_inner(bytes);
        if result.is_err() { self.retired = true; self.buffered.clear(); }
        result
    }
    fn push_inner(&mut self, bytes: &[u8]) -> WireResult<Vec<Vec<u8>>> {
        if self.retired { return Err("decoder retired"); }
        self.buffered.extend_from_slice(bytes);
        let mut frames = Vec::new();
        let mut offset = 0;
        while self.buffered.len() - offset >= 4 {
            let size = u32::from_be_bytes(self.buffered[offset..offset + 4].try_into().unwrap()) as usize;
            if size == 0 || size > FRAME_BYTES { return Err("frame budget"); }
            if self.buffered.len() - offset < size + 4 { break; }
            let payload = self.buffered[offset + 4..offset + 4 + size].to_vec();
            frames.push(payload);
            offset += size + 4;
        }
        self.buffered.drain(..offset);
        Ok(frames)
    }
    // EOF only validates framing; it supplies no child/stdio or RPC completion receipt.
    pub fn finish(&mut self) -> WireResult<()> {
        if self.retired { return Err("decoder retired"); }
        self.retired = true;
        if self.buffered.is_empty() { Ok(()) } else { Err("truncated frame") }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentMethod {
    Status, Sessions, State, Entries, Permissions, Questions, HistoryPage, HistoryIndex, DisplayRead, DisplayCollections, DisplayFavoriteSet, DisplayLayoutSet,
    PendingTarget, ClipboardAck, BusinessRequest, DraftsLoad, DraftsBind, DraftsSave, DraftsClear, DraftsDiscardLocal, DraftsList,
    TextBegin, TextAppend, TextFinish, TextRead, TextRelease,
    Start, Stop, Send, Abort, SwitchSession, NewSession, TrustGet, TrustSet, PolicyGet, PolicySet,
    PermissionResolve, QuestionResolve, CapabilityGet, CapabilityUpdate,
    ProjectList, ProjectWorktrees, ProjectCatalog, ProjectAdd, ProjectRemove, ProjectDelete, ProjectRename, ProjectSelect, ConversationSelect, ConversationStart, ConversationResume, ConversationSend, ConversationAbort, ReadingGet, ReadingSet,
    GeneratedList, GeneratedPreview, GeneratedReference, RemotePreview, RemoteOpen,
    AttachmentsPrepare, AttachmentsRecall, AttachmentsImportClipboard, AttachmentsRelease, AttachmentsPreview, QueuePreview, QueueRemove, QueueEdit, QueueSend, QueueMove, ReferencesList, ReferencesPrepare, ReferencesRelease, ReferencesPreview,
}
pub type ReadMethod = AgentMethod;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentMode { ReadOnly, Interactive }
impl AgentMethod {
    pub fn allowed(self, mode: AgentMode) -> bool {
        mode == AgentMode::Interactive || matches!(self, Self::Status | Self::Sessions | Self::State
            | Self::Entries | Self::Permissions | Self::Questions | Self::HistoryPage | Self::HistoryIndex | Self::DisplayRead | Self::DisplayCollections)
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::TextBegin=>"session.text.begin", Self::TextAppend=>"session.text.append", Self::TextFinish=>"session.text.finish", Self::TextRead=>"session.text.read", Self::TextRelease=>"session.text.release",
            Self::DraftsBind => "drafts.bind", Self::DraftsLoad => "drafts.load", Self::DraftsSave => "drafts.save", Self::DraftsClear => "drafts.clear", Self::DraftsDiscardLocal => "drafts.discardLocal", Self::DraftsList => "drafts.list",
            Self::PendingTarget => "pending.target",
            Self::BusinessRequest => "business.request", Self::ClipboardAck => "clipboard.ack",
            Self::Status => "control.status", Self::Sessions => "session.list", Self::State => "session.state",
            Self::Entries => "session.entries", Self::Permissions => "permission.pending", Self::Questions => "question.pending",
            Self::HistoryPage => "session.history.page", Self::HistoryIndex => "session.history.index", Self::DisplayRead => "display.read", Self::DisplayCollections => "display.collections",
            Self::DisplayLayoutSet => "display.layout.set",
            Self::DisplayFavoriteSet => "display.favorite.set",
            Self::Start => "agent.start", Self::Stop => "agent.stop", Self::Send => "agent.send", Self::Abort => "agent.abort",
            Self::SwitchSession => "session.switch", Self::NewSession => "session.new",
            Self::TrustGet => "project.trust.get", Self::TrustSet => "project.trust.set",
            Self::PolicyGet => "permission.policy.get", Self::PolicySet => "permission.policy.set",
            Self::PermissionResolve => "permission.resolve", Self::QuestionResolve => "question.resolve",
            Self::CapabilityGet => "capability.get", Self::CapabilityUpdate => "capability.update",
            Self::ProjectList => "project.list", Self::ProjectWorktrees => "project.worktrees",
            Self::ProjectCatalog => "project.catalog",
            Self::ProjectAdd => "project.add", Self::ProjectRemove => "project.remove", Self::ProjectDelete => "project.delete", Self::ProjectRename => "project.rename", Self::ProjectSelect => "project.select",
            Self::ConversationSelect => "conversation.select", Self::ConversationStart => "conversation.start",
            Self::ConversationResume => "conversation.resume",
            Self::ConversationSend => "conversation.send",
            Self::ConversationAbort => "conversation.abort", Self::ReadingGet => "reading.get", Self::ReadingSet => "reading.set",
            Self::AttachmentsPrepare => "attachments.prepare", Self::AttachmentsRecall => "attachments.recall",
            Self::AttachmentsImportClipboard => "attachments.importClipboard", Self::AttachmentsRelease => "attachments.release",
            Self::QueuePreview => "queue.preview",
            Self::QueueRemove => "queue.remove", Self::QueueEdit => "queue.edit", Self::QueueSend => "queue.send", Self::QueueMove => "queue.move",
            Self::ReferencesList => "references.list", Self::ReferencesPrepare => "references.prepare",
            Self::ReferencesRelease => "references.release", Self::ReferencesPreview => "references.preview", Self::AttachmentsPreview => "attachments.preview",
            Self::GeneratedList => "generated.list", Self::GeneratedPreview => "generated.preview", Self::GeneratedReference => "generated.reference",
            Self::RemotePreview => "resources.preview", Self::RemoteOpen => "resources.open",
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct Response {
    pub connection_epoch: u64, pub ticket: u64, pub id: u64,
    pub method: ReadMethod, pub result: Result<Value, String>,
}
#[derive(Debug, PartialEq)]
pub enum Incoming {
    Hello, Selected, Ready, ResponseChunk, EventChunk, Response(Response), Event { connection_epoch: u64, sequence: u64, channel: String, value: Value }, Stopped,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase { New, Hello, Selected, Accept, AwaitReady, Ready, Stopping, Stopped, Retired }
pub struct Session {
    connection_epoch: u64, phase: Phase, next_id: u64, sequence: u64, mode: AgentMode,
    pending: BTreeMap<u64, (ReadMethod, u64)>,
    response_chunks: BTreeMap<u64, (u64, String)>,
    event_chunks: BTreeMap<u64, (u64, String)>,
}
// Shared request schemas accept extension fields while retaining required fields.
fn exact(value: &Value, keys: &[&str]) -> bool {
    value.as_object().is_some_and(|map| keys.iter().all(|key| map.contains_key(*key)))
}
fn closed(value: &Value, keys: &[&str]) -> bool {
    exact(value, keys) && value.as_object().is_some_and(|map| map.len() == keys.len())
}
pub(crate) fn history_snapshot_id(value: &str) -> bool {
    value.strip_prefix("history-").is_some_and(|id| id.len() == 36 && id.bytes().enumerate().all(|(i, byte)|
        if matches!(i, 8 | 13 | 18 | 23) { byte == b'-' } else { byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte) }))
}
fn history_params(method: ReadMethod, params: &Value) -> bool {
    let page = method == ReadMethod::HistoryPage;
    let mut keys = if page { vec!["target", "before", "limit", "sourceRevision"] }
        else { vec!["target", "sourceRevision"] };
    if let Some(windowed) = params.get("windowed") {
        if windowed != true || params.get("transfer").is_some() || params.get("snapshotId").is_some() { return false; }
        keys.push("windowed");
        if page {
            if let Some(revision) = params.get("cachedRevision") {
                if !text(revision) || !params["before"].is_null() || !params["sourceRevision"].is_null()
                    || params.get("windowPreview").is_some() { return false; }
                keys.push("cachedRevision");
            }
            if let Some(rows) = params.get("windowKeys") {
                if !rows.as_array().is_some_and(|rows| rows.iter().all(text)) { return false; }
                keys.push("windowKeys");
            }
            if let Some(through) = params.get("throughEntryId") {
                if !text(through) || params.get("anchorEntryId").is_none() { return false; }
                keys.push("throughEntryId");
            }
            if let Some(from) = params.get("tailFromEntryId") {
                if !text(from) || !params["before"].is_null() || !params["sourceRevision"].is_null()
                    || params.get("anchorEntryId").is_some() || params.get("windowPreview").is_some() { return false; }
                keys.push("tailFromEntryId");
            }
            if let Some(preview) = params.get("windowPreview") {
                if preview != true || !params["before"].is_null() || params.get("anchorEntryId").is_some()
                    || !params["sourceRevision"].is_null() { return false; }
                keys.push("windowPreview");
            }
            if let Some(result) = params.get("toolResult") {
                if !text(result) || !text(&params["sourceRevision"]) || params["limit"] != 1
                    || !params["before"].is_null() || params.get("windowKeys").is_some() { return false; }
                keys.push("toolResult");
            }
        }
    }
    let optional: &[&str] = if page { &["liveProbes", "anchorEntryId", "transfer", "context"] } else { &["snapshotId", "cursor", "limit"] };
    for &key in optional {
        if params.get(key).is_some() { keys.push(key); }
    }
    if !exact(params, &keys) { return false; }
    if let Some(value) = params.get("liveProbes") {
        let Some(probes) = value.as_array() else { return false; };
        let mut seen = std::collections::BTreeSet::new();
        if !probes.iter().all(|probe| probe.as_str().is_some_and(|key| {
                key.strip_prefix("sdk:").or_else(|| key.strip_prefix("input:")).is_some_and(|id|
                    !id.is_empty() && !id.contains('\0') && seen.insert(key))
            })) { return false; }
    }
    if let Some(anchor) = params.get("anchorEntryId") {
        if !text(anchor) || !params["sourceRevision"].is_null() || !params["before"].is_null() { return false; }
    }
    if let Some(transfer) = params.get("transfer") {
        let revision = |value: &Value| value.is_null() || text(value);
        let snapshot = &transfer["snapshotId"];
        let snapshot_id = snapshot.is_null() || snapshot.as_str().is_some_and(history_snapshot_id);
        if !page || !exact(transfer, &["snapshotId", "offset", "baseRevision"])
            || !snapshot_id || !transfer["offset"].as_u64().is_some_and(|n| n <= SAFE_INTEGER)
            || !revision(&transfer["baseRevision"]) || !params["before"].is_null()
            || params.get("anchorEntryId").is_some()
            || (if snapshot.is_null() { transfer["offset"] != 0 || !params["sourceRevision"].is_null() }
                else { params["sourceRevision"].is_null() }) { return false; }
    }
    if let Some(context) = params.get("context") {
        if !page || context != true || params.get("transfer").is_none()
            || !params["transfer"]["snapshotId"].is_null() { return false; }
    }
    if !page {
        if let Some(snapshot) = params.get("snapshotId") {
            if !snapshot.as_str().is_some_and(history_snapshot_id) || !text(&params["sourceRevision"]) { return false; }
        }
        if let Some(cursor) = params.get("cursor") {
            if !cursor.as_u64().is_some_and(|n| n <= SAFE_INTEGER && (n == 0 || !params["sourceRevision"].is_null())) { return false; }
        }
        if let Some(limit) = params.get("limit") {
            if !limit.as_u64().is_some_and(|n| n >= 1 && n <= SAFE_INTEGER) { return false; }
        }
    }
    let target = &params["target"];
    let valid = exact(target, &["cwd", "sessionPath", "sessionId", "selectionRevision"])
        && text(&target["cwd"]) && text(&target["sessionPath"]) && text(&target["sessionId"])
        && id(&target["selectionRevision"]).is_ok()
        && (params["sourceRevision"].is_null() || text(&params["sourceRevision"]));
    valid && (!page || ((params["before"].is_null()
        || params["before"].as_u64().is_some_and(|n| n <= SAFE_INTEGER))
        && ((params["limit"].is_null() && params.get("transfer").is_some())
            || params["limit"].as_u64().is_some_and(|n| n >= 1 && n <= SAFE_INTEGER))))
}
fn text(value: &Value) -> bool {
    value.as_str().is_some_and(|s| !s.is_empty() && !s.contains('\0'))
}
/// Shared synchronous admission; wire encoding additionally enforces the frame budget.
pub fn validate_request(mode: AgentMode, method: AgentMethod, p: &Value) -> WireResult<()> {
    if !method.allowed(mode) { return Err("read-only method rejected"); }
    if let Some(original)=crate::agent_client::text_transport::receipt_request(method,p) {
        return validate_request(mode,method,&original);
    }
    let cwd = || exact(p, &["cwd"]) && text(&p["cwd"]);
    let snapshot_id = || p["snapshotId"].as_str().is_some_and(|id| id.len() == 36 && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-'));
    let display_path = |value: &Value| project_path(value);
    let valid = match method {
        AgentMethod::TextBegin | AgentMethod::TextAppend | AgentMethod::TextFinish | AgentMethod::TextRead | AgentMethod::TextRelease => crate::agent_client::text_transport::valid_params(method,p),
        AgentMethod::Status => p.is_null() || (exact(p, &["startupProject"]) && p["startupProject"] == true),
        AgentMethod::State | AgentMethod::Entries | AgentMethod::Permissions
        | AgentMethod::Questions | AgentMethod::Stop | AgentMethod::Abort | AgentMethod::NewSession => p.is_null(),
        AgentMethod::DraftsLoad | AgentMethod::DraftsBind | AgentMethod::DraftsSave | AgentMethod::DraftsClear | AgentMethod::DraftsDiscardLocal | AgentMethod::DraftsList => crate::draft_persistence::valid_params(method, p),
        AgentMethod::BusinessRequest => business_params(p),
        AgentMethod::DisplayRead => exact(p, &[]),
        AgentMethod::DisplayLayoutSet => exact(p, &["expected", "next"]) && p["expected"].is_object() && p["next"].is_object(),
        AgentMethod::DisplayFavoriteSet => exact(p, &["cwd", "sessionPath", "favorite", "snapshotId"])
            && display_path(&p["cwd"]) && display_path(&p["sessionPath"]) && p["favorite"].is_boolean() && snapshot_id(),
        AgentMethod::DisplayCollections => {
            let cursor = || snapshot_id() && p["offset"].as_u64().is_some_and(|n| n <= SAFE_INTEGER)
                && p["limit"].as_u64().is_some_and(|n| n >= 1 && n <= SAFE_INTEGER);
            match p["kind"].as_str() {
                Some("favorite-snapshot") if p.get("cwd").is_some() => exact(p, &["kind", "cwd"]) && display_path(&p["cwd"]),
                Some("favorite-paths") if p.get("cwd").is_some() => exact(p, &["kind", "cwd", "snapshotId", "offset", "limit"])
                    && display_path(&p["cwd"]) && cursor(),
                Some("snapshot" | "favorite-snapshot") => exact(p, &["kind"]),
                Some("favorite-paths" | "favorites" | "sort") => exact(p, &["kind", "snapshotId", "offset", "limit"]) && cursor(),
                _ => false,
            }
        }
        AgentMethod::ClipboardAck => crate::native_clipboard::valid_ack(p),
        AgentMethod::PendingTarget => exact(p, &["kind", "requestId", "cwd", "sessionPath"])
            && matches!(p["kind"].as_str(), Some("permission" | "question")) && text(&p["requestId"])
            && text(&p["cwd"]) && text(&p["sessionPath"]),
        AgentMethod::Sessions | AgentMethod::CapabilityGet => p.is_null() || cwd(),
        AgentMethod::HistoryPage | AgentMethod::HistoryIndex => history_params(method, p),
        AgentMethod::Start | AgentMethod::TrustGet | AgentMethod::PolicyGet => cwd(),
        AgentMethod::Send => exact(p, &["message"]) && p["message"].as_str().is_some_and(|s| !s.is_empty())
            && p["message"].as_str().is_some_and(|s| !crate::conversation_state::retired_slash_command(s)),
        AgentMethod::SwitchSession => exact(p, &["sessionPath"]) && text(&p["sessionPath"]),
        AgentMethod::TrustSet => exact(p, &["cwd", "trusted"]) && text(&p["cwd"])
            && (p["trusted"].is_boolean() || p["trusted"].is_null()),
        AgentMethod::PolicySet => exact(p, &["cwd", "updates"]) && text(&p["cwd"])
            && (p["updates"].is_null() || p["updates"].as_object().is_some_and(|rules| rules.iter().all(|(key, value)|
                matches!(key.as_str(), "read" | "write" | "shell" | "network" | "external")
                && matches!(value.as_str(), Some("allow" | "ask" | "deny"))))),
        AgentMethod::PermissionResolve => exact(p, &["requestId", "resolution"]) && text(&p["requestId"])
            && matches!(p["resolution"].as_str(), Some("deny" | "allow-once" | "allow-session" | "allow-project")),
        AgentMethod::QuestionResolve => {
            let r = &p["response"];
            exact(p, &["requestId", "response"]) && text(&p["requestId"])
                && ((exact(r, &["value"]) && r["value"].is_string())
                    || (exact(r, &["customAnswer"]) && text(&r["customAnswer"])
                        && r["customAnswer"].as_str().is_some_and(|s| !s.trim().is_empty()))
                    || (exact(r, &["confirmed"]) && r["confirmed"].is_boolean())
                    || (exact(r, &["cancelled"]) && r["cancelled"] == true))
        },
        AgentMethod::ProjectList => exact(p, &["selectionRevision"]) && id(&p["selectionRevision"]).is_ok(),
        AgentMethod::ProjectWorktrees => exact(p, &["cwd", "selectionRevision"]) && text(&p["cwd"])
            && id(&p["selectionRevision"]).is_ok(),
        AgentMethod::ProjectCatalog => exact(p, &["generation", "offset"]) && id(&p["generation"]).is_ok()
            && p["offset"].as_u64().is_some_and(|n| n <= SAFE_INTEGER),
        AgentMethod::ProjectAdd | AgentMethod::ProjectRemove => exact(p, &["cwd"]) && project_path(&p["cwd"]),
        AgentMethod::ProjectDelete if p["confirmed"] == true => exact(p, &["reviewId", "selected", "confirmed"])
            && text(&p["reviewId"]) && p["selected"].as_array().is_some_and(|rows|
                !rows.is_empty() && rows.iter().all(|row| row.as_u64().is_some_and(|i| i <= SAFE_INTEGER))),
        AgentMethod::ProjectDelete => exact(p, &["projectCwd", "cwd", "branch", "confirmed"]) && p["confirmed"] == false
            && project_path(&p["projectCwd"]) && project_path(&p["cwd"])
            && if p["branch"].is_null() { p["cwd"] == p["projectCwd"] } else { text(&p["branch"]) && p["cwd"] != p["projectCwd"] },
        AgentMethod::ProjectRename => exact(p, &["projectCwd", "cwd", "branch", "name"])
            && project_path(&p["projectCwd"]) && project_path(&p["cwd"])
            && (p["branch"].is_null() && p["cwd"] == p["projectCwd"] || p["branch"].as_str().is_some_and(|s| !s.is_empty()))
            && p["name"].as_str().and_then(|s| rename_folder_name(s, p["branch"].is_string())).is_some(),
        AgentMethod::ProjectSelect => exact(p, &["target", "viewEpoch"]) && id(&p["viewEpoch"]).is_ok()
            && conversation_target(&p["target"], true) && p["target"]["sessionPath"].is_null()
            && project_path(&p["target"]["cwd"]),
        AgentMethod::ConversationStart => exact(p, &["target", "mode"])
            && conversation_target(&p["target"], true) && p["target"]["sessionPath"].is_null()
            && matches!(p["mode"].as_str(), Some("build" | "plan")),
        AgentMethod::ConversationResume => exact(p, &["target"])
            && p.get("expectedLeafId").is_none_or(|v| v.is_null() || text(v))
            && conversation_target(&p["target"], false),
        AgentMethod::ConversationSelect => conversation_select_params(p),
        AgentMethod::ConversationAbort | AgentMethod::ConversationSend => {
            let send = method == AgentMethod::ConversationSend;
            (if send {
                let mut keys = vec!["target", "message", "kind", "mode"];
                if p.get("attachmentIds").is_some() { keys.push("attachmentIds"); }
                if p.get("referenceIds").is_some() { keys.push("referenceIds"); }
                if p.get("clipboard").is_some() { keys.push("clipboard"); }
                exact(p, &keys) && p.get("clipboard").is_none_or(|c| {
                    exact(c, &["ownerEpoch", "documentId", "requestId"]) && id(&c["ownerEpoch"]).is_ok()
                        && id(&c["requestId"]).is_ok() && c["documentId"].as_str().is_some_and(generated_image_id)
                        && p["kind"] == "send" && p["message"].as_str().is_some_and(|s| s.trim() == "/copy")
                }) && p.get("attachmentIds").is_none_or(attachment_ids)
                    && p.get("referenceIds").is_none_or(reference_ids)
            } else { exact(p, &["target"]) })
                && conversation_target(&p["target"], true)
                && (!send || (p["message"].as_str().is_some_and(|s| !crate::conversation_state::retired_slash_command(s))
                    && matches!(p["kind"].as_str(), Some("send" | "queue")) && matches!(p["mode"].as_str(), Some("build" | "plan"))))
        },
        AgentMethod::ReferencesList => exact(p, &["target", "query", "limit"]) && conversation_target(&p["target"], true)
            && p["query"].is_string()
            && p["limit"].as_u64().is_some_and(|n| n >= 1 && n <= SAFE_INTEGER),
        AgentMethod::ReferencesPrepare | AgentMethod::ReferencesRelease => {
            let prepare = method == AgentMethod::ReferencesPrepare;
            exact(p, if prepare { &["target", "path"] } else { &["target", "ids"] })
                && conversation_target(&p["target"], true)
                && if prepare { reference_path(&p["path"]) } else { reference_ids(&p["ids"]) }
        },
        AgentMethod::RemotePreview | AgentMethod::RemoteOpen => exact(p, &["target", "url"]) && conversation_target(&p["target"], false)
            && p["url"].as_str().is_some_and(if method == AgentMethod::RemoteOpen {
                crate::history_projection::external_url
            } else { crate::history_projection::resource_url }),
        AgentMethod::GeneratedList | AgentMethod::GeneratedPreview | AgentMethod::GeneratedReference => {
            let bound = p.get("binding").is_some();
            let keys: &[&str] = match (method, bound) {
                (AgentMethod::GeneratedList, false) => &["target"],
                (AgentMethod::GeneratedList, true) => &["target", "binding"],
                (AgentMethod::GeneratedPreview, true) => &["target", "id", "binding"],
                (AgentMethod::GeneratedReference, true) => return Err("invalid method parameters"),
                _ => &["target", "id"],
            };
            exact(p, keys) && conversation_target(&p["target"], false)
                && (method == AgentMethod::GeneratedList || p["id"].as_str().is_some_and(generated_image_id))
                && (!bound || GeneratedImageBinding::parse(&p["binding"]).is_some())
        },
        AgentMethod::ReferencesPreview => exact(p, &["target", "id"]) && conversation_target(&p["target"], true)
            && reference_ids(&json!([p["id"]])),
        AgentMethod::AttachmentsPreview => exact(p, &["target", "id"]) && conversation_target(&p["target"], true)
            && attachment_ids(&json!([p["id"]])),
        AgentMethod::AttachmentsRecall => exact(p, &["target", "entryId"]) && conversation_target(&p["target"], false)
            && text(&p["entryId"]),
        AgentMethod::AttachmentsImportClipboard => {
            let transfer = &p["transfer"];
            exact(p, &["target", "transfer"]) && conversation_target(&p["target"], true)
                && exact(transfer, &["nonce", "sequence", "byteLength", "mimeType", "identity"])
                && id(&transfer["sequence"]).is_ok()
                && transfer["byteLength"].as_u64().is_some_and(|n| n >= 1 && n <= SAFE_INTEGER)
                && matches!(transfer["mimeType"].as_str(), Some("image/png" | "image/jpeg"))
                && transfer["nonce"].as_str().is_some_and(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
                && transfer["identity"].as_str().and_then(|s| s.split_once(':')).is_some_and(|(a, b)| {
                    [a, b].into_iter().all(|n| (1..=20).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit()))
                })
        },
        AgentMethod::AttachmentsPrepare | AgentMethod::AttachmentsRelease => {
            let prepare = method == AgentMethod::AttachmentsPrepare;
            exact(p, if prepare { &["target", "path"] } else { &["target", "ids"] })
                && conversation_target(&p["target"], true)
                && (if prepare { text(&p["path"]) } else { attachment_ids(&p["ids"]) })
        },
        AgentMethod::QueuePreview | AgentMethod::QueueRemove | AgentMethod::QueueEdit | AgentMethod::QueueSend | AgentMethod::QueueMove => {
            let queue = &p["queue"];
            (match method {
                AgentMethod::QueueMove => exact(p, &["target", "queue", "toRunId"]) && text(&p["toRunId"]),
                AgentMethod::QueuePreview => exact(p, &["target", "queue", "imageIndex"])
                    && p["imageIndex"].as_u64().is_some_and(|n| n <= SAFE_INTEGER),
                _ => exact(p, &["target", "queue"]),
            }) && conversation_target(&p["target"], false)
                && exact(queue, &["backendId", "revision", "runId"]) && text(&queue["backendId"])
                && queue["revision"].as_u64().is_some_and(|n| n <= SAFE_INTEGER) && text(&queue["runId"])
        },
        AgentMethod::ReadingGet | AgentMethod::ReadingSet => {
            let target = &p["target"];
            let position = &p["position"];
            exact(p, if method == AgentMethod::ReadingGet { &["target"] } else { &["target", "position"] })
                && exact(target, &["cwd", "sessionPath", "selectionRevision"])
                && text(&target["cwd"]) && text(&target["sessionPath"]) && id(&target["selectionRevision"]).is_ok()
                && (method == AgentMethod::ReadingGet || (exact(position, &["entryId", "offset", "follow"])
                    && position["follow"].is_boolean()
                    && (text(&position["entryId"]) || (position["entryId"].is_null() && position["follow"] == true))
                    && position["offset"].as_f64().is_some_and(|n| n.is_finite() && (n != 0. || !n.is_sign_negative()))))
        },
        AgentMethod::CapabilityUpdate => {
            let c = &p["change"];
            exact(p, &["expectedRevision", "catalogueRevision", "change"])
                && p.get("cwd").is_none_or(text)
                && p["expectedRevision"].as_u64().is_some_and(|n| n <= SAFE_INTEGER)
                && text(&p["catalogueRevision"])
                && ((exact(c, &["type", "preset"]) && c["type"] == "preset"
                    && matches!(c["preset"].as_str(), Some("minimal" | "standard" | "no-skills")))
                    || (exact(c, &["type", "id", "enabled"]) && c["type"] == "toggle"
                        && text(&c["id"]) && c["enabled"].is_boolean()))
        },
    };
    if valid { Ok(()) } else { Err("agent parameters") }
}

pub(crate) fn git_conflict_path(path: &str) -> bool {
    !path.is_empty() && !path.contains(['\0', '\\'])
        && path.encode_utf16().nth(1) != Some(b':' as u16)
        && path.split('/').all(|part| !matches!(part, "" | "." | ".."))
}

// Only the new conflict routes are handled here. Host-side review ownership,
// current repository policy and the actual Git snapshot CAS remain independent.
fn git_conflict_params(p: &Value, operation: &str) -> bool {
    let args = &p["args"];
    if !project_path(&args["root"]) || args["root"] != p["target"]["cwd"]
        || !text(&args["stamp"]) || !text(&args["revision"]) || !text(&args["snapshotId"])
    {
        return false;
    }
    let path = || args["path"].as_str().is_some_and(git_conflict_path);
    let confirmed = || args["confirmed"] == true && args["sideEffectsConfirmed"] == true;
    match operation {
        "readConflict" => exact(args, &["root", "stamp", "revision", "snapshotId", "path"]) && path(),
        "resolveConflict" => exact(args, &["root", "stamp", "revision", "snapshotId", "confirmed",
            "sideEffectsConfirmed", "path", "strategy", "content"]) && confirmed() && path()
            && match args["strategy"].as_str() {
                Some("ours" | "theirs") => args["content"].is_null(),
                Some("content") => args["content"].is_string() && text(&args["reviewReceipt"]),
                _ => false,
            },
        "continueOperation" | "abortOperation" => exact(args, &["root", "stamp", "revision", "snapshotId",
            "confirmed", "sideEffectsConfirmed"]) && confirmed(),
        _ => false,
    }
}

fn business_params(p: &Value) -> bool {
    fn valid_values(v: &Value) -> bool {
        match v {
            Value::Number(_) => true,
            Value::Array(items) => items.iter().all(valid_values),
            Value::Object(items) => items.iter().all(|(k, v)| !matches!(k.as_str(),
                "__proto__" | "prototype" | "constructor" | "channel" | "ipcChannel" | "route" | "callback")
                && valid_values(v)),
            _ => true,
        }
    }
    closed(p, &["domain", "operation", "target", "args", "intentRevision"])
        && match p["domain"].as_str() {
            Some("creation") => p["target"].is_null(),
            Some("bots") => p["target"].is_null() && matches!(p["operation"].as_str(),
                Some("list" | "banks" | "local" | "plugins" | "projects" | "read" | "create" | "save" | "copy" | "archive" | "open" | "status" | "memory" | "detail" | "remember" | "update" | "forget")),
            Some("plugins") => p["target"].is_null() && matches!(p["operation"].as_str(),
                Some("snapshot" | "catalog" | "installed" | "prepare" | "apply" | "operation" | "open")),
            Some("terminal") => p["target"].is_null() && matches!(p["operation"].as_str(),
                Some("snapshot" | "open" | "read" | "write" | "resize" | "close")),
            Some("notifications") => p["target"].is_null() && match p["operation"].as_str() {
                Some("settings") => exact(&p["args"], &[]),
                Some("completion.set") => exact(&p["args"], &["enabled"]) && p["args"]["enabled"].is_boolean(),
                _ => false,
            },
            Some(crate::p4_verification::DOMAIN) => verification_params(p),
            Some("commands") if p["operation"] == "diagnostics" => !p["target"].is_null() && exact(&p["args"], &[]),
            Some("commands") => !p["args"]["rawSlash"].as_str().is_some_and(crate::conversation_state::retired_slash_command),
            Some("sessions") => match p["operation"].as_str() {
                Some("sidebar.patch") => p["target"].is_null()
                    && exact(&p["args"], &["cwd", "expectedRevision", "change"])
                    && match p["args"]["change"]["type"].as_str() {
                        Some("setFolderCollapsed" | "reorderItems" | "createFolder" | "renameFolder" | "moveFolder") => true,
                        Some("deleteFolder") => closed(&p["args"]["change"], &["type", "id"]),
                        Some("archiveSession") => {
                            let change = &p["args"]["change"];
                            closed(change, &["type", "path", "sessionId"]) && text(&change["path"]) && text(&change["sessionId"])
                        }
                        _ => false,
                    },
                Some("revert") => false,
                Some("revert.prepare") => {
                    let args = &p["args"];
                    saved_rewind_target(&p["target"])
                        && closed(args, &["entryId", "expectedLeafId", "selectionEpoch", "selectionIntent", "expectedDraftRevision"])
                        && text(&args["entryId"]) && text(&args["expectedLeafId"])
                        && id(&args["selectionEpoch"]).is_ok() && args["selectionIntent"] == p["target"]["selectionRevision"]
                        && args["expectedDraftRevision"].as_u64().is_some_and(|v| v < SAFE_INTEGER)
                }
                Some("revert.commit") => saved_rewind_target(&p["target"])
                    && closed(&p["args"], &["ticket", "confirmed"]) && p["args"]["confirmed"] == true
                    && p["args"]["ticket"].as_str().is_some_and(crate::draft_persistence::uuid_v4),
                Some("revert.status") => saved_rewind_target(&p["target"]) && closed(&p["args"], &[]),
                Some("revert.recover") => saved_rewind_target(&p["target"])
                    && closed(&p["args"], &["ticket", "expectedDraftRevision", "confirmed"])
                    && p["args"]["confirmed"] == true
                    && p["args"]["ticket"].as_str().is_some_and(crate::draft_persistence::uuid_v4)
                    && p["args"]["expectedDraftRevision"].as_u64().is_some_and(|v| v < SAFE_INTEGER),
                Some("revert.cancel") => saved_rewind_target(&p["target"])
                    && closed(&p["args"], &["ticket"])
                    && p["args"]["ticket"].as_str().is_some_and(crate::draft_persistence::uuid_v4),
                Some(op) if op.starts_with("revert.") => false,
                _ => true,
            },
            Some("git") if p["operation"] == "history" => {
                let args = &p["args"];
                let cursor = &args["cursor"];
                exact(args, &["cursor"]) && (cursor.is_null()
                    || (exact(cursor, &["revision", "offset"])
                        && cursor["revision"].as_str().is_some_and(|s| s.len() == 64
                            && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
                        && cursor["offset"].as_u64().is_some_and(|n| n <= SAFE_INTEGER)))
            }
            Some("git") if matches!(p["operation"].as_str(), Some("readConflict" | "resolveConflict" | "continueOperation" | "abortOperation")) =>
                git_conflict_params(p, p["operation"].as_str().unwrap_or_default()),
            Some("models" | "capabilities" | "tasks" | "git" | "usage" | "preferences") => true,
            _ => false,
        }
        && p["operation"].as_str().is_some_and(|s| !s.is_empty()
            && s.as_bytes()[0].is_ascii_lowercase() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-'))
        && id(&p["intentRevision"]).is_ok()
        && (p["target"].is_null() || conversation_target(&p["target"], true))
        && valid_values(p)
}
// `workflows` is the legacy wire domain for standalone verification only.
// Mirror native-p4-verification.ts; the host still owns canonical paths and run identity.
fn verification_params(p: &Value) -> bool {
    fn nonblank(v: &Value) -> bool {
        text(v) && v.as_str().is_some_and(|s| s.chars().any(|c| !matches!(c,
            '\u{0009}'..='\u{000d}' | ' ' | '\u{00a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}'
            | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}')))
    }
    fn kinds(v: &Value) -> bool {
        v.as_array().is_some_and(|items| (1..=4).contains(&items.len())
            && items.iter().enumerate().all(|(i, item)|
                matches!(item.as_str(), Some("typecheck" | "lint" | "test" | "build")) && !items[..i].contains(item)))
    }
    let target = &p["target"];
    if target.is_null() { return false; }
    let args = &p["args"];
    let confirmed_cwd = || nonblank(&args["confirmedCwd"]) && args["confirmedCwd"] == target["cwd"];
    let run_source = || nonblank(&args["id"])
        && args["expectedRevision"].as_u64().is_some_and(|n| n <= SAFE_INTEGER);
    let operation = p["operation"].as_str();
    match operation {
        Some("verification.discover" | "verification.list" | "verification.policy.get") => closed(args, &[]),
        Some("verification.detail") => closed(args, &["id", "expectedRevision"]) && run_source(),
        Some("verification.start") => closed(args, &["confirmedCwd", "kinds"]) && confirmed_cwd() && kinds(&args["kinds"]),
        Some("verification.cancel" | "verification.repair") => {
            closed(args, &["id", "expectedRevision", "confirmedCwd", "confirmedTargetId"])
                && confirmed_cwd() && run_source() && args["confirmedTargetId"] == args["id"]
                && (operation != Some("verification.repair") || !target["sessionPath"].is_null())
        }
        Some("verification.policy.set") => confirmed_cwd() && args.as_object().is_some_and(|patch| {
            patch.len() > 1 && patch.iter().all(|(key, value)| match key.as_str() {
                "confirmedCwd" => true,
                "autoRun" | "autoRepair" => value.is_boolean(),
                "maxRepairAttempts" => value.as_u64().is_some_and(|n| n <= SAFE_INTEGER),
                "selectedKinds" => kinds(value),
                _ => false,
            })
        }),
        _ => false,
    }
}
fn saved_rewind_target(t: &Value) -> bool {
    conversation_target(t, false) && text(&t["sessionId"])
        && ["cwd", "sessionPath"].into_iter().all(|k| t[k].as_str().is_some_and(|s| s.starts_with('/')))
}
pub(crate) fn conversation_target(t: &Value, new_allowed: bool) -> bool {
    exact(t, &["cwd", "sessionPath", "sessionId", "selectionRevision"]) && text(&t["cwd"]) && id(&t["selectionRevision"]).is_ok()
        && ((new_allowed && t["sessionPath"].is_null() && t["sessionId"].is_null()) || (text(&t["sessionPath"]) && text(&t["sessionId"])))
}
fn conversation_select_params(p: &Value) -> bool {
    let target = &p["target"];
    if let Some(source) = p.get("catalogSource") {
        return exact(p, &["target", "viewEpoch", "catalogSource"]) && id(&p["viewEpoch"]).is_ok()
            && conversation_target(target, false)
            && exact(source, &["cwd", "selectionRevision", "target", "generation"])
            && text(&source["cwd"]) && id(&source["generation"]).is_ok()
            // A source without any local selection may still be at revision zero.
            && source["selectionRevision"].as_u64().zip(target["selectionRevision"].as_u64())
                .is_some_and(|(old, next)| next > old)
            && (source["target"].is_null() || (conversation_target(&source["target"], true)
                && source["target"]["cwd"] == source["cwd"]
                && source["target"]["selectionRevision"] == source["selectionRevision"]));
    }
    exact(p, &["target"]) && p.get("viewEpoch").is_none_or(|v| id(v).is_ok())
        && conversation_target(target, true)
}
/// Match Git worktree creation: feature/ui uses a single feature-ui directory.
pub fn rename_folder_name(name: &str, branch: bool) -> Option<String> {
    if name.trim() != name || name.contains('\\') || name.chars().any(char::is_control)
        || !branch && name.contains('/') || name.split('/').any(|s| matches!(s, "" | "." | "..") || s.eq_ignore_ascii_case(".git")) {
        return None;
    }
    if !branch { return Some(name.to_owned()); }
    if name.contains(':') { return None; }
    let folder = name.replace('/', "-");
    let folder = folder.trim_matches('-');
    Some(if matches!(folder, "" | "." | "..") || folder.eq_ignore_ascii_case(".git") { "branch" } else { folder }.to_owned())
}

fn project_path(value: &Value) -> bool {
    text(value) && value.as_str().is_some_and(|cwd| std::path::Path::new(cwd).is_absolute())
}
fn reference_path(value: &Value) -> bool {
    value.as_str().is_some_and(|s| !s.is_empty() && !s.contains('\0') && !s.starts_with('/')
        && s.split('/').all(|part| !part.is_empty() && part != "." && part != ".."))
}
fn reference_ids(value: &Value) -> bool { opaque_ids(value, "reference-") }
fn attachment_ids(value: &Value) -> bool { opaque_ids(value, "attachment-") }
pub(crate) fn opaque_ids(value: &Value, prefix: &str) -> bool {
    let Some(ids) = value.as_array() else { return false; };
    let mut seen = std::collections::BTreeSet::new();
    ids.iter().all(|id| id.as_str().and_then(|s| s.strip_prefix(prefix))
        .is_some_and(|id| uuid_v4(id) && seen.insert(id)))
}
fn id(value: &Value) -> WireResult<u64> {
    value.as_u64().filter(|v| *v > 0 && *v <= SAFE_INTEGER).ok_or("unsafe identity")
}
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct GeneratedImageBinding {
    assistant: Option<String>,
    call: String,
    result: String,
}
impl GeneratedImageBinding {
    pub fn new(assistant: Option<&str>, call: &str, result: &str) -> Option<Self> {
        fn valid(id: &str) -> bool {
            !id.is_empty() && id.bytes().all(|b| b.is_ascii_graphic())
        }
        if !valid(call) || !valid(result) || assistant.is_some_and(|id| !valid(id) || id == result) {
            return None;
        }
        Some(Self { assistant: assistant.map(str::to_owned), call: call.into(), result: result.into() })
    }

    pub fn parse(value: &Value) -> Option<Self> {
        let assistant = if value.get("assistantEntryId").is_some() {
            if !closed(value, &["assistantEntryId", "toolCallId", "resultEntryId"]) { return None; }
            Some(value["assistantEntryId"].as_str()?)
        } else {
            if !closed(value, &["toolCallId", "resultEntryId"]) { return None; }
            None
        };
        Self::new(assistant, value["toolCallId"].as_str()?, value["resultEntryId"].as_str()?)
    }

    pub fn wire(&self) -> Value {
        let mut binding = json!({"toolCallId": self.call, "resultEntryId": self.result});
        if let Some(assistant) = &self.assistant { binding["assistantEntryId"] = json!(assistant); }
        binding
    }
}

pub use uuid_v4 as generated_image_id;
pub fn uuid_v4(id: &str) -> bool {
    let b = id.as_bytes();
    b.len() == 36 && b.iter().enumerate().all(|(i, c)| if [8, 13, 18, 23].contains(&i) { *c == b'-' }
        else { c.is_ascii_digit() || (b'a'..=b'f').contains(c) })
        && b[14] == b'4' && matches!(b[19], b'8' | b'9' | b'a' | b'b')
}
/// Private owner hint; it carries no lifecycle or mutation receipt.
/// Bits 1..8 follow native-display-invalidation.ts; 16/32/64/128 follow
/// AGENT_CACHED_DISPLAY_DOMAINS in desktop-protocol/agent.ts.
pub fn display_invalidated_domains(value: &Value) -> Option<u8> {
    value["domains"].as_u64().filter(|domains| (1..=255).contains(domains)).map(|domains| domains as u8)
}
pub const CREATION_PROJECT_CHANGED: &str = "pion:creation-project-changed";
pub const CREATION_RENDER_PROGRESS: &str = "pion:creation-render-progress";
fn channel_allowed(channel: &str) -> bool {
    matches!(channel, "pion:agent-event" | "pion:agent-status" | "pion:agent-run-checkpoint"
        | "pion:agent-run-telemetry" | "pion:agent-state" | "pion:agent-sessions"
        | "pion:subagent-sessions" | "pion:agent-running-sessions" | "pion:agent-unread-sessions" | "pion:agent-tree"
        | "pion:tool-permission-requests" | "pion:extension-ui-requests" | "pion:git-snapshot"
        | "pion:verification-runs" | "pion:verification-log" | CREATION_PROJECT_CHANGED | CREATION_RENDER_PROGRESS
        | "pion:model-provider-auth-state" | "pion:native-generated-image" | "pion:native-clipboard"
        | "pion:display-invalidated")
}
fn input_fields(value: &Value, expected: &Value) -> bool {
    expected.as_object().is_some_and(|fields| fields.iter().all(|(key, expected)| value.get(key) == Some(expected)))
}
impl Session {
    pub fn new(connection_epoch: u64) -> WireResult<Self> { Self::new_interactive(connection_epoch) }
    pub fn new_interactive(connection_epoch: u64) -> WireResult<Self> {
        Self::with_mode(connection_epoch, AgentMode::Interactive)
    }
    pub fn new_read_only(connection_epoch: u64) -> WireResult<Self> {
        Self::with_mode(connection_epoch, AgentMode::ReadOnly)
    }
    fn with_mode(connection_epoch: u64, mode: AgentMode) -> WireResult<Self> {
        if connection_epoch == 0 { return Err("missing connection epoch"); }
        Ok(Self { connection_epoch, phase: Phase::New, next_id: 1, sequence: 0, mode, pending: BTreeMap::new(), response_chunks: BTreeMap::new(), event_chunks: BTreeMap::new() })
    }
    pub fn hello(&mut self) -> WireResult<Vec<u8>> {
        if self.phase != Phase::New { return Err("hello order"); }
        let frame = encode(&parse_json(HELLO.as_bytes())?)?;
        self.phase = Phase::Hello;
        Ok(frame)
    }
    pub fn accept(&mut self) -> WireResult<Vec<u8>> {
        if self.phase != Phase::Accept { return Err("accept order"); }
        let frame = encode(&json!({"kind":"desktop-accept","major":1,"minor":0,"families":["agent","control"],"responseChunks":true,"eventChunks":true}))?;
        self.phase = Phase::AwaitReady;
        // Ready receipt is still required before request admission.
        Ok(frame)
    }
    pub fn read(&mut self, method: ReadMethod, params: Value, ticket: u64) -> WireResult<(u64, Vec<u8>)> {
        self.request(method, params, ticket)
    }
    pub fn request(&mut self, method: AgentMethod, params: Value, ticket: u64) -> WireResult<(u64, Vec<u8>)> {
        self.request_ref(method, &params, ticket)
    }
    pub(crate) fn request_ref(&mut self, method: AgentMethod, params: &Value, ticket: u64) -> WireResult<(u64, Vec<u8>)> {
        if self.phase != Phase::Ready && !(self.phase == Phase::Stopping && method == AgentMethod::ClipboardAck) { return Err("connection not ready"); }
        if ticket == 0 || self.next_id > SAFE_INTEGER { return Err("request admission"); }
        validate_request(self.mode, method, params)?;
        let request_id = self.next_id;
        let frame = encode(&request(request_id, method, params))?;
        self.next_id += 1;
        self.pending.insert(request_id, (method, ticket));
        Ok((request_id, frame))
    }
    pub fn receive(&mut self, bytes: &[u8]) -> WireResult<Incoming> {
        if self.phase == Phase::Retired { return Err("connection retired"); }
        let result = parse_json(bytes).and_then(|value| self.receive_value(value));
        // Framing/IO is owned by the guardian. An isolated display payload or
        // response never retires an established connection.
        if result.is_err() && !self.accepting_messages() { self.retire(); }
        result
    }
    fn receive_value(&mut self, mut value: Value) -> WireResult<Incoming> {
        match self.phase {
            Phase::Hello if input_fields(&value, &parse_json(HELLO.as_bytes())?) => { self.phase = Phase::Selected; return Ok(Incoming::Hello); }
            Phase::Selected if input_fields(&value, &json!({"kind":"desktop-selected","major":1,"minor":0,"families":["agent","control"]})) => {
                self.phase = Phase::Accept; return Ok(Incoming::Selected);
            }
            Phase::AwaitReady => {
                let expected = if self.mode == AgentMode::ReadOnly { json!({"kind":"ready","agentEnabled":false,"readOnly":true}) }
                    else { json!({"kind":"ready","agentEnabled":true}) };
                if !input_fields(&value, &expected) { return Err("ready mode mismatch"); }
                self.phase = Phase::Ready; return Ok(Incoming::Ready);
            }
            Phase::Ready => {},
            Phase::Stopping if input_fields(&value, &json!({"kind":"stopped"})) => { self.phase = Phase::Stopped; return Ok(Incoming::Stopped); }
            Phase::Stopping => {},
            _ => return Err("handshake or connection order"),
        }
        match value["kind"].as_str() {
            Some("event-chunk") => {
                let event_sequence = id(&value["eventSequence"])?;
                if event_sequence <= self.sequence { return Err("stale event chunk"); }
                let sequence = value["sequence"].as_u64().filter(|n| *n <= SAFE_INTEGER);
                let done = value["done"].as_bool();
                let data = value["data"].as_str();
                let expected = self.event_chunks.get(&event_sequence).map_or(0, |(next, _)| *next);
                if sequence != Some(expected) || done.is_none() || data.is_none_or(str::is_empty) {
                    self.event_chunks.remove(&event_sequence);
                    return Err("invalid event chunk");
                }
                let (next, json) = self.event_chunks.entry(event_sequence).or_default();
                *next += 1;
                json.push_str(data.unwrap());
                if !done.unwrap() { return Ok(Incoming::EventChunk); }
                let (_, json) = self.event_chunks.remove(&event_sequence).unwrap();
                let event = parse_logical_json(json.as_bytes())?;
                if event["kind"] != "event" || event["sequence"].as_u64() != Some(event_sequence) {
                    return Err("invalid event chunk identity");
                }
                self.receive_value(event)
            }
            Some("response-chunk") => {
                let request_id = id(&value["id"])?;
                if !self.pending.contains_key(&request_id) { return Err("unknown response chunk"); }
                let sequence = value["sequence"].as_u64().filter(|n| *n <= SAFE_INTEGER);
                let done = value["done"].as_bool();
                let data = value["data"].as_str();
                let expected = self.response_chunks.get(&request_id).map_or(0, |(next, _)| *next);
                if sequence != Some(expected) || done.is_none() || data.is_none_or(str::is_empty) {
                    self.response_chunks.remove(&request_id);
                    return self.receive_value(json!({"kind":"response","id":request_id,"ok":false,"error":"invalid-response"}));
                }
                let (next, json) = self.response_chunks.entry(request_id).or_default();
                *next += 1;
                json.push_str(data.unwrap());
                if !done.unwrap() { return Ok(Incoming::ResponseChunk); }
                let (_, json) = self.response_chunks.remove(&request_id).unwrap();
                let response = parse_logical_json(json.as_bytes()).ok().filter(|v|
                    v["kind"] == "response" && v["id"].as_u64() == Some(request_id));
                self.receive_value(response.unwrap_or_else(|| json!({"kind":"response","id":request_id,"ok":false,"error":"invalid-response"})))
            }
            Some("response") => {
                let request_id = id(&value["id"])?;
                self.response_chunks.remove(&request_id);
                if !self.pending.contains_key(&request_id) && request_id < self.next_id { return Err("stale response"); }
                let result = match value["ok"].as_bool() {
                    Some(true) if value.get("value").is_some() => Ok(value["value"].take()),
                    Some(false) => match value["error"].take() {
                        Value::String(error) if !error.is_empty() => Err(error),
                        _ => Err("invalid-response".into()),
                    },
                    _ => Err("invalid-response".into()),
                };
                let (method, ticket) = self.pending.remove(&request_id).ok_or("unknown response")?;
                Ok(Incoming::Response(Response { connection_epoch: self.connection_epoch, ticket, id: request_id, method, result }))
            }
            Some("event") if value.get("value").is_some() => {
                let sequence = id(&value["sequence"])?;
                if sequence <= self.sequence { return Err("stale event"); }
                let channel = match value["channel"].take() {
                    Value::String(channel) if channel_allowed(&channel) => channel,
                    _ => return Err("unknown channel"),
                };
                if channel == "pion:display-invalidated" {
                    display_invalidated_domains(&value["value"]).ok_or("invalid display invalidation")?;
                }
                if channel == "pion:native-clipboard" {
                    if self.mode != AgentMode::Interactive { return Err("read-only clipboard event"); }
                    crate::native_clipboard::validate(&value["value"])?;
                }
                self.sequence = sequence;
                Ok(Incoming::Event { connection_epoch: self.connection_epoch, sequence, channel, value: value["value"].take() })
            }
            _ => Err("unknown message"),
        }
    }
    pub fn shutdown(&mut self) -> WireResult<Vec<u8>> {
        if self.phase != Phase::Ready { return Err("shutdown order"); }
        let frame = encode(&json!({"kind":"shutdown"}))?;
        self.phase = Phase::Stopping;
        Ok(frame)
    }
    pub fn retire(&mut self) { self.phase = Phase::Retired; self.response_chunks.clear(); self.event_chunks.clear(); }
    pub fn pending_len(&self) -> usize { self.pending.len() }
    pub(crate) fn accepting_messages(&self) -> bool { matches!(self.phase, Phase::Ready | Phase::Stopping) }
    pub(crate) fn next_request_headroom(&self, method: AgentMethod, params: &Value) -> usize {
        request_space(self.next_id, method, params).unwrap_or(0)
    }
}

#[cfg(test)]
mod tests;
