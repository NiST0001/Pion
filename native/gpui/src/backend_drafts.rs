//! App-side journal coordination for exact sessions and UUID local drafts.
//! The parent owns confirmed selection, the shared owner pump, cached editor
//! entities, IME gates, and debounce/flush timing. This module starts no IO itself.
use std::{cell::Cell, collections::BTreeMap, sync::Arc};

use pion_native_dev::{
    agent_wire::{AgentMethod as Method, AgentMode, Response},
    conversation_state::{ConversationTarget, DraftReceipt, SendOutcome, SendReceipt},
    draft_persistence::{Content, DraftKey, Flight, Persistence, uuid_v4, valid_params},
    read_only_owner::{OwnerEvent, ReadOnlyOwner},
};
use serde_json::{Value, json};

use crate::{backend_chat::Selection, draft_media::DraftMedia};

const SAFE: u64 = 9_007_199_254_740_991;
const INVALID: &str = "invalid draft journal receipt";
const INVALID_MEDIA: &str = "invalid draft journal media; original preserved";
const CONFLICT: &str = "draft editor changed; original source locked";
const OCCUPIED: &str = "destination draft journal already exists; both drafts preserved";
const UNKNOWN: &str = "draft journal outcome unknown; original source locked";
const NOT_DISPATCHED: &str = "draft request not dispatched";
const READ_FAILED: &str = "draft journal read rejected";
const SEND_UNKNOWN: &str = "draft Send outcome unknown; original source locked";
const REWIND_UNKNOWN: &str = "session rewind outcome unknown; original source locked";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DraftScope { Local, Persisted }

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum SourceId {
    Local(String),
    Persisted(String, String, String),
}

fn local_id(route: &str) -> Option<&str> {
    route.strip_prefix("local-draft:").filter(|id| uuid_v4(id))
}

fn key_for(selection: &Selection) -> Option<DraftKey> {
    let target = &selection.target;
    if selection.route.is_empty() || !target.valid() || !(1..=SAFE).contains(&selection.revision) {
        return None;
    }
    let local_draft_id = if target.session_path.is_none() { Some(local_id(&selection.route)?.to_owned()) } else { None };
    let key = DraftKey { cwd: target.cwd.clone(), session_path: target.session_path.clone(),
        session_id: target.session_id.clone(), local_draft_id };
    DraftKey::parse(&key.wire())
}

fn source_id(s: &Selection) -> Option<SourceId> {
    match (&s.target.session_path, &s.target.session_id) {
        (None, None) => Some(SourceId::Local(local_id(&s.route)?.to_owned())),
        (Some(path), Some(id)) => Some(SourceId::Persisted(s.target.cwd.clone(), path.clone(), id.clone())),
        _ => None,
    }
}

fn text_ok(text: &str) -> bool { !text.contains('\0') && text.encode_utf16().count() <= 12_000 }
fn media_empty(d: &DraftReceipt) -> bool {
    d.attachment_ids.is_empty() && d.reference_ids.is_empty()
}
fn content(d: &DraftReceipt) -> Content {
    Content { revision: d.revision, text: d.text.clone(), attachments: d.attachment_ids.clone(), references: d.reference_ids.clone() }
}
fn receipt(c: Content) -> DraftReceipt {
    DraftReceipt { revision: c.revision, text: c.text, attachment_ids: c.attachments, reference_ids: c.references }
}
fn save_params(params: &mut Value, draft: &Content) {
    params["text"] = json!(draft.text);
    params["attachmentIds"] = json!(draft.attachments);
    params["referenceIds"] = json!(draft.references);
}

struct JournalReply { revision: u64, present: bool, text: String, media: DraftMedia }
fn parse_reply(f: &Flight, value: &Value) -> Result<JournalReply, &'static str> {
    let load = f.method == Method::DraftsLoad;
    let count = if load { 7 } else { 4 };
    if value.as_object().map(|o| o.len()) != Some(count)
        || DraftKey::parse(&value["key"]).as_ref() != Some(&f.key) || value["target"] != f.target {
        return Err(INVALID);
    }
    let revision = value["revision"].as_u64().filter(|r| *r <= SAFE).ok_or(INVALID)?;
    let present = value["present"].as_bool().ok_or(INVALID)?;
    if revision == 0 && present { return Err(INVALID); }
    let (text, media) = match f.method {
        Method::DraftsLoad => {
            let media = DraftMedia::parse(&value["attachments"], &value["references"]).ok_or(INVALID_MEDIA)?;
            let text = value["text"].as_str().filter(|t| text_ok(t)).ok_or(INVALID)?;
            if !present && (!text.is_empty() || !media.is_empty()) { return Err(INVALID); }
            (text.to_owned(), media)
        }
        Method::DraftsBind => (String::new(), DraftMedia::default()),
        Method::DraftsSave | Method::DraftsClear => {
            if f.expected_revision.checked_add(1) != Some(revision) || present != (f.method == Method::DraftsSave) {
                return Err(INVALID);
            }
            (String::new(), DraftMedia::default())
        }
        _ => return Err(INVALID),
    };
    Ok(JournalReply { revision, present, text, media })
}

/// Parent checks the exact cached entity and current complete `captured`
/// receipt (including IME admission) before atomically applying text and media.
/// For ClearEditor clear all sent content using `captured` on the original
/// route's cached entity, even when hidden.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditorUpdate {
    pub selection: Selection,
    pub ticket: u64,
    pub captured: DraftReceipt,
    pub text: String,
    pub media: DraftMedia,
    /// Set only after the first Send's local-key clear is confirmed. After
    /// `adopt_editor` returns true, the parent may freshly select this exact
    /// target if the original route is still selected. Hidden routes stay hidden.
    pub allocated_target: Option<ConversationTarget>,
}

pub enum DraftEvent {
    Restore(EditorUpdate),
    ClearEditor(EditorUpdate),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SendAck { NotOurs, NotSent, ClearPending, Locked }

struct AcceptedClear {
    sent: SendReceipt,
    allocated: Option<ConversationTarget>,
}
impl AcceptedClear {
    fn wire_target(&self, selection: &Selection) -> Value {
        match &self.allocated {
            Some(target) => target.wire(self.sent.selection),
            None => selection.target.wire(selection.revision),
        }
    }
}

// Epoch correlates wire replies; this token distinguishes actual journal owners
// even when a replacement owner starts with the same epoch.
#[derive(Clone)]
struct DiscardOwner(Arc<()>);
impl PartialEq for DiscardOwner {
    fn eq(&self, other: &Self) -> bool { Arc::ptr_eq(&self.0, &other.0) }
}
impl Eq for DiscardOwner {}

struct SaveRejection {
    key: DraftKey,
    cas: u64,
    captured: Content,
}

/// Close-only evidence for an exact unsaved editor; carries private draft text.
#[derive(Clone, PartialEq, Eq)]
pub struct DiscardProof {
    owner: DiscardOwner,
    epoch: u64,
    selection: Selection,
    key: DraftKey,
    cas: u64,
    editor: DraftReceipt,
    saved: Content,
    present: bool,
    loaded_target: Value,
    needs_bind: bool,
    lock_generation: u64,
}

struct StagedDestination {
    editor: DraftReceipt,
    ack: Option<(u64, Value)>,
}

struct RewindDraft {
    ticket: String,
    cas: u64,
    entity: gpui::EntityId,
    editor: DraftReceipt,
    phase: RewindPhase,
    checked: bool,
    rebind_attempt: Option<u64>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RewindPhase { Unknown { available: bool }, Staged(u64) }

impl RewindDraft {
    fn stage(&mut self, revision: u64, journal: &mut Persistence) {
        self.phase = RewindPhase::Staged(revision);
        self.checked = false; // Root must verify again before load and adoption.
        journal.loaded = false;
        journal.loaded_target = None;
        journal.saved = None;
        journal.needs_bind = false;
    }
}

/// One exact vacant editor/journal incarnation, tied to the Workspace flight.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct RewindStatusGuard {
    owner: DiscardOwner,
    view: u64,
    selection: Selection,
    key: DraftKey,
    entity: gpui::EntityId,
    editor: DraftReceipt,
    cas: u64,
    ticket: Option<String>,
    generation: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum RewindStatus { Unresolved, Available, Staged }

struct Source {
    rewind: Option<RewindDraft>,
    staged: Option<StagedDestination>,
    selection: Selection,
    journal: Persistence,
    present: bool,
    editor_update: Option<EditorUpdate>,
    sending: Option<SendReceipt>,
    accepted_clear: Option<AcceptedClear>,
    error: Option<&'static str>,
    lock_generation: Option<u64>,
    rejected_save: Option<SaveRejection>,
}
impl Source {
    fn new(selection: &Selection, key: DraftKey) -> Self {
        Self { rewind: None, staged: None, selection: selection.clone(), journal: Persistence { key: Some(key), ..Persistence::default() },
            present: false, editor_update: None, sending: None, accepted_clear: None, error: None,
            lock_generation: Some(0), rejected_save: None }
    }

    fn outcome_locked(&self) -> bool {
        matches!(self.error, Some(REWIND_UNKNOWN | SEND_UNKNOWN | UNKNOWN | CONFLICT | OCCUPIED)) || self.journal.uncertain.is_some()
    }

    fn close_blocked(&self) -> bool {
        self.close_in_progress() || self.outcome_locked()
    }

    fn close_in_progress(&self) -> bool {
        self.rewind.is_some() || self.staged.is_some() || self.journal.flight.is_some() || self.journal.clear.is_some()
            || self.sending.is_some() || self.accepted_clear.is_some() || self.editor_update.is_some()
    }

    // Send was admitted only after a durable draft receipt. The Send lock is
    // still required for editing, resending and clearing, but need not hold the
    // window when closing leaves the exact saved snapshot and CAS untouched.
    fn unknown_send_preserved(&self, editor: &Content) -> bool {
        let p = &self.journal;
        self.error == Some(SEND_UNKNOWN) && !self.close_in_progress() && p.uncertain.is_none()
            && self.present && p.loaded && !p.needs_bind && p.revision <= SAFE
            && p.key.is_some() && p.key == key_for(&self.selection)
            && p.loaded_target.as_ref() == Some(&self.selection.target.wire(self.selection.revision))
            && !editor.empty() && p.saved.as_ref() == Some(editor)
    }

    fn lock(&mut self, reason: &'static str) {
        self.journal.failed = true;
        // A later admission failure must never replace an unknown outcome.
        if !matches!(self.error, Some(REWIND_UNKNOWN | SEND_UNKNOWN | UNKNOWN | CONFLICT | OCCUPIED)) {
            self.error = Some(reason);
        }
        self.lock_generation = self.lock_generation.and_then(|n| n.checked_add(1));
        self.rejected_save = None;
    }

