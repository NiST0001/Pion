//! G1 wire vocabulary and bounded in-memory decoding. No process or business dispatch.
use std::{cell::Cell, collections::BTreeMap, fmt, rc::Rc};
use serde::de::{self, DeserializeSeed, MapAccess, SeqAccess, Visitor};
use serde_json::{json, Map, Number, Value};

pub const FRAME_BYTES: usize = 1024 * 1024;
const SAFE_INTEGER: u64 = 9_007_199_254_740_991;
const HELLO: &str = r#"{"kind":"desktop-hello","bootstrap":1,"versions":[{"major":1,"minor":0,"supported":["control","agent"],"required":["control","agent"]}]}"#;
pub type WireResult<T> = Result<T, &'static str>;

// serde_json::Value alone loses duplicate keys. Preserve their rejection at every depth.
struct Seed { depth: usize, nodes: Rc<Cell<usize>> }
impl<'de> DeserializeSeed<'de> for Seed {
    type Value = Value;
    fn deserialize<D: de::Deserializer<'de>>(self, decoder: D) -> Result<Value, D::Error> {
        let remaining = self.nodes.get();
        if self.depth > 64 || remaining == 0 { return Err(de::Error::custom("JSON budget")); }
        self.nodes.set(remaining - 1);
        decoder.deserialize_any(JsonVisitor(self))
    }
}
struct JsonVisitor(Seed);
impl JsonVisitor {
    fn child(&self) -> Seed { Seed { depth: self.0.depth + 1, nodes: self.0.nodes.clone() } }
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
    let text = std::str::from_utf8(bytes).map_err(|_| "invalid UTF-8")?;
    let mut decoder = serde_json::Deserializer::from_str(text);
    let value = Seed { depth: 0, nodes: Rc::new(Cell::new(32_768)) }
        .deserialize(&mut decoder).map_err(|_| "invalid bounded JSON")?;
    decoder.end().map_err(|_| "trailing JSON")?;
    Ok(value)
}
pub fn encode(value: &Value) -> WireResult<Vec<u8>> {
    let payload = serde_json::to_vec(value).map_err(|_| "JSON encoding")?;
    if payload.is_empty() || payload.len() > FRAME_BYTES { return Err("frame budget"); }
    let mut frame = Vec::with_capacity(payload.len() + 4);
    frame.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    frame.extend_from_slice(&payload);
    Ok(frame)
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
        if self.buffered.len().saturating_add(bytes.len()) > 2 * (FRAME_BYTES + 4) { return Err("input budget"); }
        self.buffered.extend_from_slice(bytes);
        let mut frames = Vec::new();
        let mut offset = 0;
        while self.buffered.len() - offset >= 4 {
            let size = u32::from_be_bytes(self.buffered[offset..offset + 4].try_into().unwrap()) as usize;
            if size == 0 || size > FRAME_BYTES { return Err("frame budget"); }
            if self.buffered.len() - offset < size + 4 { break; }
            if frames.len() == 256 { return Err("receive batch budget"); }
            let payload = self.buffered[offset + 4..offset + 4 + size].to_vec();
            std::str::from_utf8(&payload).map_err(|_| "invalid UTF-8")?;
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
    Status, Sessions, State, Entries, Permissions, Questions, HistoryPage, HistoryIndex, DisplayRead, DisplayCollections,
    ClipboardAck, BusinessRequest, DraftsLoad, DraftsBind, DraftsSave, DraftsClear, DraftsList,
    Start, Stop, Send, Abort, SwitchSession, NewSession, TrustGet, TrustSet, PolicyGet, PolicySet,
    PermissionResolve, QuestionResolve, CapabilityGet, CapabilityUpdate,
    ProjectList, ProjectWorktrees, ConversationSelect, ConversationSend, ConversationAbort, ReadingGet, ReadingSet,
    GeneratedList, GeneratedPreview, GeneratedReference, RemotePreview, RemoteOpen,
    AttachmentsPrepare, AttachmentsRelease, AttachmentsPreview, QueueRemove, QueueEdit, QueueSend, ReferencesList, ReferencesPrepare, ReferencesRelease,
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
            Self::DraftsBind => "drafts.bind", Self::DraftsLoad => "drafts.load", Self::DraftsSave => "drafts.save", Self::DraftsClear => "drafts.clear", Self::DraftsList => "drafts.list",
            Self::BusinessRequest => "business.request", Self::ClipboardAck => "clipboard.ack",
            Self::Status => "control.status", Self::Sessions => "session.list", Self::State => "session.state",
            Self::Entries => "session.entries", Self::Permissions => "permission.pending", Self::Questions => "question.pending",
            Self::HistoryPage => "session.history.page", Self::HistoryIndex => "session.history.index", Self::DisplayRead => "display.read", Self::DisplayCollections => "display.collections",
            Self::Start => "agent.start", Self::Stop => "agent.stop", Self::Send => "agent.send", Self::Abort => "agent.abort",
            Self::SwitchSession => "session.switch", Self::NewSession => "session.new",
            Self::TrustGet => "project.trust.get", Self::TrustSet => "project.trust.set",
            Self::PolicyGet => "permission.policy.get", Self::PolicySet => "permission.policy.set",
            Self::PermissionResolve => "permission.resolve", Self::QuestionResolve => "question.resolve",
            Self::CapabilityGet => "capability.get", Self::CapabilityUpdate => "capability.update",
            Self::ProjectList => "project.list", Self::ProjectWorktrees => "project.worktrees",
            Self::ConversationSelect => "conversation.select", Self::ConversationSend => "conversation.send",
            Self::ConversationAbort => "conversation.abort", Self::ReadingGet => "reading.get", Self::ReadingSet => "reading.set",
            Self::AttachmentsPrepare => "attachments.prepare", Self::AttachmentsRelease => "attachments.release",
            Self::QueueRemove => "queue.remove", Self::QueueEdit => "queue.edit", Self::QueueSend => "queue.send",
            Self::ReferencesList => "references.list", Self::ReferencesPrepare => "references.prepare",
            Self::ReferencesRelease => "references.release", Self::AttachmentsPreview => "attachments.preview",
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
    Hello, Selected, Ready, Response(Response), Event { connection_epoch: u64, sequence: u64, channel: String, value: Value }, Stopped,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase { New, Hello, Selected, Accept, AwaitReady, Ready, Stopping, Stopped, Retired }
pub struct Session {
    connection_epoch: u64, phase: Phase, next_id: u64, sequence: u64, mode: AgentMode,
    pending: BTreeMap<u64, (ReadMethod, u64)>,
}
fn exact(value: &Value, keys: &[&str]) -> bool {
    value.as_object().is_some_and(|map| map.len() == keys.len() && keys.iter().all(|key| map.contains_key(*key)))
}
fn history_params(method: ReadMethod, params: &Value) -> bool {
    let page = method == ReadMethod::HistoryPage;
    if !exact(params, if page { &["target", "before", "limit", "sourceRevision"] } else { &["target", "sourceRevision"] }) { return false; }
    let text = |value: &Value, limit| value.as_str().is_some_and(|s| !s.is_empty()
        && !s.contains('\0') && s.encode_utf16().count() <= limit);
    let target = &params["target"];
    let valid = exact(target, &["cwd", "sessionPath", "sessionId", "selectionRevision"])
        && text(&target["cwd"], 4096) && text(&target["sessionPath"], 4096) && text(&target["sessionId"], 512)
        && id(&target["selectionRevision"]).is_ok()
        && (params["sourceRevision"].is_null() || text(&params["sourceRevision"], 512));
    valid && (!page || ((params["before"].is_null()
        || params["before"].as_u64().is_some_and(|n| n <= SAFE_INTEGER))
        && params["limit"].as_u64().is_some_and(|n| (1..=200).contains(&n))))
}
fn text(value: &Value, limit: usize) -> bool {
    value.as_str().is_some_and(|s| !s.is_empty() && !s.contains('\0') && s.encode_utf16().count() <= limit)
}
/// Shared synchronous admission; wire encoding additionally enforces frame/depth/node budgets.
pub fn validate_request(mode: AgentMode, method: AgentMethod, p: &Value) -> WireResult<()> {
    if !method.allowed(mode) { return Err("read-only method rejected"); }
    let cwd = || exact(p, &["cwd"]) && text(&p["cwd"], 4096);
    let valid = match method {
        AgentMethod::Status | AgentMethod::State | AgentMethod::Entries | AgentMethod::Permissions
        | AgentMethod::Questions | AgentMethod::Stop | AgentMethod::Abort | AgentMethod::NewSession => p.is_null(),
        AgentMethod::DraftsLoad | AgentMethod::DraftsBind | AgentMethod::DraftsSave | AgentMethod::DraftsClear | AgentMethod::DraftsList => crate::draft_persistence::valid_params(method, p),
        AgentMethod::BusinessRequest => business_params(p),
        AgentMethod::DisplayRead => exact(p, &[]),
        AgentMethod::DisplayCollections => {
            if p["kind"] == "snapshot" { exact(p, &["kind"]) }
            else { exact(p, &["kind", "snapshotId", "offset", "limit"])
                && matches!(p["kind"].as_str(), Some("favorites" | "sort"))
                && p["snapshotId"].as_str().is_some_and(|id| id.len() == 36 && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-'))
                && p["offset"].as_u64().is_some_and(|n| n <= 9_007_199_254_740_991)
                && p["limit"].as_u64().is_some_and(|n| (1..=64).contains(&n)) }
        }
        AgentMethod::ClipboardAck => crate::native_clipboard::valid_ack(p),
        AgentMethod::Sessions | AgentMethod::CapabilityGet => p.is_null() || cwd(),
        AgentMethod::HistoryPage | AgentMethod::HistoryIndex => history_params(method, p),
        AgentMethod::Start | AgentMethod::TrustGet | AgentMethod::PolicyGet => cwd(),
        AgentMethod::Send => exact(p, &["message"]) && text(&p["message"], 12000),
        AgentMethod::SwitchSession => exact(p, &["sessionPath"]) && text(&p["sessionPath"], 4096),
        AgentMethod::TrustSet => exact(p, &["cwd", "trusted"]) && text(&p["cwd"], 4096)
            && (p["trusted"].is_boolean() || p["trusted"].is_null()),
        AgentMethod::PolicySet => exact(p, &["cwd", "updates"]) && text(&p["cwd"], 4096)
            && (p["updates"].is_null() || p["updates"].as_object().is_some_and(|rules| rules.iter().all(|(key, value)|
                matches!(key.as_str(), "read" | "write" | "shell" | "network" | "external")
                && matches!(value.as_str(), Some("allow" | "ask" | "deny"))))),
        AgentMethod::PermissionResolve => exact(p, &["requestId", "resolution"]) && text(&p["requestId"], 512)
            && matches!(p["resolution"].as_str(), Some("deny" | "allow-once" | "allow-session" | "allow-project")),
        AgentMethod::QuestionResolve => {
            let r = &p["response"];
            exact(p, &["requestId", "response"]) && text(&p["requestId"], 512)
                && ((exact(r, &["value"]) && r["value"].as_str().is_some_and(|s| s.encode_utf16().count() <= 12000))
                    || (exact(r, &["customAnswer"]) && text(&r["customAnswer"], 12000)
                        && r["customAnswer"].as_str().is_some_and(|s| !s.trim().is_empty()))
                    || (exact(r, &["confirmed"]) && r["confirmed"].is_boolean())
                    || (exact(r, &["cancelled"]) && r["cancelled"] == true))
        },
        AgentMethod::ProjectList => exact(p, &["selectionRevision"]) && id(&p["selectionRevision"]).is_ok(),
        AgentMethod::ProjectWorktrees => exact(p, &["cwd", "selectionRevision"]) && text(&p["cwd"], 4096)
            && id(&p["selectionRevision"]).is_ok(),
        AgentMethod::ConversationSelect | AgentMethod::ConversationAbort | AgentMethod::ConversationSend => {
            let target = &p["target"];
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
            } else if method == AgentMethod::ConversationSelect && p.get("viewEpoch").is_some() {
                exact(p, &["target", "viewEpoch"]) && id(&p["viewEpoch"]).is_ok()
            } else { exact(p, &["target"]) })
                && exact(target, &["cwd", "sessionPath", "sessionId", "selectionRevision"])
                && text(&target["cwd"], 4096) && id(&target["selectionRevision"]).is_ok()
                && ((target["sessionPath"].is_null() && target["sessionId"].is_null())
                    || (text(&target["sessionPath"], 4096) && text(&target["sessionId"], 512)))
                && (!send || (p["message"].as_str().is_some_and(|s| !s.contains('\0') && s.encode_utf16().count() <= 12000)
                    && matches!(p["kind"].as_str(), Some("send" | "queue")) && matches!(p["mode"].as_str(), Some("build" | "plan"))))
        },
        AgentMethod::ReferencesList => exact(p, &["target", "query", "limit"]) && conversation_target(&p["target"], true)
            && p["query"].as_str().is_some_and(|s| s.encode_utf16().count() <= 256 && !s.chars().any(char::is_control))
            && p["limit"].as_u64().is_some_and(|n| (1..=40).contains(&n)),
        AgentMethod::ReferencesPrepare | AgentMethod::ReferencesRelease => {
            let prepare = method == AgentMethod::ReferencesPrepare;
            exact(p, if prepare { &["target", "path"] } else { &["target", "ids"] })
                && conversation_target(&p["target"], true)
                && if prepare { reference_path(&p["path"]) } else { reference_ids(&p["ids"]) }
        },
        AgentMethod::RemotePreview | AgentMethod::RemoteOpen => exact(p, &["target", "url"]) && conversation_target(&p["target"], false)
            && p["url"].as_str().is_some_and(crate::history_projection::resource_url),
        AgentMethod::GeneratedList => exact(p, &["target"]) && conversation_target(&p["target"], false),
        AgentMethod::GeneratedPreview | AgentMethod::GeneratedReference => exact(p, &["target", "id"])
            && conversation_target(&p["target"], false) && p["id"].as_str().is_some_and(generated_image_id),
        AgentMethod::AttachmentsPreview => exact(p, &["target", "id"]) && conversation_target(&p["target"], true)
            && attachment_ids(&json!([p["id"]])),
        AgentMethod::AttachmentsPrepare | AgentMethod::AttachmentsRelease => {
            let prepare = method == AgentMethod::AttachmentsPrepare;
            exact(p, if prepare { &["target", "path"] } else { &["target", "ids"] })
                && conversation_target(&p["target"], true)
                && (if prepare { text(&p["path"], 4096) && p["path"].as_str().is_some_and(|s| !s.chars().any(char::is_control)) } else { attachment_ids(&p["ids"]) })
        },
        AgentMethod::QueueRemove | AgentMethod::QueueEdit | AgentMethod::QueueSend => {
            let queue = &p["queue"];
            exact(p, &["target", "queue"]) && conversation_target(&p["target"], false)
                && exact(queue, &["backendId", "revision", "runId"]) && text(&queue["backendId"], 512)
                && queue["revision"].as_u64().is_some_and(|n| n <= SAFE_INTEGER) && text(&queue["runId"], 256)
        },
        AgentMethod::ReadingGet | AgentMethod::ReadingSet => {
            let target = &p["target"];
            let position = &p["position"];
            exact(p, if method == AgentMethod::ReadingGet { &["target"] } else { &["target", "position"] })
                && exact(target, &["cwd", "sessionPath", "selectionRevision"])
                && text(&target["cwd"], 4096) && text(&target["sessionPath"], 4096) && id(&target["selectionRevision"]).is_ok()
                && (method == AgentMethod::ReadingGet || (exact(position, &["entryId", "offset", "follow"])
                    && position["follow"].is_boolean()
                    && (text(&position["entryId"], 512) || (position["entryId"].is_null() && position["follow"] == true))
                    && position["offset"].as_f64().is_some_and(|n| n.is_finite() && n.abs() <= 10_000_000. && (n != 0. || !n.is_sign_negative()))))
        },
        AgentMethod::CapabilityUpdate => {
            let c = &p["change"];
            (exact(p, &["expectedRevision", "catalogueRevision", "change"])
                || (exact(p, &["cwd", "expectedRevision", "catalogueRevision", "change"]) && text(&p["cwd"], 4096)))
                && p["expectedRevision"].as_u64().is_some_and(|n| n <= SAFE_INTEGER)
                && text(&p["catalogueRevision"], 512)
                && ((exact(c, &["type", "preset"]) && c["type"] == "preset"
                    && matches!(c["preset"].as_str(), Some("minimal" | "standard" | "no-skills")))
                    || (exact(c, &["type", "id", "enabled"]) && c["type"] == "toggle"
                        && text(&c["id"], 512) && c["enabled"].is_boolean()))
        },
    };
    if valid { Ok(()) } else { Err("agent parameters") }
}
fn business_params(p: &Value) -> bool {
    fn bounded(v: &Value, depth: usize, nodes: &mut usize) -> bool {
        *nodes += 1;
        if depth > 8 || *nodes > 4096 { return false; }
        match v {
            Value::Number(n) => n.as_u64().is_some_and(|n| n <= SAFE_INTEGER),
            Value::Array(items) => items.iter().all(|v| bounded(v, depth + 1, nodes)),
            Value::Object(items) => items.iter().all(|(k, v)| !matches!(k.as_str(),
                "__proto__" | "prototype" | "constructor" | "channel" | "ipcChannel" | "route" | "callback")
                && bounded(v, depth + 1, nodes)),
            _ => true,
        }
    }
    exact(p, &["domain", "operation", "target", "args", "intentRevision"])
        && matches!(p["domain"].as_str(), Some("models" | "capabilities" | "tasks" | "git" | "workflows" | "sessions" | "usage" | "commands"))
        && p["operation"].as_str().is_some_and(|s| !s.is_empty() && s.len() <= 64
            && s.as_bytes()[0].is_ascii_lowercase() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-'))
        && id(&p["intentRevision"]).is_ok()
        && (p["target"].is_null() || conversation_target(&p["target"], true))
        && bounded(p, 1, &mut 0)
        && serde_json::to_vec(p).is_ok_and(|bytes| bytes.len() <= 96 * 1024)
}
fn conversation_target(t: &Value, new_allowed: bool) -> bool {
    exact(t, &["cwd", "sessionPath", "sessionId", "selectionRevision"]) && text(&t["cwd"], 4096) && id(&t["selectionRevision"]).is_ok()
        && ((new_allowed && t["sessionPath"].is_null() && t["sessionId"].is_null()) || (text(&t["sessionPath"], 4096) && text(&t["sessionId"], 512)))
}
fn reference_path(value: &Value) -> bool {
    value.as_str().is_some_and(|s| !s.is_empty() && s.encode_utf16().count() <= 4096
        && !s.chars().any(char::is_control) && !s.contains('\\') && !s.contains(':')
        && s.split('/').all(|part| !part.is_empty() && part != "." && part != ".." && !part.eq_ignore_ascii_case(".git")))
}
fn reference_ids(value: &Value) -> bool { opaque_ids(value, "reference-") }
fn attachment_ids(value: &Value) -> bool { opaque_ids(value, "attachment-") }
fn opaque_ids(value: &Value, prefix: &str) -> bool {
    let Some(ids) = value.as_array().filter(|a| a.len() <= 32) else { return false; };
    let mut seen = std::collections::BTreeSet::new();
    ids.iter().all(|id| id.as_str().is_some_and(|s| {
        let Some(uuid) = s.strip_prefix(prefix) else { return false; };
        let bytes = uuid.as_bytes();
        bytes.len() == 36 && [8, 13, 18, 23].iter().all(|i| bytes[*i] == b'-') && bytes[14] == b'4'
            && matches!(bytes[19], b'8' | b'9' | b'a' | b'b')
            && bytes.iter().enumerate().all(|(i,b)| [8,13,18,23].contains(&i) || b.is_ascii_digit() || (b'a'..=b'f').contains(b)) && seen.insert(s)
    }))
}
fn id(value: &Value) -> WireResult<u64> {
    value.as_u64().filter(|v| *v > 0 && *v <= SAFE_INTEGER).ok_or("unsafe identity")
}
pub fn generated_image_id(id: &str) -> bool {
    let b = id.as_bytes();
    b.len() == 36 && b.iter().enumerate().all(|(i, c)| if [8, 13, 18, 23].contains(&i) { *c == b'-' }
        else { c.is_ascii_digit() || (b'a'..=b'f').contains(c) })
        && b[14] == b'4' && matches!(b[19], b'8' | b'9' | b'a' | b'b')
}
fn channel_allowed(channel: &str) -> bool {
    matches!(channel, "pion:agent-event" | "pion:agent-status" | "pion:agent-run-checkpoint"
        | "pion:agent-run-telemetry" | "pion:agent-state" | "pion:agent-sessions"
        | "pion:agent-running-sessions" | "pion:agent-unread-sessions" | "pion:agent-tree"
        | "pion:tool-permission-requests" | "pion:extension-ui-requests" | "pion:git-snapshot"
        | "pion:verification-runs" | "pion:verification-log" | "pion:workflow-updated"
        | "pion:model-provider-auth-state" | "pion:native-generated-image" | "pion:native-clipboard")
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
        Ok(Self { connection_epoch, phase: Phase::New, next_id: 1, sequence: 0, mode, pending: BTreeMap::new() })
    }
    pub fn hello(&mut self) -> WireResult<Vec<u8>> {
        if self.phase != Phase::New { return Err("hello order"); }
        let frame = encode(&parse_json(HELLO.as_bytes())?)?;
        self.phase = Phase::Hello;
        Ok(frame)
    }
    pub fn accept(&mut self) -> WireResult<Vec<u8>> {
        if self.phase != Phase::Accept { return Err("accept order"); }
        let frame = encode(&json!({"kind":"desktop-accept","major":1,"minor":0,"families":["agent","control"]}))?;
        self.phase = Phase::AwaitReady;
        // Ready receipt is still required before request admission.
        Ok(frame)
    }
    pub fn read(&mut self, method: ReadMethod, params: Value, ticket: u64) -> WireResult<(u64, Vec<u8>)> {
        self.request(method, params, ticket)
    }
    pub fn request(&mut self, method: AgentMethod, params: Value, ticket: u64) -> WireResult<(u64, Vec<u8>)> {
        if self.phase != Phase::Ready && !(self.phase == Phase::Stopping && method == AgentMethod::ClipboardAck) { return Err("connection not ready"); }
        let limit = if method == AgentMethod::ClipboardAck { 32 } else { 28 };
        if ticket == 0 || self.pending.len() >= limit || self.next_id > SAFE_INTEGER { return Err("request admission"); }
        validate_request(self.mode, method, &params)?;
        let request_id = self.next_id;
        let frame = encode(&json!({"kind":"request","id":request_id,"method":method.name(),"params":params}))?;
        parse_json(&frame[4..])?;
        self.next_id += 1;
        self.pending.insert(request_id, (method, ticket));
        Ok((request_id, frame))
    }
    pub fn receive(&mut self, bytes: &[u8]) -> WireResult<Incoming> {
        if self.phase == Phase::Retired { return Err("connection retired"); }
        let result = parse_json(bytes).and_then(|value| self.receive_value(value));
        if result.is_err() { self.retire(); }
        result
    }
    fn receive_value(&mut self, value: Value) -> WireResult<Incoming> {
        match self.phase {
            Phase::Hello if value == parse_json(HELLO.as_bytes())? => { self.phase = Phase::Selected; return Ok(Incoming::Hello); }
            Phase::Selected if value == json!({"kind":"desktop-selected","major":1,"minor":0,"families":["agent","control"]}) => {
                self.phase = Phase::Accept; return Ok(Incoming::Selected);
            }
            Phase::AwaitReady => {
                let expected = if self.mode == AgentMode::ReadOnly { json!({"kind":"ready","agentEnabled":false,"readOnly":true}) }
                    else { json!({"kind":"ready","agentEnabled":true}) };
                if value != expected { return Err("ready mode mismatch"); }
                self.phase = Phase::Ready; return Ok(Incoming::Ready);
            }
            Phase::Ready => {},
            Phase::Stopping if value == json!({"kind":"stopped"}) => { self.phase = Phase::Stopped; return Ok(Incoming::Stopped); }
            Phase::Stopping => {},
            _ => return Err("handshake or connection order"),
        }
        match value["kind"].as_str() {
            Some("response") => {
                let request_id = id(&value["id"])?;
                let result = match value["ok"].as_bool() {
                    Some(true) if exact(&value, &["kind","id","ok","value"]) => Ok(value["value"].clone()),
                    Some(false) if exact(&value, &["kind","id","ok","error"]) => {
                        let error = value["error"].as_str().filter(|s| !s.is_empty() && s.len() <= 512).ok_or("response error")?;
                        Err(error.to_owned())
                    }
                    _ => return Err("response schema"),
                };
                let (method, ticket) = self.pending.remove(&request_id).ok_or("unknown response")?;
                if matches!(method, AgentMethod::DisplayRead | AgentMethod::DisplayCollections) && result.as_ref().is_ok_and(|metadata|
                    serde_json::to_vec(metadata).map_or(true, |bytes| bytes.len() > 64 * 1024)) {
                    return Err("display metadata budget");
                }
                Ok(Incoming::Response(Response { connection_epoch: self.connection_epoch, ticket, id: request_id, method, result }))
            }
            Some("event") if exact(&value, &["kind","sequence","channel","value"]) => {
                let sequence = id(&value["sequence"])?;
                if Some(sequence) != self.sequence.checked_add(1) { return Err("event sequence gap"); }
                let channel = value["channel"].as_str().filter(|s| channel_allowed(s)).ok_or("unknown channel")?.to_owned();
                if channel == "pion:native-clipboard" {
                    if self.mode != AgentMode::Interactive { return Err("read-only clipboard event"); }
                    crate::native_clipboard::validate(&value["value"])?;
                }
                self.sequence = sequence;
                Ok(Incoming::Event { connection_epoch: self.connection_epoch, sequence, channel, value: value["value"].clone() })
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
    pub fn retire(&mut self) { self.phase = Phase::Retired; }
    pub fn pending_len(&self) -> usize { self.pending.len() }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn display_read_is_the_ninth_readonly_method_with_exact_empty_params() {
        assert_eq!(AgentMethod::DisplayRead.name(), "display.read");
        assert_eq!(AgentMethod::DisplayCollections.name(), "display.collections");
        assert!(validate_request(AgentMode::ReadOnly, AgentMethod::DisplayCollections, &json!({"kind":"snapshot"})).is_ok());
        assert!(validate_request(AgentMode::ReadOnly, AgentMethod::DisplayCollections, &json!({"kind":"sort", "snapshotId":"00000000-0000-0000-0000-000000000000", "offset":0, "limit":64})).is_ok());
        assert!(validate_request(AgentMode::ReadOnly, AgentMethod::DisplayCollections, &json!({"kind":"snapshot", "cwd":"/x"})).is_err());
        assert!(validate_request(AgentMode::ReadOnly, AgentMethod::DisplayRead, &json!({})).is_ok());
        for p in [Value::Null, json!({"cwd":"/p"}), json!([])] {
            assert!(validate_request(AgentMode::ReadOnly, AgentMethod::DisplayRead, &p).is_err());
        }
        assert!(validate_request(AgentMode::ReadOnly, AgentMethod::BusinessRequest, &json!({})).is_err());
        let mut session = Session::new_read_only(7).unwrap();
        session.hello().unwrap(); session.receive(HELLO.as_bytes()).unwrap();
        session.receive(br#"{"kind":"desktop-selected","major":1,"minor":0,"families":["agent","control"]}"#).unwrap();
        session.accept().unwrap(); session.receive(br#"{"kind":"ready","agentEnabled":false,"readOnly":true}"#).unwrap();
        let (id, _) = session.request(AgentMethod::DisplayRead, json!({}), 9).unwrap();
        let oversized = json!({"kind":"response","id":id,"ok":true,"value":{"metadata":"x".repeat(65536)}});
        assert_eq!(session.receive(&serde_json::to_vec(&oversized).unwrap()).unwrap_err(), "display metadata budget");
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
        assert!(validate_request(AgentMode::Interactive, AgentMethod::ConversationSend, &p).is_err());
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
            (AgentMethod::AttachmentsPreview, json!({"target":target,"id":attachment})),
            (AgentMethod::ConversationSend, json!({"target":target,"message":"", "kind":"send", "mode":"build",
                "attachmentIds":[attachment], "referenceIds":[reference]})),
        ] {
            assert!(validate_request(AgentMode::Interactive, method, &params).is_ok());
            assert!(validate_request(AgentMode::ReadOnly, method, &params).is_err());
        }
        for path in ["../file.ts", "/file.ts", ".git/a.ts", "src/.GIT/a.ts", "src//a.ts"] {
            assert!(validate_request(AgentMode::Interactive, AgentMethod::ReferencesPrepare,
                &json!({"target":target,"path":path})).is_err());
        }
        assert!(validate_request(AgentMode::Interactive, AgentMethod::ConversationSend,
            &json!({"target":target,"message":"", "kind":"send", "mode":"build",
                "referenceIds":[reference, reference]})).is_err());
    }
    #[test]
    fn business_request_has_exact_bounded_envelope_and_stays_interactive() {
        let validate = |p: &Value| validate_request(AgentMode::Interactive, AgentMethod::BusinessRequest, p);
        let base = json!({"domain":"models", "operation":"snapshot", "target":null, "args":{}, "intentRevision":1});
        assert_eq!(AgentMethod::BusinessRequest.name(), "business.request");
        for domain in ["models", "capabilities", "tasks", "git", "workflows", "sessions", "usage", "commands"] {
            let mut p = base.clone(); p["domain"] = json!(domain); assert!(validate(&p).is_ok());
            assert!(validate_request(AgentMode::ReadOnly, AgentMethod::BusinessRequest, &p).is_err());
        }
        for (key, bad) in [("domain", json!("ipc")), ("operation", json!("Snapshot")), ("operation", json!("a/b")),
            ("intentRevision", json!(0)), ("intentRevision", json!(9_007_199_254_740_992u64)),
            ("intentRevision", json!(1.5)), ("target", json!({"cwd":"/project"})), ("extra", Value::Null),
            ("args", json!({"nested":{"route":"arbitrary"}})), ("args", json!(vec![0; 4096])),
            ("args", json!(-1)), ("args", json!(0.5)), ("args", json!(9_007_199_254_740_992u64))] {
            let mut p = base.clone(); p[key] = bad; assert!(validate(&p).is_err(), "{key}");
        }
        for key in ["domain", "operation", "target", "args", "intentRevision"] {
            let mut p = base.clone(); p.as_object_mut().unwrap().remove(key); assert!(validate(&p).is_err());
        }
        let mut p = base.clone();
        p["target"] = json!({"cwd":"/project", "sessionPath":null, "sessionId":null, "selectionRevision":2});
        assert!(validate(&p).is_ok());
        p["target"]["sessionId"] = json!("partial"); assert!(validate(&p).is_err());
        p = base.clone(); p["args"] = json!("x".repeat(96 * 1024)); assert!(validate(&p).is_err());
        p = base.clone(); p["args"] = json!({"a":{"b":{"c":{"d":{"e":{"f":{"g":0}}}}}}}); assert!(validate(&p).is_err());
        let mut session = ready();
        let (_, frame) = session.request(AgentMethod::BusinessRequest, base, 88).unwrap();
        assert_eq!(parse_json(&frame[4..]).unwrap()["method"], "business.request");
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
            let bad=if let Value::Object(mut map)=params {map.insert("extra".into(),Value::Null);Value::Object(map)} else {json!({})};
            assert!(validate_request(AgentMode::Interactive,method,&bad).is_err(),"{method:?}");
        }
        assert_eq!(readonly.pending_len(),0);
        assert!(readonly.read(ReadMethod::Status,Value::Null,99).is_ok());
    }
    #[test]
    fn interactive_parameter_limits_follow_utf16_and_closed_nested_schemas() {
        let validate=|method,p|validate_request(AgentMode::Interactive,method,&p);
        assert!(validate(AgentMethod::Send,json!({"message":"🙂".repeat(6000)})).is_ok());
        assert!(validate(AgentMethod::Send,json!({"message":"🙂".repeat(6001)})).is_err());
        assert!(validate(AgentMethod::Send,json!({"message":"bad\u{0000}text"})).is_err());
        assert!(validate(AgentMethod::PolicySet,json!({"cwd":"/p","updates":{"unknown":"allow"}})).is_err());
        assert!(validate(AgentMethod::PermissionResolve,json!({"requestId":"r","resolution":"always"})).is_err());
        assert!(validate(AgentMethod::QuestionResolve,json!({"requestId":"r","response":{"confirmed":true,"cancelled":true}})).is_err());
        assert!(validate(AgentMethod::QuestionResolve,json!({"requestId":"r","response":{"customAnswer":"  "}})).is_err());
        assert!(validate(AgentMethod::CapabilityUpdate,json!({"expectedRevision":9007199254740992u64,
            "catalogueRevision":"r","change":{"type":"preset","preset":"standard"}})).is_err());
        let mut s=Session::new_interactive(3).unwrap();s.hello().unwrap();s.receive(HELLO.as_bytes()).unwrap();
        s.receive(br#"{"kind":"desktop-selected","major":1,"minor":0,"families":["agent","control"]}"#).unwrap();s.accept().unwrap();
        assert!(s.receive(br#"{"kind":"ready","agentEnabled":false,"readOnly":true}"#).is_err());
    }
    #[test]
    fn remote_preview_requires_exact_interactive_target_and_http_url() {
        let p = json!({"target":{"cwd":"/p","sessionPath":"/s","sessionId":"s","selectionRevision":1},
            "url":"https://example.test/a.png"});
        assert!(validate_request(AgentMode::Interactive, AgentMethod::RemotePreview, &p).is_ok());
        assert!(validate_request(AgentMode::ReadOnly, AgentMethod::RemotePreview, &p).is_err());
        for url in ["file:///tmp/a.png", "https://name:secret@host/a", "data:image/png;base64,AAAA", "https://host\\\\path"] {
            let mut bad = p.clone(); bad["url"] = json!(url);
            assert!(validate_request(AgentMode::Interactive, AgentMethod::RemotePreview, &bad).is_err());
        }
        let mut bad = p.clone(); bad["projectPath"] = json!("/tmp/a");
        assert!(validate_request(AgentMode::Interactive, AgentMethod::RemotePreview, &bad).is_err());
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
        let mut bad = p.clone(); bad["url"] = json!("https://name:secret@host/page");
        assert!(validate_request(AgentMode::Interactive, AgentMethod::RemoteOpen, &bad).is_err());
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
            assert!(validate_request(AgentMode::Interactive, method, &extra).is_err());
            p["target"]["sessionPath"] = Value::Null; p["target"]["sessionId"] = Value::Null;
            assert!(validate_request(AgentMode::Interactive, method, &p).is_err());
        }
        assert!(!generated_image_id("out.png")); assert!(!generated_image_id("12345678-1234-1234-8234-123456789abc"));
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
            assert!(validate_request(AgentMode::Interactive, AgentMethod::ReadingSet, &bad).is_err());
        }
        let mut bad = set.clone(); bad["position"]["entryId"] = json!("🙂".repeat(257));
        assert!(validate_request(AgentMode::Interactive, AgentMethod::ReadingSet, &bad).is_err());
        let mut bad = set.clone(); bad["position"]["entryId"] = Value::Null;
        assert!(validate_request(AgentMode::Interactive, AgentMethod::ReadingSet, &bad).is_err());
        bad["position"]["follow"] = json!(true);
        assert!(validate_request(AgentMode::Interactive, AgentMethod::ReadingSet, &bad).is_ok());
        bad["position"]["body"] = json!("excluded");
        assert!(validate_request(AgentMode::Interactive, AgentMethod::ReadingSet, &bad).is_err());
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
        let Incoming::Response(response) = s.receive(&serde_json::to_vec(&json!({"kind":"response","id":id,
            "ok":true,"value":{"sourceRevision":"actual-byte-snapshot"}})).unwrap()).unwrap() else { panic!() };
        assert_eq!((response.ticket, response.method), (91, ReadMethod::HistoryPage));
        let mut bad = p.clone(); bad["limit"] = json!(201);
        assert!(s.read(ReadMethod::HistoryPage, bad, 92).is_err());
        let mut bad = p; bad["target"]["selectionRevision"] = json!(0);
        assert!(s.read(ReadMethod::HistoryPage, bad, 92).is_err());
        assert!(s.read(ReadMethod::HistoryIndex, Value::Null, 92).is_err());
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
    fn early_ready_and_sequence_gaps_retire() {
        let mut s = Session::new(1).unwrap(); s.hello().unwrap();
        assert!(s.receive(br#"{"kind":"ready","agentEnabled":true}"#).is_err());
        let mut s = ready();
        assert!(s.receive(br#"{"kind":"event","sequence":2,"channel":"pion:agent-state","value":{}}"#).is_err());
    }
}
