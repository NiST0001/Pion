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
const CONFLICT: &str = "draft editor changed; original preserved";
const OCCUPIED: &str = "destination draft journal already exists; both drafts preserved";
const UNKNOWN: &str = "draft journal outcome unknown; original preserved";
const NOT_DISPATCHED: &str = "draft request not dispatched";
const READ_FAILED: &str = "draft journal read rejected";
const REWIND_UNKNOWN: &str = "session rewind outcome unknown; recovery retained";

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
            let text = value["text"].as_str().ok_or(INVALID)?;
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
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditorUpdate {
    pub selection: Selection,
    pub ticket: u64,
    pub captured: DraftReceipt,
    pub text: String,
    pub media: DraftMedia,
}

pub enum DraftEvent {
    Restore(EditorUpdate),
    DiscardLocal { cwd: String, route: String, result: Result<(), &'static str> },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SendAck { NotOurs, NotSent, ClearPending, Unknown }

struct AcceptedClear {
    sent: SendReceipt,
    allocated: Option<ConversationTarget>,
}
impl AcceptedClear {
    fn wire_target(&self, source: &Selection, selection: Option<(&Selection, bool)>) -> Option<Value> {
        let Some(target) = &self.allocated else { return Some(source.target.wire(source.revision)); };
        if let Some((next, confirmed)) = selection.filter(|(next, _)| next.target == *target && next.revision > self.sent.selection) {
            // Node advances the accepted clear target before sending the ACK.
            // Wait for that exact ACK; the old revision might already be stale.
            return confirmed.then(|| target.wire(next.revision));
        }
        Some(target.wire(self.sent.selection))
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
    read_retry: bool,
    reconcile_only: bool,
    editor_update: Option<EditorUpdate>,
    sending: Option<SendReceipt>,
    send_unconfirmed: bool,
    accepted_clear: Option<AcceptedClear>,
    error: Option<&'static str>,
    lock_generation: Option<u64>,
}
impl Source {
    fn new(selection: &Selection, key: DraftKey) -> Self {
        Self { rewind: None, staged: None, selection: selection.clone(), journal: Persistence { key: Some(key), ..Persistence::default() },
            present: false, read_retry: false, reconcile_only: false, editor_update: None, sending: None, send_unconfirmed: false,
            accepted_clear: None, error: None,
            lock_generation: Some(0) }
    }

    fn lock(&mut self, reason: &'static str) {
        self.journal.failed = true;
        self.staged = None;
        // A settled failure ends this attempt, including pre-dispatch rejection.
        // Release the editor transaction; explicit retry reopens the journal lane.
        // A positively published rewind only retains a one-shot restore intent.
        // Retire that intent when the editor changes; keep the journal and any
        // actual RPC flight intact. Unknown rewind outcomes retain their owner.
        if reason == CONFLICT && self.rewind.as_ref().is_some_and(|r| matches!(r.phase, RewindPhase::Staged(_))) {
            self.rewind = None;
        }
        // A later admission failure must never replace an unknown outcome.
        if reason == REWIND_UNKNOWN || !matches!(self.error, Some(REWIND_UNKNOWN | UNKNOWN | CONFLICT | OCCUPIED)) {
            self.error = Some(reason);
        }
        self.lock_generation = self.lock_generation.and_then(|n| n.checked_add(1));
    }
}

fn rewind_leaf(value: &Value) -> bool {
    value.as_str().is_some_and(|s| !s.trim().is_empty())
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

struct LocalDiscard { ticket: u64, key: DraftKey, route: String, cas: u64, present: bool }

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
    discard: Option<LocalDiscard>,
}

impl BackendDrafts {
    pub fn new(epoch: u64) -> Self {
        Self { discard_owner: DiscardOwner(Arc::new(())), epoch,
            stopped: !(1..=SAFE).contains(&epoch), view: 0, visible: None, latest: None,
            sources: BTreeMap::new(), pending: None, discard: None }
    }

    fn source(&self, s: &Selection) -> Option<&Source> {
        self.sources.get(&source_id(s)?).filter(|a| &a.selection == s)
    }

    /// Exact same-key absence, including a known absent tombstone CAS. An
    /// existing empty record, dirty editor, or unverified slot grants nothing.
    pub(crate) fn rewind_vacancy(&self, s: &Selection, editor: &DraftReceipt) -> Option<u64> {
        if self.stopped || self.is_pending() || self.visible.as_ref() != Some(s)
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
            .is_some_and(|a| a.selection.route == s.route && a.rewind.as_ref().is_some_and(|r| matches!(r.phase, RewindPhase::Staged(_))))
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
                if self.stopped || self.visible.as_ref() != Some(s) || self.is_pending()
                    || a.error != Some(REWIND_UNKNOWN) || a.present || a.staged.is_some()
                    || a.editor_update.is_some() || a.sending.is_some() || a.accepted_clear.is_some()
                    || p.uncertain.is_some() || p.flight.is_some() || p.clear.is_some() || !p.loaded
                    || !editor.text.is_empty() || !media_empty(editor) || p.key.as_ref() != Some(&key)
                    || p.revision != r.cas { return None; }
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
            r.entity = guard.entity;
            r.editor = guard.editor.clone();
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
            || args["draftRevision"].as_u64() != Some(editor.revision - 1) { return false; }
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
    pub fn is_pending(&self) -> bool { self.pending.is_some() || self.discard.is_some() }

    pub(crate) fn discarding(&self, cwd: &str, route: &str) -> bool {
        self.discard.as_ref().is_some_and(|f| f.key.cwd == cwd && f.route == route)
    }

    pub(crate) fn discard_local(&mut self, owner: &mut ReadOnlyOwner, tickets: &Cell<u64>, cwd: &str,
        route: &str, listed_cas: Option<u64>) -> Result<(), &'static str>
    {
        if !self.owns_transport(owner) { return Err(NOT_DISPATCHED); }
        self.discard_local_via(tickets, cwd, route, listed_cas, |method, params, ticket| owner.request(method, params, ticket))
    }

    fn discard_local_via(&mut self, tickets: &Cell<u64>, cwd: &str, route: &str, listed_cas: Option<u64>,
        dispatch: impl FnOnce(Method, Value, u64) -> Result<(), &'static str>) -> Result<(), &'static str>
    {
        if self.stopped || self.is_pending() { return Err(NOT_DISPATCHED); }
        let id = local_id(route).ok_or(INVALID)?;
        let key = DraftKey { cwd: cwd.to_owned(), session_path: None, session_id: None, local_draft_id: Some(id.to_owned()) };
        let source = self.sources.get(&SourceId::Local(id.to_owned()));
        if source.is_some_and(|s| s.journal.key.as_ref() != Some(&key) || s.sending.is_some()
            || s.accepted_clear.is_some() || s.journal.uncertain.is_some()) {
            return Err(NOT_DISPATCHED);
        }
        // Prefer live load/save facts, even if editor adoption was retired.
        // The initial listing is metadata-only; an unknown slot requires CAS 0.
        let (cas, present) = source.filter(|s| s.journal.loaded_target.is_some())
            .map_or((listed_cas.unwrap_or(0), listed_cas.is_some()), |s| (s.journal.revision, s.present));
        let params = json!({"key": key.wire(), "expectedRevision": cas});
        let method = Method::DraftsDiscardLocal;
        if !valid_params(method, &params) { return Err(INVALID); }
        let ticket = tickets.get().checked_add(1).filter(|t| *t <= SAFE).ok_or(NOT_DISPATCHED)?;
        tickets.set(ticket);
        dispatch(method, params, ticket)?;
        self.discard = Some(LocalDiscard { ticket, key, route: route.to_owned(), cas, present });
        Ok(())
    }

    fn discard_event(&mut self, event: &OwnerEvent) -> Option<DraftEvent> {
        let f = self.discard.as_ref()?;
        let result = match event {
            OwnerEvent::Rejected { ticket } if *ticket == f.ticket => Err(NOT_DISPATCHED),
            OwnerEvent::Response(r) if r.connection_epoch == self.epoch && r.ticket == f.ticket && r.method == Method::DraftsDiscardLocal => {
                match &r.result {
                    Ok(value) if value.as_object().is_some_and(|o| o.len() == 3)
                        && DraftKey::parse(&value["key"]).as_ref() == Some(&f.key)
                        && value["present"] == false
                        && value["revision"].as_u64().is_some_and(|n| n <= SAFE && f.cas.checked_add(u64::from(f.present)) == Some(n)) => Ok(()),
                    Err(code) if code == "operation-busy" => Err(NOT_DISPATCHED),
                    _ => Err(UNKNOWN),
                }
            }
            _ => return None,
        };
        let f = self.discard.take().unwrap();
        if result.is_ok() {
            self.sources.remove(&SourceId::Local(f.key.local_draft_id.unwrap()));
            if self.visible.as_ref().is_some_and(|s| s.route == f.route && s.target.cwd == f.key.cwd) {
                self.visible = None;
            }
        }
        Some(DraftEvent::DiscardLocal { cwd: f.key.cwd, route: f.route, result })
    }

    pub fn error(&self, s: &Selection) -> Option<&'static str> {
        self.source(s).or_else(|| self.original_local(s))?.error
    }
    /// Send settlement is an editor advisory, independent of journal failures.
    pub(crate) fn send_unconfirmed(&self, s: &Selection) -> bool {
        self.source(s).or_else(|| self.original_local(s)).is_some_and(|a| a.send_unconfirmed)
    }
    pub fn issue_notice(&self, s: &Selection) -> Option<&'static str> {
        Some(match self.error(s)? {
            NOT_DISPATCHED => "草稿操作未提交 · 原稿已保留",
            READ_FAILED => "草稿读取未成功 · 原稿已保留",
            UNKNOWN => "草稿写入结果待确认 · 原稿已保留",
            REWIND_UNKNOWN => "撤销结果待核验 · 原稿已保留",
            CONFLICT => "编辑器已变化 · 草稿未覆盖",
            OCCUPIED => "目标已有草稿记录 · 原稿已保留",
            INVALID_MEDIA => "草稿附件回执无效 · 原稿已保留",
            INVALID => "草稿回执不匹配 · 原稿已保留",
            _ => "草稿读写暂停 · 原稿已保留",
        })
    }

    pub fn can_retry(&self, s: &Selection, editor: &DraftReceipt) -> bool {
        !self.stopped && !self.is_pending() && self.visible.as_ref() == Some(s)
            && self.source(s).is_some_and(|a|
                matches!(a.error, Some(NOT_DISPATCHED | READ_FAILED | UNKNOWN | INVALID | INVALID_MEDIA | CONFLICT | OCCUPIED))
                && a.sending.is_none()
                && a.editor_update.is_none() && match (&a.rewind, &a.staged) {
                    (Some(rewind), None) => matches!(rewind.phase, RewindPhase::Staged(_)) && &rewind.editor == editor,
                    (None, Some(stage)) => stage.ack.is_none() && &stage.editor == editor,
                    (None, None) => true,
                    _ => false,
                })
    }

    /// Reopen just the exact completed journal lane. Workspace's next cycle
    /// rechecks the editor and performs the read or normal CAS save; no Send.
    pub fn retry(&mut self, s: &Selection, editor: &DraftReceipt) -> Result<(), &'static str> {
        if !self.can_retry(s, editor) { return Err("draft retry unavailable"); }
        let a = self.sources.get_mut(&source_id(s).unwrap()).unwrap();
        // Explicit reread reconciles CAS only; the current editor remains owned
        // by the user and an uncertain write/clear is never replayed.
        a.reconcile_only = !matches!(a.error, Some(NOT_DISPATCHED | READ_FAILED));
        a.read_retry = !a.journal.loaded || a.reconcile_only;
        if a.reconcile_only {
            a.journal.loaded = false;
            a.journal.needs_bind = false;
            a.journal.uncertain = None;
            a.journal.clear = None;
            a.accepted_clear = None;
        }
        a.journal.failed = false;
        a.error = None;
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
    pub fn lock_source(&mut self, s: &Selection, error: &'static str) {
        if let Some(a) = source_id(s).and_then(|id| self.sources.get_mut(&id)).filter(|a| &a.selection == s) {
            // A synchronous save rejection is already recorded by flush.
            if a.error != Some(error) { a.lock(error); }
        }
    }
    #[cfg(test)]
    pub fn transaction_pending(&self) -> bool {
        self.visible.as_ref().is_some_and(|selection| self.transaction_pending_for(selection))
    }
    pub(crate) fn transaction_pending_for(&self, selection: &Selection) -> bool {
        self.source(selection).is_some_and(|source| source.staged.is_some())
    }

    /// Recovery readiness for sending/persistence; reading a first draft leaves
    /// ordinary input available. Actual staged transactions are scoped separately.
    pub fn editor_ready(&self, s: &Selection) -> bool {
        !self.stopped && !self.discarding(&s.target.cwd, &s.route)
            && self.source(s).is_some_and(|a| a.staged.is_none() && a.editor_update.is_none())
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
                    source.editor_update = None; // Retire this one-shot restore intent.
                }
            }
        }
        let Some(selection) = selection else { return Ok(()); };
        let key = key_for(selection).ok_or("draft requires a persisted session or UUID local route")?;
        // Allocation adopts the existing editor immediately. The original
        // UUID journal may drain independently of the new persisted source.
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
        if self.is_pending() || self.visible.as_ref() != Some(s) { return Ok(None); }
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
        }
        else if p.loaded {
            if !p.needs_bind { return Ok(None); }
            Method::DraftsBind
        } else {
            if !editor.text.is_empty() || !media_empty(editor) {
                if !a.read_retry { return Ok(None); }
                Method::DraftsBind
            } else if a.reconcile_only { Method::DraftsBind } else { Method::DraftsLoad }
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
        if self.is_pending() { return Ok(None); }
        let Some(a) = self.source(s) else { return Ok(None); };
        let p = &a.journal;
        if a.rewind.is_some() || !p.loaded || p.failed || p.needs_bind || p.clear.is_some() || a.sending.is_some()
            || a.editor_update.is_some() || p.saved.as_ref().is_some_and(|base| editor.revision <= base.revision) {
            return Ok(None);
        }
        if a.staged.as_ref().is_some_and(|stage| &stage.editor != editor) { return Err(CONFLICT); }
        let target = p.loaded_target.clone().ok_or("missing loaded draft authority")?;
        let captured = content(editor);
        if !owned { return Err("draft requires its interactive owner"); }
        let result = self.submit_via(tickets, s, Method::DraftsSave, target, captured, dispatch);
        // A synchronous submit error precedes owner command admission.
        if let Err(reason) = result {
            self.sources.get_mut(&source_id(s).unwrap()).unwrap().lock(reason);
        }
        result.map(Some)
    }

