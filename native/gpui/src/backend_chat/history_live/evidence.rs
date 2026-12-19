//! Bind page probes to live identities and retain positions for the current disk revision.
use std::borrow::Cow;

use super::{BTreeMap, BTreeSet, HistoryLive, HistoryRequest, Value, id, request_headroom};

// The browser authenticates epoch, selection and disk snapshot. This slot
// records the actual probes for that page ticket and retires with its producer.
#[derive(Clone, Copy)]
struct ProbeProgress {
    stamp: u64,
    next: Option<usize>,
}

pub(super) struct PageProbes {
    pub(super) ticket: u64,
    progress: ProbeProgress,
    sdk: BTreeSet<String>,
    pub(super) inputs: BTreeSet<String>,
}

pub(super) struct PageEvidence {
    progress: ProbeProgress,
    start: u64,
    end: u64,
    matches: BTreeMap<String, (Option<u64>, Option<String>)>,
    // Legacy latest pages may be shortened and have no full position cache.
    legacy_physical: Vec<Option<String>>,
}
impl PageEvidence {
    fn has_physical_entries(&self) -> bool { self.start < self.end || !self.legacy_physical.is_empty() }

    pub(super) fn read(value: &Value, probes: &PageProbes, complete: bool) -> Self {
        let start = value["page"]["start"].as_u64().unwrap_or(0);
        let end = value["page"]["end"].as_u64().unwrap_or(0);
        let total = value["page"]["total"].as_u64().or_else(|| value["retainedWindow"]["total"].as_u64()).unwrap_or(0);
        let entries = value["page"]["entries"].as_array();
        let mut matches = BTreeMap::new();
        let mut dup_entries = BTreeSet::new();
        let mut seen_inputs = BTreeSet::new();
        let mut dup_inputs = BTreeSet::new();
        // At most one receipt per admitted row plus the exact request probes.
        let receipt_limit = entries.map_or(0, Vec::len) + probes.sdk.len() + probes.inputs.len();
        if let Some(receipts) = value["liveMatches"]
            .as_array()
            .filter(|items| items.len() <= receipt_limit)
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
                if dup_entries.contains(sdk.as_str()) || pos.is_some_and(|p| p >= total) { return None; }
                let mut input = input.filter(|input| !dup_inputs.contains(input));
                if let Some(p) = pos.filter(|p| (start..end).contains(p)) {
                    let offset = usize::try_from(p - start).ok()?;
                    if id(&entries?.get(offset)?["id"]) != Some(sdk.as_str()) { return None; }
                } else {
                    // Outside this page, only its exact probes authorize evidence.
                    // Null may locate a known SDK ID off-branch, never bind input.
                    input = input.filter(|input| probes.inputs.contains(*input));
                    if input.is_none() && !probes.sdk.contains(sdk.as_str()) { return None; }
                }
                Some((sdk, (pos, input.map(str::to_owned))))
            }).collect();
        let legacy_physical = if complete { Vec::new() } else {
            entries.into_iter().flatten().map(|entry| id(&entry["id"]).map(str::to_owned)).collect()
        };
        Self { progress: probes.progress, start, end: if complete { end } else { start }, matches, legacy_physical }
    }
}

impl HistoryLive {
    pub(super) fn probe_keys(&self, request: &mut HistoryRequest) -> PageProbes {
        let mut scope = PageProbes { ticket: request.ticket, sdk: BTreeSet::new(), inputs: BTreeSet::new(),
            progress: ProbeProgress { stamp: self.live_stamp, next: None } };
        let start = match self.transfer_evidence.last().map(|page| &page.progress) {
            Some(progress) if progress.stamp == self.live_stamp => match progress.next {
                Some(index) => index,
                None => return scope,
            },
            _ => 0,
        };
        let Some((projection, chat)) = self.live.as_ref().filter(|(projection, _)|
            projection.scope() == &self.scope && self.source_backend.as_deref() == Some(projection.backend_id()))
        else { return scope; };
        let inputs = projection.entry_inputs();
        let mut remaining = request_headroom(request.method, &request.params);
        let probes = request.params["liveProbes"].as_array_mut().unwrap();
        // Newest first. A single oversized ID need not displace older exact matches.
        for (index, row) in Self::live_rows(chat, &self.bindings).rev().enumerate().skip(start) {
            let (prefix, id, seen) = if let Some(id) = row.sdk {
                ("sdk", id, &mut scope.sdk)
            } else if let Some(&input) = inputs.get(&row.entry.id) {
                ("input", input, &mut scope.inputs)
            } else { continue; };
            if seen.contains(id) { continue; }
            let probe = format!("{prefix}:{id}");
            let cost = serde_json::to_vec(&probe).unwrap().len() + usize::from(!probes.is_empty());
            if cost > remaining {
                if probes.is_empty() { continue; }
                scope.progress.next = Some(index);
                break;
            }
            remaining -= cost;
            seen.insert(id.to_owned());
            probes.push(Value::String(probe));
        }
        scope
    }

