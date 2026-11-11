//! Retained local Git review. Confirmed writes reuse host GitService through
//! BusinessRequest; no filesystem/shell/SDK or constructor-side requests.
use std::{cell::Cell, rc::Rc, collections::BTreeSet};
use gpui::{div, prelude::*, px, rgb, Context, Entity, EventEmitter, Window};
use gpui_base::input::{Input, InputState};
use serde::Deserialize;
use serde_json::{json, Value};
use crate::{agent_wire::Response, business_wire::{BusinessPanelState, BusinessRequest, BusinessScope}, theme::{self, NativePalette}};

#[derive(Clone, Deserialize)]
struct FileRow { path: String, kind: String, staged: bool, unstaged: bool }
#[derive(Clone, Deserialize)]
struct Commit { hash: String, subject: String, author: String }
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Worktree { cwd: String, name: String, is_main: bool, git_branch: Option<String> }
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Status { root: String, stamp: String, revision: String, snapshot_id: String, branch: Option<String>, files: Vec<FileRow>, total_files: usize, truncated: bool, mutations_enabled: bool }
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DiffLine { id: String, hunk_id: String, kind: String, text: String }
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Diff { path: String, scope: String, lines: Vec<DiffLine>, truncated: bool, binary: bool,
    selectable: bool, review_receipt: Option<String>, patch_digest: String, patch_bytes: usize }
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct HistoryPage { root: String, revision: String, commits: Vec<Commit>, next_cursor: Option<Value> }
#[derive(Deserialize)]
struct History { page: HistoryPage }
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Worktrees { root: String, stamp: String, revision: String, snapshot_id: String, worktrees: Vec<Worktree>, worktree_mutations_enabled: bool }

