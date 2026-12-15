//! The physical page and the verified live transcript have independent lifetimes.
//! HistoryBrowser continues to own requests, navigation and physical SDK anchors.
use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
    ops::Deref,
    sync::Arc,
};

use gpui::RenderImage;
use pion_native_dev::{
    agent_wire::{ReadMethod, Response, request_headroom},
    chat_state::{ChatScope, ChatState, Entry, EntryId, Frozen, Role, ThinkingSummary},
    conversation_time::MessageTime,
    history_browser::{EarlyHistoryIndex, HistoryAction, HistoryBrowser, HistoryRequest, HistoryTarget},
    history_projection::{ProjectedUserImages, ToolCallReceipt},
    live_projection::{LiveError, LiveOutcome, LiveProjection},
    tool_activity::{ToolActivityCall, ToolActivityGroup, ToolActivitySummary, ToolStatus},
    turn_file_changes::TurnFileChanges,
};
use serde_json::{Value, json};

#[path = "history_live/window_rows.rs"]
mod window_rows;

#[derive(Clone)]
pub struct HistoryUserImage {
    pub part_index: u64,
    pub thumbnail: Option<Arc<RenderImage>>,
}

#[derive(Clone)]
pub struct HistoryUserImages {
    pub page_ticket: u64,
    pub items: Vec<HistoryUserImage>,
    pub omitted: u64,
}

impl HistoryUserImages {
    pub(super) fn from_page(page_ticket: u64, images: ProjectedUserImages) -> Self {
        let items = images.items.into_iter().map(|item| HistoryUserImage {
            part_index: item.part_index,
            thumbnail: item.thumbnail.and_then(|preview| preview.into_bgra())
                .map(|buffer| Arc::new(RenderImage::new([image::Frame::new(buffer)]))),
        }).collect();
        Self { page_ticket, items, omitted: images.omitted }
    }
}

#[derive(Clone)]
struct HistoryToolImages {
    assistant: EntryId,
    call_id: String,
    tool_name: Option<String>,
    slots: HistoryUserImages,
}

#[derive(Clone, PartialEq, Eq)]
struct PublishedKey {
    key: u64,
    unique_disk_user: bool,
}

pub struct HistoryLive {
    disk: HistoryBrowser,
    scope: ChatScope,
    /// The selection that created this resident document, for local disclosures only.
    pub(crate) document_selection: u64,
    active: bool,
    closed: bool,
    live: Option<(LiveProjection, Arc<ChatState>)>,
    source_backend: Option<String>,
    published: Frozen<Vec<Entry>>,
    publication_prepared: bool,
    // A projected text delta leaves placement, keys and receipts intact.
    worker_deltas: Option<BTreeSet<EntryId>>,
    publication_deltas: Option<BTreeSet<EntryId>>,
    live_dirty: bool,
    live_stamp: u64,
    groups_retired: bool,
    display_revision: u64,
    text_run: Option<(u64, u64, u64)>,
    /// Content witness only. Settlement and image access use the current disk ticket.
    last_changed_card_root: Option<u64>,
    /// Exact live render key -> admitted publication slot, rebuilt on structural publication.
    published_live: Frozen<BTreeMap<u64, usize>>,
    thinking_summaries: Frozen<BTreeMap<EntryId, ThinkingSummary>>,
    costs: Frozen<BTreeMap<EntryId, pion_native_dev::chat_state::MessageCost>>,
    assistant_errors: Frozen<BTreeMap<EntryId, &'static str>>,
    tool_groups: Frozen<Vec<ToolActivityGroup>>,
    /// Result SDK ID -> call ID -> unique published group slot (None on conflict).
    tool_image_anchors: Frozen<BTreeMap<String, BTreeMap<String, Option<usize>>>>,
    times: Frozen<BTreeMap<EntryId, MessageTime>>,
    user_images: Frozen<BTreeMap<EntryId, HistoryUserImages>>,
    tool_images: Frozen<BTreeMap<String, HistoryToolImages>>,
    keys: Frozen<BTreeMap<EntryId, PublishedKey>>,
    disk_keys: Frozen<BTreeMap<String, u64>>,
    live_keys: Frozen<BTreeMap<u64, u64>>,
    serial: u64,
    /// Retain proven bindings across pages. Positions belong to one disk revision.
    bindings: Frozen<BTreeMap<u64, String>>,
    positions: Frozen<BTreeMap<String, Option<u64>>>,
    pub(super) output_ticket: Option<u64>,
    window_rows: window_rows::WindowRows,
    pending_probes: Option<PageProbes>,
    transfer_evidence: Vec<PageEvidence>,
}

pub(super) struct HistoryPageCommit {
    pub(super) context: bool,
    evidence: Vec<PageEvidence>,
    new_revision: bool,
    source_backend: Option<String>,
}

impl Deref for HistoryLive {
    type Target = HistoryBrowser;
    fn deref(&self) -> &Self::Target {
        &self.disk
    }
}

