use super::*;
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DeleteReview {
    pub review_id: String,
    pub items: Vec<DeleteItem>,
    pub archived_count: usize,
    #[serde(skip)]
    pub selected: BTreeSet<usize>,
    #[serde(skip)]
    pub confirming: bool,
    #[serde(skip)]
    result: Option<DeleteReceipt>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DeleteReceipt {
    review_id: String,
    done: BTreeSet<usize>,
    removed: BTreeSet<String>,
    reason: String,
    warning: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DeleteItem {
    pub kind: String,
    pub name: String,
    pub cwd: String,
    pub project_cwd: Option<String>,
    pub session_path: Option<String>,
    pub session_id: Option<String>,
    selectable: Option<bool>,
}

impl DeleteItem {
    pub fn session(&self) -> bool { self.kind == "session" }
    pub fn enabled(&self) -> bool { self.selectable.unwrap_or_else(|| self.session()) }
    fn matches(&self, source: &Selection) -> bool {
        self.cwd == source.target.cwd && (!self.session() || self.session_path == source.target.session_path
            && self.session_id == source.target.session_id)
    }
}

impl DeleteReview {
    pub(super) fn read(value: &Value) -> Option<Self> {
        let review = Self::deserialize(value).ok()?;
        (!review.review_id.is_empty() && !review.items.is_empty()).then_some(review)
    }

    pub fn toggle(&mut self, index: usize) {
        if self.confirming || !self.items.get(index).is_some_and(DeleteItem::enabled) { return; }
        if !self.selected.remove(&index) { self.selected.insert(index); }
    }

    pub fn finished(&self) -> bool { self.result.is_some() }

    pub fn removed(&self, cwd: &str) -> bool {
        self.result.as_ref().is_some_and(|reply| reply.removed.contains(cwd))
    }

    pub fn outcome(&self, index: usize) -> Option<&'static str> {
        let result = self.result.as_ref()?;
        let item = &self.items[index];
        Some(if result.done.contains(&index) {
            if item.kind == "project" { "已清理" } else { "已删除" }
        } else if item.kind == "branch" && result.removed.contains(&item.cwd) {
            "已移除工作树"
        } else { "未确认删除" })
    }

    pub fn keeps_worktree(&self) -> bool {
        self.items.iter().enumerate().any(|(i, item)| item.kind == "branch" && !self.selected.contains(&i)
            && self.selected.iter().any(|&j| self.items[j].kind == "project" && Some(&self.items[j].cwd) == item.project_cwd.as_ref()))
    }

    fn confirmation(&self) -> Option<Value> {
        (self.confirming && !self.finished() && !self.selected.is_empty()).then(|| json!({
            "confirmed":true, "reviewId":self.review_id, "selected":self.selected,
        }))
    }
}

impl Workspace {
    pub(crate) fn review_project_deletion(&mut self, target: &ProjectTarget) {
        self.project_picker.deletion = None;
        self.project_submit(Method::ProjectDelete, json!({"projectCwd":target.project_cwd, "cwd":target.cwd,
            "branch":target.branch, "confirmed":false}), Operation::ReviewDeletion);
    }

    pub(crate) fn confirm_project_removal(&mut self, unlist: Option<&str>, content: &Entity<MainView>,
        window: &mut Window, cx: &mut App) {
        if self.project_picker.pending() || !self.project_edit_ready() { return; }
        if let Some(cwd) = unlist {
            self.project_submit(Method::ProjectRemove, json!({"cwd":cwd}), Operation::Remove(cwd.into()));
            return;
        }
        let Some(review) = &self.project_picker.deletion else { return; };
        let Some(params) = review.confirmation() else { return; };
        if let Some(source) = self.chat.selection().filter(|s| review.selected.iter().any(|&i| review.items[i].matches(s)))
            && !content.update(cx, |view, cx| view.completed_backend_draft_receipt(&source.route, window, cx)
                .is_some_and(|editor| self.drafts.ready_to_move(source, &editor, self.consumed_drafts.contains(&source.route)))) {
            self.project_picker.notice = Some("请先完成输入并等当前草稿保存后再试。");
            return;
        }
        self.project_submit(Method::ProjectDelete, params, Operation::Delete);
    }

    fn leave_project(&mut self, cx: &mut App) {
        self.retire_selection_display(cx);
        self.chat.leave_removed_project();
        self.project_picker.reopen = true;
        self.recovered_drafts = None;
        self.update_panel(cx);
    }

    pub(super) fn project_unlisted(&mut self, cwd: &str, value: Option<&Value>, cx: &mut App) {
        if !value.is_some_and(|v| v["saved"] == true && v["cwd"] == cwd) {
            self.project_picker.notice = Some("未确认项目列表更新，请刷新核对。");
            return;
        }
        let active = self.chat.cwd();
        if active == cwd || self.chat.catalog.snapshot().is_some_and(|catalog| catalog.projects.iter()
            .any(|project| project.cwd == cwd && project.branches.iter().any(|b| b.cwd == active))) {
            self.leave_project(cx);
        }
        self.project_picker.action_done = true;
        self.project_picker.rows = None;
        self.refresh_project_catalog();
    }

    pub(super) fn project_deleted(&mut self, value: Option<&Value>, cx: &mut App) {
        let Some(mut review) = self.project_picker.deletion.take() else { return; };
        self.project_picker.rows = None;
        self.refresh_project_catalog();
        let Some(reply) = value.and_then(|v| DeleteReceipt::deserialize(v).ok())
            .filter(|r| r.review_id == review.review_id) else {
            self.project_picker.notice = Some("删除结果未确认，请核对目录和会话后再操作。");
            return;
        };
        let completed = || review.selected.intersection(&reply.done).map(|&i| &review.items[i]);
        if reply.removed.contains(self.chat.cwd()) {
            self.leave_project(cx);
        } else if let Some(source) = self.chat.selection().filter(|s| completed().any(|item| item.session() && item.matches(s))) {
            self.chat.retire_deleted_row(&source.target.wire(source.revision));
            if let Some(id) = new_local_id() { self.select_new_draft(&format!("local-draft:{id}"), cx); }
            let _ = self.chat.refresh_list();
        } else if completed().any(|item| item.kind == "project" && item.cwd == self.chat.cwd()) {
            self.retire_selection_display(cx);
            self.chat.reopen_retained_project();
            self.update_panel(cx);
        } else if completed().any(|item| item.cwd == self.chat.cwd()) {
            let _ = self.chat.refresh_list();
        }
        self.project_picker.notice = match reply.reason.as_str() {
            "" if reply.done == review.selected => {
                if reply.warning.is_some() { Some("已删除所选内容。部分用量采集失败，原账本保留。") }
                else { self.project_picker.action_done = true; None }
            }
            "active" => Some("请先切换到其他工作树，再删除当前分支。"),
            "busy" => Some("请检查项目信任与写入权限，结束相关任务或终端后重试。"),
            "archived" => Some("所选会话已归档，已保留。请重新查看清单。"),
            "changed" => Some("目录或分支已变化，请重新查看清单。"),
            "branchKept" => Some("工作树已移除，本地分支删除未获确认。请检查合并状态。"),
            "git" => Some("Git 未完成删除，请检查工作树的本地改动、占用和分支状态。"),
            "registration" => Some("目录已变更，项目列表保存失败。请核对后移出列表。"),
            "session" => Some("会话删除未全部完成，请核对剩余记录。"),
            _ => Some("删除未全部完成，请核对实际目录与会话。"),
        };
        if !self.project_picker.action_done {
            review.result = Some(reply);
            self.project_picker.deletion = Some(review);
        }
    }
}
