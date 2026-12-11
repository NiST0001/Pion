//! Retained local Git review. Confirmed writes reuse host GitService through
//! BusinessRequest; no filesystem/shell/SDK or constructor-side requests.
use crate::{
    agent_wire::Response,
    activation::primary_activation,
    business_wire::{BusinessPanelState, BusinessRequest, BusinessScope},
    theme::NativePalette,
};
use gpui::{
    AnyElement, ClickEvent, Context, ElementId, Entity, EventEmitter, Window, div, prelude::*, px, rgb,
};
use gpui_base::{Button, input::InputState};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{cell::Cell, collections::BTreeSet, rc::Rc};

#[derive(Clone, Deserialize)]
struct FileRow {
    path: String,
    kind: String,
    staged: bool,
    unstaged: bool,
    conflicted: bool,
}
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Worktree {
    cwd: String,
    name: String,
    is_main: bool,
    git_branch: Option<String>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Status {
    root: String,
    stamp: String,
    revision: String,
    snapshot_id: String,
    branch: Option<String>,
    head: Option<String>,
    operation: Option<String>,
    files: Vec<FileRow>,
    total_files: usize,
    truncated: bool,
    mutations_enabled: bool,
}
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DiffLine {
    id: String,
    hunk_id: String,
    kind: String,
    text: String,
    old_line: Option<u64>,
    new_line: Option<u64>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Diff {
    path: String,
    scope: String,
    lines: Vec<DiffLine>,
    truncated: bool,
    binary: bool,
    selectable: bool,
    review_receipt: Option<String>,
    patch_digest: String,
    patch_bytes: usize,
}

#[derive(Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Source {
    root: String,
    stamp: String,
    revision: String,
    snapshot_id: String,
}
impl Source {
    fn valid(&self, root: Option<&str>) -> bool {
        Some(self.root.as_str()) == root
            && text(&self.root, 4096)
            && text(&self.stamp, 512)
            && text(&self.revision, 512)
            && text(&self.snapshot_id, 256)
    }
    fn matches_status(&self, s: &Status) -> bool {
        self.root == s.root
            && self.stamp == s.stamp
            && self.revision == s.revision
            && self.snapshot_id == s.snapshot_id
    }
    fn matches_args(&self, args: &Value) -> bool {
        args["root"] == self.root && args["stamp"] == self.stamp
            && args["revision"] == self.revision && args["snapshotId"] == self.snapshot_id
    }
}
impl Status {
    fn source_args(&self) -> Value {
        json!({"root": self.root, "stamp": self.stamp, "revision": self.revision, "snapshotId": self.snapshot_id})
    }
}

/// Notification that an exact, re-verified worktree may be taken by Root.
/// Subscribe, opt in with `set_switch_available`, and call `take_switch` with
/// the actual current Root scope. Root must still admit the destination via
/// its normal selection route, preserve the old draft, and publish its own
/// fresh scope only after successful adoption. No checkout or migration.
#[derive(Clone)]
pub struct GitWorktreeSwitch {
    ticket: u64,
    pub confirmed: bool,
}
impl GitWorktreeSwitch {
    pub fn ticket(&self) -> u64 { self.ticket }
}

fn text(value: &str, limit: usize) -> bool {
    !value.is_empty() && value.len() <= limit && !value.contains('\0')
}
fn relative(path: &str) -> bool {
    text(path, 4096)
        && !path.contains('\\')
        && path.as_bytes().get(1) != Some(&b':')
        && path.split('/').all(|p| !matches!(p, "" | "." | ".."))
}
fn absolute(path: &str) -> bool {
    text(path, 4096) && std::path::Path::new(path).is_absolute()
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Worktrees {
    worktrees: Vec<Worktree>,
    truncated: bool,
    worktree_mutations_enabled: bool,
}

pub struct GitPanel {
    state: BusinessPanelState,
    palette: NativePalette,
    status: Option<Status>,
    diff: Option<Diff>,
    review: review::ReviewView,
    review_base: Option<fn() -> AnyElement>,
    history: ViewedHistory,
    history_refs_open: bool,
    worktrees: Vec<Worktree>,
    notice: Option<&'static str>,
    message: Entity<InputState>,
    branch: Entity<InputState>,
    new_branch: Entity<InputState>,
    refresh_renamed_worktrees: bool,
    worktree_writes: bool,
    confirmation: Option<(String, Value)>,
    effect_receipt: Option<String>,
    selected_lines: BTreeSet<String>,
    generation: u64,
    pending: Option<BusinessRequest>,
    dock: Option<(bool, bool)>,
    history_scroll: gpui::ScrollHandle,
    history_stale: bool,
    history_notice: Option<&'static str>,
    worktree_source: Option<Source>,
    switch_available: bool,
    switch_proposal: Option<Worktree>,
    switch_pending: Option<(Source, Worktree)>,
    switch_ready: Option<(u64, String)>,
    inputs_dirty: bool,
    display_dirty_after: Option<u64>,
    display_recovery_ticket: Option<u64>,
    recovered_status: Option<Status>,
}
impl EventEmitter<BusinessRequest> for GitPanel {}
impl EventEmitter<GitWorktreeSwitch> for GitPanel {}
impl GitPanel {
    pub fn can_dispatch(&self, request: &BusinessRequest) -> bool {
        self.state.can_dispatch(request)
    }
    pub fn is_display_recovery(&self, request: &BusinessRequest) -> bool {
        self.display_recovery_ticket == Some(request.ticket) && request.params["operation"] == "status"
    }
    pub fn new(tickets: Rc<Cell<u64>>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            state: BusinessPanelState::new("git", tickets),
            palette: NativePalette::default(),
            status: None,
            diff: None,
            review: review::ReviewView::default(),
            review_base: None,
            history: ViewedHistory::default(),
            history_refs_open: false,
            worktrees: vec![],
            notice: None,
            message: cx
                .new(|cx| InputState::new(window, cx).placeholder("提交说明（最多 10000 字符）")),
            branch: cx.new(|cx| {
                InputState::new(window, cx).placeholder("完整分支名称（创建 / 删除确认）")
            }),
            new_branch: cx.new(|cx| InputState::new(window, cx).placeholder("新分支名称")),
            refresh_renamed_worktrees: false,
            worktree_writes: false,
            confirmation: None,
            effect_receipt: None,
            selected_lines: BTreeSet::new(),
            generation: 0,
            pending: None,
            dock: None,
            history_scroll: gpui::ScrollHandle::default(),
            history_stale: false,
            history_notice: None,
            worktree_source: None,
            switch_available: false,
            switch_proposal: None,
            switch_pending: None,
            switch_ready: None,
            inputs_dirty: false,
            display_dirty_after: None,
            display_recovery_ticket: None,
            recovered_status: None,
        }
    }
    /// The window provides the same measured Base as the settings workbench.
    pub fn with_review_base(mut self, surface: fn() -> AnyElement) -> Self {
        self.review_base = Some(surface);
        self
    }
    pub fn set_palette(&mut self, palette: NativePalette, cx: &mut Context<Self>) {
        if self.palette != palette {
            self.palette = palette;
            self.review.style_editor(palette, cx);
        }
        cx.notify();
    }
    pub fn set_scope(&mut self, scope: BusinessScope, cx: &mut Context<Self>) {
        let old = self.state.scope();
        if old == &scope {
            return;
        }
        if old.target != scope.target
            || old.epoch != scope.epoch
            || old.selection != scope.selection
        {
            self.display_dirty_after = None;
            self.display_recovery_ticket = None;
            self.recovered_status = None;
            self.clear_review();
            self.review.reset_scope();
            self.clear_history();
            self.effect_receipt = None;
            self.notice = None;
            self.inputs_dirty = true;
        } else if !scope.active {
            // The retained history stays visible on return; old write authority does not.
            self.clear_review();
            self.inputs_dirty = true;
        }
        self.confirmation = None;
        self.switch_proposal = None;
        self.switch_pending = None;
        self.state.set_scope(scope);
        self.changed(cx);
        self.advance_display_recovery(cx);
    }
    /// Refresh only the cached status; local editors and opened differences stay put.
    pub fn display_invalidated(&mut self, epoch: u64, cx: &mut Context<Self>) {
        if epoch == self.state.scope().epoch {
            self.display_dirty_after = Some(self.pending.as_ref().map_or(0, |request| request.ticket));
            cx.notify();
        }
    }
    pub fn advance_display_recovery(&mut self, cx: &mut Context<Self>) {
        if self.display_dirty_after.is_none() || !self.ready() { return; }
        let Some(request) = self.state.request("status", json!({})) else { return; };
        self.display_dirty_after = None;
        self.display_recovery_ticket = Some(request.ticket);
        self.pending = Some(request.clone());
        cx.emit(request);
        cx.notify();
    }
    pub fn set_switch_available(&mut self, available: bool, cx: &mut Context<Self>) {
        if self.switch_available == available {
            return;
        }
        self.switch_available = available;
        self.switch_proposal = None;
        self.switch_pending = None;
        self.changed(cx);
    }
    pub fn take_switch(
        &mut self,
        event: &GitWorktreeSwitch,
        scope: &BusinessScope,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        if !self.switch_available
            || !scope.active
            || scope != self.state.scope()
            || !event.confirmed
            || self.switch_ready.as_ref()?.0 != event.ticket
        {
            return None;
        }
        let (_, cwd) = self.switch_ready.take()?;
        self.changed(cx);
        Some(cwd)
    }
    pub fn set_dock(&mut self, dock: Option<(bool, bool)>, cx: &mut Context<Self>) {
        if self.dock == dock { return; }
        if self.dock.is_some_and(|(review, _)| review)
            && !dock.is_some_and(|(review, _)| review)
        {
            self.clear_review();
            self.review.reset_scope();
            self.inputs_dirty = true;
        }
        self.dock = dock;
        // Retire this view's admission, retaining the committed history and cursor.
        self.confirmation = None;
        self.switch_proposal = None;
        self.switch_pending = None;
        self.switch_ready = None;
        let scope = self.state.scope().clone();
        if scope.active {
            self.state.set_scope(BusinessScope { active: false, ..scope.clone() });
            self.state.set_scope(scope);
        }
        self.changed(cx);
    }
    fn changed(&mut self, cx: &mut Context<Self>) {
        self.generation = self.generation.saturating_add(1);
        self.switch_ready = None;
        cx.notify();
    }
    fn clear_review(&mut self) {
        self.status = None;
        self.diff = None;
        self.review.clear();
        self.selected_lines.clear();
        self.worktrees.clear();
        self.worktree_source = None;
        self.worktree_writes = false;
        self.refresh_renamed_worktrees = false;
        self.confirmation = None;
    }
    fn ready(&self) -> bool {
        self.state.scope().active
            && self.selected_root().is_some_and(absolute)
            && !self.state.busy()
            && self.generation != u64::MAX
    }
    fn request(&mut self, operation: &str, args: Value, cx: &mut Context<Self>) -> bool {
        if !self.ready() || self.confirmation.is_some() || self.switch_proposal.is_some() {
            return false;
        }
        let Some(request) = self.state.request(operation, args) else {
            return false;
        };
        self.pending = Some(request.clone());
        if operation == "history" {
            self.history_notice = None;
        } else {
            self.notice = None;
        }
        if is_git_write(operation) {
            // Retire authority at admission; retain only the local editor for the actual pending write.
            let draft = if review::conflict_write(operation) { self.review.take_conflict_editor(cx) } else { None };
            self.clear_review();
            self.review.pending_edit = draft;
            self.effect_receipt = None;
        }
        self.changed(cx);
        cx.emit(request);
        true
    }
    fn propose_switch(&mut self, tree: Worktree, cx: &mut Context<Self>) {
        if !self.switch_available
            || self.worktree_source.is_none()
            || self.selected_root() == Some(&tree.cwd)
        {
            return;
        }
        self.switch_proposal = Some(tree);
        self.changed(cx);
    }
    fn confirm_switch(&mut self, cx: &mut Context<Self>) {
        let (Some(tree), Some(source)) =
            (self.switch_proposal.take(), self.worktree_source.clone())
        else {
            return;
        };
        if self.switch_available && self.request("worktrees", json!({}), cx) {
            self.switch_pending = Some((source, tree));
            if let Some(request) = &self.pending {
                cx.emit(GitWorktreeSwitch { ticket: request.ticket, confirmed: false });
            }
        } else {
            self.changed(cx);
        }
    }
    fn propose(&mut self, operation: &str, path: Option<String>, cx: &mut Context<Self>) {
        if self.state.busy() {
            return;
        }
        let Some(s) = &self.status else {
            return;
        };
        if !s.mutations_enabled || s.truncated {
            return;
        }
        let message = if operation == "commit" {
            Some(self.message.read(cx).value().to_string())
        } else {
            None
        };
        if message.as_ref().is_some_and(|m| {
            m.trim().is_empty() || m.encode_utf16().count() > 10000 || m.contains('\0')
        }) {
            self.notice = Some("请填写有效的有界提交说明");
            cx.notify();
            return;
        }
        let allowed = match (operation, path.as_deref()) {
            ("commit", None) => s.files.iter().any(|f| f.staged),
            ("stage" | "unstage" | "discard", Some(path)) if relative(path) => {
                s.files.iter().any(|f| {
                    f.path == path
                        && !f.conflicted
                        && if operation == "unstage" {
                            f.staged
                        } else {
                            f.unstaged
                        }
                })
            }
            _ => false,
        };
        if !allowed {
            return;
        }
        self.confirmation = Some((
            operation.into(),
            json!({"root":s.root,"stamp":s.stamp,"revision":s.revision,
            "snapshotId":s.snapshot_id,"paths":path.into_iter().collect::<Vec<_>>(),"message":message,
            "confirmed":true,"sideEffectsConfirmed":true}),
        ));
        self.changed(cx);
    }
    fn propose_selection(&mut self, action: &str, hunk: Option<String>, cx: &mut Context<Self>) {
        if self.state.busy() {
            return;
        }
        let (Some(s), Some(d)) = (&self.status, &self.diff) else {
            return;
        };
        if !self.review_selection_enabled(s, d)
            || !matches!(action, "stage" | "unstage" | "discard")
            || (action == "unstage") != (d.scope == "staged")
            || !review::valid_selection(d, hunk.as_deref(), &self.selected_lines)
        {
            return;
        }
        self.confirmation = Some((
            "applySelection".into(),
            json!({"root":s.root,"stamp":s.stamp,"revision":s.revision,
            "snapshotId":s.snapshot_id,"path":d.path,"action":action,"reviewReceipt":d.review_receipt,
            "patchDigest":d.patch_digest,"patchBytes":d.patch_bytes,"hunkId":hunk,
            "lineIds":if hunk.is_some() { Vec::<String>::new() } else { self.selected_lines.iter().cloned().collect() },
            "confirmed":true,"sideEffectsConfirmed":true}),
        ));
        self.changed(cx);
    }
    fn propose_worktree(
        &mut self,
        operation: &str,
        cwd: Option<String>,
        expected_branch: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.state.busy() || !self.worktree_writes {
            return;
        }
        let Some(s) = &self.status else {
            return;
        };
        if s.truncated
            || (operation == "deleteWorktree"
                && !self.worktrees.iter().any(|tree| {
                    !tree.is_main
                        && Some(tree.cwd.as_str()) != self.selected_root()
                        && cwd.as_ref() == Some(&tree.cwd)
                        && tree.git_branch.is_some()
                        && tree.git_branch == expected_branch
                }))
        {
            return;
        }
        let branch = self.branch.read(cx).value().to_string();
        if !valid_branch(&branch) || expected_branch.as_ref().is_some_and(|b| b != &branch) {
            self.notice = Some("请输入完整分支名称；删除时须与所选真实工作树分支一致。");
            cx.notify();
            return;
        }
        self.confirmation = Some((
            operation.into(),
            json!({"root":s.root,"stamp":s.stamp,"revision":s.revision,
            "snapshotId":s.snapshot_id,"cwd":cwd,"branch":branch,"confirmed":true,"sideEffectsConfirmed":true}),
        ));
        self.changed(cx);
    }
    fn can_rename(&self, tree: &Worktree) -> bool {
        self.worktree_writes
            && self.selected_root() == Some(tree.cwd.as_str())
            && tree.git_branch.as_deref().is_some_and(valid_branch)
            && self.status.as_ref().is_some_and(|s| {
                !s.truncated && s.total_files == 0 && s.head.is_some() && s.operation.as_deref() == Some("none")
                    && s.branch == tree.git_branch
                    && self.worktree_source.as_ref().is_some_and(|source| source.matches_status(s))
            })
    }
    fn propose_rename(&mut self, tree: &Worktree, cx: &mut Context<Self>) {
        if !self.ready() || !self.can_rename(tree) || !self.worktrees.contains(tree) {
            return;
        }
        let (Some(s), Some(branch)) = (&self.status, &tree.git_branch) else { return; };
        let new_branch = self.new_branch.read(cx).value().to_string();
        if !valid_branch(&new_branch) || &new_branch == branch {
            self.notice = Some("请输入有效且不同于原名称的新分支名称。");
            cx.notify();
            return;
        }
        self.confirmation = Some(("renameBranch".into(), json!({
            "root":s.root,"stamp":s.stamp,"revision":s.revision,"snapshotId":s.snapshot_id,
            "cwd":tree.cwd,"branch":branch,"newBranch":new_branch,"confirmed":true,"sideEffectsConfirmed":true
        })));
        self.changed(cx);
    }
    fn selected_root(&self) -> Option<&str> {
        self.state.scope().target.as_ref().map(|t| t.cwd.as_str())
    }
    pub fn receive(&mut self, response: &Response, cx: &mut Context<Self>) {
        self.receive_snapshot(response, cx);
        self.advance_display_recovery(cx);
    }
    fn receive_snapshot(&mut self, response: &Response, cx: &mut Context<Self>) {
        let Some(reply) = self.state.receive(response) else {
            return;
        };
        let Some(request) = self.pending.take() else {
            return;
        };
        let recovery = self.display_recovery_ticket == Some(response.ticket);
        if recovery { self.display_recovery_ticket = None; }
        let switching = self.switch_pending.take();
        if !recovery { self.review.finish_preview_read(); }
        self.changed(cx);
        let operation = reply.operation.as_str();
        if !reply.current || request.ticket != response.ticket {
            if operation != "history" {
                self.review.pending_edit = None;
            }
            return;
        }
        let args = &request.params["args"];
        if is_git_write(operation) {
            if review::conflict_write(operation) {
                self.receive_conflict_write(operation, &reply.payload, reply.error, cx);
                return;
            }
            self.effect_receipt = (!reply.error)
                .then(|| mutation_receipt(operation, args, &reply.payload))
                .flatten();
            if self.effect_receipt.is_none() {
                self.notice = Some("写操作失败或效果未知；请显式刷新，勿自动重试。");
            } else if operation == "renameBranch"
                && matches!(reply.payload["outcome"].as_str(), Some("completed" | "completed-review-unavailable"))
            {
                self.refresh_renamed_worktrees = self.request("status", json!({}), cx);
            }
            return;
        }
        if recovery {
            if !reply.error && let Ok(status) = serde_json::from_value::<Status>(reply.payload)
                && valid_status(&status) && Some(status.root.as_str()) == self.selected_root() {
                // Keep the displayed review bound to its real snapshot. A fresh
                // status hint supplies no replacement diff/conflict/editor receipt.
                if self.status.as_ref().is_none_or(|old| old.root == status.root
                    && old.stamp == status.stamp && old.revision == status.revision
                    && old.snapshot_id == status.snapshot_id) {
                    self.status = Some(status);
                    self.recovered_status = None;
                } else { self.recovered_status = Some(status); }
            }
            return;
        }
        let value = reply.payload;
        let failed = reply.error;
        // Only the original graph read verifies graph freshness. Workspace
        // reads and writes retain the cursor for the next graph read to check.
        if operation == "history" {
            self.receive_history(value, args, failed);
            return;
        }
        if failed {
            self.read_failed();
            return;
        }
        let root = self.selected_root().map(str::to_owned);
        let Ok(source) = serde_json::from_value::<Source>(value.clone()) else {
            self.read_failed();
            return;
        };
        if !source.valid(root.as_deref()) {
            self.read_failed();
            return;
        }
        let valid = match operation {
            "status" => match serde_json::from_value::<Status>(value) {
                Ok(status) if valid_status(&status) => {
                    let refresh_registration = self.refresh_renamed_worktrees;
                    self.recovered_status = None;
                    self.clear_review();
                    self.status = Some(status);
                    if refresh_registration {
                        self.request("worktrees", json!({}), cx);
                    }
                    true
                }
                _ => false,
            },
            "diff" => match serde_json::from_value::<Diff>(value) {
                Ok(diff)
                    if self
                        .status
                        .as_ref()
                        .is_some_and(|s| source.matches_status(s))
                        && self.review.expects(&diff)
                        && valid_diff(&diff, args, &source)
                        && review::unique_line_keys(&diff) =>
                {
                    self.selected_lines.clear();
                    self.diff = Some(diff);
                    true
                }
                _ => false,
            },
            "readConflict" => self.publish_conflict(value, args, source),
            "worktrees" => match serde_json::from_value::<Worktrees>(value) {
                Ok(w) if valid_worktrees(&w, &source.root) => {
                    if self
                        .status
                        .as_ref()
                        .is_some_and(|s| !source.matches_status(s))
                    {
                        self.clear_review();
                    }
                    self.worktree_writes = w.worktree_mutations_enabled
                        && self
                            .status
                            .as_ref()
                            .is_some_and(|s| !s.truncated && source.matches_status(s));
                    self.worktrees = w.worktrees;
                    if let Some((expected, tree)) = switching {
                        if self.switch_available
                            && expected == source
                            && self.worktrees.contains(&tree)
                        {
                            self.switch_ready = Some((request.ticket, tree.cwd));
                            cx.emit(GitWorktreeSwitch {
                                ticket: request.ticket,
                                confirmed: true,
                            });
                        } else {
                            self.notice = Some("工作树登记已变化；请核对路径后重新选择。");
                        }
                    }
                    self.worktree_source = Some(source);
                    true
                }
                _ => false,
            },
            _ => false,
        };
        if !valid {
            self.read_failed();
        }
    }
    fn read_failed(&mut self) {
        self.clear_review();
        self.notice = Some("读取失败、审查来源变化或超出显示预算；请显式刷新 Git 状态。");
    }
    pub fn rejected(&mut self, ticket: u64, cx: &mut Context<Self>) {
        let Some(request) = self.pending.as_ref().filter(|r| r.ticket == ticket) else {
            return;
        };
        let current = self.state.can_dispatch(request);
        let history = request.params["operation"] == "history";
        self.state.rejected(ticket);
        self.pending = None;
        self.switch_pending = None;
        let recovery = self.display_recovery_ticket == Some(ticket);
        if !recovery { self.review.finish_preview_read(); }
        const NOTICE: &str = "请求未派发；可显式刷新后再操作。";
        if recovery {
            self.display_recovery_ticket = None;
        } else if history {
            if current { self.history_notice = Some(NOTICE); }
        } else {
            self.refresh_renamed_worktrees = false;
            if current { self.notice = Some(NOTICE); }
        }
        self.changed(cx);
        self.advance_display_recovery(cx);
    }
    pub fn closed(&mut self, epoch: u64, cx: &mut Context<Self>) {
        self.state.owner_closed(epoch);
        if !self.state.busy() {
            self.pending = None;
            self.review.finish_preview_read();
        }
        if self.state.scope().epoch == epoch {
            let mut scope = self.state.scope().clone();
            scope.active = false;
            self.set_scope(scope, cx);
            self.clear_review();
            self.clear_history();
            self.effect_receipt = None;
            self.notice = None;
            self.inputs_dirty = true;
        }
        self.changed(cx);
    }
    fn button(
        &self,
        id: impl Into<ElementId>,
        label: &'static str,
        disabled: bool,
        cx: &mut Context<Self>,
        action: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> Button {
        let generation = self.generation;
        let c = self.palette.colors();
        let id: ElementId = id.into();
        Button::new(ElementId::NamedInteger(
            format!("{id:?}").into(),
            generation,
        ))
        .disabled(disabled || !self.ready())
        .accessibility_label(label)
        .text_size(px(12.))
        .text_color(rgb(c.text))
        .px_2()
        .rounded(px(6.))
        .focus_visible(move |style| style.underline().text_color(rgb(c.accent)))
        .styles(|style| style.disabled(|style| style.opacity(0.5)))
        .child(label)
        .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
            if !disabled
                && primary_activation(event)
                && this.ready()
                && this.generation == generation
                && window.is_window_active()
                && !this.conflict_edit_composing(window, cx)
            {
                action(this, cx);
            }
        }))
    }
}

