//! Adopt scoped runtime samples from State or the verified Resume receipt.
use super::{BackendChat, BackendEvent, Pending, PreDispatchRejection, Response, RuntimeStatus,
    STATE_READ_FAILED, TurnHistoryRefresh, Value, live_source, positive_idle, resume_backend};

#[derive(PartialEq, Eq)]
enum Hydration { Applied, NewerLive, Rejected }

impl BackendChat {
    pub(crate) fn saved_runtime_active(&self) -> bool {
        // A pinned producer may still be in the Bridge's background pool.
        self.expected_resume_backend.is_none() && self.live.as_ref().is_some_and(|source| source.active)
    }

    /// Only the owner-correlated, current State ticket reaches this path.
    pub(super) fn receive_runtime_state(&mut self, runtime_changed: bool, ticket: u64, result: Result<Value, String>) {
        self.state_ticket = None;
        let read_failed = result.is_err();
        if read_failed {
            self.error.get_or_insert(STATE_READ_FAILED);
            // A settled read failure says nothing about the pinned runtime.
            if self.live.as_ref().is_some_and(|source| self.expected_resume_backend.as_deref()
                .is_none_or(|expected| expected == source.backend.as_str())) { return; }
        }
        let valid = result.ok().filter(|value| {
            let backend = value["liveState"]["backendId"].as_str();
            self.expected_resume_backend.as_deref().is_none_or(|expected| backend == Some(expected)
                && self.selected.as_ref().is_some_and(|scope| value["sessionId"].as_str() == scope.target.session_id.as_deref()))
                && (!runtime_changed || self.live.as_ref().is_some_and(|old| backend == Some(old.backend.as_str())))
        });
        self.runtime_absent = self.expected_resume_backend.is_none() && !runtime_changed
            && !self.resume_pending() && valid.as_ref().is_some_and(Value::is_null);
        if !valid.as_ref().is_some_and(|info| self.adopt_runtime_info(info, ticket, !runtime_changed, false)) && !runtime_changed {
            // Only the explicit scoped null above proves runtime absence.
            if self.runtime_absent && self.error == Some(STATE_READ_FAILED) { self.error = None; }
            self.streaming = None;
            self.live = None;
            self.runtime_status = None;
            self.invalidate_idle();
            self.queue.unavailable();
        }
        if !read_failed { self.refresh_settled_history(); }
    }

    /// Correlated Resume outcome. The accepted info is the same SDK sample
    /// prepared and verified by Node for this activation, never a State reply.
    pub(super) fn receive_runtime_resume(&mut self, pending: &Pending, response: &Response,
        pre_dispatch: Option<PreDispatchRejection>) -> Option<BackendEvent>
    {
        let scope = pending.scope.as_ref()?;
        if self.current(pending) {
            let value = response.result.as_ref().ok().filter(|v| v["target"] == scope.target.wire(scope.revision));
            if let Some((value, backend)) = value.and_then(|v| Some((v, resume_backend(scope, v)?))) {
                let info = &value["info"];
                if self.resume_info_complete(info, &backend)
                    && self.adopt_runtime_info(info, response.ticket, true, true)
                {
                    // Retire only State's display permission. Its actual owner
                    // and pending entry still await their original settlement.
                    self.state_ticket = None;
                    self.refresh_settled_history();
                } else {
                    let _ = self.queue.observe_info(&scope.target, &backend, info);
                    self.expected_resume_backend = Some(backend);
                    self.refresh_state_now();
                }
            } else {
                self.error = Some(if pre_dispatch == Some(PreDispatchRejection::Busy) {
                    "resume not submitted: backend busy"
                } else if value.is_some_and(|v| v["phase"] == "not-sent") {
                    "resume rejected before activation"
                } else {
                    "resume outcome unconfirmed"
                });
                // Resample state without replaying activation.
                self.refresh_state_now();
            }
        }
        Some(BackendEvent::Changed)
    }

    fn resume_info_complete(&self, info: &Value, backend: &str) -> bool {
        let Some(source) = live_source(&info["liveState"]) else { return false; };
        let queue = &info["queuedMessages"];
        let queue_scope = &queue["queueScope"];
        let live = &info["liveState"];
        // Compare only real source and revision facts. An independently
        // observed replacement or newer lifecycle keeps the original State path.
        self.expected_resume_backend.as_deref().is_none_or(|expected| expected == backend)
            && self.live.as_ref().is_none_or(|old| old.backend == backend && old.revision <= source.revision)
            && self.early_lifecycle.as_ref().is_none_or(|(path, observed, _)|
                live["sessionPath"].as_str() != Some(path.as_str())
                    || (observed.backend == backend && observed.revision <= source.revision))
            && RuntimeStatus::parse(info).is_some() && live["events"].is_array()
            && info["isCompacting"].is_boolean() && info["pendingMessageCount"].as_u64().is_some()
            && super::queue_projection::summaries(queue).is_some()
            && live_source(queue_scope).is_some_and(|queue| queue.backend == backend)
            && queue_scope["cwd"] == live["cwd"] && queue_scope["sessionPath"] == live["sessionPath"]
    }

