//! Project metadata has its own lane; cwd adoption parks the editor and shares
//! the workbench's reserved selection and exact-target commit/recovery path.
use super::{App, Entity, MainView, Method, OwnerEvent, Selection, Value, Window, Workspace};
use pion_native_dev::{business_wire::{BusinessRequest, BusinessScope}, conversation_state::ConversationTarget, draft_persistence::new_local_id};
use serde_json::json;
use crate::sidebar::{CreateIntent, CreateKind, ProjectTarget};
use std::{collections::{BTreeMap, BTreeSet}, path::Path};

mod deletion;
use deletion::DeleteReview;

pub(crate) struct ProjectRow { pub cwd: String, pub name: String }

#[derive(Default)]
pub(crate) struct ProjectPicker {
    pub rows: Option<Vec<ProjectRow>>,
    pub composer: Option<BusinessScope>,
    pub notice: Option<&'static str>,
    pub exposed: bool,
    pub committed: bool,
    pub created: Option<CreateIntent>,
    pub action_done: bool,
    pub deletion: Option<DeleteReview>,
    pub(super) reopen: bool,
    pub(super) layout_move: Option<BTreeMap<String, String>>,
    flight: Option<Flight>,
    // Only the tab and its captions travel. Rows, search input and actions belong to the destination.
    pub(super) handoff: Option<(u64, Option<crate::backend_models::ModelSearchKind>, String, String)>,
}

struct Flight { ticket: u64, method: Method, op: Operation }
enum Operation {
    List(u64),
    Destinations(BusinessRequest),
    Mutate(String),
    Remove(String),
    ReviewDeletion,
    Delete,
    Rename { cwd: String, next_cwd: String },
    Select { source: Selection, next: Selection, retired: bool, create: Option<CreateKind> },
}

impl ProjectPicker {
    pub fn pending(&self) -> bool { self.flight.is_some() }
    pub fn migration(&self) -> Option<&BusinessScope> {
        self.composer.as_ref().filter(|scope| scope.target.as_ref().is_some_and(|t| t.session_path.is_some()))
    }
    pub(super) fn selecting(&self) -> bool {
        self.flight.as_ref().is_some_and(|f| matches!(&f.op, Operation::Select { .. } | Operation::Rename { .. } | Operation::Remove(_) | Operation::Delete))
    }
}

fn rows(value: &Value, revision: u64) -> Option<Vec<ProjectRow>> {
    if value["selectionRevision"].as_u64() != Some(revision) { return None; }
    let mut seen = BTreeSet::new();
    value["projects"].as_array()?.iter().map(|row| {
        let cwd = row["cwd"].as_str()?;
        let name = row["name"].as_str()?;
        if !Path::new(cwd).is_absolute() || cwd.contains('\0') || !seen.insert(cwd) { return None; }
        Some(ProjectRow { cwd: cwd.into(), name: name.into() })
    }).collect()
}

impl Workspace {
    pub(crate) fn project_cwd(&self) -> &str { self.chat.cwd() }

    pub(crate) fn project_picker_available(&self) -> bool {
        self.owner.borrow().mode() == super::AgentMode::Interactive
            && self.owner.borrow().state() == super::OwnerState::Ready
    }

    fn project_submit(&mut self, method: Method, params: Value, op: Operation) -> bool {
        if !self.project_picker.pending() && self.project_picker_available() {
            let ticket = match &op {
                Operation::Destinations(request) => Some(request.ticket),
                _ => self.workbench_ticket(),
            };
            if let Some(ticket) = ticket {
                if self.owner.borrow_mut().request(method, params, ticket).is_ok() {
                    self.project_picker.flight = Some(Flight { ticket, method, op });
                    self.project_picker.notice = None;
                    self.dirty = true;
                    return true;
                }
            }
        }
        self.project_picker.notice = Some("项目操作未提交");
        self.dirty = true;
        false
    }

