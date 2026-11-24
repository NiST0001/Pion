//! Explicit destination admission. UI retirement invalidates publication, but
//! only an actual transport receipt releases a submitted operation.
use super::{App, DraftReceipt, Entity, MainView, Method, OwnerEvent, Window, Workspace, empty_draft};
use crate::{backend_chat::Selection, draft_media::DraftMedia,
    p4_git::GitWorktreeSwitch, p4_sessions::{SessionOpenIntent, SessionOperationReceipt, takeover::SessionTakeover}};
use pion_native_dev::{agent_wire::Response, business_wire::BusinessScope, conversation_state::ConversationTarget, draft_persistence::new_local_id};
use serde_json::json;

const SAFE: u64 = 9_007_199_254_740_991;
const BLOCKED: &str = "请先结束输入法组合及草稿操作，并保持当前输入框为空。";
const FAILED: &str = "目标选择未获确认；当前会话和草稿已保留。";
const ACK_FAILED: &str = "已打开新会话并保留草稿；服务未确认应用回执。";

#[derive(Default)]
pub(crate) struct WorkbenchNavigation {
    git: Option<(u64, Guard)>,
    flight: Option<Flight>,
    committed: bool,
}

impl WorkbenchNavigation {
    fn finish_commit(&mut self, result: Result<(), &'static str>) -> Result<(), &'static str> {
        result?;
        self.committed = true;
        Ok(())
    }

    fn take_committed(&mut self) -> bool { std::mem::take(&mut self.committed) }
}

struct Guard { source: Selection, draft: DraftReceipt, generation: u64 }
impl Guard {
    fn matches(&self, current: Option<&DraftReceipt>, generation: u64) -> bool {
        self.generation == generation && current == Some(&self.draft)
    }
}

struct Flight {
    epoch: u64,
    ticket: u64,
    method: Method,
    operation: Operation,
    retired: bool,
}
enum Operation {
    Take { guard: Guard, next: Selection, take: SessionTakeover, event: SessionOperationReceipt },
    Switch { guard: Guard, next: Selection },
    Ack { next: Selection },
}

impl Flight {
    fn owns(&self, response: &Response) -> bool {
        response.connection_epoch == self.epoch && response.ticket == self.ticket && response.method == self.method
    }
}

fn selected(response: &Response, next: &Selection) -> bool {
    response.result.as_ref().is_ok_and(|value| value["phase"] == "accepted" && value["target"] == next.target.wire(next.revision))
}

impl Workspace {
    pub(crate) fn workbench_destination_pending(&self) -> bool {
        self.workbench_navigation.flight.is_some() || self.project_picker.selecting()
    }

    pub(crate) fn take_workbench_destination_committed(&mut self) -> bool {
        self.workbench_navigation.take_committed()
    }

