//! A catalog click reserves selection authority without changing the displayed
//! cwd, editor or transcript. Only the original exact select ACK may adopt it.
use super::{BackendChat, ConversationTarget, Method, OwnerEvent, Path, Response,
    SAFE_INTEGER, Selection, SendReceipt, SessionRow, json, session_label};

struct Source {
    cwd: String,
    revision: u64,
    visibility: u64,
    selection: Option<Selection>,
}

pub(crate) struct CatalogOpen {
    epoch: u64,
    ticket: u64,
    source: Source,
    next: Selection,
    label: String,
    pub(crate) source_was_catalog: bool,
    generation: u64,
    resume: bool,
    retired: bool,
    source_missing: bool,
}

impl CatalogOpen {
    pub(crate) fn target(&self) -> &ConversationTarget { &self.next.target }
    pub(crate) fn source(&self) -> Option<&Selection> { self.source.selection.as_ref() }
    pub(crate) fn generation(&self) -> u64 { self.generation }
    pub(crate) fn retired(&self) -> bool { self.retired }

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
        self.catalog.session(target).filter(|row| (self.listed && row.registered) || self.drafts.get(&row.route) == Some(target))
            .map(|row| row.route.as_str())
    }

    /// Keep just the current editor binding while a click reserves the next revision.
    /// This does not confer host authority, start a load, or submit a save.
    pub(crate) fn preserves_catalog_draft(&self) -> bool {
        self.catalog_open.as_ref().is_some_and(|f| !f.retired && f.source().is_some()
            && self.owns_catalog_reservation(f))
    }

    fn catalog_selection_busy(&self) -> bool {
        // A host registration (including source recovery) or its explicit
        // hold owns selection. Runtime RPCs retain their own tickets instead.
        self.hold_host_selection || self.deferred_host_selection || self.has(Method::ConversationSelect)
    }

    pub(crate) fn catalog_host_selection_pending(&self) -> bool {
        self.catalog_open.is_some() || self.catalog_selection_busy()
    }

    pub(crate) fn catalog_source_ready(&self) -> bool {
        // As with ordinary selection, a settled read-only (foreign) or
        // unconfirmed selection may be left. Keep actual selection owners.
        self.interactive && self.available() && !self.catalog_host_selection_pending()
            && self.selection().is_none_or(|s| s.revision == self.revision)
    }

    pub(crate) fn catalog_route(&self, target: &ConversationTarget) -> Option<String> {
        if !Path::new(&target.cwd).is_absolute() || !Path::new(target.session_path.as_ref()?).is_absolute() { return None; }
        self.workbench_session_route(target)
    }

    pub(crate) fn begin_catalog_open(&mut self, target: ConversationTarget, label: &str, generation: u64,
        source_was_catalog: bool, resume: bool) -> Result<(), &'static str> {
        if !self.catalog_source_ready() || generation > SAFE_INTEGER {
            return Err("catalog source unavailable");
        }
        let route = self.catalog_route(&target).ok_or("invalid catalog route")?;
        // Leave one revision available to reconcile a retired publication.
        let revision = self.revision.checked_add(1).filter(|n| *n < SAFE_INTEGER).ok_or("selection space exhausted")?;
        let source = Source { cwd: self.cwd.clone(), revision: self.revision, visibility: self.visibility,
            selection: self.selected.clone() };
        let next = Selection { route, target, revision };
        let ticket = self.next_ticket()?;
        self.owner.borrow_mut().request(Method::ConversationSelect,
            json!({"target":next.target.wire(revision),"viewEpoch":self.epoch}), ticket)?;
        self.retire_selected_history();
        self.revision = revision;
        self.explicit_open = None;
        self.catalog_open = Some(CatalogOpen { epoch: self.epoch, ticket, source, next,
            label: session_label(label).unwrap_or_else(|| "未命名会话".into()),
            source_was_catalog, generation, resume, retired: false, source_missing: false });
        Ok(())
    }

    pub(crate) fn retire_catalog_open(&mut self, source_missing: bool) {
        if let Some(flight) = &mut self.catalog_open {
            flight.retired = true;
            flight.source_missing |= source_missing;
        }
    }

    pub(crate) fn coalesces_catalog_click(&self, target: &ConversationTarget) -> bool {
        self.catalog_open.as_ref().is_some_and(|f| f.resume && !f.retired && target == f.target()
            && !self.catalog_selection_busy() && self.owns_catalog_reservation(f)
            && self.catalog_route(target).as_deref() == Some(f.next.route.as_str()))
    }

    fn owns_catalog_reservation(&self, flight: &CatalogOpen) -> bool {
        self.epoch == flight.epoch && self.revision == flight.next.revision && self.visibility == flight.source.visibility
            && self.cwd == flight.source.cwd && self.selection() == flight.source()
    }

    /// Carry a validated first Send binding through the existing reservation.
    /// Called before replacing the displayed null target on the same route.
    pub(super) fn bind_catalog_source_allocation(&mut self, route: &str, receipt: &SendReceipt, target: &ConversationTarget) {
        if receipt.epoch != self.epoch || !self.preserves_catalog_draft() { return; }
        if let Some(source) = self.catalog_open.as_mut().and_then(|f| f.source.selection.as_mut())
            && source.route == route && source.revision == receipt.selection && source.target == receipt.target
        {
            source.target.clone_from(target);
        }
    }

    pub(crate) fn catalog_open_event(&mut self, event: &OwnerEvent, superseded: bool) -> Option<Result<Selection, &'static str>> {
        let flight = self.catalog_open.as_ref()?;
        let response = match event {
            OwnerEvent::Response(reply) if flight.owns(reply) => Some(reply),
            OwnerEvent::Rejected { ticket } if *ticket == flight.ticket => None,
            _ => return None,
        };
        let flight = self.catalog_open.take().unwrap();
        Some(if !self.owns_catalog_reservation(&flight) || !self.available() {
            Err("catalog source retired")
        } else if !superseded && response.is_some_and(|reply| flight.accepted(reply)) && !self.catalog_selection_busy()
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
            self.start_initial_history();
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
        self.activate_history(next)?;
        self.visibility = visibility;
        if self.cwd != next.target.cwd {
            self.cwd.clone_from(&next.target.cwd);
            self.listed = false;
        }
        self.list_failed = false;
        self.error = None;
        if self.catalog.session(&next.target).is_none() {
            self.catalog.put_session(SessionRow { route: next.route.clone(), label: flight.label.clone(), target: next.target.clone(),
                registered: false, mtime: None, tokens: None });
        }
        self.catalog_only = Some(next.target.clone());
        self.selected = Some(next.clone());
        self.admission.selected = true;
        // No prompt or runtime start here. The ordinary explicit resume lane
        // retains exact selection, trust/policy and real runtime ownership.
        self.explicit_open = flight.resume.then_some(next.revision);
        if let Err(error) = self.read_missing_gates() { self.error = Some(error); }
        if !flight.resume { let _ = self.refresh_state(); }
        self.start_initial_history();
        // This target came from the read-only catalog. A scoped GET is still
        // needed to grant ordinary row authority; known routes bypass this lane.
        let _ = self.refresh_list();
        Ok(())
    }

    /// Return to the exact project editor parked by an explicit Bot open.
    /// A first send can bind its UUID to a saved session while it is parked.
    pub(crate) fn restore_project_chat(&mut self, cwd: String, parked: Option<Selection>) -> Result<(), &'static str> {
        let selection = parked.map(|s| {
            let target = self.drafts.get(&s.route).filter(|t| t.cwd == cwd).cloned().unwrap_or(s.target);
            (s.route, target)
        });
        self.visibility = self.visibility.checked_add(1).ok_or("visibility space exhausted")?;
        self.cwd = cwd;
        self.listed = false;
        // A catalog-only source may still be absent from the first scoped list.
        self.catalog_only = selection.as_ref().and_then(|(_, target)| self.catalog.session(target))
            .filter(|row| !row.registered).map(|row| row.target.clone());
        self.activate(selection)?;
        if self.selection().is_some_and(|s| s.target.cwd == self.cwd && s.target.session_path.is_some()) {
            self.arm_row_open();
        }
        self.refresh_list().map(|_| ())
    }

    pub(super) fn retain_catalog_only_row(&mut self, rows: &mut Vec<SessionRow>) {
        let Some(target) = &self.catalog_only else { return; };
        let Some(scope) = self.selection().filter(|s| s.target == *target && s.target.cwd == self.cwd) else { return; };
        if rows.iter().any(|row| row.target.session_path == target.session_path) {
            self.catalog_only = None;
        } else if let Some(row) = self.catalog.session(target).filter(|row| row.route == scope.route) {
            // Only the confirmed selected row survives an ordinary GET that
            // has yet to discover it. This does not grant row-history authority.
            rows.push(SessionRow { registered: false, ..row.clone() });
        }
    }
}

#[cfg(test)]
mod tests;
