//! Normalized display state, not an SDK parser, execution queue, or authorization owner.
use std::{collections::{BTreeMap, BTreeSet}, sync::Arc};

// Frozen display data can cross a history worker handoff cheaply. Mutations
// own their data or copy on the thread that performs the mutation.
#[doc(hidden)]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Frozen<T>(Arc<T>);
impl<T> From<T> for Frozen<T> { fn from(value: T) -> Self { Self(Arc::new(value)) } }
impl<T: Clone> Frozen<T> {
    pub fn into_inner(self) -> T { Arc::unwrap_or_clone(self.0) }
}
impl<T> std::ops::Deref for Frozen<T> {
    type Target = T;
    fn deref(&self) -> &T { &self.0 }
}
impl<T: Clone> std::ops::DerefMut for Frozen<T> {
    fn deref_mut(&mut self) -> &mut T { Arc::make_mut(&mut self.0) }
}
impl<'a, T> IntoIterator for &'a Frozen<T> where &'a T: IntoIterator {
    type Item = <&'a T as IntoIterator>::Item;
    type IntoIter = <&'a T as IntoIterator>::IntoIter;
    fn into_iter(self) -> Self::IntoIter { (&*self.0).into_iter() }
}
use crate::conversation_time::MessageTime;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatScope {
    pub connection: u64, pub selection: u64, pub backend: u64, pub branch: u64,
    pub cwd: String, pub session_path: String,
}
impl ChatScope {
    fn valid(&self) -> bool {
        self.connection > 0 && self.selection > 0 && self.backend > 0 && self.branch > 0
            && [&self.cwd, &self.session_path].iter().all(|s| !s.is_empty() && !s.contains('\0'))
    }
    fn same_session(&self, other: &Self) -> bool { self.cwd == other.cwd && self.session_path == other.session_path }
}
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum EntryId { Sdk(String), Live(String), Synthetic(String) }
impl EntryId {
    fn valid(&self) -> bool {
        let text = match self { Self::Sdk(s) | Self::Live(s) | Self::Synthetic(s) => s };
        !text.is_empty()
            && (!matches!(self, Self::Synthetic(_)) || text.starts_with("synthetic:"))
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role { User, Assistant, Thinking, Tool, System, Compaction }
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub id: EntryId, pub role: Role, pub text: String, pub final_body: bool,
    /// Explicit backend projection clipping, distinct from an ongoing token stream.
    pub truncated: bool,
}
impl Entry {
    fn valid(&self) -> bool { self.id.valid() }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ThinkingSummarySource { OpenAiResponses, CodexResponses, Provider(String) }

impl ThinkingSummarySource {
    pub fn label(self) -> &'static str {
        match self {
            Self::OpenAiResponses => "OpenAI",
            Self::CodexResponses => "OpenAI Codex",
            Self::Provider(_) => "提供商",
        }
    }
}

/// An explicitly user-visible summary from a terminal provider item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThinkingSummary {
    pub source: ThinkingSummarySource,
    pub text: String,
    pub partial: bool,
}
impl ThinkingSummary {
    pub(crate) const FIELD: &'static str = "_pionThinkingSummary";

    pub(crate) fn from_message(message: &serde_json::Value) -> Option<Self> {
        if message["role"].as_str() != Some("assistant") { return None; }
        let receipt = message.get(Self::FIELD)?;
        let source = match receipt["source"].as_str()? {
            "openai-responses" => ThinkingSummarySource::OpenAiResponses,
            "openai-codex-responses" => ThinkingSummarySource::CodexResponses,
            source => ThinkingSummarySource::Provider(source.to_owned()),
        };
        let text = receipt["text"].as_str()?;
        let partial = receipt["partial"].as_bool()?;
        Some(Self { source, text: text.to_owned(), partial })
    }