    pub(super) fn admit_evidence(&mut self, pages: &[PageEvidence], new_revision: bool) -> bool {
        // A stationary zero commonly has only repeat SDK probes (or none).
        // Input claims still need uniqueness checks against the current producer.
        if !new_revision && pages.iter().all(|page| !page.has_physical_entries() && page.matches.iter()
            .all(|(sdk, (pos, input))| input.is_none() && self.positions.get(sdk) == Some(pos))) {
            return false;
        }
        // Borrow this commit's proofs. Expire old coordinates only after we
        // know which were reconfirmed, without snapshotting the positions map.
        let mut confirmed = BTreeMap::new();
        let mut changed = self.admit_claims(pages, &mut confirmed);
        if new_revision {
            let old_len = self.positions.len();
            self.positions.retain(|sdk, _| confirmed.contains_key(sdk.as_str()));
            changed |= old_len != self.positions.len();
        }
        for (sdk, position) in confirmed {
            if self.positions.get(sdk.as_ref()) != Some(&position) {
                self.positions.insert(sdk.into_owned(), position);
                changed = true;
            }
        }
        changed
    }

    fn admit_claims<'a>(&mut self, pages: &'a [PageEvidence], confirmed: &mut BTreeMap<Cow<'a, str>, Option<u64>>) -> bool {
        if pages.iter().all(|p| !p.has_physical_entries() && p.matches.is_empty()) { return false; }
        let Some((projection, chat)) = self.live.as_ref().filter(|(projection, _)|
            projection.scope() == &self.scope && self.source_backend.as_deref() == Some(projection.backend_id()))
        else { return false; };
        // Index current IDs once at commit, after any live events between chunks.
        let need_inputs = pages.iter().any(|page| page.matches.values().any(|(_, input)| input.is_some()));
        let tokens = need_inputs.then(|| projection.entry_inputs());
        let mut inputs = BTreeMap::<&str, Option<u64>>::new();
        let mut bound_keys = BTreeSet::new();
        let mut claimed_sdks = BTreeSet::new();
        for row in Self::live_rows(chat, &self.bindings) {
            if let Some(&input) = tokens.as_ref().and_then(|ids| ids.get(&row.entry.id)) {
                inputs.entry(input).and_modify(|slot| *slot = None).or_insert(Some(row.key));
            }
            if let Some(sdk) = row.sdk {
                bound_keys.insert(row.key);
                claimed_sdks.insert(sdk);
            }
        }
        // Keep only mutually unique new claims across all accepted pages.
        // An actual SDK ID or prior binding on a current row keeps authority.
        let mut by_key = BTreeMap::new();
        let mut by_sdk = BTreeMap::new();
        let complete = self.disk.is_complete_mode();
        for page in pages {
            for (sdk, (position, input)) in &page.matches {
                let sdk = sdk.as_str();
                let known = claimed_sdks.contains(sdk);
                let key = input.as_deref().and_then(|input| inputs.get(input)).copied().flatten()
                    .filter(|key| !known && !bound_keys.contains(key));
                if !known && key.is_none() { continue; }
                let physical = self.disk.physical_position(sdk);
                if (complete || physical.is_some()) && physical != *position { continue; }
                if known { confirmed.insert(Cow::Borrowed(sdk), *position); }
                if let (Some(key), Some(position)) = (key, *position) {
                    let claim = Some((sdk, position));
                    by_key.entry(key).and_modify(|prior| { if *prior != claim { *prior = None; } }).or_insert(claim);
                    by_sdk.entry(sdk).and_modify(|prior| { if *prior != Some(key) { *prior = None; } }).or_insert(Some(key));
                }
            }
            for (offset, sdk) in page.legacy_physical.iter().enumerate() {
                if let Some(sdk) = sdk.as_deref().filter(|sdk| claimed_sdks.contains(*sdk)) {
                    confirmed.insert(Cow::Borrowed(sdk), Some(page.start + offset as u64));
                }
            }
        }
        if complete {
            // Check only current SDK identities against the accepted position
            // cache. A carried prefix or retired chunk supplies no fallback.
            for sdk in claimed_sdks {
                if confirmed.contains_key(sdk) { continue; }
                let Some(position) = self.disk.physical_position(sdk) else { continue; };
                let after = pages.partition_point(|page| page.start <= position);
                if after != 0 && position < pages[after - 1].end {
                    confirmed.insert(Cow::Owned(sdk.to_owned()), Some(position));
                }
            }
        }
        let mut bound = false;
        for (key, claim) in by_key {
            if let Some((sdk, position)) = claim && by_sdk.get(sdk) == Some(&Some(key)) {
                self.bindings.insert(key, sdk.to_owned());
                confirmed.insert(Cow::Borrowed(sdk), Some(position));
                bound = true;
            }
        }
        bound
    }
}
