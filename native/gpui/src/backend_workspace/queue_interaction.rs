//! Queue drawer pages and single-use actions on the original backend queue receipts.
use super::Workspace;
use crate::{
    backend_chat::QueueEditRecovery,
    backend_interactions::{QueueDetail, QueueOperation, WorkspaceAction, WorkspaceRequest, queue_status},
    composer_view::MainView,
};
use gpui::{App, Entity, Window};
use pion_native_dev::conversation_state::DraftReceipt;

const QUEUE_PAGE_SIZE: usize = 5;

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) struct QueuePageScope { selection: u64, page: usize, input_generation: u64 }

pub(super) struct QueueEditCapture {
    pub(super) ticket: u64,
    pub(super) scope: QueuePageScope,
    pub(super) draft: DraftReceipt,
}

struct QueueRowAction<T> { index: usize, operation: QueueOperation, token: u64, target: T }

pub(super) struct QueueActions<T> {
    pub(super) scope: Option<QueuePageScope>,
    last_token: u64,
    rows: Vec<QueueRowAction<T>>,
    edit_draft: Option<DraftReceipt>,
    recovery: Option<(QueueEditRecovery, u64)>,
}

impl<T: Eq> QueueActions<T> {
    fn set_scope(&mut self, scope: Option<QueuePageScope>) -> bool {
        if self.scope == scope { return false; }
        self.scope = scope;
        self.rows.clear();
        self.edit_draft = None;
        self.recovery = None;
        true
    }

    pub(super) fn set_edit_draft(&mut self, draft: Option<DraftReceipt>) -> bool {
        if self.edit_draft == draft { return false; }
        self.edit_draft = draft;
        self.recovery = None;
        self.rows.retain(|row| row.operation != QueueOperation::Edit);
        true
    }

    fn token(&mut self) -> Option<u64> {
        self.last_token = self.last_token.checked_add(1)?;
        Some(self.last_token)
    }

    fn retain_current(&mut self, send_allowed: bool, mut target_at: impl FnMut(usize) -> Option<T>) {
        let edit_allowed = self.edit_draft.is_some();
        let mut current = |row: &QueueRowAction<T>| {
            (match row.operation { QueueOperation::Remove => true, QueueOperation::Send => send_allowed, QueueOperation::Edit => edit_allowed })
                && target_at(row.index).as_ref() == Some(&row.target)
        };
        self.rows.retain(&mut current);
    }

    fn project_row(&mut self, operation: QueueOperation, index: usize, target: T) -> Option<u64> {
        if let Some(row) = self.rows.iter().find(|row| row.operation == operation && row.index == index && row.target == target) {
            return Some(row.token);
        }
        let token = self.token()?;
        self.rows.push(QueueRowAction { index, operation, token, target });
        Some(token)
    }

    fn take_row(&mut self, operation: QueueOperation, token: u64) -> Option<QueueRowAction<T>> {
        let index = self.rows.iter().position(|row| (row.operation, row.token) == (operation, token))?;
        let row = self.rows.swap_remove(index);
        self.rows.clear();
        Some(row)
    }
}

impl<T> Default for QueueActions<T> {
    fn default() -> Self {
        Self { scope: None, last_token: 0, rows: Vec::new(), edit_draft: None, recovery: None }
    }
}

#[cfg(test)]
mod queue_action_tests {
    use super::*;
    use QueueOperation::{Remove, Send};

    #[test]
    fn queue_rows_execute_once_with_exact_operation_and_absolute_row() {
        let mut actions = QueueActions::default();
        for operation in [Send, Remove, QueueOperation::Edit] {
            let a = actions.project_row(operation, 5, "run-a").unwrap();
            let b = actions.project_row(operation, 6, "run-b").unwrap();
            let other = if operation == Remove { Send } else { Remove };
            let alternate = actions.project_row(other, 6, "run-b").unwrap();
            assert_ne!(b, alternate);
            assert!(actions.take_row(other, b).is_none());
            let row = actions.take_row(operation, b).unwrap();
            assert_eq!((row.operation, row.index, row.target), (operation, 6, "run-b"));
            assert!(actions.take_row(operation, b).is_none());
            assert!(actions.take_row(operation, a).is_none());
            assert!(actions.take_row(other, alternate).is_none());
        }
    }

