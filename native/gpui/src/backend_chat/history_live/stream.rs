//! Project live state and events, patching text deltas in the mounted transcript.
use std::borrow::Cow;

use super::{
    Arc, ChatState, EntryId, HistoryLive, LiveError, LiveOutcome, LiveProjection, Role, Value,
    id, json, publication::prefer_live_body,
};

impl HistoryLive {
    #[cfg(test)]
    pub(in crate::backend_chat) fn domain_state(&mut self, epoch: u64, selection: u64, info: &Value) -> Result<LiveOutcome, LiveError> {
        self.project_state(epoch, selection, info, false)
    }
    pub(in crate::backend_chat) fn project_state(&mut self, epoch: u64, selection: u64, info: &Value, deferred: bool)
        -> Result<LiveOutcome, LiveError> {
        self.verified(epoch, selection)?;
        if info["sessionFile"].as_str() != Some(self.disk.target().session_path.as_str())
            || info["sessionId"].as_str() != Some(self.disk.target().session_id.as_str())
        {
            return Err(LiveError::InvalidSource);
        }
        let state = &info["liveState"];
        let backend = id(&state["backendId"]).ok_or(LiveError::InvalidSource)?;
        let scope = &self.scope;
        let replayed = self.live.as_ref().is_some_and(|(p, _)| p.replay_applied(scope, state));
        let mut bounded = Cow::Borrowed(info);
        if !replayed && state["events"].as_array().is_some_and(|events| !events.is_empty()) {
            for event in bounded.to_mut()["liveState"]["events"].as_array_mut().unwrap() {
                strict_identity(event);
            }
        }
        let replacing = self.source_backend.as_deref().is_some_and(|source| source != backend)
            || self.live.as_ref().is_some_and(|(projection, _)| projection.backend_id() != backend);
        let outcome = match &mut self.live {
            Some((projection, chat)) if projection.scope() == scope && projection.backend_id() == backend => {
                let outcome = projection.accept_session_state(scope, Arc::make_mut(chat), &bounded)?;
                // A switch can also deliver a same-producer State with no new
                // replay. Keep the real source receipt without replacing rows.
                if outcome == LiveOutcome::default() && self.source_backend.as_deref() == Some(backend) {
                    return Ok(outcome);
                }
                outcome
            }
            Some((projection, chat)) if projection.backend_id() == backend => {
                let mut rebound = (**chat).clone();
                rebound.rebind(scope.clone()).map_err(LiveError::Display)?;
                let result = projection.rebind_session_state(scope, &mut rebound, &bounded)?;
                *chat = Arc::new(rebound);
                result
            }
            _ => {
                let mut projection = LiveProjection::new(scope.clone(), backend.to_owned())?;
                let mut chat = ChatState::new(scope.clone()).map_err(LiveError::Display)?;
                let result = projection.accept_session_state(scope, &mut chat, &bounded)?;
                // A disk read may still finish after a producer replacement.
                // Its optional live receipts cannot bind the replacement's rows.
                if self.live.is_some() {
                    self.retire_evidence();
                    self.groups_retired = true;
                }
                self.live = Some((projection, Arc::new(chat)));
                // Both local key counters restart only at actual producer replacement.
                self.bindings.clear();
                self.live_keys.clear();
                result
            }
        };
        if self.source_backend.as_deref() != Some(backend) {
            self.source_backend = Some(backend.to_owned());
            // A first binding can merge into this selection's actual read or
            // publication. It supplies no new disk revision or append evidence.
            // Leave any independent refresh already armed by the disk intact.
            let current_read = self.disk.accepts_work(self.disk.transport_ticket()) || self.disk.has_continuation()
                || self.disk.completed_read_ticket().is_some()
                || (self.disk.is_context_preview() && !self.disk.wants_context_preview());
            if replacing || !current_read { self.invalidate_source(); }
        }
        // The original text is already mounted. Renew the producer on any
        // concurrent page worker, without rebuilding those rows on the UI thread.
        if replayed && self.disk.awaiting_window_confirmation() && self.groups_retired && self.tool_groups.is_empty() {
            self.live_stamp += 1;
        } else {
            self.invalidate_publication(deferred, self.disk.can_newer());
        }
        Ok(outcome)
    }