pub struct GitPanel {
    state: BusinessPanelState, palette: NativePalette, status: Option<Status>,
    diff: Option<Diff>, commits: Vec<Commit>, history_revision: Option<String>,
    cursor: Option<Value>, history_reset: bool, worktrees: Vec<Worktree>, notice: Option<&'static str>,
    message: Entity<InputState>, branch: Entity<InputState>, worktree_writes: bool, confirmation: Option<(String, Value)>,
    effect_receipt: Option<Value>, selected_lines: BTreeSet<String>,
}
impl EventEmitter<BusinessRequest> for GitPanel {}
impl GitPanel {
    pub fn can_dispatch(&self, request: &BusinessRequest) -> bool { self.state.can_dispatch(request) }
    pub fn new(tickets: Rc<Cell<u64>>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self { state: BusinessPanelState::new("git", tickets), palette: NativePalette::default(), status: None,
            diff: None, commits: vec![], history_revision: None, cursor: None, history_reset: false, worktrees: vec![], notice: None,
            message: cx.new(|cx| InputState::new(window, cx).placeholder("提交说明（最多 10000 字符）")),
            branch: cx.new(|cx| InputState::new(window, cx).placeholder("完整分支名称（创建 / 删除确认）")),
            worktree_writes: false, confirmation: None, effect_receipt: None, selected_lines: BTreeSet::new() }
    }
    pub fn set_palette(&mut self, palette: NativePalette, cx: &mut Context<Self>) { self.palette = palette; cx.notify(); }
    pub fn set_scope(&mut self, scope: BusinessScope, cx: &mut Context<Self>) {
        let old = self.state.scope();
        if old.target != scope.target || old.epoch != scope.epoch || old.selection != scope.selection { self.clear(); }
        self.state.set_scope(scope); cx.notify();
    }
    fn clear(&mut self) { self.selected_lines.clear(); self.status = None; self.diff = None; self.commits.clear(); self.cursor = None; self.history_revision = None; self.history_reset = false; self.worktrees.clear(); self.worktree_writes = false; self.effect_receipt = None; self.notice = None; self.confirmation = None; }
    fn request(&mut self, operation: &str, args: Value, cx: &mut Context<Self>) {
        if let Some(request) = self.state.request(operation, args) { self.notice = None; cx.emit(request); cx.notify(); }
    }
    fn propose(&mut self, operation: &str, path: Option<String>, cx: &mut Context<Self>) {
        if self.state.busy() { return; }
        let Some(s) = &self.status else { return; };
        if !s.mutations_enabled || s.truncated { return; }
        let message = if operation == "commit" { Some(self.message.read(cx).value().to_string()) } else { None };
        if message.as_ref().is_some_and(|m| m.trim().is_empty() || m.chars().count() > 10000) {
            self.notice = Some("请填写有效的有界提交说明"); cx.notify(); return;
        }
        self.confirmation = Some((operation.into(), json!({"root":s.root,"stamp":s.stamp,"revision":s.revision,
            "snapshotId":s.snapshot_id,"paths":path.into_iter().collect::<Vec<_>>(),"message":message,
            "confirmed":true,"sideEffectsConfirmed":true})));
        cx.notify();
    }
    fn propose_selection(&mut self, action: &str, hunk: Option<String>, cx: &mut Context<Self>) {
        if self.state.busy() { return; }
        let (Some(s), Some(d)) = (&self.status, &self.diff) else { return; };
        if !d.selectable || d.truncated || d.binary || d.review_receipt.is_none()
            || (action == "unstage") != (d.scope == "staged") || (hunk.is_none() && self.selected_lines.is_empty()) { return; }
        self.confirmation = Some(("applySelection".into(), json!({"root":s.root,"stamp":s.stamp,"revision":s.revision,
            "snapshotId":s.snapshot_id,"path":d.path,"action":action,"reviewReceipt":d.review_receipt,
            "patchDigest":d.patch_digest,"patchBytes":d.patch_bytes,"hunkId":hunk,
            "lineIds":if hunk.is_some() { Vec::<String>::new() } else { self.selected_lines.iter().cloned().collect() },
            "confirmed":true,"sideEffectsConfirmed":true})));
        cx.notify();
    }
    fn propose_worktree(&mut self, operation: &str, cwd: Option<String>, expected_branch: Option<String>, cx: &mut Context<Self>) {
        if self.state.busy() || !self.worktree_writes { return; }
        let Some(s) = &self.status else { return; };
        let branch = self.branch.read(cx).value().to_string();
        if branch.trim().is_empty() || branch.len() > 512 || expected_branch.as_ref().is_some_and(|b| b != &branch) {
            self.notice = Some("请输入完整分支名称；删除时须与所选真实工作树分支一致。"); cx.notify(); return;
        }
        self.confirmation = Some((operation.into(), json!({"root":s.root,"stamp":s.stamp,"revision":s.revision,
            "snapshotId":s.snapshot_id,"cwd":cwd,"branch":branch,"confirmed":true,"sideEffectsConfirmed":true})));
        cx.notify();
    }
    fn selected_root(&self) -> Option<&str> { self.state.scope().target.as_ref().map(|t| t.cwd.as_str()) }
    pub fn receive(&mut self, response: &Response, cx: &mut Context<Self>) {
        let Some(reply) = self.state.receive(response) else { return; };
        if !reply.current { cx.notify(); return; }
        let mutation = ["stage", "unstage", "commit", "discard", "createWorktree", "deleteWorktree", "applySelection"].contains(&reply.operation.as_str());
        if reply.error && mutation { self.clear(); self.notice = Some("写操作失败或结果未知；仓库可能已有变化。请显式刷新，勿自动重试。"); cx.notify(); return; }
        if reply.error { self.history_reset = false; self.notice = Some("读取失败或来源已变化；保留当前阅读，可显式刷新。"); cx.notify(); return; }
        let root = self.selected_root().map(str::to_owned);
        let value = reply.payload;
        let valid = match reply.operation.as_str() {
            "createWorktree" | "deleteWorktree" => {
                self.clear();
                let valid = value["operation"] == reply.operation && value["refreshRequired"] == true
                    && matches!(value["outcome"].as_str(), Some("completed" | "partial" | "unknown"));
                self.notice = Some("工作树操作已返回；下列为实际效果凭证。请显式刷新，保留部分成功且勿自动重试。");
                if valid { self.effect_receipt = Some(value); }
                valid
            },
            "stage" | "unstage" | "commit" | "discard" | "applySelection" => {
                self.clear();
                self.notice = Some(if value["outcome"] == "completed" { "写操作已完成；请显式刷新审查。" }
                    else if value["outcome"] == "unknown" { "写入结果未知；请显式刷新，勿重复操作。" }
                    else { "写入已有成功凭证，后续审查暂不可用；请显式刷新，勿重复提交。" });
                value["refreshRequired"] == true && value["operation"] == reply.operation
                    && (value["outcome"] == "completed" || value["outcome"] == "completed-review-unavailable" || value["outcome"] == "unknown")
            },
            "status" => match serde_json::from_value::<Status>(value) {
                Ok(status) if Some(status.root.as_str()) == root.as_deref() && status.files.len() <= 512
                    && !status.snapshot_id.is_empty() && status.files.iter().all(|f| f.path.len() <= 4096) => {
                    self.clear(); self.status = Some(status); true
                }, _ => false,
            },
            "diff" => {
                let same = self.status.as_ref().is_some_and(|s| value["snapshotId"].as_str() == Some(s.snapshot_id.as_str())
                    && value["root"].as_str() == Some(s.root.as_str()) && value["stamp"].as_str() == Some(s.stamp.as_str())
                    && value["revision"].as_str() == Some(s.revision.as_str()));
                match serde_json::from_value::<Diff>(value) {
                    Ok(diff) if same && diff.lines.len() <= 120 && diff.lines.iter().map(|l| l.text.len()).sum::<usize>() <= 65536
                        && self.status.as_ref().is_some_and(|s| s.files.iter().any(|f| f.path == diff.path)) => { self.selected_lines.clear(); self.confirmation = None; self.diff = Some(diff); true }, _ => false,
                }
            },
            "history" => match serde_json::from_value::<History>(value) {
                Ok(h) if Some(h.page.root.as_str()) == root.as_deref() && h.page.commits.len() <= 200
                    && (self.history_reset || self.history_revision.as_ref().is_none_or(|r| r == &h.page.revision))
                    && h.page.commits.iter().all(|c| !c.hash.is_empty() && c.hash.len() <= 64 && c.subject.len() <= 65536 && c.author.len() <= 65536) => {
                    if self.history_reset { self.commits.clear(); }
                    self.history_reset = false;
                    self.history_revision = Some(h.page.revision); self.cursor = h.page.next_cursor;
                    // Preserve true hash identity at page boundaries; no text-based merging.
                    for commit in h.page.commits { if !self.commits.iter().any(|c| c.hash == commit.hash) { self.commits.push(commit); } }
                    true
                }, _ => false,
            },
            "worktrees" => match serde_json::from_value::<Worktrees>(value) {
                Ok(w) if Some(w.root.as_str()) == root.as_deref() && w.worktrees.len() <= 512
                    && w.worktrees.iter().all(|w| w.cwd.starts_with('/') && w.cwd.len() <= 4096 && w.name.len() <= 4096) => {
                        self.worktree_writes = w.worktree_mutations_enabled && self.status.as_ref().is_some_and(|s|
                            !s.truncated && s.root == w.root && s.stamp == w.stamp && s.revision == w.revision && s.snapshot_id == w.snapshot_id);
                        self.worktrees = w.worktrees; true }, _ => false,
            },
            _ => false,
        };
        if !valid { self.history_reset = false; self.notice = Some("Git 响应来源或显示预算无效，请刷新。"); }
        cx.notify();
    }
    pub fn rejected(&mut self, ticket: u64, cx: &mut Context<Self>) { self.state.rejected(ticket); self.history_reset = false; self.notice = Some("读取未派发，可重新操作。"); cx.notify(); }
    pub fn closed(&mut self, epoch: u64, cx: &mut Context<Self>) {
        self.state.owner_closed(epoch);
        if self.state.scope().epoch == epoch { self.clear(); let mut scope = self.state.scope().clone(); scope.active = false; self.state.set_scope(scope); }
        cx.notify();
    }
}
impl Render for GitPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.palette.colors();
        let mut body = div().id("p4-git-scroll").flex().flex_col().gap(px(8.)).size_full().overflow_y_scroll()
            .p(px(12.)).bg(rgb(c.panel)).text_color(rgb(c.text))
            .child(div().text_lg().child("Git 审查 · 本地工作区"))
            .child(div().text_xs().text_color(rgb(c.muted)).child("仓库写入逐项确认并复核真实权限门。丢弃仅单个普通文件；工作树增删经原生命周期门；完整文本 diff 支持 hunk / 跨行选择。"))
            .child(div().flex().gap(px(8.))
                .child(div().id("git-refresh").cursor_pointer().child("刷新状态").on_click(cx.listener(|this, _, _, cx| this.request("status", json!({}), cx))))
                .child(div().id("git-history").cursor_pointer().child("提交图").on_click(cx.listener(|this, _, _, cx| {
                    // Keep current reading until the explicit refresh really succeeds.
                    if let Some(request) = this.state.request("history", json!({"cursor":null})) {
                        this.history_reset = true; this.notice = None; cx.emit(request); cx.notify();
                    }
                })))
                .child(div().id("git-worktrees").cursor_pointer().child("工作树路径").on_click(cx.listener(|this, _, _, cx| this.request("worktrees", json!({}), cx)))));
        if self.state.busy() { body = body.child("等待实际操作收口…"); }
        if let Some((operation, args)) = self.confirmation.clone() {
            body = body.child(format!("确认 {} · {} · 路径 {} · 提交说明 {}", operation,
                    args["root"], args["paths"], args["message"]))
                .child(format!("工作树 {} · 分支 {}", args["cwd"], args["branch"]))
                .child(format!("选区动作 {} · 文件 {} · hunk {} · 行 {}", args["action"], args["path"], args["hunkId"], args["lineIds"]))
                .child(if operation == "discard" || args["action"] == "discard" { "丢弃将覆盖此文件的未暂存内容，普通未跟踪文件将直接删除；请自行保留所需内容。" }
                    else if operation == "deleteWorktree" { "删除使用非 force 工作树移除与 branch -d；保留会话历史，部分成功将逐项报告。" }
                    else { "此操作会写本地仓库；Git 配置的 filters、hooks、签名程序可能执行外部程序并产生其自身副作用。无自动 fetch/远端操作。" })
                .child(theme::button("git-confirm-write", "确认本次仓库写入及配置程序副作用", self.palette).disabled(self.state.busy())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.confirmation = None;
                        this.request(&operation, args.clone(), cx);
                        // Consume review immediately; failed/unknown writes require refresh.
                        this.status = None; this.diff = None; this.selected_lines.clear();
                    })))
                .child(theme::button("git-cancel-write", "返回审查", self.palette)
                    .on_click(cx.listener(|this, _, _, cx| { this.confirmation = None; cx.notify(); })));
        }
        if let Some(notice) = self.notice { body = body.child(div().text_color(rgb(c.warm)).child(notice)); }
        if let Some(receipt) = &self.effect_receipt { body = body.child(receipt.to_string()); }
        if let Some(status) = &self.status {
            body = body.child(format!("{} · {}", status.root, status.branch.as_deref().unwrap_or("detached HEAD")));
            if status.truncated { body = body.child(format!("文件显示已截断：{}/{}；此视图仅供审查。", status.files.len(), status.total_files)); }
            body = body.child(Input::new(&self.message))
                .child(theme::button("git-propose-commit", "提交暂存区…", self.palette)
                    .disabled(self.state.busy() || !status.mutations_enabled || status.truncated || !status.files.iter().any(|f| f.staged))
                    .on_click(cx.listener(|this, _, _, cx| this.propose("commit", None, cx))));
            for (index, file) in status.files.iter().enumerate() {
                let path = file.path.clone(); let snapshot = status.snapshot_id.clone();
                let stamp = status.stamp.clone(); let revision = status.revision.clone();
                let mut row = div().flex().gap(px(8.)).child(format!("{} {}", file.kind, file.path));
                for (scope, enabled) in [("unstaged", file.unstaged), ("staged", file.staged)] {
                    if enabled {
                        let path = path.clone(); let snapshot = snapshot.clone();
                        let stamp = stamp.clone(); let revision = revision.clone();
                        row = row.child(div().id((if scope == "staged" { "git-staged" } else { "git-unstaged" }, index)).cursor_pointer().text_color(rgb(c.accent))
                            .child(if scope == "staged" { "已暂存 diff" } else { "未暂存 diff" })
                            .on_click(cx.listener(move |this, _, _, cx| this.request("diff", json!({"snapshotId":snapshot,"stamp":stamp,"revision":revision,"path":path,"scope":scope}), cx))));
                    }
                }
                for (operation, enabled, label) in [("stage", file.unstaged, "暂存…"), ("unstage", file.staged, "取消暂存…"), ("discard", file.unstaged, "丢弃此文件…")] {
                    if enabled {
                        let path = file.path.clone();
                        row = row.child(theme::button((if operation == "stage" { "git-stage-write" } else if operation == "discard" { "git-discard-write" } else { "git-unstage-write" }, index), label, self.palette)
                            .disabled(self.state.busy() || !status.mutations_enabled || status.truncated)
                            .on_click(cx.listener(move |this, _, _, cx| this.propose(operation, Some(path.clone()), cx))));
                    }
                }
                body = body.child(row);
            }
        }
        if let Some(diff) = &self.diff {
            body = body.child(div().text_color(rgb(c.accent)).child(diff.path.clone()));
            if diff.binary { body = body.child("二进制文件：无文本预览"); }
            if !diff.selectable { body = body.child("此差异仅供阅读：截断、二进制、重命名、未跟踪或写入门未就绪时停用选区。"); }
            let actions = if diff.scope == "staged" { vec![("unstage", "取消暂存选区…")] }
                else { vec![("stage", "暂存选区…"), ("discard", "丢弃选区…")] };
            for (action, label) in &actions {
                let action = *action;
                body = body.child(theme::button(if action == "stage" { "git-selection-stage" } else if action == "unstage" { "git-selection-unstage" } else { "git-selection-discard" }, *label, self.palette)
                    .disabled(self.state.busy() || !diff.selectable || self.selected_lines.is_empty())
                    .on_click(cx.listener(move |this, _, _, cx| this.propose_selection(action, None, cx))));
            }
            for (index, line) in diff.lines.iter().enumerate() {
                let color = match line.kind.as_str() { "add" => c.accent, "delete" => c.warm, _ => c.text };
                let prefix = match line.kind.as_str() { "add" => "+", "delete" => "-", "meta" => "", _ => " " };
                let mut row = div().text_xs().text_color(rgb(color));
                if diff.selectable && (line.kind == "add" || line.kind == "delete") {
                    let id = line.id.clone();
                    row = row.child(theme::button(("git-select-line", index), if self.selected_lines.contains(&id) { "☑" } else { "☐" }, self.palette)
                        .disabled(self.state.busy()).on_click(cx.listener(move |this, _, _, cx| {
                            if !this.selected_lines.remove(&id) { this.selected_lines.insert(id.clone()); }
                            cx.notify();
                        })));
                }
                row = row.child(format!("{}{}", prefix, line.text));
                if diff.selectable && line.kind == "meta" {
                    for (action, label) in &actions {
                        let action = *action; let hunk = line.hunk_id.clone();
                        row = row.child(theme::button((if action == "stage" { "git-hunk-stage" } else if action == "unstage" { "git-hunk-unstage" } else { "git-hunk-discard" }, index), *label, self.palette)
                            .disabled(self.state.busy()).on_click(cx.listener(move |this, _, _, cx| this.propose_selection(action, Some(hunk.clone()), cx))));
                    }
                }
                body = body.child(row);
            }
            if diff.truncated { body = body.child("Diff 预览已截断（120 行 / 64 KiB）；操作按完整文件快照再次校验。"); }
        }
        for commit in &self.commits { body = body.child(div().text_sm().child(format!("{}  {} · {}", commit.hash, commit.subject, commit.author))); }
        if let Some(cursor) = self.cursor.clone() {
            body = body.child(div().id("git-history-more").cursor_pointer().text_color(rgb(c.accent)).child("更早本地提交")
                .on_click(cx.listener(move |this, _, _, cx| this.request("history", json!({"cursor":cursor}), cx))));
        }
        if !self.worktrees.is_empty() {
            body = body.child(Input::new(&self.branch))
                .child(theme::button("git-create-worktree", "从当前工作树 HEAD 创建分支…", self.palette)
                    .disabled(self.state.busy() || !self.worktree_writes)
                    .on_click(cx.listener(|this, _, _, cx| this.propose_worktree("createWorktree", None, None, cx))));
            if !self.worktree_writes { body = body.child("请先刷新状态再读取工作树；缺少生命周期端口时保留只读路径。"); }
        }
        for (index, tree) in self.worktrees.iter().enumerate() {
            let cwd = tree.cwd.clone(); let branch = tree.git_branch.clone();
            let can_delete = !tree.is_main && Some(tree.cwd.as_str()) != self.selected_root() && branch.is_some();
            body = body.child(div().text_sm().child(format!("{} · {}", tree.name, tree.cwd))
                .child(theme::button(("git-delete-worktree", index), "删除此工作树及分支…", self.palette)
                    .disabled(self.state.busy() || !self.worktree_writes || !can_delete)
                    .on_click(cx.listener(move |this, _, _, cx| this.propose_worktree("deleteWorktree", Some(cwd.clone()), branch.clone(), cx)))));
        }
        body
    }
}