impl HistoryLive {
    pub fn new(target: HistoryTarget, epoch: u64, selection: u64) -> Result<Self, &'static str> {
        Self::with_disk(HistoryBrowser::new_complete(target, epoch, selection)?, epoch, selection)
    }

    pub(super) fn new_windowed(target: HistoryTarget, epoch: u64, selection: u64) -> Result<Self, &'static str> {
        Self::with_disk(HistoryBrowser::new_windowed(target, epoch, selection)?, epoch, selection)
    }

    fn with_disk(disk: HistoryBrowser, epoch: u64, selection: u64) -> Result<Self, &'static str> {
        let target = disk.target();
        let scope = ChatScope {
            connection: epoch,
            selection,
            backend: epoch,
            branch: epoch,
            cwd: target.cwd.clone(),
            session_path: target.session_path.clone(),
        };
        Ok(Self {
            disk,
            scope,
            document_selection: selection,
            active: true,
            closed: false,
            live: None,
            source_backend: None,
            published: Frozen::default(),
            publication_prepared: false,
            worker_deltas: None,
            publication_deltas: None,
            live_dirty: false,
            live_stamp: 0,
            groups_retired: false,
            display_revision: 0, text_run: None,
            last_changed_card_root: None,
            published_live: Frozen::default(),
            thinking_summaries: Frozen::default(), costs: Frozen::default(),
            assistant_errors: Frozen::default(),
            tool_groups: Frozen::default(),
            tool_image_anchors: Frozen::default(),
            times: Frozen::default(),
            user_images: Frozen::default(),
            tool_images: Frozen::default(),
            keys: Frozen::default(),
            disk_keys: Frozen::default(),
            live_keys: Frozen::default(),
            serial: 0,
            bindings: Frozen::default(),
            positions: Frozen::default(),
            output_ticket: None, window_rows: Default::default(),
            pending_probes: None,
            transfer_evidence: Vec::new(),
        })
    }
    pub fn activate(&mut self, epoch: u64, selection: u64) -> Result<(), &'static str> {
        self.disk.activate(epoch, selection)?;
        self.output_ticket = None;
        if !self.disk.is_complete_mode() && self.disk.loaded() { self.disk.invalidate_source(); }
        self.retire_page_images();
        if let Some((projection, _)) = &mut self.live {
            projection.retire();
        }
        if self.scope.connection != epoch {
            self.times.clear();
        }
        self.scope.connection = epoch;
        self.scope.selection = selection;
        self.scope.backend = epoch;
        self.scope.branch = epoch;
        self.active = true;
        self.closed = false;
        self.source_backend = None;
        // Retire old live tool activity without walking the complete branch
        // on selection. The next accepted projection renews the groups.
        self.groups_retired = true;
        self.display_revision += 1;
        Ok(())
    }
    pub fn set_active(&mut self, active: bool) {
        self.disk.set_active(active);
        self.active = active;
        if !active {
            self.live_dirty = false;
            self.retire_page_images();
            self.source_backend = None;
            if let Some((projection, _)) = &mut self.live { projection.retire(); }
        }
    }
    pub(super) fn take_closed(&mut self, epoch: u64) -> impl Send + use<> {
        let disk = self.disk.take_closed(epoch);
        let live = (self.scope.connection == epoch).then(|| {
            self.closed = true;
            self.last_changed_card_root = None;
            (self.take_page_images(), self.worker_deltas.take(), self.live.take())
        });
        (disk, live)
    }
    pub fn begin(
        &mut self,
        action: HistoryAction,
        ticket: u64,
    ) -> Result<HistoryRequest, &'static str> {
        let continuing = matches!(&action, HistoryAction::Continue);
        let mut request = self.disk.begin(action, ticket)?;
        if !self.disk.is_complete_mode() { request.params["windowed"] = json!(true); }
        if !continuing { self.transfer_evidence.clear(); }
        if request.method == ReadMethod::HistoryPage {
            let windowed = !self.disk.is_complete_mode();
            if windowed { request.params["windowKeys"] = json!([]); }
            request.params["liveProbes"] = json!([]);
            self.pending_probes = Some(self.probe_keys(&mut request));
            if windowed { self.window_rows.offer(&mut request.params); }
        }
        Ok(request)
    }
    /// Build the exact same request without reserving a display ticket.
    pub(super) fn lookahead(&self, action: HistoryAction, ticket: u64) -> Option<HistoryRequest> {
        self.publication_snapshot(self.disk.publication_snapshot()).begin(action, ticket).ok()
    }
    /// Pump after an accepted nonterminal chunk, using the parent's next ticket.
    /// A frozen transfer reuses the previous probes until the live source changes.
    pub fn load_continuation(&mut self, ticket: u64) -> Result<HistoryRequest, &'static str> {
        self.begin(HistoryAction::Continue, ticket)
    }
    pub fn invalidate_source(&mut self) {
        self.disk.invalidate_source();
        if !self.disk.pending() { self.retire_evidence(); }
    }
    #[cfg(test)]
    fn admission_failed(&mut self, ticket: u64) { drop(self.take_admission_failure(ticket)); }
    pub(super) fn take_admission_failure(&mut self, ticket: u64) -> impl Send + use<> {
        let evidence = if self.pending_probes.as_ref().is_some_and(|probes| probes.ticket == ticket) {
            self.pending_probes = None;
            std::mem::take(&mut self.transfer_evidence)
        } else { Vec::new() };
        (self.disk.take_admission_failure(ticket), evidence)
    }
    pub(super) fn fail_work(&mut self, ticket: u64) {
        self.worker_deltas = None;
        self.disk.fail_work(ticket);
    }
    fn take_evidence(&mut self) -> (Option<PageProbes>, Vec<PageEvidence>) {
        (self.pending_probes.take(), std::mem::take(&mut self.transfer_evidence))
    }
    fn retire_evidence(&mut self) { drop(self.take_evidence()); }
    fn retire_page_images(&mut self) {
        self.last_changed_card_root = None;
        // Keep derived pixels for retained slots or a certified prefix. The disk retires
        // its page ticket on hide/activate, so accessors expose none until the
        // next logical root commits and retickets the retained prefix.
        self.retire_evidence();
        if !self.user_images.is_empty() || !self.tool_images.is_empty() { self.display_revision += 1; }
    }
    fn take_page_images(&mut self) -> impl Send + use<> {
        if !self.user_images.is_empty() || !self.tool_images.is_empty() { self.display_revision += 1; }
        (std::mem::take(&mut self.user_images), std::mem::take(&mut self.tool_images), self.take_evidence())
    }
    pub(super) fn interrupt_read(&mut self) -> impl Send + use<> {
        self.disk.preserve_interrupted_refresh();
        self.abandon_read()
    }
    pub(super) fn abandon_read(&mut self) -> impl Send + use<> {
        (self.disk.abandon_read(), self.take_evidence(), self.worker_deltas.take())
    }
    pub(super) fn fail_continuation(&mut self, root: u64, error: &'static str) -> impl Send + use<> {
        self.publication_prepared = false;
        (self.disk.fail_continuation(root, error), self.take_evidence(), self.worker_deltas.take())
    }
    pub(super) fn take_response_work(&mut self) -> Self {
        self.worker_deltas = Some(BTreeSet::new());
        let disk = self.disk.take_response_work();
        Self { pending_probes: self.pending_probes.take(), transfer_evidence: std::mem::take(&mut self.transfer_evidence),
            // A retired publication only needs its old rows to renew groups on reuse.
            published: self.retired_group_rows(),
            ..self.publication_snapshot(disk) }
    }
    fn publication_snapshot(&self, disk: HistoryBrowser) -> Self {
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
            output_ticket: self.output_ticket, window_rows: self.window_rows.clone(), pending_probes: None, transfer_evidence: Vec::new() }
    }
    /// Export the small prepared preview without moving the ongoing transfer.
    pub(super) fn context_publication(&self) -> Self {
        debug_assert!(self.disk.is_context_preview());
        Self { published: self.published.to_vec().into(), publication_prepared: self.publication_prepared,
            ..self.publication_snapshot(self.disk.publication_snapshot()) }
    }
    pub(super) fn adopt_context_work(&mut self, ticket: u64, work: &mut Self) -> bool {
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
    pub(super) fn adopt_context_index(&mut self, ticket: u64, root: u64, index: EarlyHistoryIndex)
        -> Result<Option<EarlyHistoryIndex>, EarlyHistoryIndex> {
        if self.verified(self.scope.connection, self.scope.selection).is_err() { return Err(index); }
        self.disk.adopt_context_index(ticket, root, index)
    }
    pub(super) fn take_publication_work(&mut self) -> Option<Self> {
        if !self.live_dirty || !self.active || self.closed { return None; }
        self.publication_deltas = Some(BTreeSet::new());
        Some(self.publication_snapshot(self.disk.publication_snapshot()))
    }
    pub(super) fn prepare_live_publication(&mut self) { self.publish(self.disk.can_newer()); }
    pub(super) fn finish_publication_work(&mut self, work: Option<&mut Self>) -> bool {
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
    pub(super) fn carry_source_refresh(&mut self, front: &Self) { self.disk.carry_source_refresh(&front.disk); }
    pub(super) fn live_changed_since(&self, front: &Self) -> bool { self.live_stamp != front.live_stamp }
    pub(super) fn keep_latest_live(&mut self, front: &mut Self) -> impl Send + use<> {
        use std::mem::swap;
        let evidence = (self.source_backend != front.source_backend).then(|| self.take_evidence());
        self.disk.keep_context_index(&mut front.disk);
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
    pub(super) fn take_rebase_work(&mut self) -> impl FnOnce(&mut Self, &HistoryPageCommit) + Send + use<> {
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
    pub fn receive_preserving(&mut self, response: Response, anchor: Option<&str>) -> bool {
        self.receive_work(response, anchor).0
    }
    pub(super) fn receive_work(&mut self, mut response: Response, anchor: Option<&str>) -> (bool, Option<HistoryPageCommit>) {
        let is_page = response.method == ReadMethod::HistoryPage;
        let ticket = response.ticket;
        let owned = self.disk.owns_response(&response);
        let window = if owned && is_page && !self.disk.is_complete_mode() {
            match response.result.as_mut().ok().map(|value| self.window_rows.expand(value)).transpose() {
                Ok(window) => window.flatten(),
                Err(error) => { response.result = Err(error.into()); None }
            }
        } else { None };
        let evidence = if owned && is_page {
            let probes = self.pending_probes.take().filter(|probes| probes.ticket == response.ticket);
            probes.as_ref().zip(response.result.as_ref().ok().filter(|value| value.get("context").is_none()))
                .map(|(probes, value)| PageEvidence::read(value, probes, self.disk.is_complete_mode()))
        } else { None };
        let previous = self.disk.source_revision().map(str::to_owned);
        let had_image_ticket = self.disk.image_page_ticket().is_some();
        if !self.disk.receive_preserving(response, anchor) {
            if owned && self.disk.has_context_preview_from(ticket) && self.disk.has_continuation() {
                let commit = HistoryPageCommit { context: true, evidence: Vec::new(), new_revision: false,
                    source_backend: self.source_backend.clone() };
                self.publish_page_work(&commit);
                return (false, Some(commit));
            }
            if owned {
                self.publication_prepared = false;
                if self.disk.has_continuation() {
                    if let Some(evidence) = evidence { self.transfer_evidence.push(evidence); }
                } else { self.transfer_evidence.clear(); }
            }
            return (false, None);
        }
        if is_page {
            if let Some(window) = window { self.window_rows.accept(window); }
            if let Some(evidence) = evidence { self.transfer_evidence.push(evidence); }
            let commit = self.finish_page(previous.as_deref() != self.disk.source_revision(), had_image_ticket);
            return (true, Some(commit));
        }
        (true, None)
    }
    pub(super) fn restore_run(&mut self, ticket: u64, position: u64, anchor: Option<&str>) -> Option<HistoryPageCommit> {
        self.pending_probes = None;
        self.disk.receive_retained(ticket, position, anchor).then(|| self.finish_page(false, true))
    }
    fn finish_page(&mut self, new_revision: bool, had_image_ticket: bool) -> HistoryPageCommit {
        let prefix = self.disk.accepted_prefix();
        let previous_image_counts = (self.user_images.len(), self.tool_images.len());
        if self.disk.is_complete_mode() || new_revision {
            self.user_images.retain(|id, _| matches!(id, EntryId::Sdk(id) if self.disk.physical_position(id).is_some_and(|p| p < prefix)));
            self.tool_images.retain(|id, _| self.disk.physical_position(id).is_some_and(|p| p < prefix));
        }
        if !self.disk.is_complete_mode() && (new_revision || self.output_ticket.is_none()) {
            self.output_ticket = self.disk.completed_read_ticket();
        }
        if let Some(page_ticket) = self.disk.image_page_ticket() {
            for images in self.user_images.values_mut() { images.page_ticket = page_ticket; }
            for images in self.tool_images.values_mut() { images.slots.page_ticket = page_ticket; }
            let user_images = self.disk.take_history_user_images();
            let tool_images = self.disk.take_history_tool_images();
            if !user_images.is_empty() || !tool_images.is_empty() { self.display_revision += 1; }
            self.user_images.extend(user_images.into_iter().map(|(id, images)|
                (id, HistoryUserImages::from_page(page_ticket, images))));
            self.tool_images.extend(tool_images.into_iter().map(|(result, receipt)|
                (result, HistoryToolImages { assistant: EntryId::Sdk(receipt.assistant_entry_id),
                    call_id: receipt.call_id, tool_name: receipt.tool_name,
                    slots: HistoryUserImages::from_page(page_ticket, receipt.images) })));
        }
        let image_counts = (self.user_images.len(), self.tool_images.len());
        // A reselected page can expose latent prefix slots without adding any.
        if previous_image_counts != image_counts || (!had_image_ticket && image_counts != (0, 0)) {
            self.display_revision += 1;
        }
        let commit = HistoryPageCommit { context: false, evidence: std::mem::take(&mut self.transfer_evidence),
            new_revision, source_backend: self.source_backend.clone() };
        if !self.disk.last_complete_reused() || self.last_changed_card_root.is_none() {
            self.last_changed_card_root = self.disk.completed_read_ticket();
        }
        self.publish_page_work(&commit);
        commit
    }
    pub(super) fn publish_page_work(&mut self, commit: &HistoryPageCommit) {
        if commit.context {
            self.publish(false);
            return;
        }
        let evidence = if self.source_backend == commit.source_backend { &commit.evidence[..] } else { &[] };
        let placement_changed = self.admit_evidence(evidence, commit.new_revision);
        if !self.disk.last_complete_reused() || placement_changed || self.live_dirty {
            self.publish(false);
        } else if self.groups_retired {
            // The disk placement is unchanged. A text-only window can renew
            // its tickets without walking all rows or republishing the body.
            if self.tool_groups.is_empty() && self.disk.history_tool_calls().is_empty() {
                self.groups_retired = false;
            } else {
                self.publish_tool_groups(&BTreeMap::new());
            }
        }
    }
    pub fn assistant_error(&self, id: &EntryId) -> Option<&'static str> { self.assistant_errors.get(id).copied() }
    pub fn message_cost(&self, id: &EntryId) -> Option<pion_native_dev::chat_state::MessageCost> { self.costs.get(id).copied() }
    pub fn thinking_summary(&self, id: &EntryId) -> Option<&ThinkingSummary> { self.thinking_summaries.get(id) }
    /// The old page is still on screen while its new owner obtains fresh receipts.
    /// Publishing live rows also ends this phase, even ahead of the page response.
    pub(crate) fn showing_retained_page(&self) -> bool {
        self.disk.loaded() && !self.closed && (!self.active || self.groups_retired) && self.disk.completed_read_ticket().is_none()
    }
    pub fn display_revision(&self) -> u64 { self.display_revision }
    pub(super) fn transport_ticket(&self) -> u64 { self.disk.transport_ticket() }
    pub fn entries(&self) -> &[Entry] {
        &self.published
    }
    pub fn tool_activity_groups(&self) -> &[ToolActivityGroup] {
        if self.active && !self.closed && !self.groups_retired { &self.tool_groups } else { &[] }
    }

    /// Join only after #101 has resolved disk/live membership and conflicts.
    /// The independently authenticated retained source supplies both SDK IDs.
    pub(super) fn tool_image_anchor(&self, call_id: &str, result_id: &str) -> Option<(u64, EntryId)> {
        let slot = self.tool_image_anchors.get(result_id)?.get(call_id).copied().flatten()?;
        let group = self.tool_activity_groups().get(slot)?;
        Some((group.assistant_key, group.assistant_id.clone()))
    }

    pub(super) fn history_tool_images(&self, group: &ToolActivityGroup, call: &ToolActivityCall) -> Option<&HistoryUserImages> {
        if !self.active || self.closed || call.status != ToolStatus::Succeeded || pion_native_dev::history_projection::display_tool_name(&call.name) == "oneiron_generate_image" { return None; }
        let result = call.result_entry_id.as_deref()?;
        let receipt = self.tool_images.get(result)?;
        if self.disk.image_page_ticket() != Some(receipt.slots.page_ticket)
            || receipt.assistant != group.assistant_id || receipt.call_id != call.call_id
            || receipt.tool_name.as_deref().is_some_and(|name| name != call.name.as_str()) { return None; }
        // Keep the receipt on the exact admitted group after live/page merging.
        // In particular a leading result does not synthesize an off-page call.
        let (key, owner) = self.tool_image_anchor(&call.call_id, result)?;
        (key == group.assistant_key && owner == receipt.assistant).then_some(&receipt.slots)
    }

    pub(super) fn tool_image_branch(&self) -> u64 { self.scope.branch }
    pub fn history_user_images(&self, id: &EntryId) -> Option<&HistoryUserImages> {
        if !self.active || self.closed || !matches!(id, EntryId::Sdk(_)) { return None; }
        let images = self.user_images.get(id)?;
        if self.disk.image_page_ticket() != Some(images.page_ticket) { return None; }
        // Publication records exact, unique SDK users present in both lanes.
        self.keys.get(id)?.unique_disk_user.then_some(images)
    }
    pub fn render_key(&self, id: &EntryId) -> Option<u64> {
        self.keys.get(id).map(|row| row.key)
    }
    pub fn message_time(&self, id: &EntryId) -> Option<&MessageTime> {
        self.times.get(id)
    }
    fn turn_file_receipt_ticket(&self) -> Option<u64> {
        if !self.active || self.closed || self.disk.is_context_preview()
            || self.disk.history_turn_file_changes().is_empty() { return None; }
        self.disk.completed_read_ticket()
    }

    /// A full projection can change just the file receipts. A certified reuse
    /// keeps their content witness while renewing the ticket used for settlement.
    pub(crate) fn turn_file_changes_key(&self, runtime_settled: impl FnOnce() -> bool) -> Option<(u64, bool)> {
        let ticket = self.turn_file_receipt_ticket()?;
        // Complete history retires its branch index on source invalidation,
        // but retains the accepted body. Match the committed root so a failed
        // or retired refresh cannot settle the old snapshot's final turn.
        let latest_settled = !self.disk.pending() && self.disk.error().is_none() && !self.disk.needs_source_refresh()
            && (!self.disk.is_complete_mode() || self.disk.index_ticket() == Some(ticket))
            && runtime_settled();
        Some((self.last_changed_card_root?, latest_settled))
    }

    /// Resolve accepted SDK anchors through the same identities used to place
    /// live/disk rows. Unassociated live rows never supply file-change evidence.
    pub(crate) fn turn_file_changes(&self, latest_settled: bool) -> Vec<TurnFileChanges> {
        if self.turn_file_receipt_ticket().is_none() { return Vec::new(); }
        let mut turns = BTreeMap::new();
        let mut current = None;
        let mut visible = None;
        for (index, entry) in self.published.iter().enumerate() {
            // Compact notices have physical positions but do not replace the
            // message tail of the existing tool-record file card.
            if entry.role == Role::Compaction { continue; }
            if entry.role == Role::User {
                current = Some(&entry.id);
                visible = None;
            }
            if !entry.text.is_empty() || (entry.role == Role::User && matches!(&entry.id, EntryId::Sdk(_))) {
                visible = Some(&entry.id);
            }
            if let Some(user) = current { turns.insert(user, (index, visible)); }
        }
        self.disk.history_turn_file_changes().iter().filter_map(|turn| {
            let (index, visible_tail) = *turns.get(&turn.user)?;
            // A projected-only suffix (or conflicting live user interleaved
            // with the disk turn) cannot become a new anchor for a disk result.
            if self.published[index].id != turn.tail { return None; }
            let followed_by_sdk_user = self.published[index + 1..].iter().find(|next| next.role != Role::Compaction)
                .is_some_and(|next| next.role == Role::User && matches!(&next.id, EntryId::Sdk(_)));
            if !turn.closed_by_user && (self.disk.can_newer() || !(latest_settled || followed_by_sdk_user)) { return None; }
            // Tool-only/empty assistants can delimit the real turn without
            // producing a bubble. Walk back only to a row from the owned page.
            let visible_tail = visible_tail.filter(|id| self.disk.render_key(id).is_some())?;
            Some(TurnFileChanges { user_key: self.render_key(&turn.user)?, tail_key: self.render_key(visible_tail)?,
                files: turn.files.clone() })
        }).collect()
    }

    fn verified(&self, epoch: u64, selection: u64) -> Result<(), LiveError> {
        if !self.active
            || self.closed
            || epoch != self.scope.connection
            || selection != self.scope.selection
        {
            return Err(LiveError::Stale);
        }
        Ok(())
    }
    #[cfg(test)]
    pub(super) fn domain_state(&mut self, epoch: u64, selection: u64, info: &Value) -> Result<LiveOutcome, LiveError> {
        self.project_state(epoch, selection, info, false)
    }
    pub(super) fn project_state(&mut self, epoch: u64, selection: u64, info: &Value, deferred: bool)
        -> Result<LiveOutcome, LiveError> {
        self.verified(epoch, selection)?;
        if info["sessionFile"].as_str() != Some(self.disk.target().session_path.as_str())
            || info["sessionId"].as_str() != Some(self.disk.target().session_id.as_str())
        {
            return Err(LiveError::InvalidSource);
        }
        let backend = id(&info["liveState"]["backendId"]).ok_or(LiveError::InvalidSource)?;
        let mut bounded = info.clone();
        if let Some(events) = bounded["liveState"]["events"].as_array_mut() {
            for event in events {
                strict_identity(event);
            }
        }
        let scope = &self.scope;
        let replacing = self.source_backend.as_deref().is_some_and(|source| source != backend)
            || self.live.as_ref().is_some_and(|(projection, _)| projection.backend_id() != backend);
        let outcome = match &mut self.live {
            Some((projection, chat)) if projection.scope() == scope && projection.backend_id() == backend => {
                let outcome = projection.accept_session_state(scope, Arc::make_mut(chat), &bounded)?;
                // A switch can also deliver a same-producer State with no new
                // replay. Keep the real source receipt without replacing rows.
                if outcome == LiveOutcome::default() && self.source_backend.as_deref() == Some(backend) {
                    return Ok(outcome);
                }
                outcome
            }
            Some((projection, chat)) if projection.backend_id() == backend => {
                let mut rebound = (**chat).clone();
                rebound.rebind(scope.clone()).map_err(LiveError::Display)?;
                let result = projection.rebind_session_state(scope, &mut rebound, &bounded)?;
                *chat = Arc::new(rebound);
                result
            }
            _ => {
                let mut projection = LiveProjection::new(scope.clone(), backend.to_owned())?;
                let mut chat = ChatState::new(scope.clone()).map_err(LiveError::Display)?;
                let result = projection.accept_session_state(scope, &mut chat, &bounded)?;
                // A disk read may still finish after a producer replacement.
                // Its optional live receipts cannot bind the replacement's rows.
                if self.live.is_some() {
                    self.retire_evidence();
                    self.groups_retired = true;
                }
                self.live = Some((projection, Arc::new(chat)));
                // Both local key counters restart only at actual producer replacement.
                self.bindings.clear();
                self.live_keys.clear();
                result
            }
        };
        if self.source_backend.as_deref() != Some(backend) {
            self.source_backend = Some(backend.to_owned());
            // A first binding can merge into this selection's actual read or
            // publication. It supplies no new disk revision or append evidence.
            // Leave any independent refresh already armed by the disk intact.
            let current_read = self.disk.accepts_work(self.disk.transport_ticket()) || self.disk.has_continuation()
                || self.disk.completed_read_ticket().is_some()
                || (self.disk.is_context_preview() && !self.disk.wants_context_preview());
            if replacing || !current_read { self.invalidate_source(); }
        }
        self.invalidate_publication(deferred, self.disk.can_newer());
        Ok(outcome)
    }
    #[cfg(test)]
    pub(super) fn domain_event(&mut self, epoch: u64, selection: u64, event: &Value) -> Result<LiveOutcome, LiveError> {
        self.project_event(epoch, selection, event, false)
    }
    pub(super) fn project_event(&mut self, epoch: u64, selection: u64, event: &Value, deferred: bool)
        -> Result<LiveOutcome, LiveError> {
        self.verified(epoch, selection)?;
        let (projection, chat) = self.live.as_mut().ok_or(LiveError::InvalidSource)?;
        let mut event = event.clone();
        strict_identity(&mut event);
        let outcome = projection.accept_event(&self.scope, Arc::make_mut(chat), &event)?;
        // The Plan extension appends metadata only. Keep the accepted live
        // revision, but leave the mounted rows and reading position alone.
        if event["type"] == "entry_appended" && event["entry"]["type"] == "custom"
            && event["entry"]["customType"] == "plan-mode-state" {
            return Ok(outcome);
        }
        // Token deltas stay entirely in the live projection. Only accepted
        // append/final receipts can arm a single anchored disk rebase.
        if matches!(event["type"].as_str(), Some("message_end" | "entry_appended")) {
            self.invalidate_source();
        }
        // Freeze historical bodies and render keys while tokens accumulate
        // offscreen. Timing receipts and explicit retractions still update.
        let freeze_rows = self.disk.can_newer();
        if !freeze_rows || (matches!(event["type"].as_str(), Some("message_start" | "message_end"))
            && event["message"]["role"] == "user")
            || (event["type"] == "entry_appended" && event["entry"]["customType"] == "pion-turn-timing")
        {
            if !self.publish_text_delta(&event, freeze_rows) {
                self.invalidate_publication(deferred, freeze_rows);
            }
        } else { self.live_stamp += 1; }
        Ok(outcome)
    }

    fn invalidate_publication(&mut self, deferred: bool, freeze_rows: bool) {
        self.live_stamp += 1;
        if deferred && self.disk.is_complete_mode() && !self.disk.entries().is_empty() {
            self.live_dirty = true;
        } else {
            self.publish(freeze_rows);
        }
    }
    /// Update only an already admitted row, using the producer's real message
    /// identity and its stable render key. An unpublished row may still need
    /// its latest text when the worker's structural merge is adopted.
    fn publish_text_delta(&mut self, event: &Value, freeze_rows: bool) -> bool {
        if event["type"] != "message_update" || event["assistantMessageEvent"]["type"] != "text_delta" { return false; }
        if freeze_rows { return false; }
        let source = event.get("_pionLiveMessageId").or_else(|| event["message"].get("_pionLiveMessageId"))
            .and_then(Value::as_str);
        let Some(((projection, _), source)) = self.live.as_ref().zip(source) else { return true; };
        let mut identities = projection.identities().filter(|id| id.live_message_id.as_deref() == Some(source));
        let Some(identity) = identities.next() else { return true; };
        if identities.next().is_some() { return true; }
        let id = identity.display_id.clone();
        drop(identities);
        if !self.groups_retired { self.update_live_text(&id); }
        if let Some(deltas) = &mut self.worker_deltas { deltas.insert(id.clone()); }
        if let Some(deltas) = &mut self.publication_deltas { deltas.insert(id); }
        true
    }
    pub fn assistant_delta(&self, since: u64) -> Option<(u64, &str)> {
        let (start, end, key) = self.text_run?;
        if end != self.display_revision || !(start..end).contains(&since) { return None; }
        let entry = self.entries().last()?;
        (self.render_key(&entry.id) == Some(key)).then_some((key, entry.text.as_str()))
    }

    fn update_live_text(&mut self, id: &EntryId) -> bool {
        let Some((_, chat)) = &self.live else { return false; };
        let Some(key) = chat.render_key(id) else { return false; };
        let Some(&slot) = self.published_live.get(&key) else { return false; };
        let Some(live) = chat.entries().iter().find(|row| &row.id == id) else { return false; };
        let tail = slot + 1 == self.published.len();
        let Some(published) = self.published.get_mut(slot) else { return false; };
        if live.role != Role::Assistant || published.role != live.role { return false; }
        // Reapply the same disk-vs-live body authority rule as structural merge.
        let persisted = self.disk.disk_entry(&published.id);
        let body = match persisted {
            Some(disk) if !(live.final_body || !disk.final_body) || (live.truncated && !disk.truncated) => disk,
            _ => live,
        };
        if published.text != body.text || published.final_body != body.final_body || published.truncated != body.truncated {
            published.text.clone_from(&body.text);
            published.final_body = body.final_body;
            published.truncated = body.truncated;
            let previous = self.display_revision;
            self.display_revision += 1;
            self.text_run = self.keys.get(&published.id).filter(|_| tail).map(|row| {
                let key = row.key;
                let start = self.text_run.filter(|&(_, end, old)| end == previous && old == key)
                    .map_or(previous, |(start, _, _)| start);
                (start, self.display_revision, key)
            });
        }
        true
    }

    fn live_rows<'a>(chat: &'a ChatState, bindings: &'a BTreeMap<u64, String>)
        -> impl DoubleEndedIterator<Item = LiveRow<'a>> {
        chat.entries().iter()
            .filter(|entry| matches!(entry.role, Role::User | Role::Assistant))
            .filter_map(move |entry| {
                let key = chat.render_key(&entry.id)?;
                let sdk = match &entry.id {
                    EntryId::Sdk(id) => Some(id.as_str()),
                    _ => bindings.get(&key).map(String::as_str),
                };
                Some(LiveRow { key, sdk, entry })
            })
    }
    fn probe_keys(&self, request: &mut HistoryRequest) -> PageProbes {
        let mut scope = PageProbes { ticket: request.ticket, sdk: BTreeSet::new(), inputs: BTreeSet::new(),
            progress: ProbeProgress { stamp: self.live_stamp, next: None } };
        let start = match self.transfer_evidence.last().map(|page| &page.progress) {
            Some(progress) if progress.stamp == self.live_stamp => match progress.next {
                Some(index) => index,
                None => return scope,
            },
            _ => 0,
        };
        let Some((projection, chat)) = self.live.as_ref().filter(|(projection, _)|
            projection.scope() == &self.scope && self.source_backend.as_deref() == Some(projection.backend_id()))
        else { return scope; };
        let inputs = projection.entry_inputs();
        let mut remaining = request_headroom(request.method, &request.params);
        let probes = request.params["liveProbes"].as_array_mut().unwrap();
        // Newest first. A single oversized ID need not displace older exact matches.
        for (index, row) in Self::live_rows(chat, &self.bindings).rev().enumerate().skip(start) {
            let (prefix, id, seen) = if let Some(id) = row.sdk {
                ("sdk", id, &mut scope.sdk)
            } else if let Some(&input) = inputs.get(&row.entry.id) {
                ("input", input, &mut scope.inputs)
            } else { continue; };
            if seen.contains(id) { continue; }
            let probe = format!("{prefix}:{id}");
            let cost = serde_json::to_vec(&probe).unwrap().len() + usize::from(!probes.is_empty());
            if cost > remaining {
                if probes.is_empty() { continue; }
                scope.progress.next = Some(index);
                break;
            }
            remaining -= cost;
            seen.insert(id.to_owned());
            probes.push(Value::String(probe));
        }
        scope
    }
    fn admit_evidence(&mut self, pages: &[PageEvidence], new_revision: bool) -> bool {
        // A stationary zero commonly has only repeat SDK probes (or none).
        // Input claims still need uniqueness checks against the current producer.
        if !new_revision && pages.iter().all(|page| !page.has_physical_entries() && page.matches.iter()
            .all(|(sdk, (pos, input))| input.is_none() && self.positions.get(sdk) == Some(pos))) {
            return false;
        }
        // Borrow this commit's proofs. Expire old coordinates only after we
        // know which were reconfirmed, without snapshotting the positions map.
        let mut confirmed = BTreeMap::new();
        let mut changed = self.admit_claims(pages, &mut confirmed);
        if new_revision {
            let old_len = self.positions.len();
            self.positions.retain(|sdk, _| confirmed.contains_key(sdk.as_str()));
            changed |= old_len != self.positions.len();
        }
        for (sdk, position) in confirmed {
            if self.positions.get(sdk.as_ref()) != Some(&position) {
                self.positions.insert(sdk.into_owned(), position);
                changed = true;
            }
        }
        changed
    }
    fn admit_claims<'a>(&mut self, pages: &'a [PageEvidence], confirmed: &mut BTreeMap<Cow<'a, str>, Option<u64>>) -> bool {
        if pages.iter().all(|p| !p.has_physical_entries() && p.matches.is_empty()) { return false; }
        let Some((projection, chat)) = self.live.as_ref().filter(|(projection, _)|
            projection.scope() == &self.scope && self.source_backend.as_deref() == Some(projection.backend_id()))
        else { return false; };
        // Index current IDs once at commit, after any live events between chunks.
        let need_inputs = pages.iter().any(|page| page.matches.values().any(|(_, input)| input.is_some()));
        let tokens = need_inputs.then(|| projection.entry_inputs());
        let mut inputs = BTreeMap::<&str, Option<u64>>::new();
        let mut bound_keys = BTreeSet::new();
        let mut claimed_sdks = BTreeSet::new();
        for row in Self::live_rows(chat, &self.bindings) {
            if let Some(&input) = tokens.as_ref().and_then(|ids| ids.get(&row.entry.id)) {
                inputs.entry(input).and_modify(|slot| *slot = None).or_insert(Some(row.key));
            }
            if let Some(sdk) = row.sdk {
                bound_keys.insert(row.key);
                claimed_sdks.insert(sdk);
            }
        }
        // Keep only mutually unique new claims across all accepted pages.
        // An actual SDK ID or prior binding on a current row keeps authority.
        let mut by_key = BTreeMap::new();
        let mut by_sdk = BTreeMap::new();
        let complete = self.disk.is_complete_mode();
        for page in pages {
            for (sdk, (position, input)) in &page.matches {
                let sdk = sdk.as_str();
                let known = claimed_sdks.contains(sdk);
                let key = input.as_deref().and_then(|input| inputs.get(input)).copied().flatten()
                    .filter(|key| !known && !bound_keys.contains(key));
                if !known && key.is_none() { continue; }
                let physical = self.disk.physical_position(sdk);
                if (complete || physical.is_some()) && physical != *position { continue; }
                if known { confirmed.insert(Cow::Borrowed(sdk), *position); }
                if let (Some(key), Some(position)) = (key, *position) {
                    let claim = Some((sdk, position));
                    by_key.entry(key).and_modify(|prior| { if *prior != claim { *prior = None; } }).or_insert(claim);
                    by_sdk.entry(sdk).and_modify(|prior| { if *prior != Some(key) { *prior = None; } }).or_insert(Some(key));
                }
            }
            for (offset, sdk) in page.legacy_physical.iter().enumerate() {
                if let Some(sdk) = sdk.as_deref().filter(|sdk| claimed_sdks.contains(*sdk)) {
                    confirmed.insert(Cow::Borrowed(sdk), Some(page.start + offset as u64));
                }
            }
        }
        if complete {
            // Check only current SDK identities against the accepted position
            // cache. A carried prefix or retired chunk supplies no fallback.
            for sdk in claimed_sdks {
                if confirmed.contains_key(sdk) { continue; }
                let Some(position) = self.disk.physical_position(sdk) else { continue; };
                let after = pages.partition_point(|page| page.start <= position);
                if after != 0 && position < pages[after - 1].end {
                    confirmed.insert(Cow::Owned(sdk.to_owned()), Some(position));
                }
            }
        }
        let mut bound = false;
        for (key, claim) in by_key {
            if let Some((sdk, position)) = claim && by_sdk.get(sdk) == Some(&Some(key)) {
                self.bindings.insert(key, sdk.to_owned());
                confirmed.insert(Cow::Borrowed(sdk), Some(position));
                bound = true;
            }
        }
        bound
    }
    fn publish(&mut self, freeze_rows: bool) {
        self.live_dirty = false;
        // Borrow the accepted branch. `merge` owns the chosen display rows.
        let disk = self.disk.entries();
        let live: Vec<_> = self.live.as_ref().into_iter()
            .flat_map(|(_, chat)| Self::live_rows(chat, &self.bindings)).collect();
        let disk_index: BTreeMap<_, _> = disk
            .iter()
            .enumerate()
            .filter_map(|(index, entry)| match &entry.id {
                EntryId::Sdk(id) => Some((id.as_str(), index)),
                _ => None,
            })
            .collect();
        let (start, end) = self
            .disk
            .cursor()
            .map_or((0, 0), |cursor| (cursor.start, cursor.end));
        let placed = merge(
            disk,
            &disk_index,
            &live,
            &self.positions,
            start..end,
            self.disk.can_newer(),
        );
        // `merge` supplies the one admitted live render key for each placed row.
        // Read the live clock by its original EntryId, and publish by the merged
        // EntryId: an input receipt can rename a live row without changing its key.
        let live_chat = self.live.as_ref()
            .filter(|(projection, _)| projection.scope().connection == self.scope.connection)
            .map(|(_, chat)| chat);
        let live_times: BTreeMap<_, _> = live.iter().filter_map(|row| {
            live_chat?.message_time(&row.entry.id).map(|time| (row.key, time))
        }).collect();
        let times = placed.iter().filter_map(|(entry, live_key)| {
            if entry.role != Role::User { return None; }
            let disk_time = match &entry.id {
                EntryId::Sdk(id) if disk_index.contains_key(id.as_str()) => self.disk.message_time(&entry.id),
                _ => None,
            };
            let live_time = live_key.as_ref().and_then(|key| live_times.get(key)).copied();
            let time = match (disk_time, live_time) {
                (Some(disk), Some(live)) => {
                    let mut time = disk.clone();
                    time.merge(live.clone());
                    time
                }
                (Some(time), None) | (None, Some(time)) => time.clone(),
                (None, None) => return None,
            };
            Some((entry.id.clone(), time))
        }).collect();
        if *self.times != times { self.times = times.into(); self.display_revision += 1; }
        if freeze_rows { return; }
        let old_keys = std::mem::take(&mut self.keys);
        let old_summaries = std::mem::take(&mut self.thinking_summaries);
        let old_costs = std::mem::take(&mut self.costs);
        let old_errors = std::mem::take(&mut self.assistant_errors);
        self.published_live = Frozen::default();
        let mut published = Vec::with_capacity(placed.len());
        let mut placed_live = BTreeMap::new();
        let live_by_key: BTreeMap<_, _> = live.iter().map(|row| (row.key, row)).collect();
        for (entry, live_key) in placed {
            let live_row = live_key.and_then(|key| live_by_key.get(&key)).copied();
            let live_id = live_row.map(|row| &row.entry.id);
            if entry.role == Role::Assistant {
                let disk_final = match &entry.id {
                    EntryId::Sdk(id) => disk_index.get(id.as_str()).is_some_and(|&index| disk[index].final_body),
                    _ => false,
                };
                let live_final = live_chat.is_some() && live_row.is_some_and(|row| row.entry.final_body);
                let detail = if live_final {
                    live_id.and_then(|id| live_chat?.assistant_error(id))
                } else if disk_final {
                    self.disk.assistant_error(&entry.id)
                } else { None };
                if let Some(detail) = detail { self.assistant_errors.insert(entry.id.clone(), detail); }
                // The placement supplies the admitted live row, including when
                // the verified join renamed its ID or kept the disk reply body.
                let live_cost = live_id.and_then(|id| live_chat?.message_cost(id));
                if let Some(cost) = live_cost.or_else(|| self.disk.message_cost(&entry.id)) {
                    self.costs.insert(entry.id.clone(), cost);
                }
                let live_summary = live_id.and_then(|id| live_chat?.thinking_summary(id));
                let disk_summary = match &entry.id {
                    EntryId::Sdk(id) if disk_index.contains_key(id.as_str()) => self.disk.thinking_summary(&entry.id),
                    _ => None,
                };
                if let Some(summary) = ThinkingSummary::merge_verified(live_summary, disk_summary) {
                    self.thinking_summaries.insert(entry.id.clone(), summary);
                }
            }
            let sdk = match &entry.id {
                EntryId::Sdk(id) => Some(id),
                _ => None,
            };
            let from_disk = sdk.and_then(|id| self.disk_keys.get(id)).copied();
            let from_live = live_key.and_then(|key| self.live_keys.get(&key)).copied();
            let key = match (from_disk, from_live) {
                (Some(a), Some(b)) => a.min(b),
                (Some(key), None) | (None, Some(key)) => key,
                (None, None) => {
                    self.serial += 1;
                    self.serial
                }
            };
            if let Some(id) = sdk {
                self.disk_keys.insert(id.clone(), key);
            }
            if let Some(live_key) = live_key {
                self.live_keys.insert(live_key, key);
            }
            if let Some(id) = live_id {
                placed_live.insert(id.clone(), entry.id.clone());
            }
            // The disk state admits exactly one row per ID. Reject any
            // duplicate in the published transcript for image ownership.
            let unique_disk_user = entry.role == Role::User && sdk.and_then(|id| disk_index.get(id.as_str()))
                .is_some_and(|&index| disk[index].role == Role::User);
            self.keys.entry(entry.id.clone())
                .and_modify(|row| *row = PublishedKey { key, unique_disk_user: false })
                .or_insert(PublishedKey { key, unique_disk_user });
            if let Some(live_key) = live_key { self.published_live.insert(live_key, published.len()); }
            published.push(entry);
        }
        // Keep exact overlap and live keys only. The cache never grows with total history.
        let live_ids: BTreeSet<_> = live.iter().filter_map(|row| row.sdk.as_deref()).collect();
        self.disk_keys
            .retain(|id, _| disk_index.contains_key(id.as_str()) || live_ids.contains(id.as_str()));
        if *self.published != published || self.keys != old_keys || self.thinking_summaries != old_summaries
            || self.assistant_errors != old_errors || self.costs != old_costs { self.display_revision += 1; }
        self.published = published.into();
        self.publication_prepared = true;
        self.publish_tool_groups(&placed_live);
    }

    fn publish_tool_groups(&mut self, placed_live: &BTreeMap<EntryId, EntryId>) {
        let context = self.disk.is_context_preview();
        let mut disk = BTreeMap::<&str, Vec<&ToolCallReceipt>>::new();
        let mut owners = BTreeMap::<String, EntryId>::new();
        let mut conflicts = self.disk.ambiguous_tool_calls().clone();
        for call in self.disk.history_tool_calls() {
            disk.entry(call.entry_id.as_str()).or_default().push(call);
            owners.insert(call.call_id.clone(), EntryId::Sdk(call.entry_id.clone()));
        }
        // An older page is wholly disk-owned, even when a live row overlaps it.
        let projection = self.live.as_ref().map(|(projection, _)| projection)
            .filter(|p| !self.disk.can_newer() && p.scope() == &self.scope
                && self.source_backend.as_deref() == Some(p.backend_id()));
        let mut live = BTreeMap::<EntryId, Vec<ToolCallReceipt>>::new();
        if let Some(projection) = projection {
            let (calls, live_conflicts) = projection.tool_calls();
            conflicts.extend(live_conflicts);
            for (id, call) in calls {
                let Some(anchor) = placed_live.get(&id) else { continue; };
                if let Some(old) = owners.insert(call.call_id.clone(), anchor.clone()) {
                    if old != *anchor { conflicts.insert(call.call_id.clone()); }
                }
                live.entry(anchor.clone()).or_default().push(call);
            }
        }
        let mut user = None;
        let mut context_user = None;
        let mut groups = Vec::new();
        let mut image_anchors = BTreeMap::<String, BTreeMap<String, Option<usize>>>::new();
        for entry in &self.published {
            let Some(key) = self.render_key(&entry.id) else { continue; };
            if entry.role == Role::User {
                user = Some((key, &entry.id));
                context_user = user.filter(|_| context && self.disk.render_key(&entry.id).is_some());
                continue;
            }
            if entry.role != Role::Assistant {
                if entry.role == Role::Compaction { context_user = None; }
                continue;
            }
            let stream = live.get(&entry.id).map(Vec::as_slice).unwrap_or_default();
            let persisted = match &entry.id {
                EntryId::Sdk(id) if self.disk.render_key(&entry.id).is_some() => Some(disk.remove(id.as_str()).unwrap_or_default()),
                _ => None,
            };
            // A kept assistant may start after a context cut with no disk user.
            // A nearby live user alone cannot supply its missing turn anchor.
            let user = if context && persisted.is_some() { context_user } else { user };
            let calls: Vec<_> = if let Some(persisted) = persisted {
                // Page membership is authoritative, including an empty final.
                let by_call: BTreeMap<_, _> = stream.iter().map(|call| (call.call_id.as_str(), call)).collect();
                persisted.into_iter().filter_map(|call| {
                    if conflicts.contains(&call.call_id) { return None; }
                    let Some(live) = by_call.get(call.call_id.as_str()) else { return Some(ToolActivityCall::from(call)); };
                    let receipt = combine_tool_receipts(call, live)?;
                    projection?.display_tool_call(&receipt)
                }).collect()
            } else {
                stream.iter().filter(|call| !conflicts.contains(&call.call_id))
                    .filter_map(|call| projection?.display_tool_call(call)).collect()
            };
            if calls.is_empty() { continue; }
            let slot = groups.len();
            if !context {
                for call in &calls {
                    if call.status == ToolStatus::Succeeded && let Some(result) = &call.result_entry_id {
                        image_anchors.entry(result.clone()).or_default().entry(call.call_id.clone())
                            .and_modify(|prior| { if *prior != Some(slot) { *prior = None; } })
                            .or_insert(Some(slot));
                    }
                }
            }
            groups.push(ToolActivityGroup {
                assistant_key: key, assistant_id: entry.id.clone(),
                user_key: user.map(|(key, _)| key), user_id: user.map(|(_, id)| id.clone()),
                summary: ToolActivitySummary::from_calls(&calls), calls,
            });
        }
        if *self.tool_groups != groups || self.groups_retired { self.display_revision += 1; }
        self.groups_retired = false;
        self.tool_groups = groups.into();
        self.tool_image_anchors = image_anchors.into();
    }
}

fn combine_tool_receipts(disk: &ToolCallReceipt, live: &ToolCallReceipt) -> Option<ToolCallReceipt> {
    if disk.name != live.name
        || disk.path.as_ref().zip(live.path.as_ref()).is_some_and(|(a, b)| a != b)
        || disk.result_entry_id.as_ref().zip(live.result_entry_id.as_ref()).is_some_and(|(a, b)| a != b)
        || disk.is_error.zip(live.is_error).is_some_and(|(a, b)| a != b) { return None; }
    let mut result = if disk.result_entry_id.is_none() && live.result_entry_id.is_some() { live.clone() } else { disk.clone() };
    result.entry_id.clone_from(&disk.entry_id);
    result.path = disk.path.clone().or_else(|| live.path.clone());
    result.parameters = disk.parameters.clone().or_else(|| live.parameters.clone());
    Some(result)
}

fn id(value: &Value) -> Option<&str> {
    value
        .as_str()
        .filter(|id| !id.is_empty())
}

/// `_pionLiveEntryId` is an older UI association and can originate in text/time
/// matching. Only the positive native receipt may enter the SDK namespace here.
fn strict_identity(event: &mut Value) {
    match event["type"].as_str() {
        Some("message_start" | "message_end") => {
            if let Some(message) = event["message"].as_object_mut() {
                message.remove("_pionLiveEntryId");
                if let Some(sdk) = message.remove("_pionNativeEntryId") {
                    message.insert("_pionLiveEntryId".into(), sdk);
                }
            }
        }
        // The raw append's SDK ID is real, but its association to a live row can
        // be heuristic. The persistent page and positive receipts own admission.
        Some("entry_appended") if event["entry"]["type"] == "message" => {
            event["type"] = json!("native_unassociated_append");
        }
        _ => {}
    }
}

struct LiveRow<'a> {
    key: u64,
    sdk: Option<&'a str>,
    entry: &'a Entry,
}