mod history;
mod history_view;
use history::ViewedHistory;
mod review;
use crate::p4_models::panel_style;

impl Render for GitPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if std::mem::take(&mut self.inputs_dirty) {
            // Retire the old editors, including their undo/IME state.
            self.message =
                cx.new(|cx| InputState::new(window, cx).placeholder("提交说明（最多 10000 字符）"));
            self.branch = cx.new(|cx| {
                InputState::new(window, cx).placeholder("完整分支名称（创建 / 删除确认）")
            });
            self.new_branch = cx.new(|cx| InputState::new(window, cx).placeholder("新分支名称"));
        }
        let contrast = self.palette == NativePalette::Contrast;
        let locked = self.confirmation.is_some() || self.switch_proposal.is_some();
        let root = div().relative().size_full().min_h_0().min_w_0().overflow_hidden()
            .when(contrast, |d| d.bg(rgb(self.palette.colors().panel)))
            .when(!contrast, |d| d.children(self.review_base.map(|base| base())));
        let mut body = div()
            .id(if locked { "p4-git-confirm-scroll" } else { "p4-git-scroll" })
            .relative().flex().flex_col().gap(px(9.)).size_full().min_h_0().min_w_0()
            .overflow_y_scroll().p(px(12.)).text_size(px(12.))
            .when(!locked, |d| d.track_scroll(&self.review.scroll))
            .text_color(review::review_ink(self.palette, false))
            .child(div().text_lg().child("Git 审查"));
        if self.recovered_status.is_some() {
            body = body.child(div().child("Git 状态已有更新 · 原差异和编辑保留，刷新采用新状态"));
        }
        if let Some((operation, args)) = &self.confirmation {
            let detail = match operation.as_str() {
                "commit" => format!("提交全部暂存更改 · 说明：{}", args["message"]),
                "createWorktree" => format!("从当前工作树 HEAD 创建分支 {}", args["branch"]),
                "deleteWorktree" => format!(
                    "删除 {} · 分支 {}（非强制，保留会话历史）",
                    args["cwd"], args["branch"]
                ),
                "renameBranch" => format!(
                    "重命名 {} · {} → {}（保留路径、提交和会话）",
                    args["cwd"], args["branch"], args["newBranch"]
                ),
                "applySelection" => format!(
                    "{} · {} · {}",
                    review::write_label(args["action"].as_str().unwrap_or_default()), args["path"],
                    if args["hunkId"].is_null() {
                        format!("所选 {} 行", args["lineIds"].as_array().map_or(0, Vec::len))
                    } else { "整个差异块".to_owned() }
                ),
                _ if review::conflict_write(operation) => self.conflict_confirmation_detail(operation, args),
                _ => format!("{} · {}", review::write_label(operation), args["paths"][0]),
            };
            return root.child(body.child(self.review_card(cx)
                .child("确认 Git 写入").child(self.review_rule())
                .child(format!("仓库 {}", args["root"])).child(detail)
                .when(operation == "discard" || args["action"] == "discard", |d| {
                    d.child("丢弃将覆盖所选未暂存内容；普通未跟踪文件将直接删除。")
                })
                .child("本地 Git 配置（如 filters、hooks、签名程序）可能执行外部程序。")
                .when(args["strategy"] == "content", |d| d.child(self.frozen_conflict_content(args)))
                .child(review::actions()
                    .child(self.review_cancel("取消", window, cx))
                    .child(self.review_button("git-confirm-write", if operation == "abortOperation" {
                        "确认中止及上述影响"
                    } else { "确认本次写入及配置程序副作用" }, false, false,
                        window, cx, |this, window, cx| {
                            if let Some((operation, args)) = this.confirmation.take() {
                                if review::conflict_write(&operation) && !this.recheck_conflict_intent(&operation, &args, window, cx) {
                                    this.notice = Some("来源或编辑已变化；请核对后重新确认。");
                                    this.changed(cx);
                                } else if !this.request(&operation, args, cx) { this.changed(cx); }
                            }
                        })))));
        }
        if let Some(tree) = &self.switch_proposal {
            return root.child(body.child(self.review_card(cx)
                .child(format!("从 {:?} 切换到 {:?}？保留原会话和草稿。",
                    self.selected_root().unwrap_or_default(), tree.cwd))
                .child(review::actions()
                    .child(self.review_cancel("取消", window, cx))
                    .child(self.review_button("git-confirm-switch", "核对登记并切换", false, false, window, cx,
                        |this, _, cx| this.confirm_switch(cx))))));
        }
        body = body.child(review::actions()
            .child(self.review_button("git-refresh", "刷新状态", false, false, window, cx, |this, _, cx| {
                this.request("status", json!({}), cx);
            }))
            .when(self.dock.is_none(), |body| body.child(self.button(
                "git-history", "提交图 · 刷新", false, cx, |this, cx| {
                    this.request("history", json!({"cursor":null}), cx);
                },
            ))));
        if let Some(notice) = self.notice {
            body = body.child(div().text_color(review::review_ink(self.palette, true)).child(notice));
        }
        if let Some(receipt) = &self.effect_receipt {
            body = body.child(receipt.clone());
        }
        if let Some(draft) = self.pending_conflict_draft(cx) { body = body.child(draft); }
        body = body.children(self.review_workspace(window, cx));
        if self.dock.is_none() { body = body.child(self.history_rows(false, cx)); }
        let open = self.review.worktrees_open;
        let mut worktrees = review::stack().child(self.review_rule()).child(review::actions()
            .child(self.review_button("git-worktrees-disclosure", if open { "▾ 工作树" } else { "▸ 工作树" },
                false, false, window, cx, |this, _, cx| {
                    this.review.worktrees_open = !this.review.worktrees_open;
                    this.changed(cx);
                }).aria_expanded(open))
            .child(self.review_button("git-worktrees", "刷新工作树", false, false, window, cx, |this, _, cx| {
                if this.request("worktrees", json!({}), cx) { this.review.worktrees_open = true; }
            })));
        if !open { return root.child(body.child(worktrees)); }
        if !self.worktrees.is_empty() && self.worktree_writes {
            worktrees = worktrees.child(panel_style::input(&self.branch, self.palette, cx)).child(self.review_button(
                "git-create-worktree", "创建工作树…", false, false, window, cx,
                |this, window, cx| this.review_proposal(window, cx,
                    |this, cx| this.propose_worktree("createWorktree", None, None, cx))));
        } else if self.worktree_source.is_some() {
            worktrees = worktrees.child("工作树增删需先刷新状态、再刷新工作树，且生命周期门须就绪。");
        }
        if !self.switch_available {
            worktrees = worktrees.child("当前工作区未启用工作树切换。");
        }
        if self.worktrees.iter().any(|tree| self.can_rename(tree)) {
            worktrees = worktrees.child(panel_style::input(&self.new_branch, self.palette, cx));
        }
        for (index, tree) in self.worktrees.iter().enumerate() {
            let selected = Some(tree.cwd.as_str()) == self.selected_root();
            let can_delete =
                !tree.is_main && !selected && tree.git_branch.as_deref().is_some_and(valid_branch);
            let (destination, cwd, branch) =
                (tree.clone(), tree.cwd.clone(), tree.git_branch.clone());
            let rename_target = tree.clone();
            worktrees = worktrees.child(div().child(format!("{} · {:?}{}", tree.name, tree.cwd,
                if selected { " · 当前" } else { "" })).child(review::actions()
                .child(self.review_button(("git-switch", index), "切换到此工作树…",
                    selected || !self.switch_available, false, window, cx,
                    move |this, window, cx| this.review_proposal(window, cx,
                        |this, cx| this.propose_switch(destination.clone(), cx))))
                .when(selected, |row| row.child(self.review_button(("git-rename-branch", index),
                    "重命名当前分支…", !self.can_rename(tree), false, window, cx,
                    move |this, window, cx| this.review_proposal(window, cx,
                        |this, cx| this.propose_rename(&rename_target, cx)))))
                .child(self.review_button(("git-delete-worktree", index), "删除此工作树及分支…",
                    !self.worktree_writes || !can_delete, false, window, cx,
                    move |this, window, cx| this.review_proposal(window, cx, |this, cx| {
                        this.propose_worktree("deleteWorktree", Some(cwd.clone()), branch.clone(), cx);
                    })))));
        }
        root.child(body.child(worktrees))
    }
}

mod checks;
use checks::*;

fn is_git_write(operation: &str) -> bool {
    is_mutation(operation) || review::conflict_write(operation)
}
