//! Explicit destination admission. UI retirement invalidates publication, but
//! only an actual transport receipt releases a submitted operation.
use super::{App, DraftReceipt, Entity, MainView, Method, OwnerEvent, Window, Workspace, empty_draft};
use crate::{backend_chat::Selection, draft_media::DraftMedia,
    p4_git::GitWorktreeSwitch, p4_sessions::{SessionOpenIntent, SessionOperationReceipt, takeover::SessionTakeover}};
use pion_native_dev::{agent_wire::Response, business_wire::{BusinessRequest, BusinessScope}, conversation_state::ConversationTarget, draft_persistence::new_local_id};
use serde_json::json;

const SAFE: u64 = 9_007_199_254_740_991;
const BLOCKED: &str = "请先结束输入法组合及草稿操作，并保持当前输入框为空。";
const SWITCH_BLOCKED: &str = "工作树切换未提交；请核对路径、结束输入法组合并等待在途操作后重新确认。原草稿已保留。";
const FAILED: &str = "目标选择未获确认；当前会话和草稿已保留。";
const MOVED: &str = "历史已迁移，请从目标项目打开会话。";
const ACK_FAILED: &str = "已打开新会话并保留草稿；服务未确认应用回执。";

#[derive(Default)]
pub(crate) struct WorkbenchNavigation {
    git: Option<(u64, SwitchGuard)>,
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

struct SwitchGuard { source: Selection, generation: u64 }
impl SwitchGuard {
    fn current(&self, source: Option<&Selection>, generation: u64) -> bool {
        self.generation == generation && source == Some(&self.source)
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
    Migrate { guard: Guard, scope: BusinessScope, request: BusinessRequest },
    Take { guard: Guard, next: Selection, take: SessionTakeover, event: SessionOperationReceipt },
    Switch { guard: SwitchGuard, next: Selection },
    Ack { next: Selection },
}

impl Flight {
    fn follows_chat(&self) -> bool {
        match &self.operation {
            Operation::Migrate { .. } => true,
            Operation::Take { event, .. } => matches!(event.payload["operation"].as_str(), Some("migrate" | "delete")),
            _ => false,
        }
    }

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

    fn workbench_navigation_ready(&self, source: &Selection, revision: u64, exposed: bool,
        window: &mut Window, cx: &App) -> bool {
        exposed && window.is_visible() && window.is_window_active() && !cx.has_active_drag()
            && self.active && self.chat.workbench_source(source, revision)
    }

    fn workbench_draft(&self, source: &Selection, revision: u64, exposed: bool,
        content: &Entity<MainView>, window: &mut Window, cx: &mut App) -> Option<DraftReceipt> {
        if !self.workbench_navigation_ready(source, revision, exposed, window, cx) { return None; }
        self.handoff_draft(source, content, window, cx)
    }

    fn handoff_draft(&self, source: &Selection, content: &Entity<MainView>, window: &mut Window, cx: &mut App) -> Option<DraftReceipt> {
        if !self.drafts.editor_ready(source) { return None; }
        content.update(cx, |view, cx| {
            if view.navigation_blocked(window, cx, false) { return None; }
            view.completed_backend_draft_receipt(&source.route, window, cx).filter(empty_draft)
        })
    }

    pub(super) fn workbench_scope_source(&self, scope: &BusinessScope) -> Option<&Selection> {
        self.chat.selection().filter(|source| scope.active && scope.epoch == self.chat.epoch()
            && scope.selection == source.revision && scope.target.as_ref() == Some(&source.target))
    }

    fn workbench_guard(&self, scope: &BusinessScope, generation: u64, exposed: bool,
        content: &Entity<MainView>, window: &mut Window, cx: &mut App) -> Option<Guard> {
        let source = self.workbench_scope_source(scope)?;
        let draft = self.workbench_draft(source, source.revision, exposed, content, window, cx)?;
        Some(Guard { source: source.clone(), draft, generation })
    }

