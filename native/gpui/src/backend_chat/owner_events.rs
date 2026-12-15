//! Dispatch owner events, responses and rejections to their originating requests.

use super::*;

impl BackendChat {
    /// Feed each event from the parent's single `owner.borrow_mut().poll()` in
    /// FIFO order, after releasing the owner borrow. Consume each result before
    /// feeding the next event (particularly scope changes and panel pushes).
    pub(crate) fn handle_event_with_sidebar_open(&mut self, event: OwnerEvent, sidebar_open_waiting: bool) -> Option<BackendEvent> {
        let retry_select = matches!(&event, OwnerEvent::Ready { .. } | OwnerEvent::Rejected { .. })
            || matches!(&event, OwnerEvent::Response(reply) if reply.result.as_ref().err().is_none_or(|error| error != "operation-busy"));
        let output = match self.tool_image_owner_event(&event) {
            Some(output) => output,
            None => self.handle_owner_event(event, sidebar_open_waiting),
        };
        // Ready and drained request events may free admission for the latest
        // local selection. This lane never replays a conversation mutation.
        if retry_select { self.advance_deferred_selection(); }
        self.advance_display_recovery();
        let images_changed = self.sync_tool_images();
        output.or_else(|| images_changed.then_some(BackendEvent::Changed))
    }

    #[cfg(test)]
    pub(crate) fn handle_event(&mut self, event: OwnerEvent) -> Option<BackendEvent> {
        self.handle_event_with_sidebar_open(event, false)
    }

