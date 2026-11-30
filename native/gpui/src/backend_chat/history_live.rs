//! The physical page and the verified live transcript have independent lifetimes.
//! HistoryBrowser continues to own requests, navigation and physical SDK anchors.
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Deref,
    sync::Arc,
};

use gpui::RenderImage;
use pion_native_dev::{
    agent_wire::{ReadMethod, Response},
    chat_state::{ChatScope, ChatState, Entry, EntryId, Role, ThinkingSummary},
    conversation_time::MessageTime,
    history_browser::{HistoryAction, HistoryBrowser, HistoryRequest, HistoryTarget},
    history_projection::{ProjectedUserImages, ToolCallReceipt},
    live_projection::{LiveError, LiveOutcome, LiveProjection},
    tool_activity::{ToolActivityCall, ToolActivityGroup, ToolActivitySummary, ToolStatus},
    turn_file_changes::TurnFileChanges,
};
use serde_json::{Value, json};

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
    fn from_page(page_ticket: u64, images: ProjectedUserImages) -> Self {
        let items = images.items.into_iter().map(|item| HistoryUserImage {
            part_index: item.part_index,
            thumbnail: item.thumbnail.and_then(|preview| preview.into_bgra())
                .map(|buffer| Arc::new(RenderImage::new([image::Frame::new(buffer)]))),
        }).collect();
        Self { page_ticket, items, omitted: images.omitted }
    }
}

struct HistoryToolImages {
    assistant: EntryId,
    call_id: String,
    tool_name: Option<String>,
    slots: HistoryUserImages,
}

pub struct HistoryLive {
    disk: HistoryBrowser,
    scope: ChatScope,
    active: bool,
    closed: bool,
    live: Option<(LiveProjection, ChatState)>,
    source_backend: Option<String>,
    published: Vec<Entry>,
    display_revision: u64,
    /// Exact live render key -> admitted publication slot, rebuilt on structural publication.
    published_live: BTreeMap<u64, usize>,
    thinking_summaries: BTreeMap<EntryId, ThinkingSummary>,
    assistant_errors: BTreeMap<EntryId, &'static str>,
    tool_groups: Vec<ToolActivityGroup>,
    times: BTreeMap<EntryId, MessageTime>,
    user_images: BTreeMap<EntryId, HistoryUserImages>,
    tool_images: BTreeMap<String, HistoryToolImages>,
    keys: BTreeMap<EntryId, u64>,
    disk_keys: BTreeMap<String, u64>,
    live_keys: BTreeMap<u64, u64>,
    serial: u64,
    /// Retain proven bindings across pages. Positions belong to one disk revision.
    bindings: BTreeMap<u64, String>,
    positions: BTreeMap<String, Option<u64>>,
    transfer_evidence: Vec<PageEvidence>,
}

impl Deref for HistoryLive {
    type Target = HistoryBrowser;
    fn deref(&self) -> &Self::Target {
        &self.disk
    }
}

