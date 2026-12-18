//! Merge backend events, project the queue and settle sends.

use super::*;

/// Display only. The selected producer owns the phase alongside its live revision.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum RunPhase {
    #[default]
    Working,
    Thinking, Replying, PreparingTool, Briefing, Dispatching, Delegated, Collecting,
    Tool { name: Rc<str>, count: u64 },
    Compacting, Permission, Question,
}

impl RunPhase {
    pub(super) fn parse(activity: &Value) -> Self {
        match activity["kind"].as_str() {
            Some("thinking") => Self::Thinking,
            Some("replying") => Self::Replying,
            Some("preparingTool") => Self::PreparingTool,
            Some("briefing") => Self::Briefing,
            Some("dispatching") => Self::Dispatching,
            Some("delegated") => Self::Delegated,
            Some("collecting") => Self::Collecting,
            Some("tool") => Self::Tool {
                name: pion_native_dev::history_projection::display_tool_name(activity["name"].as_str().unwrap_or_default()).into(),
                count: activity["count"].as_u64().unwrap_or(1),
            },
            _ => Self::Working,
        }
    }
}

impl BackendChat {
    pub(crate) fn run_phase(&self) -> RunPhase {
        match &self.live {
            Some(source) if source.compacting_since.is_some() => RunPhase::Compacting,
            Some(source) if self.streaming == Some(true) => source.phase.clone(),
            _ => RunPhase::Working,
        }
    }

    pub(super) fn mark_runtime_changed(&mut self) {
        let selected = self.selected.as_ref();
        if let Some(source) = &self.live {
            // Once a replacement is observed, a late setter stays retired even
            // if a subsequent failed State read clears the live identity.
            for flight in self.workbench_plan.values_mut() {
                if Some(&flight.scope) == selected && flight.backend != source.backend { flight.retired = true; }
            }
        }
        for pending in self.pending.values_mut().filter(|p| p.method == Method::State && p.scope.as_ref() == selected) {
            pending.runtime_changed = true;
        }
    }

    pub(super) fn project_queue_info(&mut self, info: &Value) -> Option<u64> {
        let (scope, live) = (self.selected.as_ref()?, self.live.as_ref()?);
        self.queue.observe_info(&scope.target, &live.backend, info)
    }

    pub(super) fn project_queue_event(&mut self, value: &Value) -> bool {
        if value["type"] != "queue_update" || !self.selected_on_host()
            || value["parentToolCallId"].as_str().is_some_and(|id| !id.is_empty()) { return false; }
        let scope = self.selected.as_ref().unwrap();
        let pinned = self.expected_resume_backend.as_deref()
            .or(self.live.as_ref().map(|source| source.backend.as_str()));
        // A push can race the receipt that first proves its producer, especially
        // Send's pre-invocation info. Stage it only while such a receipt is pending.
        let waiting_send = self.waiting_send();
        let may_stage = self.state_ticket.is_some() || self.resume_pending() || waiting_send;
        self.queue.observe_event(&scope.target, pinned, may_stage, waiting_send, value)
    }

