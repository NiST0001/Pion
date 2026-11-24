//! Retained local Git review. Confirmed writes reuse host GitService through
//! BusinessRequest; no filesystem/shell/SDK or constructor-side requests.
use crate::{
    agent_wire::Response,
    activation::primary_activation,
    business_wire::{BusinessPanelState, BusinessRequest, BusinessScope},
    theme::NativePalette,
};
use gpui::{
    ClickEvent, Context, ElementId, Entity, EventEmitter, Window, div, prelude::*, px, rgb,
};
use gpui_base::{
    Button,
    input::{Input, InputState},
};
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
    history_source: Option<Source>,
    dock: Option<(bool, bool)>,
    history_scroll: gpui::ScrollHandle,
    history_stale: bool,
    worktree_source: Option<Source>,
    switch_available: bool,
    switch_proposal: Option<Worktree>,
    switch_pending: Option<(Source, Worktree)>,
    switch_ready: Option<(u64, String)>,
    inputs_dirty: bool,
}
impl EventEmitter<BusinessRequest> for GitPanel {}
impl EventEmitter<GitWorktreeSwitch> for GitPanel {}
impl GitPanel {
    pub fn can_dispatch(&self, request: &BusinessRequest) -> bool {
        self.state.can_dispatch(request)
    }
    pub fn new(tickets: Rc<Cell<u64>>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            state: BusinessPanelState::new("git", tickets),
            palette: NativePalette::default(),
            status: None,
            diff: None,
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
            history_source: None,
            dock: None,
            history_scroll: gpui::ScrollHandle::default(),
            history_stale: false,
            worktree_source: None,
            switch_available: false,
            switch_proposal: None,
            switch_pending: None,
            switch_ready: None,
            inputs_dirty: false,
        }
    }
    pub fn set_palette(&mut self, palette: NativePalette, cx: &mut Context<Self>) {
        self.palette = palette;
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
            self.clear_review();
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
        self.notice = Some("工作树切换已交给工作区处理；以工作区实际选择为准。");
        self.changed(cx);
        Some(cwd)
    }
    pub fn set_dock(&mut self, dock: Option<(bool, bool)>, cx: &mut Context<Self>) {
        if self.dock == dock { return; }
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
        self.notice = None;
        if is_mutation(operation) {
            // Results never authorize another write. Fresh status is required even on error.
            self.clear_review();
            self.history_stale = self.history_source.is_some();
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
        if !s.mutations_enabled
            || s.truncated
            || !d.selectable
            || d.truncated
            || d.binary
            || d.review_receipt.is_none()
            || (action == "unstage") != (d.scope == "staged")
            || (hunk.is_none() && self.selected_lines.is_empty())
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
        let Some(reply) = self.state.receive(response) else {
            return;
        };
        let Some(request) = self.pending.take() else {
            return;
        };
        let switching = self.switch_pending.take();
        self.changed(cx);
        if !reply.current || request.ticket != response.ticket {
            return;
        }
        let args = &request.params["args"];
        let operation = reply.operation.as_str();
        if is_mutation(operation) {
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
        let value = reply.payload;
        if reply.error || value.to_string().len() > 256 * 1024 {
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
        if self
            .history_source
            .as_ref()
            .is_some_and(|old| old != &source)
        {
            self.history_stale = true;
        }
        let valid = match operation {
            "status" => match serde_json::from_value::<Status>(value) {
                Ok(status) if valid_status(&status) => {
                    let refresh_registration = self.refresh_renamed_worktrees;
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
                        && valid_diff(&diff, args, &source) =>
                {
                    self.selected_lines.clear();
                    self.diff = Some(diff);
                    true
                }
                _ => false,
            },
            "history" => self.publish_history(value, args, source),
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
        self.history_stale |= self.history_source.is_some();
        self.notice = Some("读取失败、来源变化或超出显示预算；保留已有提交页，请显式刷新。");
    }
    pub fn rejected(&mut self, ticket: u64, cx: &mut Context<Self>) {
        let Some(request) = self.pending.as_ref().filter(|r| r.ticket == ticket) else {
            return;
        };
        let current = self.state.can_dispatch(request);
        self.state.rejected(ticket);
        self.pending = None;
        self.switch_pending = None;
        self.refresh_renamed_worktrees = false;
        if current {
            self.notice = Some("请求未派发；可显式刷新后再操作。");
        }
        self.changed(cx);
    }
    pub fn closed(&mut self, epoch: u64, cx: &mut Context<Self>) {
        self.state.owner_closed(epoch);
        if !self.state.busy() {
            self.pending = None;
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
            {
                action(this, cx);
            }
        }))
    }
}

#[path = "p4_git_history.rs"]
mod history;
#[path = "p4_git_history_view.rs"]
mod history_view;
use history::ViewedHistory;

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
        let c = self.palette.colors();
        let locked = self.confirmation.is_some() || self.switch_proposal.is_some();
        let mut body = div()
            .id("p4-git-scroll")
            .flex()
            .flex_col()
            .gap(px(8.))
            .size_full()
            .overflow_y_scroll()
            .p(px(12.))
            .text_color(rgb(c.text))
            .child(div().text_lg().child("Git 审查 · 本地工作区"));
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
                    "{} · {} · hunk {} · 行 {}",
                    args["action"], args["path"], args["hunkId"], args["lineIds"]
                ),
                _ => format!("{} · {}", operation, args["paths"]),
            };
            return body
                .child(format!("仓库 {} · {}", args["root"], detail))
                .child(if operation == "discard" || args["action"] == "discard" {
                    "丢弃将覆盖所选未暂存内容；普通未跟踪文件将直接删除。"
                } else {
                    "本地 Git 配置（如 filters、hooks、签名程序）可能执行外部程序。"
                })
                .child(self.button(
                    "git-confirm-write",
                    "确认本次写入及配置程序副作用",
                    false,
                    cx,
                    |this, cx| {
                        if let Some((operation, args)) = this.confirmation.take() {
                            if !this.request(&operation, args, cx) {
                                this.changed(cx);
                            }
                        }
                    },
                ))
                .child(
                    self.button("git-cancel-write", "取消", false, cx, |this, cx| {
                        this.confirmation = None;
                        this.changed(cx);
                    }),
                );
        }
        if let Some(tree) = &self.switch_proposal {
            return body
                .child(format!(
                    "从 {:?} 切换到 {:?}？保留原会话和草稿。",
                    self.selected_root().unwrap_or_default(),
                    tree.cwd
                ))
                .child(self.button(
                    "git-confirm-switch",
                    "核对登记并切换",
                    false,
                    cx,
                    Self::confirm_switch,
                ))
                .child(
                    self.button("git-cancel-switch", "取消", false, cx, |this, cx| {
                        this.switch_proposal = None;
                        this.changed(cx);
                    }),
                );
        }
        body = body.child(
            div()
                .flex()
                .flex_wrap()
                .gap(px(6.))
                .child(
                    self.button("git-refresh", "刷新状态", locked, cx, |this, cx| {
                        this.request("status", json!({}), cx);
                    }),
                )
                .when(self.dock.is_none(), |body| body.child(self.button(
                    "git-history", "提交图 · 刷新", locked, cx, |this, cx| {
                        this.request("history", json!({"cursor":null}), cx);
                    },
                )))
                .child(self.button(
                    "git-worktrees",
                    "刷新工作树",
                    locked,
                    cx,
                    |this, cx| {
                        this.request("worktrees", json!({}), cx);
                    },
                )),
        );
        if self.state.busy() {
            body = body.child("等待实际操作收口…");
        }
        if let Some(notice) = self.notice {
            body = body.child(div().text_color(rgb(c.warm)).child(notice));
        }
        if let Some(receipt) = &self.effect_receipt {
            body = body.child(receipt.clone());
        }
        if let Some(status) = &self.status {
            let writes = status.mutations_enabled && !status.truncated;
            body = body.child(format!(
                "{:?} · {} · Git 工作区 {} 个变更文件",
                status.root,
                status.branch.as_deref().unwrap_or("detached HEAD"),
                status.total_files
            ));
            if status.truncated {
                body = body.child(format!(
                    "文件显示已截断：{}/{}，仅供审查。",
                    status.files.len(),
                    status.total_files
                ));
            } else if !writes {
                body = body.child("当前仓库写入门未就绪。");
            }
            if writes && status.files.iter().any(|f| f.staged) && self.ready() {
                body = body.child(Input::new(&self.message)).child(self.button(
                    "git-propose-commit",
                    "提交暂存区…",
                    false,
                    cx,
                    |this, cx| this.propose("commit", None, cx),
                ));
            }
            for (index, file) in status.files.iter().enumerate() {
                let mut row = div()
                    .flex()
                    .flex_wrap()
                    .gap(px(6.))
                    .child(format!("{} {:?}", file.kind, file.path));
                for (scope, enabled, label) in [
                    ("unstaged", file.unstaged, "未暂存 diff"),
                    ("staged", file.staged, "已暂存 diff"),
                ] {
                    if !enabled {
                        continue;
                    }
                    let args = json!({"snapshotId":status.snapshot_id,"stamp":status.stamp,"revision":status.revision,"path":file.path,"scope":scope});
                    row = row.child(self.button(
                        (scope, index),
                        label,
                        !relative(&file.path),
                        cx,
                        move |this, cx| {
                            this.request("diff", args.clone(), cx);
                        },
                    ));
                }
                for (operation, enabled, label) in [
                    ("stage", file.unstaged, "暂存…"),
                    ("unstage", file.staged, "取消暂存…"),
                    ("discard", file.unstaged, "丢弃此文件…"),
                ] {
                    if !enabled {
                        continue;
                    }
                    let path = file.path.clone();
                    row = row.child(self.button(
                        (operation, index),
                        label,
                        !writes || file.conflicted || !relative(&path),
                        cx,
                        move |this, cx| this.propose(operation, Some(path.clone()), cx),
                    ));
                }
                body = body.child(row);
            }
        }
        if let Some(diff) = &self.diff {
            body = body.child(
                div()
                    .text_color(rgb(c.accent))
                    .child(format!("{} · {:?}", diff.scope, diff.path)),
            );
            if diff.binary {
                body = body.child("二进制文件：无文本预览");
            }
            if diff.truncated {
                body = body.child("Diff 预览已截断（120 行 / 64 KiB）。");
            }
            let actions: &[(&str, &str)] = if diff.scope == "staged" {
                &[("unstage", "取消暂存选区…")]
            } else {
                &[("stage", "暂存选区…"), ("discard", "丢弃选区…")]
            };
            if diff.selectable {
                for &(action, label) in actions {
                    body = body.child(self.button(
                        (action, 512usize),
                        label,
                        self.selected_lines.is_empty(),
                        cx,
                        move |this, cx| this.propose_selection(action, None, cx),
                    ));
                }
            }
            for (index, line) in diff.lines.iter().enumerate() {
                let (color, prefix) = match line.kind.as_str() {
                    "add" => (c.accent, "+"),
                    "delete" => (c.warm, "-"),
                    "meta" => (c.muted, ""),
                    _ => (c.text, " "),
                };
                let mut row = div().text_xs().text_color(rgb(color));
                if diff.selectable && matches!(line.kind.as_str(), "add" | "delete") {
                    let id = line.id.clone();
                    row = row.child(self.button(
                        ("git-select-line", index),
                        if self.selected_lines.contains(&id) {
                            "取消选择该行"
                        } else {
                            "选择该行"
                        },
                        false,
                        cx,
                        move |this, cx| {
                            if !this.selected_lines.remove(&id) {
                                this.selected_lines.insert(id.clone());
                            }
                            this.changed(cx);
                        },
                    ));
                }
                row = row.child(format!("{}{}", prefix, line.text));
                if diff.selectable && line.kind == "meta" {
                    for &(action, label) in actions {
                        let hunk = line.hunk_id.clone();
                        row = row.child(self.button(
                            (action, index + 513),
                            label,
                            false,
                            cx,
                            move |this, cx| this.propose_selection(action, Some(hunk.clone()), cx),
                        ));
                    }
                }
                body = body.child(row);
            }
        }
        if self.dock.is_none() { body = body.child(self.history_rows(false, cx)); }
        if !self.worktrees.is_empty() {
            if self.worktree_writes && self.ready() {
                body = body.child(Input::new(&self.branch)).child(self.button(
                    "git-create-worktree",
                    "创建工作树…",
                    false,
                    cx,
                    |this, cx| this.propose_worktree("createWorktree", None, None, cx),
                ));
            } else {
                body = body.child("工作树增删需先刷新状态、再刷新工作树，且生命周期门须就绪。");
            }
            if !self.switch_available {
                body = body.child("当前工作区未启用工作树切换。");
            }
        }
        if self.ready() && self.worktrees.iter().any(|tree| self.can_rename(tree)) {
            body = body.child(Input::new(&self.new_branch));
        }
        for (index, tree) in self.worktrees.iter().enumerate() {
            let selected = Some(tree.cwd.as_str()) == self.selected_root();
            let can_delete =
                !tree.is_main && !selected && tree.git_branch.as_deref().is_some_and(valid_branch);
            let (destination, cwd, branch) =
                (tree.clone(), tree.cwd.clone(), tree.git_branch.clone());
            let rename_target = tree.clone();
            body = body.child(
                div()
                    .text_sm()
                    .child(format!(
                        "{} · {:?}{}",
                        tree.name,
                        tree.cwd,
                        if selected { " · 当前" } else { "" }
                    ))
                    .child(self.button(
                        ("git-switch", index),
                        "切换到此工作树…",
                        selected || !self.switch_available,
                        cx,
                        move |this, cx| this.propose_switch(destination.clone(), cx),
                    ))
                    .when(selected, |row| row.child(self.button(
                        ("git-rename-branch", index),
                        "重命名当前分支…",
                        !self.can_rename(tree),
                        cx,
                        move |this, cx| this.propose_rename(&rename_target, cx),
                    )))
                    .child(self.button(
                        ("git-delete-worktree", index),
                        "删除此工作树及分支…",
                        !self.worktree_writes || !can_delete,
                        cx,
                        move |this, cx| {
                            this.propose_worktree(
                                "deleteWorktree",
                                Some(cwd.clone()),
                                branch.clone(),
                                cx,
                            )
                        },
                    )),
            );
        }
        body
    }
}

#[path = "p4_git_checks.rs"]
mod checks;
use checks::*;
