//! Transfer publication snapshots between the foreground and history workers.
use super::{BTreeSet, EarlyHistoryIndex, Entry, Frozen, HistoryBrowser, HistoryLive, HistoryPageCommit};

impl HistoryLive {
    pub(in crate::backend_chat) fn take_response_work(&mut self) -> Self {
        self.worker_deltas = Some(BTreeSet::new());
        let disk = self.disk.take_response_work();
        Self { pending_probes: self.pending_probes.take(), transfer_evidence: std::mem::take(&mut self.transfer_evidence),
            // A retired publication only needs its old rows to renew groups on reuse.
            published: self.retired_group_rows(),
            ..self.publication_snapshot(disk) }
    }

    pub(super) fn publication_snapshot(&self, disk: HistoryBrowser) -> Self {
        Self { disk, scope: self.scope.clone(), document_selection: self.document_selection, active: self.active,
            closed: self.closed, live: self.live.clone(), source_backend: self.source_backend.clone(),
            live_stamp: self.live_stamp, live_dirty: self.live_dirty, groups_retired: self.groups_retired,
            // Leave the front's Vec exclusively owned for the fast text patch.
            published: Frozen::default(), publication_prepared: false, worker_deltas: None,
            publication_deltas: None, display_revision: self.display_revision, text_run: None,
            last_changed_card_root: self.last_changed_card_root, published_live: self.published_live.clone(),
            thinking_summaries: self.thinking_summaries.clone(), costs: self.costs.clone(), assistant_errors: self.assistant_errors.clone(),
            tool_groups: self.tool_groups.clone(), tool_image_anchors: self.tool_image_anchors.clone(),
            times: self.times.clone(), user_images: self.user_images.clone(), tool_images: self.tool_images.clone(),
            keys: self.keys.clone(), disk_keys: self.disk_keys.clone(), live_keys: self.live_keys.clone(),
            serial: self.serial, bindings: self.bindings.clone(), positions: self.positions.clone(),
            disclosures: Default::default(), window_rows: self.window_rows.clone(), pending_probes: None, transfer_evidence: Vec::new() }
    }

    /// Export the small prepared preview without moving the ongoing transfer.
    pub(in crate::backend_chat) fn context_publication(&self) -> Self {
        debug_assert!(self.disk.is_context_preview());
        Self { published: self.published.to_vec().into(), publication_prepared: self.publication_prepared,
            ..self.publication_snapshot(self.disk.publication_snapshot()) }
    }
    pub(in crate::backend_chat) fn adopt_context_work(&mut self, ticket: u64, work: &mut Self) -> bool {
        if self.scope != work.scope || self.verified(work.scope.connection, work.scope.selection).is_err()
            || !self.disk.adopt_context_preview(ticket, &work.disk) { return false; }
        if work.live_changed_since(self) {
            // Rare structural live change. Reconcile only the frame-bounded
            // preview against the latest producer and current render keys.
            self.publish(false);
        } else {
            self.swap_publication(work, false);
            // Leave the delta log in place for the final worker publication.
            let deltas = self.worker_deltas.take();
            for id in deltas.iter().flatten() { self.update_live_text(id); }
            self.worker_deltas = deltas;
            self.live_dirty = false;
        }
        self.display_revision = self.display_revision.max(work.display_revision) + 1;
        true
    }
    pub(in crate::backend_chat) fn adopt_context_index(&mut self, ticket: u64, root: u64, index: EarlyHistoryIndex)
        -> Result<Option<EarlyHistoryIndex>, EarlyHistoryIndex> {
        if self.verified(self.scope.connection, self.scope.selection).is_err() { return Err(index); }
        self.disk.adopt_context_index(ticket, root, index)
    }

    pub(in crate::backend_chat) fn take_publication_work(&mut self) -> Option<Self> {
        if !self.live_dirty || !self.active || self.closed { return None; }
        self.publication_deltas = Some(BTreeSet::new());
        Some(self.publication_snapshot(self.disk.publication_snapshot()))
    }
    pub(in crate::backend_chat) fn prepare_live_publication(&mut self) { self.publish(self.disk.can_newer()); }
    pub(in crate::backend_chat) fn finish_publication_work(&mut self, work: Option<&mut Self>) -> bool {
        let deltas = self.publication_deltas.take();
        let Some(work) = work else { return false; };
        if self.verified(work.scope.connection, work.scope.selection).is_err() || self.scope != work.scope
            || !self.live_dirty || work.live_changed_since(self)
            || self.disk.completed_read_ticket() != work.disk.completed_read_ticket()
            || !self.disk.same_context_preview(&work.disk) {
            return false;
        }
        self.swap_publication(work, false);
        for id in deltas.iter().flatten() { self.update_live_text(id); }
        self.display_revision = self.display_revision.max(work.display_revision) + 1;
        self.live_dirty = false;
        // Concurrent disk work must keep any render keys first admitted here.
        self.live_stamp += 1;
        true
    }