    // Route binding parks the existing editor and its media. Pure navigation
    // does not capture a draft receipt or depend on its journal registration.
    pub(super) fn workbench_switch_ready(&self, source: &Selection, revision: u64, exposed: bool,
        content: &Entity<MainView>, window: &mut Window, cx: &mut App) -> bool {
        self.workbench_navigation_ready(source, revision, exposed, window, cx)
            && !content.update(cx, |view, cx| view.navigation_blocked(window, cx, false))
    }

    /// Ordinary archive navigation must use the exact discovered identity and
    /// the canonical select/history/trust path. It does not spend an effect.
    pub(crate) fn open_workbench_archive(&mut self, event: &SessionOpenIntent, scope: &BusinessScope,
        exposed: bool, content: &Entity<MainView>, window: &mut Window, cx: &mut App) -> bool {
        let current = self.chat.selection();
        if &event.scope != scope || !scope.active || !exposed || !window.is_visible() || !window.is_window_active()
            || cx.has_active_drag() || !self.chat.draft_selection_ready() || scope.epoch != self.chat.epoch()
            || current.is_none_or(|s| s.revision != scope.selection || Some(&s.target) != scope.target.as_ref())
            || content.update(cx, |view, cx| view.navigation_blocked(window, cx, false)) { return false; }
        if let Some(route) = self.chat.discovered_workbench_route(&event.target).map(str::to_owned) {
            self.retire_session_menu();
            self.select_intent(Some(&route), false, true, cx)
        } else { self.workbench_notice("未找到该归档会话的确切身份；请刷新会话列表。"); false }
    }

    /// Confirm in the project picker. Capture the empty editor *before* moving
    /// the file, so its original receipt also covers the ensuing takeover.
    pub(crate) fn migrate_session(&mut self, cwd: &str, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        let Some(scope) = self.project_picker.migration().cloned() else { return; };
        if self.workbench_destination_pending() || self.project_picker.pending() || !self.project_has(cwd) { return; }
        // The project modal owns the click, independently of workbench visibility.
        let Some(source) = self.workbench_scope_source(&scope)
            .filter(|s| self.chat.workbench_source(s, scope.selection)) else { return; };
        let Some(draft) = self.handoff_draft(source, content, window, cx) else {
            self.project_picker.notice = Some(BLOCKED);
            return;
        };
        let guard = Guard { source: source.clone(), draft, generation: scope.selection };
        let Some(request) = self.session_request(&guard.source, "migrate", json!({
            "selectionEpoch":scope.epoch, "selectionIntent":scope.selection, "confirmed":true, "destinationCwd":cwd
        })) else { return; };
        if self.owner.borrow_mut().request(request.method, request.params.clone(), request.ticket).is_ok() {
            self.workbench_navigation.flight = Some(Flight { epoch: scope.epoch, ticket: request.ticket, method: request.method,
                operation: Operation::Migrate { guard, scope, request }, retired: false });
            self.project_picker.notice = None;
        } else {
            self.project_picker.notice = Some("迁移请求未提交，请重试。");
        }
        self.dirty = true;
    }

    /// Take the host's empty draft before refreshing the directory, otherwise
    /// the first remaining row takes focus after the confirmed deletion.
    pub(super) fn take_after_delete(&mut self, reply: &serde_json::Value, content: &Entity<MainView>,
        window: &mut Window, cx: &mut App) -> bool {
        let scope = self.workbench_scope(true);
        let Some(source) = self.workbench_scope_source(&scope) else { return false; };
        let payload = &reply["payload"];
        if self.workbench_destination_pending() || payload["operation"] != "delete" || payload["displayCurrent"] != true
            || reply["target"] != source.target.wire(source.revision) { return false; }
        let Some(draft) = self.handoff_draft(source, content, window, cx) else { return false; };
        let guard = Guard { source: source.clone(), draft, generation: scope.selection };
        let event = SessionOperationReceipt { payload: payload.clone(), current: true };
        self.begin_take(&event, &scope, guard, content, cx).is_some()
    }

