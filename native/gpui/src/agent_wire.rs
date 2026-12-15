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
    ProjectList, ProjectWorktrees, ProjectCatalog, ProjectAdd, ProjectRemove, ProjectSelect, ConversationSelect, ConversationStart, ConversationResume, ConversationSend, ConversationAbort, ReadingGet, ReadingSet,
    GeneratedList, GeneratedPreview, GeneratedReference, RemotePreview, RemoteOpen,
    AttachmentsPrepare, AttachmentsImportClipboard, AttachmentsRelease, AttachmentsPreview, QueueRemove, QueueEdit, QueueSend, QueueMove, ReferencesList, ReferencesPrepare, ReferencesRelease, ReferencesPreview,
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
            Self::ProjectAdd => "project.add", Self::ProjectRemove => "project.remove", Self::ProjectSelect => "project.select",
            Self::ConversationSelect => "conversation.select", Self::ConversationStart => "conversation.start",
            Self::ConversationResume => "conversation.resume",
            Self::ConversationSend => "conversation.send",
            Self::ConversationAbort => "conversation.abort", Self::ReadingGet => "reading.get", Self::ReadingSet => "reading.set",
            Self::AttachmentsPrepare => "attachments.prepare", Self::AttachmentsImportClipboard => "attachments.importClipboard", Self::AttachmentsRelease => "attachments.release",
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
        AgentMethod::QueueRemove | AgentMethod::QueueEdit | AgentMethod::QueueSend | AgentMethod::QueueMove => {
            let queue = &p["queue"];
            (if method == AgentMethod::QueueMove { exact(p, &["target", "queue", "toRunId"]) && text(&p["toRunId"]) }
                else { exact(p, &["target", "queue"]) }) && conversation_target(&p["target"], false)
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
                Some("list" | "banks" | "local" | "plugins" | "projects" | "read" | "create" | "save" | "copy" | "archive" | "open" | "memory" | "detail" | "remember" | "update" | "forget")),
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
                        Some("setFolderCollapsed" | "reorderItems") => true,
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
mod tests {
    use super::*;
    const GIT_CONFLICT_TEXT_BYTES: usize = FRAME_BYTES;
    #[test]
    fn string_prefix_matches_serde_at_every_escape_and_utf8_boundary() {
        let text = (0u8..=127).map(char::from).collect::<String>() + "汉字🙂\u{2028}";
        let mut used = 0;
        for (offset, ch) in text.char_indices() {
            let next = serde_json::to_vec(&text[..offset + ch.len_utf8()]).unwrap().len() - 2;
            for budget in used..next { assert_eq!(json_string_prefix(&text, budget), offset); }
            used = next;
        }
        assert_eq!(json_string_prefix(&text, used), text.len());
    }
    #[test]
    fn large_response_chunks_preserve_pending_identity_and_full_body() {
        let mut wire = Session::new(17).unwrap();
        wire.phase = Phase::Ready;
        let (id, _) = wire.request(AgentMethod::Status, Value::Null, 91).unwrap();
        let text = "正文\\\"\n🙂".repeat(800_000);
        assert!(text.len() > 8 * 1024 * 1024);
        let response = serde_json::to_string(&json!({"kind":"response","id":id,"ok":true,"value":text})).unwrap();
        let mut offset = 0;
        let mut sequence = 0;
        while offset < response.len() {
            let mut end = (offset + 100_000).min(response.len());
            while !response.is_char_boundary(end) { end -= 1; }
            let done = end == response.len();
            let chunk = serde_json::to_vec(&json!({"kind":"response-chunk","id":id,"sequence":sequence,
                "done":done,"data":&response[offset..end]})).unwrap();
            assert!(chunk.len() <= FRAME_BYTES);
            let incoming = wire.receive(&chunk).unwrap();
            if done {
                let Incoming::Response(reply) = incoming else { panic!("missing final response"); };
                assert_eq!((reply.connection_epoch, reply.id, reply.ticket), (17, id, 91));
                assert_eq!(reply.result.unwrap(), json!(text));
                assert_eq!(wire.pending_len(), 0);
            } else {
                assert_eq!(incoming, Incoming::ResponseChunk);
                assert_eq!(wire.pending_len(), 1);
            }
            offset = end; sequence += 1;
        }
    }
    #[test]
    fn large_event_chunks_restore_clipboard_once_without_releasing_requests() {
        let mut wire = Session::new(17).unwrap();
        wire.phase = Phase::Ready;
        let (id, _) = wire.request(AgentMethod::Status, Value::Null, 91).unwrap();
        let text = "a".repeat(2 * 1024 * 1024);
        let event = json!({"kind":"event","sequence":1,"channel":"pion:native-clipboard","value":{
            "version":1,"id":"00000000-0000-4000-8000-000000000001","ownerEpoch":17,
            "documentId":"00000000-0000-4000-8000-000000000002","requestId":id,
            "contextDigest":"0".repeat(64),"textBytes":text.len(),
            "textSha256":"5256ec18f11624025905d057d6befb03d77b243511ac5f77ed5e0221ce6d84b5","text":text}});
        let encoded = serde_json::to_string(&event).unwrap();
        let mut last = None;
        for (sequence, data) in encoded.as_bytes().chunks(100_000).enumerate() {
            let done = (sequence + 1) * 100_000 >= encoded.len();
            let chunk = serde_json::to_vec(&json!({"kind":"event-chunk","eventSequence":1,
                "sequence":sequence,"done":done,"data":std::str::from_utf8(data).unwrap()})).unwrap();
            assert!(chunk.len() <= FRAME_BYTES);
            let incoming = wire.receive(&chunk).unwrap();
            assert_eq!(wire.pending_len(), 1);
            if done { last = Some(incoming); }
            else { assert_eq!(incoming, Incoming::EventChunk); assert_eq!(wire.sequence, 0); }
        }
        assert_eq!(last.unwrap(), Incoming::Event { connection_epoch:17, sequence:1,
            channel:"pion:native-clipboard".into(), value:event["value"].clone() });
        assert!(wire.event_chunks.is_empty());
        assert_eq!(wire.pending.get(&id), Some(&(AgentMethod::Status, 91)));
        assert_eq!(wire.receive(&serde_json::to_vec(&json!({"kind":"event","sequence":1,
            "channel":"pion:agent-status","value":null})).unwrap()), Err("stale event"));
    }
    #[test]
    fn reference_paths_and_opaque_lists_follow_shared_linux_rules() {
        for path in [".git/config", "目录/带:冒号\\反斜杠\n.txt", &"长".repeat(5000)] {
            assert!(reference_path(&json!(path)));
        }
        for path in ["", "/absolute", "a/../b", "a/./b", "a//b", "a\0b"] {
            assert!(!reference_path(&json!(path)));
        }
        let ids: Vec<String> = (0..64).map(|n| format!("reference-00000000-0000-4000-8000-{n:012x}")).collect();
        assert!(reference_ids(&json!(ids)));
        assert!(!reference_ids(&json!([ids[0], ids[0]])));
        assert!(!attachment_ids(&json!([ids[0]])));
    }
    #[test]
    fn retired_image_reply_discards_only_its_partial_body() {
        let mut wire = Session::new(17).unwrap();
        wire.phase = Phase::Ready;
        let (id, _) = wire.request(AgentMethod::Status, Value::Null, 91).unwrap();
        let (other, _) = wire.request(AgentMethod::Status, Value::Null, 92).unwrap();
        let chunk = |id| serde_json::to_vec(&json!({"kind":"response-chunk","id":id,"sequence":0,
            "done":false,"data":"{"})).unwrap();
        for id in [id, other] { assert_eq!(wire.receive(&chunk(id)).unwrap(), Incoming::ResponseChunk); }
        let failure = json!({"kind":"response","id":id,"ok":false,"error":"operation-failed"});
        let Incoming::Response(reply) = wire.receive(&serde_json::to_vec(&failure).unwrap()).unwrap() else { panic!(); };
        assert_eq!((reply.ticket, reply.result), (91, Err("operation-failed".into())));
        assert!(!wire.response_chunks.contains_key(&id));
        let success = json!({"kind":"response","id":other,"ok":true,"value":42}).to_string();
        let last = json!({"kind":"response-chunk","id":other,"sequence":1,"done":true,"data":&success[1..]});
        let Incoming::Response(reply) = wire.receive(&serde_json::to_vec(&last).unwrap()).unwrap() else { panic!(); };
        assert_eq!((reply.ticket, reply.result), (92, Ok(json!(42))));
        assert_eq!(wire.pending_len(), 0);
        assert!(wire.response_chunks.is_empty());
    }