    pub(super) fn live_event(&mut self, value: &Value) -> bool {
        if !self.selected_on_host() || value["parentToolCallId"].as_str().is_some_and(|id| !id.is_empty()) { return false; }
        let event_type = value["type"].as_str();
        let lifecycle = match event_type {
            Some("agent_start") => Some(true),
            Some("agent_settled") => Some(false),
            _ => None,
        };
        let metadata = &value["_pionLive"];
        let Some(path) = metadata["sessionPath"].as_str().filter(|p| !p.contains('\0') && Path::new(p).is_absolute()) else { return false; };
        let Some(mut source) = live_source(metadata) else { return false; };
        source.lifecycle = lifecycle;
        let scope = self.selected.as_ref().unwrap();
        if metadata["cwd"].as_str() != Some(self.cwd.as_str()) || match scope.target.session_path.as_deref() {
            Some(expected) => path != expected,
            None => !self.waiting_send(),
        } { return false; }
        if self.live.as_ref().is_none_or(|old| old.backend != source.backend) {
            // The first Send can emit start/settled before its allocation or any
            // SessionInfo arrives. Retain only a lifecycle hint; no unpinned text.
            if let Some(running) = lifecycle {
                if self.early_lifecycle.as_ref().is_none_or(|(_, old, _)|
                    old.backend != source.backend || old.revision < source.revision) {
                    self.early_lifecycle = Some((path.to_owned(), source, running));
                    self.turn_history_refresh = TurnHistoryRefresh::Needed;
                    self.runtime_status = None;
                    self.invalidate_idle();
                    self.mark_runtime_changed();
                    self.refresh_state_now();
                }
            }
            return false;
        }
        if event_type == Some("entry_appended") && matches!(value["entry"]["type"].as_str(),
            Some("model_change" | "thinking_level_change")) {
            let old = self.live.as_mut().unwrap();
            if source.revision <= old.revision { return false; }
            old.revision = source.revision;
            // A model/level append leaves the same producer, mode and run intact.
            if !self.waiting_send() { self.request_status_sample(); }
            return true;
        }
        // A proactive Bot reply was appended while idle, outside a Send.
        if event_type == Some("entry_appended") && value["entry"]["customType"] == "pion-bot-reflection" {
            let old = self.live.as_mut().unwrap();
            if source.revision <= old.revision { return false; }
            old.revision = source.revision;
            self.turn_history_refresh = TurnHistoryRefresh::Needed;
            self.refresh_state_now();
            return true;
        }
        // Start/end drive the meter only. The settled page read still owns
        // the actual marker, physical order and SDK ID.
        let compaction_append = event_type == Some("entry_appended")
            && value["entry"]["type"].as_str() == Some("compaction");
        // Compaction/queue changes keep the pinned mode; Bridge.send owns
        // steering versus queueing through those transitions.
        if compaction_append || matches!(event_type, Some("compaction_start" | "compaction_end" | "queue_update")) {
            let old = self.live.as_mut().unwrap();
            if source.revision < old.revision { return false; }
            if matches!(event_type, Some("compaction_start" | "compaction_end")) {
                old.revision = source.revision;
                old.lifecycle = None;
                old.set_compacting(event_type == Some("compaction_start"));
            }
            self.idle_confirmed = false;
            self.mark_runtime_changed();
            if event_type != Some("queue_update") { self.turn_history_refresh = TurnHistoryRefresh::Needed; }
            if event_type != Some("compaction_start") { self.refresh_state_now(); }
            return true;
        }
        if self.live.as_ref().is_some_and(|old| source.revision <= old.revision) { return false; }
        let projected = self.history.get_mut(&scope.route).and_then(|b|
            b.project_event(self.epoch, scope.revision, value, self.history_executor.is_some()).ok());
        if projected.is_some() || lifecycle.is_some() {
            // Only a live assistant body admitted by the projection can pulse
            // the meter. Hydration, thinking and tools never replay speech.
            if lifecycle.is_some() {
                self.last_reply_at = None;
            } else if event_type == Some("message_update") && projected.is_some_and(|out| out.projected > 0)
                && value["assistantMessageEvent"]["type"] == "text_delta"
                && value["assistantMessageEvent"]["delta"].as_str().is_some_and(|s| !s.is_empty())
            {
                self.last_reply_at = Some(std::time::Instant::now());
            }
            let old = self.live.as_ref().unwrap();
            source.active = old.active;
            if lifecycle.is_none() { source.compacting_since = old.compacting_since; }
            self.live = Some(source);
            if let Some(running) = lifecycle {
                self.streaming = Some(running);
                self.turn_history_refresh = TurnHistoryRefresh::Needed;
                self.idle_confirmed = false;
            }
            self.mark_runtime_changed();
            if lifecycle == Some(false) { self.refresh_state_now(); }
            return true;
        }
        false
    }

    pub(super) fn same_runtime(&self, target: &ConversationTarget) -> bool {
        target.session_path.is_some() && self.selection().is_some_and(|scope| &scope.target == target)
    }

    pub(crate) fn send_previews(&self) -> &[(u64, String)] { &self.send_previews.rows }

    pub(crate) fn reconcile_send_previews(&mut self) {
        if self.send_previews.rows.is_empty() { return; }
        let Some(history) = self.history().filter(|h| !h.can_newer()) else { return; };
        // The final SDK page also resolves a stopped input with no visible append.
        if self.turn_runtime_settled() && !history.needs_source_refresh() && !history.pending()
            && let Some(root) = history.completed_read_ticket()
            && self.send_previews.rows.last().is_some_and(|(ticket, _)| *ticket < root) {
            self.send_previews = SendPreviews::default();
            return;
        }
        let batch = &self.send_previews;
        let revision = history.display_revision();
        if batch.checked.is_some_and(|old| old == revision || history.assistant_delta(old).is_some()) { return; }
        // A cold page can allocate a key before the live receipt proves which
        // user it belongs to. Keep the pre-send key floor across that join.
        let matches: Vec<_> = history.new_user_publications(batch.start)
            .filter(|id| !batch.matched.contains(*id)).take(batch.rows.len()).map(str::to_owned).collect();
        let total = history.source_total();
        let batch = &mut self.send_previews;
        batch.checked = Some(revision);
        batch.start.1 = batch.start.1.or(total);
        batch.rows.drain(..matches.len());
        if batch.rows.is_empty() { *batch = SendPreviews::default(); }
        else { batch.matched.extend(matches); }
    }