    pub fn can_send(&self, s: &Selection, draft: &DraftReceipt) -> bool {
        !self.stopped && !self.discarding(&s.target.cwd, &s.route) && self.visible.as_ref() == Some(s)
            && (!draft.text.trim().is_empty() || !media_empty(draft)) && self.source(s).is_some_and(|a| {
                a.staged.is_none() && a.editor_update.is_none() && a.sending.is_none()
            })
    }

    /// Gate plus synchronous dispatch, so no persistence operation can slip
    /// between admission and protection of the actual chat ticket. `dispatch`
    /// invokes normal chat Send with its additional idle/trust/mode gates.
    /// Autosave is best effort and never a prerequisite for dispatch.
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
    /// Edits made during Send stay usable. An unconfirmed outcome leaves the
    /// draft and journal untouched; the matched response still drains the slot.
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
                if !target_matches {
                    a.send_unconfirmed = true;
                    return SendAck::Unknown;
                }
                a.send_unconfirmed = false;
                // The editor is reconciled immediately by Workspace using the
                // sent revision. New text and media retain their own revision.
                let _ = editor;
                let p = &mut a.journal;
                if a.accepted_clear.is_none() {
                    if p.loaded && !p.failed { p.clear = Some((p.key.clone().unwrap(), p.revision)); }
                    a.accepted_clear = Some(AcceptedClear { sent: sent.clone(), allocated: if local { actual.clone() } else { None } });
                }
                SendAck::ClearPending
            }
            SendOutcome::Unknown => {
                a.send_unconfirmed = true;
                SendAck::Unknown
            }
        }
    }

    /// A first Send may renew selection for the same allocated conversation.
    /// Only its confirmed revision replaces the clear target; the UUID/CAS
    /// and any already submitted flight stay on the original source.
    pub fn flush_clear(&mut self, owner: &mut ReadOnlyOwner, tickets: &Cell<u64>,
        s: &Selection, selection: Option<(&Selection, bool)>) -> Result<Option<u64>, &'static str>
    {
        let owned = self.owns_transport(owner);
        self.flush_clear_via(tickets, s, selection, |method, params, ticket| {
            if !owned { return Err("draft requires its interactive owner"); }
            owner.request(method, params, ticket)
        })
    }

    fn flush_clear_via(&mut self, tickets: &Cell<u64>, s: &Selection, selection: Option<(&Selection, bool)>,
        dispatch: impl FnOnce(Method, Value, u64) -> Result<(), &'static str>) -> Result<Option<u64>, &'static str>
    {
        if self.is_pending() { return Ok(None); }
        let Some(a) = self.source(s) else { return Ok(None); };
        let Some(clear) = a.accepted_clear.as_ref().filter(|_| !a.journal.failed && a.journal.clear.is_some())
            else { return Ok(None); };
        let Some(target) = clear.wire_target(s, selection) else { return Ok(None); };
        self.submit_via(tickets, s, Method::DraftsClear, target, content(&clear.sent.draft), dispatch).map(Some)
    }

    /// Parent passes the exact cached entity's live, IME-free receipt (None
    /// for conflict). Only an exact match calls `apply`, which synchronously
    /// replaces text and media together and returns the resulting receipt.
    pub fn adopt_editor(&mut self, update: &EditorUpdate, current: Option<&DraftReceipt>,
        apply: impl FnOnce(&str, &DraftMedia) -> Option<DraftReceipt>) -> Result<bool, &'static str>
    {
        if self.stopped { return Ok(false); }
        let Some(id) = source_id(&update.selection) else { return Ok(false); };
        let Some(a) = self.sources.get_mut(&id) else { return Ok(false); };
        if a.editor_update.as_ref() != Some(update) || a.journal.failed { return Ok(false); }
        if self.visible.as_ref() != Some(&update.selection) { return Ok(false); }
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
            a.staged = None;
            return Ok(true);
        }
        let expected = Content { revision: update.captured.revision, text: update.text.clone(),
            attachments: update.media.attachment_ids(), references: update.media.reference_ids() };
        let matches_content = |d: &DraftReceipt| d.text == expected.text
            && d.attachment_ids == expected.attachments && d.reference_ids == expected.references;
        let adopted = if current != Some(&update.captured) { None }
            else if matches_content(&update.captured) { current.cloned() }
            else { apply(&update.text, &update.media) };
        let Some(d) = adopted.filter(|d| d.revision >= expected.revision && matches_content(d)) else {
            a.lock(CONFLICT);
            return Err(CONFLICT);
        };
        a.rewind = None;
        a.journal.loaded = true;
        a.journal.saved = Some(content(&d));
        Ok(true)
    }

    fn owns_transport(&self, owner: &ReadOnlyOwner) -> bool {
        !self.stopped && owner.mode() == AgentMode::Interactive && owner.connection_epoch() == self.epoch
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
                        if a.sending.take().is_some() { a.send_unconfirmed = true; }
                        if a.journal.uncertain.is_some() || a.journal.clear.is_some() { a.lock(UNKNOWN); }
                    }
                    self.pending = None;
                    self.discard = None;
                }
                return None;
            }
            _ => {}
        }
        if self.discard.is_some() { return self.discard_event(event); }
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
            a.lock(NOT_DISPATCHED);
            return None;
        };
        // Load is visible intent, whereas positive journal mutation is an
        // original-source fact even after a selection or visibility change.
        if f.method == Method::DraftsLoad && a.accepted_clear.is_none() && (self.stopped || view != self.view) {
            // A malformed media record still fences this exact journal key.
            if matches!(reply, Err(INVALID_MEDIA)) { a.lock(INVALID_MEDIA); }
            return None;
        }
        if f.method == Method::DraftsBind && a.selection != selection { return None; }
        let recovery_bind = f.method == Method::DraftsBind && a.read_retry && !a.journal.loaded;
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
                && (f.method != Method::DraftsBind || recovery_bind || (r.present == a.present && r.revision == f.expected_revision)) => r,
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
        a.read_retry = false;
        a.reconcile_only = false;
        match f.method {
            Method::DraftsLoad | Method::DraftsBind if f.method == Method::DraftsLoad || initial_bind => {
                p.loaded_target = Some(f.target);
                if a.accepted_clear.is_some() {
                    // Acceptance supersedes a load admitted before Send. Its
                    // CAS may clear the journal, never restore sent content.
                    p.loaded = true;
                    p.saved = Some(f.captured);
                    p.clear = Some((f.key, r.revision));
                    return None;
                }
                let update = EditorUpdate { selection, ticket: f.ticket, captured: receipt(f.captured), text: r.text,
                    media: r.media };
                a.editor_update = Some(update.clone());
                Some(DraftEvent::Restore(update))
            }
            Method::DraftsBind => {
                p.loaded_target = Some(f.target);
                p.needs_bind = false;
                if recovery_bind {
                    // The editor owns newer text. Adopt only the recovered CAS;
                    // leave it dirty for normal autosave, with no restore event.
                    p.loaded = true;
                    p.saved = None;
                }
                None
            }
            Method::DraftsSave => {
                if let Some((_, cas)) = p.clear.as_mut() { *cas = r.revision; }
                p.saved = Some(f.captured);
                if !p.failed { a.staged = None; }
                None
            }
            Method::DraftsClear => {
                p.clear = None;
                p.needs_bind = true;
                // Send acceptance already reconciled the editor. A journal
                // reply must never clear a later editor revision or media.
                a.accepted_clear = None;
                p.saved = Some(Content { revision: f.captured.revision, text: String::new(),
                    attachments: vec![], references: vec![] });
                None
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

    #[test]
    fn cold_discard_correlates_actual_receipt_without_selecting_or_retiring_current_draft() {
        let mut drafts = BackendDrafts::new(1);
        let current = selection();
        drafts.set_selection(Some(&current)).unwrap();
        let route = "local-draft:d80d353f-08d4-44f4-9c17-06f376b33c45";
        let tickets = Cell::new(0);
        let mut key = Value::Null;
        drafts.discard_local_via(&tickets, "/workspace", route, Some(7), |method, p, ticket| {
            assert_eq!(method, Method::DraftsDiscardLocal);
            assert_eq!(p["expectedRevision"], 7);
            assert!(p.get("target").is_none());
            assert_eq!(ticket, 1);
            key = p["key"].clone();
            Ok(())
        }).unwrap();
        assert!(drafts.is_pending());
        let response = |connection_epoch, ticket, key| OwnerEvent::Response(Response {
            connection_epoch, ticket, id: ticket, method: Method::DraftsDiscardLocal,
            result: Ok(json!({"key":key,"revision":8,"present":false})),
        });
        assert!(drafts.handle_event(2, &response(1, 1, key.clone())).is_none());
        assert!(drafts.handle_event(1, &response(2, 1, key.clone())).is_none());
        assert!(drafts.handle_event(1, &response(1, 2, key.clone())).is_none());
        assert!(drafts.discarding("/workspace", route));
        assert!(matches!(drafts.handle_event(1, &response(1, 1, key)), Some(DraftEvent::DiscardLocal {
            cwd, route: actual, result: Ok(())
        }) if cwd == "/workspace" && actual == route));
        assert!(!drafts.is_pending());
        assert_eq!(drafts.visible.as_ref(), Some(&current));
        assert!(drafts.source(&current).is_some());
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
    fn staged_draft_transaction_freezes_only_its_original_selection() {
        let source = selection();
        let other = Selection { route: "other".into(), revision: source.revision + 1,
            target: ConversationTarget { cwd: "/other".into(), session_path: Some("/other/b.jsonl".into()),
                session_id: Some("b".into()) } };
        let mut drafts = BackendDrafts::new(1);
        let editor = DraftReceipt { revision: 18, text: "prefill".into(),
            attachment_ids: vec![], reference_ids: vec![] };
        let _ack = stage_effect(&mut drafts, &source, &editor);
        assert!(drafts.transaction_pending());
        assert!(drafts.transaction_pending_for(&source));
        assert!(!drafts.transaction_pending_for(&other));
        assert!(!drafts.editor_ready(&other));
        assert!(!drafts.transaction_pending_for(&other), "first-read readiness alone never freezes input");
    }

    #[test]
    fn staged_bind_predispatch_failure_retires_freeze_without_replay() {
        for busy in [false, true] {
            let s = selection();
            let editor = DraftReceipt { revision: 18, text: "keep staged text".into(),
                attachment_ids: vec![IMAGE.into()], reference_ids: vec![REFERENCE.into()] };
            let mut drafts = BackendDrafts::new(1);
            let ack = stage_effect(&mut drafts, &s, &editor);
            assert!(drafts.finish_destination_ack(&s, Some(&ack)));
            let tickets = Cell::new(20);
            let bind = staged_bind(&mut drafts, &tickets, &s, &editor);
            assert!(drafts.transaction_pending_for(&s));
            let rejected = if busy {
                OwnerEvent::Response(Response { connection_epoch: 1, ticket: bind, id: bind,
                    method: Method::DraftsBind, result: Err("operation-busy".into()) })
            } else { OwnerEvent::Rejected { ticket: bind } };
            assert!(drafts.handle_event(1, &rejected).is_none());
            assert!(!drafts.is_pending());
            assert!(!drafts.transaction_pending_for(&s), "settled bind rejection releases its editor");
            assert!(drafts.editor_ready(&s) && drafts.can_send(&s, &editor));
            assert_eq!(drafts.error(&s), Some(NOT_DISPATCHED));
            assert_eq!(drafts.request_source_via(&tickets, &s, Some(&editor), |_, _, _| panic!("no automatic bind replay")), Ok(None));
            assert_eq!(tickets.get(), bind);
            drafts.retry(&s, &editor).unwrap();
            assert!(drafts.request_source_via(&tickets, &s, Some(&editor), |method, params, _| {
                assert_eq!(method, Method::DraftsBind);
                assert_eq!(params["target"], s.target.wire(s.revision));
                Ok(())
            }).unwrap().is_some());
        }
    }

    #[test]
    fn exact_destination_ack_allows_send_while_autosave_is_pending() {
        let s = selection();
        for empty in [false, true] {
            let mut drafts = BackendDrafts::new(1);
            let tickets = Cell::new(20);
            let editor = DraftReceipt { revision: 18, text: if empty { "" } else { "fork prefill" }.into(),
                attachment_ids: if empty { vec![] } else { vec![IMAGE.into()] }, reference_ids: vec![] };
            let ack = stage_effect(&mut drafts, &s, &editor);
            assert_eq!(drafts.request_source_via(&tickets, &s, Some(&editor), |_, _, _| panic!("before ACK")), Ok(None));
            assert!(drafts.transaction_pending());
            assert!(drafts.finish_destination_ack(&s, Some(&ack)));
            assert!(!drafts.finish_destination_ack(&s, Some(&ack)));
            assert_eq!(drafts.request_source_via(&tickets, &s, None, |_, _, _| panic!("IME")), Ok(None));
            let bind = staged_bind(&mut drafts, &tickets, &s, &editor);
            assert!(drafts.transaction_pending());
            let Some(DraftEvent::Restore(update)) = drafts.handle_event(1, &journal_reply(&s, Method::DraftsBind, bind, 0, false))
                else { panic!("expected editor receipt check"); };
            assert!(!drafts.editor_ready(&s));
            assert!(drafts.adopt_editor(&update, Some(&editor), |_, _| panic!("never restore onto a staged slot")).unwrap());
            assert!(!drafts.transaction_pending());
            assert_eq!(drafts.can_send(&s, &editor), !empty);
            let next = if empty {
                assert!(drafts.editor_ready(&s));
                assert!(!drafts.needs_save(&s, &editor));
                DraftReceipt { revision: 19, text: "first edit".into(), ..editor }
            } else { editor };
            assert!(drafts.needs_save(&s, &next));
            let save = drafts.flush_via(&tickets, &s, &next, true, |method, params, _| {
                assert_eq!(method, Method::DraftsSave);
                assert_eq!(params, json!({"key":key_for(&s).unwrap().wire(), "target":s.target.wire(s.revision),
                    "expectedRevision":0, "text":next.text, "attachmentIds":next.attachment_ids, "referenceIds":next.reference_ids}));
                Ok(())
            }).unwrap().unwrap();
            assert!(drafts.can_send(&s, &next));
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
            assert!(drafts.can_retry(&s, &editor)); // Explicit reconciliation remains available; no automatic replay.
            assert!(drafts.can_send(&s, &editor));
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
    fn restore_retired_by_hide_or_ime_leaves_the_editor_sendable() {
        for hidden in [false, true] {
            let s = selection();
            let mut drafts = BackendDrafts::new(1);
            drafts.set_selection(Some(&s)).unwrap();
            let empty = DraftReceipt { revision: 1, text: String::new(), attachment_ids: vec![], reference_ids: vec![] };
            let edited = DraftReceipt { revision: 2, text: "keep current input".into(),
                attachment_ids: vec![IMAGE.into()], reference_ids: vec![REFERENCE.into()] };
            let tickets = Cell::new(0);
            let load = drafts.request_source_via(&tickets, &s, Some(&empty), |_, _, _| Ok(())).unwrap().unwrap();
            let reply = OwnerEvent::Response(Response { ticket: load, connection_epoch: 1, id: load,
                method: Method::DraftsLoad, result: Ok(json!({"key":key_for(&s).unwrap().wire(),
                    "target":s.target.wire(s.revision), "revision":4, "present":true,
                    "text":"stored draft", "attachments":[], "references":[]})) });
            let Some(DraftEvent::Restore(update)) = drafts.handle_event(1, &reply) else { panic!("restore"); };
            assert!(!drafts.editor_ready(&s));
            if hidden {
                drafts.set_selection(None).unwrap();
                drafts.set_selection(Some(&s)).unwrap();
                assert_eq!(drafts.adopt_editor(&update, Some(&empty), |_, _| panic!("retired restore")), Ok(false));
            } else {
                // Completed receipt is absent while actual markedText is present.
                assert_eq!(drafts.adopt_editor(&update, None, |_, _| panic!("IME owns input")), Err(CONFLICT));
            }
            assert!(drafts.editor_ready(&s) && drafts.can_send(&s, &edited));
            assert!(!drafts.transaction_pending_for(&s));
            assert!(drafts.source(&s).unwrap().editor_update.is_none());
        }
    }

    #[test]
    fn failed_initial_load_can_bind_after_editing_without_restoring_or_replaying() {
        for local in [false, true] {
            let mut s = selection();
            if local {
                s.route = "local-draft:d80d353f-08d4-44f4-9c17-06f376b33c45".into();
                s.target = ConversationTarget::new_session(s.target.cwd.clone());
            }
            let mut drafts = BackendDrafts::new(1);
            drafts.set_selection(Some(&s)).unwrap();
            let tickets = Cell::new(0);
            let empty = DraftReceipt { revision: 1, text: String::new(), attachment_ids: vec![], reference_ids: vec![] };
            let load = drafts.request_source_via(&tickets, &s, Some(&empty), |m, _, _| {
                assert_eq!(m, Method::DraftsLoad); Ok(())
            }).unwrap().unwrap();
            drafts.handle_event(1, &OwnerEvent::Response(Response { ticket: load, connection_epoch: 1, id: load,
                method: Method::DraftsLoad, result: Err("settled read failure".into()) }));
            let edited = DraftReceipt { revision: 2, text: "new user input".into(), ..empty };
            assert!(drafts.can_retry(&s, &edited));
            drafts.retry(&s, &edited).unwrap();
            let bind = drafts.request_source_via(&tickets, &s, Some(&edited), |m, _, _| {
                assert_eq!(m, Method::DraftsBind); Ok(())
            }).unwrap().unwrap();
            assert!(drafts.handle_event(1, &journal_reply(&s, Method::DraftsBind, bind, 4, true)).is_none());
            assert!(drafts.editor_ready(&s));
            assert!(drafts.needs_save(&s, &edited));
            assert_eq!(drafts.source(&s).unwrap().journal.revision, 4);
            assert_eq!(drafts.request_source_via(&tickets, &s, Some(&edited), |_, _, _| panic!("no replay")), Ok(None));
        }
    }

    #[test]
    fn first_send_clear_waits_for_exact_allocated_selection_ack_and_uses_its_revision() {
        first_send_clears_uuid_source(true);
    }

    #[test]
    fn first_send_clear_submitted_before_ack_keeps_original_flight() {
        first_send_clears_uuid_source(false);
    }

    fn first_send_clears_uuid_source(ack_first: bool) {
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
        assert!(drafts.can_send(&local, &draft));
        let save = drafts.flush_via(&tickets, &local, &draft, true, |method, params, _| {
            assert_eq!(method, Method::DraftsSave);
            assert_eq!(params["expectedRevision"], 0);
            Ok(())
        }).unwrap().unwrap();
        assert!(drafts.can_send(&local, &draft));
        assert!(drafts.handle_event(1, &journal_reply(&local, Method::DraftsSave, save, 1, true)).is_none());
        assert!(drafts.saved_exact(&local, &draft));
        drafts.send(&local, &draft, || Ok(10)).unwrap();
        let sent = drafts.source(&local).unwrap().sending.clone().unwrap();
        assert_eq!(drafts.acknowledge_send(&local.route, &sent, &SendOutcome::NotSent, Some(&draft)), SendAck::NotSent);
        drafts.send(&local, &draft, || Ok(11)).unwrap();
        let sent = drafts.source(&local).unwrap().sending.clone().unwrap();
        tickets.set(sent.ticket);
        drafts.set_selection(Some(&other)).unwrap();
        assert_eq!(drafts.acknowledge_send(&local.route, &sent, &SendOutcome::Accepted(Some(allocated.clone())), Some(&draft)), SendAck::ClearPending);
        assert!(!drafts.transaction_pending());
        assert_eq!(drafts.pending_clears(), vec![local.clone()]);

        let key = key_for(&local).unwrap();
        let target = allocated.wire(if ack_first { persisted.revision } else { local.revision });
        let selection = if ack_first {
            assert_eq!(drafts.flush_clear_via(&tickets, &local, Some((&persisted, false)), |_, _, _| panic!("no selection ACK")), Ok(None));
            assert!(!drafts.is_pending());
            drafts.set_selection(Some(&persisted)).unwrap();
            &persisted
        } else { &other };
        let clear = drafts.flush_clear_via(&tickets, &local, Some((selection, true)), |method, params, _| {
            assert_eq!(method, Method::DraftsClear);
            assert_eq!(params, json!({"key": key.wire(), "target": target, "expectedRevision": 1}));
            Ok(())
        }).unwrap().unwrap();
        drafts.set_selection(Some(&persisted)).unwrap();
        assert!(drafts.is_pending());
        assert!(drafts.handle_event(1, &OwnerEvent::Rejected { ticket: clear - 1 }).is_none());
        assert_eq!(drafts.flush_clear_via(&tickets, &local, Some((&persisted, true)), |_, _, _| panic!("clear still pending")), Ok(None));
        let reply = OwnerEvent::Response(Response { ticket: clear, connection_epoch: 1, id: clear, method: Method::DraftsClear,
            result: Ok(json!({"key": key.wire(), "target": target, "revision": 2, "present": false})) });
        assert!(drafts.handle_event(1, &reply).is_none());
        assert!(!drafts.is_pending());
        assert!(drafts.pending_clears().is_empty());
        let original = drafts.source(&local).unwrap();
        assert_eq!(original.journal.revision, 2);
        assert!(!original.present && original.error.is_none());
        assert!(drafts.source(&other).is_some());
        assert!(drafts.editor_ready(&persisted));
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
        assert!(drafts.editor_ready(&a));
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
    fn cross_project_selection_keeps_pending_save_on_the_original_journal() {
        let source = selection();
        let other = Selection { route: "b".into(), revision: 2, target: ConversationTarget {
            cwd: "/other".into(), session_path: Some("/sdk/b.jsonl".into()), session_id: Some("b".into()),
        } };
        let empty = DraftReceipt { revision: 1, text: String::new(), attachment_ids: vec![], reference_ids: vec![] };
        let edited = DraftReceipt { revision: 2, text: "keep this".into(), attachment_ids: vec![IMAGE.into()],
            reference_ids: vec![REFERENCE.into()] };
        let mut drafts = loaded_journal(&source, &empty);
        let tickets = Cell::new(0);
        let save = drafts.flush_via(&tickets, &source, &edited, true, |method, params, _| {
            assert_eq!(method, Method::DraftsSave);
            assert_eq!(params["key"], key_for(&source).unwrap().wire());
            Ok(())
        }).unwrap().unwrap();

        drafts.set_selection(Some(&other)).unwrap();
        assert!(drafts.is_pending());
        assert_eq!(drafts.request_source_via(&tickets, &other, Some(&empty), |_, _, _| unreachable!()), Ok(None));
        let reply = |ticket| OwnerEvent::Response(Response { ticket, connection_epoch: 1, id: ticket,
            method: Method::DraftsSave, result: Err("write outcome unknown".into()) });
        assert!(drafts.handle_event(1, &reply(save + 1)).is_none());
        assert!(drafts.is_pending());
        assert!(drafts.handle_event(1, &reply(save)).is_none());
        assert!(!drafts.is_pending());
        assert_eq!(drafts.error(&other), None);

        let source = Selection { revision: 3, ..source };
        drafts.set_selection(Some(&source)).unwrap();
        assert_eq!(drafts.error(&source), Some(UNKNOWN));
        assert!(drafts.editor_ready(&source));
        assert_eq!(drafts.source(&source).unwrap().journal.uncertain.as_ref().unwrap().captured, content(&edited));
        assert_eq!(drafts.request_source_via(&tickets, &source, Some(&edited), |_, _, _| unreachable!()), Ok(None));
        assert_eq!(drafts.flush_via(&tickets, &source, &edited, true, |_, _, _| unreachable!()), Ok(None));
        assert_eq!(tickets.get(), save);
    }

    #[test]
    fn retry_reopens_only_known_journal_failures_for_the_active_editor() {
        let s = selection();
        let mut drafts = BackendDrafts::new(1);
        drafts.set_selection(Some(&s)).unwrap();
        let tickets = Cell::new(0);
        let empty = DraftReceipt { revision: 1, text: String::new(), attachment_ids: vec![], reference_ids: vec![] };
        let edited = DraftReceipt { revision: 2, text: "keep this".into(), ..empty.clone() };
        let load = drafts.request_source_via(&tickets, &s, Some(&empty), |method, _, _| {
            assert_eq!(method, Method::DraftsLoad); Ok(())
        }).unwrap().unwrap();
        assert!(drafts.is_pending());
        drafts.handle_event(1, &OwnerEvent::Response(Response { ticket: load, connection_epoch: 1, id: load,
            method: Method::DraftsLoad, result: Err("settled read failure".into()) }));
        assert_eq!(drafts.error(&s), Some(READ_FAILED));
        drafts.set_selection(None).unwrap();
        assert!(!drafts.can_retry(&s, &edited));
        drafts.set_selection(Some(&s)).unwrap();
        assert!(drafts.can_retry(&s, &empty));
        drafts.retry(&s, &edited).unwrap();
        assert_eq!(tickets.get(), load); // Retry only reopens the lane; the next cycle checks the editor.
        let bind = drafts.request_source_via(&tickets, &s, Some(&edited), |method, _, _| {
            assert_eq!(method, Method::DraftsBind); Ok(())
        }).unwrap().unwrap();
        assert!(drafts.is_pending());
        assert!(drafts.handle_event(1, &journal_reply(&s, Method::DraftsBind, bind, 4, true)).is_none());
        assert!(drafts.editor_ready(&s) && drafts.needs_save(&s, &edited));

        // Exercise save retry on an already adopted journal with a known editor baseline.
        let mut drafts = loaded_journal(&s, &empty);
        let save = drafts.flush_via(&tickets, &s, &edited, true, |_, _, _| Ok(())).unwrap().unwrap();
        drafts.handle_event(1, &OwnerEvent::Rejected { ticket: save });
        assert_eq!(drafts.error(&s), Some(NOT_DISPATCHED));
        drafts.retry(&s, &edited).unwrap();
        let save = drafts.flush_via(&tickets, &s, &edited, true, |_, _, _| Ok(())).unwrap().unwrap();
        drafts.handle_event(1, &OwnerEvent::Rejected { ticket: save - 1 });
        assert!(drafts.is_pending());
        assert!(drafts.retry(&s, &edited).is_err());
        drafts.handle_event(1, &OwnerEvent::Response(Response { ticket: save, connection_epoch: 1, id: save,
            method: Method::DraftsSave, result: Err("write outcome unknown".into()) }));
        assert!(!drafts.is_pending());
        assert!(drafts.can_retry(&s, &edited));
        assert_eq!(drafts.error(&s), Some(UNKNOWN));
        let uncertain = drafts.source(&s).unwrap().journal.uncertain.as_ref().unwrap();
        assert_eq!((uncertain.ticket, uncertain.expected_revision), (save, 4));
        assert_eq!(uncertain.captured, content(&edited));
        drafts.retry(&s, &edited).unwrap();
        let bind = drafts.request_source_via(&tickets, &s, Some(&edited), |method, _, _| {
            assert_eq!(method, Method::DraftsBind); Ok(())
        }).unwrap().unwrap();
        assert!(drafts.handle_event(1, &journal_reply(&s, Method::DraftsBind, bind, 5, true)).is_none());
        assert!(drafts.error(&s).is_none() && drafts.editor_ready(&s));
        assert!(drafts.source(&s).unwrap().journal.uncertain.is_none());
        assert!(drafts.flush_via(&tickets, &s, &edited, true, |method, params, _| {
            assert_eq!(method, Method::DraftsSave);
            assert_eq!(params["expectedRevision"], 5);
            Ok(())
        }).unwrap().is_some());
    }

    fn loaded_journal(s: &Selection, saved: &DraftReceipt) -> BackendDrafts {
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
        let mut drafts = loaded_journal(&s, &empty);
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
            let mut drafts = loaded_journal(&s, &empty);
            let ticket = "d80d353f-08d4-44f4-9c17-06f376b33c45";
            let vacant = drafts.rewind_status_guard(&s, Some(entity), Some(&empty)).unwrap();
            let pending = json!({"phase":"unknown", "ticket":ticket, "recoveryAvailable":true});
            assert_eq!(drafts.finish_rewind_status(&vacant, Some(&pending), Some(entity), Some(&empty)), RewindStatus::Available);
            assert!(!drafts.rewind_frozen(&s));
            assert!(drafts.editor_ready(&s));
            let guard = drafts.rewind_status_guard(&s, Some(entity), Some(&empty)).unwrap();
            assert!(drafts.rewind_recovery_args(&vacant, Some(entity), Some(&empty)).is_none());
            let edited = DraftReceipt { revision: 4, text: "preserve edit".into(), ..empty.clone() };
            assert!(drafts.rewind_recovery_args(&guard, Some(entity), Some(&edited)).is_none());
            assert_eq!(drafts.rewind_recovery_args(&guard, Some(entity), Some(&empty)),
                Some(json!({"ticket":ticket, "expectedDraftRevision":4, "confirmed":true})));
            let recovered = json!({"phase":"recovered", "ticket":ticket,
                "draft":{"key":key_for(&s).unwrap().wire(), "revision":5, "present":true}});
            assert_eq!(drafts.finish_rewind_recovery(&guard, Some(&recovered), Some(entity), Some(&empty)), RewindStatus::Staged);
            assert!(!drafts.transaction_pending());
            assert!(drafts.editor_ready(&s));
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
            assert!(!drafts.transaction_pending());
            assert!(drafts.saved_exact(&s, &restored));

            // Closing retains recovery evidence with the original owner.
            let mut drafts = loaded_journal(&s, &empty);
            let guard = drafts.rewind_status_guard(&s, Some(entity), Some(&empty)).unwrap();
            assert_eq!(drafts.finish_rewind_status(&guard, Some(&pending), Some(entity), Some(&empty)), RewindStatus::Available);
            drafts.handle_event(1, &OwnerEvent::Closed { epoch:1 });
            assert!(!drafts.rewind_frozen(&s));
            assert_eq!(drafts.error(&s), Some(REWIND_UNKNOWN));
            assert!(drafts.rewind_status_guard(&s, Some(entity), Some(&empty)).is_none());
            // Quit once the event loop is running; a launch-time quit is reset on entry.
            cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
        });
    }

    #[test]
    fn sdk_text_with_nul_remains_available_to_explicit_send() {
        let s = selection();
        let editor = DraftReceipt { revision: 3, text: "before\0after".into(), attachment_ids: vec![], reference_ids: vec![] };
        let mut drafts = loaded_journal(&s, &editor);
        let edited = DraftReceipt { revision: 4, text: "new\0message".into(), ..editor.clone() };
        assert!(drafts.can_send(&s, &edited));
        assert_eq!(drafts.send(&s, &edited, || Ok(30)), Ok(30));
    }

    #[test]
    fn matched_unknown_send_keeps_the_full_draft_and_releases_the_slot() {
        let s = selection();
        let editor = DraftReceipt { revision: 3, text: "saved".into(), attachment_ids: vec![IMAGE.into()],
            reference_ids: vec![REFERENCE.into()] };
        let mut drafts = loaded_journal(&s, &editor);
        let ticket = drafts.send(&s, &editor, || Ok(8)).unwrap();
        let sent = drafts.source(&s).unwrap().sending.clone().unwrap();
        assert_eq!(sent.ticket, ticket);
        let stale = SendReceipt { epoch: sent.epoch + 1, ..sent.clone() };
        assert_eq!(drafts.acknowledge_send(&s.route, &stale, &SendOutcome::Unknown, Some(&editor)), SendAck::NotOurs);
        assert!(!drafts.can_send(&s, &editor));
        assert_eq!(drafts.acknowledge_send(&s.route, &sent, &SendOutcome::Unknown, Some(&editor)), SendAck::Unknown);
        assert!(drafts.send_unconfirmed(&s));
        assert!(drafts.can_send(&s, &editor) && drafts.editor_ready(&s));
        assert!(!drafts.source(&s).unwrap().journal.failed);
        assert!(drafts.pending_clears().is_empty());
        assert_eq!(drafts.source(&s).unwrap().journal.revision, 4);
        assert_eq!(drafts.source(&s).unwrap().journal.saved.as_ref(), Some(&content(&editor)));
    }

    #[test]
    fn accepted_send_during_save_keeps_new_text_and_media_usable() {
        let s = selection();
        let saved = DraftReceipt { revision: 1, text: "saved".into(), attachment_ids: vec![], reference_ids: vec![] };
        let sent_draft = DraftReceipt { revision: 2, text: "send now".into(), ..saved.clone() };
        let newer = DraftReceipt { revision: 3, text: "next message".into(), attachment_ids: vec![IMAGE.into()],
            reference_ids: vec![REFERENCE.into()] };
        let mut drafts = loaded_journal(&s, &saved);
        let tickets = Cell::new(20);
        let save = drafts.flush_via(&tickets, &s, &sent_draft, true, |_, _, _| Ok(())).unwrap().unwrap();
        assert!(drafts.is_pending());
        assert_eq!(drafts.send(&s, &sent_draft, || Ok(30)), Ok(30));
        let sent = drafts.source(&s).unwrap().sending.clone().unwrap();
        assert_eq!(drafts.acknowledge_send(&s.route, &sent, &SendOutcome::Accepted(None), Some(&newer)), SendAck::ClearPending);
        assert!(!drafts.transaction_pending());
        assert!(drafts.can_send(&s, &newer));
        assert!(drafts.editor_ready(&s));
        assert_eq!(drafts.error(&s), None);
        assert!(drafts.handle_event(1, &journal_reply(&s, Method::DraftsSave, save, 5, true)).is_none());
        assert_eq!(drafts.source(&s).unwrap().journal.clear.as_ref().unwrap().1, 5);
        assert!(drafts.can_send(&s, &newer));
    }

    #[test]
    fn unknown_send_preserves_an_independent_journal_failure() {
        let s = selection();
        let editor = DraftReceipt { revision: 1, text: "message".into(), attachment_ids: vec![], reference_ids: vec![] };
        let mut drafts = loaded_journal(&s, &editor);
        drafts.lock_source(&s, UNKNOWN);
        drafts.send(&s, &editor, || Ok(9)).unwrap();
        let sent = drafts.source(&s).unwrap().sending.clone().unwrap();
        assert_eq!(drafts.acknowledge_send(&s.route, &sent, &SendOutcome::Unknown, Some(&editor)), SendAck::Unknown);
        assert!(drafts.send_unconfirmed(&s));
        assert_eq!(drafts.error(&s), Some(UNKNOWN));
        assert!(drafts.can_send(&s, &editor));
    }

    #[test]
    fn journal_failures_preserve_editor_and_allow_explicit_send() {
        let s = selection();
        let saved = DraftReceipt { revision: 1, text: "saved".into(), attachment_ids: vec![], reference_ids: vec![] };
        let editor = DraftReceipt { revision: 2, text: "edited".into(), attachment_ids: vec![IMAGE.into()],
            reference_ids: vec![REFERENCE.into(), SECOND_REFERENCE.into()] };
        for reason in [NOT_DISPATCHED, READ_FAILED, CONFLICT, OCCUPIED, UNKNOWN] {
            let mut drafts = loaded_journal(&s, &saved);
            drafts.lock_source(&s, reason);
            assert!(drafts.editor_ready(&s));
            assert!(!drafts.transaction_pending());
            assert!(drafts.can_send(&s, &editor));
            assert_eq!(drafts.source(&s).unwrap().journal.saved.as_ref(), Some(&content(&saved)));
            assert!(drafts.issue_notice(&s).is_some());
            assert_eq!(drafts.send(&s, &editor, || Ok(9)), Ok(9));
            let sent = drafts.source(&s).unwrap().sending.clone().unwrap();
            assert_eq!(sent.draft, editor);
            let newer = DraftReceipt { revision: 3, text: "next message".into(),
                attachment_ids: vec![], reference_ids: vec![SECOND_REFERENCE.into()] };
            assert_eq!(drafts.acknowledge_send(&s.route, &sent, &SendOutcome::Accepted(None), Some(&newer)), SendAck::ClearPending);
            assert!(drafts.editor_ready(&s));
            assert!(drafts.can_send(&s, &newer));
            assert_eq!(drafts.error(&s), Some(reason));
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
        assert!(!drafts.needs_save(&s, &restored));
        let mut reordered = restored;
        reordered.reference_ids.reverse();
        assert!(drafts.needs_save(&s, &reordered));
        assert!(drafts.can_send(&s, &reordered));
        let removed = DraftReceipt { revision: reordered.revision + 1, text: String::new(),
            attachment_ids: Vec::new(), reference_ids: Vec::new() };
        assert!(drafts.needs_save(&s, &removed));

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