    /// Copy and fork still wait for the pane's explicit Open action.
    pub(crate) fn open_workbench_effect(&mut self, event: &SessionOperationReceipt, scope: &BusinessScope,
        generation: u64, exposed: bool, content: &Entity<MainView>, window: &mut Window, cx: &mut App) -> bool {
        if !event.is_open_result() { return false; }
        let admitted = (|| {
            if self.workbench_navigation.flight.is_some() { return None; }
            let guard = self.workbench_guard(scope, generation, exposed, content, window, cx)?;
            self.begin_take(event, scope, guard, content, cx)
        })().is_some();
        if !admitted { self.workbench_notice(BLOCKED); }
        admitted
    }

    fn begin_take(&mut self, event: &SessionOperationReceipt, scope: &BusinessScope, guard: Guard,
        content: &Entity<MainView>, cx: &App) -> Option<()> {
        let ticket = self.workbench_ticket()?;
        let take = SessionTakeover::capture(event, scope, guard.draft.clone(), scope.epoch, guard.generation, ticket)?;
        let (target, route) = if event.payload["operation"] == "delete" {
            (ConversationTarget::new_session(guard.source.target.cwd.clone()), format!("local-draft:{}", new_local_id()?))
        } else {
            let target = event.created_target()?;
            let route = self.chat.workbench_session_route(&target)?;
            (target, route)
        };
        if content.read(cx).backend_draft_receipt(&route, cx).is_some() { return None; }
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
    }

