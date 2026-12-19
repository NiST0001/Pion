//! Same-session rewind status and explicit recovery into a vacant editor.
use super::*;

pub(super) struct RewindDraft {
    ticket: String,
    cas: u64,
    entity: gpui::EntityId,
    pub(super) editor: DraftReceipt,
    pub(super) phase: RewindPhase,
    pub(super) checked: bool,
    pub(super) rebind_attempt: Option<u64>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RewindPhase { Unknown { available: bool }, Staged(u64) }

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

impl BackendDrafts {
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
}