    pub(in crate::backend_chat) fn carry_source_refresh(&mut self, front: &Self) { self.disk.carry_source_refresh(&front.disk); }
    pub(in crate::backend_chat) fn live_changed_since(&self, front: &Self) -> bool { self.live_stamp != front.live_stamp }
    pub(in crate::backend_chat) fn keep_latest_live(&mut self, front: &mut Self) -> impl Send + use<> {
        use std::mem::swap;
        let evidence = (self.source_backend != front.source_backend).then(|| self.take_evidence());
        self.disk.keep_context_index(&mut front.disk);
        // Disclosures may finish while the worker projects a page. Move the
        // front cache only when the accepted document still has that source.
        if self.disk.source_revision() == front.disk.source_revision() {
            swap(&mut self.disclosures, &mut front.disclosures);
        }
        swap(&mut self.live, &mut front.live);
        let deltas = front.worker_deltas.take();
        swap(&mut self.publication_deltas, &mut front.publication_deltas);
        if self.publication_prepared {
            debug_assert!(!self.live_changed_since(front));
            // The worker's body has a single owner. Catch up only text deltas;
            // the structural merge and all dependent tables are already ready.
            for id in deltas.iter().flatten() { self.update_live_text(id); }
        } else {
            // Nonterminal, rejected and unchanged pages preserve the actual
            // front publication. Give old Arc refs to the retired view, too:
            // assigning new refs here could free a whole branch on the pump.
            // A certified reuse can renew retired groups without replacing the rows.
            let renewed_groups = self.last_complete_reused() && !self.groups_retired
                && front.groups_retired && !self.live_changed_since(front);
            self.swap_publication(front, renewed_groups);
            swap(&mut self.source_backend, &mut front.source_backend);
            swap(&mut self.live_stamp, &mut front.live_stamp);
            swap(&mut self.live_dirty, &mut front.live_dirty);
        }
        if self.publication_prepared && self.display_revision <= front.display_revision {
            self.display_revision = front.display_revision + 1;
        } else {
            self.display_revision = self.display_revision.max(front.display_revision);
        }
        // Worker revisions belong to its own snapshot. Only the unchanged
        // front document can continue an existing text-only run.
        self.text_run = if self.publication_prepared { None } else { front.text_run };
        (evidence, deltas)
    }

    fn swap_publication(&mut self, other: &mut Self, keep_groups: bool) {
        use std::mem::swap;
        swap(&mut self.published, &mut other.published);
        if !keep_groups {
            swap(&mut self.groups_retired, &mut other.groups_retired);
            swap(&mut self.tool_groups, &mut other.tool_groups);
            swap(&mut self.tool_image_anchors, &mut other.tool_image_anchors);
        }
        swap(&mut self.published_live, &mut other.published_live);
        swap(&mut self.thinking_summaries, &mut other.thinking_summaries);
        swap(&mut self.costs, &mut other.costs);
        swap(&mut self.assistant_errors, &mut other.assistant_errors);
        swap(&mut self.times, &mut other.times);
        swap(&mut self.keys, &mut other.keys);
        swap(&mut self.disk_keys, &mut other.disk_keys);
        swap(&mut self.live_keys, &mut other.live_keys);
        swap(&mut self.serial, &mut other.serial);
        swap(&mut self.bindings, &mut other.bindings);
        swap(&mut self.positions, &mut other.positions);
    }
    fn retired_group_rows(&self) -> Frozen<Vec<Entry>> {
        if self.groups_retired { self.published.clone() } else { Frozen::default() }
    }

    /// Capture only immutable live inputs and placement metadata. Keep the
    /// disk result on the worker and leave the front's pending fence alone.
    pub(in crate::backend_chat) fn take_rebase_work(&mut self) -> impl FnOnce(&mut Self, &HistoryPageCommit) + Send + use<> {
        let deltas = self.worker_deltas.replace(BTreeSet::new());
        let live = self.live.clone();
        let source_backend = self.source_backend.clone();
        let retired_rows = self.retired_group_rows();
        let (stamp, dirty, display, groups_retired, serial) = (self.live_stamp, self.live_dirty,
            self.display_revision, self.groups_retired, self.serial);
        let costs = self.costs.clone();
        let (published_live, summaries, errors, groups, anchors, times) = (self.published_live.clone(),
            self.thinking_summaries.clone(), self.assistant_errors.clone(), self.tool_groups.clone(),
            self.tool_image_anchors.clone(), self.times.clone());
        let (keys, disk_keys, live_keys, bindings, positions) = (self.keys.clone(), self.disk_keys.clone(),
            self.live_keys.clone(), self.bindings.clone(), self.positions.clone());
        move |work, commit| {
            drop(deltas); // already part of the captured live snapshot
            work.live = live;
            work.source_backend = source_backend;
            work.live_stamp = stamp;
            work.live_dirty = dirty;
            // Converted image changes in the pending page also belong to this publication.
            work.display_revision = display + 1;
            work.groups_retired = groups_retired;
            work.publication_prepared = false;
            work.published = retired_rows;
            work.published_live = published_live;
            work.thinking_summaries = summaries;
            work.costs = costs;
            work.assistant_errors = errors;
            work.tool_groups = groups;
            work.tool_image_anchors = anchors;
            work.times = times;
            work.keys = keys;
            work.disk_keys = disk_keys;
            work.live_keys = live_keys;
            work.serial = serial;
            work.bindings = bindings;
            work.positions = positions;
            work.publish_page_work(commit);
        }
    }
}