    #[test]
    fn queue_edit_row_retires_on_empty_draft_aba() {
        let mut actions = QueueActions::default();
        let empty = |revision| DraftReceipt { revision, text: String::new(), attachment_ids: vec![], reference_ids: vec![] };
        actions.set_edit_draft(Some(empty(1)));
        let token = actions.project_row(QueueOperation::Edit, 0, "run-a").unwrap();
        actions.set_edit_draft(None);
        actions.set_edit_draft(Some(empty(3)));
        assert!(actions.take_row(QueueOperation::Edit, token).is_none());
        assert_ne!(actions.project_row(QueueOperation::Edit, 0, "run-a"), Some(token));
    }

    #[test]
    fn queue_rows_reject_changed_send_gate_backend_revision_or_run() {
        let mut actions = QueueActions::default();
        let send = actions.project_row(Send, 5, ("backend-a", 1, "run-a")).unwrap();
        actions.retain_current(false, |_| Some(("backend-a", 1, "run-a")));
        assert!(actions.take_row(Send, send).is_none());
        for current in [("backend-b", 1, "run-a"), ("backend-a", 2, "run-a"), ("backend-a", 1, "run-b")] {
            let token = actions.project_row(Remove, 5, ("backend-a", 1, "run-a")).unwrap();
            actions.retain_current(true, |_| Some(current));
            assert!(actions.take_row(Remove, token).is_none());
        }
    }

    #[test]
    fn one_click_queue_rows_reject_stale_selection_including_aba() {
        let scope = QueuePageScope { selection: 7, page: 1, input_generation: 3 };
        let mut actions = QueueActions::default();
        actions.set_scope(Some(scope));
        for retired_scope in [None, Some(QueuePageScope { page: 0, ..scope }),
            Some(QueuePageScope { selection: 8, ..scope }), Some(QueuePageScope { input_generation: 4, ..scope })]
        {
            for operation in [Send, Remove, QueueOperation::Edit] {
                let token = actions.project_row(operation, 5, ("backend-a", 2, "run-a")).unwrap();
                actions.set_scope(retired_scope);
                actions.set_scope(Some(scope));
                assert!(actions.take_row(operation, token).is_none());
                let fresh = actions.project_row(operation, 5, ("backend-a", 2, "run-a")).unwrap();
                assert_ne!(fresh, token);
                assert!(actions.take_row(operation, fresh).is_some());
            }
        }
    }
}

impl Workspace {
    pub(super) fn queue_action(&mut self, request: &WorkspaceRequest, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        if !self.chat.panel_active() || !content.read(cx).queue_drawer_current(window, cx) { return; }
        if let WorkspaceAction::RecoverQueueEdit(token) = request.action {
            self.recover_queue_edit(token, content, window, cx);
            return;
        }
        if request.action.queue_row_token().is_some() {
            self.queue_row_action(request.action, content, window, cx);
            return;
        }
        // The folded or emptied drawer may have retired the rendered page.
        let Some(lines) = self.chat.queue_lines() else { return; };
        let last = lines.len().saturating_sub(1) / QUEUE_PAGE_SIZE;
        self.queue_page = match (request.action, self.queue_page) {
            (WorkspaceAction::QueuePrevious(page), Some(current)) if page <= last && page.checked_add(1) == Some(current) => Some(page),
            (WorkspaceAction::QueueNext(page), Some(current)) if page <= last && current.checked_add(1) == Some(page) => Some(page),
            _ => return,
        };
        self.retire_queue_actions();
        self.dirty = true;
    }

    pub(super) fn retire_queue_actions(&mut self) {
        self.queue_actions.set_scope(None);
        self.queue_edit_capture = None;
        self.queue_error = None;
    }

    pub(super) fn queue_input_unavailable(&self, content: &Entity<MainView>, window: &mut Window, cx: &mut App) -> bool {
        !window.is_visible() || !window.is_window_active() || !content.read(cx).workspace_focus_available()
            || gpui_base::active_focus_trap(window, cx).is_some()
            || content.update(cx, |view, cx| view.navigation_blocked(window, cx, false))
            || self.panel.update(cx, |view, cx| view.question_composing(window, cx))
    }

    pub(super) fn queue_scope(&self, cx: &App) -> Option<QueuePageScope> {
        let page = self.queue_page?;
        let input_generation = self.panel.read(cx).input_generation();
        (self.active && self.chat.panel_active() && !self.queue_input_blocked && input_generation != u64::MAX).then_some(QueuePageScope {
            selection: self.chat.selection_revision(), page, input_generation,
        })
    }

