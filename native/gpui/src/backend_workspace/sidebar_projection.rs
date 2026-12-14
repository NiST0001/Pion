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
        self.publish_sidebar_patches(sidebar, cx);
        let refresh_enabled = self.chat.interactive() && self.active && self.owner.borrow().state() == OwnerState::Ready;
        if sidebar.update(cx, |view, _| view.take_project_catalog_refresh()) && allow_sidebar_intent && refresh_enabled {
            self.refresh_project_catalog();
        }
        let revision = self.project_catalog.revision();
        let diff = (revision != self.published_catalog_revision).then(|| self.project_catalog.take_diff());
        sidebar.update(cx, |view, cx| {
            let mut changed = view.sync_project_catalog_notice(self.project_catalog.notice(), refresh_enabled);
            if revision != self.published_catalog_revision && let Some(catalog) = self.project_catalog.snapshot() {
                // Initial organizer snapshots only enter with newly discovered
                // branches. Existing display organizers retain their Rc and Store authority.
                let mut organizer_catalog = crate::project_catalog::ProjectCatalog::default();
                if let Some(diff) = &diff && !diff.added_cwds.is_empty() {
                    organizer_catalog.projects.push(crate::project_catalog::CatalogProject {
                        cwd: String::new(), name: String::new(), topology_unavailable: false,
                        branches: diff.added_cwds.iter().map(|cwd| crate::project_catalog::CatalogBranch {
                            cwd: cwd.clone(), name: String::new(), sessions: Vec::new(), unavailable: false,
                        }).collect(),
                    });
                }
                let layouts = self.sidebar_organizer.catalog_layouts(self.chat.epoch(), &organizer_catalog);
                changed |= view.apply_project_catalog(catalog, &layouts, diff.as_ref());
                self.published_catalog_revision = revision;
            }
            if changed { cx.notify(); }
        });
        if !self.chat.has_workspace() { return; }
        let intent = sidebar.update(cx, |view, _| view.take_favorite_intent()).filter(|_| allow_sidebar_intent);
        if intent.is_some() { self.retire_session_menu(); }
        self.favorites.sync(&mut self.owner.borrow_mut(), &self.chat.tickets(), self.chat.cwd(), intent);
        let catalog_scope_changed = self.sidebar_organizer.catalog_cwd != self.chat.cwd();
        let mut row_targets = None;
        if !catalog_scope_changed {
            let revision = self.chat.route_catalog_revision();
            let favorites = self.favorites.project();
            if revision == u64::MAX || self.favorites_published.as_ref().is_none_or(|(previous, snapshot)|
                *previous != revision || snapshot.cwd != favorites.cwd || snapshot.status != favorites.status
                    || snapshot.writable_snapshot != favorites.writable_snapshot || !Rc::ptr_eq(&snapshot.paths, &favorites.paths))
            {
                sidebar.update(cx, |view, cx| {
                    let targets = self.chat.registered_session_targets()
                        .filter(|(route, _)| !route.starts_with("local-draft:"))
                        .filter_map(|(route, target)| target.session_path.as_ref()
                            .filter(|path| crate::backend_favorites::valid_path(path)).map(|path| (route.to_owned(), path.clone())));
                    if view.project_favorites(favorites.clone(), targets) { cx.notify(); }
                });
                row_targets = Some(self.chat.allocated_local_draft_targets().chain(self.chat.registered_session_targets())
                    .map(|(route, target)| (route.to_owned(), target.clone())).collect());
                self.favorites_published = Some((revision, favorites));
            }
        }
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
        let route = self.chat.route();
        let recovered = self.recovered_drafts.take().map(|mut routes| {
            routes.retain(|route| !self.consumed_drafts.contains(route) && self.chat.is_unallocated_route(route)
                && !self.local_draft_discarded(self.chat.cwd(), route));
            routes
        });
        let selection_matches = sidebar.read(cx).matches_backend_selection(route);
        if !catalog_scope_changed && !self.dirty && recovered.is_none() && selection_matches {
            sidebar.update(cx, |view, cx| {
                if view.set_backend_sessions_listed(self.chat.cwd(), self.chat.listed()) { cx.notify(); }
            });
            self.sync_sidebar_organizer(sidebar, cx);
            return;
        }
        // The chat dirty bit also covers streaming and draft changes. Compare
        // borrowed labels before allocating a fresh catalog for the sidebar.
        let rows_changed = catalog_scope_changed || self.chat.sidebar_rows()
            .ne(self.rows.iter().map(|(key, name)| (key.as_str(), name.as_str())));
        let interactive = self.chat.has_workspace() && self.chat.interactive() && self.owner.borrow().state() == OwnerState::Ready;
        if rows_changed || recovered.is_some() || !selection_matches {
            if rows_changed {
                self.rows = self.chat.sidebar_rows().map(|(key, name)| (key.into(), name.into())).collect();
            }
            sidebar.update(cx, |view, cx| {
                if rows_changed { view.set_backend_sessions(self.chat.cwd(), self.rows.clone()); }
                if let Some(recovered) = recovered { view.merge_backend_local_drafts(&recovered); }
                view.set_backend_interactive(interactive);
                view.select_backend_route(route);
                cx.notify();
            });
            if catalog_scope_changed {
                self.sidebar_organizer.catalog_cwd = self.chat.cwd().into();
                self.sidebar_organizer.routes_published.set(None);
                self.favorites_published = None;
            }
        } else {
            sidebar.update(cx, |view, _| view.set_backend_interactive(interactive));
        }
        sidebar.update(cx, |view, cx| {
            if let Some(discarded) = self.discarded_drafts.get(self.chat.cwd())
                && view.remove_backend_local_drafts(self.chat.cwd(), discarded) {
                cx.notify();
            }
            // A successful empty list can leave all labels unchanged. Keep its authority
            // separate from rows and from the independent read-only directory.
            let listed_changed = view.set_backend_sessions_listed(self.chat.cwd(), self.chat.listed());
            let facts = self.chat.sidebar_session_facts().map(|(route, running, mtime, tokens)|
                (route.to_owned(), running, mtime, tokens));
            let changed = view.project_session_facts(self.chat.cwd(), facts);
            let gate_changed = view.set_row_task_history_available(self.chat.row_history_available());
            let (selected, epoch, selection, active) = self.workbench_scope_parts(true);
            let row_changed = view.project_row_menu_sources(interactive.then_some(epoch), self.chat.cwd(),
                selected.filter(|_| active).map(|target| (selection, target.clone())), row_targets);
            if changed || listed_changed || gate_changed || row_changed { cx.notify(); }
        });
        self.sync_sidebar_organizer(sidebar, cx);
    }
}
