//! Coordinate workbench reservations, sidebar selection and editor handoff.

use super::*;

impl BackendChat {
    /// A shell needs the worktree, even before the first conversation exists.
    pub(crate) fn terminal_scope(&self) -> Option<(u64, &str)> {
        match self.selection() {
            Some(s) if s.revision == self.revision => Some((s.revision, &s.target.cwd)),
            None if self.has_workspace() && self.catalog_open.is_none() => Some((self.revision, self.cwd())),
            _ => None,
        }
    }

    /// The workbench pane keeps the original view scope during a privately
    /// reserved navigation. Other selected-on-host operations are gated.
    pub(crate) fn workbench_display_selection(&self) -> Option<&Selection> {
        self.selection().filter(|_| self.available() && self.interactive && self.admission.selected)
    }

    pub(crate) fn workbench_source(&self, source: &Selection, revision: u64) -> bool {
        self.workbench_display_selection() == Some(source)
            && self.cwd == source.target.cwd && self.revision == revision && !self.hold_host_selection
            && self.catalog_open.is_none()
    }

    pub(crate) fn reserve_workbench_selection(&mut self, source: &Selection, revision: u64) -> bool {
        self.workbench_source(source, source.revision) && self.revision.checked_add(1) == Some(revision)
            && self.advance().is_ok()
    }

    /// The reserved operation was positively not submitted (no host change).
    pub(crate) fn cancel_workbench_reservation(&mut self, source: &Selection, revision: u64) {
        if self.revision == revision && self.selection() == Some(source) { self.revision = source.revision; }
    }

    /// A late/error result may already have changed the host. Reconcile only if
    /// no newer ordinary navigation has been queued (including visibility retire).
    pub(crate) fn recover_workbench_selection(&mut self, source: &Selection, revision: u64) {
        if self.revision == revision && self.selection() == Some(source) {
            if let Err(error) = self.activate(Some((source.route.clone(), source.target.clone()))) { self.error = Some(error); }
        }
    }

    pub(crate) fn workbench_session_route(&self, target: &ConversationTarget) -> Option<String> {
        // The effect receipt binds copy/fork to this cwd and migration to the
        // confirmed destination. Both use the exact saved path and session ID.
        if !target.valid() { return None; }
        let path = target.session_path.as_ref()?;
        let id = target.session_id.as_ref()?;
        match self.catalog.by_path(&target.cwd, path) {
            Some(row) => (row.target == *target).then(|| row.route.clone()),
            None => Some(session_route(path, id)),
        }
    }

    pub(crate) fn discovered_workbench_route(&self, target: &ConversationTarget) -> Option<&str> {
        self.catalog.session(target).filter(|row| row.target.cwd == self.cwd).map(|row| row.route.as_str())
    }

    pub(crate) fn workbench_local_drafts(&self) -> impl Iterator<Item = &str> {
        self.drafts.iter().filter(|(_, t)| t.cwd == self.cwd && t.session_path.is_none()).map(|(route, _)| route.as_str())
    }

    /// Retire the old list and host route before asking for the next registered
    /// project. Late list responses belong to the removed worktree's visibility.
    pub(crate) fn leave_removed_project(&mut self) {
        self.discover_startup_project();
        self.reload_project_selection(None);
    }

    // A retained checkout still owns its sessions, but the directory operation
    // stopped its SDK writers. Register the same route under a fresh revision.
    pub(crate) fn reopen_retained_project(&mut self) {
        let next = self.selected.clone().map(|s| (s.route, s.target));
        self.reload_project_selection(next);
    }

    fn reload_project_selection(&mut self, next: Option<(String, ConversationTarget)>) {
        self.visibility += 1;
        self.catalog_only = None;
        self.listed = false;
        self.list_failed = false;
        if let Some((route, target)) = &next && target.session_path.is_none() {
            self.draft_starts.remove(route);
        }
        if let Err(reason) = self.activate(next) { self.error = Some(reason); }
        else { self.prepare_selected_session(); }
        if self.active && let Err(reason) = self.refresh_list() { self.error = Some(reason); }
    }

