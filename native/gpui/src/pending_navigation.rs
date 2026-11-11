//! Cache-only, connection-owned pending navigation. No SDK/history/auth queries.
use super::*;

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(super) struct PendingSession { pub cwd: String, pub path: String }
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
enum Kind { Permissions, Questions }
impl Kind {
    fn method(self) -> ReadMethod { match self { Self::Permissions => ReadMethod::Permissions, Self::Questions => ReadMethod::Questions } }
    fn channel(self) -> &'static str { match self { Self::Permissions => "pion:tool-permission-requests", Self::Questions => "pion:extension-ui-requests" } }
}
#[derive(Clone)]
struct Snapshot { epoch: u64, kind: Kind, revision: u64 }
#[derive(Default)]
pub(super) struct PendingNavigation {
    epoch: Option<u64>, revisions: BTreeMap<Kind, u64>,
    requests: BTreeMap<Kind, BTreeMap<String, PendingSession>>, flights: BTreeMap<u64, Snapshot>,
    unread: BTreeSet<String>, pub open: bool,
}
fn identity(value: &Value) -> Option<PendingSession> {
    if value["source"] == "provider-auth" || value["scope"] == "global" || value["secret"] == true { return None; }
    let cwd = value["cwd"].as_str().filter(|s| valid_cwd(s))?;
    let path = value["sessionPath"].as_str().filter(|s| !s.is_empty() && !s.contains('\0') && s.encode_utf16().count() <= 4096)?;
    Some(PendingSession { cwd: cwd.into(), path: path.into() })
}
impl PendingNavigation {
    fn start(&mut self, epoch: u64) { if self.epoch != Some(epoch) { *self = Self { epoch: Some(epoch), ..Default::default() }; } }
    pub(super) fn closed(&mut self, epoch: u64) { if self.epoch == Some(epoch) { *self = Self::default(); } }
    fn ingest(&mut self, kind: Kind, value: &Value) -> bool {
        let Some(array) = value.as_array() else { return false; };
        let mut requests = BTreeMap::new();
        for item in array {
            let Some(session) = identity(item) else { continue; };
            let Some(id) = item["id"].as_str().filter(|s| !s.is_empty() && !s.contains('\0')) else { continue; };
            // Conflicting identities poison the snapshot, preserving the last good cache.
            if requests.insert(id.into(), session.clone()).is_some_and(|old| old != session) { return false; }
        }
        self.requests.insert(kind, requests); true
    }
    pub(super) fn observe(&mut self, epoch: u64, channel: &str, value: &Value) {
        if self.epoch != Some(epoch) { return; }
        if channel == "pion:agent-unread-sessions" {
            if let Some(paths) = value.as_array().and_then(|a| a.iter().map(|v| v.as_str().map(str::to_owned)).collect::<Option<BTreeSet<_>>>()) { self.unread = paths; }
            return;
        }
        for kind in [Kind::Permissions, Kind::Questions] {
            if channel != kind.channel() { continue; }
            let Some(next) = self.revisions.get(&kind).copied().unwrap_or(0).checked_add(1) else { return; };
            // Even malformed new pushes retire an older query response.
            self.revisions.insert(kind, next); self.ingest(kind, value);
        }
    }
    fn snapshot(&mut self, ticket: u64, kind: Kind) -> Option<()> {
        let epoch = self.epoch?;
        let revision = self.revisions.get(&kind).copied().unwrap_or(0).checked_add(1)?;
        self.revisions.insert(kind, revision);
        self.flights.insert(ticket, Snapshot { epoch, kind, revision }); Some(())
    }
    pub(super) fn receive(&mut self, response: &Response) -> bool {
        let Some(flight) = self.flights.get(&response.ticket) else { return false; };
        if flight.epoch != response.connection_epoch || flight.kind.method() != response.method { return false; }
        let flight = self.flights.remove(&response.ticket).unwrap();
        if self.epoch == Some(flight.epoch) && self.revisions.get(&flight.kind) == Some(&flight.revision) {
            if let Ok(value) = &response.result { self.ingest(flight.kind, value); }
        }
        true
    }
    pub(super) fn rejected(&mut self, ticket: u64) { self.flights.remove(&ticket); }
    pub(super) fn sessions(&self) -> BTreeMap<PendingSession, usize> {
        let mut sessions = BTreeMap::new();
        for requests in self.requests.values() { for session in requests.values() { *sessions.entry(session.clone()).or_insert(0) += 1; } }
        sessions
    }
    pub(super) fn count(&self, cwd: &str, path: &str) -> usize {
        self.requests.values().flat_map(|r| r.values()).filter(|s| s.cwd == cwd && s.path == path).count()
    }
    pub(super) fn marker(&self, cwd: &str, path: &str, palette: NativePalette) -> gpui::AnyElement {
        let c = palette.colors(); let pending = self.count(cwd, path) > 0;
        // One shared unread slot; selecting/reading changes only unread, never pending.
        div().w(px(10.)).flex_shrink_0().text_color(rgb(if pending { if palette == NativePalette::Contrast { c.accent } else { 0x60a5fa } } else { c.muted }))
            .child(if pending || self.unread.contains(path) { "●" } else { "" }).into_any_element()
    }
}
impl ReadOnlyView {
    pub(super) fn start_pending_navigation(&mut self, epoch: u64) {
        if !self.interactive { return; }
        self.pending_navigation.start(epoch);
        for kind in [Kind::Permissions, Kind::Questions] {
            let Some(ticket) = self.tickets.get().checked_add(1).filter(|t| *t <= 9_007_199_254_740_991) else { return; };
            if self.pending_navigation.snapshot(ticket, kind).is_none() { continue; }
            self.tickets.set(ticket);
            if self.owner.borrow_mut().request(kind.method(), Value::Null, ticket).is_err() { self.pending_navigation.rejected(ticket); }
        }
    }
    fn cached_pending_target(&self, session: &PendingSession, cx: &gpui::App) -> Option<(String, HistoryTarget)> {
        let matches = |t: &HistoryTarget| t.cwd == session.cwd && t.session_path == session.path;
        // A path alone carries no invented SDK header ID. Use accepted cached facts only.
        for (key, pane) in &self.panes { if let Some(target) = pane.view.read(cx).target().filter(|t| matches(t)) { return Some((key.clone(), target.clone())); } }
        for (key, row) in &self.drafts { if let Some(target) = row.target.as_ref().filter(|t| matches(t)) { return Some((key.clone(), target.clone())); } }
        self.sessions.as_ref()?.rows.iter().find(|r| matches(&r.target)).map(|r| (r.key.clone(), r.target.clone()))
    }
    fn jump_pending(&mut self, session: PendingSession, cx: &mut Context<Self>) {
        if !self.active || !self.ready || self.state != OwnerState::Ready || !self.effect_pending.is_empty()
            || self.pending_navigation.count(&session.cwd, &session.path) == 0 { return; }
        let Some((key, target)) = self.cached_pending_target(&session, cx) else { return; };
        // Reuse ordinary selection, with a cached row for a previously visited workspace.
        // No discovery/metadata read is triggered by opening or choosing the list itself.
        if self.cwd.as_ref() != Some(&session.cwd) {
            let Some(visibility) = self.visibility.checked_add(1) else { return; };
            self.visibility = visibility; self.advance_selection(); self.cwd = Some(session.cwd.clone());
            self.selected = None; self.sessions = Some(SessionWindow { rows: vec![], total: 0 }); self.worktree_rows.clear();
        }
        if !self.sessions.as_ref().is_some_and(|s| s.rows.iter().any(|r| r.key == key)) {
            self.sessions.get_or_insert(SessionWindow { rows: vec![], total: 0 }).rows.push(SessionRow { key: key.clone(), text: display_field(&session.path), target });
        }
        self.select_session(key, cx);
        self.pending_navigation.open = false; cx.notify();
    }
    pub(super) fn pending_footer(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let c = self.palette.colors(); let sessions = self.pending_navigation.sessions();
        let count: usize = sessions.values().sum();
        let mut footer = div().id("pending-navigation").flex_shrink_0().flex().flex_col().gap_2().p_2()
            .border_t_1().border_color(rgb(c.border)).track_focus(&self.pending_focus)
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                match event.keystroke.key.as_str() {
                    "escape" if this.pending_navigation.open => { this.pending_navigation.open = false; cx.stop_propagation(); cx.notify(); },
                    "down" if !this.pending_navigation.open => { this.pending_navigation.open = true; this.pending_focus.focus(window, cx); cx.stop_propagation(); cx.notify(); },
                    _ => {},
                }
            }));
        if self.pending_navigation.open {
            let mut list = div().id("pending-session-list").max_h(px(230.)).overflow_y_scroll().flex().flex_col().gap_2();
            for (session, count) in sessions {
                let known = self.cached_pending_target(&session, cx).is_some();
                let label = format!("● {} · {}\n{}", count, display_field(&session.path), display_field(&session.cwd));
                list = list.child(theme::button(gpui::ElementId::Name(format!("pending:{}:{}:{}", session.cwd.len(), session.cwd, session.path).into()), label, self.palette)
                    .disabled(!known || !self.ready || !self.effect_pending.is_empty())
                    .on_click(cx.listener(move |this, _, _, cx| this.jump_pending(session.clone(), cx))));
            }
            if count == 0 { list = list.child(div().text_color(rgb(c.muted)).child("暂无待处理会话请求")); }
            footer = footer.child(list);
        }
        footer.child(div().flex().gap_2()
            .child(theme::button("pending-toggle", format!("待处理 · {count} {}", if self.pending_navigation.open { "▾" } else { "▸" }), self.palette)
                .on_click(cx.listener(|this, _, _, cx| { this.pending_navigation.open = !this.pending_navigation.open; cx.notify(); })))
            .child(theme::button("workspace-settings", "设置", self.palette).on_click(cx.listener(|this, _, _, cx| {
                this.business_open = true; this.workbench.update(cx, |view, cx| view.open_settings(cx)); this.sync_panes(cx); cx.notify();
            })))).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn request(id: &str, cwd: &str, path: &str) -> Value { json!({"id":id,"cwd":cwd,"sessionPath":path,"source":"extension"}) }
    #[test]
    fn aggregate_exact_scopes_auth_exclusion_and_independent_unread() {
        let mut model = PendingNavigation::default(); model.start(3);
        model.observe(3, Kind::Questions.channel(), &json!([request("a","/p","/s"), request("b","/q","/s"),
            {"id":"auth","cwd":"/p","sessionPath":"/s","source":"provider-auth"},
            {"id":"global","cwd":"/p","sessionPath":"/s","scope":"global"}, {"id":"missing","cwd":"/p"}]));
        model.observe(3, Kind::Permissions.channel(), &json!([request("permission","/p","/s")]));
        assert_eq!(model.count("/p", "/s"), 2); assert_eq!(model.sessions().len(), 2);
        model.observe(3, "pion:agent-unread-sessions", &json!([]));
        assert_eq!(model.count("/p", "/s"), 2);
        model.observe(4, Kind::Questions.channel(), &json!([])); assert_eq!(model.count("/p", "/s"), 2);
        model.observe(3, Kind::Questions.channel(), &json!([])); assert_eq!(model.count("/p", "/s"), 1);
    }
    #[test]
    fn push_retires_snapshot_actual_response_drains_once_and_closed_clears() {
        let mut model = PendingNavigation::default(); model.start(3); model.snapshot(8, Kind::Questions);
        model.observe(3, Kind::Questions.channel(), &json!([request("a","/p","/s")]));
        let mut response = Response { connection_epoch: 4, ticket: 8, id: 1, method: ReadMethod::Questions, result: Ok(json!([])) };
        assert!(!model.receive(&response)); assert!(model.flights.contains_key(&8));
        response.connection_epoch = 3; assert!(model.receive(&response)); assert!(!model.receive(&response));
        assert_eq!(model.count("/p", "/s"), 1); model.closed(4); assert_eq!(model.count("/p", "/s"), 1);
        model.closed(3); assert!(model.sessions().is_empty());
    }
}