    fn queue_send_allowed(&self) -> bool {
        !self.commands.pending() && self.chat.queue_send_allowed()
    }

    pub(super) fn queue_edit_draft(&self, content: &Entity<MainView>, cx: &App) -> Option<DraftReceipt> {
        let selection = self.media_selection()?;
        if self.media_active(cx) || self.reference_preparing() || self.commands.pending() {
            return None;
        }
        content.read(cx).queue_edit_draft(&selection.route, cx)
    }

    fn capture_queue_edit(&mut self, ticket: u64, scope: QueuePageScope, draft: DraftReceipt, content: &Entity<MainView>, cx: &mut App) {
        self.queue_edit_capture = Some(QueueEditCapture { ticket, scope, draft });
        content.update(cx, |view, cx| view.set_backend_draft_frozen(true, cx));
        self.queue_actions.set_edit_draft(None);
    }

    pub(super) fn restore_queue_edit(&mut self, ticket: u64, draft: &DraftReceipt, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        if self.queue_edit_draft(content, cx).as_ref() != Some(draft) { return; }
        let Some(route) = self.chat.route() else { return; };
        let Some((text, media)) = self.chat.retained_queue_edit(ticket) else { return; };
        if content.update(cx, |view, cx| view.restore_queue_edit(route, draft, text, media, window, cx)) {
            // The ordinary draft cycle observes the new receipt and journals text + media together.
            self.chat.acknowledge_queue_edit(ticket);
        }
    }

    fn project_queue_edit_recovery(&mut self, actions: &mut Vec<(WorkspaceAction, gpui::SharedString)>) {
        let recovery = self.queue_actions.edit_draft.as_ref().and_then(|_| self.chat.queue_edit_recovery());
        if self.queue_actions.recovery.map(|(previous, _)| previous) != recovery {
            self.queue_actions.recovery = recovery.and_then(|action| Some((action, self.queue_actions.token()?)));
        }
        if let Some((action, token)) = self.queue_actions.recovery {
            let label = match action {
                QueueEditRecovery::Retry(_) => "核对原排队消息",
                QueueEditRecovery::Restore(_) => "恢复已取回草稿",
            };
            actions.push((WorkspaceAction::RecoverQueueEdit(token), label.into()));
        }
    }

    fn recover_queue_edit(&mut self, token: u64, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        self.dirty = true;
        let Some(scope) = self.queue_scope(cx) else { return; };
        if self.queue_actions.scope != Some(scope) || self.queue_input_unavailable(content, window, cx) {
            self.retire_queue_actions();
            return;
        }
        let draft = self.queue_edit_draft(content, cx);
        self.queue_actions.set_edit_draft(draft.clone());
        let Some(draft) = draft else { return; };
        let Some((action, _)) = self.queue_actions.recovery.filter(|(a, t)| *t == token && Some(*a) == self.chat.queue_edit_recovery()) else { return; };
        self.queue_actions.recovery = None;
        self.queue_error = None;
        match action {
            QueueEditRecovery::Restore(ticket) => self.restore_queue_edit(ticket, &draft, content, window, cx),
            QueueEditRecovery::Retry(original) => match self.chat.retry_queue_edit(original) {
                Ok(ticket) => self.capture_queue_edit(ticket, scope, draft, content, cx),
                Err(reason) => self.queue_error = Some(reason),
            },
        }
    }

    pub(super) fn recheck_queue_actions(&mut self) {
        if self.queue_actions.scope.is_none() { return; }
        if self.queue_actions.recovery.is_some_and(|(action, _)| Some(action) != self.chat.queue_edit_recovery()) {
            self.queue_actions.recovery = None;
        }
        let pending = self.chat.queue_remove_pending();
        let send_allowed = self.queue_send_allowed();
        if !self.chat.queue_edit_allowed() {
            self.queue_actions.rows.retain(|row| row.operation != QueueOperation::Edit);
        }
        self.queue_actions.retain_current(send_allowed, |index| {
            if pending { None } else { self.chat.queue_remove_target(index) }
        });
    }

