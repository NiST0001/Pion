//! Sparse, source-scoped SDK slots. A jump can leave a gap; only contiguous
//! slots participate in turn, tool and live association for the displayed run.
use super::*;
use crate::{chat_state::{HistoryWindow, MessageCost, ThinkingSummary}, conversation_time::MessageTime,
    history_projection::{ProjectedHistory, collect_complete_tool_receipts}};

#[derive(Clone, Default)]
pub(super) struct Retained {
    slots: Arc<BTreeMap<u64, Arc<Slot>>>,
    turns: Arc<BTreeMap<u64, Arc<Associations>>>,
}

struct Associations {
    end: u64,
    calls: Vec<ToolCallReceipt>,
    ambiguous: BTreeSet<String>,
    changes: Vec<crate::turn_file_changes::HistoryTurnFileChanges>,
}

struct Slot {
    association: Value,
    user: bool,
    tool_ids: Vec<String>,
    row: Option<Entry>,
    time: Option<MessageTime>,
    summary: Option<ThinkingSummary>,
    cost: Option<MessageCost>,
    error: Option<&'static str>,
}

impl Retained {
    pub(super) fn missing(&self, span: std::ops::Range<u64>, older: bool) -> std::ops::Range<u64> {
        let mut loaded = self.slots.range(span.clone());
        if older {
            loaded.next_back().map_or(span.start, |(&n, _)| n + 1)..span.end
        } else {
            span.start..loaded.next().map_or(span.end, |(&n, _)| n)
        }
    }

    pub(super) fn insert(&mut self, page: &mut ProjectedHistory, raw: &[Value]) {
        let mut rows = std::mem::take(&mut page.window.entries).into_iter().peekable();
        let slots = Arc::make_mut(&mut self.slots);
        if slots.range(page.cursor.start..page.cursor.end).next().is_some() {
            // Replaced slots and the next real user boundary determine closure.
            Arc::make_mut(&mut self.turns).retain(|&start, turn|
                start >= page.cursor.end || turn.end < page.cursor.start);
        }
        for (offset, entry) in raw.iter().enumerate() {
            let row = rows.next_if(|row| matches!(&row.id, EntryId::Sdk(id) if entry["id"] == *id));
            let id = row.as_ref().map(|row| &row.id);
            let association = complete::association_entry(entry);
            let message = &association["message"];
            let tool_ids = message["content"].as_array().into_iter().flatten().filter_map(|part| part["id"].as_str())
                .chain(message["toolCallId"].as_str()).map(str::to_owned).collect();
            slots.insert(page.cursor.start + offset as u64, Arc::new(Slot {
                user: message["role"] == "user", tool_ids, association,
                time: id.and_then(|id| page.times.remove(id)),
                summary: id.and_then(|id| page.thinking_summaries.remove(id)),
                cost: id.and_then(|id| page.costs.remove(id)),
                error: id.and_then(|id| page.assistant_errors.remove(id)), row,
            }));
        }
    }

