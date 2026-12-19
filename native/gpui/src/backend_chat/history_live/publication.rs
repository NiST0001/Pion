//! Reconcile disk entries, live rows and tool receipts into the visible branch.
use super::*;

impl HistoryLive {
    pub(super) fn publish(&mut self, freeze_rows: bool) {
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
                .and_modify(|row| *row = PublishedKey { key, unique_disk_user: false, from_live: false })
                .or_insert(PublishedKey { key, unique_disk_user, from_live: live_key.is_some() });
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

    pub(super) fn publish_tool_groups(&mut self, placed_live: &BTreeMap<EntryId, EntryId>) {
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

/// Structural merges and in-place text updates must select the same body.
pub(super) fn prefer_live_body(live: &Entry, disk: &Entry) -> bool {
    (live.final_body || !disk.final_body) && (!live.truncated || disk.truncated)
}

pub(super) fn merge(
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
            let merged = if prefer_live_body(row.entry, entry) {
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
