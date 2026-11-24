//! Pure, window-replacing GUI history controller. No I/O, SDK client or execution.
//! `Response` must arrive from the owning, bounded agent_wire connection. JSON
//! target equality supplies a display fence, not authentication of a producer.
use std::collections::{BTreeMap, BTreeSet};
use serde_json::{json, Value};
use crate::{
    agent_wire::{ReadMethod, Response},
    chat_state::{ChatScope, ChatState, Entry, EntryId, HistoryError, HistoryTicket, Role},
    history_index::{project_index, HistoryIndex},
    history_projection::{project_history, HistoryCursor, ProjectedToolImages, ProjectedUserImages, ToolCallReceipt},
    live_projection::{LiveProjection, LiveError, LiveOutcome},
};

const LIMIT: u64 = 80;
const SAFE_INTEGER: u64 = 9_007_199_254_740_991;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryTarget { pub cwd: String, pub session_path: String, pub session_id: String }
#[derive(Clone, Debug)]
pub enum HistoryAction { Latest, Older, Newer, ScrollOlder, ScrollNewer, Index, Jump { entry_id: String } }
#[derive(Clone, Debug)]
pub struct HistoryRequest { pub ticket: u64, pub method: ReadMethod, pub params: Value }
struct Pending {
    request: HistoryRequest, scope: ChatScope, before: Option<u64>, revision: Option<String>,
    cursor: Option<HistoryCursor>, display: Option<HistoryTicket>, retired: bool,
    requires_anchor: bool, jump_entry: Option<String>,
}
pub struct HistoryBrowser {
    target: HistoryTarget, chat: ChatState, active: bool, closed: bool,
    pending: Option<Pending>, last_ticket: u64, cursor: Option<HistoryCursor>,
    revision: Option<String>, index: Option<HistoryIndex>, index_ticket: Option<u64>, skipped: usize,
    physical_positions: BTreeMap<String, u64>,
    tool_calls: Vec<ToolCallReceipt>,
    ambiguous_tool_calls: BTreeSet<String>,
    turn_file_changes: Vec<crate::turn_file_changes::HistoryTurnFileChanges>,
    user_images: BTreeMap<EntryId, ProjectedUserImages>,
    tool_images: BTreeMap<String, ProjectedToolImages>,
    image_page_ticket: Option<u64>,
    error: Option<&'static str>, live: Option<LiveProjection>,
}
fn text(value: &str, limit: usize) -> bool {
    !value.is_empty() && !value.contains('\0') && value.encode_utf16().count() <= limit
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
            || !text(&target.cwd, 4096) || !text(&target.session_path, 4096) || !text(&target.session_id, 512) {
            return Err("invalid history target");
        }
        let chat = ChatState::new(scope(&target, epoch, selection))?;
        Ok(Self { target, chat, active: true, closed: false, pending: None, last_ticket: 0,
            cursor: None, revision: None, index: None, index_ticket: None, skipped: 0, physical_positions: BTreeMap::new(),
            tool_calls: Vec::new(), ambiguous_tool_calls: BTreeSet::new(),
            turn_file_changes: Vec::new(), user_images: BTreeMap::new(), tool_images: BTreeMap::new(), image_page_ticket: None,
            error: None, live: None })
    }
    /// Caller supplies a monotonically increasing selection even for A→B→A.
    /// Retiring a display intent retains its actual request slot until reply/Closed.
    pub fn activate(&mut self, epoch: u64, selection: u64) -> Result<(), &'static str> {
        if epoch == 0 || selection == 0 || selection > SAFE_INTEGER { return Err("invalid history generation"); }
        let current = self.chat.scope();
        if epoch < current.connection || selection <= current.selection
            || (self.closed && epoch == current.connection) { return Err("stale history selection"); }
        self.chat.rebind(scope(&self.target, epoch, selection))?;
        self.retire_page_images();
        if let Some(live) = self.live.as_mut() { live.retire(); }
        if let Some(pending) = &mut self.pending { pending.retired = true; }
        self.active = true; self.closed = false;
        Ok(())
    }
    pub fn set_active(&mut self, active: bool) {
        self.active = active;
        if !active {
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
        let latest = matches!(&action, HistoryAction::Latest);
        let requires_anchor = matches!(&action, HistoryAction::ScrollOlder | HistoryAction::ScrollNewer);
        if !latest && !self.loaded() { return Err("history page required"); }
        let method = if matches!(&action, HistoryAction::Index) { ReadMethod::HistoryIndex } else { ReadMethod::HistoryPage };
        let before = match &action {
            HistoryAction::Latest | HistoryAction::Index => None,
            HistoryAction::Older => Some(self.cursor.as_ref().filter(|c| c.start > 0).ok_or("no older page")?.start),
            HistoryAction::Newer => {
                let c = self.cursor.as_ref().filter(|c| c.end < c.total).ok_or("no newer page")?;
                Some(c.total.min(c.end.saturating_add(LIMIT)))
            }
            HistoryAction::ScrollOlder | HistoryAction::ScrollNewer => Some(self.overlap_end(&action)?),
            HistoryAction::Jump { entry_id } => {
                let index = self.index.as_ref().ok_or("history index required")?;
                let landmark = index.landmarks.iter().find(|item| &item.entry_id == entry_id).ok_or("unknown history entry")?;
                // The real physical entryIndex is the only navigation coordinate.
                Some(index.total.min(landmark.entry_index.saturating_add(LIMIT)))
            }
        };
        let revision = if latest { None } else { Some(self.revision.clone().ok_or("history source required")?) };
        let target = json!({"cwd":self.target.cwd,"sessionPath":self.target.session_path,
            "sessionId":self.target.session_id,"selectionRevision":self.chat.scope().selection});
        let params = if method == ReadMethod::HistoryIndex { json!({"target":target,"sourceRevision":revision}) }
            else { json!({"target":target,"sourceRevision":revision,"before":before,"limit":LIMIT}) };
        let request = HistoryRequest { ticket, method, params };
        let display = if method == ReadMethod::HistoryPage { Some(self.chat.begin_history()?) } else { None };
        self.last_ticket = ticket;
        let jump_entry = if let HistoryAction::Jump { entry_id } = action { Some(entry_id) } else { None };
        self.pending = Some(Pending { request: request.clone(), scope: self.chat.scope().clone(), before,
            revision, cursor: self.cursor.clone(), display, retired: false, requires_anchor, jump_entry });
        self.error = None;
        Ok(request)
    }
    fn overlap_end(&self, action: &HistoryAction) -> Result<u64, &'static str> {
        let cursor = self.cursor.as_ref().ok_or("history page required")?;
        match action {
            HistoryAction::ScrollOlder if cursor.start > 0 => Ok(cursor.end.saturating_sub(LIMIT / 2)),
            HistoryAction::ScrollNewer if cursor.end < cursor.total => Ok(cursor.total.min(cursor.end.saturating_add(LIMIT / 2))),
            HistoryAction::ScrollOlder => Err("no older page"),
            HistoryAction::ScrollNewer => Err("no newer page"),
            _ => Err("not an overlap action"),
        }
    }
    /// Checks the measured SDK row against the physical range of the next request.
    /// The arriving page must still project the same row before it can commit.
    pub fn can_overlap_history(&self, action: &HistoryAction, entry_id: &str) -> bool {
        if !self.active || self.closed || self.pending() || !self.loaded() { return false; }
        let Ok(end) = self.overlap_end(action) else { return false; };
        self.physical_positions.get(entry_id).is_some_and(|position|
            (end.saturating_sub(LIMIT)..end).contains(position))
    }
    /// Only a confirmed pre-admission failure may use this (no request was sent).
    pub fn admission_failed(&mut self, ticket: u64) {
        if self.pending.as_ref().is_some_and(|p| p.request.ticket == ticket) {
            let pending = self.pending.take().unwrap();
            self.finish_failed(&pending, "history admission failed");
        }
    }
    /// Logical rejection retires publication; it supplies no actual close receipt.
    pub fn reject(&mut self, ticket: u64) {
        if let Some(p) = self.pending.as_mut().filter(|p| p.request.ticket == ticket) { p.retired = true; }
    }
    fn finish_failed(&mut self, pending: &Pending, error: &'static str) {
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
        if pending.request.method == ReadMethod::HistoryIndex {
            let result = pending.revision.as_deref().zip(pending.cursor.as_ref()).and_then(|(revision, cursor)|
                project_index(&pending.scope, &self.target.session_id, pending.scope.selection, revision, cursor, &value).ok());
            match result {
                Some(index) => {
                    self.index = Some(index);
                    self.index_ticket = Some(pending.request.ticket);
                    self.error = None;
                    true
                }
                None => { self.finish_failed(&pending, "invalid history index"); false }
            }
        } else {
            let projected = match project_history(&pending.scope, &self.target.session_id, pending.scope.selection,
                pending.revision.as_deref(), pending.before, LIMIT, &value) {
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
            let jump_entry = pending.jump_entry.as_deref();
            if (pending.requires_anchor && anchor.is_none())
                || jump_entry.zip(anchor).is_some_and(|(entry, anchor)| entry != anchor)
                || jump_entry.or(anchor).is_some_and(|id| !projected.window.entries.iter().any(|entry|
                    matches!(&entry.id, EntryId::Sdk(sdk_id) if sdk_id == id)
                        && (jump_entry.is_none() || entry.role == Role::User))) {
                self.finish_failed(&pending, "history anchor unavailable"); return false;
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
            // ChatState commits whole windows and preserves exact-ID render keys,
            // complete text and authoritative empty finals. No live rows are added here.
            if self.chat.finish_history_with_times(pending.display.as_ref().unwrap(), projected.window, projected.times) != Ok(true) {
                self.retire_page_images();
                self.error = Some("invalid history window"); return false;
            }
            self.chat.apply_history_summaries(projected.thinking_summaries, source_changed);
            self.chat.replace_history_errors(projected.assistant_errors);
            if source_changed {
                self.index = None;
                self.index_ticket = None;
            }
            self.cursor = Some(projected.cursor); self.revision = Some(projected.source_revision);
            self.physical_positions = positions;
            self.turn_file_changes = projected.turn_file_changes;
            self.tool_calls = projected.tool_calls;
            self.ambiguous_tool_calls = projected.ambiguous_tool_calls;
            self.user_images = projected.user_images;
            self.tool_images = projected.tool_images;
            self.image_page_ticket = Some(pending.request.ticket);
            self.skipped = projected.skipped_entries; self.error = None;
            true
        }
    }
    /// Invoke exclusively from the parent's REAL owner Closed event after its
    /// process/stdio/I/O barrier. Timeout, hidden, EOF or logical stop never call it.
    pub fn closed(&mut self, epoch: u64) {
        if self.pending.as_ref().is_some_and(|p| p.scope.connection == epoch) {
            let pending = self.pending.take().unwrap();
            self.finish_failed(&pending, "history connection closed");
        }
        if self.chat.scope().connection == epoch {
            self.closed = true;
            self.retire_page_images();
            if let Some(live) = self.live.as_mut() { live.retire(); }
            self.live = None;
        }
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
    pub fn entries(&self) -> &[Entry] { self.chat.entries() }
    pub fn assistant_error(&self, id: &EntryId) -> Option<&'static str> { self.chat.assistant_error(id) }
    pub fn thinking_summary(&self, id: &EntryId) -> Option<&crate::chat_state::ThinkingSummary> { self.chat.thinking_summary(id) }
    pub fn render_key(&self, id: &EntryId) -> Option<u64> { self.chat.render_key(id) }
    pub fn message_time(&self, id: &EntryId) -> Option<&crate::conversation_time::MessageTime> { self.chat.message_time(id) }
    pub fn turn_time(&self, id: &EntryId) -> Option<&crate::conversation_time::TurnTiming> { self.chat.turn_time(id) }
    pub fn history_tool_calls(&self) -> &[ToolCallReceipt] { &self.tool_calls }
    pub fn ambiguous_tool_calls(&self) -> &BTreeSet<String> { &self.ambiguous_tool_calls }
    pub fn history_turn_file_changes(&self) -> &[crate::turn_file_changes::HistoryTurnFileChanges] { &self.turn_file_changes }
    fn retire_page_images(&mut self) {
        self.user_images.clear();
        self.tool_images.clear();
        self.image_page_ticket = None;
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
    pub fn cursor(&self) -> Option<&HistoryCursor> { self.cursor.as_ref() }
    pub fn source_revision(&self) -> Option<&str> { self.revision.as_deref() }
    pub fn index(&self) -> Option<&HistoryIndex> { self.index.as_ref() }
    /// Incarnation of the accepted index, for rejecting stale rendered controls.
    /// A failed read leaves the previously accepted index/incarnation intact.
    pub fn index_ticket(&self) -> Option<u64> { self.index_ticket }
    pub fn loaded(&self) -> bool { self.chat.history_loaded() }
    pub fn pending(&self) -> bool { self.pending.is_some() }
    pub fn error(&self) -> Option<&'static str> { self.error }
    pub fn can_older(&self) -> bool { self.loaded() && self.cursor.as_ref().is_some_and(|c| c.start > 0) }
    pub fn can_newer(&self) -> bool { self.loaded() && self.cursor.as_ref().is_some_and(|c| c.end < c.total) }
    pub fn needs_index(&self) -> bool { self.loaded() && self.index.is_none() }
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
