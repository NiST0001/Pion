//! Visible Git panes share the existing owner pump and one business request slot.
use super::*;
use crate::business_wire::PanelReadQueue;
use std::time::{Duration, Instant};

const CHECK_INTERVAL: Duration = Duration::from_secs(5);
const CHECK_FAILED: &str = "自动刷新失败，保留上次结果。可手动刷新。";

#[derive(Default)]
pub(super) struct Refresh {
    reads: PanelReadQueue,
    last: Option<Instant>,
    active: bool,
}

impl Refresh {
    pub(super) fn invalidate(&mut self) {
        self.reads.retire();
        self.last = None;
    }

    pub(super) fn read_worktrees(&mut self) {
        self.reads.push_front("worktrees", json!({}));
    }

    pub(super) fn settled(&mut self) -> bool {
        let current = self.reads.settled(true);
        if current && self.reads.is_empty() { self.last = Some(Instant::now()); }
        current
    }
}

pub fn history_request(request: &BusinessRequest) -> bool {
    request.params["operation"] == "history"
        || (request.params["operation"] == "changes" && request.params["args"]["view"] == "history")
}

impl GitPanel {
    pub fn refresh_visible(&mut self, active: bool, now: Instant, cx: &mut Context<Self>) {
        if self.refresh.active != active {
            self.refresh.active = active;
            self.refresh.invalidate();
        }
        let Some((review, history)) = self.dock else { return; };
        if !active || !self.ready() || self.confirmation.is_some() || self.switch_proposal.is_some() { return; }
        if self.refresh.reads.is_empty() {
            if self.refresh.last.is_some_and(|last| now.duration_since(last) < CHECK_INTERVAL) { return; }
            let mut reads = Vec::new();
            let check_review = review && !self.review.editing() && self.review.pending_edit.is_none();
            if check_review {
                if self.status.is_none() {
                    reads.push(("status", json!({})));
                } else {
                    reads.push(("changes", json!({"view":"review"})));
                }
            }
            if history {
                reads.push(if self.history.page.is_none() {
                    ("history", json!({"cursor":null}))
                } else {
                    ("changes", json!({"view":"history"}))
                });
            }
            self.refresh.last = Some(now);
            self.refresh.reads.restart(reads);
        }
        let Some(request) = self.refresh.reads.next(&mut self.state) else { return; };
        self.pending = Some(request.clone());
        if request.params["operation"] != "changes" { self.changed(cx); }
        cx.emit(request);
    }

    fn check_changes(&mut self, view: &str, payload: &Value) -> bool {
        if payload["root"].as_str() != self.selected_root() { return false; }
        match view {
            "review" => {
                if !self.review.editing() && self.status.as_ref().is_some_and(|s|
                    payload["snapshotId"] != s.snapshot_id || payload["operation"].as_str() != s.operation.as_deref()
                        || payload["mutationsEnabled"] != s.mutations_enabled)
                {
                    self.refresh.reads.push_front("status", json!({}));
                } else if self.review.worktrees_open {
                    self.refresh.reads.push_front("changes", json!({"view":"worktrees"}));
                }
            }
            "history" => {
                if self.history_stale || self.history.page.as_ref().is_none_or(|p| payload["revision"] != p.revision) {
                    self.refresh.reads.push_front("history", json!({"cursor":null}));
                }
            }
            "worktrees" if self.review.worktrees_open => {
                let Ok(trees) = serde_json::from_value::<Vec<Worktree>>(payload["worktrees"].clone()) else { return false; };
                if self.worktree_source.is_none() || self.worktrees != trees || payload["worktreeMutationsEnabled"] != self.worktree_writes {
                    self.refresh.read_worktrees();
                }
            }
            _ => {}
        }
        true
    }

    pub(super) fn receive_changes(&mut self, args: &Value, value: &Value, failed: bool) {
        let view = args["view"].as_str().unwrap_or_default();
        let failed = failed || !self.check_changes(view, value);
        let notice = if view == "history" { &mut self.history_notice } else { &mut self.notice };
        if failed { notice.get_or_insert(CHECK_FAILED); }
        else if *notice == Some(CHECK_FAILED) { *notice = None; }
    }
}