    pub(crate) fn project_reload(&mut self) {
        // Explicit refresh also invalidates the sidebar catalog.
        if self.reload_project_registrations() && self.project_picker.exposed {
            self.refresh_project_catalog();
        }
    }

    fn reload_project_registrations(&mut self) -> bool {
        // Saved conversations use the organizer's project/worktree snapshot directly.
        if let Some(scope) = self.project_picker.migration() {
            let Some(source) = self.workbench_scope_source(scope) else { return false; };
            let Some(request) = self.session_request(source, "snapshot", json!({})) else { return false; };
            return self.project_submit(request.method, request.params.clone(), Operation::Destinations(request));
        }
        // The list is profile-wide; this value only correlates its receipt.
        let revision = self.chat.selection_revision().max(1);
        self.project_submit(Method::ProjectList, json!({"selectionRevision":revision}), Operation::List(revision))
    }

    pub(crate) fn project_mutate(&mut self, add: bool, cwd: String) {
        if !add && !self.project_has(&cwd) { return; }
        self.project_submit(if add { Method::ProjectAdd } else { Method::ProjectRemove }, json!({"cwd":cwd}), Operation::Mutate(cwd));
    }

    fn project_edit_ready(&mut self) -> bool {
        if self.workbench_destination_pending() || self.sidebar_open_needs_handoff() || self.chat.session_selection_pending()
            || self.sidebar_organizer.writing() {
            self.project_picker.notice = Some("请等会话切换或侧栏修改完成后再试。");
            return false;
        }
        true
    }

    pub(crate) fn rename_project(&mut self, target: &ProjectTarget, name: &str, content: &Entity<MainView>,
        window: &mut Window, cx: &mut App) {
        let Some(next_cwd) = target.destination(name) else { return; };
        if !self.project_edit_ready() { return; }
        // Parked editors share the ordinary journal. Reload their text and media under
        // the new keys only after the last edit has reached that same journal.
        if self.drafts.sources().iter().any(|source| {
            Path::new(&source.target.cwd).starts_with(&target.cwd) && !content.update(cx, |view, cx| {
                view.completed_backend_draft_receipt(&source.route, window, cx)
                    .is_some_and(|editor| self.drafts.ready_to_move(source, &editor, self.consumed_drafts.contains(&source.route)))
            })
        }) {
            self.project_picker.notice = Some("请先完成输入并确认相关草稿已保存，再试一次。");
            return;
        }
        self.project_submit(Method::ProjectRename, json!({
            "projectCwd": target.project_cwd, "cwd": target.cwd, "branch": target.branch, "name": name,
        }), Operation::Rename { cwd: target.cwd.clone(), next_cwd });
    }

    fn project_renamed(&mut self, cwd: &str, next_cwd: &str, value: Option<&Value>, content: &Entity<MainView>,
        window: &mut Window, cx: &mut App) {
        let Some(reply) = value.filter(|v| v["saved"] == true && v["cwd"] == cwd && v["nextCwd"] == next_cwd) else {
            let reason = value.and_then(|v| v["reason"].as_str());
            // A compensated organizer write restores the rows at a new revision.
            if matches!(reason, Some("data" | "partial")) { self.sidebar_organizer.reload(); }
            self.project_picker.notice = Some(match reason {
                Some("exists") => "目标目录或会话已存在，请换一个名称。",
                Some("target") => "项目或分支已变化，请刷新后重试。",
                Some("git") => "Git 改名失败，请检查分支名、同名分支及工作树状态。",
                Some("data") => "关联数据迁移失败，已撤回本次改名。",
                Some("partial") => "改名只完成了一部分，请核对实际目录、Git 和会话数据。",
                Some("busy") => "请检查项目信任和写入权限，结束相关任务或终端后重试。",
                _ => "改名结果未确认，请刷新并核对目录。",
            });
            self.refresh_project_catalog();
            return;
        };
        let pairs = |key: &str| -> BTreeMap<String, String> {
            reply[key].as_array().into_iter().flatten().filter_map(|p|
                Some((p[0].as_str()?.to_owned(), p[1].as_str()?.to_owned()))).collect()
        };
        let moved = pairs("directories");
        let sessions = pairs("sessions");
        let retired: BTreeSet<_> = self.drafts.sources().into_iter().filter(|s|
            moved.contains_key(&s.target.cwd) && self.drafts.retire_migrated_source(s)).map(|s| s.route).collect();
        for route in &retired { self.draft_debounce.remove(route); }
        content.update(cx, |view, cx| view.retire_moved_editors(&retired, window, cx));
        if self.chat.apply_project_rename(cwd, &moved, &sessions) {
            self.retire_selection_display(cx);
            self.recovered_drafts = Some(self.chat.workbench_local_drafts().map(str::to_owned).collect());
            self.update_panel(cx);
        }
        if !moved.is_empty() {
            self.sidebar_organizer.reload();
            self.project_picker.layout_move = Some(moved);
        }
        self.project_picker.rows = None;
        self.project_picker.action_done = true;
        self.refresh_project_catalog();
    }