    /// Capture at the explicit Git confirm; the pane then re-reads its exact Git
    /// registration before giving Root a one-shot destination path.
    pub(crate) fn workbench_git_switch(&mut self, event: &GitWorktreeSwitch, confirmed_cwd: Option<String>,
        scope: &BusinessScope, generation: u64, exposed: bool, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        if !event.confirmed {
            self.workbench_navigation.git = self.workbench_scope_source(scope)
                .filter(|source| !self.workbench_destination_pending()
                    && self.workbench_switch_ready(source, source.revision, exposed, content, window, cx))
                .map(|source| (event.ticket(), SwitchGuard { source: source.clone(), generation }));
            if self.workbench_navigation.git.is_none() { self.workbench_notice(SWITCH_BLOCKED); }
            return;
        }
        if self.workbench_navigation.git.as_ref().map(|(ticket, _)| *ticket) != Some(event.ticket()) { return; }
        let (_, guard) = self.workbench_navigation.git.take().unwrap();
        let admitted = (|| {
            let cwd = confirmed_cwd?;
            if cwd == self.chat.cwd() || self.workbench_destination_pending()
                || !guard.current(self.workbench_scope_source(scope), generation)
                || !self.workbench_switch_ready(&guard.source, guard.source.revision, exposed, content, window, cx) { return None; }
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
        if !admitted { self.workbench_notice(SWITCH_BLOCKED); }
    }

    /// Call on every Root paint/poll and before processing an owner event.
    /// Latch retirement so a later return to the same view cannot revive it.
    pub(crate) fn recheck_workbench_navigation(&mut self, generation: u64, exposed: bool,
        content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        let flight_current = self.workbench_navigation.flight.as_ref().is_none_or(|f| match &f.operation {
            // Confirmed file removals belong to the chat after its popup closes.
            Operation::Migrate { guard, .. } => self.chat.workbench_source(&guard.source, guard.source.revision)
                && self.handoff_draft(&guard.source, content, window, cx).as_ref() == Some(&guard.draft),
            Operation::Take { guard, next, .. } if f.follows_chat() => self.chat.workbench_source(&guard.source, next.revision)
                && self.handoff_draft(&guard.source, content, window, cx).as_ref() == Some(&guard.draft),
            Operation::Take { guard, next, .. } => {
                let current = self.workbench_draft(&guard.source, next.revision, exposed, content, window, cx);
                guard.matches(current.as_ref(), generation)
            }
            Operation::Switch { guard, next } => guard.current(self.chat.selection(), generation)
                && self.workbench_switch_ready(&guard.source, next.revision, exposed, content, window, cx),
            Operation::Ack { .. } => true,
        });
        if !flight_current && let Some(f) = &mut self.workbench_navigation.flight { f.retired = true; }
        let git_current = self.workbench_navigation.git.as_ref().is_none_or(|(_, guard)| {
            !self.workbench_destination_pending() && guard.current(self.chat.selection(), generation)
                && self.workbench_switch_ready(&guard.source, guard.source.revision, exposed, content, window, cx)
        });
        if !git_current { self.workbench_navigation.git = None; }
    }

    pub(crate) fn retire_workbench_navigation(&mut self) {
        self.workbench_navigation.git = None;
        if let Some(f) = &mut self.workbench_navigation.flight && !f.follows_chat() { f.retired = true; }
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
        let follows_chat = flight.follows_chat();
        let Flight { epoch, operation, retired, .. } = self.workbench_navigation.flight.take().unwrap();
        match operation {
            Operation::Migrate { guard, scope, request } => {
                let outcome = response.and_then(|r| super::workbench_host::session_payload(&request, r))
                    .filter(|p| p["operation"] == "migrate");
                let notice = match outcome {
                    Some(p) if p["phase"] == "accepted" && p["partial"] == true =>
                        Some("会话文件已部分迁移，请核对两边的会话列表。"),
                    Some(p) if p["phase"] == "accepted" => {
                        let current = !retired && p["displayCurrent"] == true
                            && p["effect"]["adoptedTarget"]["cwd"] == request.params["args"]["destinationCwd"];
                        let receipt = SessionOperationReceipt { payload: p.clone(), current };
                        if current && self.begin_take(&receipt, &scope, guard, content, cx).is_some() { None }
                        else { Some(MOVED) }
                    }
                    Some(p) if p["phase"] == "pre-mutation-rejected" => Some("会话暂时无法迁移，请检查会话状态和目标目录。"),
                    _ => Some("迁移结果未确认，请刷新项目核对。"),
                };
                if notice.is_some() { self.refresh_project_catalog(); }
                if let Some(notice) = notice && !retired {
                    self.project_picker.notice = Some(notice);
                    self.workbench_notice(notice);
                }
            }
            Operation::Take { guard, next, take, event } => {
                let deleted = next.target.session_path.is_none();
                let migration = follows_chat && !deleted;
                if response.is_none() {
                    self.chat.cancel_workbench_reservation(&guard.source, next.revision);
                    if deleted {
                        self.chat.refresh_session_files(&guard.source.target.cwd);
                    } else if !retired {
                        if migration {
                            self.refresh_project_catalog();
                            self.project_picker.notice = Some(MOVED);
                            self.workbench_notice(MOVED);
                        } else {
                            self.workbench_notice(BLOCKED);
                            return Some(event);
                        }
                    }
                } else {
                    let applied = (|| {
                        if retired || !self.drafts.can_stage_destination(&next)
                            || !deleted && self.chat.workbench_session_route(&next.target).as_deref() != Some(&next.route) { return None; }
                        let payload = take.taken(response?)?;
                        let text = payload["text"].as_str()?;
                        let media = DraftMedia::parse(&payload["attachments"], &json!([]))?;
                        let ack_ticket = self.workbench_ticket()?;
                        let current = self.handoff_draft(&guard.source, content, window, cx);
                        let navigation = if follows_chat { guard.source.revision } else { generation };
                        if !take.matches_draft(current.as_ref(), epoch, navigation) { return None; }
                        let applied = content.update(cx, |view, cx| view.stage_backend_session_effect(
                            &guard.source.route, &guard.draft, &next.route, text, &media, window, cx))?;
                        let params = take.ack_params(&next.target, applied.revision, ack_ticket)?;
                        self.finish_workbench_selection(&guard.source, next.clone(), cx).ok()?;
                        if deleted {
                            self.chat.prepare_selected_session();
                        } else if migration {
                            if self.drafts.retire_migrated_source(&guard.source) {
                                self.draft_debounce.remove(&guard.source.route);
                                content.update(cx, |view, cx| view.discard_backend_draft_editor(&guard.source.route, window, cx));
                            }
                            if event.payload["warning"].is_string() { self.workbench_notice("迁移已完成，用量采集失败。"); }
                            self.project_picker.committed = self.project_picker.composer.is_some();
                            self.refresh_project_catalog();
                        }
                        let method = Method::BusinessRequest;
                        let restore = follows_chat && empty_draft(&applied);
                        if self.drafts.stage_destination(&next, applied, &params, restore)
                            && self.owner.borrow_mut().request(method, params, ack_ticket).is_ok() {
                            self.workbench_navigation.flight = Some(Flight { epoch, method, ticket: ack_ticket,
                                operation: Operation::Ack { next: next.clone() }, retired: false });
                        } else {
                            self.drafts.finish_destination_ack(&next, None);
                            self.workbench_notice(ACK_FAILED);
                        }
                        Some(())
                    })().is_some();
                    if !applied && deleted {
                        self.chat.refresh_session_files(&guard.source.target.cwd);
                    } else if !applied {
                        self.workbench_recover(&guard.source, next.revision, retired, cx);
                        if migration {
                            self.refresh_project_catalog();
                            if !retired {
                                self.project_picker.notice = Some(MOVED);
                                self.workbench_notice(MOVED);
                            }
                        }
                    }
                }
            }
            Operation::Switch { guard, next } => {
                if response.is_none() {
                    self.chat.cancel_workbench_reservation(&guard.source, next.revision);
                    if !retired { self.workbench_notice(FAILED); }
                } else if retired || !response.is_some_and(|r| selected(r, &next))
                    || self.finish_workbench_selection(&guard.source, next.clone(), cx).is_err() {
                    self.workbench_recover(&guard.source, next.revision, retired, cx);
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

    fn workbench_recover(&mut self, source: &Selection, reserved: u64, retired: bool, cx: &mut App) {
        self.chat.recover_workbench_selection(source, reserved);
        self.update_panel(cx);
        if !retired { self.workbench_notice(FAILED); }
    }

    pub(super) fn finish_workbench_selection(&mut self, source: &Selection, next: Selection, cx: &mut App) -> Result<(), &'static str> {
        let switched = source.target.cwd != next.target.cwd;
        self.workbench_navigation.finish_commit(self.chat.commit_workbench_selection(source, next))?;
        self.retire_selection_display(cx);
        if switched {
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
    fn switch_rechecks_source_without_capturing_the_edit_revision() {
        let source = Selection { route: "source".into(), revision: 4, target: ConversationTarget::new_session("/source".into()) };
        let guard = SwitchGuard { source: source.clone(), generation: 7 };
        let take = Guard { source: source.clone(), generation: 7,
            draft: DraftReceipt { revision: 2, text: String::new(), attachment_ids: vec![], reference_ids: vec![] } };
        let edited = DraftReceipt { revision: 3, text: "parked draft".into(), attachment_ids: vec!["image".into()],
            reference_ids: vec!["reference".into()] };
        assert!(!empty_draft(&edited));
        assert!(!take.matches(Some(&edited), 7));
        assert!(guard.current(Some(&source), 7));
        assert!(!guard.current(None, 7));
        assert!(!guard.current(Some(&source), 8));
        assert!(!guard.current(Some(&Selection { revision: 5, ..source.clone() }), 7));
        assert!(!guard.current(Some(&Selection { target: ConversationTarget::new_session("/other".into()), ..source }), 7));
    }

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

