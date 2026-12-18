use std::{collections::{BTreeMap, BTreeSet}, path::Path};

use gpui::{Context, SharedString};
use serde_json::Value;

use super::{SidebarView, tree::SessionKey};
use pion_native_dev::conversation_state::ConversationTarget;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Arrival {
    pub(super) generation: u64,
    pub(super) cwd: Option<String>,
    pub(super) session_id: Option<String>,
    // Absent for legacy snapshots: the sole evidence is one unread session.
    first_generation: Option<u64>,
    completion_count: u64,
    history_floor: u64,
    pub(super) preview: Option<SharedString>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct CompletionPrefix {
    generation: u64,
    first_generation: Option<u64>,
    completion_count: u64,
}

impl CompletionPrefix {
    fn extends(self, old: Self) -> bool {
        self.first_generation.is_some() && self.first_generation == old.first_generation
            && self.generation > old.generation && self.completion_count > old.completion_count
            && self.completion_count - old.completion_count <= self.generation - old.generation
    }

    fn covers(self, old: Self) -> bool { self == old || self.extends(old) }
}

/// Capture only the completions observed when the exact session was selected.
pub(crate) struct UnreadReceipt {
    path: String,
    cwd: Option<String>,
    session_id: Option<String>,
    prefix: CompletionPrefix,
}

#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub(crate) struct UnreadSummary {
    pub(super) count: u64,
    pub(super) entries: std::rc::Rc<BTreeMap<String, Arrival>>,
    pub(super) newest_first: std::rc::Rc<[String]>,
}

/// Connection-owned full snapshots. A read subtracts only the completions
/// covered by its acknowledged generation, never a newer arrival at that path.
#[derive(Default)]
pub(crate) struct UnreadSessions {
    arrivals: Option<BTreeMap<String, Arrival>>,
    read_here: BTreeMap<String, CompletionPrefix>,
    summary: Option<UnreadSummary>,
    versioned: bool,
}

fn exact_path(value: &Value) -> Option<String> {
    let path = value.as_str()?;
    (Path::new(path).is_absolute() && !path.contains('\0')).then(|| path.to_owned())
}

fn opaque_id(value: &Value) -> Option<&str> {
    value.as_str().filter(|id| !id.is_empty())
}

fn generation(value: &Value) -> Option<u64> {
    value.as_u64().filter(|g| *g > 0 && *g <= (1 << 53) - 1)
}

pub(super) fn opening_clause(text: &str) -> Option<SharedString> {
    // Keep the original text; the short clause is only a display layout.
    let text = text.trim();
    let mut end = text.len();
    for (i, (offset, c)) in text.char_indices().enumerate() {
        let rest = &text[offset + c.len_utf8()..];
        let separator = matches!(c, '，' | ',' | '。' | '；' | ';' | '！' | '？' | '!' | '?')
            || (c == '.' && rest.starts_with(char::is_whitespace));
        if i >= 12 || (i > 0 && separator && !rest.trim().is_empty()) {
            end = offset;
            break;
        }
    }
    let clause = text[..end].trim_end();
    if clause.is_empty() { return None; }
    Some(if end < text.len() { format!("{clause}…").into() } else { SharedString::from(clause.to_owned()) })
}

impl Arrival {
    fn from_wire(item: &Value) -> Option<Self> {
        let generation = generation(&item["generation"])?;
        let cwd = if item["cwd"].is_null() { None } else { Some(exact_path(&item["cwd"])?) };
        let session_id = if item["sessionId"].is_null() { None } else { Some(opaque_id(&item["sessionId"])?.to_owned()) };
        let (first_generation, completion_count) = match (item.get("firstGeneration"), item.get("completionCount")) {
            (None, None) => (None, 1),
            (Some(first), Some(count)) if cwd.is_some() => {
                let first = first.as_u64().filter(|&first| first > 0 && first <= generation)?;
                let count = count.as_u64().filter(|&count| count > 0 && count - 1 <= generation - first
                    && (count != 1 || first == generation))?;
                (Some(first), count)
            }
            _ => return None,
        };
        // The producer binds this field to the entry's cwd/path/SDK session and
        // generation, and publishes it only for a proven final of this run.
        let preview = if cwd.is_some() && session_id.is_some() && first_generation.is_some() {
            item.get("completionPreview").and_then(|preview| {
                opaque_id(&preview["runId"])?;
                let text = preview["text"].as_str()?.trim();
                (!text.is_empty()).then(|| SharedString::from(text.to_owned()))
            })
        } else { None };
        Some(Self { generation, cwd, session_id, first_generation, completion_count, history_floor: 0, preview })
    }

