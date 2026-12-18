use super::*;

impl BackendChat {
    pub(crate) fn tick_catalog(&mut self) -> bool {
        self.catalog.tick(&mut self.owner.borrow_mut(), &self.tickets, self.interactive)
    }

    /// The file is gone even if the user has already closed the confirmation.
    pub(crate) fn retire_deleted_row(&mut self, source: &Value) {
        let (Some(cwd), Some(path)) = (source["cwd"].as_str(), source["sessionPath"].as_str()) else { return; };
        if let Some(selected) = self.selected.as_ref().filter(|s| s.target.wire(s.revision) == *source) {
            self.catalog_only = None;
            self.undiscovered.remove(&selected.route);
        }
        let Some(row) = self.catalog.by_path(cwd, path).filter(|row| source["sessionId"].as_str() == row.target.session_id.as_deref()) else { return; };
        self.undiscovered.remove(&row.route);
        let rows = self.catalog.rows(cwd).iter().filter(|r| r.target != row.target).cloned().collect();
        self.catalog.replace_sessions(cwd, rows);
    }

    pub(crate) fn refresh_session_files(&mut self, cwd: &str) {
        if cwd != self.cwd || self.refresh_list().is_err() { self.catalog.refresh(); }
    }

    pub(super) fn session_name_changed(&mut self, event: &Value) -> bool {
        let source = &event["_pionLive"];
        if source["cwd"] != self.cwd { return false; }
        // Only the pinned producer can name an exact target directly.
        if let Some(scope) = self.selected.as_ref()
            && self.slash_mode_backend().is_some_and(|(backend, _)| source["backendId"] == backend)
            && source["sessionPath"].as_str() == scope.target.session_path.as_deref()
            && let Some(label) = event["name"].as_str().and_then(session_label)
            && let Some(mut row) = self.catalog.session(&scope.target).cloned()
        {
            row.label = label;
            self.catalog.put_session(row);
            return true;
        }
        self.refresh_list().is_ok()
    }

    /// Move the exact row now. Discovery will reconcile both worktrees, but
    /// the old path already ceased to exist at the confirmed file handoff.
    pub(super) fn adopt_migration(&mut self, source: &Selection, next: &Selection) {
        let mut rows = self.catalog.rows(&source.target.cwd).to_vec();
        if let Some(index) = rows.iter().position(|r| r.target == source.target) {
            let mut row = rows.remove(index);
            self.catalog.replace_sessions(&source.target.cwd, rows);
            self.undiscovered.remove(&row.route);
            row.route.clone_from(&next.route);
            row.target.clone_from(&next.target);
            row.registered = false;
            self.undiscovered.insert(row.route.clone());
            self.catalog.put_session(row);
        } else {
            self.adopt_row(&next.route, next.target.clone());
        }
        self.drafts.remove(&source.route);
        self.draft_modes.remove(&source.route);
        self.draft_starts.remove(&source.route);
        if let Some(old) = self.history.remove(&source.route) { self.drop_history(old); }
    }

    pub(super) fn adopt_row(&mut self, route: &str, target: ConversationTarget) {
        let row = if let Some(mut row) = self.catalog.session(&target).cloned() {
            if row.route == route { return; }
            if self.selected.as_ref().is_none_or(|s| s.route != row.route)
                && let Some(retired) = self.history.remove(&row.route) { self.drop_history(retired); }
            row.route = route.to_owned();
            row
        } else {
            self.undiscovered.insert(route.to_owned());
            SessionRow { route: route.to_owned(), target, label: "新会话".into(), registered: false, mtime: None, tokens: None }
        };
        self.catalog.put_session(row);
    }