    pub(super) fn handle_owner_event(&mut self, event: OwnerEvent, sidebar_open_waiting: bool) -> Option<BackendEvent> {
        match event {
            OwnerEvent::Ready { epoch } if epoch == self.epoch => {
                self.start_initial_history();
                if self.active && self.ready() && !self.listed {
                    if let Err(error) = self.refresh_list() { self.error = Some(error); }
                }
                Some(BackendEvent::Owner(OwnerEvent::Ready { epoch }))
            }
            OwnerEvent::Fault { epoch, code } if epoch == self.epoch => {
                self.closing = true;
                self.retire_display();
                self.error = Some(code);
                Some(BackendEvent::Owner(OwnerEvent::Fault { epoch, code }))
            }
            OwnerEvent::Closed { epoch } if epoch == self.epoch => {
                self.closing = true;
                self.retire_display();
                self.tool_images.closed();
                self.outputs = Default::default();
                let retired = self.history.values_mut().map(|browser| browser.take_closed(epoch)).collect::<Vec<_>>();
                self.admission.owner_closed(epoch);
                self.sending_route = None;
                self.parked_sends.clear();
                // A joined owner settles transport ownership, not whether the
                // original startup took effect. Do not leave drafts Pending.
                let starts: Vec<_> = self.pending.values().filter(|p| p.method == Method::ConversationStart)
                    .filter_map(|p| p.scope.clone()).collect();
                for scope in starts { self.finish_draft_start(&scope, None, false, false); }
                self.pending.clear();
                self.catalog_open = None;
                self.history_roots.clear();
                self.history_continuations.clear();
                let discarded = std::mem::take(&mut self.history_work);
                let live_work = self.live_history_work.take();
                self.drop_history((retired, discarded, live_work));
                self.workbench_plan.clear();
                self.queue_remove = QueueMutation::default();
                self.queue_edit = queue_edit::QueueEdits::default();
                Some(BackendEvent::Owner(OwnerEvent::Closed { epoch }))
            }
            OwnerEvent::Response(response) => {
                if response.connection_epoch != self.epoch { return None; }
                if response.method == Method::HistoryPage && self.output_pending(response.ticket) {
                    self.settle_output(response);
                    return None;
                }
                if response.method == Method::HistoryPage
                    && let Some(slot) = self.read_ahead.as_mut().filter(|r| r.ticket == response.ticket) {
                    if response.result.is_ok() { slot.ready = Some(response); }
                    else { self.read_ahead = None; }
                    return None;
                }
                if response.method == Method::BusinessRequest && self.workbench_plan.contains_key(&response.ticket) {
                    return self.finish_workbench_plan(&response);
                }
                if !self.pending.get(&response.ticket).is_some_and(|p| p.method == response.method) {
                    return Some(BackendEvent::Owner(OwnerEvent::Response(response)));
                }
                let pending = self.pending.remove(&response.ticket).unwrap();
                self.receive(pending, response, sidebar_open_waiting)
            }
            OwnerEvent::Rejected { ticket } => {
                if self.reject_output(ticket) { return None; }
                if self.read_ahead.as_ref().is_some_and(|r| r.ticket == ticket) {
                    self.read_ahead = None;
                    return None;
                }
                // A local rejection proves the setter was never dispatched.
                if let Some(flight) = self.workbench_plan.remove(&ticket) {
                    return self.owns_plan_mutation(&flight).then_some(BackendEvent::Changed);
                }
                self.rejected(ticket)
            },
            OwnerEvent::Domain(Incoming::Event { connection_epoch, channel, sequence, value }) => {
                if connection_epoch != self.epoch { return None; }
                match channel.as_str() {
                    "pion:display-invalidated" => {
                        if pion_native_dev::agent_wire::display_invalidated_domains(&value).is_some_and(|bits| bits & 1 != 0)
                            && !self.closing {
                            self.display_dirty_again = true;
                        }
                        None
                    }
                    "pion:agent-run-telemetry" => self.accept_metrics(&value).then_some(BackendEvent::Changed),
                    "pion:agent-state" => {
                        // A push may be legacy/cached. Use only an exact target's
                        // metadata changes as a hint for a current scoped State GET.
                        let scope = self.selection().filter(|s| self.selected_on_host()
                            && s.target.matches_snapshot(&value)
                            && value["sessionId"].as_str() == s.target.session_id.as_deref())?;
                        let source = live_source(&value["liveState"])?;
                        let pinned = self.live.as_ref().is_some_and(|old| old.backend == source.backend);
                        if !pinned {
                            if self.expected_resume_backend.as_ref().is_some_and(|id| id != &source.backend)
                                || scope.target.session_path.is_none() || self.waiting_send() { return None; }
                            self.runtime_status = None;
                            self.invalidate_idle();
                            if self.live.is_some() || self.state_ticket.is_none() {
                                self.live = None;
                                self.refresh_state_now();
                            }
                            return Some(BackendEvent::Changed);
                        }
                        if !self.hydrate(&value, true) { return None; }
                        let status = RuntimeStatus::parse(&value);
                        let status_changed = value.get("nativeControls").is_some() && self.runtime_status != status;
                        let switches_changed = status_changed && self.runtime_status.as_ref().is_some_and(|old|
                            status.as_ref().is_none_or(|new| !old.same_switches(new)));
                        // A legacy push can revoke idle; only the scoped read
                        // can grant it, especially after send acceptance.
                        let idle = positive_idle(&value) && self.streaming != Some(true);
                        if !idle {
                            self.idle_confirmed = false;
                            self.mark_runtime_changed();
                        }
                        // A same-runtime switch hint does not replace the confirmed model or meter.
                        if switches_changed && !status.as_ref().is_some_and(|s| s.active) { self.runtime_status = None; }
                        if !self.waiting_send() {
                            if switches_changed || (!self.idle_confirmed && idle && self.state_ticket.is_none()) {
                                self.refresh_state_now();
                            } else if status_changed {
                                self.request_status_sample();
                            }
                        }
                        Some(BackendEvent::Changed)
                    }
                    "pion:agent-event" if value["type"] == "session_info_changed" => {
                        self.session_name_changed(&value).then_some(BackendEvent::Changed)
                    }
                    "pion:agent-event" => {
                        let queue_changed = self.project_queue_event(&value);
                        (self.live_event(&value) || queue_changed).then_some(BackendEvent::Changed)
                    }
                    "pion:agent-running-sessions" => {
                        if !self.ready() { return None; }
                        // Complete owner-wide replacement; absence before a valid snapshot is unknown.
                        let paths = value.as_array()?.iter().map(|item| {
                            let path = item.as_str()?;
                            (Path::new(path).is_absolute() && !path.contains('\0')).then(|| path.to_owned())
                        }).collect::<Option<BTreeSet<_>>>()?;
                        if self.running_paths.as_deref() == Some(&paths) { return None; }
                        // This list tracks busy paths, not backend lifetime. Only the
                        // scoped State result can retire the producer and its metrics.
                        let stopped_running = self.session_path().is_some_and(|path| !paths.contains(path)
                            && self.running_paths.as_ref().is_some_and(|old| old.contains(path)));
                        self.running_paths = Some(std::rc::Rc::new(paths));
                        if stopped_running && !self.waiting_send() { self.refresh_state_now(); }
                        Some(BackendEvent::Changed)
                    }
                    "pion:agent-sessions" => self.accept_session_push(&value, sidebar_open_waiting),
                    // Pending card pushes are owner-wide arrays. Panel filters their
                    // exact cwd/path and fences each resolution/refresh itself.
                    _ => Some(BackendEvent::Owner(OwnerEvent::Domain(Incoming::Event { connection_epoch, channel, sequence, value }))),
                }
            }
            other => Some(BackendEvent::Owner(other)),
        }
    }

