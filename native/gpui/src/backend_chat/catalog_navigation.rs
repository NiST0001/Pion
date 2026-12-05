//! A catalog click reserves selection authority without changing the displayed
//! cwd, editor or transcript. Only the original exact select ACK may adopt it.
use super::{BackendChat, ConversationTarget, DraftReceipt, Method, OwnerEvent, Path, Response,
    SAFE_INTEGER, Selection, SessionRow, Value, json, session_label};

struct Source {
    cwd: String,
    revision: u64,
    visibility: u64,
    selection: Option<Selection>,
    generation: u64,
}

impl Source {
    fn wire(&self) -> Value {
        json!({"cwd":self.cwd, "selectionRevision":self.revision, "generation":self.generation,
            "target":self.selection.as_ref().map(|s| s.target.wire(s.revision))})
    }
}

pub(crate) struct CatalogOpen {
    epoch: u64,
    ticket: u64,
    source: Source,
    next: Selection,
    label: String,
    pub(crate) draft: Option<DraftReceipt>,
    pub(crate) source_was_catalog: bool,
    resume: bool,
    retired: bool,
    source_missing: bool,
}

impl CatalogOpen {
    pub(crate) fn target(&self) -> &ConversationTarget { &self.next.target }
    pub(crate) fn source(&self) -> Option<&Selection> { self.source.selection.as_ref() }
    pub(crate) fn generation(&self) -> u64 { self.source.generation }

    fn owns(&self, reply: &Response) -> bool {
        reply.connection_epoch == self.epoch && reply.ticket == self.ticket && reply.method == Method::ConversationSelect
    }

    fn accepted(&self, reply: &Response) -> bool {
        self.owns(reply) && !self.retired && reply.result.as_ref().is_ok_and(|value|
            value["phase"] == "accepted" && value["target"] == self.next.target.wire(self.next.revision))
    }
}

impl BackendChat {
    pub(crate) fn catalog_open(&self) -> Option<&CatalogOpen> { self.catalog_open.as_ref() }

    pub(crate) fn session_selection_pending(&self) -> bool {
        self.selection().is_some_and(|selection| self.pending.values().any(|pending|
            pending.method == Method::ConversationSelect && pending.scope.as_ref() == Some(selection) && self.current(pending)))
    }

    /// Exact known rows keep the existing same-cwd selection and unread path.
    pub(crate) fn ordinary_catalog_route(&self, target: &ConversationTarget) -> Option<&str> {
        if target.cwd != self.cwd || target.session_path.is_none() { return None; }
        self.rows.iter().find(|row| row.target == *target && !row.route.starts_with("pending:")
            && ((self.listed && row.registered) || self.drafts.get(&row.route) == Some(target)))
            .map(|row| row.route.as_str())
    }

    /// Keep just the current editor binding while a click reserves the next revision.
    /// This does not confer host authority, start a load, or submit a save.
    pub(crate) fn preserves_catalog_draft(&self) -> bool {
        self.catalog_open.as_ref().is_some_and(|f| !f.retired && f.source().is_some()
            && self.owns_catalog_reservation(f))
    }

    fn catalog_runtime_available(&self) -> bool {
        !self.hold_host_selection && !self.deferred_host_selection && !self.mutation_pending()
            && !self.send_unknown() && !self.stop_unknown() && !self.resume_unknown()
            && !self.queue_edit.in_flight() && self.queue_edit_recovery().is_none()
            && self.workbench_plan.is_empty() && self.expected_resume_backend.is_none()
            // 'busy()' is display-authority gated; the reservation hides that
            // authority, so use the actual last runtime observations here.
            && self.streaming != Some(true) && !self.waiting_send()
    }

    pub(crate) fn catalog_source_ready(&self) -> bool {
        self.interactive && self.available() && self.catalog_open.is_none() && self.catalog_runtime_available()
            && !self.has(Method::ConversationSelect)
            && self.selection().is_none_or(|s| self.selected_on_host() && s.target.cwd == self.cwd
                && (s.target.session_path.is_none() || self.turn_runtime_settled()))
    }

