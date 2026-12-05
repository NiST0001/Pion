//! Chunked transport, single atomic branch publication. No I/O or SDK execution.
use super::*;
use crate::{chat_state::{HistoryWindow, ThinkingSummary}, conversation_time::MessageTime,
    history_projection::collect_complete_tool_receipts};

#[derive(Default)]
pub(super) struct CompleteCache {
    raw: Vec<Value>,
    rows: Vec<Entry>,
    times: BTreeMap<EntryId, MessageTime>,
    summaries: BTreeMap<EntryId, ThinkingSummary>,
    errors: BTreeMap<EntryId, &'static str>,
    positions: BTreeMap<String, u64>,
    skipped: usize,
    /// Local ChatState receipt of the last atomic commit, never a wire ID.
    display_token: Option<u64>,
}
pub(super) struct CompleteTransfer {
    display: HistoryTicket,
    /// Wire identity of the logical read; continuation tickets only drain chunks.
    pub(super) origin_wire_ticket: u64,
    snapshot: Option<String>,
    pub(super) base: Option<String>,
    prefix: u64,
    prefix_rows: usize,
    next: u64,
    cursor: Option<HistoryCursor>,
    revision: Option<String>,
    data: CompleteCache,
    user_images: BTreeMap<EntryId, ProjectedUserImages>,
    tool_images: BTreeMap<String, ProjectedToolImages>,
}
fn association_entry(raw: &Value) -> Value {
    use crate::history_projection::{root_tool, tool_id, tool_path};
    let mut entry = json!({});
    for key in ["type", "id"] {
        if let Some(value) = raw[key].as_str().filter(|value| text(value, 512)) { entry[key] = json!(value); }
    }
    if raw["type"] != "message" { return entry; }
    let source = &raw["message"];
    let mut message = json!({});
    if let Some(role) = source["role"].as_str().filter(|role| role.len() <= 512) { message["role"] = json!(role); }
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
            if let Some(summary) = source["_pionToolSummary"].as_str().filter(|text| text.len() <= 512) {
                message["_pionToolSummary"] = json!(summary);
            }
            let output = &source["_pionToolOutput"];
            if output.as_object().is_some_and(|object| object.len() == 3)
                && output["version"] == 1 && output["omitted"].is_boolean()
                && output["text"].as_str().is_some_and(|text| text.len() <= 2048) {
                message["_pionToolOutput"] = output.clone();
            }
            let change = &source["_pionFileChange"];
            if change.is_object() && change["diff"].as_str().is_some_and(|text| text.len() <= 4096)
                && change["path"].as_str().is_some_and(|text| text.len() <= 256)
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
        Ok(Self { display_token: None, raw: self.raw[..end].to_vec(), skipped: end - rows.len(), rows,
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
                base: self.complete_base.take(), prefix: 0, prefix_rows: 0, next: 0,
                revision: None, cursor: None, data: CompleteCache::default(),
                user_images: BTreeMap::new(), tool_images: BTreeMap::new() });
            self.source_refresh = false;
            self.last_complete_reused = false;
        }
        let transfer = self.transfer.as_ref().ok_or("no history continuation")?;
        let target = json!({"cwd":self.target.cwd,"sessionPath":self.target.session_path,
            "sessionId":self.target.session_id,"selectionRevision":self.chat.scope().selection});
        let params = json!({"target":target,"sourceRevision":transfer.revision,"before":null,"limit":200,
            "transfer":{"snapshotId":transfer.snapshot,"offset":transfer.next,"baseRevision":transfer.base}});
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
    fn reusable_complete_window(&self, base: &str, next: &HistoryCursor) -> Option<u64> {
        let cache = self.complete_cache.as_ref()?;
        let accepted = cache.display_token?;
        let old = self.cursor.as_ref()?;
        let index = self.index.as_ref()?; // may be private during source refresh
        let root = self.completed_read_ticket()?; // hide/rebind/close retired the old selection
        (self.index_ticket.is_none_or(|ticket| ticket == root)
            && self.revision.as_deref() == Some(base) && index.source_revision == base
            && old.start == 0 && old.end == old.total && old.total == next.total
            && cache.raw.len() as u64 == next.total && index.total == next.total
            && old.leaf_id == next.leaf_id && index.leaf_id == next.leaf_id
            && cache.rows.len() == self.chat.entries().len() && self.chat.can_reuse_history(accepted))
            .then_some(accepted)
    }
    fn complete_committed(&mut self, root: u64, display_token: u64, revision: String, prefix: u64, reused: bool) {
        self.complete_cache.as_mut().unwrap().display_token = Some(display_token);
        self.complete_base = Some(revision.clone());
        self.revision = Some(revision);
        self.index_ticket = Some(root);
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
            Some(Value::String(id)) if text(id, 512) => Some(id.clone()),
            _ => return Err("invalid history base"),
        };
        let number = |field: &str| receipt[field].as_u64().filter(|value| *value <= SAFE_INTEGER).ok_or("invalid history transfer cursor");
        let prefix = number("prefix")?;
        let offset = number("offset")?;
        let next = number("next")?;
        let total = number("total")?;
        let done = receipt["done"].as_bool().ok_or("invalid history transfer completion")?;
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
            && let Some(accepted) = base.as_deref().and_then(|base| self.reusable_complete_window(base, &page.cursor)) {
            let transfer = self.transfer.take().unwrap();
            if !self.chat.finish_reused_history(&transfer.display, accepted)? { return Err("retired complete history"); }
            // The producer can certify every branch slot against the old base
            // even when the opaque source revision has advanced (e.g. off-branch).
            self.index.as_mut().unwrap().source_revision.clone_from(&page.source_revision);
            self.complete_committed(transfer.origin_wire_ticket, transfer.display.token(), page.source_revision, prefix, true);
            return Ok(true);
        }
        let transfer = self.transfer.as_mut().unwrap();
        if first {
            if prefix > 0 {
                if base.as_deref() != self.revision.as_deref() { return Err("unverified history prefix"); }
                transfer.data = self.complete_cache.as_ref().ok_or("missing complete history base")?.prefix(prefix)?;
                transfer.prefix_rows = transfer.data.rows.len();
            }
            transfer.prefix = prefix;
            transfer.base = base;
        }
        for (index, row) in raw.iter().enumerate() {
            if let Some(id) = row["id"].as_str() {
                if transfer.data.positions.insert(id.to_owned(), offset + index as u64).is_some() {
                    return Err("duplicate history transfer entry");
                }
            }
        }
        // Retain only association metadata. Text/times are normalized above;
        // thumbnails and unknown/private fields never enter the raw branch cache.
        transfer.data.raw.extend(raw.iter().map(association_entry));
        transfer.data.rows.extend(page.window.entries);
        transfer.data.times.extend(page.times);
        transfer.data.summaries.extend(page.thinking_summaries);
        transfer.data.errors.extend(page.assistant_errors);
        transfer.data.skipped += page.skipped_entries;
        transfer.user_images.extend(page.user_images);
        transfer.tool_images.extend(page.tool_images);
        transfer.cursor = Some(page.cursor);
        transfer.revision = Some(page.source_revision);
        transfer.snapshot = Some(snapshot.to_owned());
        transfer.next = next;
        if !done { return Ok(false); }
        let transfer = self.transfer.take().unwrap();
        let mut cursor = transfer.cursor.unwrap();
        cursor.start = 0;
        cursor.end = total;
        let revision = transfer.revision.unwrap();
        let (calls, ambiguous) = collect_complete_tool_receipts(&transfer.data.raw).map_err(|_| "invalid complete tool receipts")?;
        let files = crate::turn_file_changes::project_history_turns(&transfer.data.raw, &transfer.data.rows, true);
        // The index was derived from the same accepted disk baseline as the
        // prefix rows, independent of later live display merges or reticketing.
        let baseline = self.index.as_ref().filter(|index| Some(index.source_revision.as_str()) == transfer.base.as_deref());
        let (rows, landmarks) = match baseline.filter(|_| prefix != 0) {
            Some(index) => (&transfer.data.rows[transfer.prefix_rows..], index.physical_prefix(prefix)),
            None => (transfer.data.rows.as_slice(), &[][..]),
        };
        let index = HistoryIndex::from_complete(rows, &transfer.data.positions, &transfer.data.times,
            &cursor, revision.clone(), landmarks);
        if self.chat.finish_history_with_times(&transfer.display,
            HistoryWindow { entries: transfer.data.rows.clone(), has_newer: false }, transfer.data.times.clone()) != Ok(true) {
            return Err("invalid complete history");
        }
        self.chat.apply_history_summaries(transfer.data.summaries.clone(), true);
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
        self.tool_calls = calls;
        self.ambiguous_tool_calls = ambiguous;
        self.turn_file_changes = files;
        self.skipped = transfer.data.skipped;
        self.complete_cache = Some(transfer.data);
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