    fn prefix(&self) -> CompletionPrefix {
        CompletionPrefix { generation: self.generation, first_generation: self.first_generation,
            completion_count: self.completion_count }
    }

    fn accepts_after(&self, old: &Self) -> bool {
        match self.generation.cmp(&old.generation) {
            std::cmp::Ordering::Less => false,
            std::cmp::Ordering::Equal => self == old,
            std::cmp::Ordering::Greater => {
                if let Some(first) = self.first_generation {
                    if Some(first) == old.first_generation {
                        return self.cwd == old.cwd && self.session_id == old.session_id
                            && self.prefix().extends(old.prefix());
                    }
                    first > old.generation
                } else { old.first_generation.is_none() }
            }
        }
    }
}

impl UnreadSessions {
    #[cfg(test)]
    pub fn observe(&mut self, value: &Value) { self.observe_at(value, 0); }

    pub(crate) fn observe_at(&mut self, value: &Value, history_floor: u64) {
        let entries = value.get("entries").and_then(Value::as_array);
        let versioned = entries.is_some();
        if self.versioned && !versioned { return; }
        let Some(items) = entries.or_else(|| value.as_array()) else { return; };
        let mut arrivals = BTreeMap::new();
        let mut generations = BTreeSet::new();
        for item in items {
            let Some(path) = exact_path(if versioned { &item["sessionPath"] } else { item }) else { return; };
            let arrival = if versioned {
                let Some(mut arrival) = Arrival::from_wire(item) else { return; };
                // Repeated full snapshots must not move an earlier arrival past its own refresh.
                arrival.history_floor = self.arrivals.as_ref().and_then(|old| old.get(&path))
                    .filter(|old| old.generation == arrival.generation).map_or(history_floor, |old| old.history_floor);
                if arrivals.contains_key(&path) || !generations.insert(arrival.generation) { return; }
                if self.arrivals.as_ref().and_then(|old| old.get(&path)).is_some_and(|old| !arrival.accepts_after(old)) {
                    return;
                }
                arrival
            } else { Arrival { completion_count: 1, ..Default::default() } };
            arrivals.insert(path, arrival);
        }
        self.read_here.retain(|path, prefix| arrivals.get(path).is_some_and(|entry| entry.prefix().covers(*prefix)));
        self.arrivals = Some(arrivals);
        self.versioned = versioned;
        self.update_summary();
    }

    fn update_summary(&mut self) {
        self.summary = self.arrivals.as_ref().map(|arrivals| {
            let mut count = 0_u64;
            let mut entries = BTreeMap::new();
            for (path, entry) in arrivals {
                let unread = entry.completion_count.saturating_sub(self.read_here.get(path).map_or(0, |r| r.completion_count));
                if unread == 0 { continue; }
                count = count.saturating_add(unread);
                entries.insert(path.clone(), entry.clone());
            }
            let mut paths: Vec<_> = entries.keys().cloned().collect();
            paths.sort_by_key(|path| std::cmp::Reverse(entries[path].generation));
            UnreadSummary { count, entries: std::rc::Rc::new(entries), newest_first: paths.into() }
        });
    }

    pub(crate) fn contains(&self, path: &str) -> bool {
        self.summary.as_ref().is_some_and(|s| s.entries.contains_key(path))
    }

    pub fn summary(&self) -> Option<UnreadSummary> { self.summary.clone() }

