use super::*;

impl Workspace {
    pub(crate) fn admits_pending_jump(&self, jump: &PendingJump, cx: &App) -> bool {
        self.owner.borrow().state() == OwnerState::Ready
            && self.chat.interactive()
            && self.panel.read(cx).pending_navigation().current(jump)
    }

    pub(crate) fn request_pending_jump(&mut self, jump: PendingJump, cx: &mut App) {
        if !self.active || self.pending_jump.is_some() || !self.admits_pending_jump(&jump, cx) { return; }
        self.pending_sidebar_open = None;
        self.retire_session_menu();
        let tickets = self.chat.tickets();
        let Some(ticket) = tickets.get().checked_add(1) else { return; };
        tickets.set(ticket);
        let params = serde_json::json!({"kind": jump.kind.wire(), "requestId": jump.request_id,
            "cwd": jump.scope.cwd, "sessionPath": jump.scope.path});
        if self.owner.borrow_mut().request(Method::PendingTarget, params, ticket).is_ok() {
            self.pending_jump = Some((ticket, self.chat.selection_revision(), jump));
        }
    }

    pub(super) fn pending_jump_receipt(&mut self, event: &OwnerEvent) -> Option<(u64, PendingJump, Result<Value, String>)> {
        let ticket = self.pending_jump.as_ref()?.0;
        let result = match event {
            OwnerEvent::Response(r) if r.ticket == ticket && r.connection_epoch == self.chat.epoch()
                && r.method == Method::PendingTarget => r.result.clone(),
            OwnerEvent::Rejected { ticket: rejected } if *rejected == ticket => Err("not dispatched".into()),
            OwnerEvent::Closed { epoch } if *epoch == self.chat.epoch() => { self.pending_jump = None; return None; }
            _ => return None,
        };
        let (_, selection, jump) = self.pending_jump.take()?;
        Some((selection, jump, result))
    }

    pub fn project_sidebar(&mut self, sidebar: &Entity<SidebarView>, allow_sidebar_intent: bool, cx: &mut App) {
        if let Some(moved) = self.project_picker.layout_move.take() {
            sidebar.update(cx, |view, cx| view.rename_layout(&moved, cx));
        }
        self.publish_sidebar_patches(sidebar, cx);
        let bot = self.active_bot().map(|b| b.id.as_str());
        sidebar.update(cx, |view, cx| view.set_active_bot(bot, cx));
        // Keep the ordinary tree on its own project, including its local drafts.
        if bot.is_some() { return; }
        let refresh_enabled = self.chat.interactive() && self.active && self.owner.borrow().state() == OwnerState::Ready;
        if sidebar.update(cx, |view, _| view.take_project_catalog_refresh()) && allow_sidebar_intent && refresh_enabled {
            self.refresh_project_catalog();
        }
        let catalog_scope_changed = self.sidebar_organizer.catalog_cwd != self.chat.cwd();
        let revision = self.chat.catalog.revision();
        sidebar.update(cx, |view, cx| {
            let mut changed = view.sync_project_catalog_notice(self.chat.catalog.notice(), refresh_enabled);
            if catalog_scope_changed {
                view.set_backend_scope(self.chat.cwd());
                self.sidebar_organizer.catalog_cwd = self.chat.cwd().into();
                changed = true;
            }
            if revision != self.published_catalog_revision {
                let diff = self.chat.catalog.take_diff();
                if let Some(catalog) = self.chat.catalog.snapshot() {
                    let layouts = self.sidebar_organizer.catalog_layouts(self.chat.epoch(), &diff.added_cwds);
                    changed |= view.apply_project_catalog(catalog, &layouts, Some(&diff));
                    self.published_catalog_revision = revision;
                }
            }
            if changed { cx.notify(); }
        });
        if !self.chat.has_workspace() { return; }
        let reload = sidebar.update(cx, |view, _| view.take_favorite_reload()) && allow_sidebar_intent;
        self.favorites.sync(&mut self.owner.borrow_mut(), &self.chat.tickets(), reload);
        sidebar.update(cx, |view, cx| {
            if view.project_favorites(self.favorites.project()) { cx.notify(); }
        });
        let ready = self.owner.borrow().state() == OwnerState::Ready;
        let nav = self.panel.read(cx).pending_navigation();
        let pending = nav.groups().map(|group| {
            let scope = &group.scope;
            let target = self.chat.pending_row(&scope.cwd, &scope.path);
            PendingRow {
                group: group.clone(),
                jump: nav.jump(group),
                route: target.map(|row| row.route.clone()),
                title: target.map_or_else(|| scope.path.clone(), |row| row.label.clone()),
                unavailable: if !ready || !self.chat.interactive() { " · 连接未就绪" }
                    else if self.pending_jump.is_some() { " · 正在核验" } else { "" },
            }
        }).collect();
        sidebar.update(cx, |view, cx| view.set_pending_rows(pending, cx));
        let unread = if ready { self.unread.summary() } else { None };
        sidebar.update(cx, |view, cx| view.set_session_indicators(unread, self.chat.sidebar_running(), cx));
        sidebar.update(cx, |view, cx| view.project_children(&self.children, cx));
        let route = self.chat.route();
        let recovered = self.recovered_drafts.take().map(|mut routes| {
            routes.retain(|route| !self.consumed_drafts.contains(route) && self.chat.is_unallocated_route(route)
                && !self.local_draft_discarded(self.chat.cwd(), route));
            routes
        });
        let selection_matches = sidebar.read(cx).matches_backend_selection(route);
        if !catalog_scope_changed && !self.dirty && recovered.is_none() && selection_matches {
            self.sync_sidebar_organizer(sidebar, cx);
            return;
        }
        let interactive = self.chat.interactive() && ready;
        sidebar.update(cx, |view, cx| {
            view.set_backend_interactive(interactive);
            view.set_pending_alias(self.chat.pending_alias().map(|s| (s.route.as_str(), s.target.cwd.as_str())));
            if let Some(recovered) = recovered {
                view.merge_backend_local_drafts(&recovered);
                cx.notify();
            }
            if view.select_backend_route(route) { cx.notify(); }
            if let Some(discarded) = self.discarded_drafts.get(self.chat.cwd())
                && view.remove_backend_local_drafts(self.chat.cwd(), discarded) {
                cx.notify();
            }
            let gate_changed = view.set_row_task_history_available(self.chat.row_history_available());
            let (selected, epoch, selection, active) = self.workbench_scope_parts(true);
            let row_changed = view.project_row_menu_sources(interactive.then_some(epoch), self.chat.cwd(),
                selected.filter(|_| active).map(|target| (selection, target.clone())));
            if gate_changed || row_changed { cx.notify(); }
        });
        self.sync_sidebar_organizer(sidebar, cx);
    }
}