    #[cfg(test)]
    pub(in crate::backend_chat) fn domain_event(&mut self, epoch: u64, selection: u64, event: &Value) -> Result<LiveOutcome, LiveError> {
        self.project_event(epoch, selection, event, false)
    }
    pub(in crate::backend_chat) fn project_event(&mut self, epoch: u64, selection: u64, event: &Value, deferred: bool)
        -> Result<LiveOutcome, LiveError> {
        self.verified(epoch, selection)?;
        let (projection, chat) = self.live.as_mut().ok_or(LiveError::InvalidSource)?;
        let mut event = event.clone();
        strict_identity(&mut event);
        let outcome = projection.accept_event(&self.scope, Arc::make_mut(chat), &event)?;
        // The Plan extension appends metadata only. Keep the accepted live
        // revision, but leave the mounted rows and reading position alone.
        if event["type"] == "entry_appended" && event["entry"]["type"] == "custom"
            && event["entry"]["customType"] == "plan-mode-state" {
            return Ok(outcome);
        }
        // Token deltas stay entirely in the live projection. Only accepted
        // append/final receipts can arm a single anchored disk rebase.
        if matches!(event["type"].as_str(), Some("message_end" | "entry_appended")) {
            self.invalidate_source();
        }
        // Freeze historical bodies and render keys while tokens accumulate
        // offscreen. Timing receipts and explicit retractions still update.
        let freeze_rows = self.disk.can_newer();
        if !freeze_rows || (matches!(event["type"].as_str(), Some("message_start" | "message_end"))
            && event["message"]["role"] == "user")
            || (event["type"] == "entry_appended" && event["entry"]["customType"] == "pion-turn-timing")
        {
            if !self.publish_text_delta(&event, freeze_rows) {
                self.invalidate_publication(deferred, freeze_rows);
            }
        } else { self.live_stamp += 1; }
        Ok(outcome)
    }

    fn invalidate_publication(&mut self, deferred: bool, freeze_rows: bool) {
        self.live_stamp += 1;
        if deferred && self.disk.is_complete_mode() && !self.disk.entries().is_empty() {
            self.live_dirty = true;
        } else {
            self.publish(freeze_rows);
        }
    }

    /// Update only an already admitted row, using the producer's real message
    /// identity and its stable render key. An unpublished row may still need
    /// its latest text when the worker's structural merge is adopted.
    fn publish_text_delta(&mut self, event: &Value, freeze_rows: bool) -> bool {
        if event["type"] != "message_update" || event["assistantMessageEvent"]["type"] != "text_delta" { return false; }
        if freeze_rows { return false; }
        let source = event.get("_pionLiveMessageId").or_else(|| event["message"].get("_pionLiveMessageId"))
            .and_then(Value::as_str);
        let Some(((projection, _), source)) = self.live.as_ref().zip(source) else { return true; };
        let mut identities = projection.identities().filter(|id| id.live_message_id.as_deref() == Some(source));
        let Some(identity) = identities.next() else { return true; };
        if identities.next().is_some() { return true; }
        let id = identity.display_id.clone();
        drop(identities);
        if !self.groups_retired { self.update_live_text(&id); }
        if let Some(deltas) = &mut self.worker_deltas { deltas.insert(id.clone()); }
        if let Some(deltas) = &mut self.publication_deltas { deltas.insert(id); }
        true
    }
    pub fn assistant_delta(&self, since: u64) -> Option<(u64, &str)> {
        let (start, end, key) = self.text_run?;
        if end != self.display_revision || !(start..end).contains(&since) { return None; }
        let entry = self.entries().last()?;
        (self.render_key(&entry.id) == Some(key)).then_some((key, entry.text.as_str()))
    }

    pub(super) fn update_live_text(&mut self, id: &EntryId) -> bool {
        let Some((_, chat)) = &self.live else { return false; };
        let Some(key) = chat.render_key(id) else { return false; };
        let Some(&slot) = self.published_live.get(&key) else { return false; };
        let Some(live) = chat.entries().iter().find(|row| &row.id == id) else { return false; };
        let tail = slot + 1 == self.published.len();
        let Some(published) = self.published.get_mut(slot) else { return false; };
        if live.role != Role::Assistant || published.role != live.role { return false; }
        let body = match self.disk.disk_entry(&published.id) {
            Some(disk) if !prefer_live_body(live, disk) => disk,
            _ => live,
        };
        if published.text != body.text || published.final_body != body.final_body || published.truncated != body.truncated {
            published.text.clone_from(&body.text);
            published.final_body = body.final_body;
            published.truncated = body.truncated;
            let previous = self.display_revision;
            self.display_revision += 1;
            self.text_run = self.keys.get(&published.id).filter(|_| tail).map(|row| {
                let key = row.key;
                let start = self.text_run.filter(|&(_, end, old)| end == previous && old == key)
                    .map_or(previous, |(start, _, _)| start);
                (start, self.display_revision, key)
            });
        }
        true
    }
}

/// `_pionLiveEntryId` is an older UI association and can originate in text/time
/// matching. Only the positive native receipt may enter the SDK namespace here.
fn strict_identity(event: &mut Value) {
    match event["type"].as_str() {
        Some("message_start" | "message_end") => {
            if let Some(message) = event["message"].as_object_mut() {
                message.remove("_pionLiveEntryId");
                if let Some(sdk) = message.remove("_pionNativeEntryId") {
                    message.insert("_pionLiveEntryId".into(), sdk);
                }
            }
        }
        // The raw append's SDK ID is real, but its association to a live row can
        // be heuristic. The persistent page and positive receipts own admission.
        Some("entry_appended") if event["entry"]["type"] == "message" => {
            event["type"] = json!("native_unassociated_append");
        }
        _ => {}
    }
}