    /// Only an explicit successful host rename can relocate a selection. Discovery
    /// (including seeing a familiar branch in another directory) never calls this.
    pub(crate) fn apply_project_rename(&mut self, cwd: &str, moved: &BTreeMap<String, String>,
        sessions: &BTreeMap<String, String>) -> bool {
        self.drafts.retain(|route, target| {
            let Some(next) = moved.get(&target.cwd) else { return true; };
            self.draft_starts.remove(route);
            if target.session_path.is_some() {
                self.draft_modes.remove(route);
                return false;
            }
            target.cwd.clone_from(next);
            true
        });
        let retired: Vec<_> = self.history.extract_if(.., |_, history| moved.contains_key(&history.target().cwd)).collect();
        if !retired.is_empty() { self.drop_history(retired); }
        let Some(next_cwd) = moved.get(&self.cwd).cloned().or_else(||
            (moved.is_empty() && self.cwd == cwd).then(|| self.cwd.clone())) else { return false; };
        self.cwd = next_cwd;
        let next = self.selected.clone().and_then(|source| {
            let mut next = source.clone();
            next.target.cwd.clone_from(&self.cwd);
            if let Some(path) = &source.target.session_path {
                if source.target.cwd != self.cwd {
                    let dest = sessions.get(path)?;
                    next.target.session_path = Some(dest.clone());
                    next.route = session_route(dest, next.target.session_id.as_deref()?);
                    self.adopt_migration(&source, &next);
                }
            }
            Some((next.route, next.target))
        });
        self.reload_project_selection(next);
        true
    }