    #[cfg(test)]
    pub(super) fn accept_list(&mut self, value: &Value) -> Result<(), &'static str> {
        self.accept_list_inner(value, false)
    }

    /// After initial registration, pushes and GETs share the worktree's
    /// revision order. A pending GET can still carry an older title.
    pub(super) fn accept_session_push(&mut self, value: &Value, waiting: bool) -> Option<BackendEvent> {
        if !self.available() { return None; }
        let cwd = value["cwd"].as_str().or_else(|| value.as_array()?.first()?["projectCwd"].as_str())?;
        if cwd == self.cwd && !self.listed { return None; }
        self.apply_list(cwd, value, waiting).ok().map(|_| BackendEvent::Changed)
    }

    pub(super) fn accept_list_inner(&mut self, value: &Value, sidebar_open_waiting: bool) -> Result<(), &'static str> {
        self.apply_list(&self.cwd.clone(), value, sidebar_open_waiting)
    }

    fn apply_list(&mut self, cwd: &str, value: &Value, sidebar_open_waiting: bool) -> Result<(), &'static str> {
        let revision = sidebar_revision(value);
        if let Some(revision) = revision && self.list_revisions.get(cwd).is_some_and(|&last| revision < last) {
            return Ok(());
        }
        let mut rows = session_rows(value, cwd).ok_or("invalid session list")?;
        if let Some(revision) = revision { self.list_revisions.insert(cwd.into(), revision); }
        let active = cwd == self.cwd;
        let allocated: std::collections::HashMap<_, _> = self.drafts.iter().filter(|(_, target)|
            target.cwd == cwd && target.session_path.is_some()).map(|(route, target)| (target, route)).collect();
        for row in &mut rows {
            if let Some(route) = allocated.get(&row.target) { row.route.clone_from(route); }
            self.undiscovered.remove(&row.route);
        }
        // Keep a newly allocated route until discovery sees it or reports a
        // different identity at the same path.
        for old in self.catalog.rows(cwd) {
            if self.undiscovered.contains(&old.route)
                && !rows.iter().any(|r| r.target.session_path == old.target.session_path) {
                rows.push(old.clone());
            }
        }
        let selected_catalog_row_replaced = active && self.catalog_only.as_ref().is_some_and(|target|
            self.selection().is_some_and(|s| s.target == *target && s.target.cwd == cwd)
                && rows.iter().any(|row| row.target.session_path == target.session_path && row.target != *target));
        if active { self.retain_catalog_only_row(&mut rows); }
        let identities: BTreeMap<_, _> = rows.iter().map(|row| (row.route.as_str(), &row.target)).collect();
        self.drafts.retain(|route, target| target.cwd != cwd || target.session_path.is_none()
            || identities.get(route.as_str()).copied() == Some(&*target));
        for old in self.catalog.rows(cwd) {
            if !identities.contains_key(old.route.as_str()) { self.undiscovered.remove(&old.route); }
        }
        let retired: Vec<_> = self.history.extract_if(.., |route, browser| browser.target().cwd == cwd
            && !route.starts_with("pending:") && identities.get(route.as_str())
                .and_then(|target| target.history_target()).as_ref() != Some(browser.target())).collect();
        if !retired.is_empty() { self.drop_history(retired); }
        self.catalog.replace_sessions(cwd, rows);
        if !active { return Ok(()); }
        self.listed = true;
        self.list_failed = false;
        self.error = None;
        if self.selected.as_ref().is_some_and(|s| s.route.starts_with("pending:")
            || self.catalog.session(&s.target).is_some_and(|r| r.route == s.route)
            || (s.target.session_path.is_none() && self.drafts.get(&s.route) == Some(&s.target))) { return Ok(()); }
        if self.catalog_open.is_some() {
            // List discovery may update rows but must not silently take the
            // source lease while an explicit selection is being verified.
            if self.selected.is_some() { self.retire_catalog_open(true); }
            return Ok(());
        }
        if sidebar_open_waiting && self.selected.is_none() {
            // A blank source can be restored while an explicit click waits
            // for its select receipt. Do not replace it with a passive default.
            return Ok(());
        }
        if selected_catalog_row_replaced {
            self.activate(None)?;
            self.error = Some("目录中的会话身份已变更，请重新点选。");
            return Ok(());
        }
        if let Some(row) = self.rows().first() { self.activate(Some((row.route.clone(), row.target.clone()))) }
        else if self.selected.is_some() { self.activate(None) }
        else { Ok(()) }
    }
}

pub(crate) fn session_route(path: &str, id: &str) -> String { format!("session:{path}\0{id}") }

pub(super) fn sidebar_revision(value: &Value) -> Option<u64> {
    let list = value.as_array().or_else(|| value["sessions"].as_array())?;
    let revision = list.first()?["sidebarRevision"].as_u64()?;
    list.iter().all(|row| row["sidebarRevision"].as_u64() == Some(revision)).then_some(revision)
}

// Adapted from the previous P3 workspace's exact session-list projection.
pub(super) fn session_rows(value: &Value, cwd: &str) -> Option<Vec<SessionRow>> {
    let (list, scoped) = if let Some(list) = value.as_array() { (list, false) } else {
        if value["cwd"].as_str()? != cwd { return None; }
        (value["sessions"].as_array()?, true)
    };
    let mut seen = BTreeSet::new();
    let mut rows = Vec::with_capacity(list.len());
    for item in list {
        let path = item.get("path")?.as_str()?;
        let id = item.get("id")?.as_str()?;
        let target = ConversationTarget { cwd: cwd.to_owned(), session_path: Some(path.into()), session_id: Some(id.into()) };
        let belongs = match item.get("projectCwd") {
            None | Some(Value::Null) => scoped,
            Some(project) => project.as_str() == Some(cwd),
        };
        if !target.valid() || !Path::new(path).is_absolute() || !belongs || !seen.insert(path) { return None; }
        let name = match item.get("name") {
            None | Some(Value::Null) => None,
            Some(value) => Some(value.as_str()?),
        };
        let preview = item["preview"].as_str().filter(|preview| *preview != "(no messages)");
        let label = name.into_iter().chain(preview).find_map(session_label)
            .unwrap_or_else(|| "未命名会话".into());
        let registered = item["optimistic"].is_null() || item["optimistic"].as_bool() == Some(false);
        let mtime = item["mtime"].as_f64().filter(|n| n.is_finite());
        let tokens = item["totalTokens"].as_u64().filter(|n| *n <= crate::agent_wire::SAFE_INTEGER);
        rows.push(SessionRow { route: session_route(path, id), label, target, registered, mtime, tokens });
    }
    Some(rows)
}

pub(super) fn session_label(text: &str) -> Option<String> {
    let text = text.trim_matches(|c: char| c.is_whitespace() || c.is_control());
    (!text.is_empty()).then(|| text.chars().take(160).map(|c| if c.is_control() { ' ' } else { c }).collect())
}