    pub(crate) fn receipt_for(&self, cwd: &str, path: &str, id: Option<&str>) -> Option<UnreadReceipt> {
        let entry = self.arrivals.as_ref()?.get(path)?;
        if entry.cwd.as_deref().is_some_and(|known| known != cwd)
            || entry.session_id.as_deref().is_some_and(|known| Some(known) != id)
            || self.read_here.get(path).is_some_and(|r| r.generation == entry.generation) { return None; }
        Some(UnreadReceipt { path: path.into(), cwd: entry.cwd.clone(), session_id: entry.session_id.clone(),
            prefix: entry.prefix() })
    }

    pub(crate) fn read_painted_tail(&mut self, target: &ConversationTarget, root: u64) -> bool {
        let Some(path) = target.session_path.as_deref() else { return false; };
        let Some(entry) = self.summary.as_ref().and_then(|s| s.entries.get(path)) else { return false; };
        if entry.first_generation.is_none() || root <= entry.history_floor { return false; }
        self.receipt_for(&target.cwd, path, target.session_id.as_deref()).is_some_and(|receipt| self.read(receipt))
    }

    pub(crate) fn can_read(&self, receipt: &UnreadReceipt) -> bool {
        self.arrivals.as_ref().and_then(|entries| entries.get(&receipt.path)).is_some_and(|entry| {
            entry.cwd == receipt.cwd && entry.session_id == receipt.session_id
                && entry.prefix().covers(receipt.prefix)
        }) && self.read_here.get(&receipt.path).is_none_or(|read| !read.covers(receipt.prefix))
    }

    pub(crate) fn read(&mut self, receipt: UnreadReceipt) -> bool {
        if !self.can_read(&receipt) { return false; }
        self.read_here.insert(receipt.path, receipt.prefix);
        self.update_summary();
        true
    }
}

impl SidebarView {
    pub(crate) fn set_session_indicators(&mut self, summary: Option<UnreadSummary>,
        running: Option<std::rc::Rc<BTreeSet<String>>>, cx: &mut Context<Self>) {
        if !self.tree.set_running_paths(running) && self.unread == summary { return; }
        self.unread = summary;
        cx.notify();
    }

    pub(super) fn unread_target(&self, path: &str, generation: u64) -> Option<(SessionKey, ConversationTarget)> {
        let entry = self.unread.as_ref()?.entries.get(path).filter(|e| e.generation == generation)?;
        let cwd = entry.cwd.as_deref().or_else(|| self.tree.backend_project())?;
        let key = self.tree.catalog_path_key(cwd, path)?;
        let target = self.tree.catalog_target(&key)?;
        entry.session_id.as_ref().is_none_or(|id| target.session_id.as_ref() == Some(id))
            .then(|| (key, target.clone()))
    }

