//! Archive, per-session actions and the /clone drawer share one request owner.
#[path = "sessions/action.rs"]
mod action;
#[path = "sessions/archive.rs"]
mod archive;
#[path = "sessions/archive_browser.rs"]
mod archive_browser;
#[path = "sessions/slash_clone.rs"]
mod slash_clone;
#[path = "sessions/snapshot.rs"]
mod snapshot;
#[path = "../session_takeover.rs"]
pub mod takeover;
#[cfg(test)]
#[path = "sessions/tests.rs"]
mod tests;

pub(crate) use action::ActionFinished;
pub use slash_clone::CloneChoice;
pub use snapshot::OrganizerProjection;
pub(crate) use snapshot::migration_destinations;

use crate::{
    agent_wire::SAFE_INTEGER as SAFE,
    controls::primary_activation,
    sidebar::organizer::{FolderTarget, RowOrganizerAction},
};
use gpui::{Context, Entity, EntityInputHandler, EventEmitter, Focusable, Window, div, prelude::*, px, rgb};
use gpui_base::input::{InputEvent, InputState};
use pion_native_dev::{
    agent_wire::Response,
    business_wire::{BusinessPanelState, BusinessReply, BusinessRequest, BusinessScope, PanelReadQueue},
    conversation_state::ConversationTarget,
    native_paths::is_absolute,
    p4_models::panel_style,
    theme::NativePalette,
};
use serde_json::{Value, json};
use slash_clone::{ClonePhase, SlashClone};
use snapshot::{ForkPoints, Session, Snapshot};
use std::{cell::Cell, collections::BTreeMap, rc::Rc, time::{SystemTime, UNIX_EPOCH}};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Item { Folder(String), Session(String) }
impl Item {
    fn wire(&self) -> Value { match self { Self::Folder(id) => json!({"kind":"folder","id":id}), Self::Session(path) => json!({"kind":"session","path":path}) } }

    pub(crate) fn reorder(cwd: &str, parent: Option<&str>, items: &[Item]) -> Value {
        let mut change = json!({"type":"reorderItems","cwd":cwd,"items":items.iter().map(Item::wire).collect::<Vec<_>>()});
        if let Some(parent) = parent { change["parentId"] = json!(parent); }
        change
    }
}

fn text(value: &Value) -> Option<String> { value.as_str().filter(|s| !s.is_empty() && !s.contains('\0')).map(str::to_owned) }

pub(crate) fn create_folder(cwd: &str, name: &str, parent: Option<&str>, archive: bool) -> Option<Value> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?;
    let mut change = json!({"type":"createFolder","cwd":cwd,"id":format!("native-folder-{}", now.as_nanos()),"name":name});
    if let Some(id) = parent { change["parentId"] = json!(id); }
    if archive { change["archiveOnly"] = json!(true); }
    Some(change)
}

pub(crate) fn move_folder(id: &str, parent: Option<&str>) -> Value {
    let mut change = json!({"type":"moveFolder","id":id});
    if let Some(parent) = parent { change["parentId"] = json!(parent); }
    change
}

/// Explicit ordinary navigation, not a source-mutation or takeover receipt.
#[derive(Clone, Debug)]
pub struct SessionOpenIntent { pub scope: BusinessScope, pub target: ConversationTarget }

#[derive(Clone, PartialEq, Eq)]
struct Confirmation { scope: BusinessScope, revision: u64, change: Value }

const INVALID_MUTATION_RECEIPT: &str = "会话变更回执无效；结果未确认。";

fn reply_error<'a>(reply: &BusinessReply, response: &'a Response) -> Option<&'a str> {
    (reply.current && reply.error).then(|| response.result.as_ref().err()
        .map_or("会话操作回执无效。", String::as_str))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MutationPhase { Accepted, Partial, Unknown, Rejected }
