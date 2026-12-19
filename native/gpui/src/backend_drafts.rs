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

use crate::{agent_wire::SAFE_INTEGER as SAFE, backend_chat::Selection, draft_media::DraftMedia};

mod discard;
mod handoff;
mod rewind;
mod send;

use discard::LocalDiscard;
use handoff::StagedDestination;
use rewind::{RewindDraft, RewindPhase};
use send::AcceptedClear;

pub(crate) use rewind::{RewindStatus, RewindStatusGuard};
pub use send::SendAck;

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

// Epoch correlates wire replies; this token distinguishes actual journal owners
// even when a replacement owner starts with the same epoch.
#[derive(Clone)]
struct DiscardOwner(Arc<()>);
impl PartialEq for DiscardOwner {
    fn eq(&self, other: &Self) -> bool { Arc::ptr_eq(&self.0, &other.0) }
}
impl Eq for DiscardOwner {}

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

    pub fn error(&self, s: &Selection) -> Option<&'static str> {
        self.source(s).or_else(|| self.original_local(s))?.error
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

    pub(crate) fn recovery_action(&self, s: &Selection, editor: &DraftReceipt) -> Option<&'static str> {
        let label = if self.rewind_frozen(s) { "继续恢复撤销的消息" }
            else if self.transaction_pending_for(s) { "继续草稿交接" }
            else { return None; };
        self.can_retry(s, editor).then_some(label)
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

    /// Recovery readiness for sending/persistence; reading a first draft leaves
    /// ordinary input available. Actual staged transactions are scoped separately.
    pub fn editor_ready(&self, s: &Selection) -> bool {
        !self.stopped && !self.discarding(&s.target.cwd, &s.route)
            && self.source(s).is_some_and(|a| a.staged.is_none() && a.editor_update.is_none())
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
mod tests;
