//! Schedule history reads and apply only the results owned by this selection.

use super::*;

impl BackendChat {
    /// Inject once before consuming owner events. Tests may enqueue the same
    /// jobs manually. The callback must dispatch, not block the UI pump.
    pub(crate) fn set_history_executor(&mut self, executor: impl Fn(HistoryJob) + 'static) {
        if self.history_executor.is_none() { self.history_executor = Some(Rc::new(executor)); }
    }
    pub(crate) fn set_history_async_executor(&mut self, executor: impl Fn(HistoryTask) + 'static) {
        if self.history_async_executor.is_none() { self.history_async_executor = Some(Rc::new(executor)); }
    }
    pub(super) fn drop_history(&self, stale: impl Send + 'static) {
        if let Some(run) = &self.history_executor { run(Box::new(move || drop(stale))); }
    }
    pub(super) fn retire_selected_history(&mut self) {
        if let Some(old) = self.read_ahead.take() { self.drop_history(old); }
        let Some(scope) = &self.selected else { return; };
        for pending in self.pending.values_mut().chain(self.history_continuations.values_mut())
            .chain(self.history_work.values_mut().map(|work| &mut work.pending)) {
            if matches!(pending.method, Method::HistoryPage | Method::HistoryIndex) && pending.scope.as_ref() == Some(scope) {
                pending.history_retired = true;
            }
        }
        for work in self.history_work.values() {
            if work.pending.scope.as_ref() == Some(scope) && let Some(cancel) = &work.cancel {
                cancel.0.store(true, Ordering::Release);
            }
        }
        if let Some(work) = self.live_history_work.as_mut() { work.scope = None; }
        if let Some(browser) = self.history.get_mut(&scope.route) {
            let retired = browser.interrupt_read();
            self.drop_history(retired);
        }
    }

    pub(super) fn start_initial_history(&mut self) {
        if !self.active || !self.ready() { return; }
        // A mounted SDK window already has a reading position. Let Workspace
        // refresh it from the measured rows instead of switching to Latest.
        if self.history().is_some_and(|b| (!b.loaded() || (b.needs_source_refresh() && b.is_complete_mode()))
            && !b.pending() && b.error().is_none()) {
            if let Err(error) = self.request_history(HistoryAction::Latest, None, false) { self.error = Some(error); }
        }
    }
    pub(super) fn refresh_settled_history(&mut self) {
        if self.turn_history_refresh != TurnHistoryRefresh::Needed || !self.turn_runtime_settled() { return; }
        let Some(route) = self.route().map(str::to_owned) else { return; };
        let Some(history) = self.history.get_mut(&route).filter(|view| view.loaded() && !view.pending()) else { return; };
        // Workspace owns the measured reading anchor and its placement. Retire
        // old-source coordinates here; it will issue one anchored source read
        // after the actual pending request drains, even for an older window.
        history.invalidate_source();
        self.turn_history_refresh = TurnHistoryRefresh::Current;
    }
    pub(super) fn finish_settled_history(&mut self, ticket: u64, accepted: bool) {
        if self.turn_history_refresh == TurnHistoryRefresh::Reading(ticket) {
            self.turn_history_refresh = if !accepted { TurnHistoryRefresh::Failed }
                else if self.turn_runtime_settled() { TurnHistoryRefresh::Current }
                else { TurnHistoryRefresh::Needed };
        }
        self.refresh_settled_history();
    }
    pub(super) fn finish_retired_history(&mut self, root: u64, current: bool) {
        // A reserved revision can hide a root without replacing this exact
        // refresh state. Settle it before a reservation can restore the view.
        if current || self.turn_history_refresh == TurnHistoryRefresh::Reading(root) {
            self.finish_settled_history(root, false);
        }
    }
    pub(crate) fn history_root_ticket(&self, wire: u64) -> u64 {
        self.history_roots.get(&wire).copied()
            .or_else(|| self.history_work.get(&wire).map(|work| work.root)).unwrap_or(wire)
    }
    pub(crate) fn history_read_roots(&self) -> Vec<(u64, bool)> {
        self.pending.iter().filter(|(_, pending)| matches!(pending.method, Method::HistoryPage | Method::HistoryIndex))
            .map(|(wire, pending)| (self.history_root_ticket(*wire), pending.method == Method::HistoryIndex))
            .chain(self.history_continuations.iter().map(|(root, pending)| (*root, pending.method == Method::HistoryIndex)))
            .chain(self.history_work.values().map(|work| (work.root, work.pending.method == Method::HistoryIndex)))
            .collect::<BTreeSet<_>>().into_iter().collect()
    }