    fn reject_save(&mut self, reason: &'static str, rejection: SaveRejection) {
        self.lock(reason);
        self.rejected_save = Some(rejection);
    }
}

fn rewind_leaf(value: &Value) -> bool {
    value.as_str().is_some_and(|s| !s.trim().is_empty() && !s.contains('\0') && s.encode_utf16().count() <= 200)
}

fn rewind_publication(guard: &RewindStatusGuard, payload: &Value) -> bool {
    let draft = &payload["draft"];
    guard.ticket.as_deref().is_some_and(|ticket| payload["ticket"] == ticket)
        && match payload["phase"].as_str() {
            Some("accepted") => payload.as_object().is_some_and(|o| o.len() == 4) && rewind_leaf(&payload["leafId"]),
            Some("recovered") => payload.as_object().is_some_and(|o| o.len() == 3),
            _ => false,
        }
        && draft.as_object().is_some_and(|o| o.len() == 3)
        && draft["key"] == guard.key.wire() && draft["present"] == true
        && draft["revision"].as_u64() == guard.cas.checked_add(1)
}

struct Pending { source: SourceId, selection: Selection, view: u64 }

/// One instance per actual interactive owner. A single RPC lane spans routes;
/// owner faults retire admission immediately but the in-flight RPC is held until
/// an exact response/rejection or actual owner Closed. Unknown writes lock their
/// source. Only source-bound rewind evidence permits explicit recovery; no
/// uncertain Send or journal write is replayed.
pub struct BackendDrafts {
    discard_owner: DiscardOwner,
    epoch: u64,
    stopped: bool,
    view: u64,
    visible: Option<Selection>,
    latest: Option<Selection>,
    sources: BTreeMap<SourceId, Source>,
    pending: Option<Pending>,
}

impl BackendDrafts {
    pub fn new(epoch: u64) -> Self {
        Self { discard_owner: DiscardOwner(Arc::new(())), epoch,
            stopped: !(1..=SAFE).contains(&epoch), view: 0, visible: None, latest: None,
            sources: BTreeMap::new(), pending: None }
    }

    fn source(&self, s: &Selection) -> Option<&Source> {
        self.sources.get(&source_id(s)?).filter(|a| &a.selection == s)
    }

    /// Exact same-key absence, including a known absent tombstone CAS. An
    /// existing empty record, dirty editor, or unverified slot grants nothing.
    pub(crate) fn rewind_vacancy(&self, s: &Selection, editor: &DraftReceipt) -> Option<u64> {
        if self.stopped || self.pending.is_some() || self.visible.as_ref() != Some(s)
            || Self::scope(s) != Some(DraftScope::Persisted) || self.original_local(s).is_some()
            || !(1..=SAFE).contains(&editor.revision) || !editor.text.is_empty() || !media_empty(editor) { return None; }
        let a = self.source(s)?;
        let p = &a.journal;
        (!a.present && a.rewind.is_none() && a.staged.is_none() && a.error.is_none()
            && a.sending.is_none() && a.accepted_clear.is_none() && a.editor_update.is_none()
            && p.key == key_for(s) && p.loaded_target.as_ref() == Some(&s.target.wire(s.revision))
            && p.drained(&content(editor)) && p.revision < SAFE).then_some(p.revision)
    }

    pub(crate) fn rewind_frozen(&self, s: &Selection) -> bool {
        source_id(s).and_then(|id| self.sources.get(&id))
            .is_some_and(|a| a.selection.route == s.route && a.rewind.is_some())
    }

    /// Supply Root's exact cached input entity and full live receipt, with no
    /// IME preedit or deferred draft/media work. None withholds authority.
    pub(crate) fn rewind_status_guard(&self, s: &Selection, entity: Option<gpui::EntityId>, editor: Option<&DraftReceipt>) -> Option<RewindStatusGuard> {
        let entity = entity?;
        let editor = editor?;
        let a = self.source(s)?;
        let p = &a.journal;
        let key = key_for(s)?;
        let (cas, ticket) = match &a.rewind {
            None => (self.rewind_vacancy(s, editor)?, None),
            Some(r) if matches!(r.phase, RewindPhase::Unknown { .. }) => {
                if self.stopped || self.visible.as_ref() != Some(s) || self.pending.is_some()
                    || a.error != Some(REWIND_UNKNOWN) || a.present || a.staged.is_some()
                    || a.editor_update.is_some() || a.sending.is_some() || a.accepted_clear.is_some()
                    || p.uncertain.is_some() || p.flight.is_some() || p.clear.is_some() || !p.loaded
                    || p.saved.as_ref() != Some(&content(editor)) || p.key.as_ref() != Some(&key)
                    || p.revision != r.cas || r.entity != entity || &r.editor != editor { return None; }
                (r.cas, Some(r.ticket.clone()))
            }
            _ => return None,
        };
        Some(RewindStatusGuard { owner: self.discard_owner.clone(), view: self.view, selection: s.clone(),
            key, entity, editor: editor.clone(), cas, ticket, generation: a.lock_generation? })
    }

    /// `payload` is from Workspace's exact status flight (owner, ticket,
    /// method, operation and target checked there). Historical terminal facts
    /// on a fresh vacant source are not evidence of this source's transaction.
    pub(crate) fn finish_rewind_status(&mut self, guard: &RewindStatusGuard, payload: Option<&Value>,
        entity: Option<gpui::EntityId>, editor: Option<&DraftReceipt>) -> RewindStatus
    {
        if self.rewind_status_guard(&guard.selection, entity, editor).as_ref() != Some(guard) { return RewindStatus::Unresolved; }
        let a = self.sources.get_mut(&source_id(&guard.selection).unwrap()).unwrap();
        if payload.is_some_and(|p| rewind_publication(guard, p)) {
            return Self::stage_rewind_publication(a, guard);
        }
        if let Some(r) = &mut a.rewind { r.phase = RewindPhase::Unknown { available: false }; }
        // One status may authorize one new confirmation. Old confirmations
        // never survive a newer status, even on the same visible source.
        if a.rewind.is_some() { a.lock(REWIND_UNKNOWN); }
        let Some(p) = payload else { return RewindStatus::Unresolved; };
        let ticket = p["ticket"].as_str().filter(|t| uuid_v4(t));
        let Some(ticket) = ticket.filter(|t| guard.ticket.as_deref().is_none_or(|old| old == *t)) else { return RewindStatus::Unresolved; };
        let available = p["recoveryAvailable"] == true;
        if p["phase"] != "unknown" || !p.as_object().is_some_and(|o|
            (!o.contains_key("recoveryAvailable") || available)
                && (!o.contains_key("leafId") || rewind_leaf(&p["leafId"]))
                && o.len() == 2 + available as usize + o.contains_key("leafId") as usize) {
            return RewindStatus::Unresolved;
        }
        if let Some(r) = &mut a.rewind {
            r.phase = RewindPhase::Unknown { available };
        } else {
            a.rewind = Some(RewindDraft { ticket: ticket.to_owned(), cas: guard.cas,
                entity: guard.entity, editor: guard.editor.clone(), phase: RewindPhase::Unknown { available },
                checked: false, rebind_attempt: None });
            a.lock(REWIND_UNKNOWN);
        }
        if available { RewindStatus::Available } else { RewindStatus::Unresolved }
    }

    /// Call only after explicit confirmation of this guard, immediately before
    /// dispatch. Workspace keeps its real recover flight and selection hold.
    pub(crate) fn rewind_recovery_args(&self, guard: &RewindStatusGuard, entity: Option<gpui::EntityId>,
        editor: Option<&DraftReceipt>) -> Option<Value>
    {
        if self.rewind_status_guard(&guard.selection, entity, editor).as_ref() != Some(guard) { return None; }
        let a = self.source(&guard.selection)?;
        if a.rewind.as_ref()?.phase != (RewindPhase::Unknown { available: true }) || a.journal.needs_bind
            || a.journal.loaded_target.as_ref() != Some(&guard.selection.target.wire(guard.selection.revision)) { return None; }
        Some(json!({"ticket":guard.ticket.as_ref()?,"expectedDraftRevision":guard.cas,"confirmed":true}))
    }

    pub(crate) fn finish_rewind_recovery(&mut self, guard: &RewindStatusGuard, payload: Option<&Value>,
        entity: Option<gpui::EntityId>, editor: Option<&DraftReceipt>) -> RewindStatus
    {
        if self.rewind_recovery_args(guard, Some(guard.entity), Some(&guard.editor)).is_none() {
            return RewindStatus::Unresolved;
        }
        let a = self.sources.get_mut(&source_id(&guard.selection).unwrap()).unwrap();
        if entity == Some(guard.entity) && editor == Some(&guard.editor)
            && payload.is_some_and(|p| p["phase"] == "recovered" && rewind_publication(guard, p)) {
            return Self::stage_rewind_publication(a, guard);
        }
        a.rewind.as_mut().unwrap().phase = RewindPhase::Unknown { available: false };
        a.lock(REWIND_UNKNOWN);
        RewindStatus::Unresolved
    }

    fn stage_rewind_publication(a: &mut Source, guard: &RewindStatusGuard) -> RewindStatus {
        a.rewind.as_mut().unwrap().stage(guard.cas + 1, &mut a.journal);
        a.journal.failed = false;
        a.error = None;
        RewindStatus::Staged
    }

    /// Recheck at each normal load and immediately before editor adoption.
    /// Workspace passes None during IME or deferred editor/media work.
    pub(crate) fn check_rewind_editor(&mut self, s: &Selection, entity: Option<gpui::EntityId>, editor: Option<&DraftReceipt>) {
        let Some(a) = source_id(s).and_then(|id| self.sources.get_mut(&id)).filter(|a| &a.selection == s) else { return; };
        let Some(r) = &mut a.rewind else { return; };
        r.checked = entity == Some(r.entity) && editor == Some(&r.editor);
        if !r.checked && matches!(r.phase, RewindPhase::Staged(_)) {
            a.editor_update = None;
            if entity != Some(r.entity) || editor.is_some_and(|d| d != &r.editor) { a.lock(CONFLICT); }
        }
    }

    /// A copy/fork destination must have neither a cached editor (checked by
    /// Root) nor any journal authority already tracked by this owner.
    pub(crate) fn can_stage_destination(&self, s: &Selection) -> bool {
        !self.stopped && Self::scope(s) == Some(DraftScope::Persisted) && self.original_local(s).is_none()
            && source_id(s).is_some_and(|id| !self.sources.contains_key(&id))
    }

    /// Capture only at the guarded copy/fork staging point, after the exact
    /// host Take and chat selection commit. Even an empty staged slot must
    /// use the destination path, never an ordinary restore before ACK.
    pub(crate) fn stage_destination(&mut self, s: &Selection, editor: DraftReceipt, ack: &Value) -> bool {
        let args = &ack["args"];
        let target = s.target.wire(s.revision);
        let Some(ticket) = ack["intentRevision"].as_u64().filter(|n| (1..=SAFE).contains(n)) else { return false; };
        if !self.can_stage_destination(s) || ack["domain"] != "sessions" || ack["operation"] != "effect.ack"
            || ack["target"] != target || args["target"] != target || args["viewEpoch"] != self.epoch
            || !args["effectId"].as_str().is_some_and(|id| !id.is_empty()) || args["appliedReceipt"] != editor.revision
            || !(1..=SAFE).contains(&editor.revision)
            || args["draftRevision"].as_u64() != Some(editor.revision - 1) || !text_ok(&editor.text) { return false; }
        let mut source = Source::new(s, key_for(s).unwrap());
        source.staged = Some(StagedDestination { editor, ack: Some((ticket, json!({
            "domain":"sessions", "operation":"effect.ack", "target":target, "intentRevision":ticket,
            "payload":{"phase":"acknowledged", "target":target, "effectId":args["effectId"], "appliedReceipt":args["appliedReceipt"]}
        }))) });
        self.sources.insert(source_id(s).unwrap(), source);
        true
    }