// The browser authenticates epoch, selection and disk snapshot. This slot
// records the actual probes for that page ticket and retires with its producer.
#[derive(Clone, Copy)]
struct ProbeProgress {
    stamp: u64,
    next: Option<usize>,
}

struct PageProbes {
    ticket: u64,
    progress: ProbeProgress,
    sdk: BTreeSet<String>,
    inputs: BTreeSet<String>,
}

struct PageEvidence {
    progress: ProbeProgress,
    start: u64,
    end: u64,
    matches: BTreeMap<String, (Option<u64>, Option<String>)>,
    // Legacy latest pages may be shortened and have no full position cache.
    legacy_physical: Vec<Option<String>>,
}
impl PageEvidence {
    fn has_physical_entries(&self) -> bool { self.start < self.end || !self.legacy_physical.is_empty() }

    fn read(value: &Value, probes: &PageProbes, complete: bool) -> Self {
        let start = value["page"]["start"].as_u64().unwrap_or(0);
        let end = value["page"]["end"].as_u64().unwrap_or(0);
        let total = value["page"]["total"].as_u64().or_else(|| value["retainedWindow"]["total"].as_u64()).unwrap_or(0);
        let entries = value["page"]["entries"].as_array();
        let mut matches = BTreeMap::new();
        let mut dup_entries = BTreeSet::new();
        let mut seen_inputs = BTreeSet::new();
        let mut dup_inputs = BTreeSet::new();
        // At most one receipt per admitted row plus the exact request probes.
        let receipt_limit = entries.map_or(0, Vec::len) + probes.sdk.len() + probes.inputs.len();
        if let Some(receipts) = value["liveMatches"]
            .as_array()
            .filter(|items| items.len() <= receipt_limit)
        {
            for receipt in receipts {
                let Some(sdk) = id(&receipt["entryId"]) else {
                    continue;
                };
                let position = if receipt.get("position") == Some(&Value::Null) {
                    None
                } else if let Some(p) = receipt["position"].as_u64() {
                    Some(p)
                } else {
                    continue;
                };
                let input = id(&receipt["inputId"]).filter(|_| position.is_some());
                if let Some(input) = input
                    && !seen_inputs.insert(input)
                {
                    dup_inputs.insert(input);
                }
                if matches.insert(sdk.to_owned(), (position, input)).is_some() {
                    dup_entries.insert(sdk);
                }
            }
        }
        let matches = matches
            .into_iter()
            .filter_map(|(sdk, (pos, input))| {
                if dup_entries.contains(sdk.as_str()) || pos.is_some_and(|p| p >= total) { return None; }
                let mut input = input.filter(|input| !dup_inputs.contains(input));
                if let Some(p) = pos.filter(|p| (start..end).contains(p)) {
                    let offset = usize::try_from(p - start).ok()?;
                    if id(&entries?.get(offset)?["id"]) != Some(sdk.as_str()) { return None; }
                } else {
                    // Outside this page, only its exact probes authorize evidence.
                    // Null may locate a known SDK ID off-branch, never bind input.
                    input = input.filter(|input| probes.inputs.contains(*input));
                    if input.is_none() && !probes.sdk.contains(sdk.as_str()) { return None; }
                }
                Some((sdk, (pos, input.map(str::to_owned))))
            }).collect();
        let legacy_physical = if complete { Vec::new() } else {
            entries.into_iter().flatten().map(|entry| id(&entry["id"]).map(str::to_owned)).collect()
        };
        Self { progress: probes.progress, start, end: if complete { end } else { start }, matches, legacy_physical }
    }
}