    /// Merge only after the caller verifies exact assistant identity. `preferred`
    /// is the more recent/live observation, `fallback` may fill a verified gap.
    #[doc(hidden)]
    pub fn merge_verified(preferred: Option<&Self>, fallback: Option<&Self>) -> Option<Self> {
        let Some(next) = preferred else { return fallback.cloned(); };
        let Some(old) = fallback else { return Some(next.clone()); };
        // A clipped receipt can reuse a compatible fuller observation of the
        // same terminal item. Complete (even empty) receipts always win.
        if next.partial && old.source == next.source && old.text.starts_with(next.text.as_str())
            && (old.text.len() > next.text.len() || !old.partial) {
            return Some(old.clone());
        }
        Some(next.clone())
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryTicket { scope: ChatScope, token: u64, live_revision: u64 }
impl HistoryTicket {
    pub fn token(&self) -> u64 { self.token }
    pub fn scope(&self) -> &ChatScope { &self.scope }
}
#[derive(Clone, Debug)]
pub struct HistoryWindow { pub entries: Vec<Entry>, pub has_newer: bool }
#[derive(Clone, Debug, PartialEq)]
pub struct ReadAnchor { pub entry: EntryId, pub offset: f32 }
#[derive(Clone, Debug, PartialEq)]
pub struct RestoreTicket { scope: ChatScope, gesture: u64, token: u64, anchor: ReadAnchor }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryError { ReadFailed, InvalidSnapshot }

/// Display-only USD estimate from the actual assistant message usage.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MessageCost(pub f64);
impl MessageCost {
    pub fn from_message(message: &serde_json::Value) -> Option<Self> {
        if message["role"].as_str() != Some("assistant") || message.get("parentToolCallId").is_some_and(|v| !v.is_null()) { return None; }
        let total = message.get("usage")?.get("cost")?.get("total")?.as_f64()?;
        (total.is_finite() && total >= 0.).then_some(Self(if total == 0. { 0. } else { total }))
    }
}

#[derive(Clone)]
pub struct ChatState {
    scope: ChatScope, entries: Frozen<Vec<Entry>>, draft: String, render_keys: Frozen<BTreeMap<EntryId, u64>>,
    times: Frozen<BTreeMap<EntryId, MessageTime>>,
    costs: Frozen<BTreeMap<EntryId, MessageCost>>,
    thinking_summaries: Frozen<BTreeMap<EntryId, ThinkingSummary>>,
    assistant_errors: Frozen<BTreeMap<EntryId, &'static str>>,
    // Local display counters; none of these are SDK entry IDs, clocks or revisions.
    serial: u64, live_revision: u64, live_versions: BTreeMap<EntryId, (u64, u64)>,
    pending: BTreeMap<u64, HistoryTicket>, latest_history: Option<HistoryTicket>,
    history_loaded: bool, history_error: Option<HistoryError>, has_newer: bool,
    /// Accepted window whose rows and metadata are still solely disk-owned.
    stable_window: Option<u64>,
    anchor: Option<ReadAnchor>, follow: bool, gesture: u64, restore: Option<RestoreTicket>,
}
impl ChatState {
    pub fn new(scope: ChatScope) -> Result<Self, &'static str> {
        if !scope.valid() { return Err("invalid display scope"); }
        Ok(Self { scope, entries: Frozen::default(), draft: String::new(), render_keys: Frozen::default(), times: Frozen::default(), costs: Frozen::default(), thinking_summaries: Frozen::default(), assistant_errors: Frozen::default(), serial: 0, live_revision: 0,
            live_versions: BTreeMap::new(), pending: BTreeMap::new(), latest_history: None,
            history_loaded: false, history_error: None, has_newer: false, stable_window: None,
            anchor: None, follow: false, gesture: 0, restore: None })
    }
    fn serial(&mut self) -> Result<u64, &'static str> {
        self.serial = self.serial.checked_add(1).ok_or("display serial exhausted")?; Ok(self.serial)
    }
    pub fn scope(&self) -> &ChatScope { &self.scope }
    pub fn entries(&self) -> &[Entry] { &self.entries }
    pub fn render_key(&self, id: &EntryId) -> Option<u64> { self.render_keys.get(id).copied() }
    pub fn message_time(&self, id: &EntryId) -> Option<&MessageTime> { self.times.get(id) }
    pub fn assistant_error(&self, id: &EntryId) -> Option<&'static str> { self.assistant_errors.get(id).copied() }
    pub(crate) fn set_assistant_error(&mut self, id: &EntryId, detail: Option<&'static str>) {
        self.stable_window = None;
        self.assistant_errors.remove(id);
        if let Some(detail) = detail.filter(|_| self.entries.iter().any(|row| &row.id == id && row.role == Role::Assistant && row.final_body)) {
            self.assistant_errors.insert(id.clone(), detail);
        }
    }
    pub(crate) fn replace_history_errors(&mut self, mut errors: BTreeMap<EntryId, &'static str>) {
        for (id, detail) in &self.assistant_errors {
            if self.live_versions.contains_key(id) { errors.insert(id.clone(), *detail); }
        }
        self.assistant_errors = errors.into();
    }
    pub fn message_cost(&self, id: &EntryId) -> Option<MessageCost> { self.costs.get(id).copied() }
    pub(crate) fn apply_cost(&mut self, scope: &ChatScope, id: &EntryId, cost: MessageCost) {
        if scope != &self.scope || !self.entries.iter().any(|row| &row.id == id && row.role == Role::Assistant) { return; }
        self.stable_window = None;
        self.costs.insert(id.clone(), cost);
    }
    pub(crate) fn apply_history_costs(&mut self, costs: BTreeMap<EntryId, MessageCost>, source_changed: bool) {
        if source_changed { self.costs.retain(|id, _| self.live_versions.contains_key(id)); }
        for (id, cost) in costs {
            if !self.live_versions.contains_key(&id) || !self.costs.contains_key(&id) { self.costs.insert(id, cost); }
        }
    }
    pub fn thinking_summary(&self, id: &EntryId) -> Option<&ThinkingSummary> { self.thinking_summaries.get(id) }
    pub(crate) fn apply_thinking_summary(&mut self, scope: &ChatScope, id: &EntryId, summary: ThinkingSummary) {
        if scope != &self.scope || !self.entries.iter().any(|entry| &entry.id == id && entry.role == Role::Assistant) { return; }
        self.stable_window = None;
        if let Some(merged) = ThinkingSummary::merge_verified(Some(&summary), self.thinking_summaries.get(id)) {
            self.thinking_summaries.insert(id.clone(), merged);
        }
    }
    /// Footer belongs to the final loaded item of an opened user turn. A page
    /// ending mid-history and a fragment without its user opener defer the footer.
    pub fn turn_time(&self, id: &EntryId) -> Option<&crate::conversation_time::TurnTiming> {
        let index = self.entries.iter().position(|entry| &entry.id == id)?;
        if self.entries.get(index + 1).is_some_and(|entry| entry.role != Role::User)
            || (index + 1 == self.entries.len() && self.has_newer) { return None; }
        let user = self.entries[..=index].iter().rev().find(|entry| entry.role == Role::User)?;
        self.times.get(&user.id)?.turn.as_ref()?.as_ref()
    }
    pub fn apply_time(&mut self, scope: &ChatScope, id: &EntryId, time: MessageTime) -> bool {
        if scope != &self.scope || !self.entries.iter().any(|entry| &entry.id == id && entry.role == Role::User) { return false; }
        self.stable_window = None;
        self.times.entry(id.clone()).or_default().merge(time); true
    }
    /// Parent uses this in place of finish_history after a verified projection.
    /// The ordinary body admission owns all scope/ticket/actual-response checks.
    pub fn finish_history_with_times(&mut self, ticket: &HistoryTicket, window: HistoryWindow,
        times: BTreeMap<EntryId, MessageTime>) -> Result<bool, &'static str> {
        if !self.finish_history(ticket, Ok(window))? { return Ok(false); }
        let users: BTreeSet<_> = self.entries.iter().filter(|entry| entry.role == Role::User)
            .map(|entry| &entry.id).collect();
        for (id, time) in times {
            if users.contains(&id) { self.times.entry(id).or_default().merge(time); }
        }
        Ok(true)
    }
    pub(crate) fn apply_history_summaries(&mut self, summaries: BTreeMap<EntryId, ThinkingSummary>, source_changed: bool) {
        if source_changed { self.thinking_summaries.retain(|id, _| self.live_versions.contains_key(id)); }
        for (id, disk) in summaries {
            let old = self.thinking_summaries.get(&id);
            let merged = if self.live_versions.contains_key(&id) {
                ThinkingSummary::merge_verified(old, Some(&disk))
            } else {
                ThinkingSummary::merge_verified(Some(&disk), old)
            };
            if let Some(merged) = merged { self.thinking_summaries.insert(id, merged); }
        }
    }
    pub fn draft(&self) -> &str { &self.draft }
    pub fn set_draft(&mut self, value: String) { self.draft = value; }
    pub fn history_error(&self) -> Option<HistoryError> { self.history_error }
    pub fn history_loaded(&self) -> bool { self.history_loaded }
    pub fn pending_history(&self) -> usize { self.pending.len() }
    pub fn follows_end(&self) -> bool { self.follow && !self.has_newer }
    pub fn apply_live_batch(&mut self, scope: &ChatScope, batch: Vec<(u64, Entry)>) -> Result<(), &'static str> {
        if scope != &self.scope { return Err("stale display batch"); }
        // This transaction copies display data only; it owns no execution or billing state.
        let mut staged = self.clone();
        for (revision, entry) in batch {
            if !staged.apply_live(scope, revision, entry)? { return Err("stale display batch"); }
        }
        *self = staged;
        Ok(())
    }

    /// Retire old selection tickets even for A→B→A. Actual pending reads stay registered.
    pub fn rebind(&mut self, next: ChatScope) -> Result<(), &'static str> {
        if !next.valid() || !self.scope.same_session(&next) { return Err("different session needs its own display state"); }
        if next == self.scope { return Ok(()); }
        if next.selection <= self.scope.selection { return Err("selection epoch must advance"); }
        let backend_changed = next.connection != self.scope.connection || next.backend != self.scope.backend || next.branch != self.scope.branch;
        let gesture = self.gesture.checked_add(1).ok_or("gesture exhausted")?;
        self.scope = next; self.latest_history = None; self.stable_window = None; self.restore = None; self.follow = false;
        self.gesture = gesture;
        // A fresh projection has its own producer counter. Retain body authority
        // and local history ordering while retiring the previous producer floor.
        for (revision, _) in self.live_versions.values_mut() { *revision = 0; }
        if backend_changed {
            // Retain the old display, not its live authority or history-success receipt.
            self.live_versions.clear(); self.history_loaded = false;
            // Branch/backend changes retire old display evidence as well.
            self.times = Frozen::default();
            self.thinking_summaries = Frozen::default();
            self.costs = Frozen::default();
            self.assistant_errors = Frozen::default();
        }
        Ok(())
    }
    pub fn begin_history(&mut self) -> Result<HistoryTicket, &'static str> {
        let ticket = HistoryTicket { scope: self.scope.clone(), token: self.serial()?, live_revision: self.live_revision };
        self.pending.insert(ticket.token, ticket.clone()); self.latest_history = Some(ticket.clone());
        Ok(ticket)
    }
    fn take_history_receipt(&mut self, ticket: &HistoryTicket) -> Result<bool, &'static str> {
        if self.pending.get(&ticket.token) != Some(ticket) { return Err("unknown history receipt"); }
        self.pending.remove(&ticket.token);
        Ok(ticket.scope == self.scope && self.latest_history.as_ref() == Some(ticket))
    }
    fn history_committed(&mut self, ticket: &HistoryTicket, has_newer: bool) {
        self.has_newer = has_newer;
        if self.has_newer { self.follow = false; }
        self.history_loaded = true; self.history_error = None;
        self.stable_window = self.live_versions.is_empty().then_some(ticket.token);
    }
    /// A changed display must run the ordinary disk/live merge, even for the
    /// same source revision and row count. Reading gestures leave this intact.
    pub(crate) fn can_reuse_history(&self, accepted: u64) -> bool {
        self.stable_window == Some(accepted) && self.history_loaded && !self.has_newer
    }
    pub(crate) fn finish_reused_history(&mut self, ticket: &HistoryTicket, accepted: u64) -> Result<bool, &'static str> {
        if !self.can_reuse_history(accepted) { return Err("history window changed"); }
        self.confirm_history_window(ticket)
    }
    /// The browser confirmed this disk window on the current SDK branch.
    pub(crate) fn confirm_history_window(&mut self, ticket: &HistoryTicket) -> Result<bool, &'static str> {
        if !self.take_history_receipt(ticket)? { return Ok(false); }
        self.history_committed(ticket, self.has_newer);
        Ok(true)
    }
    /// Called on an actual response, never merely on timeout/cancel/selection retirement.
    pub fn finish_history(&mut self, ticket: &HistoryTicket, result: Result<HistoryWindow, HistoryError>) -> Result<bool, &'static str> {
        if !self.take_history_receipt(ticket)? { return Ok(false); }
        let window = match result {
            Err(error) => { self.history_error = Some(error); return Ok(false); }
            Ok(window) => window,
        };
        let mut ids = BTreeSet::new();
        for entry in &window.entries {
            if !entry.valid() || !ids.insert(entry.id.clone()) {
                self.history_error = Some(HistoryError::InvalidSnapshot); return Err("invalid history window");
            }
        }
        // Index once: history overlap validation and merging share exact identities.
        let existing: BTreeMap<_, _> = self.entries.iter().map(|entry| (&entry.id, entry)).collect();
        // Validate the complete window before mutating any displayed entry.
        for incoming in &window.entries {
            if let Some(old) = existing.get(&incoming.id) {
                if old.role != incoming.role { self.history_error = Some(HistoryError::InvalidSnapshot); return Err("entry role conflict"); }
            }
        }
        let mut merged = Vec::with_capacity(window.entries.len() + self.entries.len());
        for mut incoming in window.entries {
            let newer_live = self.live_versions.get(&incoming.id).is_some_and(|(_, local)| *local > ticket.live_revision);
            let old = existing.get(&incoming.id).copied();
            if let Some(old) = old.filter(|old| incoming.truncated && old.text.len() >= incoming.text.len()) {
                incoming.text = old.text.clone(); incoming.truncated = old.truncated;
                incoming.final_body |= old.final_body;
            }
            // Starting a read carries no receipt that prior live output was persisted.
            // Keep its authority (including an empty final), while allowing a complete
            // history body to fill an explicitly clipped live projection.
            let preserve_live = self.live_versions.contains_key(&incoming.id)
                && old.is_some_and(|old| !old.truncated || incoming.truncated || (old.final_body && !incoming.final_body));
            merged.push(if newer_live || preserve_live { old.cloned().unwrap_or(incoming) } else { incoming });
        }
        // Retained live rows stay before their next shared anchor. Check source
        // ordering first; conflicting anchors offer no safe ordering receipt.
        let positions: BTreeMap<_, _> = merged.iter().enumerate().map(|(index, entry)| (&entry.id, index)).collect();
        let mut previous = None;
        for old in &self.entries {
            if let Some(&index) = positions.get(&old.id) {
                if previous.is_some_and(|previous| previous >= index) {
                    self.history_error = Some(HistoryError::InvalidSnapshot); return Err("history anchor order conflict");
                }
                previous = Some(index);
            }
        }
        let mut retained = vec![Vec::new(); merged.len() + 1];
        let mut next = merged.len();
        for old in self.entries.iter().rev() {
            if let Some(&index) = positions.get(&old.id) { next = index; }
            else if self.live_versions.contains_key(&old.id) || matches!(old.id, EntryId::Live(_)) {
                retained[next].push(old.clone());
            }
        }
        let mut ordered = Vec::with_capacity(merged.len() + self.entries.len());
        for (index, entry) in merged.into_iter().enumerate() {
            ordered.extend(retained[index].drain(..).rev()); ordered.push(entry);
        }
        ordered.extend(retained.last_mut().unwrap().drain(..).rev());
        let merged = ordered;
        let mut serial = self.serial;
        let mut render_keys = BTreeMap::new();
        for entry in &merged {
            let key = match self.render_keys.get(&entry.id) {
                Some(key) => *key,
                None => { serial = serial.checked_add(1).ok_or("display serial exhausted")?; serial },
            };
            render_keys.insert(entry.id.clone(), key);
        }
        self.live_versions.retain(|id, _| render_keys.contains_key(id));
        self.times.retain(|id, _| render_keys.contains_key(id));
        self.costs.retain(|id, _| render_keys.contains_key(id));
        self.thinking_summaries.retain(|id, _| render_keys.contains_key(id));
        self.assistant_errors.retain(|id, _| render_keys.contains_key(id));
        self.render_keys = render_keys.into(); self.serial = serial;
        self.entries = merged.into();
        self.history_committed(ticket, window.has_newer);
        Ok(true)
    }
    /// Revision is producer display ordering, not a fabricated SDK timestamp.
    pub fn apply_live(&mut self, scope: &ChatScope, revision: u64, mut entry: Entry) -> Result<bool, &'static str> {
        if scope != &self.scope { return Ok(false); }
        if revision == 0 || !entry.valid() { return Err("invalid live entry"); }
        if self.live_versions.get(&entry.id).is_some_and(|(previous, _)| *previous >= revision) { return Ok(false); }
        if let Some(old) = self.entries.iter().find(|old| old.id == entry.id) {
            if old.role != entry.role { return Err("entry role conflict"); }
            if old.final_body && !entry.final_body { return Ok(false); }
            if entry.truncated && old.text.len() >= entry.text.len() {
                entry.text = old.text.clone();
                // A retained streaming draft still lacks the clipped final's
                // completion evidence. Keep it eligible for complete history.
                entry.truncated = old.truncated || !old.final_body;
            }
        }
        let existing = self.entries.iter().find(|old| old.id == entry.id);
        let local = self.live_revision.checked_add(1).ok_or("display revision exhausted")?;
        let render_key = if existing.is_none() { Some(self.serial.checked_add(1).ok_or("display serial exhausted")?) } else { None };
        if let Some(key) = render_key { self.serial = key; self.render_keys.insert(entry.id.clone(), key); }
        self.stable_window = None;
        self.live_revision = local;
        self.live_versions.insert(entry.id.clone(), (revision, self.live_revision));
        if let Some(old) = self.entries.iter_mut().find(|old| old.id == entry.id) { *old = entry; }
        else { self.entries.push(entry); }
        Ok(true)
    }
    /// Only a source-verified explicit receipt may call this; text/time matching is absent.
    pub fn bind_live(&mut self, scope: &ChatScope, live: &EntryId, sdk: EntryId) -> Result<bool, &'static str> {
        if scope != &self.scope { return Ok(false); }
        if !matches!(live, EntryId::Live(_)) || !matches!(sdk, EntryId::Sdk(_)) || !sdk.valid() { return Err("invalid binding receipt"); }
        let key = self.render_keys.get(live).copied().ok_or("missing live render identity")?;
        let local = self.live_revision.checked_add(1).ok_or("display revision exhausted")?;
        let mut entry = self.entries.iter().find(|entry| &entry.id == live).cloned().ok_or("missing live identity")?;
        if let Some(history) = self.entries.iter().find(|entry| entry.id == sdk) {
            // The explicit SDK append receipt establishes identity. Merge the
            // pair atomically at the persisted position, retaining the live key
            // and its authoritative final (including empty text).
            if history.role != entry.role { return Err("binding role conflict"); }
            if entry.truncated && history.text.len() >= entry.text.len() {
                entry.text.clone_from(&history.text); entry.truncated = history.truncated;
            }
        }
        let cost = self.costs.remove(live).or_else(|| self.costs.get(&sdk).copied());
        if let Some(cost) = cost { self.costs.insert(sdk.clone(), cost); }
        let summary = ThinkingSummary::merge_verified(self.thinking_summaries.get(live), self.thinking_summaries.get(&sdk));
        self.thinking_summaries.remove(live);
        if let Some(detail) = self.assistant_errors.remove(live) { self.assistant_errors.insert(sdk.clone(), detail); }
        if let Some(summary) = summary { self.thinking_summaries.insert(sdk.clone(), summary); }
        if let Some(history_time) = self.times.remove(&sdk) { self.times.entry(live.clone()).or_default().merge(history_time); }
        if let Some(time) = self.times.remove(live) { self.times.insert(sdk.clone(), time); }
        entry.id = sdk.clone();
        let position = self.entries.iter().position(|entry| entry.id == sdk)
            .or_else(|| self.entries.iter().position(|entry| &entry.id == live)).unwrap();
        self.entries[position] = entry;
        self.entries.retain(|entry| &entry.id != live);
        self.render_keys.remove(live); self.render_keys.insert(sdk.clone(), key);
        self.stable_window = None;
        self.live_revision = local;
        if let Some((revision, _)) = self.live_versions.remove(live) { self.live_versions.insert(sdk.clone(), (revision, local)); }
        else { self.live_versions.insert(sdk.clone(), (1, local)); }
        if let Some(anchor) = self.anchor.as_mut().filter(|anchor| &anchor.entry == live) { anchor.entry = sdk; }
        self.restore = None;
        Ok(true)
    }
    pub fn user_reading(&mut self, anchor: Option<ReadAnchor>, actually_at_end: bool) -> Result<(), &'static str> {
        if anchor.as_ref().is_some_and(|a| !a.offset.is_finite() || !a.entry.valid()) { return Err("invalid reading anchor"); }
        let gesture = self.gesture.checked_add(1).ok_or("gesture exhausted")?;
        self.anchor = anchor; self.gesture = gesture; self.restore = None;
        self.follow = actually_at_end && !self.has_newer;
        Ok(())
    }
    pub fn retire_reading(&mut self) -> Result<(), &'static str> {
        self.restore = None; self.follow = false;
        self.gesture = self.gesture.checked_add(1).ok_or("gesture exhausted")?;
        Ok(())
    }
    pub fn begin_restore(&mut self) -> Result<Option<RestoreTicket>, &'static str> {
        if !self.history_loaded { return Ok(None); }
        let Some(anchor) = self.anchor.clone() else { return Ok(None); };
        let ticket = RestoreTicket { scope: self.scope.clone(), gesture: self.gesture, token: self.serial()?, anchor };
        self.restore = Some(ticket.clone()); Ok(Some(ticket))
    }
    pub fn restore_target(&self, ticket: &RestoreTicket) -> Option<&ReadAnchor> {
        if self.restore.as_ref() != Some(ticket) || ticket.scope != self.scope || ticket.gesture != self.gesture
            || !self.entries.iter().any(|entry| entry.id == ticket.anchor.entry) { return None; }
        self.restore.as_ref().map(|restore| &restore.anchor)
    }
    pub fn finish_restore(&mut self, ticket: &RestoreTicket) -> bool {
        if self.restore_target(ticket).is_none() { return false; }
        self.restore = None; true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn scope(selection: u64) -> ChatScope { ChatScope { connection:1,selection,backend:1,branch:1,cwd:"/fixture".into(),session_path:"/fixture/a.jsonl".into() } }
    fn entry(id: &str, text: &str, final_body: bool) -> Entry { Entry {id:EntryId::Sdk(id.into()),role:Role::Assistant,text:text.into(),final_body,truncated:false} }
    #[test]
    fn public_summary_preserves_host_source_and_full_text_with_extra_metadata() {
        let text = "公开摘要\u{0000}".repeat(2048);
        let raw = serde_json::json!({"role":"assistant", "_pionThinkingSummary": {
            "source":"future-provider", "text":text, "partial":false, "detail":true
        }});
        let summary = ThinkingSummary::from_message(&raw).unwrap();
        assert_eq!(summary.source, ThinkingSummarySource::Provider("future-provider".into()));
        assert_eq!(summary.text, text);
        assert!(!summary.partial);
        let mut user = raw;
        user["role"] = serde_json::json!("user");
        assert!(ThinkingSummary::from_message(&user).is_none());
    }
    #[test]
    fn cost_metadata_uses_real_identity_and_preserves_live_over_old_history() {
        let raw = |total| serde_json::json!({"role":"assistant","usage":{"cost":{"total":total}}});
        assert_eq!(MessageCost::from_message(&raw(0.)), Some(MessageCost(0.)));
        assert!(MessageCost::from_message(&raw(-1.)).is_none());
        assert!(MessageCost::from_message(&serde_json::json!({"role":"user","usage":{"cost":{"total":1}}})).is_none());
        let mut state = ChatState::new(scope(1)).unwrap();
        let mut live = entry("unused", "same body", true); live.id = EntryId::Live("assistant".into());
        state.apply_live(&scope(1), 1, live.clone()).unwrap();
        let key = state.render_key(&live.id);
        state.apply_cost(&scope(2), &live.id, MessageCost(9.));
        assert!(state.message_cost(&live.id).is_none());
        state.apply_cost(&scope(1), &live.id, MessageCost(0.25));
        let sdk = EntryId::Sdk("actual-entry".into());
        assert_eq!(state.bind_live(&scope(1), &live.id, sdk.clone()), Ok(true));
        assert_eq!(state.message_cost(&sdk), Some(MessageCost(0.25)));
        assert_eq!(state.render_key(&sdk), key);
        state.apply_history_costs(BTreeMap::from([(sdk.clone(), MessageCost(0.))]), true);
        assert_eq!(state.message_cost(&sdk), Some(MessageCost(0.25)));
        assert!(state.message_cost(&live.id).is_none());
    }
    #[test]
    fn timing_merge_preserves_keys_reading_and_defers_fragment_footer() {
        let mut state = ChatState::new(scope(1)).unwrap();
        let mut user = entry("u", "hello", true); user.role = Role::User;
        let ticket = state.begin_history().unwrap();
        let time = MessageTime::from_message(&serde_json::json!({"timestamp":1000,"_pionTurnTiming":{
            "startedAt":1000,"finishedAt":3000,"durationMs":2000,"outcome":"completed"}}));
        state.finish_history_with_times(&ticket, HistoryWindow { entries: vec![user.clone(), entry("a", "answer", true)], has_newer: true },
            BTreeMap::from([(user.id.clone(), time.clone())])).unwrap();
        let id = EntryId::Sdk("a".into()); let key = state.render_key(&id);
        state.user_reading(Some(ReadAnchor { entry: id.clone(), offset: 17. }), false).unwrap();
        assert!(state.turn_time(&id).is_none());
        let ticket = state.begin_history().unwrap();
        state.finish_history_with_times(&ticket, HistoryWindow { entries: vec![user.clone(), entry("a", "answer", true)], has_newer: false },
            BTreeMap::from([(user.id.clone(), MessageTime::default())])).unwrap();
        assert_eq!(state.turn_time(&id).unwrap().finished_at, 3000.);
        assert_eq!(state.render_key(&id), key); assert!(!state.follows_end());
        assert_eq!(state.anchor.as_ref().unwrap().offset, 17.);
        state.apply_time(&scope(1), &user.id, MessageTime::with_turn(Some(1000.), None));
        state.apply_time(&scope(1), &user.id, time);
        assert!(state.turn_time(&id).is_none());
        assert!(state.message_time(&id).is_none());
    }
    #[test]
    fn full_history_and_live_growth_keep_all_rows_beyond_old_collection_caps() {
        let mut state = ChatState::new(scope(1)).unwrap();
        let ticket = state.begin_history().unwrap();
        let body = "x".repeat(1024);
        let rows = (0..2200).map(|n| entry(&format!("row-{n}"), &body, true)).collect();
        assert_eq!(state.finish_history(&ticket, Ok(HistoryWindow { entries: rows, has_newer: false })), Ok(true));
        assert!(state.apply_live(&scope(1), 1, entry("new-live", &body, true)).unwrap());
        assert_eq!(state.entries().len(), 2201);
        assert_eq!(state.entries()[0].text.len(), 1024);
    }
    #[test]
    fn old_history_preserves_live_and_empty_final_is_authoritative() {
        let mut state=ChatState::new(scope(1)).unwrap(); let ticket=state.begin_history().unwrap();
        state.apply_live(&scope(1),1,entry("a","stream",false)).unwrap();
        state.finish_history(&ticket,Ok(HistoryWindow {entries:vec![entry("a","old",false)],has_newer:false})).unwrap();
        assert_eq!(state.entries()[0].text,"stream");
        state.apply_live(&scope(1),2,entry("a","",true)).unwrap();
        assert_eq!(state.entries()[0].text,""); assert!(state.entries()[0].final_body);
        assert!(!state.apply_live(&scope(1),3,entry("a","late",false)).unwrap());
    }
    #[test]
    fn clipped_projection_preserves_full_body_and_batch_is_atomic() {
        let mut state=ChatState::new(scope(1)).unwrap(); state.apply_live(&scope(1),1,entry("a","full",false)).unwrap();
        let mut clipped=entry("a","",true); clipped.truncated=true;
        state.apply_live(&scope(1),2,clipped).unwrap(); assert_eq!(state.entries()[0].text,"full");
        let mut invalid=entry("b","new",true); invalid.id=EntryId::Sdk(String::new());
        assert!(state.apply_live_batch(&scope(1),vec![(3,entry("c","candidate",true)),(4,invalid)]).is_err());
        assert_eq!(state.entries().len(),1);
    }
    #[test]
    fn stale_selection_and_failed_or_invalid_history_preserve_display() {
        let mut state=ChatState::new(scope(1)).unwrap(); state.apply_live(&scope(1),1,entry("a","kept",true)).unwrap();
        let old=state.begin_history().unwrap(); state.rebind(scope(3)).unwrap();
        assert_eq!(state.pending_history(),1);
        assert!(!state.finish_history(&old,Ok(HistoryWindow {entries:vec![],has_newer:false})).unwrap());
        let failed=state.begin_history().unwrap(); state.finish_history(&failed,Err(HistoryError::ReadFailed)).unwrap();
        assert_eq!(state.entries()[0].text,"kept");
        let invalid=state.begin_history().unwrap();
        assert!(state.finish_history(&invalid,Ok(HistoryWindow {entries:vec![entry("b","x",true),entry("b","y",true)],has_newer:false})).is_err());
        assert_eq!(state.entries()[0].text,"kept");
    }
    #[test]
    fn equal_text_keeps_identity_until_explicit_binding_atomically_merges_target() {
        let mut state=ChatState::new(scope(1)).unwrap();
        state.apply_live(&scope(1),1,entry("a","same",true)).unwrap(); state.apply_live(&scope(1),2,entry("b","same",true)).unwrap();
        let mut live=entry("unused","same",false); live.id=EntryId::Live("actual-live-token".into());
        state.apply_live(&scope(1),3,live.clone()).unwrap(); assert_eq!(state.entries().len(),3);
        let key = state.render_key(&live.id);
        state.bind_live(&scope(1),&live.id,EntryId::Sdk("a".into())).unwrap();
        assert_eq!(state.entries().len(),2);
        assert_eq!(state.render_key(&EntryId::Sdk("a".into())),key);
        assert_eq!(state.entries()[1].id,EntryId::Sdk("b".into()));
        state.apply_live(&scope(1),4,entry("a","",true)).unwrap();
        let read = state.begin_history().unwrap();
        state.finish_history(&read,Ok(HistoryWindow {entries:vec![entry("a","stale",true)],has_newer:false})).unwrap();
        assert_eq!(state.entries()[0].text,"");
        assert_eq!(state.render_key(&EntryId::Sdk("a".into())),key);
    }
    #[test]
    fn conflicting_binding_preserves_both_identities_and_keys() {
        let mut state = ChatState::new(scope(1)).unwrap();
        state.apply_live(&scope(1),1,entry("a","history",true)).unwrap();
        let mut live = entry("unused","live",true);
        live.id = EntryId::Live("receipt-live".into()); live.role = Role::User;
        state.apply_live(&scope(1),2,live.clone()).unwrap();
        let entries = state.entries().to_vec(); let keys = state.render_keys.clone();
        assert!(state.bind_live(&scope(1),&live.id,EntryId::Sdk("a".into())).is_err());
        assert_eq!(state.entries(),entries.as_slice()); assert_eq!(state.render_keys,keys);
    }
    #[test]
    fn history_has_no_persistence_receipt_for_prior_live_or_sdk_binding() {
        let mut state = ChatState::new(scope(1)).unwrap();
        let mut live = entry("unused", "not on disk", false);
        live.id = EntryId::Live("actual-live-token".into());
        state.apply_live(&scope(1), 1, live.clone()).unwrap();
        let key = state.render_key(&live.id);
        state.bind_live(&scope(1), &live.id, EntryId::Sdk("a".into())).unwrap();
        let absent = state.begin_history().unwrap();
        state.finish_history(&absent, Ok(HistoryWindow { entries: vec![], has_newer: false })).unwrap();
        assert_eq!(state.entries()[0].text, "not on disk");
        assert_eq!(state.render_key(&EntryId::Sdk("a".into())), key);
        let stale = state.begin_history().unwrap();
        state.finish_history(&stale, Ok(HistoryWindow { entries: vec![entry("a", "old", true)], has_newer: false })).unwrap();
        assert_eq!(state.entries()[0].text, "not on disk");
        state.apply_live(&scope(1), 2, entry("a", "", true)).unwrap();
        let final_read = state.begin_history().unwrap();
        state.finish_history(&final_read, Ok(HistoryWindow { entries: vec![entry("a", "stale final", true)], has_newer: false })).unwrap();
        assert_eq!(state.entries()[0].text, "");
        assert!(state.entries()[0].final_body);

        // Binding during a read likewise retains the original render identity.
        let mut in_flight = ChatState::new(scope(1)).unwrap();
        in_flight.apply_live(&scope(1), 1, live.clone()).unwrap();
        let read = in_flight.begin_history().unwrap();
        in_flight.bind_live(&scope(1), &live.id, EntryId::Sdk("a".into())).unwrap();
        in_flight.finish_history(&read, Ok(HistoryWindow { entries: vec![], has_newer: false })).unwrap();
        assert_eq!(in_flight.entries()[0].text, "not on disk");
        assert_eq!(in_flight.render_key(&EntryId::Sdk("a".into())), key);
    }
    #[test]
    fn clipped_live_and_history_never_shrink_a_longer_clipped_body() {
        let mut state = ChatState::new(scope(1)).unwrap();
        let mut full = entry("a", "longer clipped prefix", false); full.truncated = true;
        state.apply_live(&scope(1), 1, full.clone()).unwrap();
        let key = state.render_key(&full.id);
        let mut short = entry("a", "short", true); short.truncated = true;
        state.apply_live(&scope(1), 2, short.clone()).unwrap();
        assert_eq!(state.entries()[0].text, full.text);
        assert!(state.entries()[0].final_body);
        let ticket = state.begin_history().unwrap();
        state.finish_history(&ticket, Ok(HistoryWindow { entries: vec![short], has_newer: false })).unwrap();
        assert_eq!(state.entries()[0].text, full.text);
        assert_eq!(state.render_key(&full.id), key);
        // A genuine empty final, without the display receipt, still clears it.
        state.apply_live(&scope(1), 3, entry("a", "", true)).unwrap();
        assert!(state.entries()[0].text.is_empty());
        assert!(!state.entries()[0].truncated);
    }
    #[test]
    fn complete_history_can_fill_explicitly_clipped_live_body() {
        for complete in ["complete", ""] {
            let mut state = ChatState::new(scope(1)).unwrap();
            let mut clipped = entry("a", "partial", true); clipped.truncated = true;
            state.apply_live(&scope(1), 1, clipped).unwrap();
            let key = state.render_key(&EntryId::Sdk("a".into()));
            let read = state.begin_history().unwrap();
            state.finish_history(&read, Ok(HistoryWindow { entries: vec![entry("a", complete, true)], has_newer: false })).unwrap();
            assert_eq!(state.entries()[0].text, complete);
            assert!(!state.entries()[0].truncated);
            assert_eq!(state.render_key(&EntryId::Sdk("a".into())), key);
        }
    }
    #[test]
    fn retained_draft_keeps_final_loss_through_delta_until_complete_history_or_empty_final() {
        let mut state = ChatState::new(scope(1)).unwrap();
        state.apply_live(&scope(1), 1, entry("a", "streamed draft", false)).unwrap();
        let key = state.render_key(&EntryId::Sdk("a".into()));
        let mut clipped = entry("a", "prefix", false); clipped.truncated = true;
        state.apply_live(&scope(1), 2, clipped).unwrap();
        assert!(state.entries()[0].truncated);
        let mut delta = entry("a", "streamed draft suffix", true); delta.truncated = true;
        state.apply_live(&scope(1), 3, delta).unwrap();
        let read = state.begin_history().unwrap();
        state.finish_history(&read, Ok(HistoryWindow { entries: vec![entry("a", "complete final body", true)], has_newer: false })).unwrap();
        assert_eq!(state.entries()[0].text, "complete final body");
        assert!(!state.entries()[0].truncated);
        assert_eq!(state.render_key(&EntryId::Sdk("a".into())), key);
        state.apply_live(&scope(1), 4, entry("a", "", true)).unwrap();
        assert!(state.entries()[0].text.is_empty());
    }
    #[test]
    fn retained_live_uses_ordered_shared_anchors_and_conflicts_are_atomic() {
        let mut state = ChatState::new(scope(1)).unwrap();
        for (revision, id) in [(1, "a"), (2, "b"), (3, "c")] {
            state.apply_live(&scope(1), revision, entry(id, id, true)).unwrap();
        }
        let read = state.begin_history().unwrap();
        state.finish_history(&read, Ok(HistoryWindow { entries: vec![entry("c", "c", true)], has_newer: false })).unwrap();
        assert_eq!(state.entries().iter().map(|entry| entry.id.clone()).collect::<Vec<_>>(), vec![EntryId::Sdk("a".into()), EntryId::Sdk("b".into()), EntryId::Sdk("c".into())]);
        let before = state.entries().to_vec();
        let conflicting = state.begin_history().unwrap();
        assert!(state.finish_history(&conflicting, Ok(HistoryWindow { entries: vec![entry("c", "c", true), entry("a", "a", true)], has_newer: false })).is_err());
        assert_eq!(state.entries(), before.as_slice());
        assert_eq!(state.pending_history(), 0);
    }
    #[test]
    fn exhausted_serial_leaves_display_unchanged() {
        let mut state = ChatState::new(scope(1)).unwrap();
        state.apply_live(&scope(1), 1, entry("a", "kept", false)).unwrap();
        let key = state.render_key(&EntryId::Sdk("a".into()));
        state.serial = u64::MAX;
        assert!(state.apply_live_batch(&scope(1), vec![(2, entry("a", "candidate", true)), (3, entry("b", "new", true))]).is_err());
        assert_eq!(state.entries(), &[entry("a", "kept", false)]);
        assert_eq!(state.render_key(&EntryId::Sdk("a".into())), key);
        assert_eq!(state.live_revision, 1);
    }
    #[test]
    fn complete_display_text_and_pending_receipts_have_no_software_quota() {
        let mut state = ChatState::new(scope(1)).unwrap();
        let body = "x\0".repeat(300_000);
        let batch = (1..=2050).map(|i| (i, entry(&format!("sdk-{i}"), if i == 1 { &body } else { "x" }, true))).collect();
        state.apply_live_batch(&scope(1), batch).unwrap();
        assert_eq!(state.entries().len(), 2050);
        assert_eq!(state.entries()[0].text, body);
        for _ in 0..12 { state.begin_history().unwrap(); }
        assert_eq!(state.pending_history(), 12);
    }
    #[test]
    fn gesture_retires_restore_and_older_window_does_not_follow() {
        let mut state=ChatState::new(scope(1)).unwrap(); let ticket=state.begin_history().unwrap();
        state.finish_history(&ticket,Ok(HistoryWindow {entries:vec![entry("a","body",true)],has_newer:true})).unwrap();
        state.user_reading(Some(ReadAnchor {entry:EntryId::Sdk("a".into()),offset:12.}),true).unwrap(); assert!(!state.follows_end());
        let restore=state.begin_restore().unwrap().unwrap();
        state.user_reading(None,false).unwrap(); assert!(state.restore_target(&restore).is_none());
    }
}