    fn adopt_runtime_info(&mut self, info: &Value, ticket: u64, may_confirm_idle: bool, from_resume: bool) -> bool {
        match self.hydrate_runtime_info(info, true, from_resume) {
            Hydration::Applied => {}
            // The current scoped State still owns the controls. A newer text delta
            // keeps its transcript, lifecycle and queue, including just after Send.
            Hydration::NewerLive if !from_resume && !may_confirm_idle => {
                self.adopt_runtime_controls(info, false);
                return true;
            }
            _ => return false,
        }
        self.adopt_runtime_controls(info, from_resume);
        if self.error == Some(STATE_READ_FAILED) { self.error = None; }
        self.runtime_absent = false;
        self.accept_metrics(&info["nativeControls"]["metrics"]);
        if let Some(revision) = self.project_queue_info(info) {
            // Use the actual correlation ticket that sampled SessionInfo.
            self.reconcile_queue_mutation(ticket, revision);
        }
        self.expected_resume_backend = None;
        if may_confirm_idle && self.streaming == Some(false) && positive_idle(info) {
            self.idle_confirmed = true;
        }
        true
    }

    fn adopt_runtime_controls(&mut self, info: &Value, from_resume: bool) {
        // Only these scoped receipts establish activation. A complete accepted
        // Resume also proves the active lease through Bridge's activation path.
        let source = self.live.as_mut().unwrap();
        source.active = from_resume || info["nativeControls"]["active"].as_bool().unwrap_or(source.active);
        if !source.active { self.invalidate_idle(); }
        // Resume bypasses the usual State admission-time idle invalidation.
        if from_resume { self.idle_confirmed = false; }
        self.runtime_status = RuntimeStatus::parse(info);
        if from_resume && let Some((read, _)) = self.mode_ticket.as_ref()
            && let Some(pending) = self.pending.get_mut(read) {
            // Retire the older mode projection, keeping its actual wire flight.
            pending.runtime_changed = true;
        }
        if from_resume && !self.mode_change_pending() {
            // This exact activation receipt carries Node's confirmed branch mode.
            // Drop any former display value before reusing the status parser.
            self.runtime_mode = None;
            self.runtime_mode = self.status_mode();
        }
        if (self.runtime_mode.is_none() || self.runtime_yolo.is_none()) && self.mode_ticket.is_none() {
            // YOLO still uses the existing exact-backend P4 receipt; no SDK read.
            if let Err(error) = self.read_runtime_mode() { self.error.get_or_insert(error); }
        }
    }

    pub(super) fn hydrate(&mut self, value: &Value, observe_streaming: bool) -> bool {
        self.hydrate_runtime_info(value, observe_streaming, false) == Hydration::Applied
    }

    fn hydrate_runtime_info(&mut self, value: &Value, observe_streaming: bool, require_projection: bool) -> Hydration {
        if !self.selected_on_host() { return Hydration::Rejected; }
        let scope = self.selected.as_ref().unwrap();
        if !scope.target.matches_snapshot(value) || value["sessionId"].as_str() != scope.target.session_id.as_deref() { return Hydration::Rejected; }
        let Some(mut source) = live_source(&value["liveState"]) else { return Hydration::Rejected; };
        let Some(running) = value["isStreaming"].as_bool() else { return Hydration::Rejected; };
        if let Some(old) = &self.live {
            if old.backend == source.backend && old.revision > source.revision { return Hydration::NewerLive; }
            if old.backend != source.backend && !observe_streaming { return Hydration::Rejected; }
        }
        let Some(browser) = self.history.get_mut(&scope.route) else { return Hydration::Rejected; };
        let projected = browser.project_state(self.epoch, scope.revision, value, self.history_executor.is_some()).is_ok();
        if !projected && (require_projection || !observe_streaming || !value["liveState"]["events"].is_array()) { return Hydration::Rejected; }
        // A scoped State can still report lifecycle when a cached transcript
        // keeps its own HistoryLive producer fence.
        let previous = self.live.as_ref().filter(|old| old.backend == source.backend);
        source.compacting_since = previous.and_then(|old| old.compacting_since);
        if let Some(old) = previous.filter(|old| old.revision == source.revision) {
            // Lifecycle events win over a racing snapshot of the same revision.
            source.lifecycle = old.lifecycle;
        } else if observe_streaming && let Some(compacting) = value["isCompacting"].as_bool() {
            source.set_compacting(compacting);
        }
        if observe_streaming {
            self.streaming = Some(source.lifecycle.unwrap_or(running));
            if running || value["isCompacting"].as_bool() == Some(true) {
                self.turn_history_refresh = TurnHistoryRefresh::Needed;
            }
        }
        if self.early_lifecycle.as_ref().is_some_and(|(path, early, _)|
            Some(path.as_str()) == scope.target.session_path.as_deref() && early.backend == source.backend) {
            let (_, early, running) = self.early_lifecycle.take().unwrap();
            if early.revision >= source.revision {
                source = early;
                self.streaming = Some(running);
            }
        }
        let replaced = self.live.as_ref().is_none_or(|old| old.backend != source.backend);
        let changed = replaced || self.live.as_ref().is_some_and(|old| old.revision != source.revision);
        if replaced || self.streaming == Some(false) { self.last_reply_at = None; }
        if replaced {
            if self.live.is_some() { self.send_previews = Default::default(); }
            self.runtime_status = None;
            self.invalidate_idle();
        }
        else if let Some(old) = &self.live { source.active = old.active; }
        self.live = Some(source);
        if changed { self.mark_runtime_changed(); }
        Hydration::Applied
    }
}

#[cfg(test)]
mod tests;
