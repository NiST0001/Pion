//! Chunked transport, single atomic branch publication. No I/O or SDK execution.
use super::*;
use crate::{chat_state::{HistoryWindow, ThinkingSummary}, conversation_time::MessageTime,
    history_projection::collect_complete_tool_receipts};

#[derive(Default)]
pub(super) struct CompleteCache {
    raw: Vec<Arc<Value>>,
    rows: Vec<Entry>,
    times: BTreeMap<EntryId, MessageTime>,
    summaries: BTreeMap<EntryId, ThinkingSummary>,
    costs: BTreeMap<EntryId, crate::chat_state::MessageCost>,
    errors: BTreeMap<EntryId, &'static str>,
    positions: BTreeMap<String, u64>,
    skipped: usize,

}
/// Bounded display lane only. The original ChatState receipt and branch staging
/// remain untouched until the same transfer reaches a real terminal chunk.
pub(super) struct ContextPreview {
    pub(super) chat: ChatState,
    pub(super) revision: String,
    pub(super) cursor: HistoryCursor,
    pub(super) full_total: u64,
    pub(super) tool_calls: Vec<ToolCallReceipt>,
    pub(super) ambiguous_tool_calls: BTreeSet<String>,
    pub(super) turn_file_changes: Vec<crate::turn_file_changes::HistoryTurnFileChanges>,
    root: u64,
}

/// Display-only publication bound to the exact accepted Context allocation.
#[doc(hidden)]
pub struct EarlyHistoryIndex {
    context: Arc<ContextPreview>,
    index: HistoryIndex,
}
impl EarlyHistoryIndex {
    pub(super) fn root(&self) -> u64 { self.context.root }
    pub(super) fn index(&self) -> &HistoryIndex { &self.index }
}

/// Private index staging; the full transfer and its offsets are never mutated.
#[doc(hidden)]
pub struct ContextIndexRead {
    context: Arc<ContextPreview>,
    snapshot: String,
    target: HistoryTarget,
    cursor: HistoryCursor,
    pager: IndexPager,
}
impl ContextIndexRead {
    pub fn params(&self) -> Value {
        let scope = self.context.chat.scope();
        json!({"target":{"cwd":self.target.cwd,"sessionPath":self.target.session_path,
            "sessionId":self.target.session_id,"selectionRevision":scope.selection},
            "sourceRevision":self.context.revision,"snapshotId":self.snapshot,"cursor":self.pager.cursor(),"limit":4096})
    }
    pub fn append(&mut self, value: &Value) -> Result<Option<EarlyHistoryIndex>, crate::history_index::IndexError> {
        let scope = self.context.chat.scope();
        self.pager.append_frozen(scope, &self.target.session_id, &self.context.revision, &self.cursor, value)
            .map(|index| index.map(|index| EarlyHistoryIndex { context: self.context.clone(), index }))
    }
}

pub(super) struct CompleteTransfer {
    display: HistoryTicket,
    /// Wire identity of the logical read; continuation tickets only drain chunks.
    pub(super) origin_wire_ticket: u64,
    snapshot: Option<String>,
    pub(super) base: Option<String>,
    prefix: u64,
    baseline: Option<Arc<CompleteCache>>,
    next: u64,
    cursor: Option<HistoryCursor>,
    revision: Option<String>,
    data: CompleteCache,
    user_images: BTreeMap<EntryId, ProjectedUserImages>,
    tool_images: BTreeMap<String, ProjectedToolImages>,
}
pub(super) fn association_entry(raw: &Value) -> Value {
    use crate::history_projection::{root_tool, tool_id, tool_path};
    let mut entry = json!({});
    for key in ["type", "id"] {
        if let Some(value) = raw[key].as_str().filter(|value| text(value)) { entry[key] = json!(value); }
    }
    if raw["type"] != "message" { return entry; }
    let source = &raw["message"];
    let mut message = json!({});
    if let Some(role) = source["role"].as_str() { message["role"] = json!(role); }
    if !root_tool(source) { message["widgetKey"] = Value::Bool(true); }
    match source["role"].as_str() {
        Some("assistant") => {
            let calls: Vec<_> = source["content"].as_array().into_iter().flatten().filter_map(|part| {
                if part["type"] != "toolCall" || !root_tool(part) { return None; }
                let (id, name) = (tool_id(&part["id"])?, tool_id(&part["name"])?);
                let mut call = json!({"type":"toolCall","id":id,"name":name});
                if let Some(path) = tool_path(part, name) { call["path"] = json!(path); }
                Some(call)
            }).collect();
            message["content"] = json!(calls);
        }
        Some("toolResult") => {
            for key in ["toolCallId", "toolName"] {
                if let Some(id) = tool_id(&source[key]) { message[key] = json!(id); }
            }
            if let Some(error) = source["isError"].as_bool() { message["isError"] = json!(error); }
            if let Some(summary) = source["_pionToolSummary"].as_str() {
                message["_pionToolSummary"] = json!(summary);
            }
            let output = &source["_pionToolOutput"];
            if output.as_object().is_some_and(|object| object.len() == 3)
                && output["version"] == 1 && output["omitted"].is_boolean()
                && output["text"].is_string() {
                message["_pionToolOutput"] = output.clone();
            }
            let change = &source["_pionFileChange"];
            if change["diff"].is_string() && change["path"].is_string()
                && tool_id(&change["userEntryId"]).is_some() {
                let mut receipt = json!({});
                for key in ["version", "userEntryId", "path", "kind", "additions", "deletions", "diff", "omittedLines", "binary"] {
                    if let Some(value) = change.get(key).filter(|value| value.is_string() || value.is_number() || value.is_boolean()) {
                        receipt[key] = value.clone();
                    }
                }
                message["_pionFileChange"] = receipt;
            }
        }
        _ => {}
    }
    entry["message"] = message;
    entry
}