    pub(super) fn project_has(&self, cwd: &str) -> bool {
        self.project_picker.rows.as_ref().is_some_and(|rows| rows.iter().any(|row| row.cwd == cwd))
    }

    pub(crate) fn project_select(&mut self, cwd: String, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        if self.project_picker.pending() || !self.project_has(&cwd) || cwd == self.chat.cwd() { return; }
        self.switch_project(cwd, None, content, window, cx);
    }

    pub(crate) fn switch_project(&mut self, cwd: String, create: Option<CreateKind>, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        let admitted = (|| {
            if self.workbench_destination_pending() { return None; }
            let source = self.chat.selection()?.clone();
            if !self.workbench_switch_ready(&source, source.revision, create.is_some() || self.project_picker.exposed, content, window, cx) { return None; }
            let revision = source.revision.checked_add(1)?;
            let next = Selection { target: ConversationTarget::new_session(cwd), route: format!("local-draft:{}", new_local_id()?), revision };
            if !next.target.valid() || !self.chat.reserve_workbench_selection(&source, revision) { return None; }
            let method = if create.is_some() { Method::ConversationSelect } else { Method::ProjectSelect };
            if !self.project_submit(method, json!({"target":next.target.wire(revision),"viewEpoch":self.chat.epoch()}),
                Operation::Select { source: source.clone(), next, retired: false, create }) {
                self.chat.cancel_workbench_reservation(&source, revision);
                return None;
            }
            Some(())
        })().is_some();
        if !admitted { self.project_picker.notice = Some("项目切换未提交；请结束输入法组合或等待在途操作后重试。原草稿已保留。"); }
        if !admitted && create.is_some() { self.notice = self.project_picker.notice; }
        self.dirty = true;
    }