    pub(super) fn project(&mut self, mut cursor: HistoryCursor, revision: String)
        -> Result<(ProjectedHistory, BTreeMap<String, u64>), &'static str> {
        for (&position, _) in self.slots.range(..cursor.start).rev() {
            if position + 1 != cursor.start { break; }
            cursor.start = position;
        }
        for (&position, _) in self.slots.range(cursor.end..) {
            if position != cursor.end { break; }
            cursor.end += 1;
        }
        let range = cursor.start..cursor.end;
        let mut ids = std::collections::HashSet::new();
        let mut tools = std::collections::HashMap::new();
        let mut collision = false;
        let mut spans = Vec::new();
        let mut turn = cursor.start;
        let mut positions = BTreeMap::new();
        let mut times = BTreeMap::new();
        let mut thinking_summaries = BTreeMap::new();
        let mut costs = BTreeMap::new();
        let mut assistant_errors = BTreeMap::new();
        let mut entries = Vec::with_capacity((cursor.end - cursor.start) as usize);
        for (&position, slot) in self.slots.range(range.clone()) {
            if slot.user { turn = position; }
            if !slot.tool_ids.is_empty() {
                if spans.last() != Some(&turn) { spans.push(turn); }
                for id in &slot.tool_ids {
                    collision |= tools.insert(id, turn).is_some_and(|prior| prior != turn);
                }
            }
            if let Some(id) = slot.association["id"].as_str() {
                if !ids.insert(id) { return Err("duplicate history entry"); }
                if slot.row.is_some() { positions.insert(id.to_owned(), position); }
            }
            let Some(row) = &slot.row else { continue; };
            if let Some(time) = &slot.time { times.insert(row.id.clone(), time.clone()); }
            if let Some(summary) = &slot.summary { thinking_summaries.insert(row.id.clone(), summary.clone()); }
            if let Some(cost) = slot.cost { costs.insert(row.id.clone(), cost); }
            if let Some(error) = slot.error { assistant_errors.insert(row.id.clone(), error); }
            entries.push(row.clone());
        }
        let has_newer = cursor.end < cursor.total;
        let mut tool_calls = Vec::new();
        let mut ambiguous_tool_calls = BTreeSet::new();
        let mut turn_file_changes = Vec::new();
        if collision {
            // Duplicate call/result IDs have branch-wide ambiguity semantics.
            let raw = self.slots.range(range).map(|(_, slot)| &slot.association);
            (tool_calls, ambiguous_tool_calls) = collect_complete_tool_receipts(raw.clone())
                .map_err(|_| "invalid history tool receipts")?;
            turn_file_changes = crate::turn_file_changes::project_history_turns(raw, &entries, !has_newer);
        } else {
            for start in spans {
                let receipt = if let Some(turn) = self.turns.get(&start) {
                    turn.clone()
                } else {
                    let end = self.slots.range(start + 1..cursor.end).find(|(_, s)| s.user)
                        .map_or(cursor.end, |(&n, _)| n);
                    let slots = self.slots.range(start..end).map(|(_, slot)| slot);
                    let raw = slots.clone().map(|slot| &slot.association);
                    let (calls, ambiguous) = collect_complete_tool_receipts(raw.clone())
                        .map_err(|_| "invalid history tool receipts")?;
                    let closed = self.slots[&start].user && (end < cursor.end || !has_newer);
                    let changes = if closed && raw.clone().any(|v| v["message"]["_pionFileChange"].is_object()) {
                        let rows = slots.filter_map(|s| s.row.as_ref());
                        let mut changes = crate::turn_file_changes::project_history_turn_refs(raw, rows, true);
                        for change in &mut changes { change.closed_by_user = end < cursor.end; }
                        changes
                    } else { Vec::new() };
                    let turn = Arc::new(Associations { end, calls, ambiguous, changes });
                    if closed { Arc::make_mut(&mut self.turns).insert(start, turn.clone()); }
                    turn
                };
                tool_calls.extend_from_slice(&receipt.calls);
                ambiguous_tool_calls.extend(receipt.ambiguous.iter().cloned());
                turn_file_changes.extend_from_slice(&receipt.changes);
            }
        }
        let input_entries = (cursor.end - cursor.start) as usize;
        Ok((ProjectedHistory {
            skipped_entries: input_entries - entries.len(), input_entries, cursor, source_revision: revision,
            window: HistoryWindow { entries, has_newer }, times, thinking_summaries, costs, assistant_errors,
            tool_calls, ambiguous_tool_calls, turn_file_changes, notices: Vec::new(), omitted_suffix_entries: 0,
            user_images: BTreeMap::new(), tool_images: BTreeMap::new(),
        }, positions))
    }
}

#[test]
fn closed_tool_turn_is_shared_across_seams_and_duplicate_ids_stay_ambiguous() {
    let mut cache = Retained::default();
    let cursor = |start, end| HistoryCursor { start, end, total: 6, leaf_id: Some("last".into()) };
    let supply = |cache: &mut Retained, start, raw: &[Value]| {
        let mut page = cache.project(cursor(0, 0), "v".into()).unwrap().0;
        page.cursor = cursor(start, start + raw.len() as u64);
        page.window.entries = raw.iter().filter(|v| v["message"]["role"] == "user").map(|v| Entry {
            id: EntryId::Sdk(v["id"].as_str().unwrap().into()), role: Role::User,
            text: "question".into(), final_body: true, truncated: false }).collect();
        cache.insert(&mut page, raw);
        cache.project(page.cursor, "v".into()).unwrap().0
    };
    let call = |id| json!({"type":"message","id":id,"message":{"role":"assistant",
        "content":[{"type":"toolCall","name":"edit","id":"c",
            "_pionToolInput":{"version":1,"path":"foo","parameters":"替换项 2"}}]}});
    let user = |id| json!({"type":"message","id":id,"message":{"role":"user"}});
    let left = supply(&mut cache, 1, &[user("u"), call("a")]);
    assert_eq!(left.tool_calls[0].result_entry_id, None);
    let joined = supply(&mut cache, 3, &[json!({"type":"message","id":"r","message":{
        "role":"toolResult","toolCallId":"c","isError":false,
        "_pionFileChange":{"version":1,"userEntryId":"u","path":"foo","kind":"edit",
            "additions":1,"deletions":0,"diff":"+line","omittedLines":0}}}), user("next")]);
    assert_eq!(joined.tool_calls[0].result_entry_id.as_deref(), Some("r"));
    assert_eq!(joined.tool_calls[0].path.as_deref(), Some("foo"));
    assert_eq!(joined.tool_calls[0].parameters.as_deref(), Some("替换项 2"));
    assert!(joined.turn_file_changes[0].closed_by_user);
    let closed = cache.turns[&1].clone();
    let older = supply(&mut cache, 0, &[user("prior")]);
    assert!(Arc::ptr_eq(&closed, &cache.turns[&1]));
    assert_eq!(joined.tool_calls, older.tool_calls);
    let duplicate = supply(&mut cache, 5, &[call("last")]);
    assert!(duplicate.tool_calls.is_empty() && duplicate.ambiguous_tool_calls.contains("c"));
    assert!(duplicate.turn_file_changes.is_empty());
}

