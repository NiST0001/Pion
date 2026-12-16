//! Pure GUI history controller: interactive SDK windows and complete read-only snapshots.
//! No I/O, SDK client or execution.
//! `Response` must arrive from the owning, bounded agent_wire connection. JSON
//! target equality supplies a display fence, not authentication of a producer.
use std::{collections::{BTreeMap, BTreeSet}, sync::Arc};
use serde_json::{json, Value};
use crate::{
    agent_wire::{ReadMethod, Response},
    chat_state::{ChatScope, ChatState, Entry, EntryId, Frozen, HistoryError, HistoryTicket, Role},
    history_index::{IndexPager, HistoryIndex},
    history_projection::{project_history, HistoryCursor, ProjectedToolImages, ProjectedUserImages, ToolCallReceipt},
    live_projection::{LiveProjection, LiveError, LiveOutcome},
};

mod complete;
mod retained;
use retained::Retained;
#[cfg(test)]
#[path = "history_browser/complete_tests.rs"]
mod complete_tests;
use complete::{CompleteCache, CompleteTransfer, ContextPreview};
#[doc(hidden)]
pub use complete::{ContextIndexRead, EarlyHistoryIndex};
const LIMIT: u64 = 80;
use crate::agent_wire::SAFE_INTEGER;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryTarget { pub cwd: String, pub session_path: String, pub session_id: String }
#[derive(Clone, Debug)]
pub enum HistoryAction {
    Continue, Latest, Older, Newer, ScrollOlder, ScrollNewer,
    // Interactive scrolling extends the connected span by the missing slots.
    ExtendOlder, ExtendNewer,
    Index, Jump { entry_id: String }, Refresh { entry_id: String },
    RefreshSpan { entry_id: String, through: String },
    RefreshTail { entry_id: String },
}

impl HistoryAction {
    pub fn latest(&self) -> bool { matches!(self, Self::Latest | Self::RefreshTail { .. }) }