    pub(super) fn current(&self, pending: &Pending) -> bool {
        self.active && !self.closing && pending.visibility == self.visibility && pending.scope == self.selected
    }
    pub(super) fn receive(&mut self, pending: Pending, response: Response, sidebar_open_waiting: bool) -> Option<BackendEvent> {
        let current = self.current(&pending);
        // receive is reached only for this owner's matched method and ticket.
        let pre_dispatch = PreDispatchRejection::from_correlated_response(&response);
        match pending.method {
            Method::ConversationStart => {
                let scope = pending.scope?;
                self.finish_draft_start(&scope, response.result.as_ref().ok(), current, pre_dispatch.is_some());
            }
            Method::ConversationSend => {
                let failure = pre_dispatch.map(|PreDispatchRejection::Busy| SendFailure::OperationPending);
                return self.finish_send(response.ticket, response.result.ok(), current, failure);
            }
            Method::ConversationResume => return self.receive_runtime_resume(&pending, &response, pre_dispatch),
            Method::ConversationAbort => {
                let scope = pending.scope?;
                let value = response.result.ok();
                let outcome = if pre_dispatch == Some(PreDispatchRejection::Busy) {
                    StopOutcome::NotSent
                } else {
                    value.as_ref().filter(|v| stop_target_matches(&scope, &v["target"]))
                        .map_or(StopOutcome::Unknown, |v| match v["phase"].as_str() {
                            Some("accepted") => StopOutcome::Accepted,
                            Some("not-sent") => StopOutcome::NotSent,
                            _ => StopOutcome::Unknown,
                        })
                };
                // First Send can bind the same visible UUID while Abort is in flight.
                let current = current || (self.active && !self.closing && pending.visibility == self.visibility
                    && self.revision == scope.revision && self.selection().is_some_and(|s|
                        s.route == scope.route && s.revision == scope.revision));
                if outcome == StopOutcome::Accepted && (current || self.same_runtime(&scope.target)) {
                    self.refresh_state_now();
                }
                return Some(BackendEvent::StopFinished { outcome, current });
            }
            Method::QueueEdit => return Some(self.finish_queue_edit(response.ticket, response.result.as_ref().ok(), current, false)),
            Method::QueueRemove | Method::QueueMove | Method::QueueSend => {
                self.finish_queue_mutation(response.ticket, pending.method, response.result.as_ref().ok(), current,
                    pre_dispatch == Some(PreDispatchRejection::Busy));
            }
            Method::HistoryPage | Method::HistoryIndex => {
                return self.history_response(pending, response);
            }
            Method::Status if !self.closing && self.startup_project => {
                let cwd = response.result.ok().and_then(|value| {
                    let cwd = value["startupCwd"].as_str()?;
                    pion_native_dev::native_paths::normalize_cwd(cwd).filter(|normalized| normalized == cwd)
                });
                if let Some(cwd) = cwd {
                    self.cwd = cwd;
                    self.startup_project = false;
                    self.error = None;
                    if self.active {
                        if let Err(error) = self.refresh_list() { self.error = Some(error); }
                    }
                } else {
                    self.list_failed = true;
                    self.error = Some("startup project lookup failed");
                }
            }
            // List belongs to visibility/cwd, independent of session selection.
            Method::Sessions if self.active && !self.closing && pending.visibility == self.visibility => {
                if let Err(error) = response.result.map_err(|_| "session list failed")
                    .and_then(|v| self.accept_list_inner(&v, sidebar_open_waiting)) {
                    self.list_failed = true;
                    self.error = Some(error);
                }
            }
            Method::ConversationSelect if pre_dispatch == Some(PreDispatchRejection::Busy) && (current
                || (!self.active && !self.closing && pending.visibility == self.visibility && pending.scope.is_none())) => {
                // G1 refused admission before service.request. The deferred
                // boolean refers to the latest local intent, never this frame.
                self.deferred_host_selection = true;
            }
            Method::ConversationSelect if current && pending.scope.is_some() => {
                let scope = pending.scope.unwrap();
                if response.result.is_ok_and(|v| v["phase"] == "accepted" && v["target"] == scope.target.wire(scope.revision)) {
                    self.admission.selected = true;
                    if let Err(error) = self.read_missing_gates() { self.error = Some(error); }
                    let _ = self.refresh_state();
                } else {
                    self.fail_runtime_prerequisite(Method::ConversationSelect, "selection receipt did not confirm target");
                }
            }
            Method::TrustGet if current && !self.trust_pending_for_project() => {
                let trust = response.result.map_or(TrustStatus::Unavailable, |v| trust_status(&v, &self.cwd));
                self.set_trust(trust);
                if trust == TrustStatus::Unavailable {
                    self.fail_runtime_prerequisite(Method::TrustGet, "project trust read failed");
                }
            }
            // Trust is workspace-wide, even if a different row was selected while saving.
            Method::TrustSet if pending.scope.as_ref().is_some_and(|scope| scope.target.cwd == self.cwd) => {
                let trust = response.result.map_or(TrustStatus::Unavailable, |v| trust_status(&v, &self.cwd));
                if self.selected_on_host() {
                    self.set_trust(trust);
                    if trust != TrustStatus::Trusted {
                        self.fail_runtime_prerequisite(Method::TrustSet, "trust approval not confirmed");
                    }
                }
            }
            Method::PolicyGet if current => {
                self.admission.policy_ready = response.result.is_ok_and(|v| policy_ready(&v, &self.cwd));
                if !self.policy_ready() { self.fail_runtime_prerequisite(Method::PolicyGet, "project policy read failed"); }
            }
            Method::State if current && self.state_ticket == Some(response.ticket) => {
                // Metadata-only recovery is not a new transcript/lifecycle
                // receipt. Keep its pinned producer until full events arrive;
                // its unchanged revision remains eligible for later hydration.
                let metadata_only = self.display_state_ticket == Some(response.ticket)
                    && response.result.as_ref().is_ok_and(|value| value.is_object()
                        && !value["liveState"]["events"].is_array());
                self.receive_runtime_state(pending.runtime_changed || metadata_only, response.ticket, response.result);
            }
            Method::BusinessRequest if current && self.mode_ticket.as_ref().is_some_and(|(ticket, _)| *ticket == response.ticket) => {
                let (ticket, backend) = self.mode_ticket.take().unwrap();
                let scope = pending.scope.unwrap();
                if self.live.as_ref().is_some_and(|source| source.backend == backend) {
                    let snapshot = response.result.ok().and_then(|v| mode_receipt(&v, &scope, ticket, &backend));
                    if let Some(snapshot) = snapshot {
                        self.runtime_yolo = snapshot.active.then_some(snapshot.yolo);
                        if !pending.runtime_changed {
                            if snapshot.active { self.runtime_mode = snapshot.conversation_mode(); }
                            else {
                                self.live.as_mut().unwrap().active = false;
                                self.invalidate_idle();
                            }
                        }
                    } // A settled read error leaves confirmed runtime facts intact.
                }
            }
            _ => return None,
        }
        Some(BackendEvent::Changed)
    }