    fn queue_row_action(&mut self, action: WorkspaceAction, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        self.dirty = true;
        let scope = self.queue_scope(cx);
        if scope.is_none() || self.queue_actions.scope != scope || self.queue_input_unavailable(content, window, cx) {
            self.retire_queue_actions();
            return;
        }
        let draft = self.queue_edit_draft(content, cx);
        self.queue_actions.set_edit_draft(draft.clone());
        self.recheck_queue_actions();
        match action {
            WorkspaceAction::QueueRow(operation, token) => {
                // Spend the exact rendered operation once after rechecking its captured source.
                let Some(row) = self.queue_actions.take_row(operation, token) else { return; };
                self.queue_error = match row.operation {
                    QueueOperation::Remove => self.chat.remove_queued(&row.target),
                    QueueOperation::Send => self.chat.send_queued(&row.target),
                    QueueOperation::Edit => {
                        let (Some(scope), Some(draft)) = (scope, draft) else { return; };
                        match self.chat.edit_queued(&row.target) {
                            Ok(ticket) => { self.capture_queue_edit(ticket, scope, draft, content, cx); Ok(ticket) }
                            Err(reason) => Err(reason),
                        }
                    }
                }.err();
            }
            _ => {}
        }
    }

    pub(super) fn project_queue(&mut self, actions: &mut Vec<(WorkspaceAction, gpui::SharedString)>, allow_rows: bool, content: &Entity<MainView>, cx: &App) -> Option<QueueDetail> {
        // Only consume the current in-memory receipt; opening and paging never read runtime state.
        let lines = self.chat.queue_lines();
        let count = lines.as_ref().map(Vec::len);
        let page = self.queue_page.get_or_insert(0);
        let total = count.unwrap_or(0);
        *page = (*page).min(total.saturating_sub(1) / QUEUE_PAGE_SIZE);
        let start = *page * QUEUE_PAGE_SIZE;
        let end = (start + QUEUE_PAGE_SIZE).min(total);
        if *page > 0 { actions.push((WorkspaceAction::QueuePrevious(*page - 1), "上一页".into())); }
        if end < total { actions.push((WorkspaceAction::QueueNext(*page + 1), "下一页".into())); }
        let scope = if allow_rows { self.queue_scope(cx) } else { None };
        if self.queue_actions.set_scope(scope) { self.queue_error = None; }
        let draft = scope.and_then(|_| self.queue_edit_draft(content, cx));
        self.queue_actions.set_edit_draft(draft);
        self.project_queue_edit_recovery(actions);
        let pending = self.chat.queue_remove_pending();
        let send_allowed = self.queue_send_allowed();
        let edit_allowed = self.queue_actions.edit_draft.is_some() && self.chat.queue_edit_allowed();
        let chat = &self.chat;
        let target_at = |index| {
            if scope.is_some() && !pending && (start..end).contains(&index) { chat.queue_remove_target(index) } else { None }
        };
        self.queue_actions.retain_current(send_allowed, target_at);
        let rows = lines.into_iter().flatten().enumerate().skip(start).take(end - start).map(|(index, line)| {
            let mut tokens = Vec::new();
            if let Some(target) = target_at(index) {
                if send_allowed && let Some(token) = self.queue_actions.project_row(QueueOperation::Send, index, target.clone()) {
                    actions.push((WorkspaceAction::QueueRow(QueueOperation::Send, token), "发送此条".into()));
                    tokens.push(token);
                }
                if edit_allowed && let Some(token) = self.queue_actions.project_row(QueueOperation::Edit, index, target.clone()) {
                    actions.push((WorkspaceAction::QueueRow(QueueOperation::Edit, token), "取回编辑".into()));
                    tokens.push(token);
                }
                if let Some(token) = self.queue_actions.project_row(QueueOperation::Remove, index, target) {
                    actions.push((WorkspaceAction::QueueRow(QueueOperation::Remove, token), format!("移除第 {} 条", index + 1).into()));
                    tokens.push(token);
                }
            }
            (line.into(), tokens)
        }).collect();
        let label = (total > QUEUE_PAGE_SIZE).then(|| format!("{}–{} / {total}", start + 1, end).into());
        let notice = self.queue_error.or_else(|| self.chat.queue_edit_notice()).or_else(|| self.chat.queue_remove_notice());
        let status = queue_status(count);
        if status.is_none() && notice.is_none() && self.queue_actions.recovery.is_none() { return None; }
        Some(QueueDetail { status, label, start, notice, rows })
    }
}