impl HistoryLive {
    pub fn new(target: HistoryTarget, epoch: u64, selection: u64) -> Result<Self, &'static str> {
        let scope = ChatScope {
            connection: epoch,
            selection,
            backend: epoch,
            branch: epoch,
            cwd: target.cwd.clone(),
            session_path: target.session_path.clone(),
        };
        Ok(Self {
            disk: HistoryBrowser::new_complete(target, epoch, selection)?,
            scope,
            active: true,
            closed: false,
            live: None,
            source_backend: None,
            published: Vec::new(),
            display_revision: 0,
            published_live: BTreeMap::new(),
            thinking_summaries: BTreeMap::new(),
            assistant_errors: BTreeMap::new(),
            tool_groups: Vec::new(),
            times: BTreeMap::new(),
            user_images: BTreeMap::new(),
            tool_images: BTreeMap::new(),
            keys: BTreeMap::new(),
            disk_keys: BTreeMap::new(),
            live_keys: BTreeMap::new(),
            serial: 0,
            bindings: BTreeMap::new(),
            positions: BTreeMap::new(),
            transfer_evidence: Vec::new(),
        })
    }
    #[cfg(test)]
    fn new_legacy(target: HistoryTarget, epoch: u64, selection: u64) -> Result<Self, &'static str> {
        let mut history = Self::new(target.clone(), epoch, selection)?;
        history.disk = HistoryBrowser::new(target, epoch, selection)?;
        Ok(history)
    }
    pub fn activate(&mut self, epoch: u64, selection: u64) -> Result<(), &'static str> {
        self.disk.activate(epoch, selection)?;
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
        // Retain page activity while awaiting the new selection's live state.
        let disk_ids: Vec<_> = self.disk.entries().iter().filter_map(|entry| match &entry.id {
            EntryId::Sdk(id) => Some(id.clone()),
            _ => None,
        }).collect();
        let disk_rows = disk_ids.iter().enumerate().map(|(i, id)| (id.as_str(), i)).collect();
        self.publish_tool_groups(&disk_rows, &BTreeMap::new());
        Ok(())
    }
    pub fn set_active(&mut self, active: bool) {
        self.disk.set_active(active);
        self.active = active;
        if !active {
            self.retire_page_images();
            if let Some((projection, _)) = &mut self.live { projection.retire(); }
        }
    }
    pub fn closed(&mut self, epoch: u64) {
        self.disk.closed(epoch);
        if self.scope.connection == epoch {
            self.closed = true;
            self.clear_page_images();
            if let Some((projection, _)) = &mut self.live {
                projection.retire();
            }
        }
    }
    pub fn begin(
        &mut self,
        action: HistoryAction,
        ticket: u64,
    ) -> Result<HistoryRequest, &'static str> {
        let continuing = matches!(&action, HistoryAction::Continue);
        let mut request = self.disk.begin(action, ticket)?;
        if !continuing { self.transfer_evidence.clear(); }
        if request.method == ReadMethod::HistoryPage {
            let mut probes = Vec::new();
            let mut bytes = 0;
            let mut unique = BTreeSet::new();
            // Prioritize the current turn. Bound the *encoded* request as well as count.
            for row in self.live_rows().into_iter().rev() {
                let probe = if let Some(id) = row.sdk {
                    format!("sdk:{id}")
                } else if let Some(input) = row.input {
                    format!("input:{input}")
                } else {
                    continue;
                };
                let cost = serde_json::to_vec(&probe).map_or(30_001, |value| value.len() + 1);
                if probes.len() >= 256 || bytes + cost > 30_000 {
                    break;
                }
                if unique.insert(probe.clone()) {
                    probes.push(probe);
                    bytes += cost;
                }
            }
            request.params["liveProbes"] = json!(probes);
        }
        Ok(request)
    }
    /// Pump after an accepted nonterminal chunk, using the parent's next ticket.
    /// Goes through begin so each continuation carries current exact live probes.
    pub fn load_continuation(&mut self, ticket: u64) -> Result<HistoryRequest, &'static str> {
        self.begin(HistoryAction::Continue, ticket)
    }
    pub fn invalidate_source(&mut self) {
        self.disk.invalidate_source();
    }
    pub fn reject(&mut self, ticket: u64) {
        self.disk.reject(ticket);
    }
    pub fn admission_failed(&mut self, ticket: u64) {
        self.disk.admission_failed(ticket);
    }
    fn retire_page_images(&mut self) {
        if !self.disk.is_complete_mode() { self.clear_page_images(); return; }
        // Keep derived pixels for a certified shared prefix. The disk retires
        // its page ticket on hide/activate, so accessors expose none until the
        // next logical root commits and retickets the retained prefix.
        self.transfer_evidence.clear();
        if !self.user_images.is_empty() || !self.tool_images.is_empty() { self.display_revision += 1; }
    }
    fn clear_page_images(&mut self) {
        if !self.user_images.is_empty() || !self.tool_images.is_empty() { self.display_revision += 1; }
        self.transfer_evidence.clear();
        self.user_images.clear();
        self.tool_images.clear();
    }
    pub fn receive_preserving(&mut self, response: Response, anchor: Option<&str>) -> bool {
        let is_page = response.method == ReadMethod::HistoryPage;
        let evidence = is_page
            .then(|| response.result.as_ref().ok().map(PageEvidence::read))
            .flatten();
        let previous = self.disk.source_revision().map(str::to_owned);
        let owned = self.disk.owns_response(&response);
        if !self.disk.receive_preserving(response, anchor) {
            if owned {
                if self.disk.has_continuation() {
                    if let Some(evidence) = evidence { self.transfer_evidence.push(evidence); }
                } else { self.transfer_evidence.clear(); }
            }
            return false;
        }
        if let Some(evidence) = evidence {
            self.transfer_evidence.push(evidence);
            let prefix = self.disk.accepted_prefix();
            let previous_image_counts = (self.user_images.len(), self.tool_images.len());
            self.user_images.retain(|id, _| matches!(id, EntryId::Sdk(id) if self.disk.physical_position(id).is_some_and(|p| p < prefix)));
            self.tool_images.retain(|id, _| self.disk.physical_position(id).is_some_and(|p| p < prefix));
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
            if previous_image_counts != (self.user_images.len(), self.tool_images.len()) { self.display_revision += 1; }
            if previous.as_deref() != self.disk.source_revision() {
                self.positions.clear();
            }
            for evidence in std::mem::take(&mut self.transfer_evidence) { self.admit_evidence(evidence); }
            self.publish(false);
        }
        true
    }
    pub fn assistant_error(&self, id: &EntryId) -> Option<&'static str> { self.assistant_errors.get(id).copied() }
    pub fn thinking_summary(&self, id: &EntryId) -> Option<&ThinkingSummary> { self.thinking_summaries.get(id) }
    pub fn display_revision(&self) -> u64 { self.display_revision }
    pub fn entries(&self) -> &[Entry] {
        &self.published
    }
    pub fn tool_activity_groups(&self) -> &[ToolActivityGroup] {
        if self.active && !self.closed { &self.tool_groups } else { &[] }
    }

    /// Join only after #101 has resolved disk/live membership and conflicts.
    /// The independently authenticated retained source supplies both SDK IDs.
    pub(super) fn tool_image_anchor(&self, call_id: &str, result_id: &str) -> Option<(u64, EntryId)> {
        let mut matches = self.tool_activity_groups().iter().filter(|group| group.calls.iter().any(|call|
            call.call_id == call_id && call.result_entry_id.as_deref() == Some(result_id)
                && call.status == ToolStatus::Succeeded));
        let group = matches.next()?;
        matches.next().is_none().then(|| (group.assistant_key, group.assistant_id.clone()))
    }

    pub(super) fn history_tool_images(&self, group: &ToolActivityGroup, call: &ToolActivityCall) -> Option<&HistoryUserImages> {
        if !self.active || self.closed || call.status != ToolStatus::Succeeded || call.name == "pion_generate_image" { return None; }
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
        // A live projection may move/replace a row. Images only follow the
        // exact, unique SDK user still present in both the page and transcript.
        let unique_user = |rows: &[Entry]| {
            let mut matching = rows.iter().filter(|row| &row.id == id);
            matching.next().is_some_and(|row| row.role == Role::User) && matching.next().is_none()
        };
        (unique_user(self.disk.entries()) && unique_user(&self.published)).then_some(images)
    }
    pub fn render_key(&self, id: &EntryId) -> Option<u64> {
        self.keys.get(id).copied()
    }
    pub fn message_time(&self, id: &EntryId) -> Option<&MessageTime> {
        self.times.get(id)
    }
    /// Resolve accepted SDK anchors through the same identities used to place
    /// live/disk rows. Unassociated live rows never supply file-change evidence.
    pub fn turn_file_changes(&self, latest_settled: bool) -> Vec<TurnFileChanges> {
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
            let visible_tail = visible_tail.filter(|id| self.disk.entries().iter().any(|row| &row.id == *id))?;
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
    pub fn domain_state(
        &mut self,
        epoch: u64,
        selection: u64,
        info: &Value,
    ) -> Result<LiveOutcome, LiveError> {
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
        let outcome = match &mut self.live {
            Some((projection, chat)) if projection.scope() == scope && projection.backend_id() == backend => {
                projection.accept_session_state(scope, chat, &bounded)?
            }
            Some((projection, chat)) if projection.backend_id() == backend => {
                let mut rebound = chat.clone();
                rebound.rebind(scope.clone()).map_err(LiveError::Display)?;
                let result = projection.rebind_session_state(scope, &mut rebound, &bounded)?;
                *chat = rebound;
                result
            }
            _ => {
                let mut projection = LiveProjection::new(scope.clone(), backend.to_owned())?;
                let mut chat = ChatState::new(scope.clone()).map_err(LiveError::Display)?;
                let result = projection.accept_session_state(scope, &mut chat, &bounded)?;
                self.live = Some((projection, chat));
                // Both local key counters restart only at actual producer replacement.
                self.bindings.clear();
                self.live_keys.clear();
                result
            }
        };
        // A newly verified runtime may have appended model/session metadata
        // while resuming this exact file. Rebase once, without polling its bytes.
        if self.source_backend.as_deref() != Some(backend) {
            self.source_backend = Some(backend.to_owned());
            self.disk.invalidate_source();
        }
        self.publish(self.disk.can_newer());
        Ok(outcome)
    }
    pub fn domain_event(
        &mut self,
        epoch: u64,
        selection: u64,
        event: &Value,
    ) -> Result<LiveOutcome, LiveError> {
        self.verified(epoch, selection)?;
        let (projection, chat) = self.live.as_mut().ok_or(LiveError::InvalidSource)?;
        let mut event = event.clone();
        strict_identity(&mut event);
        let outcome = projection.accept_event(&self.scope, chat, &event)?;
        // Token deltas stay entirely in the live projection. Only accepted
        // append/final receipts can arm a single anchored disk rebase.
        if matches!(event["type"].as_str(), Some("message_end" | "entry_appended")) {
            self.disk.invalidate_source();
        }
        // Freeze historical bodies and render keys while tokens accumulate
        // offscreen. Timing receipts and explicit retractions still update.
        let freeze_rows = self.disk.can_newer();
        if !freeze_rows || (matches!(event["type"].as_str(), Some("message_start" | "message_end"))
            && event["message"]["role"] == "user")
            || (event["type"] == "entry_appended" && event["entry"]["customType"] == "pion-turn-timing")
        {
            if !self.publish_text_delta(&event, freeze_rows) { self.publish(freeze_rows); }
        }
        Ok(outcome)
    }

    /// Update only an already admitted row, using the producer's real message
    /// identity and its stable render key. Unknown/structural events use merge.
    fn publish_text_delta(&mut self, event: &Value, freeze_rows: bool) -> bool {
        if event["type"] != "message_update" || event["assistantMessageEvent"]["type"] != "text_delta" { return false; }
        if freeze_rows { return true; }
        let source = event.get("_pionLiveMessageId").or_else(|| event["message"].get("_pionLiveMessageId"))
            .and_then(Value::as_str);
        let Some((projection, chat)) = &self.live else { return false; };
        let Some(source) = source else { return false; };
        let mut identities = projection.identities().filter(|id| id.live_message_id.as_deref() == Some(source));
        let Some(identity) = identities.next() else { return false; };
        if identities.next().is_some() { return false; }
        let Some(key) = chat.render_key(&identity.display_id) else { return false; };
        let Some(&slot) = self.published_live.get(&key) else { return false; };
        let Some(live) = chat.entries().iter().find(|row| row.id == identity.display_id) else { return false; };
        let Some(published) = self.published.get_mut(slot) else { return false; };
        if live.role != Role::Assistant || published.role != live.role { return false; }
        // Reapply the same disk-vs-live body authority rule as structural merge.
        let persisted = self.disk.entries().iter().find(|row| row.id == published.id);
        let body = match persisted {
            Some(disk) if !(live.final_body || !disk.final_body) || (live.truncated && !disk.truncated) => disk,
            _ => live,
        };
        if published.text != body.text || published.final_body != body.final_body || published.truncated != body.truncated {
            published.text.clone_from(&body.text);
            published.final_body = body.final_body;
            published.truncated = body.truncated;
            self.display_revision += 1;
        }
        true
    }

    fn live_rows(&self) -> Vec<LiveRow> {
        let Some((projection, chat)) = &self.live else {
            return Vec::new();
        };
        chat.entries()
            .iter()
            .filter(|entry| matches!(entry.role, Role::User | Role::Assistant))
            .filter_map(|entry| {
                let key = chat.render_key(&entry.id)?;
                let sdk = match &entry.id {
                    EntryId::Sdk(id) => Some(id.clone()),
                    _ => self.bindings.get(&key).cloned(),
                };
                let input = projection.entry_input_id(&entry.id).map(str::to_owned);
                Some(LiveRow {
                    key,
                    sdk,
                    input,
                    entry: entry.clone(),
                })
            })
            .collect()
    }
    fn admit_evidence(&mut self, evidence: PageEvidence) {
        let Some(cursor) = self.disk.cursor() else {
            return;
        };
        let rows = self.live_rows();
        let mut inputs: BTreeMap<&str, Option<u64>> = BTreeMap::new();
        for row in &rows {
            if let Some(input) = row.input.as_deref() {
                inputs
                    .entry(input)
                    .and_modify(|slot| *slot = None)
                    .or_insert(Some(row.key));
            }
        }
        for (sdk, (position, input)) in evidence.matches {
            if position.is_some_and(|p| p >= cursor.total) {
                continue;
            }
            if let Some(key) = input
                .as_deref()
                .and_then(|input| inputs.get(input))
                .copied()
                .flatten()
            {
                let row = rows.iter().find(|row| row.key == key).unwrap();
                if row.sdk.as_deref().is_none_or(|bound| bound == sdk)
                    && !rows
                        .iter()
                        .any(|other| other.key != key && other.sdk.as_deref() == Some(&sdk))
                {
                    self.bindings.insert(key, sdk.clone());
                }
            }
            if rows.iter().any(|row| row.sdk.as_deref() == Some(&sdk))
                || self.bindings.values().any(|bound| bound == &sdk)
            {
                self.positions.insert(sdk, position);
            }
        }
        for (offset, sdk) in evidence.physical.into_iter().enumerate() {
            if let Some(sdk) = sdk.filter(|sdk| {
                rows.iter().any(|row| row.sdk.as_ref() == Some(sdk))
                    || self.bindings.values().any(|bound| bound == sdk)
            }) {
                self.positions
                    .insert(sdk, Some(evidence.start + offset as u64));
            }
        }
    }
    fn publish(&mut self, freeze_rows: bool) {
        let disk = self.disk.entries().to_vec();
        let live = self.live_rows();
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
            &disk,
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
        if self.times != times { self.times = times; self.display_revision += 1; }
        if freeze_rows { return; }
        let old_keys = std::mem::take(&mut self.keys);
        let old_summaries = std::mem::take(&mut self.thinking_summaries);
        let old_errors = std::mem::take(&mut self.assistant_errors);
        self.published_live.clear();
        let mut published = Vec::with_capacity(placed.len());
        let mut placed_live = BTreeMap::new();
        let live_ids_by_key: BTreeMap<_, _> = live.iter().map(|row| (row.key, &row.entry.id)).collect();
        self.keys.clear();
        self.thinking_summaries.clear();
        self.assistant_errors.clear();
        for (entry, live_key) in placed {
            if entry.role == Role::Assistant {
                let disk_final = match &entry.id {
                    EntryId::Sdk(id) => disk_index.get(id.as_str()).is_some_and(|&index| disk[index].final_body),
                    _ => false,
                };
                let live_id = live_key.and_then(|key| live_ids_by_key.get(&key)).copied();
                let live_final = live_id.and_then(|id| live_chat?.entries().iter().find(|row| &row.id == id))
                    .is_some_and(|row| row.final_body);
                let detail = if live_final {
                    live_id.and_then(|id| live_chat?.assistant_error(id))
                } else if disk_final {
                    self.disk.assistant_error(&entry.id)
                } else { None };
                if let Some(detail) = detail { self.assistant_errors.insert(entry.id.clone(), detail); }
                // The placement supplies the admitted live row, including when
                // the verified join renamed its ID or kept the disk reply body.
                let live_summary = live_key.and_then(|key| live_ids_by_key.get(&key))
                    .and_then(|id| live_chat?.thinking_summary(id));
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
            if let Some(id) = live_key.and_then(|key| live_ids_by_key.get(&key)).copied() {
                placed_live.insert(id.clone(), entry.id.clone());
            }
            self.keys.insert(entry.id.clone(), key);
            if let Some(live_key) = live_key { self.published_live.insert(live_key, published.len()); }
            published.push(entry);
        }
        // Keep exact overlap and live keys only. The cache never grows with total history.
        let live_ids: BTreeSet<_> = live.iter().filter_map(|row| row.sdk.as_deref()).collect();
        self.disk_keys
            .retain(|id, _| disk_index.contains_key(id.as_str()) || live_ids.contains(id.as_str()));
        if self.published != published || self.keys != old_keys || self.thinking_summaries != old_summaries
            || self.assistant_errors != old_errors { self.display_revision += 1; }
        self.published = published;
        self.publish_tool_groups(&disk_index, &placed_live);
    }

    fn publish_tool_groups(&mut self, disk_rows: &BTreeMap<&str, usize>, placed_live: &BTreeMap<EntryId, EntryId>) {
        let mut disk = BTreeMap::<&str, Vec<&ToolCallReceipt>>::new();
        let mut owners = BTreeMap::<String, EntryId>::new();
        let mut conflicts = self.disk.ambiguous_tool_calls().clone();
        for call in self.disk.history_tool_calls() {
            disk.entry(call.entry_id.as_str()).or_default().push(call);
            owners.insert(call.call_id.clone(), EntryId::Sdk(call.entry_id.clone()));
        }
        // An older page is wholly disk-owned, even when a live row overlaps it.
        let projection = self.live.as_ref().map(|(projection, _)| projection)
            .filter(|p| !self.disk.can_newer() && p.scope() == &self.scope);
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
        let mut groups = Vec::new();
        for entry in &self.published {
            let Some(key) = self.render_key(&entry.id) else { continue; };
            if entry.role == Role::User { user = Some((key, &entry.id)); continue; }
            if entry.role != Role::Assistant { continue; }
            let stream = live.get(&entry.id).map(Vec::as_slice).unwrap_or_default();
            let persisted = match &entry.id {
                EntryId::Sdk(id) if disk_rows.contains_key(id.as_str()) => Some(disk.remove(id.as_str()).unwrap_or_default()),
                _ => None,
            };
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
            groups.push(ToolActivityGroup {
                assistant_key: key, assistant_id: entry.id.clone(),
                user_key: user.map(|(key, _)| key), user_id: user.map(|(_, id)| id.clone()),
                summary: ToolActivitySummary::from_calls(&calls), calls,
            });
        }
        if self.tool_groups != groups { self.display_revision += 1; }
        self.tool_groups = groups;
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
    Some(result)
}

fn id(value: &Value) -> Option<&str> {
    value
        .as_str()
        .filter(|id| !id.is_empty() && !id.contains('\0') && id.encode_utf16().count() <= 512)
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

struct LiveRow {
    key: u64,
    sdk: Option<String>,
    input: Option<String>,
    entry: Entry,
}

#[derive(Default)]
struct PageEvidence {
    start: u64,
    matches: BTreeMap<String, (Option<u64>, Option<String>)>,
    physical: Vec<Option<String>>,
}
impl PageEvidence {
    fn read(value: &Value) -> Self {
        let physical = value["page"]["entries"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|entry| id(&entry["id"]).map(str::to_owned))
            .collect();
        let mut matches = BTreeMap::new();
        let mut dup_entries = BTreeSet::new();
        let mut seen_inputs = BTreeSet::new();
        let mut dup_inputs = BTreeSet::new();
        if let Some(receipts) = value["liveMatches"]
            .as_array()
            .filter(|items| items.len() <= 456)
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
                if dup_entries.contains(sdk.as_str()) {
                    return None;
                }
                Some((
                    sdk,
                    (
                        pos,
                        input
                            .filter(|input| !dup_inputs.contains(input))
                            .map(str::to_owned),
                    ),
                ))
            })
            .collect();
        Self { start: value["page"]["start"].as_u64().unwrap_or(0), matches, physical }
    }
}

fn merge(
    disk: &[Entry],
    index: &BTreeMap<&str, usize>,
    live: &[LiveRow],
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
    let shared = |i: usize, row: &LiveRow| {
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
    let mut slots = vec![Vec::new(); disk.len() + 1];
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
        let mut entry = row.entry.clone();
        if let Some(sdk) = &row.sdk {
            entry.id = EntryId::Sdk(sdk.clone());
        }
        slots[slot].push((entry, Some(row.key)));
    }
    let mut result = Vec::new();
    for (i, entry) in disk.iter().enumerate() {
        result.extend(slots[i].drain(..).rev());
        if let Some(row) = overlays.get(&i) {
            let mut merged = entry.clone();
            if (row.entry.final_body || !entry.final_body)
                && (!row.entry.truncated || entry.truncated)
            {
                merged = row.entry.clone();
                merged.id = entry.id.clone();
            }
            result.push((merged, Some(row.key)));
        } else {
            result.push((entry.clone(), None));
        }
    }
    result.extend(slots.last_mut().unwrap().drain(..).rev());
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
    fn text_delta_reuses_persisted_bodies_and_only_revises_changed_display() {
        let mut h = HistoryLive::new_legacy(HistoryTarget { cwd: "/w".into(),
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
    fn transfer_middle_has_no_display_revision() {
        let mut h = HistoryLive::new(HistoryTarget { cwd: "/w".into(),
            session_path: "/sdk/a.jsonl".into(), session_id: "a".into() }, 1, 1).unwrap();
        let request = h.begin(HistoryAction::Latest, 1).unwrap();
        let before = h.display_revision();
        assert!(!h.receive_preserving(chunk(&request, "source", 0, 0, 2, vec![user("one")]), None));
        assert_eq!(h.display_revision(), before);
    }

    #[test]
    fn zero_delta_reselection_retickets_latent_pixels_only_after_acceptance() {
        let mut h = HistoryLive::new(HistoryTarget { cwd: "/w".into(),
            session_path: "/sdk/a.jsonl".into(), session_id: "a".into() }, 1, 1).unwrap();
        let request = h.begin(HistoryAction::Latest, 10).unwrap();
        assert!(h.receive_preserving(chunk(&request, "r1", 0, 0, 1, vec![user("u0")]), None));
        let id = EntryId::Sdk("u0".into());
        h.user_images.insert(id.clone(), slots());
        assert!(h.history_user_images(&id).is_some());
        h.set_active(false);
        assert!(h.history_user_images(&id).is_none());
        h.set_active(true);
        assert!(h.history_user_images(&id).is_none());
        h.activate(1, 3).unwrap();
        let request = h.begin(HistoryAction::Latest, 20).unwrap();
        assert_eq!(request.params["transfer"]["baseRevision"], "r1");
        assert!(h.history_user_images(&id).is_none());
        assert!(h.receive_preserving(chunk(&request, "r1", 1, 1, 1, vec![]), None));
        assert_eq!(h.history_user_images(&id).unwrap().page_ticket, 20);
        h.closed(1);
        assert!(h.user_images.is_empty());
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
        h.set_active(false);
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