    pub fn anchored_scroll(&self) -> bool {
        matches!(self, Self::ScrollOlder | Self::ScrollNewer | Self::ExtendOlder | Self::ExtendNewer)
    }
}
#[derive(Clone, Debug)]
pub struct HistoryRequest { pub ticket: u64, pub method: ReadMethod, pub params: Value }
#[derive(Clone)]
struct Pending {
    request: HistoryRequest, scope: ChatScope, before: Option<u64>, revision: Option<String>,
    cursor: Option<HistoryCursor>, display: Option<HistoryTicket>, retired: bool,
    requires_anchor: bool, jump_entry: Option<String>,
}
pub struct HistoryBrowser {
    target: HistoryTarget, chat: ChatState, active: bool, closed: bool,
    pending: Option<Pending>, last_ticket: u64, cursor: Option<HistoryCursor>,
    revision: Option<String>, index: Option<HistoryIndex>, index_ticket: Option<u64>, skipped: usize,
    index_pager: Option<IndexPager>,
    retained: Option<Retained>,
    physical_positions: Frozen<BTreeMap<String, u64>>,
    tool_calls: Frozen<Vec<ToolCallReceipt>>,
    ambiguous_tool_calls: Frozen<BTreeSet<String>>,
    turn_file_changes: Arc<Vec<crate::turn_file_changes::HistoryTurnFileChanges>>,
    user_images: BTreeMap<EntryId, ProjectedUserImages>,
    tool_images: BTreeMap<String, ProjectedToolImages>,
    image_page_ticket: Option<u64>,
    error: Option<&'static str>, live: Option<LiveProjection>,
    source_refresh: bool,
    complete: bool,
    complete_cache: Option<Arc<CompleteCache>>,
    context_preview: Option<Arc<ContextPreview>>,
    early_index: Option<EarlyHistoryIndex>,
    context_index_retired: bool,
    complete_display_token: Option<u64>,
    /// Display-only provenance, independent of current read authority.
    displayed_index_ticket: Option<u64>,
    /// Revision we can offer for producer comparison. A root takes it at begin:
    /// Node can replace its comparison snapshot before Rust accepts the final.
    complete_base: Option<String>,
    transfer: Option<CompleteTransfer>,
    accepted_prefix: u64,
    last_complete_reused: bool,
}
fn text(value: &str) -> bool {
    !value.is_empty() && !value.contains('\0')
}
fn scope(target: &HistoryTarget, epoch: u64, selection: u64) -> ChatScope {
    // backend/branch are LOCAL display source generations only. No SDK backend
    // has been started, and no SDK source ID, entry ID or clock is fabricated.
    ChatScope { connection: epoch, selection, backend: epoch, branch: epoch,
        cwd: target.cwd.clone(), session_path: target.session_path.clone() }
}
impl HistoryBrowser {
    pub fn new(target: HistoryTarget, epoch: u64, selection: u64) -> Result<Self, &'static str> {
        if epoch == 0 || selection == 0 || selection > SAFE_INTEGER
            || !text(&target.cwd) || !text(&target.session_path) || !text(&target.session_id) {
            return Err("invalid history target");
        }
        let chat = ChatState::new(scope(&target, epoch, selection))?;
        Ok(Self { target, chat, active: true, closed: false, pending: None, last_ticket: 0,
            cursor: None, revision: None, index: None, index_ticket: None, skipped: 0, index_pager: None, retained: None, physical_positions: Frozen::default(),
            tool_calls: Frozen::default(), ambiguous_tool_calls: Frozen::default(),
            turn_file_changes: Arc::default(), user_images: BTreeMap::new(), tool_images: BTreeMap::new(), image_page_ticket: None,
            error: None, live: None, source_refresh: false, complete: false,
            complete_cache: None, context_preview: None, early_index: None, context_index_retired: false,
            complete_display_token: None, displayed_index_ticket: None, complete_base: None,
            transfer: None, accepted_prefix: 0, last_complete_reused: false })
    }
    pub fn new_windowed(target: HistoryTarget, epoch: u64, selection: u64) -> Result<Self, &'static str> {
        let mut browser = Self::new(target, epoch, selection)?;
        browser.retained = Some(Retained::default());
        Ok(browser)
    }
    pub fn new_complete(target: HistoryTarget, epoch: u64, selection: u64) -> Result<Self, &'static str> {
        let mut browser = Self::new(target, epoch, selection)?;
        browser.complete = true;
        Ok(browser)
    }
    /// Move staging into pure work. The view retains its last accepted body
    /// and the exact local publication fence while the worker owns the reply.
    #[doc(hidden)]
    pub fn take_response_work(&mut self) -> Self {
        Self { index_pager: self.index_pager.take(), user_images: std::mem::take(&mut self.user_images),
            tool_images: std::mem::take(&mut self.tool_images), transfer: self.transfer.take(),
            ..self.publication_snapshot() }
    }
    /// Share the accepted disk lane, leaving mutable transfer/preview staging in place.
    #[doc(hidden)]
    pub fn publication_snapshot(&self) -> Self {
        Self { target: self.target.clone(), chat: self.chat.clone(), active: self.active, closed: self.closed,
            pending: self.pending.clone(), last_ticket: self.last_ticket, cursor: self.cursor.clone(),
            revision: self.revision.clone(), index: self.index.clone(), index_ticket: self.index_ticket,
            skipped: self.skipped, index_pager: None, retained: self.retained.clone(), physical_positions: self.physical_positions.clone(),
            tool_calls: self.tool_calls.clone(), ambiguous_tool_calls: self.ambiguous_tool_calls.clone(),
            turn_file_changes: self.turn_file_changes.clone(), user_images: BTreeMap::new(),
            tool_images: BTreeMap::new(), image_page_ticket: self.image_page_ticket,
            error: self.error, live: self.live.clone(), source_refresh: self.source_refresh, complete: self.complete,
            complete_cache: self.complete_cache.clone(), context_preview: self.context_preview.clone(), early_index: None,
            context_index_retired: self.context_index_retired, complete_display_token: self.complete_display_token,
            displayed_index_ticket: self.displayed_index_ticket,
            complete_base: self.complete_base.clone(), transfer: None, accepted_prefix: self.accepted_prefix,
            last_complete_reused: self.last_complete_reused }
    }
    /// Remember scope-interrupted refreshes before retiring the read. `pending`
    /// covers wire/worker ownership; `transfer` also covers the gap between chunks.
    #[doc(hidden)]
    pub fn preserve_interrupted_refresh(&mut self) {
        if self.complete && self.loaded() && self.pending() { self.source_refresh = true; }
    }
    /// Retire display only. The transport owner still drains the original wire slot.
    #[doc(hidden)]
    pub fn abandon_read(&mut self) -> Option<impl Send + use<>> {
        let pending = self.pending.take();
        // A gesture can supersede the measured anchor or an explicit jump
        // to Latest on reselect. The visible run still needs confirmation.
        if self.awaiting_window_confirmation() && pending.as_ref().is_some_and(|p| p.display.is_some()) {
            self.source_refresh = true;
        }
        let transfer = self.transfer.take();
        let pager = self.index_pager.take();
        if let Some(ticket) = pending.as_ref().and_then(|p| p.display.as_ref())
            .or_else(|| transfer.as_ref().map(CompleteTransfer::display_ticket)) {
            let _ = self.chat.finish_history(ticket, Err(HistoryError::ReadFailed));
        }
        (transfer.is_some() || pager.is_some()).then_some((transfer, pager))
    }
    #[doc(hidden)]
    pub fn holds_work(&self, ticket: u64) -> bool {
        self.pending.as_ref().is_some_and(|pending|
            pending.request.ticket == ticket && pending.scope == *self.chat.scope())
    }
    #[doc(hidden)]
    pub fn accepts_work(&self, ticket: u64) -> bool {
        self.active && !self.closed && self.holds_work(ticket)
            && self.pending.as_ref().is_some_and(|pending| !pending.retired)
    }
    pub fn is_complete_mode(&self) -> bool { self.complete }
    pub fn has_complete_cache(&self) -> bool { self.complete_cache.is_some() }
    /// Projection ordering only; physical G1 ownership stays with the guardian.
    #[doc(hidden)]
    pub fn transport_ticket(&self) -> u64 { self.last_ticket }
    pub fn is_context_preview(&self) -> bool { self.context_preview.is_some() }
    pub fn wants_context_preview(&self) -> bool {
        !self.loaded() && !self.has_complete_cache() && self.context_preview.as_ref()
            .is_none_or(|preview| preview.chat.scope() != self.chat.scope())
    }
    /// Only a real SDK user row in the currently shown preview can supply a
    /// reading anchor; preview ordinals never serve as branch coordinates.
    pub fn context_user_anchor(&self, entry_id: &str) -> bool {
        self.context_preview.as_ref().is_some_and(|preview| preview.chat.scope() == self.chat.scope()
            && preview.chat.entries().iter().any(|row|
                row.role == Role::User && matches!(&row.id, EntryId::Sdk(id) if id == entry_id)))
    }
    #[doc(hidden)]
    pub fn same_context_preview(&self, other: &Self) -> bool {
        match (&self.context_preview, &other.context_preview) {
            (None, None) => true,
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }
    pub fn load_continuation(&mut self, ticket: u64) -> Result<HistoryRequest, &'static str> {
        self.begin(HistoryAction::Continue, ticket)
    }
    pub fn has_continuation(&self) -> bool { self.continuation_root().is_some() }
    #[doc(hidden)]
    pub fn continuation_root(&self) -> Option<u64> {
        self.transfer.as_ref().filter(|_| self.pending.is_none() && self.active && !self.closed)
            .map(|transfer| transfer.origin_wire_ticket)
    }
    #[doc(hidden)]
    pub fn fail_continuation(&mut self, root: u64, error: &'static str) -> Option<impl Send + use<>> {
        if self.continuation_root() != Some(root) { return None; }
        let retired = self.abandon_read();
        self.error = Some(error);
        retired
    }
    #[doc(hidden)]
    pub fn continuation_source_retired(&self) -> bool { self.loaded() && self.source_refresh }
    pub fn accepted_prefix(&self) -> u64 { self.accepted_prefix }
    /// Read after a successful root or window commit. Only the disk projection
    /// was reused; the new read, index and image tickets still take effect.
    pub fn last_complete_reused(&self) -> bool { self.last_complete_reused }
    /// Accepted logical read identity. Complete transfers keep their first wire
    /// ticket across all chunks; interactive windows keep their own page ticket.
    pub fn completed_read_ticket(&self) -> Option<u64> { self.image_page_ticket }
    pub fn awaiting_window_confirmation(&self) -> bool {
        self.retained.is_some() && self.loaded() && self.image_page_ticket.is_none()
    }
    pub fn physical_position(&self, entry_id: &str) -> Option<u64> {
        if let Some(cache) = &self.complete_cache { cache.physical_position(entry_id) }
        else { self.physical_positions.get(entry_id).copied() }
    }
    /// Caller supplies a monotonically increasing selection even for A→B→A.
    /// Retiring a display intent retains its actual request slot until reply/Closed.
    pub fn activate(&mut self, epoch: u64, selection: u64) -> Result<(), &'static str> {
        if epoch == 0 || selection == 0 || selection > SAFE_INTEGER { return Err("invalid history generation"); }
        let current = self.chat.scope();
        if epoch < current.connection || selection <= current.selection
            || (self.closed && epoch == current.connection) { return Err("stale history selection"); }
        let new_producer = epoch != current.connection;
        self.retire_idle_transfer();
        self.chat.rebind(scope(&self.target, epoch, selection))?;
        if new_producer { self.complete_base = None; }
        if self.complete {
            // A cached body remains readable; this selection needs its own
            // fixed-source receipt before adopting the cached branch leaf.
            self.source_refresh = true;
        } else {
            // Keep the resident window's rail visible while the new selection
            // obtains its own read ticket. A different producer starts cold.
            self.index_ticket = None;
            if new_producer || self.retained.is_none() { self.displayed_index_ticket = None; }
        }
        self.error = None;
        self.index_pager = None;
        self.retire_page_images();
        if let Some(live) = self.live.as_mut() { live.retire(); }
        if let Some(pending) = &mut self.pending { pending.retired = true; }
        self.active = true; self.closed = false;
        Ok(())
    }
    pub fn set_active(&mut self, active: bool) {
        self.active = active;
        if !active {
            self.retire_idle_transfer();
            self.index_pager = None;
            self.retire_page_images();
            if let Some(pending) = &mut self.pending { pending.retired = true; }
            // A hidden source stays permanently retired until activate advances
            // selection. Reusing its local IDs/counters could alias old live rows.
            if let Some(live) = self.live.as_mut() { live.retire(); }
        }
    }
    pub fn begin(&mut self, action: HistoryAction, ticket: u64) -> Result<HistoryRequest, &'static str> {
        if !self.active || self.closed { return Err("history view inactive"); }
        if self.pending.is_some() { return Err("history request still pending"); }
        if ticket == 0 || ticket <= self.last_ticket { return Err("stale history ticket"); }
        if self.complete { return self.begin_complete(action, ticket); }
        let latest = action.latest();
        let refresh = matches!(&action, HistoryAction::Refresh { .. } | HistoryAction::RefreshSpan { .. });
        let requires_anchor = action.anchored_scroll() || refresh;
        if self.source_refresh && !latest && !refresh { return Err("history source refresh required"); }
        if !latest && !self.loaded() { return Err("history page required"); }
        let method = if matches!(&action, HistoryAction::Index) { ReadMethod::HistoryIndex } else { ReadMethod::HistoryPage };
        let mut limit = LIMIT;
        let before = match &action {
            HistoryAction::Continue => return Err("no history continuation"),
            HistoryAction::Latest | HistoryAction::RefreshTail { .. } | HistoryAction::Index
            | HistoryAction::Refresh { .. } | HistoryAction::RefreshSpan { .. } => None,
            HistoryAction::Older | HistoryAction::Newer if self.retained.is_some() => {
                let span = self.overlap_span(&action)?;
                limit = span.end - span.start;
                Some(span.end)
            }
            HistoryAction::Older => Some(self.cursor.as_ref().filter(|c| c.start > 0).ok_or("no older page")?.start),
            HistoryAction::Newer => {
                let c = self.cursor.as_ref().filter(|c| c.end < c.total).ok_or("no newer page")?;
                Some(c.total.min(c.end.saturating_add(LIMIT)))
            }
            HistoryAction::ScrollOlder | HistoryAction::ScrollNewer | HistoryAction::ExtendOlder | HistoryAction::ExtendNewer => {
                let span = self.overlap_span(&action)?;
                limit = span.end - span.start;
                Some(span.end)
            }
            HistoryAction::Jump { entry_id } => {
                let index = self.index().ok_or("history index required")?;
                let landmark = index.landmarks.iter().find(|item| &item.entry_id == entry_id).ok_or("unknown history entry")?;
                // The real physical entryIndex is the only navigation coordinate.
                let start = landmark.entry_index;
                let end = index.total.min(start.saturating_add(LIMIT));
                if let Some(cache) = &self.retained {
                    let span = cache.missing(start..end, false);
                    // A retained destination is scheduled locally by the owner.
                    limit = (span.end - span.start).max(1);
                    Some(start + limit)
                } else { Some(end) }
            }
        };
        let revision = if latest || refresh { None } else { Some(self.revision.clone().ok_or("history source required")?) };
        let target = json!({"cwd":self.target.cwd,"sessionPath":self.target.session_path,
            "sessionId":self.target.session_id,"selectionRevision":self.chat.scope().selection});
        let mut params = if method == ReadMethod::HistoryIndex { json!({"target":target,"sourceRevision":revision,
            "cursor":self.index_pager.as_ref().map_or(0, IndexPager::cursor),"limit":4096}) }
            else { json!({"target":target,"sourceRevision":revision,"before":before,"limit":limit}) };
        if let HistoryAction::Refresh { entry_id } | HistoryAction::RefreshSpan { entry_id, .. }
            | HistoryAction::RefreshTail { entry_id } = &action {
            if !text(entry_id) { return Err("invalid history anchor"); }
            params[if latest { "tailFromEntryId" } else { "anchorEntryId" }] = json!(entry_id);
            if let HistoryAction::RefreshSpan { through, .. } = &action { params["throughEntryId"] = json!(through); }
        }
        if self.awaiting_window_confirmation() && (refresh || latest && !self.can_newer()) {
            params["cachedRevision"] = json!(self.revision);
        }
        let request = HistoryRequest { ticket, method, params };
        let display = if method == ReadMethod::HistoryPage { Some(self.chat.begin_history()?) } else { None };
        self.last_ticket = ticket;
        if latest || refresh { self.source_refresh = false; }
        let jump_entry = if let HistoryAction::Jump { entry_id } = action { Some(entry_id) } else { None };
        self.pending = Some(Pending { request: request.clone(), scope: self.chat.scope().clone(), before,
            revision, cursor: self.cursor.clone(), display, retired: false, requires_anchor, jump_entry });
        self.error = None;
        Ok(request)
    }
    fn overlap_span(&self, action: &HistoryAction) -> Result<std::ops::Range<u64>, &'static str> {
        let cursor = self.cursor.as_ref().ok_or("history page required")?;
        let older = matches!(action, HistoryAction::ExtendOlder | HistoryAction::ScrollOlder | HistoryAction::Older);
        let count = if action.anchored_scroll() { LIMIT / 2 } else { LIMIT };
        if let Some(cache) = &self.retained {
            let span = if older {
                cursor.start.saturating_sub(count)..cursor.start
            } else {
                cursor.end..cursor.total.min(cursor.end + count)
            };
            if span.is_empty() { return Err("no adjacent history"); }
            return Ok(cache.missing(span, older));
        }
        let end = match action {
            HistoryAction::ExtendOlder | HistoryAction::ExtendNewer => return Err("interactive history required"),
            // A byte-packed tail can be shorter than half a page. Keep its
            // leading seam instead of jumping over the preceding entries.
            HistoryAction::ScrollOlder if cursor.start > 0 => Ok(cursor.end.min(cursor.start + LIMIT / 2)),
            HistoryAction::ScrollNewer if cursor.end < cursor.total => Ok(cursor.total.min(cursor.end.saturating_add(LIMIT / 2))),
            HistoryAction::ScrollOlder => Err("no older page"),
            HistoryAction::ScrollNewer => Err("no newer page"),
            _ => Err("not an overlap action"),
        }?;
        Ok(end.saturating_sub(LIMIT)..end)
    }
    /// The anchor must survive the combined projection, even when the wire
    /// request contains only new rows.
    pub fn can_overlap_history(&self, action: &HistoryAction, entry_id: &str) -> bool {
        if !self.active || self.closed || self.pending() || !self.loaded() { return false; }
        let Ok(span) = self.overlap_span(action) else { return false; };
        if self.retained.is_some() { return self.physical_positions.contains_key(entry_id); }
        self.physical_positions.get(entry_id).is_some_and(|position| span.contains(position))
    }
    /// Only a confirmed pre-admission failure may use this (no request was sent).
    pub fn admission_failed(&mut self, ticket: u64) { drop(self.take_admission_failure(ticket)); }
    #[doc(hidden)]
    pub fn take_admission_failure(&mut self, ticket: u64) -> impl Send + use<> {
        let mut retired = None;
        if self.pending.as_ref().is_some_and(|p| p.request.ticket == ticket) {
            let pending = self.pending.take().unwrap();
            // A continuation may be unsent after earlier chunks were dispatched.
            // Only an unsent root can return its original comparison base.
            if pending.scope == *self.chat.scope()
                && let Some(root) = self.transfer.as_mut().filter(|t| t.origin_wire_ticket == ticket) {
                self.complete_base = root.base.take();
            }
            retired = self.transfer.take();
            self.finish_failed(&pending, "history admission failed");
        }
        retired
    }
    /// Logical rejection retires publication; it supplies no actual close receipt.
    pub fn reject(&mut self, ticket: u64) {
        if let Some(p) = self.pending.as_mut().filter(|p| p.request.ticket == ticket) { p.retired = true; }
    }
    fn finish_failed(&mut self, pending: &Pending, error: &'static str) {
        if self.complete { self.transfer = None; }
        if pending.request.method == ReadMethod::HistoryIndex { self.index_pager = None; }
        if let Some(ticket) = &pending.display { let _ = self.chat.finish_history(ticket, Err(HistoryError::ReadFailed)); }
        if !pending.retired && self.active && pending.scope == *self.chat.scope() { self.error = Some(error); }
    }
    pub fn owns_response(&self, response: &Response) -> bool {
        self.pending.as_ref().is_some_and(|pending|
            response.connection_epoch == pending.scope.connection && response.ticket == pending.request.ticket
                && response.method == pending.request.method)
    }
    pub fn receive(&mut self, response: Response) -> bool {
        self.receive_preserving(response, None)
    }
    /// Scrolling requires a measured SDK anchor; a jump requires its exact indexed
    /// user row. Missing anchors drain the response while preserving the old window.
    pub fn receive_preserving(&mut self, response: Response, anchor: Option<&str>) -> bool {
        // Wrong method/epoch/ticket is not evidence that this request completed.
        if !self.owns_response(&response) { return false; }
        let pending = self.pending.take().unwrap();
        if pending.retired || !self.active || pending.scope != *self.chat.scope() {
            self.finish_failed(&pending, "retired history response"); return false;
        }
        let value = match response.result {
            Ok(value) => value,
            Err(_) => { self.finish_failed(&pending, "history read failed"); return false; }
        };
        // This DTO is emitted only after a complete host read and owner check.
        // A changed source retires its coordinates, never the accepted display.
        if value.as_object().is_some_and(|v| v.len() == 2)
            && value["sourceInvalidated"] == true && value["target"] == pending.request.params["target"]
        {
            if let Some(ticket) = &pending.display { let _ = self.chat.finish_history(ticket, Err(HistoryError::ReadFailed)); }
            self.transfer = None;
            self.invalidate_index();
            self.source_refresh = !self.is_context_preview() && pending.revision.is_some();
            self.error = if self.is_context_preview() { Some("history read failed") }
                else { pending.revision.is_none().then_some("history anchor unavailable") };
            return false;
        }
        if self.complete {
            return match self.receive_complete(&pending, value) {
                Ok(committed) => committed,
                Err(error) => { self.finish_failed(&pending, error); false }
            };
        }
        if let Some(window) = value.get("retainedWindow") {
            let params = &pending.request.params;
            let current = params.get("cachedRevision").is_some_and(|revision| revision == &value["sourceRevision"])
                && value["target"] == params["target"]
                && pending.cursor.as_ref().is_some_and(|cursor| *window == json!({"total":cursor.total,"leafId":cursor.leaf_id}))
                && (!pending.requires_anchor || anchor.is_some_and(|id| params["anchorEntryId"] == id
                    && self.physical_position(id).is_some()));
            if !current || self.chat.confirm_history_window(pending.display.as_ref().unwrap()) != Ok(true) {
                self.finish_failed(&pending, "invalid retained history window"); return false;
            }
            self.last_complete_reused = true;
            self.image_page_ticket = Some(pending.request.ticket);
            self.displayed_index_ticket = self.index.as_ref().map(|_| pending.request.ticket);
            self.index_ticket = self.displayed_index_ticket;
            return true;
        }
        if pending.request.method == ReadMethod::HistoryIndex {
            let result = pending.revision.as_deref().zip(pending.cursor.as_ref()).map(|(revision, cursor)|
                self.index_pager.get_or_insert_with(IndexPager::default).append(
                    &pending.scope, &self.target.session_id, pending.scope.selection, revision, cursor, &value));
            match result {
                Some(Ok(index)) => {
                    if let Some(index) = index {
                        self.index = Some(index);
                        self.index_ticket = Some(pending.request.ticket);
                        self.displayed_index_ticket = self.index_ticket;
                        self.index_pager = None;
                    }
                    self.error = None;
                    true
                }
                _ => { self.finish_failed(&pending, "invalid history index"); false }
            }
        } else {
            // An anchor refresh is located by the host in the new branch, so its
            // physical end comes from that verified response, never the old page.
            let refresh_anchor = pending.request.params["anchorEntryId"].as_str();
            let before = if refresh_anchor.is_some() { value["page"]["end"].as_u64() } else { pending.before };
            // Oversized windows cover the measured SDK interval exactly:
            // through the last visible row, or the branch end when following.
            let through = pending.request.params["throughEntryId"].as_str();
            let from = if through.is_some() { refresh_anchor } else { pending.request.params["tailFromEntryId"].as_str() };
            let mut limit = pending.request.params["limit"].as_u64().unwrap_or(LIMIT);
            if let Some(from) = from
                && let Some(rows) = value["page"]["entries"].as_array()
                && rows.first().is_some_and(|row| row["id"] == from)
                && through.is_none_or(|id| rows.last().is_some_and(|row| row["id"] == id))
            {
                limit = limit.max(rows.len() as u64);
            }
            let mut projected = match project_history(&pending.scope, &self.target.session_id, pending.scope.selection,
                pending.revision.as_deref(), before, limit, &value) {
                Ok(page) => page,
                Err(_) => {
                    self.retire_page_images();
                    self.finish_failed(&pending, "invalid history page"); return false;
                }
            };
            // A pinned source must keep its physical branch identity across pages.
            if pending.revision.is_some() && pending.cursor.as_ref().is_some_and(|old|
                old.total != projected.cursor.total || old.leaf_id != projected.cursor.leaf_id) {
                self.retire_page_images();
                self.finish_failed(&pending, "history branch changed"); return false;
            }
            let source_changed = self.revision.as_deref() != Some(projected.source_revision.as_str())
                || self.cursor.as_ref().is_some_and(|old| old.total != projected.cursor.total || old.leaf_id != projected.cursor.leaf_id);
            if source_changed { self.retire_page_images(); }
            if self.retained.is_some() && projected.omitted_suffix_entries == 0 {
                let mut retained = if source_changed { Retained::default() } else { self.retained.clone().unwrap() };
                retained.insert(&mut projected, value["page"]["entries"].as_array().unwrap());
                let result = retained.project(projected.cursor, projected.source_revision);
                let (mut joined, positions) = match result {
                    Ok(result) => result,
                    Err(error) => { self.finish_failed(&pending, error); return false; }
                };
                joined.user_images = projected.user_images;
                joined.tool_images = projected.tool_images;
                return self.commit_window(&pending, joined, positions, Some(retained), source_changed, anchor);
            }
            // Use the raw branch slice, not the display row ordinal. If a legacy
            // latest page is shortened, leave physical overlap unverified.
            let positions = if projected.omitted_suffix_entries == 0 {
                let ids: BTreeSet<_> = projected.window.entries.iter().filter_map(|entry| match &entry.id {
                    EntryId::Sdk(id) => Some(id.as_str()),
                    _ => None,
                }).collect();
                value["page"]["entries"].as_array().into_iter().flatten().enumerate()
                    .filter_map(|(offset, raw)| {
                        let id = raw["id"].as_str().filter(|id| ids.contains(*id))?;
                        Some((id.to_owned(), projected.cursor.start + offset as u64))
                    }).collect()
            } else { BTreeMap::new() };
            self.commit_window(&pending, projected, positions, self.retained.as_ref().map(|_| Retained::default()), source_changed, anchor)
        }
    }

    fn commit_window(&mut self, pending: &Pending, projected: crate::history_projection::ProjectedHistory,
        positions: BTreeMap<String, u64>, retained: Option<Retained>, source_changed: bool, anchor: Option<&str>) -> bool {
        let refresh_anchor = pending.request.params["anchorEntryId"].as_str();
        let jump_entry = pending.jump_entry.as_deref();
        if (pending.requires_anchor && anchor.is_none())
            || refresh_anchor.is_some_and(|entry| anchor != Some(entry))
            || jump_entry.zip(anchor).is_some_and(|(entry, anchor)| entry != anchor)
            || jump_entry.or(anchor).is_some_and(|id| !projected.window.entries.iter().any(|entry|
                matches!(&entry.id, EntryId::Sdk(sdk_id) if sdk_id == id)
                    && (jump_entry.is_none() || entry.role == Role::User))) {
            self.finish_failed(pending, "history anchor unavailable"); return false;
        }
        // ChatState commits whole windows and preserves exact-ID render keys,
        // complete text and authoritative empty finals. No live rows are added here.
        if self.chat.finish_history_with_times(pending.display.as_ref().unwrap(), projected.window, projected.times) != Ok(true) {
            self.retire_page_images();
            self.error = Some("invalid history window"); return false;
        }
        self.chat.apply_history_summaries(projected.thinking_summaries, source_changed);
        self.chat.apply_history_costs(projected.costs, source_changed);
        self.chat.replace_history_errors(projected.assistant_errors);
        if source_changed {
            self.index_pager = None;
            self.index = None;
            self.displayed_index_ticket = None;
        }
        self.context_preview = None;
        if self.index.is_some() && (self.displayed_index_ticket.is_none() || self.awaiting_window_confirmation()) {
            self.displayed_index_ticket = Some(pending.request.ticket);
        }
        self.index_ticket = self.displayed_index_ticket;
        self.last_complete_reused = false;
        self.retained = retained;
        self.cursor = Some(projected.cursor); self.revision = Some(projected.source_revision);
        self.physical_positions = Frozen::from(positions);
        self.turn_file_changes = projected.turn_file_changes.into();
        self.tool_calls = projected.tool_calls.into();
        self.ambiguous_tool_calls = projected.ambiguous_tool_calls.into();
        self.user_images = projected.user_images;
        self.tool_images = projected.tool_images;
        self.image_page_ticket = Some(pending.request.ticket);
        self.skipped = projected.skipped_entries; self.error = None;
        true
    }
    /// Invoke exclusively from the parent's REAL owner Closed event after its
    /// process/stdio/I/O barrier. Timeout, hidden, EOF or logical stop never call it.
    pub fn closed(&mut self, epoch: u64) { drop(self.take_closed(epoch)); }
    #[doc(hidden)]
    pub fn take_closed(&mut self, epoch: u64) -> impl Send + use<> {
        let owns_scope = self.chat.scope().connection == epoch;
        // Move heavy staging before settling its display ticket. A previous
        // epoch may drain its old pending slot without touching a new scope.
        let pending = self.pending.take_if(|p| p.scope.connection == epoch);
        let transfer = if owns_scope || pending.is_some() { self.transfer.take() } else { None };
        let pager = if owns_scope || pending.as_ref().is_some_and(|p| p.request.method == ReadMethod::HistoryIndex) {
            self.index_pager.take()
        } else { None };
        if let Some(pending) = pending {
            if let Some(ticket) = &pending.display { let _ = self.chat.finish_history(ticket, Err(HistoryError::ReadFailed)); }
            if !pending.retired && owns_scope && self.active { self.error = Some("history connection closed"); }
        } else if let Some(transfer) = &transfer {
            let _ = self.chat.finish_history(transfer.display_ticket(), Err(HistoryError::ReadFailed));
        }
        let cache = owns_scope.then(|| {
            self.closed = true;
            self.complete_base = None;
            self.complete_display_token = None;
            self.last_complete_reused = false;
            self.image_page_ticket = None;
            self.index_ticket = None;
            // Retain the last accepted display; only read caches and image
            // assets are retired. The caller schedules destruction.
            (self.retained.take(), self.complete_cache.take(), self.index.take(), self.early_index.take(), self.live.take(),
                self.take_history_user_images(), self.take_history_tool_images())
        });
        (cache, transfer, pager)
    }
    /// Caller captures epoch/selection at source admission, never at delivery.
    /// The initial UUID is pinned exclusively by a verified SessionInfo receipt.
    /// Subsequent states/events retain the same producer until reactivation.
    pub fn domain_state(&mut self, epoch: u64, selection: u64, info: &Value) -> Result<LiveOutcome, LiveError> {
        let scope = self.chat.scope().clone();
        if !self.active || self.closed || scope.connection != epoch || scope.selection != selection {
            return Err(LiveError::Stale);
        }
        if info["sessionFile"].as_str() != Some(self.target.session_path.as_str())
            || info["sessionId"].as_str() != Some(self.target.session_id.as_str()) {
            return Err(LiveError::InvalidSource);
        }
        if let Some(live) = self.live.as_mut() {
            if live.scope() == &scope { live.accept_session_state(&scope, &mut self.chat, info) }
            else { live.rebind_session_state(&scope, &mut self.chat, info) }
        } else {
            let backend = info["liveState"]["backendId"].as_str().ok_or(LiveError::InvalidSource)?;
            let mut live = LiveProjection::new(scope.clone(), backend.to_owned())?;
            let outcome = live.accept_session_state(&scope, &mut self.chat, info)?;
            self.live = Some(live); Ok(outcome)
        }
    }
    pub fn domain_event(&mut self, epoch: u64, selection: u64, event: &Value) -> Result<LiveOutcome, LiveError> {
        let scope = self.chat.scope().clone();
        if !self.active || self.closed || scope.connection != epoch || scope.selection != selection {
            return Err(LiveError::Stale);
        }
        self.live.as_mut().ok_or(LiveError::InvalidSource)?.accept_event(&scope, &mut self.chat, event)
    }
    pub fn target(&self) -> &HistoryTarget { &self.target }
    fn display_chat(&self) -> &ChatState {
        self.context_preview.as_ref().map_or(&self.chat, |preview| &preview.chat)
    }
    pub fn entries(&self) -> &[Entry] { self.display_chat().entries() }
    /// The production disk lane has only SDK rows in physical order. Look up
    /// a streaming overlap without scanning the complete transcript.
    #[doc(hidden)]
    pub fn disk_entry(&self, id: &EntryId) -> Option<&Entry> {
        fn sdk_id(id: &EntryId) -> Option<&str> {
            match id { EntryId::Sdk(id) => Some(id), _ => None }
        }
        if self.complete_cache.is_none() && (self.retained.is_none() || self.is_context_preview()) {
            return self.entries().iter().find(|row| &row.id == id);
        }
        let position = self.physical_position(sdk_id(id)?)?;
        let slot = self.entries().binary_search_by_key(&Some(position), |row|
            sdk_id(&row.id).and_then(|id| self.physical_position(id))).ok()?;
        self.entries().get(slot).filter(|row| &row.id == id)
    }
    pub fn assistant_error(&self, id: &EntryId) -> Option<&'static str> { self.display_chat().assistant_error(id) }
    pub fn thinking_summary(&self, id: &EntryId) -> Option<&crate::chat_state::ThinkingSummary> { self.display_chat().thinking_summary(id) }
    pub fn render_key(&self, id: &EntryId) -> Option<u64> { self.display_chat().render_key(id) }
    pub fn message_cost(&self, id: &EntryId) -> Option<crate::chat_state::MessageCost> { self.display_chat().message_cost(id) }
    pub fn message_time(&self, id: &EntryId) -> Option<&crate::conversation_time::MessageTime> { self.display_chat().message_time(id) }
    pub fn turn_time(&self, id: &EntryId) -> Option<&crate::conversation_time::TurnTiming> { self.chat.turn_time(id) }
    pub fn history_tool_calls(&self) -> &[ToolCallReceipt] {
        self.context_preview.as_ref().map_or(&self.tool_calls[..], |preview| &preview.tool_calls)
    }
    pub fn ambiguous_tool_calls(&self) -> &BTreeSet<String> {
        self.context_preview.as_ref().map_or(&*self.ambiguous_tool_calls, |preview| &preview.ambiguous_tool_calls)
    }
    pub fn history_turn_file_changes(&self) -> &[crate::turn_file_changes::HistoryTurnFileChanges] {
        self.context_preview.as_ref().map_or(&self.turn_file_changes[..], |preview| &preview.turn_file_changes)
    }
    fn retire_page_images(&mut self) {
        self.user_images.clear();
        self.tool_images.clear();
        self.image_page_ticket = None;
        if self.complete { self.invalidate_index(); }
    }
    pub fn image_page_ticket(&self) -> Option<u64> { self.image_page_ticket }
    /// Move the accepted page's rasters into the UI adapter, without retaining
    /// an RGBA copy alongside the BGRA presentation assets.
    pub fn take_history_user_images(&mut self) -> BTreeMap<EntryId, ProjectedUserImages> {
        std::mem::take(&mut self.user_images)
    }
    pub fn take_history_tool_images(&mut self) -> BTreeMap<String, ProjectedToolImages> {
        std::mem::take(&mut self.tool_images)
    }
    pub fn cursor(&self) -> Option<&HistoryCursor> {
        self.context_preview.as_ref().map(|preview| &preview.cursor).or(self.cursor.as_ref())
    }
    pub fn source_revision(&self) -> Option<&str> {
        self.context_preview.as_ref().map(|preview| preview.revision.as_str()).or(self.revision.as_deref())
    }
    /// The same frozen source identity spans its preview and full publication.
    pub fn source_total(&self) -> Option<u64> {
        self.context_preview.as_ref().map(|preview| preview.full_total).or_else(|| self.cursor.as_ref().map(|cursor| cursor.total))
    }
    /// Called only after an accepted runtime receipt, never on a timer/delta.
    pub fn invalidate_source(&mut self) {
        if self.active && !self.closed && self.error.is_none() {
            self.source_refresh = true;
            self.invalidate_index();
            // Preserve the only initial body, including between chunks. Its
            // fixed snapshot can finish while a later source refresh is armed.
            if self.loaded() {
                if let Some(pending) = &mut self.pending { pending.retired = true; }
                // The coordinator disposes of an idle complete transfer off
                // the UI before any next chunk is allowed to dispatch.
                if !self.complete { self.retire_idle_transfer(); }
            }
        }
    }
    #[doc(hidden)]
    pub fn fail_work(&mut self, ticket: u64) {
        self.fail_pending(ticket, "history projection failed");
    }
    /// Fail this exact local projection while leaving transport ownership alone.
    fn fail_pending(&mut self, ticket: u64, error: &'static str) {
        if self.accepts_work(ticket) {
            let pending = self.pending.take().unwrap();
            self.finish_failed(&pending, error);
        }
    }
    #[doc(hidden)]
    pub fn carry_source_refresh(&mut self, previous: &Self) {
        if previous.source_refresh {
            self.source_refresh = true;
            // The frozen body remains useful; a newer accepted source retires
            // its navigation authority even when that body just completed.
            self.invalidate_index();
        }
    }
    pub fn needs_source_refresh(&self) -> bool { self.source_refresh && self.error.is_none() }
    fn invalidate_index(&mut self) {
        // The current display may still use its local rows, but old physical
        // coordinates cannot initiate a read until the source is verified.
        self.context_index_retired = true;
        self.index_ticket = None;
        self.index_pager = None;
        self.last_complete_reused = false;
    }
    pub fn index(&self) -> Option<&HistoryIndex> {
        self.index_ticket.and(self.index.as_ref()).or_else(||
            self.early_index_current().map(EarlyHistoryIndex::index))
    }
    /// The current Context already has a complete rail, while the body is still a preview.
    pub fn has_early_index(&self) -> bool { self.early_index_current().is_some() }
    /// Incarnation of the accepted index, for rejecting stale rendered controls.
    /// A failed read leaves the previously accepted index/incarnation intact.
    pub fn index_ticket(&self) -> Option<u64> {
        self.index_ticket.or_else(|| self.early_index_current().map(EarlyHistoryIndex::root))
    }
    /// The complete branch index belonging to the retained display. Source
    /// refresh retires read/save authority; local SDK navigation can retain it.
    pub fn retained_index_ticket(&self) -> Option<u64> {
        if !self.active || self.closed { return None; }
        self.retained_context_index().map(EarlyHistoryIndex::root)
            .or_else(|| self.index.as_ref().and(self.displayed_index_ticket))
    }
    /// Retained display index; read/save callers still require index_ticket().
    pub fn retained_index(&self) -> Option<&HistoryIndex> {
        self.retained_index_ticket()?;
        self.retained_context_index().map(EarlyHistoryIndex::index).or(self.index.as_ref())
    }
    /// Local reading authority only. These are original accepted root tickets,
    /// including a retained display while a newer source read drains or fails.
    /// Network reads and persisted reading receipts keep index_ticket().
    pub fn navigation_index_ticket(&self) -> Option<u64> {
        self.index_ticket().or_else(|| self.retained_index_ticket())
    }
    pub fn navigation_index(&self) -> Option<&HistoryIndex> {
        self.index().or_else(|| self.retained_index())
    }
    pub fn loaded(&self) -> bool { self.chat.history_loaded() }
    pub fn pending(&self) -> bool { self.pending.is_some() || self.transfer.is_some() }

    /// Context and retained complete snapshots already own their local tail.
    pub fn navigation_pending(&self) -> bool {
        self.pending() && (!self.is_complete_mode() || !(self.loaded() || self.is_context_preview()))
    }
    pub fn error(&self) -> Option<&'static str> { self.error }
    pub fn can_older(&self) -> bool { self.loaded() && self.cursor.as_ref().is_some_and(|c| c.start > 0) }
    pub fn can_newer(&self) -> bool { self.loaded() && self.cursor.as_ref().is_some_and(|c| c.end < c.total) }
    pub fn index_continuation(&self) -> bool { self.index_pager.is_some() }
    pub fn needs_index(&self) -> bool { !self.complete && self.loaded() && (self.index_ticket.is_none() || self.index_continuation()) }
    pub fn skipped(&self) -> usize { self.skipped }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn browser() -> HistoryBrowser {
        HistoryBrowser::new(HistoryTarget { cwd: "/work".into(), session_path: "/sdk/a.jsonl".into(), session_id: "a".into() }, 1, 1).unwrap()
    }
    fn page(request: &HistoryRequest, start: u64, end: u64, total: u64, text: &str) -> Response {
        let entries: Vec<_> = (start..end).map(|n| json!({"type":"message","id":format!("entry-{n}"),
            "message":{"role":"assistant","content":text,"stopReason":"stop"}})).collect();
        Response { connection_epoch: 1, ticket: request.ticket, id: request.ticket, method: request.method,
            result: Ok(json!({"target":request.params["target"],"sourceRevision":"source-a",
                "page":{"entries":entries,"toolResults":[],"start":start,"end":end,"total":total,
                "leafId":if total == 0 { Value::Null } else { json!("leaf") },"mode":"build"}})) }
    }
    #[test]
    fn reselected_window_keeps_its_older_run_and_confirms_only_the_same_branch() {
        let mut b = HistoryBrowser::new_windowed(browser().target().clone(), 1, 1).unwrap();
        let tail = b.begin(HistoryAction::Latest, 1).unwrap();
        assert!(b.receive(page(&tail, 420, 500, 500, "tail")));
        let read = b.begin(HistoryAction::Refresh { entry_id: "entry-80".into() }, 2).unwrap();
        assert!(b.receive_preserving(page(&read, 80, 160, 500, "older"), Some("entry-80")));
        let rows = b.entries().as_ptr();
        for selection in 2..=4 {
            b.set_active(false);
            b.activate(1, selection).unwrap();
            b.invalidate_source();
            if selection == 2 {
                let jump = b.begin(HistoryAction::Latest, 3).unwrap();
                assert!(jump.params.get("cachedRevision").is_none());
                drop(b.abandon_read());
                assert!(b.needs_source_refresh());
            }
            let read = b.begin(HistoryAction::RefreshSpan { entry_id: "entry-90".into(), through: "entry-95".into() }, selection + 2).unwrap();
            assert_eq!(read.params["cachedRevision"], "source-a");
            if selection == 2 {
                drop(b.abandon_read());
                assert!(b.needs_source_refresh());
                assert!(!b.receive_preserving(page(&read, 90, 170, 500, "late"), Some("entry-90")));
                continue;
            }
            let mut receipt = page(&read, 0, 0, 0, "");
            receipt.result = Ok(json!({"target":read.params["target"],"sourceRevision":"source-a",
                "retainedWindow":{"total":500,"leafId":if selection == 3 { "other" } else { "leaf" }}}));
            assert_eq!(b.receive_preserving(receipt, Some("entry-90")), selection == 4);
            assert_eq!(b.entries().as_ptr(), rows);
            assert_eq!(b.cursor().unwrap().start, 80);
            assert!(b.can_newer());
        }
        assert_eq!(b.retained_destination(&HistoryAction::Latest), Some(499));
        let next = b.begin(HistoryAction::ExtendNewer, 7).unwrap();
        assert!(b.receive_preserving(page(&next, 160, 200, 500, "next"), Some("entry-95")));
        assert_eq!(b.entries().len(), 120);
        assert!(!b.last_complete_reused());
    }

    #[test]
    fn changed_source_rebases_at_the_exact_row_and_new_physical_position() {
        let mut b = browser();
        let latest = b.begin(HistoryAction::Latest, 1).unwrap();
        assert!(b.receive(page(&latest, 120, 200, 200, "old")));
        let older = b.begin(HistoryAction::ScrollOlder, 2).unwrap();
        let mut invalidation = page(&older, 80, 160, 200, "unused");
        invalidation.result = Ok(json!({"target":older.params["target"],"sourceInvalidated":true}));
        assert!(!b.receive_preserving(invalidation, Some("entry-130")));
        assert!(b.needs_source_refresh());
        assert!(b.error().is_none());
        assert_eq!(b.cursor().unwrap().start, 120);
        let refresh = b.begin(HistoryAction::Refresh { entry_id: "entry-130".into() }, 3).unwrap();
        assert!(refresh.params["sourceRevision"].is_null());
        assert_eq!(refresh.params["anchorEntryId"], "entry-130");
        assert!(!b.needs_source_refresh());
        let mut rebased = page(&refresh, 90, 170, 250, "new");
        rebased.result.as_mut().unwrap()["sourceRevision"] = json!("source-b");
        assert!(b.receive_preserving(rebased, Some("entry-130")));
        assert_eq!(b.source_revision(), Some("source-b"));
        assert_eq!(b.cursor().unwrap().start, 90);
        assert_eq!(b.begin(HistoryAction::Older, 4).unwrap().params["sourceRevision"], "source-b");
    }
    #[test]
    fn logical_invalidation_drains_pending_failure_without_latching_an_old_source_error() {
        let mut b = browser();
        let latest = b.begin(HistoryAction::Latest, 1).unwrap();
        assert!(b.receive(page(&latest, 120, 200, 200, "old")));
        let older = b.begin(HistoryAction::Older, 2).unwrap();
        b.invalidate_source();
        assert!(b.pending() && b.navigation_pending());
        assert!(b.begin(HistoryAction::Refresh { entry_id: "entry-130".into() }, 3).is_err());
        let mut failed = page(&older, 40, 120, 200, "unused");
        failed.result = Err("old source read failed".into());
        assert!(!b.receive(failed));
        assert!(!b.pending());
        assert!(b.error().is_none());
        assert!(b.needs_source_refresh());
        assert!(b.begin(HistoryAction::Index, 3).is_err());
        assert!(b.begin(HistoryAction::Older, 3).is_err());
        let refresh = b.begin(HistoryAction::Refresh { entry_id: "entry-130".into() }, 3).unwrap();
        assert!(!b.needs_source_refresh());
        assert!(b.begin(HistoryAction::Latest, 4).is_err());
        let mut fresh = page(&refresh, 90, 170, 250, "fresh");
        fresh.result.as_mut().unwrap()["sourceRevision"] = json!("source-b");
        assert!(b.receive_preserving(fresh, Some("entry-130")));
        assert!(!b.needs_source_refresh());
        assert!(b.error().is_none());
    }
    #[test]
    fn invalidation_retires_a_successful_old_source_response_too() {
        let mut b = browser();
        let latest = b.begin(HistoryAction::Latest, 1).unwrap();
        assert!(b.receive(page(&latest, 120, 200, 200, "old")));
        let older = b.begin(HistoryAction::Older, 2).unwrap();
        b.invalidate_source();
        assert!(!b.receive(page(&older, 40, 120, 200, "retired")));
        assert_eq!(b.cursor().unwrap().start, 120);
        assert_eq!(b.entries()[0].text, "old");
        assert!(b.error().is_none());
        assert!(b.needs_source_refresh());
    }
    #[test]
    fn extended_manual_refresh_matches_both_visible_sdk_entries() {
        let mut b = browser();
        let latest = b.begin(HistoryAction::Latest, 1).unwrap();
        assert!(b.receive(page(&latest, 20, 100, 100, "old")));
        let refresh = HistoryAction::RefreshSpan { entry_id: "entry-25".into(), through: "entry-109".into() };
        for (ticket, start, end) in [(2, 24, 110), (3, 25, 109)] {
            let req = b.begin(refresh.clone(), ticket).unwrap();
            assert!(!b.receive_preserving(page(&req, start, end, 120, "bad range"), Some("entry-25")));
            assert_eq!(b.cursor().unwrap().end, 100);
        }
        let req = b.begin(refresh, 4).unwrap();
        assert!(b.receive_preserving(page(&req, 25, 110, 120, "new"), Some("entry-25")));
        assert!(b.can_newer());
    }
    #[test]
    fn extended_tail_requires_the_visible_entry_and_the_new_end() {
        let mut b = browser();
        let latest = b.begin(HistoryAction::Latest, 1).unwrap();
        assert!(b.receive(page(&latest, 20, 100, 100, "old")));
        let refresh = HistoryAction::RefreshTail { entry_id: "entry-25".into() };
        for (ticket, start, end) in [(2, 24, 120), (3, 25, 119)] {
            let req = b.begin(refresh.clone(), ticket).unwrap();
            assert!(!b.receive(page(&req, start, end, 120, "bad range")));
            assert_eq!(b.cursor().unwrap().end, 100);
            assert_eq!(b.entries()[0].text, "old");
        }
        let req = b.begin(refresh, 4).unwrap();
        assert!(b.receive(page(&req, 40, 120, 120, "new branch")));
        assert_eq!(b.cursor().unwrap().start, 40);
        assert!(!b.can_newer());
    }
    #[test]
    fn unanchored_source_refresh_uses_one_full_latest_and_releases_the_pending_slot() {
        for status_only in [false, true] {
            let mut b = browser();
            let latest = b.begin(HistoryAction::Latest, 1).unwrap();
            let total = if status_only { 4 } else { 0 };
            let mut initial = page(&latest, 0, total, total, "unused");
            if status_only {
                for entry in initial.result.as_mut().unwrap()["page"]["entries"].as_array_mut().unwrap() {
                    entry["type"] = json!("custom");
                }
            }
            assert!(b.receive(initial));
            b.invalidate_source();
            let refresh = b.begin(HistoryAction::Latest, 2).unwrap();
            assert!(refresh.params.get("anchorEntryId").is_none());
            assert!(refresh.params["sourceRevision"].is_null());
            assert!(!b.needs_source_refresh());
            assert!(b.begin(HistoryAction::Latest, 3).is_err());
            let mut fresh = page(&refresh, 0, 1, 1, "new");
            fresh.result.as_mut().unwrap()["sourceRevision"] = json!("source-b");
            assert!(b.receive(fresh));
            assert!(!b.pending());
            assert!(!b.needs_source_refresh());
            assert!(b.error().is_none());
        }
    }
    #[test]
    fn initial_source_invalidation_preserves_the_only_initial_read() {
        let mut b = browser();
        let initial = b.begin(HistoryAction::Latest, 1).unwrap();
        b.invalidate_source();
        assert!(b.receive(page(&initial, 0, 1, 1, "initial")));
        assert!(b.loaded());
        assert!(!b.pending());
        assert!(b.needs_source_refresh());
    }
    #[test]
    fn refreshed_branch_missing_the_measured_sdk_row_preserves_the_old_window() {
        let mut b = browser();
        let latest = b.begin(HistoryAction::Latest, 1).unwrap();
        assert!(b.receive(page(&latest, 120, 200, 200, "old")));
        b.invalidate_source();
        let refresh = b.begin(HistoryAction::Refresh { entry_id: "entry-130".into() }, 2).unwrap();
        let mut changed = page(&refresh, 0, 80, 100, "different branch");
        changed.result.as_mut().unwrap()["sourceRevision"] = json!("source-b");
        assert!(!b.receive_preserving(changed, Some("entry-130")));
        assert_eq!(b.source_revision(), Some("source-a"));
        assert_eq!(b.entries()[0].text, "old");
        assert_eq!(b.error(), Some("history anchor unavailable"));
        assert!(!b.needs_source_refresh());
    }
    #[test]
    fn source_refresh_failure_latches_and_owner_mismatch_does_not_invalidate() {
        let mut b = browser();
        let latest = b.begin(HistoryAction::Latest, 1).unwrap();
        assert!(b.receive(page(&latest, 120, 200, 200, "old")));
        let older = b.begin(HistoryAction::Older, 2).unwrap();
        let mut wrong = page(&older, 40, 120, 200, "unused");
        wrong.result = Ok(json!({"target":{},"sourceInvalidated":true}));
        assert!(!b.receive(wrong));
        assert!(!b.needs_source_refresh());
        let refresh = b.begin(HistoryAction::Refresh { entry_id: "entry-130".into() }, 3).unwrap();
        let mut failed = page(&refresh, 120, 200, 200, "unused");
        failed.result = Err("read failed".into());
        assert!(!b.receive_preserving(failed, Some("entry-130")));
        b.invalidate_source();
        assert!(!b.needs_source_refresh());
        assert_eq!(b.error(), Some("history read failed"));
        assert_eq!(b.entries()[0].text, "old");
    }
    #[test]
    fn emitted_history_requests_match_the_guardian_schema() {
        use crate::agent_wire::{validate_request, AgentMode};
        let mut b = browser();
        let latest = b.begin(HistoryAction::Latest, 1).unwrap();
        assert!(b.receive(page(&latest, 0, 80, 80, "body")));
        let index = b.begin(HistoryAction::Index, 2).unwrap();
        for mode in [AgentMode::ReadOnly, AgentMode::Interactive] {
            assert!(validate_request(mode, index.method, &index.params).is_ok());
        }
        b.admission_failed(index.ticket);
        let mut refresh = b.begin(HistoryAction::Refresh { entry_id: "entry-20".into() }, 3).unwrap();
        refresh.params["liveProbes"] = json!(["sdk:entry-20", "input:real-message"]);
        for mode in [AgentMode::ReadOnly, AgentMode::Interactive] {
            assert!(validate_request(mode, refresh.method, &refresh.params).is_ok());
        }
    }

    #[test]
    fn missing_fresh_anchor_keeps_the_page_without_reparsing_invalidation_as_a_page() {
        let mut b = browser();
        let latest = b.begin(HistoryAction::Latest, 1).unwrap();
        assert!(b.receive(page(&latest, 0, 80, 80, "old")));
        let refresh = b.begin(HistoryAction::Refresh { entry_id: "entry-20".into() }, 2).unwrap();
        assert!(!b.receive_preserving(Response { connection_epoch: 1, ticket: refresh.ticket, id: 2,
            method: ReadMethod::HistoryPage,
            result: Ok(json!({"target": refresh.params["target"], "sourceInvalidated": true})) }, Some("entry-20")));
        assert!(b.loaded());
        assert!(!b.pending());
        assert!(!b.needs_source_refresh());
        assert_eq!(b.error(), Some("history anchor unavailable"));
        assert_eq!(b.entries()[0].text, "old");
    }

    #[test]
    fn history_clocks_commit_only_with_the_owning_window() {
        let mut b = browser();
        let request = b.begin(HistoryAction::Latest, 1).unwrap();
        let mut response = page(&request, 0, 2, 2, "answer");
        let value = response.result.as_mut().unwrap();
        value["page"]["entries"][0]["message"] = json!({"role":"user","content":"hello","timestamp":1000,
            "_pionTurnTiming":{"startedAt":1000,"finishedAt":3000,"durationMs":2000,"outcome":"completed"}});
        assert!(b.receive(response));
        let user = EntryId::Sdk("entry-0".into());
        let answer = EntryId::Sdk("entry-1".into());
        assert_eq!(b.message_time(&user).unwrap().timestamp, Some(1000.));
        assert!(b.turn_time(&user).is_none());
        assert_eq!(b.turn_time(&answer).unwrap().finished_at, 3000.);
        let request = b.begin(HistoryAction::Latest, 2).unwrap();
        let mut response = page(&request, 0, 2, 2, "late");
        response.result.as_mut().unwrap()["page"]["entries"][0]["message"] = json!({"role":"user","content":"late","timestamp":9000});
        b.set_active(false);
        assert!(!b.receive(response));
        assert_eq!(b.message_time(&user).unwrap().timestamp, Some(1000.));
        assert_eq!(b.turn_time(&answer).unwrap().finished_at, 3000.);
    }
    #[test]
    fn live_state_hydrates_existing_history_and_explicit_receipt_merges_pair() {
        let mut b = browser(); let latest = b.begin(HistoryAction::Latest, 1).unwrap();
        assert!(b.receive(page(&latest, 0, 1, 1, "persisted")));
        let state = json!({"sessionFile":"/sdk/a.jsonl","sessionId":"a","liveState":{
            "backendId":"real-backend","cwd":"/work","sessionPath":"/sdk/a.jsonl","revision":0,"events":[]}});
        assert!(b.domain_state(1,1,&state).is_ok()); assert_eq!(b.entries()[0].text,"persisted");
        let event = |version, event: Value| {
            let mut event = event;
            event["_pionLive"] = json!({"backendId":"real-backend","cwd":"/work","sessionPath":"/sdk/a.jsonl","revision":version}); event
        };
        assert!(b.domain_event(1,1,&event(1,json!({"type":"message_start","message":{
            "role":"assistant","_pionLiveMessageId":"actual-live","content":"stream"}}))).is_ok());
        let live = b.entries()[1].id.clone(); let key = b.render_key(&live);
        assert!(b.domain_event(1,1,&event(2,json!({"type":"message_end","message":{
            "role":"assistant","_pionLiveMessageId":"actual-live","content":[]}}))).is_ok());
        assert!(b.domain_event(1,1,&event(3,json!({"type":"entry_appended","entry":{
            "type":"message","id":"entry-0","message":{"role":"assistant","_pionLiveMessageId":"actual-live"}}}))).is_ok());
        assert_eq!(b.entries().len(),1); assert_eq!(b.entries()[0].text,"");
        assert!(b.entries()[0].final_body); assert_eq!(b.render_key(&EntryId::Sdk("entry-0".into())),key);
        let mut wrong = state.clone(); wrong["liveState"]["backendId"] = json!("other-backend");
        assert!(b.domain_state(1,1,&wrong).is_err());
        assert!(b.domain_event(2,1,&event(4,json!({"type":"agent_start"}))).is_err());
        b.set_active(false); b.activate(1,3).unwrap();
        assert!(b.domain_state(1,1,&state).is_err());
        assert_eq!(b.entries().len(),1); assert_eq!(b.entries()[0].text,"");
    }
    #[test]
    fn returning_to_cached_history_can_resume_only_the_retired_index() {
        let mut b = browser(); let latest = b.begin(HistoryAction::Latest, 1).unwrap();
        assert!(b.receive(page(&latest, 0, 1, 1, "cached")));
        let key = b.render_key(&EntryId::Sdk("entry-0".into()));
        let index = b.begin(HistoryAction::Index, 2).unwrap();
        b.set_active(false); b.activate(1, 2).unwrap();
        assert!(!b.receive(Response { connection_epoch: 1, ticket: index.ticket, id: 2,
            method: ReadMethod::HistoryIndex, result: Ok(Value::Null) }));
        assert!(b.loaded() && b.needs_index() && !b.pending());
        assert_eq!(b.entries()[0].text, "cached");
        assert_eq!(b.render_key(&EntryId::Sdk("entry-0".into())), key);
        assert_eq!(b.begin(HistoryAction::Index, 3).unwrap().params["target"]["selectionRevision"], 2);
    }
    #[test]
    fn selection_aba_and_hide_retain_actual_pending_and_drain_only_matching_reply() {
        let mut b = browser();
        let first = b.begin(HistoryAction::Latest, 1).unwrap();
        b.set_active(false); b.activate(1, 3).unwrap();
        assert!(b.activate(1, 1).is_err());
        assert!(b.begin(HistoryAction::Latest, 2).is_err());
        let mut wrong = page(&first, 0, 1, 1, "stale"); wrong.method = ReadMethod::HistoryIndex;
        assert!(!b.receive(wrong)); assert!(b.pending());
        assert!(!b.receive(page(&first, 0, 1, 1, "stale"))); assert!(!b.pending()); assert!(!b.loaded());
        let next = b.begin(HistoryAction::Latest, 2).unwrap();
        b.set_active(false); b.set_active(true);
        assert!(!b.receive(page(&next, 0, 1, 1, "hidden"))); assert!(b.entries().is_empty());
        let last = b.begin(HistoryAction::Latest, 3).unwrap(); b.reject(last.ticket);
        assert!(b.pending()); b.closed(2); assert!(b.pending()); b.closed(1); assert!(!b.pending());
        assert!(b.activate(1, 4).is_err()); assert!(b.activate(2, 4).is_ok());
    }
    #[test]
    fn pages_replace_windows_and_jump_uses_real_index_offset() {
        let mut b = browser(); let latest = b.begin(HistoryAction::Latest, 1).unwrap();
        assert!(latest.params["sourceRevision"].is_null());
        assert!(b.receive(page(&latest, 120, 200, 200, "same")));
        let older = b.begin(HistoryAction::Older, 2).unwrap(); assert_eq!(older.params["before"], 120);
        assert_eq!(older.params["sourceRevision"], "source-a");
        assert!(b.receive(page(&older, 40, 120, 200, "same"))); assert_eq!(b.entries().len(), 80);
        let newer = b.begin(HistoryAction::Newer, 3).unwrap(); assert_eq!(newer.params["before"], 200);
        assert!(b.receive(page(&newer, 120, 200, 200, "same")));
        let first_id = b.entries()[0].id.clone(); let key = b.render_key(&first_id);
        let index = b.begin(HistoryAction::Index, 4).unwrap();
        assert!(b.receive(Response { connection_epoch: 1, ticket: 4, id: 4, method: ReadMethod::HistoryIndex,
            result: Ok(json!({"target":index.params["target"],"sourceRevision":"source-a",
                "index":{"sessionPath":"/sdk/a.jsonl","totalEntries":200,"leafId":"leaf",
                    "landmarks":[{"entryId":"real-user","entryIndex":5,"ordinal":1,"snippet":"same"}]}})) }));
        assert_eq!(b.entries().len(), 80); assert_eq!(b.render_key(&first_id), key);
        assert!(!b.needs_index());
        assert_eq!(b.index_ticket(), Some(4));
        let refresh = b.begin(HistoryAction::Index, 5).unwrap();
        assert!(!b.receive(Response { connection_epoch: 1, ticket: refresh.ticket, id: 5,
            method: ReadMethod::HistoryIndex, result: Ok(Value::Null) }));
        assert_eq!(b.index_ticket(), Some(4), "a failed index read preserves the accepted controls");
        assert!(b.begin(HistoryAction::Jump { entry_id: "same".into() }, 6).is_err());
        let jump = b.begin(HistoryAction::Jump { entry_id: "real-user".into() }, 6).unwrap();
        assert_eq!(jump.params["before"], 85);
        assert!(!b.receive_preserving(page(&jump, 5, 85, 200, "missing"), Some("real-user")));
        assert_eq!(b.cursor().unwrap().start, 120);
        assert_eq!(b.render_key(&first_id), key);
        assert!(!b.pending());
        let jump = b.begin(HistoryAction::Jump { entry_id: "real-user".into() }, 7).unwrap();
        let mut response = page(&jump, 5, 85, 200, "same");
        response.result.as_mut().unwrap()["page"]["entries"][0] = json!({"type":"message",
            "id":"real-user","message":{"role":"user","content":"same"}});
        assert!(b.receive_preserving(response, Some("real-user")));
        assert_eq!(b.cursor().unwrap().start, 5);
        assert_eq!(b.entries()[0].id, EntryId::Sdk("real-user".into()));
        b.invalidate_source();
        assert!(b.index().is_none());
        assert_eq!(b.navigation_index_ticket(), Some(4));
        let refresh = b.begin(HistoryAction::Latest, 8).unwrap();
        let mut failed = page(&refresh, 120, 200, 200, "unused");
        failed.result = Err("read failed".into());
        assert!(!b.receive(failed));
        assert_eq!(b.navigation_index_ticket(), Some(4));
        assert!(b.begin(HistoryAction::Jump { entry_id: "real-user".into() }, 9).is_err());
        let latest = b.begin(HistoryAction::Latest, 9).unwrap();
        assert!(b.receive(page(&latest, 120, 200, 200, "same")));
        assert_eq!(b.index_ticket(), Some(4));
    }
    #[test]
    fn scroll_pages_overlap_and_missing_measured_anchor_preserves_old_window() {
        let mut b = browser();
        let latest = b.begin(HistoryAction::Latest, 1).unwrap();
        let mut initial = page(&latest, 120, 200, 200, "old");
        initial.result.as_mut().unwrap()["page"]["entries"][0]["type"] = json!("custom");
        assert!(b.receive(initial));
        assert!(!b.can_overlap_history(&HistoryAction::ScrollOlder, "entry-120"));
        assert!(b.can_overlap_history(&HistoryAction::ScrollOlder, "entry-159"));
        assert!(!b.can_overlap_history(&HistoryAction::ScrollOlder, "entry-160"));
        let older = b.begin(HistoryAction::ScrollOlder, 2).unwrap();
        assert_eq!(older.params["before"], 160);
        assert!(b.begin(HistoryAction::ScrollNewer, 3).is_err());
        assert!(b.pending());
        // In-flight movement changed the measured anchor beyond the overlap.
        assert!(!b.receive_preserving(page(&older, 80, 160, 200, "new"), Some("entry-180")));
        assert!(!b.pending());
        assert_eq!(b.cursor().unwrap().start, 120);
        assert_eq!(b.entries()[0].text, "old");
        let retry = b.begin(HistoryAction::ScrollOlder, 3).unwrap();
        assert!(b.receive_preserving(page(&retry, 80, 160, 200, "new"), Some("entry-125")));
        assert!(b.can_overlap_history(&HistoryAction::ScrollNewer, "entry-120"));
        assert!(!b.can_overlap_history(&HistoryAction::ScrollNewer, "entry-119"));
        let newer = b.begin(HistoryAction::ScrollNewer, 4).unwrap();
        assert_eq!(newer.params["before"], 200);
        assert!(b.receive_preserving(page(&newer, 120, 200, 200, "new"), Some("entry-150")));
        assert_eq!(b.cursor().unwrap().start, 120);
    }
    #[test]
    fn reading_restore_can_relay_real_sdk_seams_across_multiple_physical_pages() {
        let mut b = browser();
        let latest = b.begin(HistoryAction::Latest, 1).unwrap();
        assert!(b.receive(page(&latest, 120, 200, 200, "body")));
        let older = b.begin(HistoryAction::Older, 2).unwrap();
        assert!(b.receive(page(&older, 40, 120, 200, "body")));
        let older = b.begin(HistoryAction::Older, 3).unwrap();
        assert!(b.receive(page(&older, 0, 40, 200, "body")));
        // Restoration forwards the actual measured trailing SDK row. The short
        // first window and later 40-slot steps use the pinned physical cursor.
        for (ticket, start, end, seam) in [(4, 0, 80, "entry-39"),
            (5, 40, 120, "entry-79"), (6, 80, 160, "entry-119"), (7, 120, 200, "entry-159")] {
            let key = b.render_key(&EntryId::Sdk(seam.into()));
            let request = b.begin(HistoryAction::ScrollNewer, ticket).unwrap();
            assert_eq!(request.params["before"], end);
            assert_eq!(request.params["sourceRevision"], "source-a");
            assert!(b.begin(HistoryAction::ScrollNewer, ticket + 1).is_err());
            assert!(b.receive_preserving(page(&request, start, end, 200, "body"), Some(seam)));
            assert_eq!(b.render_key(&EntryId::Sdk(seam.into())), key);
        }
        assert!(!b.can_newer());
        assert!(b.entries().iter().all(|entry| entry.id != EntryId::Sdk("entry-0".into())));
    }
    #[test]
    fn automatic_page_requires_anchor_and_failure_only_releases_matching_request() {
        let mut b = browser();
        let latest = b.begin(HistoryAction::Latest, 1).unwrap();
        assert!(b.receive(page(&latest, 120, 200, 200, "old")));
        let retained = EntryId::Sdk("entry-130".into());
        let key = b.render_key(&retained);
        let older = b.begin(HistoryAction::ScrollOlder, 2).unwrap();
        let mut wrong = page(&older, 80, 160, 200, "ignored");
        wrong.connection_epoch = 2;
        assert!(!b.owns_response(&wrong));
        assert!(!b.receive_preserving(wrong, Some("entry-130")));
        assert!(b.pending());
        // A plain receive supplies no measured layout receipt, so it drains
        // the automatic request and preserves all old bodies and render keys.
        assert!(!b.receive(page(&older, 80, 160, 200, "unanchored")));
        assert!(!b.pending()); assert!(b.error().is_some());
        assert_eq!(b.cursor().unwrap().start, 120);
        assert_eq!(b.entries()[0].text, "old");
        assert_eq!(b.render_key(&retained), key);
        let retry = b.begin(HistoryAction::ScrollOlder, 3).unwrap();
        let mut failed = page(&retry, 80, 160, 200, "unused");
        failed.result = Err("read failed".into());
        assert!(!b.receive_preserving(failed, Some("entry-130")));
        assert!(!b.pending()); assert_eq!(b.cursor().unwrap().start, 120);
        // Only an explicit new begin retries; receive has scheduled no read.
        let retry = b.begin(HistoryAction::ScrollOlder, 4).unwrap();
        assert!(b.receive_preserving(page(&retry, 80, 160, 200, "new"), Some("entry-130")));
        assert_eq!(b.render_key(&retained), key);
        assert_eq!(b.cursor().unwrap().start, 80);
    }
    #[test]
    fn retired_automatic_reply_drains_without_replacing_window() {
        let mut b = browser();
        let latest = b.begin(HistoryAction::Latest, 1).unwrap();
        assert!(b.receive(page(&latest, 120, 200, 200, "old")));
        let older = b.begin(HistoryAction::ScrollOlder, 2).unwrap();
        b.reject(older.ticket);
        assert!(b.pending());
        assert!(b.begin(HistoryAction::Latest, 3).is_err());
        assert!(!b.receive_preserving(page(&older, 80, 160, 200, "retired"), Some("entry-130")));
        assert!(!b.pending()); assert_eq!(b.cursor().unwrap().start, 120);
        assert_eq!(b.entries()[0].text, "old");
        assert!(b.begin(HistoryAction::Latest, 3).is_ok());
    }
    #[test]
    fn invalid_page_preserves_window_and_empty_final_reuses_render_key() {
        let mut b = browser(); let first = b.begin(HistoryAction::Latest, 1).unwrap();
        assert!(b.receive(page(&first, 0, 1, 1, "old")));
        let id = EntryId::Sdk("entry-0".into()); let key = b.render_key(&id);
        let bad = b.begin(HistoryAction::Latest, 2).unwrap(); let mut response = page(&bad, 0, 1, 1, "bad");
        response.result.as_mut().unwrap()["target"]["sessionId"] = json!("other");
        assert!(!b.receive(response)); assert_eq!(b.entries()[0].text, "old"); assert!(b.error().is_some());
        let empty = b.begin(HistoryAction::Latest, 3).unwrap();
        assert!(b.receive(page(&empty, 0, 1, 1, ""))); assert_eq!(b.entries()[0].text, "");
        assert!(b.entries()[0].final_body); assert_eq!(b.render_key(&id), key);
        let empty_branch = b.begin(HistoryAction::Latest, 4).unwrap();
        assert!(b.receive(page(&empty_branch, 0, 0, 0, ""))); assert!(b.loaded()); assert!(b.entries().is_empty());
    }
}