    pub(super) fn adopt_project_selection(&mut self, source: &Selection, next: Selection, create: Option<CreateKind>,
        cx: &mut App) -> Result<(), &'static str> {
        let captions = self.status_captions(source);
        let tab = self.models.search().map(|s| s.kind);
        let revision = next.revision;
        self.finish_workbench_selection(source, next, cx)?;
        // The project Select already registered the UUID. Prepare it without
        // a second Select; folder and branch actions only need the workspace.
        if matches!(create, None | Some(CreateKind::Session)) {
            self.chat.prepare_selected_session();
        }
        if let Some(kind) = create {
            self.project_picker.created = Some(CreateIntent { cwd: self.chat.cwd().to_owned(), kind });
        } else {
            self.project_picker.committed = true;
            self.project_picker.handoff = Some((revision, tab, captions.0, captions.1));
        }
        self.refresh_project_catalog();
        Ok(())
    }

    pub(super) fn project_picker_tick(&mut self, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        let Some(Flight { op: Operation::Select { source, next, retired: false, create }, .. }) = &self.project_picker.flight else { return; };
        // Lost admission retires publication; the submitted flight still owns its receipt.
        if !self.workbench_switch_ready(source, next.revision, create.is_some() || self.project_picker.exposed, content, window, cx)
            && let Some(Flight { op: Operation::Select { retired, .. }, .. }) = &mut self.project_picker.flight
        {
            *retired = true;
        }
    }

    pub(super) fn project_picker_event(&mut self, event: &OwnerEvent, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        if matches!(event, OwnerEvent::Closed { epoch } if *epoch == self.chat.epoch()) {
            self.project_picker.flight = None;
            self.project_picker.notice = Some("项目连接已关闭");
            self.dirty = true;
            return;
        }
        let Some(flight) = &self.project_picker.flight else { return; };
        let value = match event {
            OwnerEvent::Response(r) if r.connection_epoch == self.chat.epoch() && r.ticket == flight.ticket && r.method == flight.method => r.result.as_ref().ok(),
            OwnerEvent::Rejected { ticket } if *ticket == flight.ticket => None,
            _ => return,
        };
        self.project_picker_tick(content, window, cx);
        match self.project_picker.flight.take().unwrap().op {
            Operation::List(revision) => {
                if let Some(rows) = value.and_then(|v| rows(v, revision)) { self.project_picker.rows = Some(rows); }
                else { self.project_picker.notice = Some("项目列表读取失败；可手动刷新。"); }
            }
            Operation::Destinations(request) => {
                let Some(scope) = self.project_picker.migration().filter(|s| self.workbench_scope_matches(Some(s), true)) else { return; };
                let destinations = match event {
                    OwnerEvent::Response(r) => super::workbench_host::session_payload(&request, r)
                        .and_then(|payload| crate::p4_sessions::migration_destinations(payload, scope)),
                    _ => None,
                };
                self.project_picker.rows = destinations.map(|rows| rows.into_iter().map(|(cwd, name)| ProjectRow { cwd, name }).collect());
                if self.project_picker.rows.is_none() {
                    self.project_picker.notice = Some("当前会话暂时无法迁移，请在会话就绪后刷新。");
                }
            }
            Operation::Rename { cwd, next_cwd } => self.project_renamed(&cwd, &next_cwd, value, content, window, cx),
            Operation::ReviewDeletion => {
                self.project_picker.deletion = value.and_then(DeleteReview::read);
                if self.project_picker.deletion.is_none() {
                    self.project_picker.notice = Some("无法读取删除清单，请核对项目路径、工作树和会话。");
                }
            }
            Operation::Delete => self.project_deleted(value, cx),
            Operation::Remove(cwd) => self.project_unlisted(&cwd, value, cx),
            Operation::Mutate(cwd) => {
                if value.is_some_and(|v| v["saved"] == true && v["cwd"].as_str() == Some(cwd.as_str())) {
                    self.refresh_project_catalog();
                    self.reload_project_registrations();
                } else { self.project_picker.notice = Some("未确认项目列表更新；请先刷新核对。"); }
            }
            Operation::Select { source, next, retired, create } => {
                let revision = next.revision;
                if retired || !value.is_some_and(|v| v["phase"] == "accepted" && v["target"] == next.target.wire(revision))
                    || self.adopt_project_selection(&source, next, create, cx).is_err() {
                    if matches!(event, OwnerEvent::Rejected { .. }) {
                        self.chat.cancel_workbench_reservation(&source, revision);
                    } else {
                        self.chat.recover_workbench_selection(&source, revision);
                    }
                    self.update_panel(cx);
                    self.project_picker.notice = Some("切换未获确认，已保留当前会话和草稿。");
                    if create.is_some() { self.notice = self.project_picker.notice; }
                }
            }
        }
        self.dirty = true;
    }
}