fn merge(
    disk: &[Entry],
    index: &BTreeMap<&str, usize>,
    live: &[LiveRow<'_>],
    positions: &BTreeMap<String, Option<u64>>,
    window: std::ops::Range<u64>,
    older: bool,
) -> Vec<(Entry, Option<u64>)> {
    let mut claims = BTreeMap::new();
    for (offset, row) in live.iter().enumerate() {
        if let Some(sdk) = row.sdk.as_deref() {
            claims
                .entry(sdk)
                .and_modify(|slot| *slot = None)
                .or_insert(Some(offset));
        }
    }
    let shared = |i: usize, row: &LiveRow<'_>| {
        row.sdk.as_deref().and_then(|sdk| {
            let target = *index.get(sdk)?;
            (claims.get(sdk) == Some(&Some(i)) && disk[target].role == row.entry.role)
                .then_some(target)
        })
    };
    let anchors: Vec<_> = live
        .iter()
        .enumerate()
        .filter_map(|(i, row)| shared(i, row))
        .collect();
    let ordered = anchors.windows(2).all(|pair| pair[0] < pair[1]);
    // Only live rows can create a placement slot. An all-disk branch uses no
    // per-row staging vectors, including when the entire branch first commits.
    let mut slots = BTreeMap::<usize, Vec<_>>::new();
    let mut overlays = BTreeMap::new();
    let mut next = disk.len();
    for (i, row) in live.iter().enumerate().rev() {
        if let Some(target) = shared(i, row) {
            overlays.insert(target, row);
            next = target;
            continue;
        }
        if older {
            continue;
        }
        if let Some(sdk) = row.sdk.as_deref() {
            if index.contains_key(sdk)
                || claims.get(sdk) != Some(&Some(i))
                || positions
                    .get(sdk)
                    .is_some_and(|pos| pos.is_none_or(|pos| !window.contains(&pos)))
            {
                continue;
            }
        }
        // No placement guesses from body, clock, or generated ID sequence.
        // Preserve live sequence when anchors conflict, without inserting into disk order.
        let slot = if ordered { next } else { disk.len() };
        let mut entry = Entry::clone(row.entry);
        if let Some(sdk) = row.sdk {
            entry.id = EntryId::Sdk(sdk.to_owned());
        }
        slots.entry(slot).or_default().push((entry, Some(row.key)));
    }
    let mut slots = slots.into_iter().peekable();
    let mut result = Vec::with_capacity(disk.len());
    for (i, entry) in disk.iter().enumerate() {
        if slots.peek().is_some_and(|(slot, _)| *slot == i) {
            result.extend(slots.next().unwrap().1.into_iter().rev());
        }
        if let Some(row) = overlays.get(&i) {
            let merged = if (row.entry.final_body || !entry.final_body)
                && (!row.entry.truncated || entry.truncated)
            {
                let mut merged = Entry::clone(row.entry);
                merged.id.clone_from(&entry.id);
                merged
            } else {
                entry.clone()
            };
            result.push((merged, Some(row.key)));
        } else {
            result.push((entry.clone(), None));
        }
    }
    if let Some((_, tail)) = slots.next() { result.extend(tail.into_iter().rev()); }
    result
}

