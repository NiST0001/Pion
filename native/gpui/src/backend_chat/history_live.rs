//! The physical page and the verified live transcript have independent lifetimes.
//! HistoryBrowser continues to own requests, navigation and physical SDK anchors.
use std::{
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

mod evidence;
mod handoff;
mod publication;
mod stream;
mod window_rows;

use evidence::{PageEvidence, PageProbes};
#[cfg(test)]
use publication::merge;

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
    from_live: bool,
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
    pub(super) disclosures: super::tool_outputs::Disclosures,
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
            disclosures: Default::default(), window_rows: Default::default(),
            pending_probes: None,
            transfer_evidence: Vec::new(),
        })
    }
    pub fn activate(&mut self, epoch: u64, selection: u64) -> Result<(), &'static str> {
        self.disk.activate(epoch, selection)?;
        self.disclosures.ticket = None;
        if !self.disk.is_complete_mode() && self.disk.loaded() { self.disk.invalidate_source(); }
        self.retire_page_images();
        if let Some((projection, _)) = &mut self.live {
            projection.retire();
        }
        if self.scope.connection != epoch {
            self.disclosures = Default::default();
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
            (self.take_page_images(), self.worker_deltas.take(), self.live.take(), std::mem::take(&mut self.disclosures))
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
        if new_revision { self.disclosures = Default::default(); }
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

    pub(super) fn publication_watermark(&self) -> (u64, Option<u64>) {
        (self.serial, self.disk.source_total())
    }

    // Return only freshly published SDK users. Expanding the front of a window
    // can allocate new render keys for old rows; those are not new arrivals.
    pub(super) fn new_user_publications(&self, (serial, total): (u64, Option<u64>)) -> impl Iterator<Item = &str> {
        self.published.iter().filter_map(move |entry| {
            if entry.role != Role::User { return None; }
            let EntryId::Sdk(id) = &entry.id else { return None; };
            let row = self.keys.get(&entry.id)?;
            (row.key > serial && (row.from_live
                || total.is_some_and(|start| self.disk.physical_position(id).is_some_and(|at| at >= start))))
                .then_some(id.as_str())
        })
    }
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
    /// A live append or cold preview can precede its image strip.
    pub(crate) fn user_media_known(&self, sdk: &str) -> bool {
        self.disk.image_page_ticket().is_some()
            && self.keys.get(&EntryId::Sdk(sdk.into())).is_some_and(|row| row.unique_disk_user)
    }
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
}

struct LiveRow<'a> {
    key: u64,
    sdk: Option<&'a str>,
    entry: &'a Entry,
}

fn id(value: &Value) -> Option<&str> {
    value
        .as_str()
        .filter(|id| !id.is_empty())
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod complete_image_tests;