    pub(super) fn rejected(&mut self, ticket: u64) -> Option<BackendEvent> {
        let Some(pending) = self.pending.remove(&ticket) else {
            return Some(BackendEvent::Owner(OwnerEvent::Rejected { ticket }));
        };
        let current = self.current(&pending);
        match pending.method {
            // ClientEvent::Rejected is emitted before submitting a request frame.
            Method::ConversationStart => self.finish_draft_start(pending.scope.as_ref()?, None, current, true),
            Method::ConversationSelect if current
                || (!self.active && !self.closing && pending.visibility == self.visibility && pending.scope.is_none()) => {
                self.deferred_host_selection = true;
            }
            Method::ConversationSend => return self.finish_send(ticket, None, current, Some(SendFailure::ClientRejected)),
            Method::ConversationResume if current => {
                self.error = Some("resume not submitted");
            }
            Method::ConversationAbort => return Some(BackendEvent::StopFinished { outcome: StopOutcome::NotSent, current }),
            Method::QueueEdit => return Some(self.finish_queue_edit(ticket, None, current, true)),
            Method::QueueRemove | Method::QueueMove | Method::QueueSend => self.finish_queue_mutation(ticket, pending.method, None, current, true),
            Method::TrustGet if current && !self.trust_pending_for_project() => {
                self.fail_runtime_prerequisite(Method::TrustGet, "project trust read rejected");
            }
            Method::PolicyGet if current => {
                self.fail_runtime_prerequisite(Method::PolicyGet, "project policy read rejected");
            }
            Method::TrustSet if pending.scope.as_ref().is_some_and(|scope| scope.target.cwd == self.cwd) => {
                self.fail_runtime_prerequisite(Method::TrustSet, "trust approval was not sent");
            }
            Method::State => {
                if current && self.state_ticket == Some(ticket) { self.state_ticket = None; }
            }
            Method::BusinessRequest if current && self.mode_ticket.as_ref().is_some_and(|(t, _)| *t == ticket) => {
                self.mode_ticket = None;
            }
            Method::HistoryPage | Method::HistoryIndex => {
                let root = self.history_roots.remove(&ticket).unwrap_or(ticket);
                let current = self.history_current(&pending) && !pending.history_retired;
                if current {
                    if let Some(browser) = pending.scope.as_ref().and_then(|s| self.history.get_mut(&s.route))
                        .filter(|b| b.holds_work(ticket)) {
                        let discarded = browser.take_admission_failure(ticket);
                        self.drop_history(discarded);
                    }
                } else {
                    self.discard_history_work(&pending, ticket);
                }
                self.finish_retired_history(root, current);
                return pending.history_finished(root, false, current).or(Some(BackendEvent::Changed));
            }
            Method::Status if self.startup_project => {
                self.list_failed = true;
                self.error = Some("startup project lookup failed");
            }
            Method::Sessions if self.active && pending.visibility == self.visibility => {
                self.list_failed = true;
                self.error = Some("session list rejected");
            },
            _ if current => self.error = Some("workspace request rejected"),
            _ => {},
        }
        Some(BackendEvent::Changed)
    }
}
