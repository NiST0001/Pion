//! Native journal protocol/state. UI revisions and journal CAS revisions stay independent.
use serde_json::{json, Value};
use crate::agent_wire::AgentMethod;
use crate::agent_wire::SAFE_INTEGER as SAFE;
use crate::native_paths::is_absolute;
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DraftKey { pub cwd: String, pub session_path: Option<String>, pub session_id: Option<String>, pub local_draft_id: Option<String> }
impl DraftKey {
    pub fn parse(v: &Value) -> Option<Self> {
        let o = v.as_object()?;
        if o.len() != 4 || !["cwd", "sessionPath", "sessionId", "localDraftId"].iter().all(|k| o.contains_key(*k)) { return None; }
        let cwd = v["cwd"].as_str()?.to_owned();
        let nullable = |k: &str| if v[k].is_null() { Some(None) } else { v[k].as_str().filter(|s| !s.is_empty()).map(|s| Some(s.to_owned())) };
        let key = Self { cwd, session_path: nullable("sessionPath")?, session_id: nullable("sessionId")?, local_draft_id: nullable("localDraftId")? };
        if !is_absolute(&key.cwd) { return None; }
        match &key.session_path {
            Some(p) if is_absolute(p) && key.session_id.is_some() && key.local_draft_id.is_none() => Some(key),
            None if key.session_id.is_none() && key.local_draft_id.as_deref().is_some_and(uuid_v4) => Some(key), _ => None,
        }
    }
    pub fn wire(&self) -> Value { json!({"cwd":self.cwd,"sessionPath":self.session_path,"sessionId":self.session_id,"localDraftId":self.local_draft_id}) }
}
pub use crate::agent_wire::uuid_v4;
/// Set the UUID v4 version and variant bits on the platform's 128 random bits.
pub fn new_local_id() -> Option<String> {
    let hex = crate::clipboard_transfer::nonce().ok()?;
    let variant = (u16::from_str_radix(&hex[16..20], 16).ok()? & 0x3fff) | 0x8000;
    Some(format!("{}-{}-4{}-{variant:04x}-{}", &hex[..8], &hex[8..12], &hex[13..16], &hex[20..]))
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Content { pub revision: u64, pub text: String, pub attachments: Vec<String>, pub references: Vec<String> }
impl Content { pub fn empty(&self) -> bool { self.text.is_empty() && self.attachments.is_empty() && self.references.is_empty() } }
#[derive(Clone, Debug)]
pub struct Flight { pub ticket: u64, pub epoch: u64, pub selection: u64, pub method: AgentMethod, pub key: DraftKey, pub target: Value, pub expected_revision: u64, pub captured: Content }
#[derive(Default)]
pub struct Persistence {
    pub key: Option<DraftKey>, pub revision: u64, pub loaded: bool, pub saved: Option<Content>,
    pub flight: Option<Flight>, pub failed: bool, pub clear: Option<(DraftKey, u64)>,
    /// Save authority belongs to the loaded source, independently of visible selection.
    pub loaded_target: Option<Value>, pub bind_target: Option<Value>, pub needs_bind: bool, pub uncertain: Option<Flight>,
}
/// Frozen UI authority is independent of child-session readonly projection.
/// The retained proof is rechecked against real journal state at window removal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloseSnapshot {
    key: Option<DraftKey>, cas: u64, target: Option<Value>, content: Content,
    epoch: u64, selection: u64,
}
#[derive(Default)]
pub struct CloseFreeze { proof: Option<CloseSnapshot> }
impl CloseFreeze {
    pub fn frozen(&self) -> bool { self.proof.is_some() }
    pub fn readonly(&self, child_readonly: bool) -> bool { self.frozen() || child_readonly }
    pub fn try_freeze(&mut self, snapshot: Option<CloseSnapshot>, composing: bool, pending: bool) -> bool {
        if composing || pending { return false; }
        let Some(snapshot) = snapshot else { return false; };
        if let Some(proof) = &self.proof { return proof == &snapshot; }
        self.proof = Some(snapshot); true
    }
    pub fn matches(&self, snapshot: Option<CloseSnapshot>) -> bool { self.proof.as_ref().is_some_and(|proof| Some(proof) == snapshot.as_ref()) }
}
impl Persistence {
    /// Actual owner drain ends the RPC lane, while an unacknowledged journal
    /// write keeps its original captured evidence and blocks the close proof.
    pub fn owner_closed(&mut self, epoch: u64) {
        if !self.flight.as_ref().is_some_and(|f| f.epoch == epoch) { return; }
        let flight = self.flight.take().unwrap();
        if matches!(flight.method, AgentMethod::DraftsSave | AgentMethod::DraftsClear) { self.uncertain = Some(flight); }
        self.failed = true;
    }
    pub fn dirty(&self, content: &Content) -> bool { self.saved.as_ref() != Some(content) }
    /// Host bind has already compared any uncertain publication's private bytes.
    /// Unrelated store changes still require an explicit recovery decision.
    pub fn can_bind(&self, revision: u64, present: bool) -> bool {
        self.uncertain.as_ref().map_or(revision == self.revision, |old|
            revision == old.expected_revision || (old.expected_revision.checked_add(1) == Some(revision)
                && present == (old.method == AgentMethod::DraftsSave)))
    }
    pub fn drained(&self, content: &Content) -> bool { self.flight.is_none() && self.clear.is_none() && self.loaded && !self.failed && !self.needs_bind && self.uncertain.is_none() && !self.dirty(content) }
    pub fn drained_or_untouched(&self, content: &Content) -> bool {
        self.drained(content) || (!self.loaded && self.saved.is_none() && self.flight.is_none()
            && self.clear.is_none() && !self.failed && !self.needs_bind && self.uncertain.is_none() && content.empty())
    }
    pub fn close_snapshot(&self, content: Content, epoch: u64, selection: u64) -> Option<CloseSnapshot> {
        if !self.drained_or_untouched(&content) || epoch == 0 || selection == 0 { return None; }
        // Loaded state must retain the actual key and original save authority.
        if self.loaded && (self.key.is_none() || self.loaded_target.is_none()) { return None; }
        Some(CloseSnapshot { key: self.key.clone(), cas: self.revision, target: self.loaded_target.clone(), content, epoch, selection })
    }
}
pub fn list_cursor(s: &str) -> bool { s.strip_prefix("draft-list-").is_some_and(uuid_v4) }
/// Validate the complete page before merging any rows. Catalog metadata grants
/// display identity only; loading still reads the latest Store source/CAS.
#[derive(Default)]
pub struct ListPages { cursors: std::collections::BTreeSet<String>, keys: std::collections::BTreeSet<String> }
impl ListPages {
    pub fn accept(&mut self, v: &Value) -> Option<(Vec<DraftKey>, Option<String>)> {
        let o = v.as_object()?;
        if o.len() != 2 || !o.contains_key("drafts") || !o.contains_key("nextCursor") { return None; }
        let next = if v["nextCursor"].is_null() { None } else {
            let s = v["nextCursor"].as_str()?;
            if !list_cursor(s) || self.cursors.contains(s) { return None; }
            Some(s.to_owned())
        };
        let rows = v["drafts"].as_array()?;
        if rows.is_empty() && next.is_some() { return None; }
        let mut admitted = Vec::new(); let mut keys = std::collections::BTreeSet::new();
        for row in rows {
            let o = row.as_object()?;
            if o.len() != 3 || !["key", "revision", "present"].iter().all(|k| o.contains_key(*k))
                || row["present"] != true || !row["revision"].as_u64().is_some_and(|n| n <= SAFE) { return None; }
            let key = DraftKey::parse(&row["key"])?;
            let id = key.wire().to_string();
            if self.keys.contains(&id) || !keys.insert(id) { return None; }
            admitted.push(key);
        }
        self.keys.extend(keys);
        if let Some(s) = &next { self.cursors.insert(s.clone()); }
        Some((admitted, next))
    }
}
pub fn valid_params(method: AgentMethod, p: &Value) -> bool {
    if method == AgentMethod::DraftsList { return p.is_null() || p.as_object().is_some_and(|o|
        o.len() == 1 && p["cursor"].as_str().is_some_and(list_cursor)); }
    if method == AgentMethod::DraftsDiscardLocal {
        return p.as_object().is_some_and(|o| o.len() == 2)
            && DraftKey::parse(&p["key"]).is_some_and(|key| key.local_draft_id.is_some())
            && p["expectedRevision"].as_u64().is_some_and(|n| n <= SAFE);
    }
    let fields: &[&str] = match method { AgentMethod::DraftsLoad | AgentMethod::DraftsBind => &["key", "target"], AgentMethod::DraftsClear => &["key", "target", "expectedRevision"], AgentMethod::DraftsSave => &["key", "target", "expectedRevision", "text", "attachmentIds", "referenceIds"], _ => return false };
    if !p.as_object().is_some_and(|o| o.len() == fields.len() && fields.iter().all(|f| o.contains_key(*f))) { return false; }
    let Some(key) = DraftKey::parse(&p["key"]) else { return false; };
    let t = &p["target"];
    if !t.as_object().is_some_and(|o| o.len() == 4 && ["cwd", "sessionPath", "sessionId", "selectionRevision"].iter().all(|k| o.contains_key(*k)))
        || t["cwd"] != key.cwd || !t["selectionRevision"].as_u64().is_some_and(|n| n > 0 && n <= SAFE) { return false; }
    let target_identity_valid = (t["sessionPath"].is_null() && t["sessionId"].is_null())
        || (t["sessionPath"].as_str().is_some_and(is_absolute)
            && t["sessionId"].as_str().is_some_and(|s| !s.is_empty()));
    if !target_identity_valid || (method != AgentMethod::DraftsClear
        && (t["sessionPath"] != json!(key.session_path) || t["sessionId"] != json!(key.session_id))) { return false; }
    if !matches!(method, AgentMethod::DraftsLoad | AgentMethod::DraftsBind) && !p["expectedRevision"].as_u64().is_some_and(|n| n <= SAFE) { return false; }
    let ids = |k: &str, prefix: &str| crate::agent_wire::opaque_ids(&p[k], prefix);
    method != AgentMethod::DraftsSave || (p["text"].is_string() && ids("attachmentIds", "attachment-") && ids("referenceIds", "reference-"))
}
#[cfg(test)] mod tests {
    use super::*;
    const CWD: &str = if cfg!(windows) { r"C:\项目" } else { "/x" };
    const SESSION: &str = if cfg!(windows) { r"\\server\share\a.jsonl" } else { "/x/a.jsonl" };

    #[test] fn saved_drafts_keep_native_paths_and_reject_relative_identity() {
        let mut p = json!({"key":{"cwd":CWD,"sessionPath":SESSION,"sessionId":"a","localDraftId":null},
            "target":{"cwd":CWD,"sessionPath":SESSION,"sessionId":"a","selectionRevision":1},
            "expectedRevision":0,"text":"draft","attachmentIds":[],"referenceIds":[]});
        assert!(valid_params(AgentMethod::DraftsSave, &p));
        assert_eq!(DraftKey::parse(&p["key"]).unwrap().wire(), p["key"]);
        for path in ["relative.jsonl", "C:relative.jsonl", "a\0b"] {
            p["key"]["sessionPath"] = json!(path);
            p["target"]["sessionPath"] = json!(path);
            assert!(!valid_params(AgentMethod::DraftsSave, &p));
        }
    }
    #[test] fn draft_text_has_no_independent_character_cap() {
        let mut p = json!({"key":{"cwd":CWD,"sessionPath":null,"sessionId":null,
            "localDraftId":"d80d353f-08d4-44f4-9c17-06f376b33c45"},
            "target":{"cwd":CWD,"sessionPath":null,"sessionId":null,"selectionRevision":1},
            "expectedRevision":0,"text":"界".repeat(17_000),"attachmentIds":[],"referenceIds":[]});
        assert!(valid_params(AgentMethod::DraftsSave, &p));
        p["text"] = json!("invalid\0text");
        assert!(valid_params(AgentMethod::DraftsSave, &p));
    }
    #[test] fn consumers_final_drafts_keep_actual_ids_paths_and_cas() {
        let path = format!("{CWD}{}", "x".repeat(5000));
        let mut p = json!({"key":{"cwd":path,"sessionPath":null,"sessionId":null,
            "localDraftId":"d80d353f-08d4-44f4-9c17-06f376b33c45"},
            "target":{"cwd":path,"sessionPath":null,"sessionId":null,"selectionRevision":1},
            "expectedRevision":0,"text":"body\0text","attachmentIds":[],"referenceIds":[]});
        p["attachmentIds"] = json!((0..40).map(|n| format!("attachment-{n:08x}-08d4-44f4-9c17-06f376b33c45")).collect::<Vec<_>>());
        assert!(valid_params(AgentMethod::DraftsSave, &p));
        p["attachmentIds"][1] = p["attachmentIds"][0].clone();
        assert!(!valid_params(AgentMethod::DraftsSave, &p));
        p["attachmentIds"] = json!([]);
        p["expectedRevision"] = json!(SAFE + 1);
        assert!(!valid_params(AgentMethod::DraftsSave, &p));
        p["expectedRevision"] = json!(0);
        p["key"]["cwd"] = json!(format!("{CWD}\0y"));
        p["target"]["cwd"] = p["key"]["cwd"].clone();
        assert!(!valid_params(AgentMethod::DraftsSave, &p));
    }
    #[test] fn list_pages_are_strict_transactional_and_reject_cursor_loops() {
        let cursor = "draft-list-d80d353f-08d4-44f4-9c17-06f376b33c45";
        assert!(valid_params(AgentMethod::DraftsList, &json!({"cursor":cursor})));
        assert!(!valid_params(AgentMethod::DraftsList, &json!({"cursor":cursor,"offset":1})));
        assert!(!valid_params(AgentMethod::DraftsList, &json!({"cursor":null})));
        let row = json!({"key":{"cwd":CWD,"sessionPath":null,"sessionId":null,
            "localDraftId":"d80d353f-08d4-44f4-9c17-06f376b33c45"},"revision":2,"present":true});
        let mut pages = ListPages::default();
        assert!(pages.accept(&json!({"drafts":[row.clone(),{}],"nextCursor":cursor})).is_none());
        assert!(pages.accept(&json!({"drafts":[row.clone()],"nextCursor":cursor})).is_some());
        assert!(pages.accept(&json!({"drafts":[],"nextCursor":cursor})).is_none());
        assert!(pages.accept(&json!({"drafts":[row],"nextCursor":null})).is_none());
        assert!(pages.accept(&json!({"drafts":[],"nextCursor":null})).is_some());
    }
    #[test] fn journal_cas_is_independent_of_input_revision() {
        let c = Content { revision: 90, text: "draft".into(), attachments: vec![], references: vec![] };
        let mut p = Persistence::default(); p.loaded = true; p.revision = 3; p.saved = Some(c.clone());
        assert!(p.drained(&c)); let mut newer = c.clone(); newer.revision += 1; assert!(!p.drained(&newer));
        p.failed = true; assert!(!p.drained(&c));
    }
    #[test] fn private_ids_and_exact_target_are_required_by_journal_wire() {
        let key = json!({"cwd":CWD,"sessionPath":null,"sessionId":null,"localDraftId":"d80d353f-08d4-44f4-9c17-06f376b33c45"});
        let mut p = json!({"key":key,"target":{"cwd":CWD,"sessionPath":null,"sessionId":null,"selectionRevision":4},
            "expectedRevision":7,"text":"draft","attachmentIds":["attachment-d80d353f-08d4-44f4-9c17-06f376b33c45"],"referenceIds":[]});
        assert!(valid_params(AgentMethod::DraftsSave, &p));
        assert!(crate::agent_wire::validate_request(crate::agent_wire::AgentMode::ReadOnly, AgentMethod::DraftsSave, &p).is_err());
        p["target"]["cwd"] = json!("/other"); assert!(!valid_params(AgentMethod::DraftsSave, &p));
        p["target"]["cwd"] = json!(CWD); p["attachmentIds"][0] = json!("d80d353f-08d4-44f4-9c17-06f376b33c45");
        assert!(!valid_params(AgentMethod::DraftsSave, &p));
        assert!(valid_params(AgentMethod::DraftsList, &Value::Null));
        assert!(!valid_params(AgentMethod::DraftsList, &json!({})));
    }
    #[test] fn clear_retains_original_key_but_uses_adopted_target_only_in_same_cwd() {
        let key = json!({"cwd":CWD,"sessionPath":null,"sessionId":null,"localDraftId":"d80d353f-08d4-44f4-9c17-06f376b33c45"});
        let mut p = json!({"key":key,"target":{"cwd":CWD,"sessionPath":SESSION,"sessionId":"actual","selectionRevision":8},"expectedRevision":3});
        assert!(valid_params(AgentMethod::DraftsClear, &p));
        let load = json!({"key":p["key"],"target":p["target"]});
        assert!(!valid_params(AgentMethod::DraftsLoad, &load));
        let save = json!({"key":p["key"],"target":p["target"],"expectedRevision":3,"text":"draft","attachmentIds":[],"referenceIds":[]});
        assert!(!valid_params(AgentMethod::DraftsSave, &save));
        p["target"]["cwd"] = json!("/other"); assert!(!valid_params(AgentMethod::DraftsClear, &p));
        p["target"]["cwd"] = json!(CWD); p["target"]["sessionId"] = Value::Null;
        assert!(!valid_params(AgentMethod::DraftsClear, &p));
    }
    #[test] fn fresh_bind_is_metadata_only_and_keeps_hidden_loaded_source() {
        let key = json!({"cwd":CWD,"sessionPath":SESSION,"sessionId":"a","localDraftId":null});
        let old = json!({"cwd":CWD,"sessionPath":SESSION,"sessionId":"a","selectionRevision":1});
        let mut fresh = old.clone(); fresh["selectionRevision"] = json!(3);
        let bind = json!({"key":key,"target":fresh});
        assert!(valid_params(AgentMethod::DraftsBind, &bind));
        let mut with_receipt = bind.clone(); with_receipt["oldTarget"] = old.clone();
        assert!(!valid_params(AgentMethod::DraftsBind, &with_receipt));
        let c = Content { revision: 1, text: "owned IME/text".into(), attachments: vec![], references: vec![] };
        let mut p = Persistence::default(); p.loaded = true; p.loaded_target = Some(old.clone()); p.saved = Some(c.clone());
        assert!(p.drained(&c)); p.needs_bind = true; assert!(!p.drained(&c));
        assert_eq!(p.loaded_target, Some(old)); // UI selection is separate from save authority.
        assert!(p.can_bind(0, false)); assert!(!p.can_bind(1, true));
    }
    #[test] fn uncertain_write_requires_bound_cas_and_preserves_captured_content() {
        let key = DraftKey::parse(&json!({"cwd":CWD,"sessionPath":SESSION,"sessionId":"a","localDraftId":null})).unwrap();
        let c = Content { revision: 7, text: "captured".into(), attachments: vec!["owned-id".into()], references: vec![] };
        let mut p = Persistence::default(); p.revision = 4;
        p.uncertain = Some(Flight { ticket: 1, epoch: 1, selection: 1, method: AgentMethod::DraftsSave,
            key, target: Value::Null, expected_revision: 4, captured: c.clone() });
        assert!(p.can_bind(4, false)); // Serial Store read confirms no publication.
        assert!(p.can_bind(5, true)); // Host verified exact private attempted bytes.
        assert!(!p.can_bind(5, false)); assert!(!p.can_bind(6, true));
        assert_eq!(p.uncertain.as_ref().unwrap().captured, c);
    }
    fn saved_with_metadata() -> (Persistence, Content) {
        let key = DraftKey::parse(&json!({"cwd":CWD,"sessionPath":SESSION,"sessionId":"a","localDraftId":null})).unwrap();
        let target = json!({"cwd":CWD,"sessionPath":SESSION,"sessionId":"a","selectionRevision":3});
        let c = Content { revision: 9, text: "draft".into(), attachments: vec!["jpeg-metadata".into()], references: vec!["reference-metadata".into()] };
        let mut p = Persistence::default(); p.loaded = true; p.revision = 4; p.key = Some(key);
        p.loaded_target = Some(target); p.saved = Some(c.clone()); (p, c)
    }
    #[test] fn close_freeze_requires_current_saved_key_cas_selection_and_final_ime_tail() {
        let (mut p, c) = saved_with_metadata(); let mut close = CloseFreeze::default();
        assert!(!close.try_freeze(p.close_snapshot(c.clone(), 1, 3), true, false));
        assert!(!close.readonly(false)); // IME may still commit/cancel normally.
        let mut tail = c.clone(); tail.text.push('!'); tail.revision += 1;
        assert!(!close.try_freeze(p.close_snapshot(tail.clone(), 1, 3), false, false));
        assert!(!close.try_freeze(p.close_snapshot(c.clone(), 1, 3), false, true));
        // Real next save acknowledgement, with its new CAS, proves the new tail.
        p.saved = Some(tail.clone()); p.revision += 1;
        assert!(close.try_freeze(p.close_snapshot(tail.clone(), 1, 3), false, false));
        assert!(close.readonly(false)); assert!(close.readonly(true)); // child exit never reopens.
        assert!(close.matches(p.close_snapshot(tail.clone(), 1, 3)));
        assert!(!close.matches(p.close_snapshot(c, 1, 3)));
        assert!(!close.matches(p.close_snapshot(tail.clone(), 2, 3)));
        assert!(!close.matches(p.close_snapshot(tail.clone(), 1, 4)));
        p.revision += 1; assert!(!close.matches(p.close_snapshot(tail.clone(), 1, 3)));
        p.revision -= 1; p.key.as_mut().unwrap().session_id = Some("other".into());
        assert!(!close.matches(p.close_snapshot(tail, 1, 3)));
    }
    #[test] fn close_proof_holds_failed_unknown_clear_and_actual_flight_without_replay() {
        let (mut p, c) = saved_with_metadata();
        let flight = Flight { ticket: 11, epoch: 1, selection: 3, method: AgentMethod::DraftsSave,
            key: p.key.clone().unwrap(), target: p.loaded_target.clone().unwrap(), expected_revision: p.revision, captured: c.clone() };
        p.failed = true; assert!(p.close_snapshot(c.clone(), 1, 3).is_none()); p.failed = false;
        p.flight = Some(flight.clone()); assert!(p.close_snapshot(c.clone(), 1, 3).is_none());
        p.owner_closed(2); assert!(p.flight.is_some());
        p.owner_closed(1); assert!(p.flight.is_none()); assert!(p.failed);
        assert_eq!(p.uncertain.as_ref().unwrap().captured, c);
        assert!(p.close_snapshot(c.clone(), 1, 3).is_none());
        p.uncertain = None; p.failed = false; p.clear = Some((flight.key.clone(), p.revision));
        assert!(p.close_snapshot(c.clone(), 1, 3).is_none());
        p.loaded = false; p.saved = None;
        let empty = Content { revision: 0, text: String::new(), attachments: vec![], references: vec![] };
        assert!(!p.drained_or_untouched(&empty)); // Empty input cannot release a pending clear.
        p.clear = None; p.uncertain = Some(flight.clone());
        assert!(!p.drained_or_untouched(&empty));
    }
    #[test] fn local_identity_requires_real_uuid_and_excludes_session_identity() {
        let id = new_local_id().unwrap();
        assert!(uuid_v4(&id));
        assert_ne!(id, new_local_id().unwrap());
        let mut k = json!({"cwd":CWD,"sessionPath":null,"sessionId":null,"localDraftId":id});
        assert!(DraftKey::parse(&k).is_some()); k["sessionId"] = json!("guessed"); assert!(DraftKey::parse(&k).is_none());
    }
}