#[cfg(test)]
#[path = "history_live/tests.rs"]
mod tests;

#[cfg(test)]
mod complete_image_tests {
    use super::*;

    fn chunk(request: &HistoryRequest, revision: &str, prefix: u64, offset: u64,
        total: u64, entries: Vec<Value>) -> Response {
        let next = offset + entries.len() as u64;
        Response { connection_epoch: 1, ticket: request.ticket, id: request.ticket, method: request.method,
            result: Ok(json!({"target":request.params["target"],"sourceRevision":revision,
                "transfer":{"snapshotId":"history-11111111-1111-4111-8111-111111111111","baseRevision":request.params["transfer"]["baseRevision"],
                    "prefix":prefix,"offset":offset,"next":next,"total":total,"done":next == total},
                "page":{"entries":entries,"toolResults":[],"start":offset,"end":next,
                    "total":total,"leafId":"leaf","mode":"build"}})) }
    }
    fn user(id: &str) -> Value {
        json!({"type":"message","id":id,"message":{"role":"user","content":"text"}})
    }
    fn slots() -> HistoryUserImages {
        HistoryUserImages { page_ticket: 10, items: vec![], omitted: 1 }
    }

    #[test]
    fn preview_tool_groups_use_sdk_context_then_yield_to_the_full_branch() {
        let mut h = HistoryLive::new(HistoryTarget { cwd: "/w".into(),
            session_path: "/sdk/a.jsonl".into(), session_id: "a".into() }, 1, 1).unwrap();
        let root = h.begin(HistoryAction::Latest, 10).unwrap();
        let call = |id, name| json!({"type":"toolCall","id":id,"name":name});
        let assistant = |id, parts| json!({"type":"message","id":id,
            "message":{"role":"assistant","content":parts,"stopReason":"toolUse"}});
        let result = |id, call, name| json!({"type":"message","id":id,
            "message":{"role":"toolResult","toolCallId":call,"toolName":name,"isError":false,
                "_pionToolSummary":"无输出"}});
        let entries = vec![
            result("orphan", "cut-call", "read"),
            json!({"type":"branch_summary","id":"branch-summary","parentId":"earlier",
                "timestamp":"2026-01-01T00:00:00Z","summary":"**Real fixture summary**"}),
            assistant("prefix", vec![call("cut-user", "read")]),
            user("with-tools"),
            assistant("assistant", vec![call("known", "read"), call("ambiguous", "grep"), call("ambiguous", "grep")]),
            result("known-result", "known", "read"),
            user("tool-free"),
        ];
        let total = entries.len() as u64 + 1;
        let mut preview = chunk(&root, "r1", 0, 0, total, entries.clone());
        let value = preview.result.as_mut().unwrap();
        value["context"] = json!(true);
        value["transfer"]["next"] = json!(0);
        value["page"]["total"] = json!(entries.len());
        assert!(h.receive_work(preview, None).1.unwrap().context);
        let summary = &h.entries()[0];
        assert_eq!((summary.role, summary.text.as_str()), (Role::Compaction, ""));
        assert_eq!(summary.id, EntryId::Sdk("branch-summary".into()));
        assert!(h.message_time(&summary.id).is_none());
        let [prefix, known] = h.tool_activity_groups() else { panic!("expected two context groups"); };
        assert!(prefix.user_key.is_none());
        assert_eq!(prefix.calls[0].status, ToolStatus::Unconfirmed);
        assert_eq!(known.calls.len(), 1);
        assert_eq!(known.calls[0].result_entry_id.as_deref(), Some("known-result"));
        assert_eq!(known.calls[0].summary.as_deref(), Some("无输出"));
        assert_eq!(known.calls[0].status, ToolStatus::Succeeded);
        let user_key = h.render_key(&EntryId::Sdk("with-tools".into()));
        let assistant_key = known.assistant_key;
        assert!(user_key.is_some());
        assert_eq!(known.user_key, user_key);
        assert!(h.ambiguous_tool_calls().contains("ambiguous"));
        assert!(h.tool_image_anchor("known", "known-result").is_none());
        assert!(h.index().is_none() && h.completed_read_ticket().is_none() && h.image_page_ticket().is_none());

        let next = h.load_continuation(11).unwrap();
        let rows = std::iter::once(user("earlier")).chain(entries).collect();
        assert!(h.receive_preserving(chunk(&next, "r1", 0, 0, total, rows), None));
        assert_eq!(h.index_ticket(), Some(root.ticket));
        assert_eq!(h.image_page_ticket(), Some(root.ticket));
        assert_eq!(h.tool_activity_groups()[1].user_key, user_key);
        assert_eq!(h.tool_activity_groups()[1].assistant_key, assistant_key);
        assert!(h.tool_image_anchor("known", "known-result").is_some());
    }

