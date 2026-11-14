//! Frozen display collections. The caller supplies the live restore receipt at every adoption.
#[cfg(test)]
#[path = "p7_display_collections_tests.rs"]
mod tests;
use std::collections::HashSet;
use serde_json::{json, Value};
use crate::p7_display::{Metadata, RestoreReceipt};

#[derive(Clone, Debug)]
pub struct Collections {
    pub metadata: Metadata,
    pub favorites: Vec<String>,
    pub sort: Vec<(String, Value)>,
}
impl Collections {
    pub fn is_favorite(&self, _cwd: &str, path: &str) -> bool { self.favorites.iter().any(|p| p == path) }
    /// Preserves the caller's actual discovery order for paths absent from the old order.
    pub fn order_sessions(&self, cwd: &str, actual_paths: &[String]) -> Vec<String> {
        let saved = self.sort.iter().find(|(key, _)| key == "pion:session-order-v2")
            .and_then(|(_, order)| order.get(cwd)).and_then(Value::as_array);
        let actual: HashSet<&str> = actual_paths.iter().map(String::as_str).collect();
        let mut seen = HashSet::new();
        let mut result = Vec::new();
        for path in self.favorites.iter().map(String::as_str).chain(saved.into_iter().flatten().filter_map(Value::as_str)).chain(actual_paths.iter().map(String::as_str)) {
            if actual.contains(path) && seen.insert(path.to_owned()) { result.push(path.to_owned()); }
        }
        result
    }
    pub fn sidebar_order(&self, key: &str) -> Option<Vec<String>> {
        self.sort.iter().find(|(k, _)| k == key).and_then(|(_, v)| v.as_array())
            .map(|a| a.iter().filter_map(Value::as_str).map(str::to_owned).collect())
    }
}
#[derive(Default)]
pub struct CollectionState {
    receipt: Option<RestoreReceipt>, snapshot: Option<String>, metadata: Option<Metadata>,
    totals: [usize; 2], favorites: Vec<String>, sort: Vec<(String, Value)>,
    pending: Option<(usize, usize)>, pub adopted: Option<Collections>,
}
fn exact(v: &Value, keys: &[&str]) -> bool {
    v.as_object().is_some_and(|o| o.len() == keys.len() && keys.iter().all(|k| o.contains_key(*k)))
}
fn text(v: &Value) -> Option<&str> { v.as_str().filter(|s| !s.is_empty() && !s.chars().any(|c| (c as u32) < 32)) }
impl CollectionState {
    pub fn begin(&mut self, receipt: RestoreReceipt) -> Value {
        self.receipt = Some(receipt); self.snapshot = None; self.metadata = None;
        self.totals = [0, 0]; self.favorites.clear(); self.sort.clear(); self.pending = None;
        json!({"kind":"snapshot"})
    }
    pub fn accept_snapshot(&mut self, receipt: RestoreReceipt, current: RestoreReceipt, v: &Value) -> Result<(), &'static str> {
        if self.receipt != Some(receipt) || receipt != current || self.snapshot.is_some() { return Err("stale display snapshot"); }
        if !exact(v, &["version", "kind", "snapshotId", "totalFavorites", "totalSort", "display"]) || v["version"] != 1 || v["kind"] != "snapshot" { return Err("display snapshot schema"); }
        let id = text(&v["snapshotId"]).filter(|s| s.len() == 36 && s.bytes().all(|c| c.is_ascii_hexdigit() || c == b'-')).ok_or("display snapshot id")?;
        let count = |v: &Value| v.as_u64().and_then(|n| usize::try_from(n).ok()).ok_or("display collection count");
        let totals = [count(&v["totalFavorites"])?, count(&v["totalSort"])?];
        let metadata = Metadata::parse(&v["display"])?;
        if metadata.favorites != totals[0] as u64 || metadata.sort > totals[1] as u64 { return Err("display collection mismatch"); }
        self.snapshot = Some(id.to_owned()); self.totals = totals; self.metadata = Some(metadata); Ok(())
    }
    pub fn page_request(&mut self, receipt: RestoreReceipt, current: RestoreReceipt) -> Option<Value> {
        if self.receipt != Some(receipt) || receipt != current || self.pending.is_some() { return None; }
        let id = self.snapshot.as_ref()?;
        let (kind, offset) = if self.favorites.len() < self.totals[0] { (0, self.favorites.len()) }
            else if self.sort.len() < self.totals[1] { (1, self.sort.len()) } else { return None; };
        self.pending = Some((kind, offset));
        Some(json!({"kind": if kind == 0 { "favorites" } else { "sort" }, "snapshotId": id, "offset": offset, "limit": 64}))
    }
    pub fn accept_page(&mut self, receipt: RestoreReceipt, current: RestoreReceipt, v: &Value) -> Result<(), &'static str> {
        if self.receipt != Some(receipt) || receipt != current { return Err("stale display page"); }
        let (kind, offset) = self.pending.ok_or("unexpected display page")?;
        if serde_json::to_vec(v).map_or(true, |b| b.len() > 32 * 1024) || !exact(v, &["version", "kind", "snapshotId", "offset", "total", "items", "nextOffset"])
            || v["version"] != 1 || v["kind"] != if kind == 0 { "favorites" } else { "sort" }
            || v["snapshotId"].as_str() != self.snapshot.as_deref() || v["offset"].as_u64() != Some(offset as u64)
            || v["total"].as_u64() != Some(self.totals[kind] as u64) { return Err("display page schema"); }
        let items = v["items"].as_array().filter(|a| !a.is_empty() && a.len() <= 64 && offset + a.len() <= self.totals[kind]).ok_or("display page items")?;
        let next = offset + items.len();
        if if next == self.totals[kind] { !v["nextOffset"].is_null() } else { v["nextOffset"].as_u64() != Some(next as u64) } { return Err("display page cursor"); }
        if kind == 0 {
            let parsed = items.iter().map(|v| text(v).map(str::to_owned).ok_or("display favorite")).collect::<Result<Vec<_>, _>>()?;
            self.favorites.extend(parsed);
        } else {
            let mut parsed = Vec::new();
            for item in items {
                if !exact(item, &["key", "order"]) { return Err("display sort"); }
                let key = text(&item["key"]).ok_or("display sort key")?;
                let strings = |v: &Value| v.as_array().is_some_and(|a| a.iter().all(|s| text(s).is_some()));
                let order = &item["order"];
                let valid = if key == "pion:session-order-v2" { order.as_object().is_some_and(|o| o.values().all(strings)) }
                    else { key.starts_with("pion:sidebar-order:") && strings(order) };
                if !valid { return Err("display sort order"); }
                parsed.push((key.to_owned(), order.clone()));
            }
            self.sort.extend(parsed);
        }
        self.pending = None; Ok(())
    }
    pub fn adopt(&mut self, receipt: RestoreReceipt, current: RestoreReceipt) -> bool {
        if self.receipt != Some(receipt) || receipt != current || self.pending.is_some()
            || self.favorites.len() != self.totals[0] || self.sort.len() != self.totals[1] { return false; }
        let Some(metadata) = self.metadata.take() else { return false; };
        let mut merged: Vec<(String, Value)> = Vec::new();
        for (key, order) in std::mem::take(&mut self.sort) {
            if let Some((_, current)) = merged.iter_mut().find(|(existing, _)| *existing == key) {
                if key == "pion:session-order-v2" {
                    let Some(current) = current.as_object_mut() else { return false; };
                    let Some(next) = order.as_object() else { return false; };
                    for (cwd, paths) in next {
                        let target = current.entry(cwd.clone()).or_insert_with(|| json!([]));
                        let Some(target) = target.as_array_mut() else { return false; };
                        let Some(paths) = paths.as_array() else { return false; }; target.extend(paths.iter().cloned());
                    }
                } else {
                    let Some(current) = current.as_array_mut() else { return false; };
                    let Some(next) = order.as_array() else { return false; }; current.extend(next.iter().cloned());
                }
            } else { merged.push((key, order)); }
        }
        if merged.len() as u64 != metadata.sort { return false; }
        self.adopted = Some(Collections { metadata, favorites: std::mem::take(&mut self.favorites), sort: merged });
        self.receipt = None; true
    }
    pub fn invalidate(&mut self) { self.receipt = None; self.pending = None; }
}