impl MutationPhase {
    fn read(reply: &BusinessReply) -> Option<Self> {
        if reply.error || reply.payload["operation"] != reply.operation { return None; }
        match reply.payload["phase"].as_str()? {
            "accepted" if reply.payload["partial"] == true => Some(Self::Partial),
            "accepted" => Some(Self::Accepted),
            "unknown" => Some(Self::Unknown),
            "pre-mutation-rejected" if reply.payload["partial"] != true => Some(Self::Rejected),
            _ => None,
        }
    }
    fn notice(self, payload: &Value) -> Option<&str> {
        match self {
            Self::Accepted => None,
            Self::Partial => Some("会话文件已部分变更；后续元数据或 FD 收尾已隔离，请勿重复操作。"),
            Self::Unknown => Some("实际调用结果未知；操作已隔离，请勿重试。"),
            Self::Rejected => Some(payload["warning"].as_str().unwrap_or("变更前拒绝；原会话与草稿保留。")),
        }
    }
}

/// Root reserves an actual empty composer before the private Node take/adopt
/// transaction. Late facts remain journaled without navigating the current UI.
#[derive(Clone, Debug)]
pub struct SessionOperationReceipt { pub payload: Value, pub current: bool }
impl SessionOperationReceipt {
    pub fn is_open_result(&self) -> bool { self.current && self.created_target().is_some() }

    /// A positive file result survives retirement or refusal of composer adoption.
    pub fn created_target(&self) -> Option<ConversationTarget> {
        if self.payload["phase"] != "accepted" || self.payload["partial"] == true
            || !matches!(self.payload["operation"].as_str(), Some("copy" | "fork" | "migrate")) { return None; }
        let target = &self.payload["effect"]["adoptedTarget"];
        let cwd = target["cwd"].as_str()?;
        let path = target["sessionPath"].as_str()?;
        if !is_absolute(cwd) || !is_absolute(path) { return None; }
        Some(ConversationTarget { cwd: cwd.into(), session_path: Some(path.into()), session_id: Some(text(&target["sessionId"])?), })
    }
    pub fn take_candidate(&self, scope: &BusinessScope) -> Option<(String, Value)> {
        if !self.current || !scope.active || self.payload["phase"] != "accepted" || self.payload["partial"] == true
            || self.payload["selectionEpoch"] != scope.epoch || self.payload["selectionIntent"] != scope.selection { return None; }
        let operation = self.payload["operation"].as_str()?;
        // Same-session rewind needs the guarded original editor, not destination takeover.
        if !matches!(operation, "copy" | "fork" | "migrate" | "delete") { return None; }
        let source = scope.target.as_ref()?;
        let revision = scope.selection.checked_add(1).filter(|n| *n <= SAFE)?;
        let effect = &self.payload["effect"];
        let id = effect["effectId"].as_str().filter(|id| !id.is_empty() && !id.contains('\0'))?;
        let target = &effect["adoptedTarget"];
        if target.as_object()?.len() != 4 || target["selectionRevision"] != revision { return None; }
        if effect["kind"] == "new-draft" {
            if self.payload["operation"] != "delete" || target["cwd"] != source.cwd
                || !target["sessionPath"].is_null() || !target["sessionId"].is_null() { return None; }
        } else {
            let created = self.created_target()?;
            if effect.get("kind").is_some() || (operation != "migrate" && (created.cwd != source.cwd
                || created.session_path == source.session_path || created.session_id == source.session_id)) { return None; }
        }
        Some((id.into(), target.clone()))
    }
}

#[derive(Clone)]
pub(crate) struct RewindAction {
    pub scope: BusinessScope,
    pub action: RewindClick,
}