    /// Only call with the exact positively correlated host selection. Do not
    /// dispatch a second select at the reserved revision.
    pub(crate) fn commit_workbench_selection(&mut self, source: &Selection, next: Selection) -> Result<(), &'static str> {
        if !self.workbench_source(source, next.revision) || next.revision <= source.revision {
            return Err("destination selection retired");
        }
        let switching = next.target.cwd != self.cwd;
        let moved = switching && next.target.session_path.is_some();
        let visibility = if switching { self.visibility.checked_add(1).ok_or("visibility space exhausted")? } else { self.visibility };
        self.activate_history(&next)?;
        self.retire_display();
        self.error = None;
        if switching {
            self.visibility = visibility; // fence old list requests, including A → B → A
            self.cwd.clone_from(&next.target.cwd);
            self.listed = false;
            self.list_failed = false;
        }
        if next.target.session_path.is_none() {
            self.drafts.insert(next.route.clone(), next.target.clone());
            self.seed_draft_mode(&next.route, &next.target);
        } else {
            if moved { self.adopt_migration(source, &next); }
            else { self.adopt_row(&next.route, next.target.clone()); }
            // Migration and an explicit Open on a copy/fork both request Resume.
            self.explicit_open = Some(next.revision);
        }
        self.selected = Some(next);
        self.admission.selected = true;
        if let Err(error) = self.read_missing_gates() { self.error = Some(error); }
        self.start_initial_history();
        let _ = self.refresh_list();
        Ok(())
    }

    pub(crate) fn has_current_list_request(&self) -> bool {
        self.pending.values().any(|p| p.method == Method::Sessions && p.visibility == self.visibility)
    }

    pub fn can_retry_list(&self) -> bool {
        self.list_failed && self.active && self.ready() && !self.closing
            && if self.startup_project { !self.has(Method::Status) } else { !self.has_current_list_request() }
    }

    pub fn refresh_list(&mut self) -> Result<u64, &'static str> {
        if !self.active || !self.ready() { return Err("workspace inactive"); }
        if self.startup_project {
            if self.has(Method::Status) { return Err("startup project pending"); }
            let result = self.request(Method::Status, json!({"startupProject": true}), None);
            self.list_failed = result.is_err();
            return result;
        }
        if self.has_current_list_request() { return Err("session list pending"); }
        let result = self.request(Method::Sessions, json!({"cwd": self.cwd}), None);
        self.list_failed = result.is_err();
        result
    }

    pub fn open_session_row(&mut self, route: &str) -> Result<(), &'static str> {
        let result = self.select(route);
        // Successful local selection includes deferred host registration.
        if result.is_ok() && self.interactive
            && self.selection().is_some_and(|s| s.route == route
            && s.target.cwd == self.cwd && s.target.session_path.is_some()) {
            self.arm_row_open();
        }
        result
    }

    pub(super) fn arm_row_open(&mut self) {
        if self.resume_pending() { return; }
        // A missing mode can be reobserved by an explicit Resume. The earlier
        // cache read keeps its wire request without delaying this click.
        if self.saved_runtime_active() && self.runtime_mode.is_some() { return; }
        self.explicit_open = Some(self.revision);
        self.error = None;
        if self.selected_on_host() {
            // A fresh click may reread missing gates; the pump never retries them.
            let _ = self.read_missing_gates();
        }
    }

    /// One activation attempt for a row click or the interactive home page.
    pub fn advance_row_open(&mut self) -> bool {
        if self.explicit_open != Some(self.revision) { return false; }
        if self.saved_runtime_active() && self.runtime_mode.is_some() {
            self.explicit_open = None;
            return true;
        }
        if !self.can_resume() { return false; }
        self.explicit_open = None;
        if let Err(error) = self.resume() { self.error = Some(error); }
        true
    }

    pub(crate) fn sidebar_route_target(&self, route: &str) -> Option<&ConversationTarget> {
        self.rows().iter().find(|row| row.route == route).map(|row| &row.target)
            .or_else(|| self.pending_alias().filter(|s| s.route == route).map(|s| &s.target))
            .or_else(|| self.drafts.get(route).filter(|t| t.cwd == self.cwd && t.session_path.is_none()))
    }

    pub fn select(&mut self, route: &str) -> Result<(), &'static str> {
        let target = self.sidebar_route_target(route).cloned().ok_or("unknown session route")?;
        if !self.local_selection_available() { return Err("workspace inactive"); }
        if let Some(scope) = self.selected.as_ref().filter(|s| s.route == route && s.target == target && s.revision == self.revision) {
            if !self.interactive || self.admission.selected || self.pending.values().any(|p|
                p.method == Method::ConversationSelect && p.scope.as_ref() == Some(scope)) { return Ok(()); }
        }
        self.activate(Some((route.to_owned(), target)))
    }

    pub(super) fn local_selection_available(&self) -> bool {
        self.active && !self.closing && self.has_workspace() && self.catalog_open.is_none()
            && matches!(self.owner.borrow().state(), OwnerState::Dormant | OwnerState::Connecting | OwnerState::Ready)
    }

    pub fn clear_selection(&mut self) -> Result<(), &'static str> {
        if !self.local_selection_available() { return Err("workspace inactive"); }
        if self.selected.is_some() { self.activate(None)?; }
        Ok(())
    }

    /// A UUID route comes from the explicit new-draft action or the verified catalog.
    pub fn is_unallocated_route(&self, route: &str) -> bool {
        route.strip_prefix("local-draft:").is_some_and(pion_native_dev::draft_persistence::uuid_v4)
            && self.drafts.get(route).is_none_or(|target| target.session_path.is_none())
            && self.rows().iter().all(|row| row.route != route)
    }

    pub(crate) fn can_discard_local_draft(&self, cwd: &str, route: &str) -> bool {
        self.active && !self.closing && self.interactive && self.cwd == cwd && self.is_unallocated_route(route)
            && self.drafts.get(route).is_none_or(|target| target.cwd == cwd)
            && self.sending_route.as_deref() != Some(route)
            && !self.parked_sends.values().any(|(sending, receipt)| sending == route && receipt.target.cwd == cwd)
            && !matches!(self.draft_starts.get(route), Some(draft_start::DraftStart::Pending(_)))
            && (self.route() != Some(route) || self.revision < SAFE_INTEGER && self.catalog_open.is_none())
    }

    /// A discard receipt retires only the exact unallocated route. In
    /// particular a hidden route never drives host selection.
    pub(crate) fn retire_local_draft(&mut self, cwd: &str, route: &str) -> bool {
        if !self.is_unallocated_route(route) || self.drafts.get(route).is_some_and(|t| t.cwd != cwd) { return false; }
        if self.selection().is_some_and(|s| s.route == route && s.target.cwd == cwd) {
            // Activate mutates the local selection before dispatching its wire
            // retirement. A transient submission error must not resurrect it.
            let _ = self.activate(None);
            if self.route() == Some(route) { return false; }
        }
        self.drafts.remove(route);
        self.draft_modes.remove(route);
        self.draft_starts.remove(route);
        true
    }

    pub fn select_draft(&mut self, route: &str) -> Result<(), &'static str> {
        if !self.available() || !self.interactive || self.catalog_open.is_some()
            || !route.strip_prefix("local-draft:").is_some_and(pion_native_dev::draft_persistence::uuid_v4)
        {
            return Err("new conversation unavailable");
        }
        self.drafts.entry(route.to_owned()).or_insert_with(|| ConversationTarget::new_session(self.cwd.clone()));
        self.select(route)
    }

    pub(super) fn seed_draft_mode(&mut self, route: &str, target: &ConversationTarget) {
        if self.interactive && target.session_path.is_none()
            && self.is_unallocated_route(route) && self.drafts.get(route) == Some(target)
        {
            self.draft_modes.entry(route.to_owned()).or_insert(ConversationMode::Build);
        }
    }

    /// Record an explicit user mode choice only for the exact unallocated draft.
    /// This is local intent; established runtime mode comes from the host.
    pub fn choose_draft_mode(&mut self, scope: &Selection, mode: ConversationMode) -> Result<(), &'static str> {
        if !self.available() || !self.interactive || self.selection() != Some(scope)
            || scope.target.session_path.is_some() || self.drafts.get(&scope.route) != Some(&scope.target) {
            return Err("draft mode choice unavailable");
        }
        self.draft_modes.insert(scope.route.clone(), mode);
        Ok(())
    }

    pub(super) fn advance(&mut self) -> Result<u64, &'static str> {
        self.revision = self.revision.checked_add(1).filter(|v| *v <= SAFE_INTEGER).ok_or("selection space exhausted")?;
        Ok(self.revision)
    }

    pub(super) fn retire_display(&mut self) {
        self.send_previews = Default::default();
        if let Some(receipt) = self.admission.attempt.take()
            && let Some(route) = self.sending_route.take() {
            self.parked_sends.insert(receipt.ticket, (route, receipt));
        }
        if self.closing {
            self.display_dirty_again = false;
            self.display_history_dirty = false;
            self.display_state_ticket = None;
        }
        self.retire_selected_history();
        self.retire_catalog_open(false);
        self.retire_draft_start();
        self.explicit_open = None;
        self.tool_images.retire();
        if let Some(scope) = &self.selected {
            if let Some(browser) = self.history.get_mut(&scope.route) { browser.set_active(false); }
        }
        self.admission.selected = false;
        self.set_trust(TrustStatus::Unavailable);
        self.admission.policy_ready = false;
        self.live = None;
        self.runtime_status = None;
        self.status_dirty = false;
        self.queue = QueueProjection::default();
        self.queue_remove.notice = None;
        self.early_lifecycle = None;
        self.state_ticket = None;
        self.runtime_absent = false;
        self.expected_resume_backend = None;
        self.invalidate_idle();
        self.streaming = None;
        self.last_reply_at = None;
        self.turn_history_refresh = TurnHistoryRefresh::Current;
    }
    pub(super) fn activate(&mut self, selection: Option<(String, ConversationTarget)>) -> Result<(), &'static str> {
        let revision = self.advance()?;
        self.retire_display();
        if let Some((route, target)) = &selection {
            // New and catalog-restored UUIDs share this path. Keep an explicit
            // choice across reselection and seed the default before host work.
            self.seed_draft_mode(route, target);
        }
        self.selected = selection.map(|(route, target)| Selection { route, target, revision });
        self.error = None;
        if let Some(scope) = self.selected.clone() {
            self.activate_history(&scope)?;
            // Queue the new intent before any independent disk read.
            let registration = if self.interactive { self.register_selection() } else { Ok(()) };
            self.start_initial_history();
            registration?;
        } else {
            self.retire_host_selection()?;
        }
        Ok(())
    }
    pub(super) fn activate_history(&mut self, scope: &Selection) -> Result<(), &'static str> {
        let retired = if let Some(target) = scope.target.history_target() {
            if let Some(browser) = self.history.get_mut(&scope.route).filter(|b| b.target() == &target) {
                browser.activate(self.epoch, scope.revision)?;
                None
            } else {
                let open = if self.interactive { HistoryLive::new_windowed } else { HistoryLive::new };
                self.history.insert(scope.route.clone(), open(target, self.epoch, scope.revision)?)
            }
        } else {
            self.history.remove(&scope.route)
        };
        if let Some(retired) = retired { self.drop_history(retired); }
        Ok(())
    }
    /// Own the existing host incarnation until its accepted draft clear drains.
    /// Local selection and visibility still retire immediately.
    pub fn set_draft_transaction_hold(&mut self, hold: bool) {
        let released = self.hold_host_selection && !hold;
        self.hold_host_selection = hold;
        if released { self.advance_deferred_selection(); }
    }
    pub(super) fn advance_deferred_selection(&mut self) {
        if !self.hold_host_selection && self.deferred_host_selection && self.ready() {
            // Keep an undispatched selection intent until the owner accepts it.
            // A full request lane or a not-yet-ready owner leaves the latest
            // local selection intact; no conversation mutation is replayed.
            let result = if self.active && self.selected.is_some() { self.register_selection() }
                else { self.retire_host_selection() };
            if let Err(error) = result { self.error = Some(error); }
            if !self.deferred_host_selection && self.active { self.start_initial_history(); }
        }
    }
    pub fn renew_allocated_draft_authority(&mut self, route: &str, target: &ConversationTarget) -> Result<(), &'static str> {
        if target.session_path.is_none() || self.drafts.get(route) != Some(target)
            || !self.selected.as_ref().is_some_and(|s| s.route == route && s.target == *target) {
            return Err("allocated draft no longer selected");
        }
        // The host already matches Send's bound target at the source revision.
        // An extra registration here would supersede the reserved catalog click.
        if self.preserves_catalog_draft() { return Ok(()); }
        if !self.available() { return Err("allocated draft no longer selected"); }
        // The journal renews the selection, but the allocated draft is still
        // showing the same Send while its first real user entry loads.
        let previews = std::mem::take(&mut self.send_previews);
        let result = self.activate(Some((route.to_owned(), target.clone())));
        self.send_previews = previews;
        result
    }
    /// Workspace keeps the old model projection only while this exact auxiliary registration is live.
    pub(crate) fn allocated_draft_registration_pending(&self, selection: &Selection) -> bool {
        self.available() && self.selection() == Some(selection) && self.revision == selection.revision
            && (self.deferred_host_selection || self.pending.values().any(|p|
                p.method == Method::ConversationSelect && self.current(p)))
    }

    pub(super) fn finish_selection_registration(&mut self, result: Result<u64, &'static str>) -> Result<(), &'static str> {
        match result {
            Ok(_) => { self.deferred_host_selection = false; Ok(()) }
            // These failures occur before transport admission. Only selection
            // registration is retained; Send/resume and disk failures stay final.
            Err("owner not ready" | "owner request admission" | "agent command admission failed") => {
                self.deferred_host_selection = true;
                Ok(())
            }
            Err(error) => { self.deferred_host_selection = false; Err(error) }
        }
    }
    pub(super) fn register_selection(&mut self) -> Result<(), &'static str> {
        self.deferred_host_selection = true;
        if self.hold_host_selection || !self.ready() { return Ok(()); }
        let selection = self.selection().ok_or("no selected session")?;
        if selection.target.cwd != self.cwd { return self.retire_host_selection(); }
        if self.pending.values().any(|p| p.method == Method::ConversationSelect
            && p.visibility == self.visibility && p.scope.as_ref() == Some(selection)) {
            self.deferred_host_selection = false;
            return Ok(());
        }
        let target = selection.target.wire(self.revision);
        let result = self.query(Method::ConversationSelect, json!({"target": target, "viewEpoch": self.epoch}));
        self.finish_selection_registration(result)
    }
    pub(super) fn retire_host_selection(&mut self) -> Result<(), &'static str> {
        if self.interactive && self.has_workspace() {
            self.deferred_host_selection = true;
            if self.hold_host_selection || !self.ready() { return Ok(()); }
            let target = ConversationTarget::new_session(self.cwd.clone()).wire(self.revision);
            let result = self.request(Method::ConversationSelect, json!({"target": target, "viewEpoch": self.epoch}), None);
            return self.finish_selection_registration(result);
        }
        self.deferred_host_selection = false;
        Ok(())
    }
}