    /// The caller has settled this actual ACK flight; pass None for rejection
    /// or retired display. ACK is one-shot and grants only a guarded bind.
    pub(crate) fn finish_destination_ack(&mut self, s: &Selection, response: Option<&Response>) -> bool {
        let Some(a) = source_id(s).and_then(|id| self.sources.get_mut(&id)).filter(|a| &a.selection == s) else { return false; };
        let Some((ticket, expected)) = a.staged.as_mut().and_then(|stage| stage.ack.take()) else { return false; };
        if !self.stopped && !a.journal.failed && response.is_some_and(|r| r.connection_epoch == self.epoch
            && r.ticket == ticket && r.method == Method::BusinessRequest && r.result.as_ref() == Ok(&expected)) { return true; }
        a.lock(CONFLICT);
        false
    }

    /// Classifies eligibility, even before load/bind; it grants no authority.
    /// An allocated target on a UUID route is classified as Persisted.
    pub fn scope(s: &Selection) -> Option<DraftScope> {
        Some(if key_for(s)?.local_draft_id.is_some() { DraftScope::Local } else { DraftScope::Persisted })
    }

    fn original_local(&self, s: &Selection) -> Option<&Source> {
        self.sources.get(&SourceId::Local(local_id(&s.route)?.to_owned()))
            .filter(|a| a.selection.target.cwd == s.target.cwd)
    }

    /// Actual journal RPC, independent of UI visibility. The parent still owns
    /// its Send and final owner-close barriers.
    pub fn is_pending(&self) -> bool { self.pending.is_some() }
    pub fn error(&self, s: &Selection) -> Option<&'static str> {
        self.source(s).or_else(|| self.original_local(s))?.error
    }
    pub fn issue_notice(&self, s: &Selection) -> Option<&'static str> {
        Some(match self.error(s)? {
            NOT_DISPATCHED => "草稿操作未提交 · 原稿已保留",
            READ_FAILED => "草稿读取未成功 · 原稿已保留",
            UNKNOWN => "草稿写入结果待确认 · 原稿已保留",
            SEND_UNKNOWN => "发送结果待确认 · 原稿已保留",
            REWIND_UNKNOWN => "撤销结果待核验 · 原稿已保留",
            CONFLICT => "编辑器已变化 · 草稿未覆盖",
            OCCUPIED => "目标已有草稿记录 · 原稿已保留",
            INVALID_MEDIA => "草稿附件回执无效 · 原稿已保留",
            INVALID => "草稿回执不匹配 · 原稿已保留",
            _ => "草稿读写暂停 · 原稿已保留",
        })
    }

