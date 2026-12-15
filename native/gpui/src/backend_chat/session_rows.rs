use super::*;

impl BackendChat {
    pub(super) fn routes_changed(&mut self) {
        self.route_catalog_revision = self.route_catalog_revision.saturating_add(1);
        self.rows_by_path.take();
    }

    /// Index only on demand. Titles can change without a new route revision.
    pub(crate) fn pending_row(&self, cwd: &str, path: &str) -> Option<&SessionRow> {
        let key = |&i: &usize| {
            let target = &self.rows[i].target;
            (target.cwd.as_str(), target.session_path.as_deref())
        };
        let indices = self.rows_by_path.get_or_init(|| {
            let mut indices: Vec<_> = (0..self.rows.len()).collect();
            indices.sort_by_key(key);
            indices
        });
        // Match the last registered occurrence, as in the former path map.
        let target = (cwd, Some(path));
        let end = indices.partition_point(|i| key(i) <= target);
        let i = indices.get(end.checked_sub(1)?)?;
        (key(i) == target).then(|| &self.rows[*i])
    }

    pub(super) fn session_name_changed(&mut self, event: &Value) -> bool {
        let source = &event["_pionLive"];
        if source["cwd"] != self.cwd { return false; }
        // Only the pinned producer can update a row directly. A background
        // session's name comes from discovery, without selecting its route.
        if let Some(scope) = self.selected.as_ref()
            && self.slash_mode_backend().is_some_and(|(backend, _)| source["backendId"] == backend)
            && source["sessionPath"].as_str() == scope.target.session_path.as_deref()
            && let Some(label) = event["name"].as_str().and_then(session_label)
        {
            let target = &scope.target;
            if let Some(row) = self.rows.iter_mut().find(|row| row.target == *target) {
                row.label = label;
                return true;
            }
        }
        self.refresh_list().is_ok()
    }

    pub(super) fn adopt_row(&mut self, route: &str, target: ConversationTarget) {
        self.routes_changed();
        if let Some(row) = self.rows.iter_mut().find(|row| row.target == target) {
            // Discovery won the race. Use its label and retire the superseded route.
            let previous = std::mem::replace(&mut row.route, route.to_owned());
            if previous != route && self.selected.as_ref().is_none_or(|s| s.route != previous) {
                if let Some(retired) = self.history.remove(&previous) { self.drop_history(retired); }
            }
        } else {
            self.undiscovered.insert(route.to_owned());
            self.rows.insert(0, SessionRow { route: route.to_owned(), target, label: "新会话".into(), registered: false, mtime: None, total_tokens: None });
        }
    }
    #[cfg(test)]
    pub(super) fn accept_list(&mut self, value: &Value) -> Result<(), &'static str> {
        self.accept_list_inner(value, false)
    }

    pub(super) fn accept_list_inner(&mut self, value: &Value, sidebar_open_waiting: bool) -> Result<(), &'static str> {
        let mut rows = session_rows(value, &self.cwd).ok_or("invalid session list")?;
        if let Some(revision) = sidebar_revision(value) {
            if self.list_revision.is_some_and(|previous| revision < previous) { return Ok(()); }
            self.list_revision = Some(revision);
        }
        for row in &mut rows {
            if let Some((route, _)) = self.drafts.iter().find(|(_, target)| *target == &row.target) {
                row.route.clone_from(route);
            }
            self.undiscovered.remove(&row.route);
        }
        // Retain the allocation or scoped jump until discovery first observes it. A later
        // removal, or any positive same-path/different-ID result, retires it.
        for old in self.rows.iter().filter(|row| row.target.cwd == self.cwd) {
            if self.undiscovered.contains(&old.route)
                && !rows.iter().any(|r| r.target.session_path == old.target.session_path) {
                rows.push(old.clone());
            }
        }
        let selected_catalog_row_replaced = self.catalog_only.as_ref().is_some_and(|target|
            self.selection().is_some_and(|s| s.target == *target && s.target.cwd == self.cwd)
                && rows.iter().any(|row| row.target.session_path == target.session_path && row.target != *target));
        self.retain_catalog_only_row(&mut rows);
        rows.extend(self.rows.iter().filter(|row| row.target.cwd != self.cwd && !row.route.starts_with("pending:")).cloned());
        if let Some(row) = self.rows.iter().find(|row| row.route.starts_with("pending:")
            && self.route() == Some(row.route.as_str())
            && !rows.iter().any(|listed| listed.target.cwd == row.target.cwd && listed.target.session_path == row.target.session_path)) {
            rows.push(row.clone());
        }
        let identities: BTreeMap<_, _> = rows.iter().map(|row| (row.route.as_str(), &row.target)).collect();
        self.drafts.retain(|route, target| target.session_path.is_none()
            || identities.get(route.as_str()).copied() == Some(&*target));
        self.undiscovered.retain(|route| identities.contains_key(route.as_str()));
        let retired: Vec<_> = self.history.extract_if(.., |route, browser| identities.get(route.as_str())
            .and_then(|target| target.history_target()).as_ref() != Some(browser.target())).collect();
        if !retired.is_empty() { self.drop_history(retired); }
        let routes_changed = !self.listed || self.rows.iter().map(|r| (&r.route, &r.target, r.registered))
            .ne(rows.iter().map(|r| (&r.route, &r.target, r.registered)));
        if self.rows != rows { self.rows = rows; }
        if routes_changed { self.routes_changed(); }
        self.listed = true;
        self.list_failed = false;
        self.error = None;
        if self.selected.as_ref().is_some_and(|s| self.rows.iter().any(|r| r.route == s.route && r.target == s.target)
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
        if let Some(row) = self.rows.iter().find(|row| row.target.cwd == self.cwd) { self.activate(Some((row.route.clone(), row.target.clone()))) }
        else if self.selected.is_some() { self.activate(None) }
        else { Ok(()) }
    }
}

pub(super) fn session_route(path: &str, id: &str) -> String { format!("session:{path}\0{id}") }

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
        let total_tokens = item["totalTokens"].as_u64().filter(|n| *n <= crate::agent_wire::SAFE_INTEGER);
        rows.push(SessionRow { route: session_route(path, id), label, target, registered, mtime, total_tokens });
    }
    Some(rows)
}

pub(super) fn session_label(text: &str) -> Option<String> {
    let text = text.trim_matches(|c: char| c.is_whitespace() || c.is_control());
    (!text.is_empty()).then(|| text.chars().take(160).map(|c| if c.is_control() { ' ' } else { c }).collect())
}