    pub(super) fn workbench_notice(&mut self, notice: &'static str) { self.notice = Some(notice); self.dirty = true; }

    pub(super) fn workbench_ticket(&self) -> Option<u64> {
        let tickets = self.chat.tickets();
        let ticket = tickets.get().checked_add(1).filter(|n| *n <= SAFE)?;
        tickets.set(ticket);
        Some(ticket)
    }

    pub(super) fn workbench_draft(&self, source: &Selection, revision: u64, exposed: bool,
        content: &Entity<MainView>, window: &mut Window, cx: &mut App) -> Option<DraftReceipt> {
        if !exposed || !window.is_visible() || !window.is_window_active() || cx.has_active_drag()
            || !self.active || !self.chat.workbench_source(source, revision)
            || self.pending_jump.is_some() || self.drafts.is_pending() || self.drafts.transaction_pending()
            || !self.drafts.editor_ready(source) || self.commands.pending() || self.models.pending()
            || self.media_active(cx) || self.reference_preparing() || self.removed.is_some()
            || self.panel.read(cx).resolution_pending() { return None; }
        content.update(cx, |view, cx| {
            if view.navigation_blocked(window, cx, false) { return None; }
            view.completed_backend_draft_receipt(&source.route, window, cx).filter(empty_draft)
        })
    }

    fn workbench_guard(&self, scope: &BusinessScope, generation: u64, exposed: bool,
        content: &Entity<MainView>, window: &mut Window, cx: &mut App) -> Option<Guard> {
        let source = self.chat.selection()?;
        if !scope.active || scope.epoch != self.chat.epoch() || scope.selection != source.revision
            || scope.target.as_ref() != Some(&source.target) { return None; }
        let draft = self.workbench_draft(source, source.revision, exposed, content, window, cx)?;
        Some(Guard { source: source.clone(), draft, generation })
    }

    /// Ordinary archive navigation must use the exact discovered identity and
    /// the canonical select/history/trust path. It does not spend an effect.
    pub(crate) fn open_workbench_archive(&mut self, event: &SessionOpenIntent, scope: &BusinessScope,
        exposed: bool, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        let current = self.chat.selection();
        if &event.scope != scope || !scope.active || !exposed || !window.is_visible() || !window.is_window_active()
            || cx.has_active_drag() || !self.chat.draft_selection_ready() || scope.epoch != self.chat.epoch()
            || current.is_none_or(|s| s.revision != scope.selection || Some(&s.target) != scope.target.as_ref())
            || content.update(cx, |view, cx| view.navigation_blocked(window, cx, false)) { return; }
        if let Some(route) = self.chat.discovered_workbench_route(&event.target).map(str::to_owned) {
            self.select(Some(&route), cx);
        } else { self.workbench_notice("未找到该归档会话的确切身份；请刷新会话列表。"); }
    }

    /// Call only on the pane's explicit result Open. False proves no take
    /// submission and lets the original pane re-arm the exact result.
    pub(crate) fn open_workbench_effect(&mut self, event: &SessionOperationReceipt, scope: &BusinessScope,
        generation: u64, exposed: bool, content: &Entity<MainView>, window: &mut Window, cx: &mut App) -> bool {
        if !event.is_open_result() { return false; }
        let admitted = (|| {
            if self.workbench_navigation.flight.is_some() { return None; }
            let guard = self.workbench_guard(scope, generation, exposed, content, window, cx)?;
            let target = event.created_target()?;
            let route = self.chat.workbench_session_route(&target)?;
            if content.read(cx).backend_draft_receipt(&route, cx).is_some() { return None; }
            let ticket = self.workbench_ticket()?;
            let take = SessionTakeover::capture(event, scope, guard.draft.clone(), scope.epoch, generation, ticket)?;
            let next = Selection { route, target, revision: take.selection_revision() };
            if !self.drafts.can_stage_destination(&next)
                || !self.chat.reserve_workbench_selection(&guard.source, next.revision) { return None; }
            let method = Method::BusinessRequest;
            if self.owner.borrow_mut().request(method, take.take_params(), ticket).is_err() {
                self.chat.cancel_workbench_reservation(&guard.source, next.revision);
                return None;
            }
            self.workbench_navigation.flight = Some(Flight { epoch: scope.epoch, ticket, method,
                operation: Operation::Take { guard, next, take, event: event.clone() }, retired: false });
            self.dirty = true;
            Some(())
        })().is_some();
        if !admitted { self.workbench_notice(BLOCKED); }
        admitted
    }

    /// Capture at the explicit Git confirm; the pane then re-reads its exact Git
    /// registration before giving Root a one-shot destination path.
    pub(crate) fn workbench_git_switch(&mut self, event: &GitWorktreeSwitch, confirmed_cwd: Option<String>,
        scope: &BusinessScope, generation: u64, exposed: bool, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        if !event.confirmed {
            self.workbench_navigation.git = self.workbench_guard(scope, generation, exposed, content, window, cx)
                .filter(|_| self.workbench_navigation.flight.is_none()).map(|guard| (event.ticket(), guard));
            if self.workbench_navigation.git.is_none() { self.workbench_notice(BLOCKED); }
            return;
        }
        if self.workbench_navigation.git.as_ref().map(|(ticket, _)| *ticket) != Some(event.ticket()) { return; }
        let (_, guard) = self.workbench_navigation.git.take().unwrap();
        let admitted = (|| {
            let cwd = confirmed_cwd?;
            if cwd == self.chat.cwd() || self.workbench_navigation.flight.is_some() { return None; }
            let current = self.workbench_guard(scope, generation, exposed, content, window, cx)?;
            if guard.source != current.source || !guard.matches(Some(&current.draft), generation) { return None; }
            let target = ConversationTarget::new_session(cwd);
            if !target.valid() || !std::path::Path::new(&target.cwd).is_absolute() { return None; }
            let route = format!("local-draft:{}", new_local_id()?);
            let next = Selection { target, route, revision: guard.source.revision.checked_add(1)? };
            let ticket = self.workbench_ticket()?;
            if !self.chat.reserve_workbench_selection(&guard.source, next.revision) { return None; }
            let method = Method::ConversationSelect;
            if self.owner.borrow_mut().request(method, json!({"target":next.target.wire(next.revision),"viewEpoch":scope.epoch}), ticket).is_err() {
                self.chat.cancel_workbench_reservation(&guard.source, next.revision);
                return None;
            }
            self.workbench_navigation.flight = Some(Flight { epoch: scope.epoch, ticket, method,
                operation: Operation::Switch { guard, next }, retired: false });
            self.dirty = true;
            Some(())
        })().is_some();
        if !admitted { self.workbench_notice("工作树切换未提交；请核对路径和当前输入后重新确认。"); }
    }

    /// Call on every Root paint/poll and before processing an owner event.
    /// Latch retirement instead of allowing a later visible/empty ABA to revive it.
    pub(crate) fn recheck_workbench_navigation(&mut self, generation: u64, exposed: bool,
        content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        let flight_current = self.workbench_navigation.flight.as_ref().is_none_or(|f| match &f.operation {
            Operation::Take { guard, next, .. } | Operation::Switch { guard, next } => {
                let current = self.workbench_draft(&guard.source, next.revision, exposed, content, window, cx);
                guard.matches(current.as_ref(), generation)
            }
            Operation::Ack { .. } => true,
        });
        if !flight_current && let Some(f) = &mut self.workbench_navigation.flight { f.retired = true; }
        let git_current = self.workbench_navigation.git.as_ref().is_none_or(|(_, guard)| {
            let current = self.workbench_draft(&guard.source, guard.source.revision, exposed, content, window, cx);
            guard.matches(current.as_ref(), generation)
        });
        if !git_current { self.workbench_navigation.git = None; }
    }

    pub(crate) fn retire_workbench_navigation(&mut self) {
        self.workbench_navigation.git = None;
        if let Some(f) = &mut self.workbench_navigation.flight { f.retired = true; }
    }

    /// Forward before BackendChat consumes OwnerEvent. A return value is only
    /// positive non-submission and may re-arm the originating Sessions Open.
    pub(crate) fn workbench_navigation_event(&mut self, event: &OwnerEvent, generation: u64, exposed: bool,
        content: &Entity<MainView>, window: &mut Window, cx: &mut App) -> Option<SessionOperationReceipt> {
        self.recheck_workbench_navigation(generation, exposed, content, window, cx);
        if matches!(event, OwnerEvent::Closed { epoch } if *epoch == self.chat.epoch()) {
            self.workbench_navigation = WorkbenchNavigation::default();
            return None;
        }
        let flight = self.workbench_navigation.flight.as_ref()?;
        let response = match event {
            OwnerEvent::Response(response) if flight.owns(response) => Some(response),
            OwnerEvent::Rejected { ticket } if *ticket == flight.ticket => None,
            _ => return None,
        };
        let Flight { epoch, operation, retired, .. } = self.workbench_navigation.flight.take().unwrap();
        match operation {
            Operation::Take { guard, next, take, event } => {
                if response.is_none() {
                    self.chat.cancel_workbench_reservation(&guard.source, next.revision);
                    if !retired { self.workbench_notice(BLOCKED); return Some(event); }
                } else {
                    let applied = (|| {
                        if retired || !self.drafts.can_stage_destination(&next)
                            || self.chat.workbench_session_route(&next.target).as_deref() != Some(&next.route) { return None; }
                        let payload = take.taken(response?)?;
                        let text = payload["text"].as_str().filter(|s| !s.contains('\0') && s.encode_utf16().count() <= 12_000)?;
                        let media = DraftMedia::parse(&payload["attachments"], &json!([]))?;
                        let ack_ticket = self.workbench_ticket()?;
                        let current = self.workbench_draft(&guard.source, next.revision, exposed, content, window, cx);
                        if !take.matches_draft(current.as_ref(), epoch, generation) { return None; }
                        let applied = content.update(cx, |view, cx| view.stage_backend_session_effect(
                            &guard.source.route, &guard.draft, &next.route, text, &media, window, cx))?;
                        let params = take.ack_params(&next.target, applied.revision, ack_ticket)?;
                        self.finish_workbench_selection(&guard.source, next.clone(), cx).ok()?;
                        let method = Method::BusinessRequest;
                        if self.drafts.stage_destination(&next, applied, &params)
                            && self.owner.borrow_mut().request(method, params, ack_ticket).is_ok() {
                            self.workbench_navigation.flight = Some(Flight { epoch, method, ticket: ack_ticket,
                                operation: Operation::Ack { next: next.clone() }, retired: false });
                        } else {
                            self.drafts.finish_destination_ack(&next, None);
                            self.workbench_notice(ACK_FAILED);
                        }
                        Some(())
                    })().is_some();
                    if !applied { self.workbench_recover(&guard, next.revision, retired, cx); }
                }
            }
            Operation::Switch { guard, next } => {
                if response.is_none() {
                    self.chat.cancel_workbench_reservation(&guard.source, next.revision);
                    if !retired { self.workbench_notice(FAILED); }
                } else if retired || !response.is_some_and(|r| selected(r, &next))
                    || self.finish_workbench_selection(&guard.source, next.clone(), cx).is_err() {
                    self.workbench_recover(&guard, next.revision, retired, cx);
                }
            }
            Operation::Ack { next } => {
                // Commit closes the workbench itself. The ACK belongs to the
                // committed chat selection, independent of pane retirement.
                let current = self.chat.selection() == Some(&next) && self.chat.selection_revision() == next.revision;
                if !self.drafts.finish_destination_ack(&next, response.filter(|_| current)) && current {
                    self.workbench_notice(ACK_FAILED);
                }
            }
        }
        self.dirty = true;
        None
    }

    fn workbench_recover(&mut self, guard: &Guard, reserved: u64, retired: bool, cx: &mut App) {
        self.chat.recover_workbench_selection(&guard.source, reserved);
        self.update_panel(cx);
        if !retired { self.workbench_notice(FAILED); }
    }

    pub(super) fn finish_workbench_selection(&mut self, source: &Selection, next: Selection, cx: &mut App) -> Result<(), &'static str> {
        let switched = source.target.cwd != next.target.cwd;
        self.workbench_navigation.finish_commit(self.chat.commit_workbench_selection(source, next))?;
        self.retire_inline_references(cx);
        self.retire_queue_actions();
        self.retire_close_offer();
        self.reading.retire(&mut self.chat);
        self.reset_history_navigation();
        self.placement = None;
        self.media.retire();
        self.removed = None;
        self.retire_command_display();
        self.retire_model_display();
        self.notice = None;
        if switched {
            self.rows.clear();
            self.recovered_drafts = Some(self.chat.workbench_local_drafts().map(str::to_owned).collect());
        }
        self.update_panel(cx);
        self.dirty = true;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::workbench_host::display_scope;

    #[test]
    fn reserved_destination_preserves_captured_source_and_only_commit_closes() {
        let guard = Guard {
            source: Selection { route: "source".into(), revision: 4, target: ConversationTarget {
                cwd: "/source".into(), session_path: Some("/source.jsonl".into()), session_id: Some("a".into()),
            } },
            draft: DraftReceipt { revision: 2, text: String::new(), attachment_ids: vec![], reference_ids: vec![] },
            generation: 7,
        };
        let source = &guard.source;
        let reserved = source.revision + 1;
        let scope = display_scope(Some(source), 1, source.revision, true);
        // Syncing an unchanged scope leaves the captured navigation generation intact.
        assert_eq!(display_scope(Some(source), 1, reserved, true), scope);
        assert!(guard.matches(Some(&guard.draft), guard.generation));
        assert!(!guard.matches(Some(&guard.draft), guard.generation + 1));
        assert!(!guard.matches(None, guard.generation));

        let mut navigation = WorkbenchNavigation::default();
        assert!(!navigation.take_committed());
        assert!(navigation.finish_commit(Err("destination selection retired")).is_err());
        let recovered = Selection { revision: reserved + 1, ..source.clone() };
        let recovered_scope = display_scope(Some(&recovered), 1, recovered.revision, true);
        assert_eq!(recovered_scope.0, scope.0); // exact target
        assert_ne!(recovered_scope.2, scope.2); // selection revision
        assert!(!navigation.take_committed());

        navigation.finish_commit(Ok(())).unwrap();
        assert!(navigation.take_committed());
        assert!(!navigation.take_committed());
    }
}