impl CompleteTransfer {
    pub(super) fn display_ticket(&self) -> &HistoryTicket { &self.display }
}

impl CompleteCache {
    pub(super) fn physical_position(&self, entry_id: &str) -> Option<u64> {
        self.positions.get(entry_id).copied()
    }

    fn prefix(&self, end: u64) -> Result<Self, &'static str> {
        let end = usize::try_from(end).map_err(|_| "invalid history prefix")?;
        if end > self.raw.len() { return Err("invalid history prefix"); }
        let positions: BTreeMap<_, _> = self.positions.iter().filter(|(_, position)| **position < end as u64)
            .map(|(id, position)| (id.clone(), *position)).collect();
        let keep = |id: &EntryId| matches!(id, EntryId::Sdk(id) if positions.contains_key(id));
        let rows: Vec<_> = self.rows.iter().filter(|row| keep(&row.id)).cloned().collect();
        Ok(Self { raw: self.raw[..end].to_vec(), skipped: end - rows.len(), rows,
            costs: self.costs.iter().filter(|(id, _)| keep(id)).map(|(id, value)| (id.clone(), *value)).collect(),
            times: self.times.iter().filter(|(id, _)| keep(id)).map(|(id, value)| (id.clone(), value.clone())).collect(),
            summaries: self.summaries.iter().filter(|(id, _)| keep(id)).map(|(id, value)| (id.clone(), value.clone())).collect(),
            errors: self.errors.iter().filter(|(id, _)| keep(id)).map(|(id, value)| (id.clone(), *value)).collect(), positions })
    }
}
impl HistoryBrowser {
    pub(super) fn retire_idle_transfer(&mut self) {
        if self.pending.is_none() && let Some(transfer) = self.transfer.take() {
            let _ = self.chat.finish_history(&transfer.display, Err(HistoryError::ReadFailed));
        }
    }
    pub(super) fn begin_complete(&mut self, action: HistoryAction, ticket: u64) -> Result<HistoryRequest, &'static str> {
        let continuing = matches!(action, HistoryAction::Continue);
        if !continuing && self.transfer.is_some() { return Err("history transfer still pending"); }
        if !continuing && !matches!(action, HistoryAction::Latest | HistoryAction::Refresh { .. }) {
            return Err("complete history navigation is local");
        }
        if !continuing {
            let display = self.chat.begin_history()?;
            self.transfer = Some(CompleteTransfer { display, origin_wire_ticket: ticket, snapshot: None,
                base: self.complete_base.take(), prefix: 0, baseline: None, next: 0,
                revision: None, cursor: None, data: CompleteCache::default(),
                user_images: BTreeMap::new(), tool_images: BTreeMap::new() });
            self.source_refresh = false;
            self.last_complete_reused = false;
        }
        let transfer = self.transfer.as_ref().ok_or("no history continuation")?;
        let target = json!({"cwd":self.target.cwd,"sessionPath":self.target.session_path,
            "sessionId":self.target.session_id,"selectionRevision":self.chat.scope().selection});
        let mut params = json!({"target":target,"sourceRevision":transfer.revision,"before":null,"limit":null,
            "transfer":{"snapshotId":transfer.snapshot,"offset":transfer.next,"baseRevision":transfer.base}});
        if !continuing && matches!(action, HistoryAction::Latest) && self.wants_context_preview() {
            params["context"] = json!(true);
        }
        let request = HistoryRequest { ticket, method: ReadMethod::HistoryPage, params };
        self.pending = Some(Pending { request: request.clone(), scope: self.chat.scope().clone(), before: None,
            revision: transfer.revision.clone(), cursor: transfer.cursor.clone(), display: Some(transfer.display.clone()),
            retired: false, requires_anchor: false, jump_entry: None });
        self.last_ticket = ticket;
        self.error = None;
        Ok(request)
    }
    // A prefix ending at the NEW total could also be a truncation. Check both
    // physical lengths and the leaf, independent of the number of display rows.
    fn reuse_complete_window(&mut self, base: &str, next: &HistoryCursor, display: &HistoryTicket) -> Result<bool, &'static str> {
        let (Some(cache), Some(accepted), Some(old), Some(index)) =
            (&self.complete_cache, self.complete_display_token, &self.cursor, &self.index) else { return Ok(false); };
        if !self.index_ticket.is_none_or(|ticket| self.completed_read_ticket() == Some(ticket))
            || self.revision.as_deref() != Some(base) || index.source_revision != base
            || old.start != 0 || old.end != old.total || old.total != next.total
            || cache.raw.len() as u64 != next.total || index.total != next.total
            || old.leaf_id != next.leaf_id || index.leaf_id != next.leaf_id
            || cache.rows.len() != self.chat.entries().len() { return Ok(false); }
        let installed = if self.chat.can_reuse_history(accepted) {
            self.chat.finish_reused_history(display, accepted)?
        } else if self.completed_read_ticket().is_none() && self.live.is_none() && cache.rows == self.chat.entries() {
            // Reselection retired the scoped display token. Reinstall the
            // certified disk-only window through the new receipt, while keeping
            // the cached branch, index, derived tool receipts and image slots.
            let installed = self.chat.finish_history_with_times(display,
                HistoryWindow { entries: cache.rows.clone(), has_newer: false }, cache.times.clone())?;
            if installed {
                self.chat.apply_history_summaries(cache.summaries.clone(), true);
                self.chat.apply_history_costs(cache.costs.clone(), true);
                self.chat.replace_history_errors(cache.errors.clone());
            }
            installed
        } else { return Ok(false); };
        if !installed { return Err("retired complete history"); }
        Ok(true)
    }
    #[doc(hidden)]
    pub fn has_context_preview_from(&self, ticket: u64) -> bool {
        self.context_preview.as_ref().is_some_and(|preview|
            preview.root == ticket && preview.chat.scope() == self.chat.scope())
    }
    /// Project only the first interactive window. The original page ticket
    /// remains pending until its ancestry-dependent metadata is available.
    #[doc(hidden)]
    pub fn preview_window(&mut self, value: &Value) -> Option<Value> {
        let pending = self.pending.as_ref()?;
        if self.complete || !self.wants_context_preview() { return None; }
        let page = project_history(&pending.scope, &self.target.session_id, pending.scope.selection,
            None, None, LIMIT, value).ok()?;
        let mut chat = self.chat.clone();
        if chat.finish_history_with_times(pending.display.as_ref()?, page.window, page.times) != Ok(true) { return None; }
        chat.apply_history_summaries(page.thinking_summaries, true);
        chat.apply_history_costs(page.costs, true);
        chat.replace_history_errors(page.assistant_errors);
        self.context_preview = Some(Arc::new(ContextPreview { chat, root: pending.request.ticket,
            revision: page.source_revision, full_total: page.cursor.total, cursor: page.cursor,
            tool_calls: page.tool_calls, ambiguous_tool_calls: page.ambiguous_tool_calls,
            turn_file_changes: page.turn_file_changes }));
        Some(pending.request.params.clone())
    }

    /// Adopt only the display lane; the front continues to own the exact
    /// pending root while the worker sends/drains chunks on the fixed snapshot.
    #[doc(hidden)]
    pub fn adopt_context_preview(&mut self, ticket: u64, work: &Self) -> bool {
        if !self.accepts_work(ticket) || !self.wants_context_preview() {
            return false;
        }
        let Some(preview) = &work.context_preview else { return false; };
        if preview.root != ticket || preview.chat.scope() != self.chat.scope() { return false; }
        self.context_preview = Some(Arc::clone(preview));
        self.context_index_retired = self.source_refresh;
        true
    }
    #[doc(hidden)]
    pub fn context_index_read(&self, root: u64) -> Option<ContextIndexRead> {
        if self.continuation_root() != Some(root) || !self.has_context_preview_from(root) { return None; }
        let transfer = self.transfer.as_ref()?;
        Some(ContextIndexRead { context: self.context_preview.as_ref()?.clone(), snapshot: transfer.snapshot.clone()?,
            target: self.target.clone(), cursor: transfer.cursor.clone()?, pager: IndexPager::default() })
    }
    fn owns_context_index(&self, index: &EarlyHistoryIndex) -> bool {
        self.active && !self.closed && self.context_preview.as_ref().is_some_and(|preview|
            preview.chat.scope() == self.chat.scope() && Arc::ptr_eq(preview, &index.context))
    }
    pub(super) fn retained_context_index(&self) -> Option<&EarlyHistoryIndex> {
        self.early_index.as_ref().filter(|index| self.owns_context_index(index))
    }
    pub(super) fn early_index_current(&self) -> Option<&EarlyHistoryIndex> {
        if self.context_index_retired { None } else { self.retained_context_index() }
    }
    #[doc(hidden)]
    pub fn adopt_context_index(&mut self, ticket: u64, root: u64, index: EarlyHistoryIndex) -> Result<Option<EarlyHistoryIndex>, EarlyHistoryIndex> {
        if root != index.root() || root != ticket || !self.accepts_work(ticket) || !self.owns_context_index(&index)
            || self.context_index_retired || self.retained_context_index().is_some() { return Err(index); }
        Ok(self.early_index.replace(index))
    }
    /// Failed full work keeps a previously adopted rail only with that exact Context.
    #[doc(hidden)]
    pub fn keep_context_index(&mut self, front: &mut Self) {
        if front.early_index.as_ref().is_some_and(|index| self.owns_context_index(index)) {
            self.early_index = front.early_index.take();
            self.context_index_retired |= front.context_index_retired;
        }
    }
    fn complete_committed(&mut self, root: u64, display_token: u64, revision: String, prefix: u64, reused: bool) {
        self.context_preview = None;
        self.early_index = None;
        self.complete_display_token = Some(display_token);
        self.complete_base = Some(revision.clone());
        self.revision = Some(revision);
        self.index_ticket = Some(root);
        self.displayed_index_ticket = Some(root);
        self.image_page_ticket = Some(root);
        self.accepted_prefix = prefix;
        self.last_complete_reused = reused;
        self.error = None;
    }
    pub(super) fn receive_complete(&mut self, pending: &Pending, value: Value) -> Result<bool, &'static str> {
        let (receipt, bounded) = crate::history_projection::TransferPage::split(value)?;
        let raw_page = bounded.page();
        if receipt.as_object().is_none_or(|object| object.len() != 7) { return Err("invalid history transfer"); }
        let snapshot = receipt["snapshotId"].as_str().filter(|id| crate::agent_wire::history_snapshot_id(id)).ok_or("invalid history snapshot")?;
        let base = match receipt.get("baseRevision") {
            Some(Value::Null) => None,
            Some(Value::String(id)) if text(id) => Some(id.clone()),
            _ => return Err("invalid history base"),
        };
        let number = |field: &str| receipt[field].as_u64().filter(|value| *value <= SAFE_INTEGER).ok_or("invalid history transfer cursor");
        let prefix = number("prefix")?;
        let offset = number("offset")?;
        let next = number("next")?;
        let total = number("total")?;
        let done = receipt["done"].as_bool().ok_or("invalid history transfer completion")?;
        let context = bounded.context().map_err(|_| "invalid history context flag")?;
        if context {
            let transfer = self.transfer.as_mut().ok_or("missing history transfer state")?;
            if pending.request.params["context"] != true || self.complete_cache.is_some()
                || transfer.origin_wire_ticket != pending.request.ticket || transfer.snapshot.is_some()
                || offset != 0 || next != 0 || prefix != 0 || base.is_some() || done {
                return Err("invalid history context receipt");
            }
            let page = bounded.project_context(&pending.scope, &self.target.session_id)
                .map_err(|_| "invalid history context page")?;
            if page.cursor.total > total { return Err("invalid history context range"); }
            let mut display = self.chat.clone();
            if display.finish_history_with_times(&transfer.display, page.window, page.times) != Ok(true) {
                return Err("invalid history context window");
            }
            display.apply_history_summaries(page.thinking_summaries, true);
            display.apply_history_costs(page.costs, true);
            display.replace_history_errors(page.assistant_errors);
            self.context_preview = Some(Arc::new(ContextPreview { chat: display, root: transfer.origin_wire_ticket,
                revision: page.source_revision.clone(), cursor: page.cursor.clone(), full_total: total,
                tool_calls: page.tool_calls, ambiguous_tool_calls: page.ambiguous_tool_calls,
                turn_file_changes: page.turn_file_changes }));
            transfer.snapshot = Some(snapshot.to_owned());
            transfer.base = None;
            transfer.revision = Some(page.source_revision);
            // Context offsets are only display coordinates. Pin the real branch
            // total and leaf while leaving the full transfer at physical zero.
            transfer.cursor = Some(HistoryCursor { start: 0, end: 0, total, leaf_id: page.cursor.leaf_id });
            return Ok(false);
        }
        if prefix > 0 && base.is_none() { return Err("unverified history prefix"); }
        if prefix > offset || offset > next || next > total || done != (next == total)
            || (!done && next == offset) || raw_page["start"].as_u64() != Some(offset)
            || raw_page["end"].as_u64() != Some(next) || raw_page["total"].as_u64() != Some(total) {
            return Err("invalid history transfer range");
        }
        let transfer = self.transfer.as_ref().ok_or("missing history transfer state")?;
        if transfer.snapshot.as_deref().is_some_and(|old| old != snapshot)
            || (base != transfer.base && !(transfer.snapshot.is_none() && base.is_none() && prefix == 0))
            || transfer.snapshot.is_some() && (offset != transfer.next || prefix != transfer.prefix) {
            return Err("history snapshot changed");
        }
        let first = transfer.snapshot.is_none();
        if first && offset != prefix { return Err("invalid history prefix offset"); }
        let page = bounded.project(&pending.scope, &self.target.session_id, transfer.revision.as_deref(), next)
            .map_err(|_| "invalid history transfer page")?;
        if transfer.cursor.as_ref().is_some_and(|cursor| cursor.total != total || cursor.leaf_id != page.cursor.leaf_id) {
            return Err("history transfer branch changed");
        }
        let raw = raw_page["entries"].as_array().ok_or("invalid history transfer entries")?;
        // The ordinary page schema (including exact raw slot count, mode, leaf,
        // target and source) has succeeded. Only the plain empty dependency page
        // can certify reuse. Optional live evidence is owned by the parent.
        if first && done && prefix == total && raw.is_empty()
            && raw_page["toolResults"].as_array().is_some_and(Vec::is_empty)
            && raw_page.as_object().is_some_and(|p| p.len() == 7)
            && transfer.origin_wire_ticket == pending.request.ticket
            && pending.display.as_ref() == Some(&transfer.display)
            && let Some(base) = base.as_deref() {
            let display = transfer.display.clone();
            if self.reuse_complete_window(base, &page.cursor, &display)? {
                let transfer = self.transfer.take().unwrap();
                // The producer can certify every branch slot against the old base
                // even when the opaque source revision has advanced (e.g. off-branch).
                self.index.as_mut().unwrap().source_revision.clone_from(&page.source_revision);
                self.complete_committed(transfer.origin_wire_ticket, display.token(), page.source_revision, prefix, true);
                return Ok(true);
            }
        }
        let transfer = self.transfer.as_mut().unwrap();
        if first {
            if prefix > 0 {
                if base.as_deref() != self.revision.as_deref() { return Err("unverified history prefix"); }
                let baseline = self.complete_cache.as_ref().filter(|base| prefix <= base.raw.len() as u64)
                    .ok_or("missing complete history base")?;
                transfer.baseline = Some(Arc::clone(baseline));
            }
            transfer.prefix = prefix;
            transfer.base = base;
        }
        for (index, row) in raw.iter().enumerate() {
            if let Some(id) = row["id"].as_str() {
                if transfer.baseline.as_ref().and_then(|base| base.physical_position(id)).is_some_and(|p| p < prefix)
                    || transfer.data.positions.insert(id.to_owned(), offset + index as u64).is_some() {
                    return Err("duplicate history transfer entry");
                }
            }
        }
        // Retain only association metadata. Text/times are normalized above;
        // thumbnails and unknown/private fields never enter the raw branch cache.
        transfer.data.raw.extend(raw.iter().map(|row| Arc::new(association_entry(row))));
        transfer.data.rows.extend(page.window.entries);
        transfer.data.times.extend(page.times);
        transfer.data.summaries.extend(page.thinking_summaries);
        transfer.data.costs.extend(page.costs);
        transfer.data.errors.extend(page.assistant_errors);
        transfer.data.skipped += page.skipped_entries;
        transfer.user_images.extend(page.user_images);
        transfer.tool_images.extend(page.tool_images);
        transfer.cursor = Some(page.cursor);
        transfer.revision = Some(page.source_revision);
        transfer.snapshot = Some(snapshot.to_owned());
        transfer.next = next;
        if !done { return Ok(false); }
        let mut transfer = self.transfer.take().unwrap();
        let mut prefix_rows = 0;
        if let Some(base) = transfer.baseline.take() {
            // The first chunk merely pins the immutable comparison snapshot.
            // Materialize its retained range only for a valid terminal chunk.
            let mut data = base.prefix(prefix)?;
            prefix_rows = data.rows.len();
            let suffix = transfer.data;
            data.raw.extend(suffix.raw);
            data.rows.extend(suffix.rows);
            data.times.extend(suffix.times);
            data.costs.extend(suffix.costs);
            data.summaries.extend(suffix.summaries);
            data.errors.extend(suffix.errors);
            data.positions.extend(suffix.positions);
            data.skipped += suffix.skipped;
            transfer.data = data;
        }
        let mut cursor = transfer.cursor.unwrap();
        cursor.start = 0;
        cursor.end = total;
        let revision = transfer.revision.unwrap();
        let (calls, ambiguous) = collect_complete_tool_receipts(transfer.data.raw.iter().map(Arc::as_ref)).map_err(|_| "invalid complete tool receipts")?;
        let files = crate::turn_file_changes::project_history_turns(transfer.data.raw.iter().map(Arc::as_ref), &transfer.data.rows, true);
        // The index was derived from the same accepted disk baseline as the
        // prefix rows, independent of later live display merges or reticketing.
        let baseline = self.index.as_ref().filter(|index| Some(index.source_revision.as_str()) == transfer.base.as_deref());
        let (rows, landmarks) = match baseline.filter(|_| prefix != 0) {
            Some(index) => (&transfer.data.rows[prefix_rows..], index.physical_prefix(prefix)),
            None => (transfer.data.rows.as_slice(), &[][..]),
        };
        let index = HistoryIndex::from_complete(rows, &transfer.data.positions, &transfer.data.times,
            &cursor, revision.clone(), landmarks);
        if self.chat.finish_history_with_times(&transfer.display,
            HistoryWindow { entries: transfer.data.rows.clone(), has_newer: false }, transfer.data.times.clone()) != Ok(true) {
            return Err("invalid complete history");
        }
        self.chat.apply_history_summaries(transfer.data.summaries.clone(), true);
        self.chat.apply_history_costs(transfer.data.costs.clone(), true);
        self.chat.replace_history_errors(transfer.data.errors.clone());
        self.user_images.retain(|id, _| matches!(id, EntryId::Sdk(id) if transfer.data.positions.get(id).is_some_and(|p| *p < prefix)));
        self.tool_images.retain(|id, _| transfer.data.positions.get(id).is_some_and(|p| *p < prefix));
        self.user_images.extend(transfer.user_images);
        self.tool_images.extend(transfer.tool_images);
        if !self.tool_images.is_empty() {
            // The full-branch join already excluded ambiguous calls. Index its
            // receipts once, then still require the exact assistant and result.
            let by_call: BTreeMap<_, _> = calls.iter().map(|call| (call.call_id.as_str(), call)).collect();
            self.tool_images.retain(|id, image| !ambiguous.contains(&image.call_id)
                && by_call.get(image.call_id.as_str()).is_some_and(|call|
                    call.entry_id == image.assistant_entry_id && call.result_entry_id.as_ref() == Some(id)));
        }
        self.tool_calls = calls.into();
        self.ambiguous_tool_calls = ambiguous.into();
        self.turn_file_changes = files.into();
        self.skipped = transfer.data.skipped;
        self.complete_cache = Some(Arc::new(transfer.data));
        self.cursor = Some(cursor);
        self.index = Some(index);
        self.complete_committed(transfer.origin_wire_ticket, transfer.display.token(), revision, prefix, false);
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn browser() -> HistoryBrowser {
        HistoryBrowser::new_complete(HistoryTarget { cwd: "/work".into(),
            session_path: "/sdk/a.jsonl".into(), session_id: "a".into() }, 1, 1).unwrap()
    }
    fn chunk(request: &HistoryRequest, revision: &str, prefix: u64, offset: u64,
        total: u64, entries: Vec<Value>) -> Response {
        let next = offset + entries.len() as u64;
        Response { connection_epoch: 1, id: request.ticket, ticket: request.ticket, method: request.method,
            result: Ok(json!({"target":request.params["target"],"sourceRevision":revision,
                "transfer":{"snapshotId":"history-11111111-1111-4111-8111-111111111111","baseRevision":request.params["transfer"]["baseRevision"],
                    "prefix":prefix,"offset":offset,"next":next,"total":total,"done":next == total},
                "page":{"entries":entries,"toolResults":[],"start":offset,"end":next,
                    "total":total,"leafId":"leaf","mode":"build"}})) }
    }
    fn user(id: &str) -> Value {
        json!({"type":"message","id":id,"message":{"role":"user","content":"text"}})
    }
    fn slots() -> ProjectedUserImages { ProjectedUserImages { items: vec![], omitted: 1 } }

    #[test]
    fn complete_preserves_large_tool_output_through_prefix_refresh() {
        let mut browser = browser();
        let output = "actual tool output\\\"\n".repeat(4096);
        let call = json!({"type":"message","id":"assistant","message":{"role":"assistant",
            "stopReason":"toolUse","content":[{"type":"toolCall","id":"call","name":"read"}]}});
        let result = json!({"type":"message","id":"result","message":{"role":"toolResult",
            "toolCallId":"call","toolName":"read","isError":false,"content":[],
            "_pionToolOutput":{"version":1,"text":output,"omitted":false}}});
        let first = browser.begin(HistoryAction::Latest, 10).unwrap();
        assert!(browser.receive(chunk(&first, "r1", 0, 0, 3, vec![user("u0"), call, result])));
        let receipt = &browser.history_tool_calls()[0];
        assert_eq!(receipt.result.as_deref().map(str::len), Some(output.len()));
        assert_eq!(receipt.result.as_deref(), Some(output.as_str()));
        assert!(!receipt.result_truncated);
        let retained = browser.complete_cache.as_ref().unwrap().raw[2].clone();
        let refresh = browser.begin(HistoryAction::Latest, 20).unwrap();
        let reply = json!({"type":"message","id":"a1","message":{"role":"assistant",
            "content":[{"type":"text","text":"done"}],"usage":{"cost":{"total":0.125}}}});
        assert!(browser.receive(chunk(&refresh, "r2", 3, 3, 5, vec![user("u1"), reply])));
        assert!(Arc::ptr_eq(&retained, &browser.complete_cache.as_ref().unwrap().raw[2]));
        assert_eq!(browser.chat.message_cost(&EntryId::Sdk("a1".into())).unwrap().0, 0.125);
        let receipt = &browser.history_tool_calls()[0];
        assert_eq!(receipt.call_id, "call");
        assert_eq!(receipt.result_entry_id.as_deref(), Some("result"));
        assert_eq!(receipt.result.as_deref(), Some(output.as_str()));
        assert!(!receipt.result_truncated);
        assert_eq!(browser.completed_read_ticket(), Some(20));
    }

    #[test]
    fn logical_completion_keeps_first_wire_ticket_and_failed_suffix_keeps_old_ticket() {
        let mut browser = browser();
        let first = browser.begin(HistoryAction::Latest, 10).unwrap();
        assert!(!browser.receive(chunk(&first, "r1", 0, 0, 2, vec![user("u0")])));
        assert_eq!(browser.completed_read_ticket(), None);
        let last = browser.load_continuation(11).unwrap();
        assert!(browser.receive(chunk(&last, "r1", 0, 1, 2, vec![user("u1")])));
        assert_eq!(browser.completed_read_ticket(), Some(10));
        assert_eq!(browser.index_ticket(), Some(10));
        assert_eq!(browser.image_page_ticket(), Some(10));
        let refresh = browser.begin(HistoryAction::Latest, 20).unwrap();
        assert!(!browser.receive(chunk(&refresh, "r2", 2, 2, 4, vec![user("u2")])));
        let last = browser.load_continuation(21).unwrap();
        let mut failure = chunk(&last, "r2", 2, 3, 4, vec![user("u3")]);
        failure.result = Err("fixture failure".into());
        assert!(!browser.receive(failure));
        assert_eq!(browser.completed_read_ticket(), Some(10));
        assert_eq!(browser.source_revision(), Some("r1"));
        assert_eq!(browser.index_ticket(), Some(10));
        let fresh = browser.begin(HistoryAction::Latest, 30).unwrap();
        assert!(fresh.params["transfer"]["baseRevision"].is_null());
    }

    #[test]
    fn conflicting_suffix_retires_prefix_tool_image_only_on_commit() {
        let mut browser = browser();
        let call = |id: &str| json!({"type":"message","id":id,"message":{"role":"assistant",
            "stopReason":"toolUse","content":[{"type":"toolCall","id":"call","name":"read"}]}});
        let result = json!({"type":"message","id":"result","message":{"role":"toolResult",
            "toolCallId":"call","toolName":"read","isError":false,"content":[]}});
        let first = browser.begin(HistoryAction::Latest, 10).unwrap();
        assert!(browser.receive(chunk(&first, "r1", 0, 0, 2, vec![call("a"), result])));
        browser.tool_images.insert("result".into(), ProjectedToolImages {
            assistant_entry_id: "a".into(), call_id: "call".into(), tool_name: Some("read".into()), images: slots(),
        });
        let refresh = browser.begin(HistoryAction::Latest, 20).unwrap();
        assert!(!browser.receive(chunk(&refresh, "r2", 2, 2, 4, vec![call("conflict")])));
        assert!(browser.tool_images.contains_key("result"));
        let last = browser.load_continuation(21).unwrap();
        assert!(browser.receive(chunk(&last, "r2", 2, 3, 4, vec![user("u")])));
        assert_eq!(browser.completed_read_ticket(), Some(20));
        assert!(browser.ambiguous_tool_calls().contains("call"));
        assert!(browser.tool_images.is_empty());
    }

    #[test]
    fn incremental_prefix_preserves_images_and_tool_metadata_without_raw_private_payloads() {
        let mut browser = browser();
        let first = browser.begin(HistoryAction::Latest, 10).unwrap();
        let call = json!({"type":"message","id":"assistant","private":"secret",
            "message":{"role":"assistant","stopReason":"toolUse","content":[
                {"type":"toolCall","id":"call","name":"read","arguments":{"secret":"private"}}]}});
        let result = json!({"type":"message","id":"result","message":{"role":"toolResult",
            "toolCallId":"call","toolName":"read","isError":false,"content":[]}});
        assert!(browser.receive(chunk(&first, "r1", 0, 0, 4,
            vec![user("u0"), call, result, user("replaced")])));
        // Projection slots are already privacy-filtered. The raw association cache
        // deliberately excludes pixels, descriptors and unknown/private fields.
        browser.user_images.insert(EntryId::Sdk("u0".into()), slots());
        browser.user_images.insert(EntryId::Sdk("replaced".into()), slots());
        browser.tool_images.insert("result".into(), ProjectedToolImages {
            assistant_entry_id: "assistant".into(), call_id: "call".into(),
            tool_name: Some("read".into()), images: slots() });
        let refresh = browser.begin(HistoryAction::Latest, 20).unwrap();
        assert!(!browser.receive(chunk(&refresh, "r2", 3, 3, 5, vec![user("u3")])));
        assert_eq!(browser.image_page_ticket(), Some(10));
        assert_eq!(browser.user_images.len(), 2);
        let last = browser.load_continuation(21).unwrap();
        assert!(browser.receive(chunk(&last, "r2", 3, 4, 5, vec![user("u4")])));
        assert_eq!(browser.image_page_ticket(), Some(20));
        assert_eq!(browser.index_ticket(), Some(20));
        assert!(browser.user_images.contains_key(&EntryId::Sdk("u0".into())));
        assert!(!browser.user_images.contains_key(&EntryId::Sdk("replaced".into())));
        assert!(browser.tool_images.contains_key("result"));
        assert_eq!(browser.history_tool_calls()[0].result_entry_id.as_deref(), Some("result"));
        let raw = &browser.complete_cache.as_ref().unwrap().raw;
        assert!(raw[1].get("private").is_none());
        assert!(raw[1]["message"]["content"][0].get("arguments").is_none());
        assert!(raw.iter().all(|entry| entry["message"].get("_pionUserImages").is_none()
            && entry["message"].get("_pionToolImages").is_none()));
    }
}