    fn catalog_route(&self, target: &ConversationTarget) -> Option<String> {
        if !target.valid() || !Path::new(&target.cwd).is_absolute() { return None; }
        let path = target.session_path.as_ref().filter(|p| Path::new(p).is_absolute())?;
        let id = target.session_id.as_ref()?;
        // A positive active-list identity at this path supersedes catalog aliases.
        if self.listed && self.rows.iter().any(|row| row.registered && row.target.cwd == self.cwd
            && row.target.session_path.as_ref() == Some(path) && row.target != *target) { return None; }
        // Reuse normal, including allocated, route identity. Read-only pending
        // projection rows and their keys are never a source of writable scope.
        let route = self.rows.iter().find(|row| row.target == *target && !row.route.starts_with("pending:"))
            .map_or_else(|| format!("session:{path}\0{id}"), |row| row.route.clone());
        self.rows.iter().all(|row| row.route != route || row.target == *target).then_some(route)
    }

    pub(crate) fn begin_catalog_open(&mut self, target: ConversationTarget, label: &str, generation: u64,
        draft: Option<DraftReceipt>, source_was_catalog: bool, resume: bool) -> Result<(), &'static str> {
        if !self.catalog_source_ready() || self.selection().is_some() != draft.is_some()
            || draft.as_ref().is_some_and(|d| !d.text.is_empty() || !d.attachment_ids.is_empty() || !d.reference_ids.is_empty())
            || !(1..=SAFE_INTEGER).contains(&generation) {
            return Err("catalog source unavailable");
        }
        let route = self.catalog_route(&target).ok_or("invalid catalog route")?;
        // Leave one revision available to reconcile a retired publication.
        let revision = self.revision.checked_add(1).filter(|n| *n < SAFE_INTEGER).ok_or("selection space exhausted")?;
        let source = Source { cwd: self.cwd.clone(), revision: self.revision, visibility: self.visibility,
            selection: self.selected.clone(), generation };
        let next = Selection { route, target, revision };
        let ticket = self.next_ticket()?;
        self.owner.borrow_mut().request(Method::ConversationSelect,
            json!({"target":next.target.wire(revision),"viewEpoch":self.epoch,"catalogSource":source.wire()}), ticket)?;
        self.revision = revision;
        self.explicit_open = None;
        self.catalog_open = Some(CatalogOpen { epoch: self.epoch, ticket, source, next,
            label: session_label(label).unwrap_or_else(|| "未命名会话".into()), draft,
            source_was_catalog, resume, retired: false, source_missing: false });
        Ok(())
    }

    pub(crate) fn retire_catalog_open(&mut self, source_missing: bool) {
        if let Some(flight) = &mut self.catalog_open {
            flight.retired = true;
            flight.source_missing |= source_missing;
        }
    }

    fn owns_catalog_reservation(&self, flight: &CatalogOpen) -> bool {
        self.epoch == flight.epoch && self.revision == flight.next.revision && self.visibility == flight.source.visibility
            && self.cwd == flight.source.cwd && self.selection() == flight.source()
    }

    pub(crate) fn catalog_open_event(&mut self, event: &OwnerEvent) -> Option<Result<Selection, &'static str>> {
        let flight = self.catalog_open.as_ref()?;
        let response = match event {
            OwnerEvent::Response(reply) if flight.owns(reply) => Some(reply),
            OwnerEvent::Rejected { ticket } if *ticket == flight.ticket => None,
            _ => return None,
        };
        let flight = self.catalog_open.take().unwrap();
        Some(if !self.owns_catalog_reservation(&flight) || !self.available() {
            Err("catalog source retired")
        } else if response.is_some_and(|reply| flight.accepted(reply)) && self.catalog_runtime_available()
            && self.catalog_route(&flight.next.target).as_deref() == Some(flight.next.route.as_str())
            && self.commit_catalog_open(&flight).is_ok()
        {
            Ok(flight.next)
        } else {
            // G1 emits this error before calling the service. All other
            // transport errors may have followed a real host publication.
            let never_dispatched = response.is_none_or(|reply|
                reply.result.as_ref().err().is_some_and(|error| error == "operation-busy"));
            self.recover_catalog_source(flight, never_dispatched);
            Err("catalog selection not confirmed")
        })
    }

    fn recover_catalog_source(&mut self, flight: CatalogOpen, never_dispatched: bool) {
        if never_dispatched && !flight.source_missing {
            self.revision = flight.source.revision;
            if self.session_path().is_some() { self.refresh_state_now(); }
            return;
        }
        // A discarded ACK may already have changed host selection. Reconcile
        // only the captured source at a strictly newer revision. None only
        // registers host retirement at the original cwd; no UUID/editor is made.
        let source = flight.source.selection.filter(|_| !flight.source_missing)
            .map(|s| (s.route, s.target));
        if let Err(error) = self.activate(source) { self.error = Some(error); }
    }

    fn commit_catalog_open(&mut self, flight: &CatalogOpen) -> Result<(), &'static str> {
        let next = &flight.next;
        // Fence earlier GETs, including an older same-cwd list that did not
        // know this exact row. Keep other worktrees' rows and history caches.
        let visibility = self.visibility.checked_add(1).ok_or("visibility space exhausted")?;
        self.retire_display();
        Self::activate_history(&mut self.history, next, self.epoch)?;
        self.visibility = visibility;
        if self.cwd != next.target.cwd {
            self.cwd.clone_from(&next.target.cwd);
            self.listed = false;
            self.list_revision = None;
        }
        self.list_failed = false;
        self.list_push = None;
        self.error = None;
        if !self.rows.iter().any(|row| row.route == next.route && row.target == next.target) {
            self.rows.push(SessionRow { route: next.route.clone(), label: flight.label.clone(), target: next.target.clone(),
                registered: false, mtime: None, total_tokens: None });
            self.route_catalog_revision = self.route_catalog_revision.saturating_add(1);
        }
        self.catalog_only = Some(next.target.clone());
        self.selected = Some(next.clone());
        self.admission.selected = true;
        // No prompt or runtime start here. The ordinary explicit resume lane
        // still requires exact history, trust/policy and a real absent runtime.
        self.explicit_open = flight.resume.then_some(next.revision);
        if let Err(error) = self.read_missing_gates() { self.error = Some(error); }
        let _ = self.refresh_state();
        self.start_initial_history();
        // This target came from the read-only catalog. A scoped GET is still
        // needed to grant ordinary row authority; known routes bypass this lane.
        let _ = self.refresh_list();
        Ok(())
    }

    pub(super) fn retain_catalog_only_row(&mut self, rows: &mut Vec<SessionRow>) {
        let Some(target) = &self.catalog_only else { return; };
        let Some(scope) = self.selection().filter(|s| s.target == *target && s.target.cwd == self.cwd) else { return; };
        if rows.iter().any(|row| row.target.session_path == target.session_path) {
            self.catalog_only = None;
        } else if let Some(row) = self.rows.iter().find(|row| row.route == scope.route && row.target == *target) {
            // Only the confirmed selected row survives an ordinary GET that
            // has yet to discover it. This does not grant row-history authority.
            rows.push(row.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, rc::Rc};
    use super::super::ReadOnlyOwner;

    fn blank() -> BackendChat {
        BackendChat::new(Rc::new(RefCell::new(ReadOnlyOwner::new_interactive(7))), "/start".into()).unwrap()
    }

    fn target(cwd: &str, id: &str) -> ConversationTarget {
        ConversationTarget {
            cwd: cwd.into(), session_path: Some(format!("/sdk/{id}.jsonl")), session_id: Some(id.into()),
        }
    }

    fn reserve(chat: &mut BackendChat, target: ConversationTarget, ticket: u64) -> CatalogOpen {
        let source = Source { cwd: chat.cwd.clone(), revision: chat.revision, visibility: chat.visibility,
            selection: chat.selected.clone(), generation: 19 };
        let route = chat.catalog_route(&target).unwrap();
        let next = Selection { target, route, revision: chat.advance().unwrap() };
        CatalogOpen { epoch: chat.epoch, ticket, source, next, label: "同名".into(),
            draft: None, source_was_catalog: false, resume: true, retired: false, source_missing: false }
    }

    fn receipt(flight: &CatalogOpen) -> Response {
        Response { connection_epoch: flight.epoch, ticket: flight.ticket, id: flight.ticket, method: Method::ConversationSelect,
            result: Ok(json!({"phase":"accepted", "target":flight.next.target.wire(flight.next.revision)})) }
    }

    #[test]
    fn blank_source_recovers_without_draft_and_exact_ack_opens_missing_list_row() {
        let mut chat = blank();
        let other = target("/other", "second");
        let flight = reserve(&mut chat, other.clone(), 1);
        assert_eq!(flight.source.wire(), json!({"cwd":"/start", "selectionRevision":0, "target":null, "generation":19}));
        chat.catalog_open = Some(flight);
        chat.accept_list(&json!([{"path":"/sdk/local.jsonl", "id":"local", "projectCwd":"/start", "name":"同名"}])).unwrap();
        assert!(chat.selection().is_none(), "startup list must not steal the reservation");
        let flight = chat.catalog_open.take().unwrap();
        chat.recover_catalog_source(flight, false);
        assert_eq!(chat.revision, 2);
        assert_eq!(chat.cwd(), "/start");
        assert!(chat.selection().is_none() && chat.drafts.is_empty() && chat.explicit_open.is_none());
        // Synthetic positive select publication; the owner remains Dormant (no I/O).
        let flight = reserve(&mut chat, other.clone(), 3);
        assert!(chat.owns_catalog_reservation(&flight) && flight.accepted(&receipt(&flight)));
        chat.commit_catalog_open(&flight).unwrap();
        assert_eq!(chat.cwd(), other.cwd.as_str());
        assert_eq!(chat.selection(), Some(&flight.next));
        assert!(chat.history().is_some() && chat.drafts.is_empty());
        assert!(!chat.can_resume());
        chat.accept_list(&json!({"cwd":"/other", "sessions":[]})).unwrap();
        assert_eq!(chat.selection(), Some(&flight.next));
        assert!(chat.rows.iter().any(|r| r.target.cwd == "/start"));
        chat.accept_list(&json!([{"path":"/sdk/second.jsonl", "id":"replacement", "projectCwd":"/other", "name":"同名"}])).unwrap();
        assert!(chat.selection().is_none() && chat.explicit_open.is_none());
    }

    #[test]
    fn equal_list_receipt_survives_same_cwd_selection_without_a_route_revision() {
        let mut chat = blank();
        let mut value = json!([
            {"path":"/sdk/a.jsonl", "id":"a", "projectCwd":"/start", "name":"A", "sidebarRevision":1},
            {"path":"/sdk/b.jsonl", "id":"b", "projectCwd":"/start", "name":"B", "sidebarRevision":1}
        ]);
        chat.accept_list(&value).unwrap();
        let revision = chat.route_catalog_revision();
        let b = chat.ordinary_catalog_route(&target("/start", "b")).unwrap().to_owned();
        let visibility = chat.visibility;
        chat.open_session_row(&b).unwrap();
        assert_eq!(chat.visibility, visibility);
        assert_eq!(chat.route(), Some(b.as_str()));
        assert_eq!(chat.explicit_open, Some(chat.selection_revision()));
        value[0]["sidebarRevision"] = json!(2);
        value[1]["sidebarRevision"] = json!(2);
        chat.accept_list(&value).unwrap();
        assert_eq!(chat.route_catalog_revision(), revision);
        assert_eq!(chat.list_revision, Some(2));
        assert_eq!(chat.route(), Some(b.as_str()));
        value[0]["id"] = json!("replacement");
        value[0]["sidebarRevision"] = json!(3);
        value[1]["sidebarRevision"] = json!(3);
        chat.accept_list(&value).unwrap();
        assert_eq!(chat.route_catalog_revision(), revision + 1);
        assert!(chat.ordinary_catalog_route(&target("/start", "a")).is_none());
        assert_eq!(chat.route(), Some(b.as_str()));
    }

    #[test]
    fn row_menu_catalog_selection_keeps_runtime_dormant() {
        let mut chat = blank();
        chat.interactive = true;
        let mut flight = reserve(&mut chat, target("/other", "second"), 1);
        flight.resume = false;
        assert!(flight.accepted(&receipt(&flight)));
        chat.commit_catalog_open(&flight).unwrap();
        assert_eq!(chat.selection(), Some(&flight.next));
        assert!(chat.explicit_open.is_none(), "organizer selection must leave runtime startup unarmed");
    }

    #[test]
    fn saved_source_stays_current_until_exact_cross_project_ack() {
        let mut chat = blank();
        let local = target("/start", "first");
        chat.accept_list(&json!([{"path":"/sdk/first.jsonl", "id":"first", "projectCwd":"/start", "name":"同名"}])).unwrap();
        let first = chat.selection().unwrap().clone();
        assert_eq!(chat.ordinary_catalog_route(&local), Some(first.route.as_str()));
        let mut alias = local.clone();
        alias.session_id = Some("other-id".into());
        assert!(chat.ordinary_catalog_route(&alias).is_none() && chat.catalog_route(&alias).is_none());

        let other = target("/other", "second");
        let flight = reserve(&mut chat, other.clone(), 2);
        assert_eq!(flight.source.wire(), json!({"cwd":"/start", "selectionRevision":first.revision,
            "target":first.target.wire(first.revision), "generation":19}));
        assert_eq!(chat.selection(), Some(&first));
        assert_eq!(chat.cwd(), "/start");
        let ack = receipt(&flight);
        chat.catalog_open = Some(flight);
        // A pump turn without the ACK keeps the source editor bound without granting draft authority.
        assert!(chat.preserves_catalog_draft());
        assert!(!chat.draft_selection_ready());
        let flight = chat.catalog_open.take().unwrap();
        assert!(chat.owns_catalog_reservation(&flight) && flight.accepted(&ack));
        chat.commit_catalog_open(&flight).unwrap();
        assert!(!chat.preserves_catalog_draft());
        assert_eq!(chat.selection(), Some(&flight.next));
        assert_eq!(chat.cwd(), "/other");
        assert!(chat.ordinary_catalog_route(&local).is_none());
    }

    #[test]
    fn stale_or_wrong_ack_cannot_reacquire_equal_catalog_target() {
        let mut chat = blank();
        let a = target("/another", "a");
        let old = reserve(&mut chat, a.clone(), 1);
        let old_receipt = receipt(&old);
        let b = reserve(&mut chat, target("/third", "b"), 2);
        assert_ne!(b.next.route, old.next.route);
        let mut new = reserve(&mut chat, a, 3);
        assert_ne!(new.next.revision, old.next.revision);
        assert!(!new.accepted(&old_receipt));
        let mut wrong = receipt(&new);
        wrong.connection_epoch += 1;
        assert!(!new.accepted(&wrong));
        let mut wrong = receipt(&new);
        wrong.result.as_mut().unwrap()["target"]["sessionId"] = json!("replaced");
        assert!(!new.accepted(&wrong));
        let accepted = receipt(&new);
        assert!(new.accepted(&accepted));
        new.retired = true;
        assert!(!new.accepted(&accepted));
        assert_eq!(chat.cwd(), "/start");
        assert!(chat.selection().is_none());
    }
}