    #[test]
    fn text_delta_reuses_persisted_bodies_and_only_revises_changed_display() {
        let mut h = HistoryLive::new_windowed(HistoryTarget { cwd: "/w".into(),
            session_path: "/sdk/a.jsonl".into(), session_id: "a".into() }, 1, 1).unwrap();
        h.domain_state(1, 1, &json!({"sessionId":"a","sessionFile":"/sdk/a.jsonl","liveState":{
            "revision":0,"backendId":"live","cwd":"/w","sessionPath":"/sdk/a.jsonl","events":[]}})).unwrap();
        let request = h.begin(HistoryAction::Latest, 1).unwrap();
        let response = Response { connection_epoch: 1, ticket: 1, id: 1, method: request.method,
            result: Ok(json!({"target":request.params["target"],"sourceRevision":"source",
                "page":{"entries":[user("disk")],"toolResults":[],"start":0,"end":1,
                    "total":1,"leafId":"leaf","mode":"build"}})) };
        assert!(h.receive_preserving(response, None));
        let event = |revision, mut value: Value| {
            value["_pionLive"] = json!({"revision":revision,"backendId":"live","cwd":"/w","sessionPath":"/sdk/a.jsonl"});
            value
        };
        h.domain_event(1, 1, &event(1, json!({"type":"message_start","message":{
            "role":"assistant","content":[],"_pionLiveMessageId":"actual"}}))).unwrap();
        let persisted = h.entries()[0].text.as_ptr();
        let render_key = h.render_key(&h.entries()[1].id);
        let before = h.display_revision();
        h.domain_event(1, 1, &event(2, json!({"type":"message_update","_pionLiveMessageId":"actual",
            "assistantMessageEvent":{"type":"text_delta","delta":"hello"}}))).unwrap();
        assert_eq!(h.entries()[0].text.as_ptr(), persisted);
        assert_eq!(h.entries()[1].text, "hello");
        assert_eq!(h.render_key(&h.entries()[1].id), render_key);
        assert!(h.display_revision() > before);
        assert_eq!(h.assistant_delta(before), Some((render_key.unwrap(), "hello")));
        let before = h.display_revision();
        h.domain_event(1, 1, &event(3, json!({"type":"message_update","_pionLiveMessageId":"actual",
            "assistantMessageEvent":{"type":"text_delta","delta":""}}))).unwrap();
        assert_eq!(h.display_revision(), before);
        assert_eq!(h.entries()[0].text.as_ptr(), persisted);
        // Unknown producer identity follows structural publication and preserves
        // display revision when that publication has no visible change.
        h.domain_event(1, 1, &event(4, json!({"type":"message_update","_pionLiveMessageId":"unknown",
            "assistantMessageEvent":{"type":"text_delta","delta":"unowned"}}))).unwrap();
        assert_eq!(h.display_revision(), before);
        assert_eq!(h.entries()[1].text, "hello");
    }