#[derive(Clone, Copy)]
pub(crate) enum RewindClick { Status, Confirm(u64), Cancel(u64) }

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum RewindDisplay { Pending, Notice(&'static str), Confirm(u64) }

pub struct RustSessionsPanel {
    state: BusinessPanelState, palette: NativePalette,
    snapshots: BTreeMap<(u64, String), Rc<Snapshot>>, input: Option<Entity<InputState>>,
    pub(crate) scroll: gpui::ScrollHandle,
    browser: archive_browser::Browser, archive_name: Entity<InputState>,
    archive_query: Entity<InputState>, archive_search: String, _archive_subscription: gpui::Subscription,
    writable: bool, action: Option<RowOrganizerAction>, result: Option<SessionOperationReceipt>, open_pending: bool,
    slash_clone: Option<SlashClone>, clone_flight: Option<u64>,
    rewind: Option<RewindDisplay>,
    confirmation: Option<Confirmation>,
    show_archived: bool, notice: Option<String>, reads: PanelReadQueue, pending: Option<BusinessRequest>,
    fork_points: Option<ForkPoints>, selected_entry: Option<String>,
    move_target: Option<FolderTarget>,
}
impl EventEmitter<BusinessRequest> for RustSessionsPanel {}
impl EventEmitter<SessionOperationReceipt> for RustSessionsPanel {}
impl EventEmitter<SessionOpenIntent> for RustSessionsPanel {}
impl EventEmitter<OrganizerProjection> for RustSessionsPanel {}
impl EventEmitter<RewindAction> for RustSessionsPanel {}
impl RustSessionsPanel {
    pub fn can_dispatch(&self, request: &BusinessRequest) -> bool { self.state.can_dispatch(request) }
    pub fn new(tickets: Rc<Cell<u64>>, window: &mut Window, cx: &mut Context<Self>) -> Self {

        let archive_query = cx.new(|cx| InputState::new(window, cx).placeholder("搜索已归档会话的名称或路径"));
        let subscription = cx.subscribe(&archive_query, |this, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.archive_search = input.read(cx).value().trim().to_lowercase();
                this.confirmation = None;
                this.scroll.set_offset(Default::default());
                cx.notify();
            }
        });
        Self { state: BusinessPanelState::new("sessions", tickets), palette: NativePalette::default(), snapshots: BTreeMap::new(), input: None,
            scroll: gpui::ScrollHandle::new(), browser: Default::default(), archive_name: cx.new(|cx| InputState::new(window, cx).placeholder("文件夹名称")),
            archive_query, archive_search: String::new(), _archive_subscription: subscription,
            writable: false, action: None, result: None, open_pending: false, slash_clone: None, clone_flight: None, rewind: None,
            confirmation: None, show_archived: false, notice: None,
            reads: PanelReadQueue::new(), pending: None,
            fork_points: None, selected_entry: None, move_target: None }
    }
    pub fn set_scope(&mut self, scope: BusinessScope, cx: &mut Context<Self>) {
        let old = self.state.scope();
        if old != &scope {
            self.reads.retire();
            self.show_archived = false;
            if old.epoch != scope.epoch || old.target.as_ref().map(|t| &t.cwd) != scope.target.as_ref().map(|t| &t.cwd) {
                self.browser = Default::default();
            }
            self.action = None; self.writable = false; self.input = None; self.move_target = None;
            self.slash_clone = None; self.rewind = None;
            self.confirmation = None; self.notice = None;
            self.fork_points = None; self.selected_entry = None; self.result = None; self.open_pending = false;
        }
        self.state.set_scope(scope); cx.notify();
    }
    pub fn set_palette(&mut self, palette: NativePalette, cx: &mut Context<Self>) { self.palette = palette; cx.notify(); }
    fn current(&self) -> Option<&Rc<Snapshot>> {
        let target = self.state.scope().target.as_ref()?;
        self.snapshots.get(&(self.state.scope().epoch, target.cwd.clone()))
    }
    pub fn open_archive(&mut self, cx: &mut Context<Self>) {
        self.show_archived = true;
        self.browser.reset_action();
        self.confirmation = None;
        self.action = None;
        self.refresh(cx);
        cx.notify();
    }
    pub(crate) fn organizer_projection(&self, epoch: u64, cwd: &str) -> Option<&OrganizerProjection> {
        self.snapshots.get(&(epoch, cwd.to_owned())).map(|snapshot| &snapshot.organizer)
    }

    pub fn owns_explicit_open(&self, event: &SessionOperationReceipt) -> bool {
        self.open_pending && event.is_open_result() && event.take_candidate(self.state.scope()).is_some()
            && self.result.as_ref().is_some_and(|result| result.payload == event.payload)
    }
    /// Retry an explicit click only after Root proves it did not submit take.
    pub fn open_not_admitted(&mut self, event: &SessionOperationReceipt, cx: &mut Context<Self>) {
        if let Some(clone) = &mut self.slash_clone
            && &clone.scope == self.state.scope()
            && let ClonePhase::Created { receipt, opening, blocked } = &mut clone.phase
            && *opening && receipt.payload == event.payload
        {
            *opening = false;
            *blocked = true;
            cx.notify();
            return;
        }
        if self.owns_explicit_open(event) {
            self.open_pending = false;
            self.notice = Some("新会话已保留。请先处理当前输入，再点击打开。".into()); cx.notify();
        }
    }
    pub(crate) fn set_rewind_display(&mut self, display: Option<RewindDisplay>, cx: &mut Context<Self>) {
        if self.rewind != display { self.rewind = display; cx.notify(); }
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        // A new dialog or archive visit can follow a retired request on the same lane.
        if !self.state.scope().active { return; }
        self.reads.restart([("snapshot", json!({}))]);
        self.pump_reads(cx);
    }
    fn pump_reads(&mut self, cx: &mut Context<Self>) {
        let Some(request) = self.reads.next(&mut self.state) else { return; };
        // Keep the previous projection visible; only a verified snapshot re-arms writes.
        self.writable = false;
        self.submit(request, cx);
    }
    fn submit(&mut self, request: BusinessRequest, cx: &mut Context<Self>) {
        self.pending = Some(request.clone());
        self.confirmation = None;
        cx.emit(request); cx.notify();
    }

    // The confirmation closes at dispatch; its ticket still owns the result.
    pub(crate) fn delete_notice(&self, ticket: u64, response: Option<&Response>) -> Option<&'static str> {
        let request = self.pending.as_ref().filter(|r| r.ticket == ticket && r.params["operation"] == "delete")?;
        let target = self.state.scope().target.as_ref()?;
        if request.params["target"] != target.wire(self.state.scope().selection) { return None; }
        let Some(response) = response else { return Some("删除未提交，请重试。"); };
        let payload = response.result.as_ref().map_or(&Value::Null, |r| &r["payload"]);
        match payload["phase"].as_str() {
            Some("accepted") if payload["partial"] == true => Some("会话已删除，部分清理未完成。"),
            Some("accepted") => None,
            Some("pre-mutation-rejected") => Some("会话删除未执行，请检查运行状态后重试。"),
            _ => Some("未确认删除结果，请刷新会话列表后重试。"),
        }
    }

    pub fn receive(&mut self, response: &Response, cx: &mut Context<Self>) {
        let Some(reply) = self.state.receive(response) else { return; };
        if self.clone_flight == Some(response.ticket) {
            self.clone_flight = None;
            self.receive_clone(reply, response);
        } else if let Some(request) = self.pending.take() {
            self.receive_organizer(request, reply, response, cx);
        }
        self.pump_reads(cx);
        cx.notify();
    }
    fn receive_organizer(&mut self, request: BusinessRequest, reply: BusinessReply, response: &Response, cx: &mut Context<Self>) {
        if reply.operation == "snapshot" && !self.reads.settled() { return; }
        // Only the host owns mutation/FD isolation. A settled RPC error supplies
        // a diagnostic, not a receipt about what changed on disk.
        if let Some(error) = reply_error(&reply, response) {
            self.notice = Some(error.into());
            if reply.operation == "forkPoints" { self.fork_points = None; self.selected_entry = None; }
            return;
        }
        if ["copy", "fork", "rename", "delete"].contains(&reply.operation.as_str()) {
            let Some(phase) = MutationPhase::read(&reply) else {
                if reply.current { self.notice = Some(INVALID_MUTATION_RECEIPT.into()); }
                return;
            };
            let current = reply.current && reply.payload["displayCurrent"] == true
                && reply.payload["selectionEpoch"] == self.state.scope().epoch
                && reply.payload["selectionIntent"] == self.state.scope().selection;
            let creates = matches!(reply.operation.as_str(), "copy" | "fork");
            let receipt = SessionOperationReceipt { payload: reply.payload, current };
            if current {
                self.notice = phase.notice(&receipt.payload).map(str::to_owned);
                if phase != MutationPhase::Rejected {
                    self.fork_points = None; self.selected_entry = None; self.writable = false;
                }
                if phase == MutationPhase::Accepted {
                    if creates {
                        if receipt.created_target().is_some() {
                            self.result = Some(receipt); self.open_pending = false;
                        } else { self.notice = Some(INVALID_MUTATION_RECEIPT.into()); }
                    } else if reply.operation != "delete" {
                        cx.emit(ActionFinished(self.state.scope().clone()));
                    }
                }
            }
            return;
        }
        // Publish committed metadata even when the originating dialog has closed.
        let Some(cwd) = request.params["target"]["cwd"].as_str() else { return; };
        let key = (response.connection_epoch, cwd.to_owned());
        if !reply.current && (reply.error || reply.operation != "patch") { return; }
        if reply.operation == "forkPoints" {
            self.fork_points = ForkPoints::parse(&reply.payload);
            self.selected_entry = None;
            if self.fork_points.is_none() { self.notice = Some("分叉点读取失败，请重试。".into()); }
            else { self.notice = None; }
            return;
        }
        match Snapshot::parse_for_owner(&reply.payload, cwd, key.0) {
            Some(snapshot) if self.snapshots.get(&key).is_none_or(|old| old.revision <= snapshot.revision) => {
                cx.emit(snapshot.organizer.clone());
                if !reply.current {
                    self.snapshots.insert(key, Rc::new(snapshot));
                    return;
                }
                self.browser.sync(&snapshot, self.snapshots.get(&key).map(Rc::as_ref));
                self.snapshots.retain(|(epoch, _), _| *epoch == key.0);
                if self.snapshots.len() >= 8 && !self.snapshots.contains_key(&key) { self.snapshots.pop_first(); }
                self.snapshots.insert(key, Rc::new(snapshot)); self.notice = None; self.writable = true;
                if self.action.is_some() {
                    if reply.operation == "patch" {
                        cx.emit(ActionFinished(self.state.scope().clone()));
                    } else { self.prepare_action(cx); }
                }
            },
            _ if reply.current => self.notice = Some("会话操作回执无效；原列表保留。".into()),
            _ => {}
        }
    }
    /// Only the transport's positive non-admission receipt drains this request.
    pub fn rejected(&mut self, ticket: u64, cx: &mut Context<Self>) {
        if self.clone_flight == Some(ticket) {
            self.clone_flight = None;
            self.state.rejected(ticket);
            if let Some(clone) = &mut self.slash_clone {
                clone.phase = ClonePhase::Notice("请求未提交；原会话与草稿保留。".into());
            }
        } else {
            let Some(request) = self.pending.take_if(|r| r.ticket == ticket) else { return; };
            let current = self.state.can_dispatch(&request);
            self.state.rejected(ticket);
            let planned = request.params["operation"] != "snapshot" || self.reads.settled();
            if current && planned { self.notice = Some("请求未提交；原列表保留。".into()); }
        }
        self.pump_reads(cx);
        cx.notify();
    }
    pub fn closed(&mut self, epoch: u64, cx: &mut Context<Self>) {
        self.state.owner_closed(epoch);
        if !self.state.busy() {
            self.pending = None; self.clone_flight = None;
            self.reads.settled();
        }
        if self.state.scope().epoch == epoch {
            self.set_scope(BusinessScope { active: false, ..self.state.scope().clone() }, cx);
        }
        self.pump_reads(cx);
        cx.notify();
    }
    fn patch(&mut self, change: Value, confirm: bool, cx: &mut Context<Self>) {
        if self.state.busy() || !self.state.scope().active || !self.writable { return; }
        let Some(snapshot) = self.current() else { return; };
        let revision = snapshot.revision;
        if confirm { self.confirmation = Some(Confirmation { scope: self.state.scope().clone(), revision, change }); cx.notify(); return; }
        if let Some(request) = self.state.request("patch", json!({"expectedRevision":revision,"change":change})) {
            self.writable = false;
            self.submit(request, cx);
        }
    }
}

impl Render for RustSessionsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.show_archived { panel_style::scroll_body(px(0.), self.archive_page(window, cx)) }
        else { self.action_body(window, cx) }
    }
}