    #[test]
    fn malformed_chunk_sequence_finishes_only_its_original_ticket() {
        let mut wire = Session::new(17).unwrap();
        wire.phase = Phase::Ready;
        let (id, _) = wire.request(AgentMethod::Status, Value::Null, 91).unwrap();
        let (other, _) = wire.request(AgentMethod::Status, Value::Null, 92).unwrap();
        let chunk = |id, sequence| serde_json::to_vec(&json!({"kind":"response-chunk","id":id,"sequence":sequence,
            "done":false,"data":"{"})).unwrap();
        assert_eq!(wire.receive(&chunk(other + 1, 0)), Err("unknown response chunk"));
        assert_eq!(wire.receive(&chunk(id, 0)).unwrap(), Incoming::ResponseChunk);
        let Incoming::Response(reply) = wire.receive(&chunk(id, 2)).unwrap() else { panic!(); };
        assert_eq!((reply.id, reply.ticket, reply.result), (id, 91, Err("invalid-response".into())));
        assert!(wire.pending.contains_key(&other));
        assert!(wire.response_chunks.is_empty());
    }
    #[test]
    fn display_read_is_the_ninth_readonly_method_with_exact_empty_params() {
        assert_eq!(AgentMethod::DisplayRead.name(), "display.read");
        assert_eq!(AgentMethod::DisplayCollections.name(), "display.collections");
        assert!(validate_request(AgentMode::ReadOnly, AgentMethod::DisplayCollections, &json!({"kind":"snapshot"})).is_ok());
        assert!(validate_request(AgentMode::ReadOnly, AgentMethod::DisplayCollections, &json!({"kind":"sort", "snapshotId":"00000000-0000-0000-0000-000000000000", "offset":0, "limit":64})).is_ok());
        assert!(validate_request(AgentMode::ReadOnly, AgentMethod::DisplayCollections, &json!({"kind":"snapshot", "cwd":"/x"})).is_ok());
        assert!(validate_request(AgentMode::ReadOnly, AgentMethod::DisplayRead, &json!({})).is_ok());
        for p in [Value::Null, json!([])] {
            assert!(validate_request(AgentMode::ReadOnly, AgentMethod::DisplayRead, &p).is_err());
        }
        assert!(validate_request(AgentMode::ReadOnly, AgentMethod::BusinessRequest, &json!({})).is_err());
        let mut session = Session::new_read_only(7).unwrap();
        session.hello().unwrap(); session.receive(HELLO.as_bytes()).unwrap();
        session.receive(br#"{"kind":"desktop-selected","major":1,"minor":0,"families":["agent","control"]}"#).unwrap();
        session.accept().unwrap(); session.receive(br#"{"kind":"ready","agentEnabled":false,"readOnly":true}"#).unwrap();
        let (id, _) = session.request(AgentMethod::DisplayRead, json!({}), 9).unwrap();
        let oversized = json!({"kind":"response","id":id,"ok":true,"value":{"metadata":"x".repeat(65536)}});
        assert!(matches!(session.receive(&serde_json::to_vec(&oversized).unwrap()),
            Ok(Incoming::Response(Response { result: Ok(_), .. }))));
        assert!(session.request(AgentMethod::DisplayRead, json!({}), 10).is_ok());
    }
    #[test]
    fn creation_change_preserves_connection_epoch_and_pending_request() {
        let mut session = ready();
        session.request(AgentMethod::Status, Value::Null, 91).unwrap();
        let frame = br#"{"kind":"event","sequence":1,"channel":"pion:creation-project-changed","value":{"projectId":"movie","revision":8}}"#;
        assert_eq!(session.receive(frame).unwrap(), Incoming::Event { connection_epoch: 7, sequence: 1,
            channel: CREATION_PROJECT_CHANGED.into(), value: json!({"projectId":"movie","revision":8}) });
        assert_eq!(session.pending_len(), 1);
    }
    #[test]
    fn display_recovery_hint_keeps_domain_bits_and_ignores_extensions() {
        for domains in 1..=255 {
            let mut session = ready();
            let frame = json!({"kind":"event","sequence":1,"channel":"pion:display-invalidated","value":{"domains":domains}});
            assert!(session.receive(&serde_json::to_vec(&frame).unwrap()).is_ok());
            assert_eq!(session.receive(&serde_json::to_vec(&frame).unwrap()).unwrap_err(), "stale event");
        }
        for value in [json!({"domains":0}), json!({"domains":256}), json!({"domains":-1}),
            json!({"domains":1.5}), json!({"domains":"1"}), json!({})] {
            let mut session = ready();
            let frame = json!({"kind":"event","sequence":1,"channel":"pion:display-invalidated","value":value});
            assert_eq!(session.receive(&serde_json::to_vec(&frame).unwrap()).unwrap_err(), "invalid display invalidation");
        }
    }

    #[test]
    fn clipboard_binding_is_optional_explicit_exact_and_readonly_closed() {
        let mut p = json!({"target":{"cwd":"/p","sessionPath":"/s","sessionId":"s","selectionRevision":1},
            "message":" /copy ","kind":"send","mode":"build",
            "clipboard":{"ownerEpoch":7,"documentId":"11234567-89ab-4def-8123-456789abcdef","requestId":42}});
        assert!(validate_request(AgentMode::Interactive, AgentMethod::ConversationSend, &p).is_ok());
        assert!(validate_request(AgentMode::ReadOnly, AgentMethod::ConversationSend, &p).is_err());
        for message in ["/copy later", "/copy\nwrong", "copy"] {
            p["message"] = json!(message);
            assert!(validate_request(AgentMode::Interactive, AgentMethod::ConversationSend, &p).is_err());
        }
        p["message"] = json!("/copy"); p["kind"] = json!("queue");
        assert!(validate_request(AgentMode::Interactive, AgentMethod::ConversationSend, &p).is_err());
        p["kind"] = json!("send"); p["clipboard"]["current"] = json!(true);
        assert!(validate_request(AgentMode::Interactive, AgentMethod::ConversationSend, &p).is_ok());
    }
    #[test]
    fn clipboard_ack_is_narrow_during_stopping_and_has_its_own_ticket() {
        let mut s = ready();
        let (_, _) = s.read(AgentMethod::State, Value::Null, 40).unwrap();
        s.shutdown().unwrap();
        assert!(s.read(AgentMethod::State, Value::Null, 41).is_err());
        let ack = json!({"version":1,"id":"01234567-89ab-4def-8123-456789abcdef","ownerEpoch":7,
            "documentId":"11234567-89ab-4def-8123-456789abcdef","requestId":40,"contextDigest":"0".repeat(64),
            "textBytes":3,"textSha256":"0".repeat(64),"outcome":"not-dispatched"});
        assert!(validate_request(AgentMode::ReadOnly, AgentMethod::ClipboardAck, &ack).is_err());
        let (id, _) = s.read(AgentMethod::ClipboardAck, ack, 42).unwrap();
        let incoming = s.receive(&serde_json::to_vec(&json!({"kind":"response","id":id,"ok":true,"value":{"acknowledged":true}})).unwrap()).unwrap();
        assert!(matches!(incoming, Incoming::Response(Response { ticket:42, method:AgentMethod::ClipboardAck, .. })));
        assert_eq!(s.pending_len(), 1);
        assert!(channel_allowed("pion:native-clipboard"));
        let mut s = ready();
        assert!(s.receive(br#"{"kind":"event","sequence":1,"channel":"pion:native-clipboard","value":{"current":true}}"#).is_err());
    }
    fn ready() -> Session {
        let mut s = Session::new(7).unwrap(); s.hello().unwrap();
        s.receive(HELLO.as_bytes()).unwrap();
        s.receive(br#"{"kind":"desktop-selected","major":1,"minor":0,"families":["agent","control"]}"#).unwrap();
        s.accept().unwrap(); s.receive(br#"{"kind":"ready","agentEnabled":true}"#).unwrap(); s
    }
    fn business_cases() -> Vec<(AgentMethod, Value)> {
        vec![(AgentMethod::Start,json!({"cwd":"/project"})),(AgentMethod::Stop,Value::Null),
            (AgentMethod::Send,json!({"message":"hello🙂"})),(AgentMethod::Abort,Value::Null),
            (AgentMethod::SwitchSession,json!({"sessionPath":"/project/session.jsonl"})),(AgentMethod::NewSession,Value::Null),
            (AgentMethod::TrustGet,json!({"cwd":"/project"})),(AgentMethod::TrustSet,json!({"cwd":"/project","trusted":null})),
            (AgentMethod::PolicyGet,json!({"cwd":"/project"})),(AgentMethod::PolicySet,json!({"cwd":"/project","updates":{"write":"deny"}})),
            (AgentMethod::PermissionResolve,json!({"requestId":"actual-id","resolution":"allow-once"})),
            (AgentMethod::QuestionResolve,json!({"requestId":"actual-id","response":{"value":""}})),
            (AgentMethod::CapabilityGet,Value::Null),(AgentMethod::CapabilityUpdate,json!({"expectedRevision":0,
                "catalogueRevision":"actual-revision","change":{"type":"toggle","id":"tool:read","enabled":false}}))]
    }
    #[test]
    fn project_catalog_has_an_interactive_only_selection_free_cursor() {
        let method = AgentMethod::ProjectCatalog;
        assert_eq!(method.name(), "project.catalog");
        for p in [json!({"generation":19,"offset":0}), json!({"generation":SAFE_INTEGER,"offset":9000})] {
            assert!(validate_request(AgentMode::Interactive, method, &p).is_ok());
            assert!(validate_request(AgentMode::ReadOnly, method, &p).is_err());
        }
        for p in [Value::Null, json!({"generation":null,"offset":0}), json!({"generation":0,"offset":0}),
            json!({"generation":"19","offset":0}), json!({"generation":19,"offset":-1}),
            json!({"generation":19,"offset":1.5}), json!({"generation":19,"offset":SAFE_INTEGER + 1}),
            json!({"generation":SAFE_INTEGER + 1,"offset":0}), json!({"generation":19})] {
            assert!(validate_request(AgentMode::Interactive, method, &p).is_err());
        }
    }
    #[test]
    fn catalog_select_requires_exact_persisted_target_and_newer_revision() {
        let method = AgentMethod::ConversationSelect;
        let valid = |p: &Value| validate_request(AgentMode::Interactive, method, p).is_ok();
        let blank = json!({"target":{"cwd":"/b","sessionPath":"/sdk/b.jsonl","sessionId":"b","selectionRevision":2},
            "viewEpoch":7,"catalogSource":{"cwd":"/a","selectionRevision":0,"target":null,"generation":19}});
        let mut saved = blank.clone();
        saved["catalogSource"]["selectionRevision"] = json!(1);
        saved["catalogSource"]["target"] = json!({"cwd":"/a","sessionPath":"/sdk/a.jsonl","sessionId":"a","selectionRevision":1});
        assert!(valid(&blank) && valid(&saved));
        assert!(validate_request(AgentMode::ReadOnly, method, &blank).is_err());

        for (pointer, value) in [
            ("/viewEpoch", json!(0)), ("/catalogSource", Value::Null),
            ("/catalogSource/generation", json!(0)), ("/catalogSource/generation", json!(SAFE_INTEGER + 1)),
            ("/catalogSource/generation", json!("19")), ("/catalogSource/selectionRevision", json!(3)),
            ("/target/selectionRevision", json!(1)),
            ("/target/sessionPath", Value::Null), ("/catalogSource/target/cwd", json!("/elsewhere")),
            ("/catalogSource/target/selectionRevision", json!(2)), ("/catalogSource/target/sessionId", json!("a\0b")),
        ] {
            let mut bad = saved.clone();
            *bad.pointer_mut(pointer).unwrap() = value;
            assert!(!valid(&bad), "{pointer}");
        }
        let mut bad = blank.clone();
        bad["catalogSource"]["extra"] = json!(true);
        assert!(valid(&bad));
        bad = blank.clone();
        bad["catalogSource"].as_object_mut().unwrap().remove("generation");
        assert!(!valid(&bad));
        bad = blank.clone();
        bad.as_object_mut().unwrap().remove("viewEpoch");
        assert!(!valid(&bad));

        let local = json!({"cwd":"/a","sessionPath":null,"sessionId":null,"selectionRevision":2});
        assert!(valid(&json!({"target":local})) && valid(&json!({"target":local,"viewEpoch":7})));
        bad = blank;
        bad["target"] = local;
        assert!(!valid(&bad));
    }
    #[test]
    fn paged_draft_catalog_keeps_the_readonly_gate() {
        let cursor = "draft-list-d80d353f-08d4-44f4-9c17-06f376b33c45";
        for params in [Value::Null, json!({"cursor":cursor})] {
            assert!(validate_request(AgentMode::Interactive, AgentMethod::DraftsList, &params).is_ok());
            assert!(validate_request(AgentMode::ReadOnly, AgentMethod::DraftsList, &params).is_err());
        }
        for params in [json!({"cursor":null}), json!({"offset":1}), json!({"cursor":cursor,"extra":true})] {
            assert!(validate_request(AgentMode::Interactive, AgentMethod::DraftsList, &params).is_err());
        }
    }
    #[test]
    fn native_reference_and_preview_methods_keep_the_readonly_gate() {
        let target = json!({"cwd":"/p", "sessionPath":null, "sessionId":null,"selectionRevision":1});
        let reference = "reference-00000000-0000-4000-8000-000000000001";
        let attachment = "attachment-00000000-0000-4000-8000-000000000001";
        for (method, params) in [
            (AgentMethod::ReferencesPrepare, json!({"target":target,"path":"src/main.ts"})),
            (AgentMethod::ReferencesRelease, json!({"target":target,"ids":[reference]})),
            (AgentMethod::ReferencesPreview, json!({"target":target,"id":reference})),
            (AgentMethod::AttachmentsPreview, json!({"target":target,"id":attachment})),
            (AgentMethod::ConversationSend, json!({"target":target,"message":"", "kind":"send", "mode":"build",
                "attachmentIds":[attachment], "referenceIds":[reference]})),
        ] {
            assert!(validate_request(AgentMode::Interactive, method, &params).is_ok());
            assert!(validate_request(AgentMode::ReadOnly, method, &params).is_err());
        }
        for path in ["../file.ts", "/file.ts", "src//a.ts"] {
            assert!(validate_request(AgentMode::Interactive, AgentMethod::ReferencesPrepare,
                &json!({"target":target,"path":path})).is_err());
        }
        assert!(validate_request(AgentMode::Interactive, AgentMethod::ConversationSend,
            &json!({"target":target,"message":"", "kind":"send", "mode":"build",
                "referenceIds":[reference, reference]})).is_err());
    }
    #[test]
    fn session_rewind_wire_has_no_legacy_dispatch() {
        let mut p = json!({"domain":"sessions", "operation":"revert.prepare", "intentRevision":9,
            "target":{"cwd":"/work", "sessionPath":"/sdk/a.jsonl", "sessionId":"a", "selectionRevision":4},
            "args":{"entryId":"user", "expectedLeafId":"leaf", "selectionEpoch":1, "selectionIntent":4, "expectedDraftRevision":0}});
        assert!(business_params(&p));
        p["args"]["selectionIntent"] = json!(3);
        assert!(!business_params(&p));
        p["operation"] = json!("revert.commit");
        p["args"] = json!({"ticket":"0e2dbdc5-ce4b-4af9-b94c-fbf240625791", "confirmed":true});
        assert!(business_params(&p));
        p["args"]["confirmed"] = json!(false);
        assert!(!business_params(&p));
        p["operation"] = json!("revert");
        assert!(!business_params(&p));
    }

    #[test]
    fn rewind_recovery_wire_requires_saved_target_and_exact_interactive_args() {
        let check = |mode, p: &Value| validate_request(mode, AgentMethod::BusinessRequest, p).is_ok();
        let mut p = json!({"domain":"sessions", "operation":"revert.status", "intentRevision":9,
            "target":{"cwd":"/work", "sessionPath":"/sdk/a.jsonl", "sessionId":"a", "selectionRevision":4},
            "args":{}});
        assert!(check(AgentMode::Interactive, &p));
        assert!(!check(AgentMode::ReadOnly, &p));
        p["args"] = json!({"extra":true});
        assert!(!check(AgentMode::Interactive, &p));
        p["operation"] = json!("revert.recover");
        p["args"] = json!({"ticket":"0e2dbdc5-ce4b-4af9-b94c-fbf240625791", "expectedDraftRevision":0, "confirmed":true});
        assert!(check(AgentMode::Interactive, &p));
        assert!(!check(AgentMode::ReadOnly, &p));
        for (key, bad) in [("ticket", json!("not-a-ticket")), ("expectedDraftRevision", json!(SAFE_INTEGER)),
            ("confirmed", json!(false)), ("extra", json!(true))] {
            let mut invalid = p.clone();
            invalid["args"][key] = bad;
            assert!(!check(AgentMode::Interactive, &invalid));
        }
        p["target"]["sessionPath"] = Value::Null;
        p["target"]["sessionId"] = Value::Null;
        assert!(!check(AgentMode::Interactive, &p));
        p["operation"] = json!("revert.status");
        p["args"] = json!({});
        assert!(!check(AgentMode::Interactive, &p));
    }

    #[test]
    fn business_request_has_exact_bounded_envelope_and_stays_interactive() {
        let validate = |p: &Value| validate_request(AgentMode::Interactive, AgentMethod::BusinessRequest, p);
        let base = json!({"domain":"models", "operation":"snapshot", "target":null, "args":{}, "intentRevision":1});
        assert_eq!(AgentMethod::BusinessRequest.name(), "business.request");
        let mut layout = json!({"domain":"sessions","operation":"sidebar.patch","target":null,"intentRevision":2,
            "args":{"cwd":"/other","expectedRevision":3,"change":{"type":"setFolderCollapsed","id":"f","collapsed":true}}});
        assert!(validate(&layout).is_ok());
        layout["args"]["change"]["type"] = json!("deleteFolder");
        assert!(validate(&layout).is_err());
        layout["args"]["change"] = json!({"type":"archiveSession","path":"/saved.jsonl","sessionId":"id"});
        assert!(validate(&layout).is_ok());
        layout["args"]["change"]["archived"] = json!(false);
        assert!(validate(&layout).is_err());
        for domain in ["models", "capabilities", "tasks", "git", "sessions", "usage", "commands", "preferences"] {
            let mut p = base.clone(); p["domain"] = json!(domain); assert!(validate(&p).is_ok());
            assert!(validate_request(AgentMode::ReadOnly, AgentMethod::BusinessRequest, &p).is_err());
        }
        for (key, bad) in [("domain", json!("ipc")), ("operation", json!("Snapshot")), ("operation", json!("a/b")),
            ("intentRevision", json!(0)), ("intentRevision", json!(9_007_199_254_740_992u64)),
            ("intentRevision", json!(1.5)), ("target", json!({"cwd":"/project"})), ("extra", Value::Null),
            ("args", json!({"nested":{"route":"arbitrary"}})),
            ("args", json!({"callback":1}))] {
            let mut p = base.clone(); p[key] = bad; assert!(validate(&p).is_err(), "{key}");
        }
        for key in ["domain", "operation", "target", "args", "intentRevision"] {
            let mut p = base.clone(); p.as_object_mut().unwrap().remove(key); assert!(validate(&p).is_err());
        }
        let mut p = base.clone();
        p["target"] = json!({"cwd":"/project", "sessionPath":null, "sessionId":null, "selectionRevision":2});
        assert!(validate(&p).is_ok());
        let mut creation = json!({"domain":"creation", "operation":"settings", "target":null, "args":{}, "intentRevision":1});
        assert!(validate(&creation).is_ok());
        assert!(validate_request(AgentMode::ReadOnly, AgentMethod::BusinessRequest, &creation).is_err());
        creation["target"] = p["target"].clone();
        assert!(validate(&creation).is_err());
        p["target"]["sessionId"] = json!("partial"); assert!(validate(&p).is_err());
        p = base.clone(); p["args"] = json!(vec![0; 4096]); assert!(validate(&p).is_ok());
        p = base.clone(); p["args"] = json!("x".repeat(96 * 1024)); assert!(validate(&p).is_ok());
        p = base.clone(); p["operation"] = json!("setSubagentDefaults");
        p["args"] = json!({"maxParallel":101,"timeoutMinutes":35791,"maxTurns":1001,"maxResultChars":100000});
        assert!(validate(&p).is_ok());
        p = base.clone(); p["domain"] = json!("terminal"); p["operation"] = json!("resize");
        p["args"] = json!({"terminalId":"actual-terminal","cols":1001,"rows":501});
        assert!(validate(&p).is_ok());
        p = base.clone(); p["args"] = json!({"a":{"b":{"c":{"d":{"e":{"f":{"g":0}}}}}}}); assert!(validate(&p).is_ok());
        let mut session = ready();
        let (_, frame) = session.request(AgentMethod::BusinessRequest, base, 88).unwrap();
        assert_eq!(parse_json(&frame[4..]).unwrap()["method"], "business.request");
    }
    #[test]
    fn git_conflict_wire_binds_the_project_and_admits_only_exact_confirmed_intents() {
        let source = json!({"root":"/project", "stamp":"stamp", "revision":"revision", "snapshotId":"snapshot"});
        let mut read = source.clone();
        read["path"] = json!("src/冲突.txt");
        let mut write = source;
        write["confirmed"] = json!(true);
        write["sideEffectsConfirmed"] = json!(true);
        let mut resolve = write.clone();
        resolve["path"] = read["path"].clone();
        resolve["strategy"] = json!("content");
        resolve["content"] = json!("");
        resolve["reviewReceipt"] = json!("review-receipt");
        let request = |operation, args: Value| json!({"domain":"git", "operation":operation, "args":args,
            "target":{"cwd":"/project", "sessionPath":null, "sessionId":null, "selectionRevision":1}, "intentRevision":2});
        let check = |p: &Value| validate_request(AgentMode::Interactive, AgentMethod::BusinessRequest, p).is_ok();
        let mut session = ready();
        for (operation, args) in [("readConflict", &read), ("resolveConflict", &resolve),
            ("continueOperation", &write), ("abortOperation", &write)] {
            let p = request(operation, args.clone());
            assert!(check(&p), "{operation}");
            assert!(validate_request(AgentMode::ReadOnly, AgentMethod::BusinessRequest, &p).is_err());
            let (_, frame) = session.request(AgentMethod::BusinessRequest, p.clone(), 88).unwrap();
            assert_eq!(parse_json(&frame[4..]).unwrap()["params"], p);
            let mut invalid = p.clone(); invalid["target"]["cwd"] = json!("/other");
            assert!(!check(&invalid));
            invalid["target"] = Value::Null;
            assert!(!check(&invalid));
            let mut invalid = p.clone(); invalid["args"]["extra"] = Value::Null;
            assert!(check(&invalid));
            for key in args.as_object().unwrap().keys() {
                let mut missing = p.clone(); missing["args"].as_object_mut().unwrap().remove(key);
                assert!(!check(&missing), "{operation} missing {key}");
            }
        }
        for path in ["/src/a", "..", "src/../a", "src//a", "src\\a", "C:src/a", "é:src/a", "src/a\0"] {
            let mut args = read.clone(); args["path"] = json!(path);
            assert!(!check(&request("readConflict", args)), "{path:?}");
        }
        for key in ["confirmed", "sideEffectsConfirmed"] {
            let mut args = write.clone(); args[key] = json!(false);
            assert!(!check(&request("abortOperation", args)));
        }
        for (strategy, content, valid) in [("ours", Value::Null, true), ("theirs", Value::Null, true),
            ("theirs", json!(""), false), ("content", Value::Null, false), ("invalid", Value::Null, false),
            ("content", json!("é".repeat(GIT_CONFLICT_TEXT_BYTES / 2)), true),
            ("content", json!("é".repeat(GIT_CONFLICT_TEXT_BYTES / 2 + 1)), true),
            ("content", json!("a\0b"), true), ("content", json!("\u{1}".repeat(GIT_CONFLICT_TEXT_BYTES)), true)] {
            let mut args = resolve.clone(); args["strategy"] = json!(strategy); args["content"] = content;
            assert_eq!(check(&request("resolveConflict", args)), valid, "{strategy}");
        }
    }

    #[test]
    fn verification_business_wire_admits_only_exact_scoped_routes() {
        let check = |mode, p: &Value| validate_request(mode, AgentMethod::BusinessRequest, p).is_ok();
        let project = json!({"cwd":"/project", "sessionPath":null, "sessionId":null, "selectionRevision":1});
        let saved = json!({"cwd":"/project", "sessionPath":"/sdk/session.jsonl", "sessionId":"session", "selectionRevision":2});
        let run = json!({"id":"run", "expectedRevision":SAFE_INTEGER, "confirmedCwd":"/project", "confirmedTargetId":"run"});
        let request = |op: &str, target: &Value, args: Value| json!({
            "domain":"workflows", "operation":op, "target":target, "args":args, "intentRevision":3
        });
        let mut session = ready();
        for (op, target, args) in [
            ("verification.discover", &project, json!({})),
            ("verification.list", &project, json!({})),
            ("verification.detail", &project, json!({"id":"run", "expectedRevision":0})),
            ("verification.start", &project, json!({"confirmedCwd":"/project", "kinds":["test"]})),
            ("verification.cancel", &project, run.clone()),
            ("verification.policy.get", &project, json!({})),
            ("verification.policy.set", &project, json!({"confirmedCwd":"/project", "autoRun":false})),
            ("verification.policy.set", &saved, json!({"confirmedCwd":"/project", "autoRepair":true,
                "maxRepairAttempts":3, "selectedKinds":["typecheck", "lint", "test", "build"]})),
            ("verification.repair", &saved, run.clone()),
        ] {
            let p = request(op, target, args);
            assert!(check(AgentMode::Interactive, &p), "{op}");
            assert!(!check(AgentMode::ReadOnly, &p), "{op}");
            let (_, frame) = session.request(AgentMethod::BusinessRequest, p.clone(), 88).unwrap();
            let decoded = parse_json(&frame[4..]).unwrap();
            assert_eq!(decoded["method"], "business.request");
            assert_eq!(decoded["params"], p);
            let mut invalid = p.clone();
            invalid["args"]["extra"] = Value::Null;
            assert!(!check(AgentMode::Interactive, &invalid), "{op} extra arg");
            invalid = p;
            invalid["target"] = Value::Null;
            assert!(!check(AgentMode::Interactive, &invalid), "{op} missing scope");
        }
        for op in ["snapshot", "verification.policy", "workflow.list", "workflow.detail", "workflow.create",
            "workflow.start", "workflow.cancel", "workflow.cleanup", "workflow.recreateRole", "workflow.approvePlan",
            "workflow.repair", "workflow.waiveTests", "workflow.resume", "workflow.merge"] {
            assert!(!check(AgentMode::Interactive, &request(op, &saved, json!({}))), "{op}");
            assert!(!check(AgentMode::Interactive, &request(op, &saved, run.clone())), "{op}");
        }
        for args in [json!({}), json!({"confirmedCwd":"/project"}), json!({"autoRun":true}),
            json!({"confirmedCwd":"/other", "autoRun":true}), json!({"confirmedCwd":"/project", "autoRun":"true"}),
            json!({"confirmedCwd":"/project", "autoRepair":null}), json!({"confirmedCwd":"/project", "maxRepairAttempts":SAFE_INTEGER + 1}),
            json!({"confirmedCwd":"/project", "selectedKinds":[]}), json!({"confirmedCwd":"/project", "selectedKinds":["test", "test"]}),
            json!({"confirmedCwd":"/project", "selectedKinds":["deploy"]})] {
            assert!(!check(AgentMode::Interactive, &request("verification.policy.set", &project, args)));
        }
        assert!(!check(AgentMode::Interactive, &request("verification.policy.get", &project, Value::Null)));
        assert!(!check(AgentMode::Interactive, &request("verification.repair", &project, run.clone())));
        for key in ["id", "expectedRevision", "confirmedCwd", "confirmedTargetId"] {
            let mut args = run.clone();
            args.as_object_mut().unwrap().remove(key);
            assert!(!check(AgentMode::Interactive, &request("verification.repair", &saved, args)), "missing {key}");
        }
        for (key, bad) in [("id", json!(" \u{feff}")), ("expectedRevision", json!(SAFE_INTEGER + 1)),
            ("expectedRevision", json!(1.5)), ("confirmedCwd", json!("/other")), ("confirmedTargetId", json!("other"))] {
            let mut args = run.clone();
            args[key] = bad;
            if key == "id" { args["confirmedTargetId"] = args["id"].clone(); }
            assert!(!check(AgentMode::Interactive, &request("verification.repair", &saved, args)), "invalid {key}");
        }
    }
    #[test]
    fn retired_slash_admission() {
        let validate = |method, p: &Value| validate_request(AgentMode::Interactive, method, p);
        let target = json!({"cwd":"/project", "sessionPath":null, "sessionId":null, "selectionRevision":1});
        let stale = " \u{feff}/AGENTS\nold goal";
        for kind in ["send", "queue"] {
            let mut params = json!({"target":target, "message":stale, "kind":kind, "mode":"build"});
            assert!(validate(AgentMethod::ConversationSend, &params).is_err());
            params["message"] = json!("/agents-extra");
            assert!(validate(AgentMethod::ConversationSend, &params).is_ok());
        }
        assert!(validate(AgentMethod::Send, &json!({"message":stale})).is_err());
        assert!(validate(AgentMethod::BusinessRequest, &json!({"domain":"commands", "operation":"execute",
            "target":target, "args":{"rawSlash":stale}, "intentRevision":1})).is_err());
    }
    #[test]
    #[ignore = "requires explicit PION_WIRE_TEST_NODE; uses a stdio-only peer"]
    fn global_domains_and_system_link_cross_real_owner_wire() {
        use crate::{agent_client::ReadOnlyPaths, read_only_owner::{OwnerEvent, OwnerState, ReadOnlyOwner}};
        use std::{fs, path::PathBuf, thread, time::{Duration, Instant, SystemTime}};

        // The peer echoes decoded frames. It has no plugin/terminal/notification/opener ports.
        let node = PathBuf::from(std::env::var_os("PION_WIRE_TEST_NODE").expect("explicit Node"));
        let root = std::env::temp_dir().join(format!("pion-wire-{}-{}", std::process::id(),
            SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos()));
        fs::create_dir(&root).unwrap();
        let entry = root.join("peer.cjs");
        fs::write(&entry, r#"
const fs = require('node:fs');
function read(n) {
  const buf = Buffer.alloc(n);
  for (let i = 0; i < n;) {
    const count = fs.readSync(0, buf, i, n - i);
    if (!count) process.exit(1);
    i += count;
  }
  return buf;
}
function write(value) {
  const body = Buffer.from(JSON.stringify(value)), head = Buffer.alloc(4);
  head.writeUInt32BE(body.length);
  fs.writeSync(1, head); fs.writeSync(1, body);
}
const readOnly = process.argv.includes('--read-only');
for (;;) {
  const frame = JSON.parse(read(read(4).readUInt32BE()));
  switch (frame.kind) {
    case 'desktop-hello':
      write(frame);
      write({kind:'desktop-selected',major:1,minor:0,families:['agent','control']}); break;
    case 'desktop-accept':
      write(readOnly ? {kind:'ready',agentEnabled:false,readOnly:true} : {kind:'ready',agentEnabled:true}); break;
    case 'request': write({kind:'response',id:frame.id,ok:true,value:frame}); break;
    case 'shutdown': write({kind:'stopped'}); process.exit(0);
    default: process.exit(1);
  }
}
"#).unwrap();
        let paths = ReadOnlyPaths { node, entry: entry.clone(), user_data: root.clone(), sdk_agent_dir: root.clone(),
            runtime_entry: entry, catalog_coding_root: None, catalog_ai_root: None, preview_executable: None,
            external_opener: None, node_pty_root: None, notification_executable: None };
        let target = json!({"cwd":"/project","sessionPath":"/project/s.jsonl","sessionId":"s","selectionRevision":1});
        let cases = [
            (AgentMethod::BusinessRequest, json!({"domain":"plugins","operation":"snapshot","target":null,"args":{},"intentRevision":1})),
            (AgentMethod::BusinessRequest, json!({"domain":"terminal","operation":"open","target":null,"args":{"cwd":"/project","cols":80,"rows":24},"intentRevision":2})),
            (AgentMethod::BusinessRequest, json!({"domain":"notifications","operation":"settings","target":null,"args":{},"intentRevision":3})),
            (AgentMethod::BusinessRequest, json!({"domain":"notifications","operation":"completion.set","target":null,"args":{"enabled":true},"intentRevision":4})),
            (AgentMethod::RemoteOpen, json!({"target":target,"url":"https://example.invalid/docs"})),
        ];
        for read_only in [false, true] {
            let mut owner = if read_only { ReadOnlyOwner::new(7) } else { ReadOnlyOwner::new_interactive(7) };
            owner.connect(paths.clone()).unwrap();
            let deadline = Instant::now() + Duration::from_secs(5);
            let wait = |owner: &mut ReadOnlyOwner, predicate: &dyn Fn(&OwnerEvent) -> bool| {
                loop {
                    let events = owner.poll();
                    assert_ne!(owner.state(), OwnerState::Failed, "{events:?}");
                    if let Some(event) = events.into_iter().find(predicate) { break event; }
                    assert!(Instant::now() < deadline, "owner wait exhausted");
                    thread::sleep(Duration::from_millis(5));
                }
            };
            wait(&mut owner, &|e| matches!(e, OwnerEvent::Ready { epoch: 7 }));
            let mut next_id = 1;
            for (method, params) in cases.iter().cloned().chain([(AgentMethod::Status, Value::Null)]) {
                let ticket = 90 + next_id;
                if method == AgentMethod::BusinessRequest {
                    let mut bad = params.clone(); bad["target"] = target.clone();
                    assert!(owner.request(method, bad.clone(), ticket).is_err());
                    bad.as_object_mut().unwrap().remove("target");
                    assert!(owner.request(method, bad, ticket).is_err());
                    let mut bad = params.clone(); bad["operation"] = json!("unknown");
                    assert!(owner.request(method, bad, ticket).is_err());
                } else if method == AgentMethod::RemoteOpen {
                    let mut bad = params.clone(); bad["url"] = json!("file:///tmp/local");
                    assert!(owner.request(method, bad, ticket).is_err());
                }
                let result = owner.request(method, params.clone(), ticket);
                if read_only && method != AgentMethod::Status { assert!(result.is_err()); continue; }
                result.unwrap();
                let OwnerEvent::Response(response) = wait(&mut owner, &|e| matches!(e, OwnerEvent::Response(_))) else { unreachable!() };
                assert_eq!((response.connection_epoch, response.ticket, response.method), (7, ticket, method));
                assert_eq!(response.result.unwrap(), json!({"kind":"request","id":next_id,"method":method.name(),"params":params}));
                next_id += 1;
            }
            owner.finish_blocking().unwrap();
        }
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn interactive_methods_are_strict_and_read_only_admission_is_unchanged() {
        let mut interactive=ready();
        let mut readonly=Session::new_read_only(8).unwrap();readonly.hello().unwrap();
        readonly.receive(HELLO.as_bytes()).unwrap();
        readonly.receive(br#"{"kind":"desktop-selected","major":1,"minor":0,"families":["agent","control"]}"#).unwrap();
        readonly.accept().unwrap();readonly.receive(br#"{"kind":"ready","agentEnabled":false,"readOnly":true}"#).unwrap();
        for (index,(method,params)) in business_cases().into_iter().enumerate() {
            let ticket=index as u64+1;
            assert!(readonly.request(method,params.clone(),ticket).is_err());
            assert!(interactive.request(method,params.clone(),ticket).is_ok(),"{method:?}");
            let bad=if let Value::Object(mut map)=params.clone() {map.insert("extra".into(),Value::Null);Value::Object(map)} else {json!({})};
            assert_eq!(validate_request(AgentMode::Interactive,method,&bad).is_ok(), params.is_object(), "{method:?}");
        }
        assert_eq!(readonly.pending_len(),0);
        assert!(readonly.read(ReadMethod::Status,Value::Null,99).is_ok());
    }
    #[test]
    fn interactive_parameter_limits_follow_utf16_and_closed_nested_schemas() {
        let validate=|method,p|validate_request(AgentMode::Interactive,method,&p);
        assert!(validate(AgentMethod::Send,json!({"message":"🙂".repeat(6001)})).is_ok());
        assert!(validate(AgentMethod::Send,json!({"message":"bad\u{0000}text"})).is_ok());
        assert!(validate(AgentMethod::PolicySet,json!({"cwd":"/p","updates":{"unknown":"allow"}})).is_err());
        assert!(validate(AgentMethod::PermissionResolve,json!({"requestId":"r","resolution":"always"})).is_err());
        assert!(validate(AgentMethod::QuestionResolve,json!({"requestId":"r","response":{"confirmed":true,"cancelled":true}})).is_ok());
        assert!(validate(AgentMethod::QuestionResolve,json!({"requestId":"r","response":{"customAnswer":"  "}})).is_err());
        let answer = "🙂".repeat(6000);
        for field in ["value", "customAnswer"] {
            let question = |text: &str| json!({"requestId":"r","response":{(field):text}});
            assert_eq!(validate(AgentMethod::QuestionResolve, question(&answer)), Ok(()), "{field}: 12000 UTF-16 units");
            assert_eq!(validate(AgentMethod::QuestionResolve, question(&format!("{answer}x"))),
                Ok(()), "{field}: formerly capped at 12000 UTF-16 units");
        }
        assert!(validate(AgentMethod::CapabilityUpdate,json!({"expectedRevision":9007199254740992u64,
            "catalogueRevision":"r","change":{"type":"preset","preset":"standard"}})).is_err());
        let mut s=Session::new_interactive(3).unwrap();s.hello().unwrap();s.receive(HELLO.as_bytes()).unwrap();
        s.receive(br#"{"kind":"desktop-selected","major":1,"minor":0,"families":["agent","control"]}"#).unwrap();s.accept().unwrap();
        assert!(s.receive(br#"{"kind":"ready","agentEnabled":false,"readOnly":true}"#).is_err());
    }
    #[test]
    fn long_interactive_text_respects_chunk_and_frame_byte_budgets() {
        let mut s = ready();
        let method = AgentMethod::Send;
        let send = |message: &str| json!({"message":message});
        let overhead = serde_json::to_vec(&json!({"kind":"request","id":1,"method":method.name(),"params":send("")})).unwrap().len();
        let message = format!("{}🙂", "x".repeat(FRAME_BYTES - overhead - '🙂'.len_utf8()));
        let over_frame = send(&format!("{message}x"));
        assert_eq!(validate_request(AgentMode::Interactive, method, &over_frame), Ok(()));
        assert_eq!(s.request(method, over_frame, 1), Err("frame budget"));
        let (id, frame) = s.request(method, send(&message), 1).unwrap();
        assert_eq!(id, 1);
        assert_eq!(frame.len(), FRAME_BYTES + 4);
        assert!(parse_json(&frame[4..]).unwrap()["params"]["message"].as_str() == Some(message.as_str()),
            "the frame must preserve the whole message");

        let method = AgentMethod::TextAppend;
        let append = |text: &str| json!({"target":{"cwd":"/p","sessionPath":null,"sessionId":null,"selectionRevision":1},
            "id":"text-11111111-1111-4111-8111-111111111111","sequence":0,"text":text});
        let chunk = "🙂".repeat(8192); // Exactly 32 KiB of UTF-8, before the envelope.
        assert!(s.request(method, append(&format!("{chunk}x")), 2).is_ok());
        let (_, frame) = s.request(method, append(&chunk), 2).unwrap();
        assert_eq!(parse_json(&frame[4..]).unwrap()["params"], append(&chunk));
    }
    #[test]
    fn conversation_start_admits_only_explicit_draft_mode_and_preserves_the_reply() {
        let method = AgentMethod::ConversationStart;
        let target = json!({"cwd":"/p","sessionPath":null,"sessionId":null,"selectionRevision":1});
        let mut wire = ready();
        for mode in ["build", "plan"] {
            let params = json!({"target":target,"mode":mode});
            assert_eq!(validate_request(AgentMode::ReadOnly, method, &params), Err("read-only method rejected"));
            let (id, bytes) = wire.request(method, params.clone(), 7).unwrap();
            assert_eq!(parse_json(&bytes[4..]).unwrap(), json!({"kind":"request","id":id,"method":"conversation.start","params":params}));
            let value = json!({"phase":"accepted","target":target,"info":{
                "sessionId":"new","isStreaming":false,"messageCount":0
            }});
            let response = json!({"kind":"response","id":id,"ok":true,"value":value});
            let Incoming::Response(reply) = wire.receive(&serde_json::to_vec(&response).unwrap()).unwrap() else {
                panic!("expected conversation.start response");
            };
            assert_eq!((reply.method, reply.ticket, reply.result), (method, 7, Ok(value)));
        }
        let saved = json!({"cwd":"/p","sessionPath":"/s","sessionId":"s","selectionRevision":1});
        for bad in [json!({"target":target}), json!({"target":target,"mode":"auto"}),
            json!({"target":saved,"mode":"plan"}),
            json!({"target":{"cwd":"/p","sessionPath":null,"sessionId":"s","selectionRevision":1},"mode":"build"})] {
            assert!(validate_request(AgentMode::Interactive, method, &bad).is_err(), "accepted {bad}");
        }
    }
    #[test]
    fn conversation_resume_requires_exact_existing_target_and_interactive_mode() {
        let method = AgentMethod::ConversationResume;
        let p = json!({"target":{"cwd":"/p","sessionPath":"/p/./s","sessionId":"s","selectionRevision":1}});
        assert_eq!(method.name(), "conversation.resume");
        let validate = |p: &Value| validate_request(AgentMode::Interactive, method, p);
        assert!(validate(&p).is_ok());
        assert_eq!(validate_request(AgentMode::ReadOnly, method, &p), Err("read-only method rejected"));
        assert!(validate(&p["target"]).is_err());
        let mut extra = p.clone();
        extra["viewEpoch"] = json!(1);
        assert!(validate(&extra).is_ok());
        let mut extra = p.clone();
        extra["target"]["mode"] = json!("build");
        assert!(validate(&extra).is_ok());
        for (key, value) in [("sessionPath", Value::Null), ("sessionId", Value::Null),
            ("sessionId", json!("")), ("selectionRevision", json!(0))] {
            let mut bad = p.clone();
            bad["target"][key] = value;
            assert!(validate(&bad).is_err(), "accepted invalid {key}");
        }
        let mut fresh = p;
        fresh["target"]["sessionPath"] = Value::Null;
        fresh["target"]["sessionId"] = Value::Null;
        assert!(validate(&fresh).is_err());
    }
    #[test]
    fn remote_preview_requires_exact_interactive_target_and_http_url() {
        let p = json!({"target":{"cwd":"/p","sessionPath":"/s","sessionId":"s","selectionRevision":1},
            "url":"https://example.test/a.png"});
        assert!(validate_request(AgentMode::Interactive, AgentMethod::RemotePreview, &p).is_ok());
        assert!(validate_request(AgentMode::ReadOnly, AgentMethod::RemotePreview, &p).is_err());
        for url in ["file:///tmp/a.png", "data:image/png;base64,AAAA"] {
            let mut bad = p.clone(); bad["url"] = json!(url);
            assert!(validate_request(AgentMode::Interactive, AgentMethod::RemotePreview, &bad).is_err());
        }
        let mut bad = p.clone(); bad["projectPath"] = json!("/tmp/a");
        assert!(validate_request(AgentMode::Interactive, AgentMethod::RemotePreview, &bad).is_ok());
        let mut bad = p; bad["target"]["sessionId"] = Value::Null;
        assert!(validate_request(AgentMode::Interactive, AgentMethod::RemotePreview, &bad).is_err());
    }
    #[test]
    fn remote_open_uses_its_own_typed_method_and_exact_target() {
        let p = json!({"target":{"cwd":"/p","sessionPath":"/s","sessionId":"s","selectionRevision":1},
            "url":"https://example.test/page"});
        assert_eq!(AgentMethod::RemoteOpen.name(), "resources.open");
        assert!(validate_request(AgentMode::Interactive, AgentMethod::RemoteOpen, &p).is_ok());
        assert!(validate_request(AgentMode::ReadOnly, AgentMethod::RemoteOpen, &p).is_err());
        let mut credentials = p.clone(); credentials["url"] = json!("https://name:secret@host/page");
        assert!(validate_request(AgentMode::Interactive, AgentMethod::RemoteOpen, &credentials).is_ok());
        let mut bad = p; bad["target"]["sessionId"] = Value::Null;
        assert!(validate_request(AgentMode::Interactive, AgentMethod::RemoteOpen, &bad).is_err());
    }
    #[test]
    fn generated_images_require_real_target_and_opaque_id_and_interactive_mode() {
        let target = json!({"cwd":"/p","sessionPath":"/s","sessionId":"s","selectionRevision":1});
        for method in [AgentMethod::GeneratedList, AgentMethod::GeneratedPreview, AgentMethod::GeneratedReference] {
            let mut p = json!({"target":target});
            if method != AgentMethod::GeneratedList { p["id"] = json!("12345678-1234-4234-8234-123456789abc"); }
            assert!(validate_request(AgentMode::Interactive, method, &p).is_ok());
            assert!(validate_request(AgentMode::ReadOnly, method, &p).is_err());
            let mut extra = p.clone(); extra["path"] = json!("out.png");
            assert!(validate_request(AgentMode::Interactive, method, &extra).is_ok());
            p["target"]["sessionPath"] = Value::Null; p["target"]["sessionId"] = Value::Null;
            assert!(validate_request(AgentMode::Interactive, method, &p).is_err());
        }
        assert!(!generated_image_id("out.png")); assert!(!generated_image_id("12345678-1234-1234-8234-123456789abc"));
    }
    #[test]
    fn generated_tool_bindings_are_exact_and_only_supported_by_list_and_preview() {
        let target = json!({"cwd":"/p","sessionPath":"/s","sessionId":"s","selectionRevision":1});
        let id = "12345678-1234-4234-8234-123456789abc";
        let binding = json!({"toolCallId":"call","resultEntryId":"result","assistantEntryId":"assistant"});
        let partial = json!({"toolCallId":"call","resultEntryId":"result"});
        let validate = |method, p: &Value| validate_request(AgentMode::Interactive, method, p);
        for method in [AgentMethod::GeneratedList, AgentMethod::GeneratedPreview] {
            let mut p = json!({"target":target,"binding":binding});
            if method == AgentMethod::GeneratedPreview { p["id"] = json!(id); }
            assert!(validate(method, &p).is_ok());
            assert!(validate_request(AgentMode::ReadOnly, method, &p).is_err());
            p["binding"] = partial.clone();
            assert!(validate(method, &p).is_ok());
            for bad in [Value::Null, json!({"toolCallId":"call"}),
                json!({"toolCallId":"call","resultEntryId":"result","assistantEntryId":null}),
                json!({"toolCallId":"call","resultEntryId":"result","assistantEntryId":"result"}),
                json!({"toolCallId":"call","resultEntryId":"result","source":{}}),
                json!({"toolCallId":"with space","resultEntryId":"result"}),
                json!({"toolCallId":"call","resultEntryId":"é"})] {
                p["binding"] = bad;
                assert!(validate(method, &p).is_err());
            }
        }
        assert!(validate(AgentMethod::GeneratedReference, &json!({"target":target,"id":id,"binding":binding})).is_err());
    }
    #[test]
    fn reading_metadata_budget_schema_and_readonly_gate_are_closed() {
        let get = json!({"target":{"cwd":"/p","sessionPath":"/s","selectionRevision":1}});
        let mut set = get.clone();
        set["position"] = json!({"entryId":"user-1","offset":10_000_000.,"follow":false});
        assert!(validate_request(AgentMode::Interactive, AgentMethod::ReadingGet, &get).is_ok());
        assert!(validate_request(AgentMode::Interactive, AgentMethod::ReadingSet, &set).is_ok());
        for (method, params) in [(AgentMethod::ReadingGet, &get), (AgentMethod::ReadingSet, &set)] {
            assert!(validate_request(AgentMode::ReadOnly, method, params).is_err());
        }
        for offset in [10_000_001., -10_000_001., -0.] {
            let mut bad = set.clone(); bad["position"]["offset"] = json!(offset);
            assert_eq!(validate_request(AgentMode::Interactive, AgentMethod::ReadingSet, &bad).is_ok(), offset != 0.);
        }
        let mut bad = set.clone(); bad["position"]["entryId"] = json!("🙂".repeat(257));
        assert!(validate_request(AgentMode::Interactive, AgentMethod::ReadingSet, &bad).is_ok());
        let mut bad = set.clone(); bad["position"]["entryId"] = Value::Null;
        assert!(validate_request(AgentMode::Interactive, AgentMethod::ReadingSet, &bad).is_err());
        bad["position"]["follow"] = json!(true);
        assert!(validate_request(AgentMode::Interactive, AgentMethod::ReadingSet, &bad).is_ok());
        bad["position"]["body"] = json!("excluded");
        assert!(validate_request(AgentMode::Interactive, AgentMethod::ReadingSet, &bad).is_ok());
        let mut bad = get; bad["target"]["selectionRevision"] = json!(0);
        assert!(validate_request(AgentMode::Interactive, AgentMethod::ReadingGet, &bad).is_err());
    }
    #[test]
    fn conversation_send_and_queue_keep_explicit_build_and_plan_modes() {
        for kind in ["send", "queue"] {
            for mode in ["build", "plan"] {
                let params = json!({"target":{"cwd":"/p","sessionPath":null,"sessionId":null,
                    "selectionRevision":1},"message":"hello","kind":kind,"mode":mode});
                assert!(validate_request(AgentMode::Interactive, AgentMethod::ConversationSend, &params).is_ok());
                assert!(validate_request(AgentMode::ReadOnly, AgentMethod::ConversationSend, &params).is_err());
                let mut bad = params.clone(); bad["mode"] = json!("unknown");
                assert!(validate_request(AgentMode::Interactive, AgentMethod::ConversationSend, &bad).is_err());
                let mut bad = params; bad["kind"] = json!("steer");
                assert!(validate_request(AgentMode::Interactive, AgentMethod::ConversationSend, &bad).is_err());
            }
        }
    }
    #[test]
    fn many_complete_frames_share_a_read_without_a_batch_count_gate() {
        let frame = encode(&json!({"value":1})).unwrap();
        let bytes = frame.repeat(300);
        let mut decoder = FrameDecoder::default();
        assert_eq!(decoder.push(&bytes).unwrap().len(), 300);
        decoder.finish().unwrap();
        let mut decoder = FrameDecoder::default();
        assert_eq!(decoder.push(&((FRAME_BYTES as u32 + 1).to_be_bytes())), Err("frame budget"));
    }
    #[test]
    fn split_frames_and_nested_duplicate_keys() {
        let frame = encode(&json!({"text":"中文🙂"})).unwrap();
        let mut decoder = FrameDecoder::default(); let mut frames = Vec::new();
        for byte in frame { frames.extend(decoder.push(&[byte]).unwrap()); }
        assert_eq!(frames.len(), 1); decoder.finish().unwrap();
        assert!(parse_json(br#"{"value":{"x":1,"\u0078":2}}"#).is_err());
        assert!(parse_json(br#"{"cost":0.25}"#).is_ok());
        let mut truncated = FrameDecoder::default(); truncated.push(&[0,0]).unwrap(); assert!(truncated.finish().is_err());
    }
    #[test]
    fn history_requests_are_strict_and_capture_the_original_ticket() {
        let mut s = ready();
        let p = json!({"target":{"cwd":"/fixture","sessionPath":"/private/session.jsonl","sessionId":"actual-id",
            "selectionRevision":2},"before":null,"limit":40,"sourceRevision":null});
        let (id, _) = s.read(ReadMethod::HistoryPage, p.clone(), 91).unwrap();
        let payload = json!({"sourceRevision":"actual-byte-snapshot","page":{"entries":[{"content":"中文🙂"}]}});
        let Incoming::Response(response) = s.receive(&serde_json::to_vec(&json!({"kind":"response","id":id,
            "ok":true,"value":payload})).unwrap()).unwrap() else { panic!() };
        assert_eq!((response.ticket, response.method, response.result), (91, ReadMethod::HistoryPage, Ok(payload)));
        let mut bad = p.clone(); bad["limit"] = json!(201);
        assert!(s.read(ReadMethod::HistoryPage, bad, 92).is_ok());
        let mut bad = p; bad["target"]["selectionRevision"] = json!(0);
        assert!(s.read(ReadMethod::HistoryPage, bad, 92).is_err());
        assert!(s.read(ReadMethod::HistoryIndex, Value::Null, 92).is_err());
    }
    #[test]
    fn future_messages_bad_events_and_extensions_keep_original_pending() {
        let mut s=ready();
        for ticket in 1..=100 {s.read(ReadMethod::Status,Value::Null,ticket).unwrap();}
        for frame in [json!({"kind":"response","id":9000,"ok":true,"value":null}),
            json!({"kind":"future","extension":true}),
            json!({"kind":"event","sequence":1,"channel":"future","value":{}}),
            json!({"kind":"event","sequence":2,"channel":"pion:display-invalidated","value":{"domains":0}})] {
            assert!(s.receive(&serde_json::to_vec(&frame).unwrap()).is_err());
            assert!(s.accepting_messages());assert_eq!(s.pending_len(),100);
        }
        let frame=json!({"kind":"event","sequence":3,"channel":"pion:display-invalidated","value":{"domains":127,"future":true},"future":true});
        assert!(s.receive(&serde_json::to_vec(&frame).unwrap()).is_ok());
        assert_eq!(s.pending_len(),100);
        let frame=json!({"kind":"response","id":1,"ok":"bad","future":true});
        assert!(matches!(s.receive(&serde_json::to_vec(&frame).unwrap()),
            Ok(Incoming::Response(Response {ticket:1,result:Err(_),..}))));
        assert_eq!(s.pending_len(),99);
    }
    #[test]
    fn handshake_extensions_and_payload_utf8_errors_are_local() {
        let mut s=Session::new(7).unwrap();let hello=s.hello().unwrap();
        let mut value=parse_json(&hello[4..]).unwrap();value["future"]=json!(true);
        assert_eq!(s.receive(&serde_json::to_vec(&value).unwrap()).unwrap(),Incoming::Hello);
        s.receive(br#"{"kind":"desktop-selected","major":1,"minor":0,"families":["agent","control"],"future":1}"#).unwrap();
        s.accept().unwrap();s.receive(br#"{"kind":"ready","agentEnabled":true,"future":1}"#).unwrap();
        let mut decoder=FrameDecoder::default();
        let frames=decoder.push(&[0,0,0,1,255]).unwrap();
        assert!(s.receive(&frames[0]).is_err());assert!(s.accepting_messages());
        assert!(decoder.finish().is_ok());
    }
    #[test]
    fn success_requires_an_explicit_value_even_when_null_is_valid() {
        let mut s = ready();
        let (id, _) = s.read(ReadMethod::State, Value::Null, 1).unwrap();
        let reply = |value: Value| serde_json::to_vec(&value).unwrap();
        assert!(matches!(s.receive(&reply(json!({"kind":"response","id":id,"ok":true,"value":null}))),
            Ok(Incoming::Response(Response { result: Ok(Value::Null), .. }))));
        let (id, _) = s.read(ReadMethod::State, Value::Null, 2).unwrap();
        assert!(matches!(s.receive(&reply(json!({"kind":"response","id":id,"ok":true}))),
            Ok(Incoming::Response(Response { result: Err(error), .. })) if error == "invalid-response"));
        assert_eq!(s.receive(&reply(json!({"kind":"response","id":id,"ok":true,"value":null}))), Err("stale response"));
        let (next, _) = s.read(ReadMethod::State, Value::Null, 3).unwrap();
        assert!(matches!(s.receive(&reply(json!({"kind":"response","id":next,"ok":true,"value":null,"extra":true}))),
            Ok(Incoming::Response(Response { ticket:3, result: Ok(Value::Null), .. }))));
    }
    #[test]
    fn browser_history_index_and_anchor_refresh_fixtures_reach_wire_encoding() {
        let target = json!({"cwd":"/fixture","sessionPath":"/private/session.jsonl",
            "sessionId":"actual-id","selectionRevision":2});
        // Match HistoryBrowser::begin Index first/continued and Refresh, including
        // the live probes attached before admission. Keep the legacy index shape.
        let fixtures = [
            (ReadMethod::HistoryIndex, json!({"target":target,"sourceRevision":"snapshot","cursor":0,"limit":4096})),
            (ReadMethod::HistoryIndex, json!({"target":target,"sourceRevision":"snapshot","cursor":0,
                "snapshotId":"history-11111111-1111-4111-8111-111111111111"})),
            (ReadMethod::HistoryIndex, json!({"target":target,"sourceRevision":"snapshot","cursor":4096,"limit":4096})),
            (ReadMethod::HistoryIndex, json!({"target":target,"sourceRevision":null,"cursor":0,"limit":4096})),
            (ReadMethod::HistoryIndex, json!({"target":target,"sourceRevision":null})),
            (ReadMethod::HistoryIndex, json!({"target":target,"sourceRevision":"snapshot"})),
            (ReadMethod::HistoryIndex, json!({"target":target,"sourceRevision":"snapshot","cursor":SAFE_INTEGER})),
            (ReadMethod::HistoryIndex, json!({"target":target,"sourceRevision":null,"limit":1})),
            (ReadMethod::HistoryPage, json!({"target":target,"sourceRevision":null,"before":null,"limit":80,
                "anchorEntryId":"user-entry"})),
            (ReadMethod::HistoryPage, json!({"target":target,"sourceRevision":null,"before":null,"limit":80,
                "anchorEntryId":"user-entry","liveProbes":["sdk:user-entry","input:pending-input"]})),
            (ReadMethod::HistoryPage, json!({"target":target,"sourceRevision":"snapshot","before":SAFE_INTEGER,"limit":200,
                "liveProbes":[]})),
        ];
        for (method, params) in fixtures {
            for mode in [AgentMode::ReadOnly, AgentMode::Interactive] {
                assert!(validate_request(mode, method, &params).is_ok(), "{method:?}: {params}");
            }
            let mut session = ready();
            let (_, frame) = session.read(method, params.clone(), 91).unwrap();
            let request = parse_json(&frame[4..]).unwrap();
            assert_eq!(request["params"], params);
            assert_eq!(request["method"], method.name());
        }
    }
    #[test]
    fn history_optional_fields_follow_shared_schema_and_reject_illegal_combinations() {
        let target = json!({"cwd":"/fixture","sessionPath":"/private/session.jsonl",
            "sessionId":"actual-id","selectionRevision":2});
        let index = json!({"target":target,"sourceRevision":null,"cursor":0,"limit":4096});
        let refresh = json!({"target":target,"sourceRevision":null,"before":null,"limit":80,
            "anchorEntryId":"user-entry","liveProbes":["sdk:user-entry","input:pending-input"]});
        for (method, base, key, value) in [
            (ReadMethod::HistoryIndex, &index, "cursor", json!(1)),
            (ReadMethod::HistoryIndex, &index, "cursor", json!(-1)),
            (ReadMethod::HistoryIndex, &index, "cursor", json!(0.5)),
            (ReadMethod::HistoryIndex, &index, "cursor", json!(SAFE_INTEGER + 1)),
            (ReadMethod::HistoryIndex, &index, "cursor", Value::Null),
            (ReadMethod::HistoryIndex, &index, "limit", json!(0)),
            (ReadMethod::HistoryIndex, &index, "limit", Value::Null),
            (ReadMethod::HistoryIndex, &index, "sourceRevision", json!("")),
            (ReadMethod::HistoryIndex, &index, "snapshotId", json!("history-11111111-1111-4111-8111-111111111111")),
            (ReadMethod::HistoryIndex, &index, "snapshotId", Value::Null),
            (ReadMethod::HistoryPage, &refresh, "limit", json!(0)),
            (ReadMethod::HistoryPage, &refresh, "before", json!(1)),
            (ReadMethod::HistoryPage, &refresh, "sourceRevision", json!("snapshot")),
            (ReadMethod::HistoryPage, &refresh, "anchorEntryId", Value::Null),
            (ReadMethod::HistoryPage, &refresh, "anchorEntryId", json!("")),
            (ReadMethod::HistoryPage, &refresh, "anchorEntryId", json!("bad\0id")),
            (ReadMethod::HistoryPage, &refresh, "liveProbes", json!(["sdk:same","sdk:same"])),
            (ReadMethod::HistoryPage, &refresh, "liveProbes", json!(["sdk:"])),
            (ReadMethod::HistoryPage, &refresh, "liveProbes", json!(["unknown:id"])),
            (ReadMethod::HistoryPage, &refresh, "liveProbes", json!(["input:bad\0id"])),
            (ReadMethod::HistoryPage, &refresh, "liveProbes", Value::Null),
        ] {
            let mut params = base.clone(); params[key] = value;
            assert!(validate_request(AgentMode::Interactive, method, &params).is_err(), "{method:?}: {params}");
        }
        let mut cached = refresh.clone();
        cached["windowed"] = json!(true);
        cached["cachedRevision"] = json!("branch");
        assert!(validate_request(AgentMode::Interactive, ReadMethod::HistoryPage, &cached).is_ok());
        for (key, value) in [("windowed", json!(false)), ("cachedRevision", json!("")),
            ("windowPreview", json!(true)), ("before", json!(20)), ("sourceRevision", json!("branch"))] {
            let mut bad = cached.clone();
            bad[key] = value;
            assert!(validate_request(AgentMode::Interactive, ReadMethod::HistoryPage, &bad).is_err());
        }
        let mut max_anchor = refresh.clone(); max_anchor["anchorEntryId"] = json!("🙂".repeat(256));
        assert!(validate_request(AgentMode::Interactive, ReadMethod::HistoryPage, &max_anchor).is_ok());
        for probes in [
            json!((0..257).map(|n| format!("sdk:{n}")).collect::<Vec<_>>()),
            json!([format!("input:{}", "🙂".repeat(257))]),
            json!((0..64).map(|n| format!("sdk:{n}{}", "x".repeat(500))).collect::<Vec<_>>()),
        ] {
            let mut params = refresh.clone(); params["liveProbes"] = probes;
            assert!(validate_request(AgentMode::Interactive, ReadMethod::HistoryPage, &params).is_ok());
        }
        for (method, mut params) in [(ReadMethod::HistoryIndex, index), (ReadMethod::HistoryPage, refresh)] {
            params.as_object_mut().unwrap().remove("sourceRevision");
            assert!(validate_request(AgentMode::Interactive, method, &params).is_err());
        }
    }
    #[test]
    fn request_validators_admit_values_past_all_former_soft_quotas() {
        let target = json!({"cwd":format!("/{}", "界".repeat(5000)),
            "sessionPath":format!("/{}", "s".repeat(5000)),"sessionId":"🙂".repeat(600),"selectionRevision":1});
        let validate = |method, p: Value| {
            assert!(validate_request(AgentMode::Interactive, method, &p).is_ok(), "{method:?}");
            assert!(validate_request(AgentMode::ReadOnly, method, &p).is_err(), "{method:?}");
        };
        validate(AgentMethod::ConversationSend, json!({"target":target,"message":"正文\0🙂".repeat(15000),
            "kind":"send","mode":"build","extension":true}));
        validate(AgentMethod::QuestionResolve, json!({"requestId":"r".repeat(1024),
            "response":{"value":"正文\0🙂".repeat(15000),"extension":true}}));
        validate(AgentMethod::ReferencesList, json!({"target":target,"query":"查找\0\n🙂".repeat(300),"limit":10000}));
        validate(AgentMethod::AttachmentsPrepare, json!({"target":target,"path":format!("/{}\n.png", "图".repeat(5000))}));
        validate(AgentMethod::ReadingSet, json!({"target":{"cwd":target["cwd"],"sessionPath":target["sessionPath"],"selectionRevision":1},
            "position":{"entryId":"u".repeat(2000),"offset":50_000_000.,"follow":false}}));
        assert!(validate_request(AgentMode::ReadOnly, AgentMethod::DisplayCollections,
            &json!({"kind":"sort","snapshotId":"00000000-0000-0000-0000-000000000000","offset":0,"limit":10000})).is_ok());
        for method in [AgentMethod::HistoryPage, AgentMethod::HistoryIndex] {
            let mut p = json!({"target":target,"sourceRevision":null,"limit":10000,"extension":true});
            if method == AgentMethod::HistoryPage {
                p["before"] = Value::Null;
                p["anchorEntryId"] = json!("锚".repeat(2000));
                p["liveProbes"] = json!((0..300).map(|i| format!("sdk:{i}{}", "🙂".repeat(600))).collect::<Vec<_>>());
            }
            assert!(validate_request(AgentMode::ReadOnly, method, &p).is_ok(), "{method:?}");
        }
        validate(AgentMethod::BusinessRequest, json!({"domain":"git","operation":"history","target":target,
            "intentRevision":1,"args":{"cursor":{"revision":"a".repeat(64),"offset":3_000_000_000u64}}}));
        validate(AgentMethod::BusinessRequest, json!({"domain":"models","operation":format!("a{}", "b".repeat(100)),
            "target":null,"intentRevision":1,"args":{"temperature":0.5,"offset":-1}}));
        validate(AgentMethod::BusinessRequest, json!({"domain":"workflows","operation":"verification.policy.set","target":target,
            "intentRevision":1,"args":{"confirmedCwd":target["cwd"],"maxRepairAttempts":1000}}));
        assert!(GeneratedImageBinding::new(None, &"c".repeat(1000), &"r".repeat(1000)).is_some());
        for resolution in ["deny", "allow-once", "allow-session", "allow-project"] {
            validate(AgentMethod::PermissionResolve, json!({"requestId":"r","resolution":resolution,"extension":true}));
        }
        assert!(validate_request(AgentMode::Interactive, AgentMethod::PermissionResolve,
            &json!({"requestId":"r","resolution":"grant"})).is_err());
    }
    #[test]
    fn requests_capture_ticket_and_retirement_keeps_unknown_pending() {
        let mut s = ready(); let (request_id, _) = s.read(ReadMethod::Entries, Value::Null, 23).unwrap();
        let reply = json!({"kind":"response","id":request_id,"ok":true,"value":[]});
        let Incoming::Response(response) = s.receive(&serde_json::to_vec(&reply).unwrap()).unwrap() else { panic!() };
        assert_eq!((response.connection_epoch,response.ticket),(7,23));
        s.read(ReadMethod::State, Value::Null, 24).unwrap(); s.retire(); assert_eq!(s.pending_len(),1);
        assert!(s.read(ReadMethod::State,Value::Null,25).is_err());
    }
    #[test]
    fn explicit_read_only_mode_refuses_legacy_ready() {
        let mut s=Session::new_read_only(1).unwrap(); s.hello().unwrap();
        s.receive(HELLO.as_bytes()).unwrap();
        s.receive(br#"{"kind":"desktop-selected","major":1,"minor":0,"families":["agent","control"]}"#).unwrap();
        s.accept().unwrap();
        assert!(s.receive(br#"{"kind":"ready","agentEnabled":true}"#).is_err());
    }
    #[test]
    fn shutdown_accepts_already_queued_responses_and_events_without_new_admission() {
        let mut s=ready(); let (id,_)=s.read(ReadMethod::Status,Value::Null,3).unwrap(); s.shutdown().unwrap();
        assert!(s.read(ReadMethod::State,Value::Null,4).is_err());
        s.receive(&serde_json::to_vec(&json!({"kind":"response","id":id,"ok":true,"value":null})).unwrap()).unwrap();
        s.receive(br#"{"kind":"event","sequence":1,"channel":"pion:agent-status","value":{}}"#).unwrap();
        assert_eq!(s.receive(br#"{"kind":"stopped"}"#).unwrap(),Incoming::Stopped);
        assert_eq!(s.pending_len(),0);
    }
    #[test]
    fn early_ready_retires_but_sequence_gaps_keep_the_connection_ready() {
        let mut s = Session::new(1).unwrap(); s.hello().unwrap();
        assert!(s.receive(br#"{"kind":"ready","agentEnabled":true}"#).is_err());
        let mut s = ready();
        assert!(s.receive(br#"{"kind":"event","sequence":2,"channel":"pion:agent-state","value":{}}"#).is_ok());
        assert!(s.read(ReadMethod::State,Value::Null,1).is_ok());
    }
}