#[test]
#[ignore = "headless retained-history CPU timing"]
fn retained_extension_cost() {
    const TOTAL: u64 = 12040;
    let cursor = |start, end| HistoryCursor { start, end, total: TOTAL, leaf_id: Some("leaf".into()) };
    let page = |start, end| {
        let mut projected = Retained::default().project(cursor(0, 0), "v".into()).unwrap().0;
        projected.cursor = cursor(start, end);
        let raw: Vec<_> = (start..end).map(|n| {
            let id = format!("entry-{n}");
            let call = format!("call-{}", n / 4);
            let message = match n % 4 {
                0 => json!({"role":"user"}),
                1 => json!({"role":"assistant","content":[{"type":"toolCall","id":call,"name":"read"}]}),
                2 => json!({"role":"toolResult","toolCallId":call,"isError":false}),
                _ => json!({"role":"assistant"}),
            };
            if n % 4 != 2 {
                projected.window.entries.push(Entry { id: EntryId::Sdk(id.clone()), text: "body".repeat(40),
                    role: if n % 4 == 0 { Role::User } else { Role::Assistant }, final_body: true, truncated: false });
            }
            json!({"type":"message","id":id,"message":message})
        }).collect();
        (projected, raw)
    };
    let mut cache = Retained::default();
    let (mut initial, raw) = page(40, TOTAL);
    cache.insert(&mut initial, &raw);
    cache.project(initial.cursor, "v".into()).unwrap();
    let mut micros = Vec::with_capacity(21);
    for _ in 0..21 {
        let (mut next, raw) = page(0, 40);
        let start = std::time::Instant::now();
        let mut work = cache.clone();
        work.insert(&mut next, &raw);
        let joined = work.project(next.cursor, "v".into()).unwrap().0;
        micros.push(start.elapsed().as_micros());
        assert_eq!(joined.tool_calls.len(), 3010);
        assert_eq!(joined.window.entries.len(), 9030);
    }
    micros.sort_unstable();
    eprintln!("retained 12000+40 insert_project_us median={} p95={}", micros[10], micros[19]);
}

impl HistoryBrowser {
    /// Only explicit navigation may reuse a retained destination. Refreshes
    /// and re-selection still need the producer's actual source receipt.
    pub fn retained_destination(&self, action: &HistoryAction) -> Option<u64> {
        if self.complete || self.source_refresh || self.error.is_some() || !self.loaded() { return None; }
        let position = match action {
            HistoryAction::Jump { entry_id } => self.index()?.landmarks.iter()
                .find(|item| item.entry_id == *entry_id)?.entry_index,
            HistoryAction::Latest if self.can_newer() => self.cursor()?.total.checked_sub(1)?,
            _ => return None,
        };
        self.retained.as_ref()?.slots.contains_key(&position).then_some(position)
    }

    pub fn receive_retained(&mut self, ticket: u64, position: u64, anchor: Option<&str>) -> bool {
        if !self.accepts_work(ticket) { return false; }
        let pending = self.pending.take().unwrap();
        let mut cursor = pending.cursor.clone().unwrap();
        cursor.start = position;
        cursor.end = position + 1;
        let result = self.retained.as_mut().unwrap().project(cursor, self.revision.clone().unwrap());
        match result {
            Ok((page, positions)) => self.commit_window(&pending, page, positions, self.retained.clone(), false, anchor),
            Err(error) => { self.finish_failed(&pending, error); false }
        }
    }
}