    pub(super) fn open_completion(&mut self, path: &str, generation: u64) -> bool {
        let Some((key, target)) = self.unread_target(path, generation) else { return false; };
        if !self.request_session_chat(&key) { return false; }
        if let Some(request) = self.shared.borrow_mut().request_chat.as_mut() { request.latest = Some(target); }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn legacy_paths_count_once_and_never_supply_a_preview() {
        let mut unread = UnreadSessions::default();
        unread.observe(&json!(["/data/a", "/data/a", "/data/b"]));
        assert_eq!(unread.summary().unwrap().count, 2);
        assert!(unread.summary().unwrap().entries.values().all(|e| e.preview.is_none()));
        unread.observe(&json!([null]));
        let receipt = unread.receipt_for("/project", "/data/a", None).unwrap();
        assert!(unread.read(receipt));
        unread.observe(&json!(["/data/a", "/data/b"]));
        assert_eq!(unread.summary().unwrap().count, 1);
    }

    #[test]
    fn only_a_tail_requested_after_the_completion_can_read_it() {
        let mut unread = UnreadSessions::default();
        let target = ConversationTarget { cwd: "/p".into(), session_path: Some("/s".into()), session_id: Some("a".into()) };
        let snapshot = |n| json!({"entries":[{"sessionPath":"/s","cwd":"/p","sessionId":"a",
            "generation":n,"firstGeneration":1,"completionCount":n}]});
        unread.observe_at(&snapshot(1), 7);
        unread.observe_at(&snapshot(1), 10);
        assert!(!unread.read_painted_tail(&target, 7));
        assert!(unread.read_painted_tail(&target, 8));
        unread.observe_at(&snapshot(2), 12);
        assert!(!unread.read_painted_tail(&target, 11));
        assert_eq!(unread.summary().unwrap().count, 1);
        assert!(unread.read_painted_tail(&target, 13));
    }

    #[test]
    fn counts_completions_and_keeps_newer_generations_after_read() {
        let mut unread = UnreadSessions::default();
        let snapshot = |generation, count, newer_without_text| json!({"entries": [
            {"sessionPath": "/data/a", "cwd": "/project", "sessionId": "sdk-a", "generation": generation,
                "firstGeneration": 2, "completionCount": count,
                "completionPreview": {"runId": "owned-run", "text": if generation == 3 { "你好，后面还有正文。" } else { "新回复。" }}},
            {"sessionPath": "/data/b", "cwd": "/project", "generation": if newer_without_text { 9 } else { 1 },
                "title": "旧标题不冒充回复"}
        ]});
        unread.observe(&snapshot(3, 2, false));
        assert_eq!(opening_clause("你好，后面还有正文。").as_deref(), Some("你好…"));
        assert_eq!(unread.summary().unwrap().count, 3);
        assert_eq!(unread.summary().unwrap().entries["/data/a"].preview.as_deref(), Some("你好，后面还有正文。"));
        assert!(unread.receipt_for("/other", "/data/a", Some("sdk-a")).is_none());
        assert!(unread.receipt_for("/project", "/data/a", Some("wrong-id")).is_none());
        assert!(unread.receipt_for("/project", "/data/./a", Some("sdk-a")).is_none());
        let selected = unread.receipt_for("/project", "/data/a", Some("sdk-a")).unwrap();
        let duplicate = unread.receipt_for("/project", "/data/a", Some("sdk-a")).unwrap();
        unread.observe(&snapshot(5, 3, false)); // Arrives before the selected history ticket commits.
        assert!(unread.can_read(&selected));
        assert!(unread.read(selected));
        assert!(!unread.read(duplicate));
        assert_eq!(unread.summary().unwrap().count, 2);
        assert_eq!(unread.summary().unwrap().entries["/data/a"].preview.as_deref(), Some("新回复。"));
        unread.observe(&snapshot(5, 3, true));
        let latest = unread.summary();
        assert!(latest.as_ref().unwrap().entries["/data/b"].preview.is_none());
        unread.observe(&snapshot(5, 4, true)); // Same generation with conflicting count is rejected.
        unread.observe(&snapshot(3, 2, false)); // A stale snapshot is rejected too.
        assert_eq!(unread.summary(), latest);
    }

    #[test]
    fn an_old_receipt_cannot_clear_a_replaced_path_or_a_legacy_generation() {
        let mut unread = UnreadSessions::default();
        let snapshot = |id: &str, generation| json!({"entries": [{"sessionPath": "/data/a", "cwd": "/project",
            "sessionId": id, "generation": generation, "firstGeneration": generation, "completionCount": 1}]});
        unread.observe(&snapshot("sdk-a", 1));
        let replaced = unread.receipt_for("/project", "/data/a", Some("sdk-a")).unwrap();
        unread.observe(&snapshot("sdk-b", 2));
        assert!(!unread.read(replaced));
        let removed = unread.receipt_for("/project", "/data/a", Some("sdk-b")).unwrap();
        unread.observe(&json!({"entries": []}));
        assert!(!unread.can_read(&removed));
        unread.observe(&snapshot("sdk-b", 3)); // Same identity, new incarnation after removal.
        assert!(!unread.read(removed));
        assert_eq!(unread.summary().unwrap().count, 1);

        let mut legacy = UnreadSessions::default();
        let snapshot = |generation| json!({"entries": [{"sessionPath": "/data/a", "cwd": "/project",
            "sessionId": "sdk-a", "generation": generation}]});
        legacy.observe(&snapshot(1));
        let selected = legacy.receipt_for("/project", "/data/a", Some("sdk-a")).unwrap();
        legacy.observe(&snapshot(2));
        assert!(!legacy.read(selected));
        assert_eq!(legacy.summary().unwrap().count, 1);
    }
}
