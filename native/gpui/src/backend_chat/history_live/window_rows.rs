//! Content-addressed, display-only G1 rows. Owned by one exact HistoryTarget.
//! Projection and cache replacement run on the existing history worker.
use super::{Arc, BTreeMap, HistoryLive, ReadMethod, Value, json, request_headroom};

#[derive(Clone, Default)]
pub(super) struct WindowRows {
    current: Page,
    adjacent: Page,
}
pub(super) type Page = Arc<BTreeMap<String, Arc<Value>>>;

impl WindowRows {
    pub(super) fn offer(&mut self, params: &mut Value) {
        params["windowKeys"] = Value::Array(self.current.keys()
            .chain(self.adjacent.keys().filter(|key| !self.current.contains_key(*key)))
            .cloned().map(Value::String).collect());
        // A long tool-only tail can span many response frames, but the next
        // request has just one. Prioritize live identity probes; an empty
        // offer asks for every row and rebuilds only the wire reuse cache.
        if request_headroom(ReadMethod::HistoryPage, params) == 0 {
            params["windowKeys"] = json!([]);
            *self = Self::default();
        }
    }

    pub(super) fn expand(&self, response: &mut Value) -> Result<Option<Page>, &'static str> {
        let Some(keys) = response.get_mut("rowKeys").map(Value::take) else { return Ok(None); };
        let keys = keys.as_array().ok_or("invalid window keys")?;
        let entries = response["page"]["entries"].as_array_mut().ok_or("missing window entries")?;
        let mut incoming = std::mem::take(entries).into_iter();
        let mut next = BTreeMap::new();
        for key in keys {
            if key.is_null() {
                entries.push(incoming.next().ok_or("missing media row")?);
                continue;
            }
            let key = key.as_str().ok_or("invalid window key")?;
            let row = match self.current.get(key).or_else(|| self.adjacent.get(key)) {
                Some(held) => Arc::clone(held),
                None => Arc::new(incoming.next().ok_or("missing window row")?),
            };
            entries.push((*row).clone());
            next.insert(key.to_owned(), row);
        }
        if incoming.next().is_some() { return Err("unexpected window row"); }
        Ok(Some(Arc::new(next)))
    }

    pub(super) fn accept(&mut self, next: Page) {
        self.adjacent = std::mem::replace(&mut self.current, next);
    }
}

impl HistoryLive {
    pub(crate) fn prepare_window_preview(&mut self, value: &mut Value) -> Option<Value> {
        let page = self.window_rows.expand(value).ok()??;
        let mut params = self.disk.preview_window(value)?;
        self.window_rows.accept(page);
        self.publish(false);
        params["windowed"] = json!(true);
        params["liveProbes"] = json!([]);
        self.window_rows.offer(&mut params);
        Some(params)
    }
}