    #[test]
    fn turn_file_key_tracks_receipt_and_settlement_independently_of_display_revision() {
        let mut h = HistoryLive::new(HistoryTarget { cwd: "/w".into(),
            session_path: "/sdk/a.jsonl".into(), session_id: "a".into() }, 1, 1).unwrap();
        assert_eq!(h.turn_file_changes_key(|| panic!("no file receipt")), None);
        h.domain_state(1, 1, &json!({"sessionId":"a","sessionFile":"/sdk/a.jsonl","liveState":{
            "revision":0,"backendId":"live","cwd":"/w","sessionPath":"/sdk/a.jsonl","events":[]}})).unwrap();
        let response = |request: &HistoryRequest, diff: &str| chunk(request, "same-source", 0, 0, 4, vec![
            user("u"),
            json!({"type":"message","id":"assistant","message":{"role":"assistant","stopReason":"toolUse",
                "content":[{"type":"toolCall","id":"call","name":"edit"}]}}),
            json!({"type":"message","id":"result","message":{"role":"toolResult","toolCallId":"call",
                "isError":false,"content":[],"_pionFileChange":{"version":1,"userEntryId":"u","path":"a.txt",
                    "kind":"edit","additions":1,"deletions":0,"diff":diff,"omittedLines":0}}}),
            json!({"type":"message","id":"answer","message":{"role":"assistant","content":"Edited.","stopReason":"stop"}}),
        ]);
        let key = |h: &HistoryLive| h.turn_file_changes_key(|| true);
        let request = h.begin(HistoryAction::Latest, 1).unwrap();
        assert!(h.receive_preserving(response(&request, "+1 before"), None));
        assert_eq!(key(&h), Some((1, true)));
        assert_eq!(h.turn_file_changes_key(|| false), Some((1, false)));
        let display = h.display_revision();
        let request = h.begin(HistoryAction::Latest, 2).unwrap();
        assert!(h.receive_preserving(response(&request, "+1 after"), None));
        assert_eq!(h.display_revision(), display);
        assert_eq!(key(&h), Some((2, true)));
        assert_eq!(h.turn_file_changes(true)[0].files[0].operations[0].preview.as_deref(), Some("+1 after"));

        // An empty live assistant changes the exact turn tail even at the same receipt.
        h.domain_event(1, 1, &json!({"type":"message_start","_pionLive":{
            "revision":1,"backendId":"live","cwd":"/w","sessionPath":"/sdk/a.jsonl"},
            "message":{"role":"assistant","content":[],"_pionLiveMessageId":"late"}})).unwrap();
        assert_eq!(key(&h), Some((2, true)));
        assert!(h.display_revision() > display);
        assert!(h.turn_file_changes(true).is_empty());

        let request = h.begin(HistoryAction::Latest, 3).unwrap();
        h.admission_failed(request.ticket);
        assert_eq!(key(&h), Some((2, false)));
        let request = h.begin(HistoryAction::Latest, 4).unwrap();
        assert_eq!(key(&h), Some((2, false)));
        assert!(h.receive_preserving(chunk(&request, "same-source", 4, 4, 4, vec![]), None));
        assert_eq!(h.completed_read_ticket(), Some(4));
        assert_eq!(key(&h), Some((2, true)));
        assert_eq!(h.turn_file_changes_key(|| false), Some((2, false)));
        let request = h.begin(HistoryAction::Latest, 5).unwrap();
        h.invalidate_source();
        assert!(!h.receive_preserving(chunk(&request, "same-source", 4, 4, 4, vec![]), None));
        assert_eq!(h.index_ticket(), None);
        assert_eq!(key(&h), Some((2, false)));
        h.set_active(false);
        assert_eq!(key(&h), None);
        h.activate(1, 3).unwrap();
        let request = h.begin(HistoryAction::Latest, 6).unwrap();
        assert!(request.params["transfer"]["baseRevision"].is_null());
        // The retired request might have replaced the producer's comparison base.
        assert!(h.receive_preserving(response(&request, "+1 after"), None));
        assert!(!h.last_complete_reused());
        assert_eq!(key(&h), Some((6, true)));
    }

    #[test]
    fn transfer_middle_has_no_display_revision() {
        let mut h = HistoryLive::new(HistoryTarget { cwd: "/w".into(),
            session_path: "/sdk/a.jsonl".into(), session_id: "a".into() }, 1, 1).unwrap();
        let request = h.begin(HistoryAction::Latest, 1).unwrap();
        let before = h.display_revision();
        assert!(!h.receive_preserving(chunk(&request, "source", 0, 0, 2, vec![user("one")]), None));
        assert_eq!(h.display_revision(), before);
    }