    /// Pump after the owner's events and the view's current gesture guards.
    /// Completed local work adopts once or retires its logical root. Every
    /// dispatched continuation keeps its own actual pending slot.
    pub fn advance_history_load(&mut self) -> Option<BackendEvent> {
        if let Some(output) = self.advance_history_work() { return Some(output); }
        if self.advance_outputs() { return Some(BackendEvent::Changed); }
        let live_changed = self.advance_live_history_work();
        let Some((&root, _)) = self.history_continuations.first_key_value() else {
            return live_changed.then_some(BackendEvent::Changed);
        };
        let pending = self.history_continuations.remove(&root)?;
        let current = self.history_current(&pending);
        let fresh_owner = self.ready() && self.owner.borrow().connection_epoch() == self.epoch;
        let browser = pending.scope.as_ref().and_then(|scope| self.history.get_mut(&scope.route))
            .filter(|browser| browser.continuation_root() == Some(root));
        let owned = browser.is_some();
        let current = current && !pending.history_retired;
        if !current || !fresh_owner || !owned || browser.as_ref().is_some_and(|b| b.continuation_source_retired()) {
            // Even a stale selection can still own this local staging slot
            // (for example, a reserved revision before its final selection).
            if let Some(browser) = browser {
                if current && !fresh_owner {
                    let retired = browser.fail_continuation(root, "history continuation unavailable");
                    self.drop_history(retired);
                } else {
                    let retired = browser.interrupt_read();
                    self.drop_history(retired);
                }
            }
            self.finish_retired_history(root, current);
            return pending.history_finished(root, false, current).or(Some(BackendEvent::Changed));
        }
        let mut rejected = None;
        let result = self.next_ticket().and_then(|ticket| {
            let scope = pending.scope.as_ref().ok_or("no history selection")?;
            let browser = self.history.get_mut(&scope.route).ok_or("no history target")?;
            let request = browser.load_continuation(ticket)?;
            if let Err(error) = Self::dispatch(&self.owner, #[cfg(test)] &self.history_test_wire, request.method, request.params, ticket) {
                rejected = Some(browser.take_admission_failure(ticket));
                return Err(error);
            }
            Ok((ticket, request.method))
        });
        if let Some(rejected) = rejected { self.drop_history(rejected); }
        match result {
            Ok((ticket, method)) => {
                self.history_roots.insert(ticket, root);
                self.pending.insert(ticket, Pending { method, ..pending });
                live_changed.then_some(BackendEvent::Changed)
            }
            Err(error) => {
                self.error = Some(error);
                if let Some(browser) = self.history.get_mut(&pending.scope.as_ref()?.route)
                    .filter(|browser| browser.continuation_root() == Some(root)) {
                    let retired = browser.fail_continuation(root, error);
                    self.drop_history(retired);
                }
                self.finish_settled_history(root, false);
                pending.history_finished(root, false, true).or(Some(BackendEvent::Changed))
            }
        }
    }
    /// An overlap action takes the measured SDK entry ID; a Jump uses the
    /// indexed user ID as its anchor. Pixel placement belongs to the view.
    pub fn read_history(&mut self, action: HistoryAction, anchor: Option<&str>) -> Result<u64, &'static str> {
        self.request_history(action, anchor, true)
    }
    pub fn can_overlap_history(&self, action: &HistoryAction, entry_id: &str) -> bool {
        self.available() && self.history().is_some_and(|b| b.can_overlap_history(action, entry_id))
    }
    /// Retire publication of an explicit Index or Page. The matched response
    /// or rejection still emits a negative receipt; Closed drains all slots.
    pub fn retire_history(&mut self, ticket: u64) {
        for work in self.history_work.values().filter(|work| work.root == ticket && work.pending.explicit_history) {
            if let Some(cancel) = &work.cancel { cancel.0.store(true, Ordering::Release); }
        }
        let wire = self.history_roots.iter().find_map(|(wire, root)| (*root == ticket).then_some(*wire)).unwrap_or(ticket);
        let Some(pending) = self.pending.get_mut(&wire).or_else(|| self.history_continuations.get_mut(&ticket))
            .or_else(|| self.history_work.values_mut().find(|work| work.root == ticket).map(|work| &mut work.pending))
            .filter(|p| p.explicit_history && !p.history_retired) else { return; };
        pending.history_retired = true;
        let Some(scope) = pending.scope.as_ref().filter(|scope| Some(*scope) == self.selected.as_ref()
            && scope.revision == self.revision) else { return; };
        if let Some(browser) = self.history.get_mut(&scope.route) {
            let retired = browser.abandon_read();
            self.drop_history(retired);
        }
    }
    pub fn retire_history_page(&mut self, ticket: u64) {
        if self.history_roots.values().any(|root| *root == ticket)
            || self.history_continuations.contains_key(&ticket) || self.history_work.values().any(|work| work.root == ticket)
            || self.pending.get(&ticket).is_some_and(|p| p.method == Method::HistoryPage) {
            self.retire_history(ticket);
        }
    }

    pub(crate) fn prefetch_history(&mut self, action: HistoryAction) {
        if !self.available() || self.history_executor.is_none() || self.read_ahead.is_some() { return; }
        let Ok(ticket) = self.next_ticket() else { return; };
        let Some(request) = self.history().filter(|h| !h.is_complete_mode())
            .and_then(|h| h.lookahead(action, ticket)) else { return; };
        if Self::dispatch(&self.owner, #[cfg(test)] &self.history_test_wire, Method::HistoryPage,
            request.params.clone(), ticket).is_ok() {
            self.read_ahead = Some(ReadAhead { ticket, params: request.params, ready: None });
        }
    }

    pub(super) fn request_history(&mut self, action: HistoryAction, anchor: Option<&str>, explicit: bool) -> Result<u64, &'static str> {
        if !self.available() { return Err("workspace inactive"); }
        if matches!(&action, HistoryAction::Continue) { return Err("history continuation owned by current read"); }
        if action.anchored_scroll() && anchor.is_none_or(|id| id.is_empty()) {
            return Err("history anchor unavailable");
        }
        let scope = self.selected.clone().filter(|scope| scope.revision == self.revision).ok_or("no selected session")?;
        let ahead = self.read_ahead.take();
        let matching = ahead.as_ref().filter(|ahead| (action.anchored_scroll() || matches!(action, HistoryAction::Older | HistoryAction::Newer))
            && self.history().and_then(|h| h.lookahead(action.clone(), ahead.ticket))
                .is_some_and(|request| request.params == ahead.params));
        let ticket = match matching { Some(read) => read.ticket, None => self.next_ticket()? };
        let target = scope.target.history_target().ok_or("no history target")?;
        let browser = self.history.get_mut(&scope.route).filter(|b| b.target() == &target).ok_or("no history target")?;
        let latest = action.latest();
        let retained = explicit.then(|| browser.retained_destination(&action)).flatten();
        let mut request = browser.begin(action, ticket)?;
        let pending = Pending { method: request.method, scope: Some(scope), visibility: self.visibility,
            anchor: anchor.map(str::to_owned), explicit_history: explicit, history_retired: false, runtime_changed: false };
        if let Some(position) = retained {
            // Rebuild a disconnected run on the same worker and publish it
            // through the normal selection, gesture and live-delta handoff.
            let mut browser = browser.take_response_work();
            let anchor = pending.anchor.clone();
            let (send, result) = mpsc::channel();
            let restore = move || {
                let commit = browser.restore_run(ticket, position, anchor.as_deref());
                let _ = send.send(HistoryWorkMessage::Done(HistoryWorkDone { browser, accepted: commit.is_some(), commit }));
            };
            if let Some(run) = &self.history_executor { run(Box::new(restore)); } else { restore(); }
            self.history_work.insert(ticket, HistoryWork { root: ticket, pending, result, cancel: None });
            return Ok(ticket);
        }
        if latest && !browser.is_complete_mode() && browser.wants_context_preview()
            && request.params["liveProbes"].as_array().is_some_and(Vec::is_empty)
            && self.history_async_executor.is_some() && self.owner.borrow().history_read_port().is_some() {
            request.params["windowPreview"] = json!(true);
        }
        if matching.is_none() && let Err(error) = Self::dispatch(&self.owner, #[cfg(test)] &self.history_test_wire,
            request.method, request.params, ticket) {
            let retired = browser.take_admission_failure(ticket);
            self.drop_history(retired);
            return Err(error);
        }
        self.pending.insert(ticket, pending);
        if request.method == Method::HistoryPage { self.history_roots.insert(ticket, ticket); }
        if let Some(ahead) = ahead {
            if ahead.ticket != ticket { self.drop_history(ahead); }
            else if let Some(response) = ahead.ready {
                let pending = self.pending.remove(&ticket).unwrap();
                self.history_response(pending, response);
            }
            // Otherwise the original owner reply now belongs to this pending page.
        }
        if latest && self.turn_history_refresh != TurnHistoryRefresh::Current && self.turn_runtime_settled() {
            self.turn_history_refresh = TurnHistoryRefresh::Reading(ticket);
        }
        Ok(ticket)
    }

    pub(super) fn history_response(&mut self, pending: Pending, response: Response) -> Option<BackendEvent> {
        let ticket = response.ticket;
        let root = self.history_roots.remove(&ticket).unwrap_or(ticket);
        let scope = pending.scope.as_ref()?;
        let current = self.history_current(&pending) && !pending.history_retired;
        if !current || !self.history.get(&scope.route)
            .is_some_and(|browser| browser.owns_response(&response) && browser.accepts_work(ticket)) {
            self.discard_history_work(&pending, ticket);
            self.drop_history(response);
            self.finish_retired_history(root, current);
            return pending.history_finished(root, false, current).or(Some(BackendEvent::Changed));
        }
        let browser = self.history.get_mut(&scope.route).unwrap();
        if let Some(executor) = self.history_executor.clone() {
            let mut browser = browser.take_response_work();
            let anchor = pending.anchor.clone();
            let (send, result) = mpsc::channel();
            let port = (pending.method == Method::HistoryPage && (browser.is_complete_mode()
                || response.result.as_ref().is_ok_and(|v| v["windowPreview"] == true)))
                .then(|| self.owner.borrow().history_read_port()).flatten();
            let cancel = if let Some((run, port)) = self.history_async_executor.clone().zip(port) {
                let cancel = Arc::new(AtomicBool::new(false));
                let retired = cancel.clone();
                let wake = self.owner.borrow().history_wake_notifier();
                run(Box::pin(history_transport::drive(browser, response, anchor, root, port, retired, wake, send)));
                Some(HistoryCancel(cancel))
            } else {
                executor(Box::new(move || {
                    let (accepted, commit) = browser.receive_work(response, anchor.as_deref());
                    let _ = send.send(HistoryWorkMessage::Done(HistoryWorkDone { browser, accepted, commit }));
                }));
                None
            };
            self.history_work.insert(ticket, HistoryWork { root, pending, result, cancel });
            Some(BackendEvent::Changed)
        } else {
            let accepted = browser.receive_preserving(response, pending.anchor.as_deref());
            self.finish_history_work(root, pending, accepted)
        }
    }
    pub(super) fn discard_history_work(&mut self, pending: &Pending, ticket: u64) {
        if let Some(browser) = pending.scope.as_ref().and_then(|scope| self.history.get_mut(&scope.route))
            .filter(|browser| browser.holds_work(ticket)) {
            let retired = browser.interrupt_read();
            self.drop_history(retired);
        }
    }
    /// Coalesce structural changes from this pump. Disk projection/continuation
    /// keeps its own wire ownership and may publish the same latest live inputs.
    pub(super) fn advance_live_history_work(&mut self) -> bool {
        let mut changed = false;
        if let Some(work) = &self.live_history_work {
            let mut result = match work.result.try_recv() {
                Ok(result) => Some(result),
                Err(mpsc::TryRecvError::Empty) => return false,
                Err(mpsc::TryRecvError::Disconnected) => None,
            };
            let work = self.live_history_work.take().unwrap();
            if let Some(scope) = work.scope.filter(|scope| self.live_history_current(scope))
                && let Some(front) = self.history.get_mut(&scope.route) {
                changed = front.finish_publication_work(result.as_mut());
            }
            if result.is_some() { self.drop_history(result); }
            if changed { self.sync_tool_images(); }
        }
        let Some(scope) = self.selection().filter(|scope| self.live_history_current(scope)).cloned() else { return changed; };
        let Some(executor) = self.history_executor.as_ref() else { return changed; };
        let Some(mut work) = self.history.get_mut(&scope.route).and_then(HistoryLive::take_publication_work) else { return changed; };
        let (send, result) = mpsc::channel();
        executor(Box::new(move || {
            work.prepare_live_publication();
            let _ = send.send(work);
        }));
        self.live_history_work = Some(LiveHistoryWork { scope: Some(scope), result });
        changed
    }
    pub(super) fn live_history_current(&self, scope: &Selection) -> bool {
        self.active && !self.closing && scope.revision == self.revision && self.selection() == Some(scope)
    }
    pub(super) fn advance_history_work(&mut self) -> Option<BackendEvent> {
        // Runtime source invalidation retires this pending display ticket only
        // when the front already has a full body. Share that adoption gate
        // with the driver/guardian before waiting for any worker publication.
        for (&ticket, work) in &self.history_work {
            if let Some(cancel) = &work.cancel
                && !cancel.0.load(Ordering::Relaxed)
                && (!self.history_current(&work.pending) || work.pending.history_retired
                    || !work.pending.scope.as_ref().and_then(|scope| self.history.get(&scope.route))
                        .is_some_and(|front| front.accepts_work(ticket))) {
                cancel.0.store(true, Ordering::Release);
            }
        }
        let (ticket, result) = self.history_work.iter().find_map(|(ticket, work)| match work.result.try_recv() {
            Ok(done) => Some((*ticket, Some(done))),
            Err(mpsc::TryRecvError::Disconnected) => Some((*ticket, None)),
            Err(mpsc::TryRecvError::Empty) => None,
        })?;
        let result = match result {
            Some(HistoryWorkMessage::Context(mut preview)) => {
                let work = self.history_work.get(&ticket)?;
                let current = self.history_current(&work.pending) && !work.pending.history_retired;
                let accepted = current && work.pending.scope.as_ref().and_then(|scope| self.history.get_mut(&scope.route))
                    .is_some_and(|front| front.adopt_context_work(ticket, &mut preview));
                self.drop_history(preview);
                return accepted.then_some(BackendEvent::Changed);
            }
            Some(HistoryWorkMessage::Index(index)) => {
                let work = self.history_work.get(&ticket)?;
                let current = self.history_current(&work.pending) && !work.pending.history_retired;
                let adopted = match work.pending.scope.as_ref().filter(|_| current)
                    .and_then(|scope| self.history.get_mut(&scope.route)) {
                    Some(front) => front.adopt_context_index(ticket, work.root, index),
                    None => Err(index),
                };
                match adopted {
                    Ok(replaced) => {
                        if let Some(replaced) = replaced { self.drop_history(replaced); }
                        return Some(BackendEvent::Changed);
                    }
                    Err(stale) => { self.drop_history(stale); return None; }
                }
            }
            Some(HistoryWorkMessage::Done(done)) => Some(done),
            None => None,
        };
        let HistoryWork { root, pending, .. } = self.history_work.remove(&ticket)?;
        let scoped = self.history_current(&pending) && !pending.history_retired;
        let front = pending.scope.as_ref().and_then(|scope| self.history.get_mut(&scope.route))
            .filter(|front| scoped && front.accepts_work(ticket));
        let Some(front) = front else {
            self.discard_history_work(&pending, ticket);
            self.drop_history(result);
            self.finish_retired_history(root, scoped);
            return pending.history_finished(root, false, scoped).or(Some(BackendEvent::Changed));
        };
        let Some(mut done) = result else {
            front.fail_work(ticket);
            return self.finish_history_work(root, pending, false);
        };
        done.browser.carry_source_refresh(front);
        if done.browser.live_changed_since(front) && done.commit.is_some() {
            // New accepted live data holds authority. Reconcile the already
            // projected disk result against it, with no further wire read.
            let rebase = front.take_rebase_work();
            let (send, result) = mpsc::channel();
            self.history_executor.as_ref().unwrap()(Box::new(move || {
                rebase(&mut done.browser, done.commit.as_ref().unwrap());
                let _ = send.send(HistoryWorkMessage::Done(done));
            }));
            self.history_work.insert(ticket, HistoryWork { root, pending, result, cancel: None });
            return Some(BackendEvent::Changed);
        }
        // Worker-local continuation ordering uses the existing browser ticket
        // space; reserve those values before another UI read on this browser.
        self.tickets.set(self.tickets.get().max(done.browser.transport_ticket()));
        let retired = done.browser.keep_latest_live(front);
        let replaced = std::mem::replace(front, done.browser);
        self.drop_history((replaced, done.commit, retired));
        let output = self.finish_history_work(root, pending, done.accepted);
        let images_changed = self.sync_tool_images();
        output.or_else(|| images_changed.then_some(BackendEvent::Changed))
    }
    pub(super) fn finish_history_work(&mut self, root: u64, pending: Pending, accepted: bool) -> Option<BackendEvent> {
        if !accepted && self.history().is_some_and(|browser| browser.continuation_root() == Some(root)) {
            self.history_continuations.insert(root, pending);
            return Some(BackendEvent::Changed);
        }
        if accepted && pending.method == Method::HistoryPage
            && let Some(history) = pending.scope.as_ref().and_then(|s| self.history.get_mut(&s.route))
            && !history.is_complete_mode() && let Some(ticket) = history.completed_read_ticket() {
            history.disclosures.confirm(ticket);
        }
        self.finish_settled_history(root, accepted);
        pending.history_finished(root, accepted, true).or(Some(BackendEvent::Changed))
    }
    pub(super) fn history_current(&self, pending: &Pending) -> bool {
        self.current(pending) && pending.scope.as_ref().is_some_and(|scope| scope.revision == self.revision)
    }
}
