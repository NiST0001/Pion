//! Project metadata has its own lane; cwd adoption parks the editor and shares
//! the workbench's reserved selection and exact-target commit/recovery path.
use super::{App, Entity, MainView, Method, OwnerEvent, Selection, Value, Window, Workspace};
use pion_native_dev::{conversation_state::ConversationTarget, draft_persistence::new_local_id};
use serde_json::json;
use std::{collections::BTreeSet, path::Path};

pub(crate) struct ProjectRow { pub cwd: String, pub name: String }

#[derive(Default)]
pub(crate) struct ProjectPicker {
    pub rows: Option<Vec<ProjectRow>>,
    pub notice: Option<&'static str>,
    pub exposed: bool,
    pub committed: bool,
    flight: Option<Flight>,
}

struct Flight { ticket: u64, method: Method, op: Operation }
enum Operation {
    List(u64),
    Mutate(String),
    Select { source: Selection, next: Selection, retired: bool },
}

impl ProjectPicker {
    pub fn pending(&self) -> bool { self.flight.is_some() }
    pub(super) fn selecting(&self) -> bool {
        self.flight.as_ref().is_some_and(|f| matches!(&f.op, Operation::Select { .. }))
    }
}

fn rows(value: &Value, revision: u64) -> Option<Vec<ProjectRow>> {
    if value["selectionRevision"].as_u64() != Some(revision) { return None; }
    let mut seen = BTreeSet::new();
    value["projects"].as_array()?.iter().map(|row| {
        let cwd = row["cwd"].as_str()?;
        let name = row["name"].as_str()?;
        if !Path::new(cwd).is_absolute() || cwd.contains('\0') || cwd.encode_utf16().count() > 4096 || !seen.insert(cwd) { return None; }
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
            if let Some(ticket) = self.workbench_ticket() {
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
        // Opening the picker reads registrations only; its exposed Refresh also
        // invalidates the sidebar catalog once, independently of the list reply.
        if self.reload_project_registrations() && self.project_picker.exposed {
            self.refresh_project_catalog();
        }
    }

    fn reload_project_registrations(&mut self) -> bool {
        // The list is profile-wide; this value only correlates its receipt.
        let revision = self.chat.selection_revision().max(1);
        self.project_submit(Method::ProjectList, json!({"selectionRevision":revision}), Operation::List(revision))
    }

    pub(crate) fn project_mutate(&mut self, add: bool, cwd: String) {
        if !add && !self.project_has(&cwd) { return; }
        self.project_submit(if add { Method::ProjectAdd } else { Method::ProjectRemove }, json!({"cwd":cwd}), Operation::Mutate(cwd));
    }

    fn project_has(&self, cwd: &str) -> bool {
        self.project_picker.rows.as_ref().is_some_and(|rows| rows.iter().any(|row| row.cwd == cwd))
    }

    pub(crate) fn project_select(&mut self, cwd: String, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        if self.project_picker.pending() || !self.project_has(&cwd) || cwd == self.chat.cwd() { return; }
        let admitted = (|| {
            if self.workbench_destination_pending() { return None; }
            let source = self.chat.selection()?.clone();
            if !self.workbench_switch_ready(&source, source.revision, self.project_picker.exposed, content, window, cx) { return None; }
            let revision = source.revision.checked_add(1)?;
            let next = Selection { target: ConversationTarget::new_session(cwd), route: format!("local-draft:{}", new_local_id()?), revision };
            if !next.target.valid() || !self.chat.reserve_workbench_selection(&source, revision) { return None; }
            if !self.project_submit(Method::ProjectSelect, json!({"target":next.target.wire(revision),"viewEpoch":self.chat.epoch()}),
                Operation::Select { source: source.clone(), next, retired: false }) {
                self.chat.cancel_workbench_reservation(&source, revision);
            }
            Some(())
        })().is_some();
        if !admitted { self.project_picker.notice = Some("项目切换未提交；请结束输入法组合或等待在途操作后重试。原草稿已保留。"); }
        self.dirty = true;
    }

    pub(super) fn project_picker_tick(&mut self, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        let Some(Flight { op: Operation::Select { source, next, retired: false }, .. }) = &self.project_picker.flight else { return; };
        // Lost admission retires publication; the submitted flight still owns its receipt.
        if !self.workbench_switch_ready(source, next.revision, self.project_picker.exposed, content, window, cx)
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
            Operation::Mutate(cwd) => {
                if value.is_some_and(|v| v["saved"] == true && v["cwd"].as_str() == Some(cwd.as_str())) {
                    self.refresh_project_catalog();
                    self.reload_project_registrations();
                } else { self.project_picker.notice = Some("未确认项目列表更新；请先刷新核对。"); }
            }
            Operation::Select { source, next, retired } => {
                if !retired && value.is_some_and(|v| v["phase"] == "accepted" && v["target"] == next.target.wire(next.revision))
                    && self.finish_workbench_selection(&source, next.clone(), cx).is_ok() {
                    self.project_picker.committed = true;
                    self.refresh_project_catalog();
                } else {
                    if matches!(event, OwnerEvent::Rejected { .. }) {
                        self.chat.cancel_workbench_reservation(&source, next.revision);
                    } else {
                        self.chat.recover_workbench_selection(&source, next.revision);
                    }
                    self.update_panel(cx);
                    self.project_picker.notice = Some("切换未获确认，已保留当前会话和草稿。");
                }
            }
        }
        self.dirty = true;
    }
}