    fn image_rows() -> Vec<Value> {
        let mut row = user("u0");
        let thumbnail = json!({"mimeType":"image/png","width":1,"height":1,
            "data":"iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGNIOSH3HwAFKAJKziYU3QAAAABJRU5ErkJggg=="});
        row["message"]["_pionUserImages"] = json!({"version":1,"omitted":0,"items":[
            {"partIndex":1,"thumbnail":thumbnail}]});
        let call = json!({"type":"message","id":"assistant","message":{"role":"assistant",
            "stopReason":"toolUse","content":[{"type":"toolCall","id":"call","name":"read"}]}});
        let result = json!({"type":"message","id":"result","message":{"role":"toolResult",
            "toolCallId":"call","toolName":"read","isError":false,"content":[],"_pionToolImages":{
                "version":1,"kind":"inline","assistantEntryId":"assistant","omitted":0,
                "items":[{"partIndex":0,"thumbnail":thumbnail}]}}});
        vec![row, call, result]
    }

    #[test]
    fn cached_window_renews_image_ownership_only_on_current_confirmation() {
        let mut h = HistoryLive::new_windowed(HistoryTarget { cwd: "/w".into(),
            session_path: "/sdk/a.jsonl".into(), session_id: "a".into() }, 1, 1).unwrap();
        let request = h.begin(HistoryAction::Latest, 10).unwrap();
        let mut first = chunk(&request, "r1", 0, 0, 3, image_rows());
        first.result.as_mut().unwrap().as_object_mut().unwrap().remove("transfer");
        assert!(h.receive_preserving(first, None));
        let id = EntryId::Sdk("u0".into());
        let pixels = h.history_user_images(&id).unwrap().items[0].thumbnail.clone().unwrap();
        h.set_active(false);
        h.activate(1, 3).unwrap();
        let request = h.begin(HistoryAction::Latest, 20).unwrap();
        assert!(h.history_user_images(&id).is_none());
        assert!(h.tool_activity_groups().is_empty());
        let mut worker = h.take_response_work();
        assert!(worker.receive_preserving(Response { connection_epoch: 1, ticket: 20, id: 20, method: request.method,
            result: Ok(json!({"target":request.params["target"],"sourceRevision":"r1",
                "retainedWindow":{"total":3,"leafId":"leaf"}})) }, None));
        assert!(h.history_user_images(&id).is_none());
        drop(worker.keep_latest_live(&mut h));
        let images = worker.history_user_images(&id).unwrap();
        assert_eq!(images.page_ticket, 20);
        assert!(Arc::ptr_eq(images.items[0].thumbnail.as_ref().unwrap(), &pixels));
        assert!(worker.tool_activity_groups().iter().any(|g| g.calls.iter()
            .any(|c| worker.history_tool_images(g, c).is_some_and(|i| i.page_ticket == 20))));
    }

    #[test]
    fn zero_delta_reselection_retickets_latent_pixels_only_after_acceptance() {
        let mut h = HistoryLive::new(HistoryTarget { cwd: "/w".into(),
            session_path: "/sdk/a.jsonl".into(), session_id: "a".into() }, 1, 1).unwrap();
        let request = h.begin(HistoryAction::Latest, 10).unwrap();
        assert!(h.receive_preserving(chunk(&request, "r1", 0, 0, 3, image_rows()), None));
        let id = EntryId::Sdk("u0".into());
        let user_thumbnail = |h: &HistoryLive| h.history_user_images(&id).unwrap().items[0].thumbnail.clone().unwrap();
        let tool_thumbnail = |h: &HistoryLive| {
            h.tool_activity_groups().iter().find_map(|group| group.calls.iter()
                .find_map(|call| h.history_tool_images(group, call)))
                .and_then(|images| images.items[0].thumbnail.clone())
        };
        let user_pixels = user_thumbnail(&h);
        let tool_pixels = tool_thumbnail(&h).unwrap();
        let text = h.entries()[0].text.as_ptr();
        let visible_revision = h.display_revision();
        let request = h.begin(HistoryAction::Latest, 11).unwrap();
        assert_eq!(h.history_user_images(&id).unwrap().page_ticket, 10);
        assert!(h.receive_preserving(chunk(&request, "r1", 3, 3, 3, vec![]), None));
        assert_eq!(h.history_user_images(&id).unwrap().page_ticket, 11);
        assert!(Arc::ptr_eq(&user_thumbnail(&h), &user_pixels));
        assert!(Arc::ptr_eq(&tool_thumbnail(&h).unwrap(), &tool_pixels));
        assert_eq!(h.entries()[0].text.as_ptr(), text);
        assert_eq!(h.display_revision(), visible_revision);
        h.set_active(false);
        assert!(h.history_user_images(&id).is_none());
        h.set_active(true);
        assert!(h.history_user_images(&id).is_none());
        h.activate(1, 3).unwrap();
        let request = h.begin(HistoryAction::Latest, 20).unwrap();
        assert_eq!(request.params["transfer"]["baseRevision"], "r1");
        assert!(h.history_user_images(&id).is_none());
        assert!(tool_thumbnail(&h).is_none());
        let hidden_revision = h.display_revision();
        let mut worker = h.take_response_work();
        assert!(worker.receive_preserving(chunk(&request, "r1", 3, 3, 3, vec![]), None));
        assert!(worker.last_complete_reused());
        assert!(h.history_user_images(&id).is_none());
        assert!(tool_thumbnail(&h).is_none());
        drop(worker.keep_latest_live(&mut h));
        h = worker;
        assert_eq!(h.history_user_images(&id).unwrap().page_ticket, 20);
        assert_eq!(h.tool_images["result"].slots.page_ticket, 20);
        assert_eq!(user_thumbnail(&h).as_bytes(0).unwrap().as_ptr(), user_pixels.as_bytes(0).unwrap().as_ptr());
        assert_eq!(tool_thumbnail(&h).unwrap().as_bytes(0).unwrap().as_ptr(), tool_pixels.as_bytes(0).unwrap().as_ptr());
        assert!(h.display_revision() > hidden_revision);
        let request = h.begin(HistoryAction::Latest, 21).unwrap();
        let worker = h.take_response_work();
        let closed = h.take_closed(1);
        assert!(h.user_images.is_empty());
        assert!(h.history_user_images(&id).is_none());
        assert!(h.index().is_none());
        assert!(h.physical_position("u0").is_none());
        assert!(!h.pending());
        assert_eq!(h.entries()[0].text.as_ptr(), text);
        assert!(worker.accepts_work(request.ticket));
        assert_eq!(worker.user_images[&id].page_ticket, 20);
        drop((closed, worker));
    }

    #[test]
    fn drained_prefix_images_survive_refresh_with_logical_origin_ticket() {
        let mut h = HistoryLive::new(HistoryTarget { cwd: "/w".into(),
            session_path: "/sdk/a.jsonl".into(), session_id: "a".into() }, 1, 1).unwrap();
        let request = h.begin(HistoryAction::Latest, 10).unwrap();
        let call = json!({"type":"message","id":"assistant","message":{"role":"assistant",
            "stopReason":"toolUse","content":[{"type":"toolCall","id":"call","name":"read"}]}});
        let result = json!({"type":"message","id":"result","message":{"role":"toolResult",
            "toolCallId":"call","toolName":"read","isError":false,"content":[]}});
        assert!(h.receive_preserving(chunk(&request, "r1", 0, 0, 4,
            vec![user("u0"), call, result, user("replaced")]), None));
        // Simulate the already-drained, atlas-owned slots. The browser's raw
        // metadata cache holds no pixels and its image maps have been consumed.
        h.user_images.insert(EntryId::Sdk("u0".into()), slots());
        h.user_images.insert(EntryId::Sdk("replaced".into()), slots());
        h.tool_images.insert("result".into(), HistoryToolImages { assistant: EntryId::Sdk("assistant".into()),
            call_id: "call".into(), tool_name: Some("read".into()), slots: slots() });
        assert!(h.tool_activity_groups().iter().any(|group| group.calls.iter()
            .any(|call| h.history_tool_images(group, call).is_some())));
        let assistant = EntryId::Sdk("assistant".into());
        assert_eq!(h.tool_image_anchor("call", "result"), h.render_key(&assistant).map(|key| (key, assistant)));
        assert!(h.tool_image_anchor("call", "other").is_none());
        assert!(h.tool_image_anchor("other", "result").is_none());
        h.set_active(false);
        assert!(h.tool_image_anchor("call", "result").is_none());
        assert!(h.tool_activity_groups().iter().all(|group| group.calls.iter()
            .all(|call| h.history_tool_images(group, call).is_none())));
        assert!(h.history_user_images(&EntryId::Sdk("u0".into())).is_none());
        assert_eq!(h.user_images.len(), 2);
        assert_eq!(h.tool_images.len(), 1);
        h.activate(1, 3).unwrap();
        assert!(h.history_user_images(&EntryId::Sdk("u0".into())).is_none());
        assert_eq!(h.completed_read_ticket(), None);
        assert!(h.tool_activity_groups().iter().all(|group| group.calls.iter()
            .all(|call| h.history_tool_images(group, call).is_none())));
        let request = h.begin(HistoryAction::Latest, 20).unwrap();
        assert!(!h.receive_preserving(chunk(&request, "r2", 3, 3, 5, vec![user("u3")]), None));
        assert!(h.history_user_images(&EntryId::Sdk("u0".into())).is_none());
        assert_eq!(h.user_images[&EntryId::Sdk("u0".into())].page_ticket, 10);
        let request = h.load_continuation(21).unwrap();
        assert!(h.receive_preserving(chunk(&request, "r2", 3, 4, 5, vec![user("u4")]), None));
        assert_eq!(h.completed_read_ticket(), Some(20));
        assert_eq!(h.history_user_images(&EntryId::Sdk("u0".into())).unwrap().page_ticket, 20);
        assert!(!h.user_images.contains_key(&EntryId::Sdk("replaced".into())));
        assert_eq!(h.tool_images["result"].slots.page_ticket, 20);
        assert_eq!(h.tool_images["result"].assistant, EntryId::Sdk("assistant".into()));
        assert!(h.tool_activity_groups().iter().any(|group| group.calls.iter()
            .any(|call| h.history_tool_images(group, call).is_some())));
    }
}