    pub(super) fn finish_send(&mut self, ticket: u64, value: Option<Value>, current: bool, rejection: Option<SendFailure>) -> Option<BackendEvent> {
        let parked = self.parked_sends.remove(&ticket);
        let (route, receipt) = match parked {
            Some(value) => value,
            None => {
                let receipt = self.admission.attempt.as_ref().filter(|r| r.ticket == ticket && r.epoch == self.epoch)?.clone();
                (self.sending_route.clone()?, receipt)
            }
        };
        let failure = rejection.or_else(|| value.as_ref().and_then(|v| SendFailure::from_not_sent(&receipt, v)));
        let outcome = if failure.is_some() { SendOutcome::NotSent } else {
            value.as_ref().filter(|v| v["phase"] == "accepted" && v.get("command").is_none())
                .map_or(SendOutcome::Unknown, |v| receipt.outcome(v))
        };
        if !current || !matches!(outcome, SendOutcome::Accepted(_))
            || value.as_ref().is_some_and(|v| matches!(v["diverted"].as_str(), Some("queued" | "handled"))) {
            self.send_previews.rows.retain(|(id, _)| *id != ticket);
        }
        // The parent owns the current draft comparison, not this transport slot.
        if self.admission.attempt.as_ref().is_some_and(|active| active.ticket == ticket) {
            self.admission.finish(&receipt, self.epoch, &outcome, &receipt.draft);
            self.sending_route = None;
        }
        let mut allocation = AllocationFact::default();
        let mut allocated_backend = None;
        if let Some(target) = self.drafts.get_mut(&route) {
            if allocation.bind(target, &receipt, self.epoch, &outcome) {
                let target = target.clone();
                self.draft_modes.remove(&route);
                self.draft_starts.remove(&route);
                self.adopt_row(&route, target.clone());
                if self.route() == Some(route.as_str()) {
                    if current {
                        // G1 accepts the bound target at this same revision. Keep
                        // route, panel intent and sender identity; no reselect here.
                        self.bind_catalog_source_allocation(&route, &receipt, &target);
                        self.selected.as_mut().unwrap().target = target.clone();
                        allocated_backend = value.as_ref().and_then(|v| v["info"]["liveState"]["backendId"].as_str()).map(str::to_owned);
                        if let Err(error) = self.activate_history(&self.selected.clone().unwrap()) {
                            self.error = Some(error);
                        }
                        self.start_initial_history();
                    } else if self.available() {
                        // A→B→A registered a newer null intent. Rebind it explicitly.
                        if let Err(error) = self.activate(Some((route.clone(), target))) { self.error = Some(error); }
                    } else if let Some(scope) = &mut self.selected { scope.target = target; }
                }
            }
        }
        let affected = match &outcome {
            SendOutcome::Accepted(Some(target)) => target,
            _ => &receipt.target,
        };
        if current && matches!(outcome, SendOutcome::Accepted(_)) {
            if self.session_path().is_some() { self.turn_history_refresh = TurnHistoryRefresh::Needed; }
            // Send's pre-invocation SessionInfo is useful for projection/pinning
            // only. The next Send needs a new scoped state read after acceptance.
            if let Some(info) = value.as_ref().map(|value| &value["info"]).filter(|info| self.hydrate(info, false)) {
                let _ = self.project_queue_info(info);
            }
        } else if current && receipt.target.session_path.is_none() {
            self.early_lifecycle = None;
            self.queue.discard_staged();
        }
        if current || self.same_runtime(affected) {
            // Includes A→B→A: a fresh selection may have sampled before the old
            // send finished. Re-read without reviving the old display lease.
            self.refresh_state_now();
        }
        Some(BackendEvent::SendFinished { route, receipt, outcome, failure, current, allocated_backend })
    }
}