    pub fn close_issue(&self, s: &Selection) -> Option<&'static str> {
        match self.error(s) {
            Some(SEND_UNKNOWN) => Some("发送结果未知，当前编辑与已保存快照的完整匹配尚未确认。请保留编辑，先核对会话历史，避免重复发送"),
            Some(UNKNOWN) => Some("草稿写入结果未知。请保留编辑，勿重复写入或舍弃本次编辑"),
            _ => self.issue_notice(s),
        }
    }

    pub fn can_retry(&self, s: &Selection, editor: &DraftReceipt) -> bool {
        !self.stopped && self.pending.is_none() && self.visible.as_ref() == Some(s)
            && text_ok(&editor.text) && self.source(s).is_some_and(|a|
                matches!(a.error, Some(NOT_DISPATCHED | READ_FAILED)) && a.journal.uncertain.is_none()
                && a.journal.clear.is_none() && a.accepted_clear.is_none() && a.sending.is_none()
                && a.editor_update.is_none() && match (&a.rewind, &a.staged) {
                    (Some(rewind), None) => matches!(rewind.phase, RewindPhase::Staged(_)) && &rewind.editor == editor,
                    (None, Some(stage)) => stage.ack.is_none() && &stage.editor == editor,
                    (None, None) => a.journal.loaded || (editor.text.is_empty() && media_empty(editor)),
                    _ => false,
                })
    }

    /// Reopen just the exact completed journal lane. Workspace's next cycle
    /// rechecks the editor and performs the read or normal CAS save; no Send.
    pub fn retry(&mut self, s: &Selection, editor: &DraftReceipt) -> Result<(), &'static str> {
        if !self.can_retry(s, editor) { return Err("draft retry unavailable"); }
        let a = self.sources.get_mut(&source_id(s).unwrap()).unwrap();
        a.journal.failed = false;
        a.error = None;
        a.rejected_save = None;
        a.lock_generation = a.lock_generation.and_then(|n| n.checked_add(1));
        Ok(())
    }

    pub fn sources(&self) -> Vec<Selection> {
        self.sources.values().map(|source| source.selection.clone()).collect()
    }
    pub fn needs_save(&self, s: &Selection, draft: &DraftReceipt) -> bool {
        self.source(s).is_some_and(|a| a.rewind.is_none() && a.journal.loaded && !a.journal.failed
            && a.journal.dirty(&content(draft)))
    }
    pub fn saved_exact(&self, s: &Selection, draft: &DraftReceipt) -> bool {
        self.source(s).is_some_and(|a| a.present && !a.journal.failed
            && a.journal.saved.as_ref() == Some(&content(draft)))
    }
    /// Include the matching journal even on a stale selection and the UUID
    /// source that can still own an allocated route's cached editor.
    fn close_sources(&self, s: &Selection) -> impl Iterator<Item = &Source> {
        source_id(s).and_then(|id| self.sources.get(&id)).into_iter().chain(self.original_local(s))
    }

    pub fn close_safe(&self, s: &Selection, draft: &DraftReceipt) -> bool {
        if self.pending.is_some() { return false; }
        let current = content(draft);
        // The allocated route can still be owned by its original UUID draft.
        // Never let that receipt stand in for a second journal on the route.
        let source = self.source(s).or_else(|| {
            s.target.session_path.as_ref()?;
            self.original_local(s)
        });
        if let Some(source) = source
            && source.selection.route == s.route && source.unknown_send_preserved(&current)
            && self.close_sources(s).all(|other| std::ptr::eq(other, source))
        {
            return true;
        }
        if self.close_sources(s).any(Source::close_blocked) { return false; }
        if draft.text.is_empty() && media_empty(draft) {
            // A manual clear may supersede saved text or the last media ID.
            return self.close_sources(s).all(|a| a.journal.saved.as_ref().is_none_or(Content::empty));
        }
        self.saved_exact(s, draft)
    }

    /// The parent supplies the live, IME-free receipt of this source's cached
    /// editor, and obtains explicit consent before using the proof for close.
    /// Hidden sources are checked using their own confirmed selections.
    pub fn discard_proof(&self, s: &Selection, editor: &DraftReceipt) -> Option<DiscardProof> {
        if self.pending.is_some() || self.close_sources(s).any(Source::close_blocked)
            || (s.target.session_path.is_some() && self.original_local(s).is_some()) { return None; }
        let a = self.source(s)?;
        let p = &a.journal;
        let key = p.key.as_ref()?;
        let saved = p.saved.as_ref()?;
        let loaded_target = p.loaded_target.as_ref()?;
        if !p.loaded || key_for(s).as_ref() != Some(key) || p.revision > SAFE
            || editor.revision <= saved.revision { return None; }
        let current = content(editor);
        // A failed save leaves its original CAS intact. A subsequent manual
        // clear may be discarded too; it must not overwrite the saved draft.
        // Reselecting the same source retains the cached editor and rejection,
        // but the new selection requires a fresh confirmation/proof.
        let rejected = p.failed && a.rejected_save.as_ref().is_some_and(|r|
            &r.key == key && r.cas == p.revision && (r.captured == current
                || (current.empty() && !saved.empty() && editor.revision > r.captured.revision)));
        let invalid = !current.empty() && (!text_ok(&editor.text) || p.revision == SAFE || {
            let mut params = json!({"key": key.wire(), "target": s.target.wire(s.revision), "expectedRevision": p.revision});
            save_params(&mut params, &current);
            !valid_params(Method::DraftsSave, &params)
        });
        if !rejected && !invalid { return None; }
        Some(DiscardProof { owner: self.discard_owner.clone(), epoch: self.epoch,
            selection: s.clone(), key: key.clone(), cas: p.revision,
            editor: editor.clone(), saved: saved.clone(), present: a.present, loaded_target: loaded_target.clone(),
            needs_bind: p.needs_bind, lock_generation: a.lock_generation? })
    }

    pub fn close_safe_after_discard(&self, s: &Selection, editor: &DraftReceipt, proof: &DiscardProof) -> bool {
        self.discard_proof(s, editor).as_ref() == Some(proof)
    }

    pub fn lock_source(&mut self, s: &Selection, error: &'static str) {
        if let Some(a) = source_id(s).and_then(|id| self.sources.get_mut(&id)).filter(|a| &a.selection == s) {
            // A synchronous save rejection is already recorded by flush.
            if a.error != Some(error) { a.lock(error); }
        }
    }
    pub fn transaction_pending(&self) -> bool {
        self.sources.values().any(|a| a.sending.is_some()
            || (!a.journal.failed && (a.accepted_clear.is_some()
                || a.editor_update.as_ref().is_some_and(|u| u.allocated_target.is_some())))
            || a.journal.flight.as_ref().is_some_and(|f| f.method == Method::DraftsClear))
    }

    /// Parent can hold editing on a first selection until adopt_editor succeeds.
    /// Subsequent bind/save flights need no editor freeze.
    pub fn editor_ready(&self, s: &Selection) -> bool {
        !self.stopped && self.source(s).is_some_and(|a| a.rewind.is_none() && a.staged.is_none() && a.journal.loaded && !a.journal.failed)
    }

    /// Latest confirmed authority for each queued clear, including hidden routes.
    pub fn pending_clears(&self) -> Vec<Selection> {
        self.sources.values().filter(|a| !a.journal.failed && a.journal.clear.is_some())
            .map(|a| a.selection.clone()).collect()
    }

    /// Call only with the parent's latest positive conversation.select; None
    /// retires the display intent on navigation/hide. A different key keeps its
    /// loaded source for hidden saves. On same-key reselect, metadata bind is
    /// required before saving or sending, using the very same cached entity.
    pub fn set_selection(&mut self, selection: Option<&Selection>) -> Result<(), &'static str> {
        if self.stopped { return Err("draft owner retired"); }
        if self.visible.as_ref() == selection { return Ok(()); }
        self.view = self.view.checked_add(1).ok_or("draft view exhausted")?;
        if let Some(old) = self.visible.take() {
            if let Some(source) = source_id(&old).and_then(|id| self.sources.get_mut(&id)) {
                if source.editor_update.is_some() && !source.journal.loaded {
                    source.editor_update = None; // retire a one-shot Restore, not a hidden ClearEditor
                }
            }
        }
        let Some(selection) = selection else { return Ok(()); };
        let key = key_for(selection).ok_or("draft requires a persisted session or UUID local route")?;
        // Allocation can become visible in chat immediately on Send ACK, while
        // its original journal transaction still owns this same editor route.
        if key.local_draft_id.is_none() && self.original_local(selection).is_some() {
            return Err("original local draft still owns editor route");
        }
        if self.latest.as_ref().is_some_and(|old| old.revision >= selection.revision && old != selection) {
            return Err("stale draft selection");
        }
        let id = source_id(selection).unwrap();
        let source = self.sources.entry(id).or_insert_with(|| Source::new(selection, key.clone()));
        if source.selection.route != selection.route || source.journal.key.as_ref() != Some(&key) {
            return Err("draft editor route or key changed");
        }
        if source.selection != *selection {
            if source.staged.is_some() { source.lock(CONFLICT); }
            if let Some(r) = &mut source.rewind {
                r.checked = false;
                if matches!(r.phase, RewindPhase::Unknown { .. }) {
                    r.phase = RewindPhase::Unknown { available: false };
                    r.rebind_attempt = None;
                }
            }
            source.selection = selection.clone();
            source.journal.needs_bind = source.journal.loaded;
        }
        self.visible = Some(selection.clone());
        self.latest = self.visible.clone();
        Ok(())
    }

    /// Pass the current ready, IME-free editor receipt. An unavailable or
    /// nonempty first editor starts no ordinary load. The only initial bind
    /// is for the exact ACKed copy/fork editor, and never restores content.
    pub fn request_source(&mut self, owner: &mut ReadOnlyOwner, tickets: &Cell<u64>,
        s: &Selection, editor: Option<&DraftReceipt>) -> Result<Option<u64>, &'static str>
    {
        let owned = self.owns_transport(owner);
        self.request_source_via(tickets, s, editor, |method, params, ticket| {
            if !owned { return Err("draft requires its interactive owner"); }
            owner.request(method, params, ticket)
        })
    }

    fn request_source_via(&mut self, tickets: &Cell<u64>, s: &Selection, editor: Option<&DraftReceipt>,
        dispatch: impl FnOnce(Method, Value, u64) -> Result<(), &'static str>) -> Result<Option<u64>, &'static str>
    {
        if self.pending.is_some() || self.visible.as_ref() != Some(s) { return Ok(None); }
        let Some(a) = self.source(s) else { return Ok(None); };
        let p = &a.journal;
        if a.sending.is_some() || p.clear.is_some() || a.editor_update.is_some() { return Ok(None); }
        let Some(editor) = editor else { return Ok(None); };
        let method = if let Some(rewind) = &a.rewind {
            if !rewind.checked || editor != &rewind.editor { return Ok(None); }
            match rewind.phase {
                RewindPhase::Staged(_) if !p.failed => Method::DraftsLoad,
                // Refresh only the host lease after a same-key reselect.
                RewindPhase::Unknown { .. } if p.needs_bind && rewind.rebind_attempt != Some(self.view) => Method::DraftsBind,
                _ => return Ok(None),
            }
        } else if p.failed { return Ok(None); }
        else if let Some(stage) = &a.staged {
            if stage.ack.is_some() { return Ok(None); }
            if editor != &stage.editor { return Err(CONFLICT); }
            if p.loaded { return Ok(None); }
            Method::DraftsBind
        } else if !text_ok(&editor.text) { return Ok(None); }
        else if p.loaded {
            if !p.needs_bind { return Ok(None); }
            Method::DraftsBind
        } else {
            if !editor.text.is_empty() || !media_empty(editor) { return Ok(None); }
            Method::DraftsLoad
        };
        if method == Method::DraftsBind {
            if let Some(rewind) = self.sources.get_mut(&source_id(s).unwrap()).unwrap().rewind.as_mut() {
                rewind.rebind_attempt = Some(self.view);
            }
        }
        self.submit_via(tickets, s, method, s.target.wire(s.revision), content(editor), dispatch).map(Some)
    }

    /// Parent owns debounce: present the *live* receipt of this exact cached
    /// entity at timeout/flush, never a retired snapshot. Use only for user
    /// edits, and call before nav/quit when possible. Hidden flush uses the old
    /// Selection for that source until a newer same-key select is confirmed.
    pub fn flush(&mut self, owner: &mut ReadOnlyOwner, tickets: &Cell<u64>, s: &Selection,
        editor: &DraftReceipt) -> Result<Option<u64>, &'static str>
    {
        let owned = self.owns_transport(owner);
        self.flush_via(tickets, s, editor, owned, |method, params, ticket| owner.request(method, params, ticket))
    }

    fn flush_via(&mut self, tickets: &Cell<u64>, s: &Selection, editor: &DraftReceipt, owned: bool,
        dispatch: impl FnOnce(Method, Value, u64) -> Result<(), &'static str>) -> Result<Option<u64>, &'static str>
    {
        if self.pending.is_some() { return Ok(None); }
        let Some(a) = self.source(s) else { return Ok(None); };
        let p = &a.journal;
        if a.rewind.is_some() || !p.loaded || p.failed || p.needs_bind || p.clear.is_some() || a.sending.is_some()
            || a.editor_update.is_some() || p.saved.as_ref().is_none_or(|base| editor.revision <= base.revision) {
            return Ok(None);
        }
        if a.staged.as_ref().is_some_and(|stage| &stage.editor != editor) { return Err(CONFLICT); }
        if !text_ok(&editor.text) { return Ok(None); }
        let target = p.loaded_target.clone().ok_or("missing loaded draft authority")?;
        let captured = content(editor);
        let rejection = SaveRejection { key: p.key.clone().ok_or("missing draft key")?,
            cas: p.revision, captured: captured.clone() };
        if !owned { return Err("draft requires its interactive owner"); }
        let result = self.submit_via(tickets, s, Method::DraftsSave, target, captured, dispatch);
        // A synchronous submit error precedes owner command admission.
        if let Err(reason) = result {
            self.sources.get_mut(&source_id(s).unwrap()).unwrap().reject_save(reason, rejection);
        }
        result.map(Some)
    }

    pub fn can_send(&self, s: &Selection, draft: &DraftReceipt) -> bool {
        !self.stopped && self.pending.is_none() && self.visible.as_ref() == Some(s)
            && text_ok(&draft.text) && (!draft.text.trim().is_empty() || !media_empty(draft)) && self.source(s).is_some_and(|a| {
                a.rewind.is_none() && a.staged.is_none() && a.editor_update.is_none() && a.sending.is_none() && a.present
                    && a.journal.loaded_target.as_ref() == Some(&s.target.wire(s.revision))
                    && a.journal.drained(&content(draft))
            })
    }

    /// Gate plus synchronous dispatch, so no persistence operation can slip
    /// between admission and protection of the actual chat ticket. `dispatch`
    /// invokes normal chat Send with its additional idle/trust/mode gates.
    /// A dirty editor must first save; no automatic Send after that save.
    pub fn send(&mut self, s: &Selection, draft: &DraftReceipt,
        dispatch: impl FnOnce() -> Result<u64, &'static str>) -> Result<u64, &'static str>
    {
        if !self.can_send(s, draft) { return Err("draft not ready to send"); }
        let ticket = dispatch()?;
        let a = self.sources.get_mut(&source_id(s).unwrap()).unwrap();
        a.sending = Some(SendReceipt { ticket, epoch: self.epoch, selection: s.revision,
            target: s.target.clone(), draft: draft.clone() });
        Ok(ticket)
    }

    /// Forward the chat SendFinished original route/receipt/outcome. `editor`
    /// is the *original* cached entity's live, IME-free draft, even when hidden.
    /// Acceptance may clear only that unchanged original. A local first Send
    /// also requires the validated allocation from that exact Send receipt.
    /// Edits are allowed during Send; any advance before acceptance locks the
    /// source, preserving the editor and old journal, without replaying Send.
    pub fn acknowledge_send(&mut self, route: &str, sent: &SendReceipt, outcome: &SendOutcome,
        editor: Option<&DraftReceipt>) -> SendAck
    {
        let original = Selection { route: route.to_owned(), target: sent.target.clone(), revision: sent.selection };
        let Some(id) = source_id(&original) else { return SendAck::NotOurs; };
        let local = matches!(&id, SourceId::Local(_));
        let Some(a) = self.sources.get_mut(&id) else { return SendAck::NotOurs; };
        if a.selection.route != route || a.sending.as_ref() != Some(sent) { return SendAck::NotOurs; }
        a.sending = None;
        match outcome {
            SendOutcome::NotSent => SendAck::NotSent,
            SendOutcome::Accepted(actual) => {
                let target_matches = if local {
                    actual.as_ref().is_some_and(|t| t.cwd == sent.target.cwd && t.session_path.is_some()
                        && key_for(&Selection { target: t.clone(), ..original.clone() }).is_some())
                } else { actual.as_ref().is_none_or(|t| t == &sent.target) };
                if self.stopped || a.journal.failed || a.selection != original || editor != Some(&sent.draft) || !target_matches {
                    a.lock(CONFLICT);
                    return SendAck::Locked;
                }
                let p = &mut a.journal;
                p.clear = Some((p.key.clone().unwrap(), p.revision));
                a.accepted_clear = Some(AcceptedClear { sent: sent.clone(), allocated: if local { actual.clone() } else { None } });
                SendAck::ClearPending
            }
            SendOutcome::Unknown => {
                a.lock(SEND_UNKNOWN);
                SendAck::Locked
            }
        }
    }

    /// The host's accepted-Send receipt supplies clear-only authority. A fresh
    /// persisted same-key selection after ACK can retarget that authority. For
    /// first Send, hold host selection: the old UUID key and CAS are paired with
    /// the allocated target at the original revision until the true reply.
    pub fn flush_clear(&mut self, owner: &mut ReadOnlyOwner, tickets: &Cell<u64>,
        s: &Selection) -> Result<Option<u64>, &'static str>
    {
        if self.pending.is_some() { return Ok(None); }
        let Some(a) = self.source(s) else { return Ok(None); };
        let Some(clear) = a.accepted_clear.as_ref().filter(|_| !a.journal.failed && a.journal.clear.is_some())
            else { return Ok(None); };
        self.submit(owner, tickets, s, Method::DraftsClear, clear.wire_target(s), content(&clear.sent.draft)).map(Some)
    }

    /// Parent passes the exact cached entity's live, IME-free receipt (None
    /// for conflict). Only an exact match calls `apply`, which synchronously
    /// replaces text and media together and returns the resulting receipt.
    /// After a positive persisted journal clear, a newer text-only edit survives
    /// untouched and unsaved. An allocation with a changed editor locks the
    /// local source and grants no persisted handoff.
    pub fn adopt_editor(&mut self, update: &EditorUpdate, current: Option<&DraftReceipt>,
        apply: impl FnOnce(&str, &DraftMedia) -> Option<DraftReceipt>) -> Result<bool, &'static str>
    {
        if self.stopped { return Ok(false); }
        let Some(id) = source_id(&update.selection) else { return Ok(false); };
        let Some(a) = self.sources.get_mut(&id) else { return Ok(false); };
        if a.editor_update.as_ref() != Some(update) || a.journal.failed { return Ok(false); }
        let clearing = a.journal.loaded;
        if !clearing && self.visible.as_ref() != Some(&update.selection) { return Ok(false); }
        if a.rewind.as_ref().is_some_and(|r| !matches!(r.phase, RewindPhase::Staged(_)) || !r.checked
            || current != Some(&r.editor) || update.captured != r.editor) { return Ok(false); }
        a.editor_update = None;
        if let Some(stage) = &a.staged {
            if current != Some(&stage.editor) || update.captured != stage.editor {
                a.lock(CONFLICT);
                return Err(CONFLICT);
            }
            // A fresh journal has no content. Keep the staged editor intact;
            // its first nonempty snapshot is dirty against this empty base.
            let empty = content(&stage.editor).empty();
            a.journal.saved = Some(Content { revision: stage.editor.revision - u64::from(!empty),
                text: String::new(), attachments: vec![], references: vec![] });
            a.journal.loaded = true;
            if empty { a.staged = None; }
            return Ok(true);
        }
        let expected = Content { revision: update.captured.revision, text: update.text.clone(),
            attachments: update.media.attachment_ids(), references: update.media.reference_ids() };
        if clearing && update.allocated_target.is_none()
            && current.is_some_and(|d| text_ok(&d.text) && media_empty(d) && d.revision > update.captured.revision) {
            a.journal.saved = Some(expected);
            return Ok(true);
        }
        let matches_content = |d: &DraftReceipt| d.text == expected.text
            && d.attachment_ids == expected.attachments && d.reference_ids == expected.references;
        let adopted = if current != Some(&update.captured) { None }
            else if matches_content(&update.captured) { current.cloned() }
            else { apply(&update.text, &update.media) };
        let Some(d) = adopted.filter(|d| d.revision >= expected.revision && matches_content(d)) else {
            a.lock(CONFLICT);
            return Err(CONFLICT);
        };
        if update.allocated_target.is_some() {
            // The local journal is now empty and its cached editor reconciled.
            // Drop this save authority before the route acquires a persisted key.
            self.sources.remove(&id);
            if self.visible.as_ref().and_then(source_id).as_ref() == Some(&id) { self.visible = None; }
        } else {
            a.rewind = None;
            a.journal.loaded = true;
            a.journal.saved = Some(content(&d));
        }
        Ok(true)
    }

    fn owns_transport(&self, owner: &ReadOnlyOwner) -> bool {
        !self.stopped && owner.mode() == AgentMode::Interactive && owner.connection_epoch() == self.epoch
    }

    fn submit(&mut self, owner: &mut ReadOnlyOwner, tickets: &Cell<u64>, s: &Selection,
        method: Method, target: Value, captured: Content) -> Result<u64, &'static str>
    {
        if !self.owns_transport(owner) { return Err("draft requires its interactive owner"); }
        self.submit_via(tickets, s, method, target, captured, |method, params, ticket| owner.request(method, params, ticket))
    }

    fn submit_via(&mut self, tickets: &Cell<u64>, s: &Selection,
        method: Method, target: Value, captured: Content,
        dispatch: impl FnOnce(Method, Value, u64) -> Result<(), &'static str>) -> Result<u64, &'static str>
    {
        let id = source_id(s).ok_or("missing draft source")?;
        let p = &mut self.sources.get_mut(&id).unwrap().journal;
        let key = p.key.clone().ok_or("missing draft key")?;
        let mut params = json!({"key": key.wire(), "target": target});
        let expected_revision = p.revision;
        if method == Method::DraftsClear && p.clear.as_ref() != Some(&(key.clone(), expected_revision)) {
            return Err("missing original draft clear CAS");
        }
        if matches!(method, Method::DraftsSave | Method::DraftsClear) {
            if expected_revision >= SAFE { return Err("draft revision exhausted"); }
            params["expectedRevision"] = json!(expected_revision);
        }
        if method == Method::DraftsSave { save_params(&mut params, &captured); }
        if !valid_params(method, &params) { return Err("invalid draft request"); }
        let ticket = tickets.get().checked_add(1).filter(|t| *t <= SAFE).ok_or("draft ticket exhausted")?;
        tickets.set(ticket);
        dispatch(method, params, ticket)?;
        p.flight = Some(Flight { ticket, epoch: self.epoch, selection: s.revision, method, key, target,
            expected_revision, captured });
        self.pending = Some(Pending { source: id, selection: s.clone(), view: self.view });
        Ok(ticket)
    }

    /// Forward events in owner order, including hidden/retired routes. Rejected
    /// means pre-wire; a later explicit attempt must use current authority and
    /// a fresh receipt. Any RPC write error or malformed positive is uncertain.
    /// Successful bind/save update journal state without an editor event.
    pub fn handle_event(&mut self, owner_epoch: u64, event: &OwnerEvent) -> Option<DraftEvent> {
        if owner_epoch != self.epoch { return None; }
        match event {
            OwnerEvent::Fault { epoch, .. } | OwnerEvent::Closed { epoch } if *epoch == owner_epoch => {
                self.stopped = true;
                if matches!(event, OwnerEvent::Closed { .. }) {
                    for a in self.sources.values_mut() {
                        a.journal.owner_closed(owner_epoch);
                        if a.sending.take().is_some() { a.lock(SEND_UNKNOWN); }
                        if a.journal.uncertain.is_some() || a.journal.clear.is_some()
                            || a.editor_update.as_ref().is_some_and(|u| u.allocated_target.is_some()) { a.lock(UNKNOWN); }
                    }
                    self.pending = None;
                }
                return None;
            }
            _ => {}
        }
        let pending = self.pending.as_ref()?;
        let f = self.sources.get(&pending.source)?.journal.flight.as_ref()?;
        let reply = match event {
            OwnerEvent::Response(r) if r.connection_epoch == f.epoch && r.ticket == f.ticket && r.method == f.method =>
                match r.result.as_ref() {
                    // The G1 pipe rejects busy *before* invoking the service.
                    Err(code) if code == "operation-busy" => None,
                    Err(_) => Some(Err(READ_FAILED)),
                    Ok(value) => Some(parse_reply(f, value)),
                },
            OwnerEvent::Rejected { ticket } if *ticket == f.ticket => None,
            _ => return None,
        };
        let Pending { source, selection, view } = self.pending.take().unwrap();
        let a = self.sources.get_mut(&source).unwrap();
        let f = a.journal.flight.take().unwrap();
        if f.method == Method::DraftsBind && a.rewind.as_ref().is_some_and(|r| matches!(r.phase, RewindPhase::Unknown { .. })) {
            if !self.stopped && view == self.view && a.selection == selection && a.journal.key.as_ref() == Some(&f.key)
                && matches!(reply, Some(Ok(r)) if !r.present && r.revision == f.expected_revision) {
                a.journal.loaded_target = Some(f.target);
                a.journal.needs_bind = false;
            }
            return None;
        }
        let writing = matches!(f.method, Method::DraftsSave | Method::DraftsClear);
        let Some(reply) = reply else {
            if f.method == Method::DraftsSave && selection.route == a.selection.route && f.selection == selection.revision
                && a.journal.key.as_ref() == Some(&f.key) && a.journal.revision == f.expected_revision {
                a.reject_save(NOT_DISPATCHED, SaveRejection { key: f.key,
                    cas: f.expected_revision, captured: f.captured });
            } else {
                a.lock(NOT_DISPATCHED);
            }
            return None;
        };
        // Load is visible intent, whereas positive journal mutation is an
        // original-source fact even after a selection or visibility change.
        if f.method == Method::DraftsLoad && (self.stopped || view != self.view) {
            // A malformed media record still fences this exact journal key.
            if matches!(reply, Err(INVALID_MEDIA)) { a.lock(INVALID_MEDIA); }
            return None;
        }
        if f.method == Method::DraftsBind && a.selection != selection { return None; }
        let initial_bind = f.method == Method::DraftsBind && a.staged.is_some();
        if initial_bind {
            // Even a tombstone is an existing journal CAS, not a new slot.
            if reply.as_ref().is_ok_and(|r| r.present || r.revision != 0) {
                a.lock(OCCUPIED);
                return None;
            }
            if self.stopped || view != self.view || a.journal.failed { return None; }
        }
        let r = match reply {
            Ok(r) if a.rewind.as_ref().is_none_or(|rewind| r.present && rewind.phase == RewindPhase::Staged(r.revision))
                && (f.method != Method::DraftsBind || (r.present == a.present && r.revision == f.expected_revision)) => r,
            result => {
                let reason = if writing {
                    a.journal.uncertain = Some(f);
                    UNKNOWN
                } else { result.err().unwrap_or(INVALID) };
                a.lock(reason);
                // Scope load/bind errors to the original source. The workspace
                // may already display another selection before its next draft cycle.
                return None;
            }
        };
        let p = &mut a.journal;
        p.revision = r.revision;
        a.present = r.present;
        match f.method {
            Method::DraftsLoad | Method::DraftsBind if f.method == Method::DraftsLoad || initial_bind => {
                p.loaded_target = Some(f.target);
                let update = EditorUpdate { selection, ticket: f.ticket, captured: receipt(f.captured), text: r.text,
                    media: r.media, allocated_target: None };
                a.editor_update = Some(update.clone());
                Some(DraftEvent::Restore(update))
            }
            Method::DraftsBind => {
                p.loaded_target = Some(f.target);
                p.needs_bind = false;
                None
            }
            Method::DraftsSave => {
                p.saved = Some(f.captured);
                if !p.failed { a.staged = None; }
                None
            }
            Method::DraftsClear => {
                p.clear = None;
                p.needs_bind = true;
                let AcceptedClear { sent, allocated } = a.accepted_clear.take().unwrap();
                let original = Selection { route: selection.route, revision: sent.selection, target: sent.target };
                let update = EditorUpdate { selection: original, ticket: f.ticket, captured: sent.draft, text: String::new(),
                    media: DraftMedia::default(), allocated_target: allocated };
                a.editor_update = Some(update.clone());
                Some(DraftEvent::ClearEditor(update))
            }
            _ => unreachable!(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const IMAGE: &str = "attachment-d80d353f-08d4-44f4-9c17-06f376b33c45";
    const REFERENCE: &str = "reference-c80d353f-08d4-44f4-9c17-06f376b33c45";
    const SECOND_REFERENCE: &str = "reference-d80d353f-08d4-44f4-9c17-06f376b33c45";

    fn selection() -> Selection {
        Selection { route: "a".into(), revision: 1, target: ConversationTarget {
            cwd: "/workspace".into(), session_path: Some("/sdk/a.jsonl".into()), session_id: Some("a".into()),
        } }
    }

    fn stage_effect(drafts: &mut BackendDrafts, s: &Selection, editor: &DraftReceipt) -> Response {
        let target = s.target.wire(s.revision);
        let params = json!({"domain":"sessions", "operation":"effect.ack", "intentRevision":20,
            "target":target, "args":{"target":target, "effectId":"fresh-effect", "viewEpoch":1,
                "draftRevision":editor.revision - 1, "appliedReceipt":editor.revision}});
        assert!(drafts.stage_destination(s, editor.clone(), &params));
        assert!(!drafts.stage_destination(s, editor.clone(), &params));
        drafts.set_selection(Some(s)).unwrap();
        Response { ticket: 20, connection_epoch: 1, id: 20, method: Method::BusinessRequest,
            result: Ok(json!({"domain":"sessions", "operation":"effect.ack", "intentRevision":20,
                "target":target, "payload":{"target":target, "phase":"acknowledged", "effectId":"fresh-effect",
                    "appliedReceipt":editor.revision}})) }
    }

    fn journal_reply(s: &Selection, method: Method, ticket: u64, revision: u64, present: bool) -> OwnerEvent {
        OwnerEvent::Response(Response { ticket, connection_epoch: 1, id: ticket, method,
            result: Ok(json!({"key":key_for(s).unwrap().wire(), "target":s.target.wire(s.revision),
                "revision":revision, "present":present})) })
    }

    fn staged_bind(drafts: &mut BackendDrafts, tickets: &Cell<u64>, s: &Selection, editor: &DraftReceipt) -> u64 {
        drafts.request_source_via(tickets, s, Some(editor), |method, params, ticket| {
            assert_eq!(method, Method::DraftsBind);
            assert_eq!(params, json!({"key":key_for(s).unwrap().wire(), "target":s.target.wire(s.revision)}));
            assert_eq!(ticket, 21);
            Ok(())
        }).unwrap().unwrap()
    }

    #[test]
    fn exact_destination_ack_binds_new_cas_and_waits_for_save_before_next_send() {
        let s = selection();
        for empty in [false, true] {
            let mut drafts = BackendDrafts::new(1);
            let tickets = Cell::new(20);
            let editor = DraftReceipt { revision: 18, text: if empty { "" } else { "fork prefill" }.into(),
                attachment_ids: if empty { vec![] } else { vec![IMAGE.into()] }, reference_ids: vec![] };
            let ack = stage_effect(&mut drafts, &s, &editor);
            assert_eq!(drafts.request_source_via(&tickets, &s, Some(&editor), |_, _, _| panic!("before ACK")), Ok(None));
            assert!(drafts.finish_destination_ack(&s, Some(&ack)));
            assert!(!drafts.finish_destination_ack(&s, Some(&ack)));
            assert_eq!(drafts.request_source_via(&tickets, &s, None, |_, _, _| panic!("IME")), Ok(None));
            let bind = staged_bind(&mut drafts, &tickets, &s, &editor);
            let Some(DraftEvent::Restore(update)) = drafts.handle_event(1, &journal_reply(&s, Method::DraftsBind, bind, 0, false))
                else { panic!("expected editor receipt check"); };
            assert!(!drafts.editor_ready(&s));
            assert!(drafts.adopt_editor(&update, Some(&editor), |_, _| panic!("never restore onto a staged slot")).unwrap());
            assert!(drafts.send(&s, &editor, || panic!("not saved")).is_err());
            let next = if empty {
                assert!(drafts.editor_ready(&s));
                assert!(!drafts.needs_save(&s, &editor));
                assert!(drafts.close_safe(&s, &editor));
                DraftReceipt { revision: 19, text: "first edit".into(), ..editor }
            } else { editor };
            assert!(drafts.needs_save(&s, &next));
            let save = drafts.flush_via(&tickets, &s, &next, true, |method, params, _| {
                assert_eq!(method, Method::DraftsSave);
                assert_eq!(params, json!({"key":key_for(&s).unwrap().wire(), "target":s.target.wire(s.revision),
                    "expectedRevision":0, "text":next.text, "attachmentIds":next.attachment_ids, "referenceIds":next.reference_ids}));
                Ok(())
            }).unwrap().unwrap();
            assert!(!drafts.can_send(&s, &next));
            drafts.handle_event(1, &journal_reply(&s, Method::DraftsSave, save, 1, true));
            assert!(drafts.saved_exact(&s, &next));
            assert_eq!(drafts.send(&s, &next, || Ok(30)), Ok(30));
            let sent = drafts.source(&s).unwrap().sending.as_ref().unwrap();
            assert_eq!(sent.target, s.target);
            assert_eq!(sent.draft, next);
        }
    }

    #[test]
    fn staged_destination_fences_occupied_journal_and_cas_race() {
        let s = selection();
        let editor = DraftReceipt { revision: 18, text: "keep staged text".into(), attachment_ids: vec![], reference_ids: vec![] };
        for (revision, present, error) in [(5, true, OCCUPIED), (5, false, OCCUPIED), (0, false, UNKNOWN)] {
            let mut drafts = BackendDrafts::new(1);
            let tickets = Cell::new(20);
            let ack = stage_effect(&mut drafts, &s, &editor);
            assert!(drafts.finish_destination_ack(&s, Some(&ack)));
            let bind = staged_bind(&mut drafts, &tickets, &s, &editor);
            let event = drafts.handle_event(1, &journal_reply(&s, Method::DraftsBind, bind, revision, present));
            if revision == 0 {
                let Some(DraftEvent::Restore(update)) = event else { panic!("expected new destination"); };
                assert!(drafts.adopt_editor(&update, Some(&editor), |_, _| panic!("no restore")).unwrap());
                let save = drafts.flush_via(&tickets, &s, &editor, true, |_, _, _| Ok(())).unwrap().unwrap();
                drafts.handle_event(1, &OwnerEvent::Response(Response { ticket: save, connection_epoch: 1, id: save,
                    method: Method::DraftsSave, result: Err("CAS rejected by host".into()) }));
            } else { assert!(event.is_none()); }
            assert_eq!(drafts.error(&s), Some(error));
            assert!(!drafts.can_retry(&s, &editor));
            assert!(!drafts.can_send(&s, &editor));
            assert_eq!(drafts.request_source_via(&tickets, &s, Some(&editor), |_, _, _| panic!("locked")), Ok(None));
            assert_eq!(drafts.flush_via(&tickets, &s, &editor, true, |_, _, _| panic!("locked")), Ok(None));
        }
    }

    #[test]
    fn staged_destination_rejects_wrong_ack_and_editor_aba_without_widening_initial_load() {
        let s = selection();
        let editor = DraftReceipt { revision: 18, text: "body".into(), attachment_ids: vec![], reference_ids: vec![] };
        let tickets = Cell::new(20);
        let mut ordinary = BackendDrafts::new(1);
        ordinary.set_selection(Some(&s)).unwrap();
        assert_eq!(ordinary.request_source_via(&tickets, &s, Some(&editor), |_, _, _| panic!("ordinary nonempty editor")), Ok(None));
        let mut drafts = BackendDrafts::new(1);
        let mut ack = stage_effect(&mut drafts, &s, &editor);
        ack.result.as_mut().unwrap()["payload"]["effectId"] = json!("other-effect");
        assert!(!drafts.finish_destination_ack(&s, Some(&ack)));
        assert_eq!(drafts.request_source_via(&tickets, &s, Some(&editor), |_, _, _| panic!("wrong ACK")), Ok(None));

        let mut drafts = BackendDrafts::new(1);
        let ack = stage_effect(&mut drafts, &s, &editor);
        assert!(drafts.finish_destination_ack(&s, Some(&ack)));
        let bind = staged_bind(&mut drafts, &tickets, &s, &editor);
        let Some(DraftEvent::Restore(update)) = drafts.handle_event(1, &journal_reply(&s, Method::DraftsBind, bind, 0, false))
            else { panic!("expected new destination"); };
        let edited = DraftReceipt { revision: editor.revision + 2, ..editor };
        assert_eq!(drafts.adopt_editor(&update, Some(&edited), |_, _| panic!("stale staged draft")), Err(CONFLICT));
        assert_eq!(drafts.flush_via(&tickets, &s, &edited, true, |_, _, _| panic!("locked")), Ok(None));
    }

    #[test]
    fn first_send_clears_hidden_uuid_source_before_persisted_handoff() {
        let allocated = selection().target;
        let local = Selection { route: "local-draft:d80d353f-08d4-44f4-9c17-06f376b33c45".into(),
            revision: 1, target: ConversationTarget::new_session(allocated.cwd.clone()) };
        let other = Selection { route: "local-draft:c80d353f-08d4-44f4-9c17-06f376b33c45".into(),
            revision: 2, ..local.clone() };
        let persisted = Selection { revision: 3, target: allocated.clone(), ..local.clone() };
        assert_eq!(BackendDrafts::scope(&local), Some(DraftScope::Local));
        assert_eq!(BackendDrafts::scope(&persisted), Some(DraftScope::Persisted));
        assert_eq!(BackendDrafts::scope(&Selection { route: "local-draft:1".into(), ..local.clone() }), None);
        let draft = DraftReceipt { revision: 42, text: String::new(), attachment_ids: vec![IMAGE.into()],
            reference_ids: vec![REFERENCE.into(), SECOND_REFERENCE.into()] };
        let mut drafts = BackendDrafts::new(1);
        drafts.set_selection(Some(&local)).unwrap();
        let id = source_id(&local).unwrap();
        let tickets = Cell::new(7);
        let empty = DraftReceipt { revision: 41, attachment_ids: vec![], reference_ids: vec![], ..draft.clone() };
        let load = drafts.request_source_via(&tickets, &local, Some(&empty), |method, params, _| {
            assert_eq!(method, Method::DraftsLoad);
            assert_eq!(params["target"], local.target.wire(local.revision));
            Ok(())
        }).unwrap().unwrap();
        let event = OwnerEvent::Response(Response { ticket: load, connection_epoch: 1, id: load,
            method: Method::DraftsLoad, result: Ok(json!({"key":key_for(&local).unwrap().wire(),
                "target":local.target.wire(local.revision), "revision":0, "present":false,
                "text":"", "attachments":[], "references":[]})) });
        let Some(DraftEvent::Restore(update)) = drafts.handle_event(1, &event) else { panic!("expected restore") };
        assert!(drafts.adopt_editor(&update, Some(&empty), |_, _| Some(empty.clone())).unwrap());
        let never_send = || panic!("send before the exact journal save");
        assert!(drafts.send(&local, &draft, never_send).is_err());
        let save = drafts.flush_via(&tickets, &local, &draft, true, |method, params, _| {
            assert_eq!(method, Method::DraftsSave);
            assert_eq!(params["expectedRevision"], 0);
            Ok(())
        }).unwrap().unwrap();
        assert!(drafts.send(&local, &draft, never_send).is_err());
        assert!(drafts.handle_event(1, &journal_reply(&local, Method::DraftsSave, save, 1, true)).is_none());
        assert!(drafts.saved_exact(&local, &draft));
        drafts.send(&local, &draft, || Ok(10)).unwrap();
        let sent = drafts.source(&local).unwrap().sending.clone().unwrap();
        assert_eq!(drafts.acknowledge_send(&local.route, &sent, &SendOutcome::NotSent, Some(&draft)), SendAck::NotSent);
        drafts.send(&local, &draft, || Ok(11)).unwrap();
        let sent = drafts.source(&local).unwrap().sending.clone().unwrap();
        drafts.set_selection(Some(&other)).unwrap();
        assert_eq!(drafts.acknowledge_send(&local.route, &sent, &SendOutcome::Accepted(Some(allocated.clone())), Some(&draft)), SendAck::ClearPending);
        assert!(drafts.transaction_pending());
        assert_eq!(drafts.pending_clears(), vec![local.clone()]);
        assert!(drafts.set_selection(Some(&persisted)).is_err());

        // Model the submitted flight without opening an owner transport.
        let a = drafts.sources.get_mut(&id).unwrap();
        let target = a.accepted_clear.as_ref().unwrap().wire_target(&persisted);
        assert_eq!(target, allocated.wire(local.revision));
        let (key, expected_revision) = a.journal.clear.clone().unwrap();
        assert_eq!(key, key_for(&local).unwrap());
        let params = json!({"key": key.wire(), "target": target, "expectedRevision": expected_revision});
        assert!(valid_params(Method::DraftsClear, &params));
        a.journal.flight = Some(Flight { ticket: 12, epoch: 1, selection: local.revision, method: Method::DraftsClear,
            key: key.clone(), target: target.clone(), expected_revision, captured: content(&draft) });
        drafts.pending = Some(Pending { source: id, selection: local.clone(), view: drafts.view });
        assert!(drafts.handle_event(1, &OwnerEvent::Rejected { ticket: 11 }).is_none());
        assert!(drafts.transaction_pending());
        let reply = OwnerEvent::Response(Response { ticket: 12, connection_epoch: 1, id: 12, method: Method::DraftsClear,
            result: Ok(json!({"key": key.wire(), "target": target, "revision": 2, "present": false})) });
        let Some(DraftEvent::ClearEditor(update)) = drafts.handle_event(1, &reply) else { panic!("expected clear") };
        assert_eq!(update.selection, local);
        assert_eq!(update.allocated_target, Some(allocated));
        assert!(drafts.transaction_pending());
        assert_eq!(update.captured, draft);
        let mut applied = false;
        assert!(drafts.adopt_editor(&update, Some(&draft), |text, media| {
            applied = true;
            assert!(media.is_empty());
            Some(DraftReceipt { revision: 43, text: text.into(), attachment_ids: vec![], reference_ids: vec![] })
        }).unwrap());
        assert!(applied);
        assert!(!drafts.transaction_pending());
        drafts.set_selection(Some(&persisted)).unwrap();
        assert!(drafts.source(&local).is_none());
        assert!(drafts.source(&other).is_some());
        assert!(!drafts.editor_ready(&persisted));
    }

    #[test]
    fn bind_failure_stays_on_its_source_and_leaves_another_restored_draft_ready() {
        let a = selection();
        let b = Selection { route: "b".into(), revision: 2, target: ConversationTarget {
            cwd: a.target.cwd.clone(), session_path: Some("/sdk/b.jsonl".into()), session_id: Some("b".into()),
        } };
        let restored = DraftReceipt { revision: 17, text: "restored draft".into(),
            attachment_ids: vec![], reference_ids: vec![] };
        let mut drafts = BackendDrafts::new(1);
        drafts.set_selection(Some(&b)).unwrap();
        let b_source = drafts.sources.get_mut(&source_id(&b).unwrap()).unwrap();
        b_source.present = true;
        b_source.journal.loaded = true;
        b_source.journal.revision = 9;
        b_source.journal.loaded_target = Some(b.target.wire(b.revision));
        b_source.journal.saved = Some(content(&restored));

        let a = Selection { revision: 3, ..a };
        drafts.set_selection(Some(&a)).unwrap();
        let id = source_id(&a).unwrap();
        let a_source = drafts.sources.get_mut(&id).unwrap();
        a_source.present = true;
        a_source.journal.loaded = true;
        a_source.journal.needs_bind = true;
        a_source.journal.revision = 4;
        a_source.journal.saved = Some(content(&restored));
        let key = key_for(&a).unwrap();
        let target = a.target.wire(a.revision);
        a_source.journal.flight = Some(Flight { ticket: 11, epoch: 1, selection: a.revision,
            method: Method::DraftsBind, key: key.clone(), target: target.clone(),
            expected_revision: 4, captured: content(&restored) });
        drafts.pending = Some(Pending { source: id, selection: a.clone(), view: drafts.view });
        drafts.set_selection(None).unwrap();
        let reply = OwnerEvent::Response(Response { ticket: 11, connection_epoch: 1, id: 11,
            method: Method::DraftsBind, result: Ok(json!({"key": key.wire(), "target": target,
                "revision": 5, "present": true})) });
        assert!(drafts.handle_event(1, &reply).is_none()); // No workspace-wide notice.
        assert!(!drafts.is_pending());
        assert_eq!(drafts.error(&a), Some(INVALID));
        let journal = &drafts.source(&a).unwrap().journal;
        assert_eq!(journal.revision, 4);
        assert_eq!(journal.saved.as_ref(), Some(&content(&restored)));
        assert!(!drafts.editor_ready(&a));
        drafts.set_selection(Some(&a)).unwrap();
        let mut owner = ReadOnlyOwner::new_interactive(1);
        let tickets = Cell::new(11);
        assert_eq!(drafts.request_source(&mut owner, &tickets, &a, Some(&restored)), Ok(None));
        assert_eq!(tickets.get(), 11);
        let b = Selection { revision: 4, ..b };
        drafts.set_selection(Some(&b)).unwrap();
        assert_eq!(drafts.error(&b), None);
        assert!(drafts.editor_ready(&b));
        assert!(drafts.saved_exact(&b, &restored));
    }

    #[test]
    fn retry_reopens_only_known_journal_failures_for_the_active_editor() {
        let s = selection();
        let mut drafts = BackendDrafts::new(1);
        drafts.set_selection(Some(&s)).unwrap();
        let id = source_id(&s).unwrap();
        let empty = DraftReceipt { revision: 1, text: String::new(), attachment_ids: vec![], reference_ids: vec![] };
        let edited = DraftReceipt { text: "keep this".into(), ..empty.clone() };
        drafts.sources.get_mut(&id).unwrap().lock(READ_FAILED);
        assert!(!drafts.can_retry(&s, &edited)); // A first load must not overwrite an edit.
        assert!(drafts.can_retry(&s, &empty));
        assert!(drafts.retry(&s, &empty).is_ok());
        assert_eq!(drafts.error(&s), None);
        assert!(!drafts.editor_ready(&s)); // Still needs the real load receipt.

        let src = drafts.sources.get_mut(&id).unwrap();
        src.journal.loaded = true;
        src.lock(NOT_DISPATCHED);
        assert!(drafts.can_retry(&s, &edited));
        drafts.sources.get_mut(&id).unwrap().lock(UNKNOWN);
        assert!(drafts.retry(&s, &edited).is_err());
        assert_eq!(drafts.error(&s), Some(UNKNOWN));
    }

    fn loaded_for_close(s: &Selection, saved: &DraftReceipt) -> BackendDrafts {
        let mut drafts = BackendDrafts::new(1);
        drafts.set_selection(Some(s)).unwrap();
        let a = drafts.sources.get_mut(&source_id(s).unwrap()).unwrap();
        a.present = !content(saved).empty();
        a.journal.revision = 4;
        a.journal.loaded = true;
        a.journal.loaded_target = Some(s.target.wire(s.revision));
        a.journal.saved = Some(content(saved));
        drafts
    }

    #[test]
    fn rewind_vacancy_requires_exact_empty_editor_and_known_absent_journal() {
        let s = selection();
        let empty = DraftReceipt { revision: 3, text: String::new(), attachment_ids: vec![], reference_ids: vec![] };
        let mut drafts = loaded_for_close(&s, &empty);
        assert_eq!(drafts.rewind_vacancy(&s, &empty), Some(4));
        for occupied in [
            DraftReceipt { text: " \n\t".into(), ..empty.clone() },
            DraftReceipt { attachment_ids: vec![IMAGE.into()], ..empty.clone() },
            DraftReceipt { reference_ids: vec![REFERENCE.into()], ..empty.clone() },
            DraftReceipt { revision: 4, ..empty.clone() },
        ] {
            assert_eq!(drafts.rewind_vacancy(&s, &occupied), None);
        }
        let a = drafts.sources.get_mut(&source_id(&s).unwrap()).unwrap();
        a.present = true;
        assert_eq!(drafts.rewind_vacancy(&s, &empty), None);
        let a = drafts.sources.get_mut(&source_id(&s).unwrap()).unwrap();
        a.present = false;
        a.journal.needs_bind = true;
        assert_eq!(drafts.rewind_vacancy(&s, &empty), None);
        let mut unverified = BackendDrafts::new(1);
        unverified.set_selection(Some(&s)).unwrap();
        assert_eq!(unverified.rewind_vacancy(&s, &empty), None);
    }

    #[test]
    fn persisted_rewind_status_recovers_media_through_the_original_journal() {
        use gpui::AppContext;

        gpui_platform::headless().run(|cx| {
            let input = cx.new(|_| ());
            let entity = input.entity_id();
            let s = selection();
            let empty = DraftReceipt { revision: 3, text: String::new(), attachment_ids: vec![], reference_ids: vec![] };
            let mut drafts = loaded_for_close(&s, &empty);
            let ticket = "d80d353f-08d4-44f4-9c17-06f376b33c45";
            let vacant = drafts.rewind_status_guard(&s, Some(entity), Some(&empty)).unwrap();
            let pending = json!({"phase":"unknown", "ticket":ticket, "recoveryAvailable":true});
            assert_eq!(drafts.finish_rewind_status(&vacant, Some(&pending), Some(entity), Some(&empty)), RewindStatus::Available);
            assert!(drafts.rewind_frozen(&s));
            assert!(!drafts.close_safe(&s, &empty));
            let guard = drafts.rewind_status_guard(&s, Some(entity), Some(&empty)).unwrap();
            assert!(drafts.rewind_recovery_args(&vacant, Some(entity), Some(&empty)).is_none());
            let edited = DraftReceipt { revision: 4, text: "preserve edit".into(), ..empty.clone() };
            assert!(drafts.rewind_recovery_args(&guard, Some(entity), Some(&edited)).is_none());
            assert_eq!(drafts.rewind_recovery_args(&guard, Some(entity), Some(&empty)),
                Some(json!({"ticket":ticket, "expectedDraftRevision":4, "confirmed":true})));
            let recovered = json!({"phase":"recovered", "ticket":ticket,
                "draft":{"key":key_for(&s).unwrap().wire(), "revision":5, "present":true}});
            assert_eq!(drafts.finish_rewind_recovery(&guard, Some(&recovered), Some(entity), Some(&empty)), RewindStatus::Staged);
            let tickets = Cell::new(0);
            assert_eq!(drafts.request_source_via(&tickets, &s, Some(&empty), |_, _, _| panic!("editor recheck required")), Ok(None));
            drafts.check_rewind_editor(&s, Some(entity), Some(&empty));
            let load = drafts.request_source_via(&tickets, &s, Some(&empty), |method, _, _| {
                assert_eq!(method, Method::DraftsLoad);
                Ok(())
            }).unwrap().unwrap();
            let event = OwnerEvent::Response(Response { ticket:load, connection_epoch:1, id:load, method:Method::DraftsLoad,
                result:Ok(json!({"key":key_for(&s).unwrap().wire(), "target":s.target.wire(s.revision),
                    "revision":5, "present":true, "text":"recovered text",
                    "attachments":[{"id":IMAGE, "name":"image.png", "mimeType":"image/png", "width":1, "height":1, "byteLength":4}],
                    "references":[{"id":REFERENCE, "name":"note.txt", "path":"note.txt", "mimeType":"text/plain", "byteLength":4}]})) });
            let Some(DraftEvent::Restore(update)) = drafts.handle_event(1, &event) else { panic!("recovery restore"); };
            let restored = DraftReceipt { revision:4, text:"recovered text".into(),
                attachment_ids:vec![IMAGE.into()], reference_ids:vec![REFERENCE.into()] };
            assert!(drafts.adopt_editor(&update, Some(&empty), |text, media| {
                assert_eq!(text, restored.text);
                assert_eq!(media.attachment_ids(), restored.attachment_ids);
                assert_eq!(media.reference_ids(), restored.reference_ids);
                Some(restored.clone())
            }).unwrap());
            assert!(!drafts.rewind_frozen(&s));
            assert!(drafts.saved_exact(&s, &restored));

            // Closing the owner keeps a persisted unknown recovery locked.
            let mut drafts = loaded_for_close(&s, &empty);
            let guard = drafts.rewind_status_guard(&s, Some(entity), Some(&empty)).unwrap();
            assert_eq!(drafts.finish_rewind_status(&guard, Some(&pending), Some(entity), Some(&empty)), RewindStatus::Available);
            drafts.handle_event(1, &OwnerEvent::Closed { epoch:1 });
            assert!(drafts.rewind_frozen(&s));
            assert_eq!(drafts.error(&s), Some(REWIND_UNKNOWN));
            assert!(!drafts.close_safe(&s, &empty));
            assert!(drafts.rewind_status_guard(&s, Some(entity), Some(&empty)).is_none());
        });
    }

    #[test]
    fn unknown_send_allows_only_exact_durable_draft_to_close_without_unlocking() {
        let s = selection();
        let editor = DraftReceipt { revision: 3, text: "saved".into(), attachment_ids: vec![IMAGE.into()],
            reference_ids: vec![REFERENCE.into()] };
        let mut drafts = loaded_for_close(&s, &editor);
        let ticket = drafts.send(&s, &editor, || Ok(8)).unwrap();
        assert!(!drafts.close_safe(&s, &editor));
        let sent = drafts.source(&s).unwrap().sending.clone().unwrap();
        assert_eq!(sent.ticket, ticket);
        assert!(matches!(drafts.acknowledge_send(&s.route, &sent, &SendOutcome::Unknown, Some(&editor)), SendAck::Locked));
        assert!(drafts.close_safe(&s, &editor));
        assert_eq!(drafts.error(&s), Some(SEND_UNKNOWN));
        assert!(!drafts.can_send(&s, &editor));
        assert!(drafts.pending_clears().is_empty());
        for edited in [DraftReceipt { reference_ids: vec![], ..editor.clone() },
            DraftReceipt { revision: 4, ..editor.clone() }] {
            assert!(!drafts.close_safe(&s, &edited));
            assert!(drafts.discard_proof(&s, &edited).is_none());
        }
        let a = drafts.sources.get_mut(&source_id(&s).unwrap()).unwrap();
        assert_eq!(a.journal.revision, 4);
        a.journal.needs_bind = true;
        assert!(!drafts.close_safe(&s, &editor));
    }

    #[test]
    fn rejected_save_close_proof_checks_hidden_source_and_complete_receipt() {
        let s = selection();
        let saved = DraftReceipt { revision: 1, text: "saved".into(), attachment_ids: vec![], reference_ids: vec![] };
        let editor = DraftReceipt { revision: 2, text: "edited".into(), attachment_ids: vec![IMAGE.into()],
            reference_ids: vec![REFERENCE.into(), SECOND_REFERENCE.into()] };
        let mut drafts = loaded_for_close(&s, &saved);
        assert!(drafts.discard_proof(&s, &editor).is_none());
        let id = source_id(&s).unwrap();
        let key = key_for(&s).unwrap();
        let f = Flight { ticket: 9, epoch: 1, selection: s.revision, method: Method::DraftsSave,
            key: key.clone(), target: s.target.wire(s.revision), expected_revision: 4, captured: content(&editor) };
        drafts.sources.get_mut(&id).unwrap().journal.flight = Some(f);
        drafts.pending = Some(Pending { source: id, selection: s.clone(), view: drafts.view });
        let b = Selection { route: "b".into(), revision: 2, target: ConversationTarget {
            cwd: s.target.cwd.clone(), session_path: Some("/sdk/b.jsonl".into()), session_id: Some("b".into()),
        } };
        drafts.set_selection(Some(&b)).unwrap();
        assert!(drafts.discard_proof(&s, &editor).is_none());
        assert!(drafts.handle_event(1, &OwnerEvent::Rejected { ticket: 9 }).is_none());
        let proof = drafts.discard_proof(&s, &editor).unwrap();
        assert!(drafts.close_safe_after_discard(&s, &editor, &proof));
        assert!(!drafts.close_safe_after_discard(&b, &editor, &proof));
        let mut reordered = editor.clone();
        reordered.reference_ids.reverse();
        assert!(!drafts.close_safe_after_discard(&s, &reordered, &proof));
        let cleared = DraftReceipt { revision: 3, text: String::new(), attachment_ids: vec![], reference_ids: vec![] };
        assert!(!drafts.close_safe(&s, &cleared));
        assert!(!drafts.close_safe_after_discard(&s, &cleared, &proof));
        let clear_proof = drafts.discard_proof(&s, &cleared).unwrap();
        assert!(drafts.close_safe_after_discard(&s, &cleared, &clear_proof));
        assert_eq!(drafts.source(&s).unwrap().journal.saved.as_ref(), Some(&content(&saved)));
        assert!(!drafts.saved_exact(&s, &editor));
        let again = Selection { revision: 3, ..s.clone() };
        drafts.set_selection(Some(&again)).unwrap();
        assert!(!drafts.close_safe_after_discard(&again, &editor, &proof));
        assert!(!drafts.close_safe_after_discard(&s, &editor, &proof));
        assert!(drafts.discard_proof(&again, &editor).is_some());
    }

    #[test]
    fn unpublishable_close_proof_checks_owner_cas_and_editor_aba() {
        let s = selection();
        let empty = DraftReceipt { revision: 1, text: String::new(), attachment_ids: vec![], reference_ids: vec![] };
        let editor = DraftReceipt { revision: 2, text: "x".repeat(12_001), ..empty.clone() };
        let mut drafts = loaded_for_close(&s, &empty);
        let proof = drafts.discard_proof(&s, &editor).unwrap();
        assert!(drafts.close_safe_after_discard(&s, &editor, &proof));
        assert!(!loaded_for_close(&s, &empty).close_safe_after_discard(&s, &editor, &proof));
        let again = DraftReceipt { revision: 4, ..editor.clone() };
        assert!(!drafts.close_safe_after_discard(&s, &again, &proof));
        let a = drafts.sources.get_mut(&source_id(&s).unwrap()).unwrap();
        a.journal.revision += 1;
        assert!(!drafts.close_safe_after_discard(&s, &editor, &proof));
        let proof = drafts.discard_proof(&s, &editor).unwrap();
        let a = drafts.sources.get_mut(&source_id(&s).unwrap()).unwrap();
        a.journal.key.as_mut().unwrap().session_id = Some("other".into());
        assert!(drafts.discard_proof(&s, &editor).is_none());
        let a = drafts.sources.get_mut(&source_id(&s).unwrap()).unwrap();
        a.journal.key = key_for(&s);
        drafts.lock_source(&s, SEND_UNKNOWN);
        assert!(!drafts.close_safe_after_discard(&s, &editor, &proof));
    }

    #[test]
    fn empty_close_checks_unknown_outcomes_on_original_local_aliases() {
        let session = selection();
        let local = Selection { route: "local-draft:d80d353f-08d4-44f4-9c17-06f376b33c45".into(),
            target: ConversationTarget::new_session(session.target.cwd.clone()), revision: 1 };
        let alias = Selection { target: session.target, revision: 2, ..local.clone() };
        let empty = DraftReceipt { revision: 1, text: String::new(), attachment_ids: vec![], reference_ids: vec![] };
        let mut drafts = BackendDrafts::new(1);
        drafts.set_selection(Some(&local)).unwrap();
        assert!(drafts.close_safe(&local, &empty));
        assert!(drafts.close_safe(&alias, &empty));
        let id = source_id(&local).unwrap();
        let a = drafts.sources.get_mut(&id).unwrap();
        let flight = Flight { ticket: 9, epoch: 1, selection: 1, method: Method::DraftsSave,
            key: key_for(&local).unwrap(), target: local.target.wire(1), expected_revision: 0, captured: content(&empty) };
        a.journal.flight = Some(flight.clone());
        assert!(!drafts.close_safe(&alias, &empty));
        let a = drafts.sources.get_mut(&id).unwrap();
        a.journal.flight = None;
        a.journal.uncertain = Some(flight);
        assert!(!drafts.close_safe(&alias, &empty));
        let a = drafts.sources.get_mut(&id).unwrap();
        a.journal.uncertain = None;
        a.accepted_clear = Some(AcceptedClear { sent: SendReceipt { ticket: 10, epoch: 1, selection: 1,
            target: local.target.clone(), draft: empty.clone() }, allocated: Some(alias.target.clone()) });
        assert!(!drafts.close_safe(&alias, &empty));
        for error in [SEND_UNKNOWN, UNKNOWN] {
            let a = drafts.sources.get_mut(&id).unwrap();
            a.accepted_clear = None;
            a.error = Some(error);
            drafts.lock_source(&local, NOT_DISPATCHED);
            assert_eq!(drafts.error(&local), Some(error));
            assert!(!drafts.close_safe(&local, &empty));
            assert!(!drafts.close_safe(&alias, &empty));
            assert!(drafts.discard_proof(&alias, &empty).is_none());
        }
    }

    #[test]
    fn journal_load_validates_and_adopts_media_with_unchanged_text() {
        let s = selection();
        let mut f = Flight { epoch: 1, ticket: 11, selection: s.revision, method: Method::DraftsLoad,
            key: key_for(&s).unwrap(), target: s.target.wire(s.revision), expected_revision: 4,
            captured: Content { revision: 42, text: String::new(), attachments: vec![], references: vec![] } };
        let load = json!({"key": f.key.wire(), "target": f.target, "revision": 4, "present": true,
            "text": "", "attachments": [{"id": IMAGE, "name": "one.png", "mimeType": "image/png",
                "width": 1, "height": 1, "byteLength": 100}],
            "references": [{"id": REFERENCE, "name": "one.txt", "path": "one.txt",
                "mimeType": "text/plain", "byteLength": 1}, {"id": SECOND_REFERENCE, "name": "two.txt",
                "path": "two.txt", "mimeType": "text/plain", "byteLength": 1}]});
        let mut invalid = load.clone();
        invalid["references"][0] = json!({});
        assert_eq!(parse_reply(&f, &invalid).err(), Some(INVALID_MEDIA));
        invalid = load.clone();
        invalid["present"] = json!(false);
        assert_eq!(parse_reply(&f, &invalid).err(), Some(INVALID));
        invalid["attachments"] = json!([]);
        invalid["references"] = json!([]);
        assert!(parse_reply(&f, &invalid).is_ok());
        invalid["text"] = json!("stray");
        assert_eq!(parse_reply(&f, &invalid).err(), Some(INVALID));

        let mut drafts = BackendDrafts::new(1);
        drafts.set_selection(Some(&s)).unwrap();
        let id = source_id(&s).unwrap();
        drafts.sources.get_mut(&id).unwrap().journal.flight = Some(f.clone());
        drafts.pending = Some(Pending { source: id, selection: s.clone(), view: drafts.view });
        let reply = OwnerEvent::Response(Response { ticket: f.ticket, connection_epoch: f.epoch,
            id: f.ticket, method: f.method, result: Ok(load) });
        let Some(DraftEvent::Restore(update)) = drafts.handle_event(1, &reply) else { panic!("expected restore") };
        let restored = DraftReceipt { revision: 43, text: String::new(), attachment_ids: vec![IMAGE.into()],
            reference_ids: vec![REFERENCE.into(), SECOND_REFERENCE.into()] };
        assert!(!drafts.editor_ready(&s));
        assert!(drafts.adopt_editor(&update, Some(&update.captured), |text, media| {
            assert!(text.is_empty());
            assert_eq!(media.attachment_ids(), restored.attachment_ids);
            assert_eq!(media.reference_ids(), restored.reference_ids);
            Some(restored.clone())
        }).unwrap());
        assert!(drafts.editor_ready(&s));
        assert!(drafts.can_send(&s, &restored));
        assert!(drafts.close_safe(&s, &restored));
        assert!(!drafts.needs_save(&s, &restored));
        let mut reordered = restored;
        reordered.reference_ids.reverse();
        assert!(drafts.needs_save(&s, &reordered));
        assert!(!drafts.can_send(&s, &reordered));
        assert!(!drafts.close_safe(&s, &reordered));
        let removed = DraftReceipt { revision: reordered.revision + 1, text: String::new(),
            attachment_ids: Vec::new(), reference_ids: Vec::new() };
        assert!(drafts.needs_save(&s, &removed));
        assert!(!drafts.close_safe(&s, &removed)); // The old on-disk media would reappear.

        // Strict write replies still reject an incorrect CAS or extra fields.
        f.method = Method::DraftsClear;
        let mut clear = json!({"key": f.key.wire(), "target": f.target, "revision": 5, "present": false});
        assert!(parse_reply(&f, &clear).is_ok());
        clear["revision"] = json!(4);
        assert_eq!(parse_reply(&f, &clear).err(), Some(INVALID));
        clear["revision"] = json!(5);
        clear["text"] = json!("");
        assert_eq!(parse_reply(&f, &clear).err(), Some(INVALID));
    }
}
