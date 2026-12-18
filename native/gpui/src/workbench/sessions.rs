//! Archive, per-session actions and the /clone drawer share one request owner.
use std::{cell::Cell, collections::{BTreeMap, BTreeSet}, rc::Rc, time::{SystemTime, UNIX_EPOCH}};
use gpui::{div, prelude::*, px, rgb, Context, Entity, EntityInputHandler, EventEmitter, Focusable, Window};
use gpui_base::input::{InputEvent, InputState};
use pion_native_dev::p4_models::panel_style;
use serde_json::{json, Value};
use pion_native_dev::{agent_wire::Response, business_wire::{BusinessPanelState, BusinessReply, BusinessRequest, BusinessScope, PanelReadQueue}, conversation_state::ConversationTarget, theme::NativePalette};

#[path = "sessions/action.rs"]
mod action;
pub(crate) use action::ActionFinished;
#[path = "sessions/archive.rs"]
mod archive;
#[path = "sessions/archive_browser.rs"]
mod archive_browser;

#[path = "../session_takeover.rs"]
pub mod takeover;

use crate::{controls::primary_activation, sidebar::organizer::{FolderTarget, OrganizerFolder, OrganizerLayout, OrganizerPlacement, RowOrganizerAction}};

use crate::agent_wire::SAFE_INTEGER as SAFE;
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
struct Folder { id: String, name: String, parent: Option<String>, collapsed: bool, order: Option<u64> }
struct Session { path: String, title: String, folder: Option<String>, archive_folder: Option<String>, archived: bool, identity: Option<String>, temporary: bool, deleting: bool, discovered: bool }
impl Session {
    fn restore_change(&self, cwd: &str) -> Value {
        json!({"type":"setSession","cwd":cwd,"path":self.path,"archived":false})
    }
}
struct Snapshot {
    cwd: String, revision: u64, sessions: Vec<Session>, by_path: BTreeMap<String, usize>,
    mutations: BTreeSet<String>, destinations: Vec<(String, String)>,
    organizer: OrganizerProjection,
    archive_folders: BTreeMap<String, Folder>,
    archive: std::cell::RefCell<Option<archive_browser::Rows>>,
}
fn text(value: &Value) -> Option<String> { value.as_str().filter(|s| !s.is_empty() && !s.contains('\0')).map(str::to_owned) }
fn optional_text(value: &Value, key: &str) -> Option<Option<String>> {
    if value.get(key).is_none() { Some(None) } else { Some(Some(text(&value[key])?)) }
}
fn optional_order(value: &Value) -> Option<Option<u64>> {
    if value.get("order").is_none() { Some(None) } else { Some(Some(value["order"].as_u64().filter(|n| *n <= SAFE)?)) }
}
fn optional_bool(value: &Value, key: &str) -> Option<bool> {
    if value.get(key).is_none() { Some(false) } else { value[key].as_bool() }
}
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

impl Snapshot {
    #[cfg(test)]
    fn parse(value: &Value, cwd: &str) -> Option<Self> { Self::parse_for_owner(value, cwd, 0) }

    fn parse_for_owner(value: &Value, cwd: &str, epoch: u64) -> Option<Self> {
        if value["cwd"].as_str()? != cwd || value["organization"]["version"] != 1 { return None; }
        let unsupported = value["unsupported"].as_array()?;
        let mut mutations = BTreeSet::new();
        if let Some(values) = value.get("mutations") {
            for op in values.as_array()? {
                let op = op.as_str()?;
                if !["copy", "fork", "revert", "rename", "delete", "migrate"].contains(&op) || !mutations.insert(op.to_owned()) { return None; }
            }
        }
        let expected: Vec<_> = ["copy", "fork", "revert", "rename", "delete", "migrate"].into_iter().filter(|op| !mutations.contains(*op)).map(|op| json!(op)).collect();
        if unsupported != &expected { return None; }
        let organization = &value["organization"];
        let revision = organization["revision"].as_u64().filter(|n| *n <= SAFE)?;
        let mut ids = BTreeMap::new(); let mut folders = Vec::new();
        for f in organization["folders"].as_array()? {
            let id = text(&f["id"])?;
            if f["cwd"].as_str()? != cwd || ids.insert(id.clone(), optional_bool(f, "archiveOnly")?).is_some() { return None; }
            folders.push(Folder { id, name: text(&f["name"])?, parent: optional_text(f, "parentId")?,
                collapsed: optional_bool(f, "collapsed")?, order: optional_order(f)? });
        }
        let by_id: BTreeMap<_, _> = folders.iter().map(|f| (f.id.as_str(), f)).collect();
        let mut checked = BTreeSet::new();
        for f in &folders {
            let mut visiting = BTreeSet::new(); let mut current = Some(f.id.as_str());
            while let Some(id) = current {
                if checked.contains(id) { break; }
                if !visiting.insert(id) { return None; }
                current = by_id.get(id)?.parent.as_deref();
                if current.is_some_and(|parent| ids.get(parent) != ids.get(id)) { return None; }
            }
            checked.extend(visiting);
        }
        let (folders, archived): (Vec<_>, Vec<_>) = folders.into_iter().partition(|f| !ids[&f.id]);
        let archive_folders: BTreeMap<_, _> = archived.into_iter().map(|f| (f.id.clone(), f)).collect();
        let mut placements = BTreeMap::new();
        for p in organization["sessions"].as_array()? {
            let path = text(&p["path"])?;
            if p["cwd"].as_str()? != cwd || placements.insert(path, p).is_some() { return None; }
            if optional_text(p, "folderId")?.is_some_and(|id| ids.get(&id) != Some(&false)) { return None; }
            if optional_text(p, "archiveFolderId")?.is_some_and(|id| p["archived"] != true || !archive_folders.contains_key(&id)) { return None; }
            optional_bool(p, "archived")?; optional_order(p)?;
            if p.get("title").is_some() && !p["title"].is_string() { return None; }
        }
        let mut by_path = BTreeMap::new(); let mut sessions = Vec::new();
        let absent = Value::Null;
        for s in value["sessions"].as_array()? {
            let path = text(&s["path"])?;
            if s["cwd"].as_str()? != cwd || by_path.insert(path.clone(), sessions.len()).is_some() { return None; }
            let p = placements.get(&path).copied().unwrap_or(&absent);
            let title = p["title"].as_str().or_else(|| s["title"].as_str()).unwrap_or(&path).to_owned();
            sessions.push(Session { path, title, folder: optional_text(p, "folderId")?, archive_folder: optional_text(p, "archiveFolderId")?, archived: optional_bool(p, "archived")?,
                identity: optional_text(s, "id")?.or(optional_text(s, "sessionId")?), temporary: optional_bool(s, "temporary")?, deleting: optional_bool(s, "deleting")?, discovered: true });
        }
        let mut organizer = OrganizerProjection { epoch, cwd: cwd.into(), revision, archived_paths: BTreeSet::new(),
            layout: OrganizerLayout { folders: folders.iter().map(|f| OrganizerFolder { id: f.id.clone(), name: f.name.clone(),
                parent: f.parent.clone(), collapsed: f.collapsed, order: f.order }).collect(), placements: BTreeMap::new() } };
        for (path, p) in placements {
            if p["archived"] == true { organizer.archived_paths.insert(path.clone()); }
            organizer.layout.placements.insert(path.clone(), OrganizerPlacement {
                folder: optional_text(p, "folderId")?, order: optional_order(p)?,
            });
            if !by_path.contains_key(&path) && p["archived"] == true {
                by_path.insert(path.clone(), sessions.len());
                sessions.push(Session { title: p["title"].as_str().unwrap_or(&path).to_owned(), path,
                    folder: optional_text(p, "folderId")?, archive_folder: optional_text(p, "archiveFolderId")?, archived: true,
                    identity: None, temporary: false, deleting: false, discovered: false });
            }
        }
        let mut destinations = Vec::new(); let mut destination_cwds = BTreeSet::new();
        if let Some(values) = value.get("destinations") {
            for row in values.as_array()? {
                let path = text(&row["cwd"])?;
                if !path.starts_with('/') || path == cwd || !destination_cwds.insert(path.clone()) { return None; }
                let title = row["title"].as_str().unwrap_or(&path).to_owned();
                destinations.push((path, title));
            }
        }
        Some(Self { cwd: cwd.into(), revision, sessions, by_path, mutations, destinations,
            organizer, archive_folders, archive: Default::default() })
    }


    fn session(&self, path: &str) -> Option<&Session> { self.sessions.get(*self.by_path.get(path)?) }

    fn source(&self, target: &ConversationTarget) -> Option<&Session> {
        let row = self.session(target.session_path.as_deref()?)?;
        (self.cwd == target.cwd && row.identity.is_some() && row.identity == target.session_id
            && row.discovered && !row.temporary && !row.deleting).then_some(row)
    }
    fn supports_source(&self, operation: &str, target: &ConversationTarget) -> bool {
        self.mutations.contains(operation) && self.source(target).is_some()
    }
    fn clone_source(&self, target: &ConversationTarget) -> bool { self.supports_source("copy", target) }
}

/// Offer registered destinations only for the selected saved session.
pub(crate) fn migration_destinations(value: &Value, scope: &BusinessScope) -> Option<Vec<(String, String)>> {
    let target = scope.target.as_ref()?;
    let snapshot = Snapshot::parse_for_owner(value, &target.cwd, scope.epoch)?;
    snapshot.supports_source("migrate", target).then_some(snapshot.destinations)
}

/// Explicit ordinary navigation, not a source-mutation or takeover receipt.
#[derive(Clone, Debug)]
pub struct SessionOpenIntent { pub scope: BusinessScope, pub target: ConversationTarget }

/// Display-only publication for Root/sidebar. Keep the discovery list intact for
/// guards, running sessions, queued items, favorites and normal selection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OrganizerProjection {
    pub epoch: u64, pub cwd: String, pub revision: u64, pub archived_paths: BTreeSet<String>,
    pub(crate) layout: OrganizerLayout,
}

#[derive(Clone, PartialEq, Eq)]
struct Confirmation { scope: BusinessScope, revision: u64, change: Value }

impl OrganizerProjection {
    pub(crate) fn from_sidebar_reply(value: &Value, cwd: &str, epoch: u64) -> Option<Self> {
        Some(Snapshot::parse_for_owner(value, cwd, epoch)?.organizer)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloneChoice { Confirm, Open, Dismiss }

struct SlashClone { token: u64, scope: BusinessScope, phase: ClonePhase }
enum ClonePhase {
    Reading, Confirm, Copying, Created { receipt: SessionOperationReceipt, opening: bool, blocked: bool },
    Notice(String),
}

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
        if !target["cwd"].as_str().is_some_and(|s| s.starts_with('/'))
            || !target["sessionPath"].as_str().is_some_and(|s| s.starts_with('/')) { return None; }
        Some(ConversationTarget { cwd: text(&target["cwd"])?, session_path: Some(text(&target["sessionPath"])?),
            session_id: Some(text(&target["sessionId"])?), })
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
        } else if operation == "delete" || effect.get("kind").is_some()
            || (matches!(operation, "copy" | "fork") && (target["sessionPath"].as_str() == source.session_path.as_deref()
                || target["sessionId"].as_str() == source.session_id.as_deref()))
            || target["cwd"].as_str().is_none_or(|s| !s.starts_with('/') || s.contains('\0'))
            || (self.payload["operation"] != "migrate" && target["cwd"] != source.cwd)
            || target["sessionPath"].as_str().is_none_or(|s| !s.starts_with('/') || s.contains('\0'))
            || target["sessionId"].as_str().is_none_or(|s| s.is_empty() || s.contains('\0')) { return None; }
        Some((id.into(), target.clone()))
    }
}
#[derive(Clone)]
struct ForkPoints { points: Vec<(String, String)>, leaf: Option<String> }
impl ForkPoints {
    fn parse(value: &Value) -> Option<Self> {
        let leaf = if value["leafId"].is_null() { None } else { Some(text(&value["leafId"])?) };
        let mut ids = BTreeSet::new(); let mut points = Vec::new();
        for point in value["points"].as_array()? {
            let id = text(&point["entryId"])?;
            if !ids.insert(id.clone()) { return None; }
            points.push((id, point["preview"].as_str()?.to_owned()));
        }
        Some(Self { points, leaf })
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
    pub(crate) fn clone_present(&self) -> bool {
        self.slash_clone.as_ref().is_some_and(|clone| &clone.scope == self.state.scope())
    }
    pub(crate) fn clone_available(&self) -> bool {
        self.slash_clone.is_none() && !self.state.busy()
    }
    pub(crate) fn begin_clone(&mut self) -> Option<BusinessRequest> {
        if !self.clone_available() { return None; }
        let request = self.state.request("snapshot", json!({}))?;
        self.clone_flight = Some(request.ticket);
        self.slash_clone = Some(SlashClone { token: request.ticket, scope: self.state.scope().clone(), phase: ClonePhase::Reading });
        Some(request)
    }
    pub(crate) fn clone_controls(&self) -> Option<(String, u64, Vec<(CloneChoice, &'static str)>)> {
        let clone = self.slash_clone.as_ref().filter(|clone| &clone.scope == self.state.scope())?;
        let (label, actions) = match &clone.phase {
            ClonePhase::Reading => (String::new(), vec![(CloneChoice::Dismiss, "取消")]),
            ClonePhase::Confirm => (format!("将当前会话的活动分支复制为新会话？原会话保持不变。\n{}",
                clone.scope.target.as_ref()?.session_path.as_deref()?), vec![(CloneChoice::Confirm, "确认复制"), (CloneChoice::Dismiss, "取消")]),
            ClonePhase::Copying => (String::new(), vec![(CloneChoice::Dismiss, "关闭")]),
            ClonePhase::Notice(text) => (text.clone(), vec![(CloneChoice::Dismiss, "关闭")]),
            ClonePhase::Created { receipt, opening, blocked } => {
                let target = receipt.created_target()?;
                let mut label = format!("已创建副本\n{} · {}", target.session_id?, target.session_path?);
                if let Some(warning) = receipt.payload["warning"].as_str() { label.push('\n'); label.push_str(warning); }
                if *blocked { label.push_str("\n新会话已保留。请先处理当前输入，再点击打开。"); }
                let mut actions = Vec::new();
                if !*opening && receipt.take_candidate(&clone.scope).is_some() { actions.push((CloneChoice::Open, "打开新会话")); }
                actions.push((CloneChoice::Dismiss, "留在当前会话"));
                (label, actions)
            }
        };
        Some((label, clone.token, actions))
    }
    pub(crate) fn clone_copy(&mut self, token: u64) -> Option<BusinessRequest> {
        let clone = self.slash_clone.as_mut().filter(|clone| clone.token == token && &clone.scope == self.state.scope())?;
        if !matches!(clone.phase, ClonePhase::Confirm) { return None; }
        let request = self.state.request("copy", json!({"selectionEpoch":clone.scope.epoch,"selectionIntent":clone.scope.selection,"confirmed":true}))?;
        clone.phase = ClonePhase::Copying;
        self.clone_flight = Some(request.ticket);
        Some(request)
    }
    pub(crate) fn clone_open(&mut self, token: u64) -> Option<SessionOperationReceipt> {
        if self.state.busy() { return None; }
        let clone = self.slash_clone.as_mut().filter(|clone| clone.token == token && &clone.scope == self.state.scope())?;
        let ClonePhase::Created { receipt, opening, blocked } = &mut clone.phase else { return None; };
        if *opening || receipt.take_candidate(&clone.scope).is_none() { return None; }
        *opening = true;
        *blocked = false;
        Some(receipt.clone())
    }
    pub(crate) fn owns_clone_request(&self, request: &BusinessRequest) -> bool {
        self.clone_flight == Some(request.ticket) && self.state.can_dispatch(request)
    }
    fn receive_clone(&mut self, reply: BusinessReply, response: &Response) {
        let Some(clone) = self.slash_clone.as_mut().filter(|clone| reply.current && &clone.scope == self.state.scope()) else { return; };
        clone.phase = if let Some(error) = reply_error(&reply, response) {
            ClonePhase::Notice(error.into())
        } else if reply.operation == "snapshot" {
            let eligible = clone.scope.target.as_ref().is_some_and(|target| {
                Snapshot::parse_for_owner(&reply.payload, &target.cwd, clone.scope.epoch).is_some_and(|s| {
                    self.snapshots.get(&(clone.scope.epoch, target.cwd.clone())).is_none_or(|old| old.revision <= s.revision)
                        && s.clone_source(target)
                })
            });
            if eligible { ClonePhase::Confirm } else { ClonePhase::Notice("当前会话不可复制；请确认已保存且后端已就绪。".into()) }
        } else if let Some(phase) = MutationPhase::read(&reply) {
            if let Some(notice) = phase.notice(&reply.payload) {
                ClonePhase::Notice(notice.into())
            } else {
                let current = reply.payload["displayCurrent"] == true
                    && reply.payload["selectionEpoch"] == clone.scope.epoch && reply.payload["selectionIntent"] == clone.scope.selection;
                let receipt = SessionOperationReceipt { payload: reply.payload, current };
                if receipt.created_target().is_some() { ClonePhase::Created { receipt, opening: false, blocked: false } }
                else { ClonePhase::Notice("创建请求已收口；未收到可核验的新会话标识。".into()) }
            }
        } else { ClonePhase::Notice(INVALID_MUTATION_RECEIPT.into()) };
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

#[cfg(test)]
mod tests {
    use super::*;
    pub(super) fn payload() -> Value { json!({"cwd":"/work","organization":{"version":1,"revision":4,"folders":[{"cwd":"/work","id":"f","name":"Folder"}],"sessions":[{"cwd":"/work","path":"/real-a.jsonl","folderId":"f","archived":true}]},"sessions":[{"cwd":"/work","path":"/real-a.jsonl","title":"A"},{"cwd":"/work","path":"/real-b.jsonl","title":"B"}],"unsupported":["copy","fork","revert","rename","delete","migrate"]}) }
    #[test]
    fn action_source_follows_real_path_and_id() {
        let mut value = payload();
        value["sessions"][1]["sessionId"] = json!("b");
        let snapshot = Snapshot::parse(&value, "/work").unwrap();
        let mut target = ConversationTarget { cwd: "/work".into(), session_path: Some("/real-b.jsonl".into()), session_id: Some("b".into()) };
        assert!(snapshot.source(&target).is_some());
        target.session_id = Some("replacement".into());
        assert!(snapshot.source(&target).is_none());
    }

    #[test]
    fn settled_session_error_keeps_its_text_and_drains_only_the_original_ticket() {
        let mut state = BusinessPanelState::new("sessions", Rc::new(Cell::new(0)));
        state.set_scope(BusinessScope { target: Some(ConversationTarget {
            cwd: "/work".into(), session_path: Some("/real-a.jsonl".into()), session_id: Some("a".into()),
        }), epoch: 9, selection: 4, active: true });
        let request = state.request("copy", json!({})).unwrap();
        assert!(state.request("snapshot", json!({})).is_none());
        let mut response = Response { connection_epoch: 8, ticket: request.ticket, id: 1, method: request.method,
            result: Err("original failure".into()) };
        assert!(state.receive(&response).is_none());
        assert!(state.busy());
        response.connection_epoch = 9;
        let mut reply = state.receive(&response).unwrap();
        assert_eq!(reply_error(&reply, &response), Some("original failure"));
        assert_eq!(MutationPhase::read(&reply), None);
        reply.current = false;
        assert_eq!(reply_error(&reply, &response), None);
        assert!(!state.busy());
        assert!(state.request("snapshot", json!({})).unwrap().ticket > request.ticket);
    }

    #[test]
    fn source_receipts_keep_preflight_rejection_partial_and_unknown_distinct() {
        let mut reply = BusinessReply { operation: "copy".into(), current: true, error: false,
            payload: json!({"operation":"copy", "phase":"pre-mutation-rejected", "warning":"source missing"}) };
        assert_eq!(MutationPhase::read(&reply), Some(MutationPhase::Rejected));
        assert_eq!(MutationPhase::Rejected.notice(&reply.payload), Some("source missing"));
        reply.payload["phase"] = json!("unknown");
        assert_eq!(MutationPhase::read(&reply), Some(MutationPhase::Unknown));
        reply.payload["phase"] = json!("accepted");
        reply.payload["partial"] = json!(true);
        assert_eq!(MutationPhase::read(&reply), Some(MutationPhase::Partial));
        reply.payload["operation"] = json!("fork");
        assert_eq!(MutationPhase::read(&reply), None);
    }

    #[test]
    fn takeover_candidate_requires_current_accepted_exact_scope_and_a_fresh_reserved_revision() {
        let mut scope = BusinessScope { target: Some(ConversationTarget {
            cwd: "/work".into(), session_path: Some("/real-a.jsonl".into()), session_id: Some("a".into()) }), epoch: 9, selection: 4, active: true };
        let mut event = SessionOperationReceipt { current: true, payload: json!({"phase":"accepted","operation":"copy","selectionEpoch":9,"selectionIntent":4,
            "effect":{"effectId":"effect-1","adoptedTarget":{"cwd":"/work","sessionPath":"/real-b.jsonl","sessionId":"b","selectionRevision":5}}}) };
        assert_eq!(event.take_candidate(&scope).unwrap().1["selectionRevision"], 5);
        // Root reserves 5 before take; B must use 6, including A->B->A.
        scope.selection = 6; assert!(event.take_candidate(&scope).is_none());
        scope.selection = 4; event.current = false; assert!(event.take_candidate(&scope).is_none());
        event.current = true; event.payload["phase"] = json!("unknown"); assert!(event.take_candidate(&scope).is_none());
        event.payload["phase"] = json!("accepted"); event.payload["effect"]["adoptedTarget"]["selectionRevision"] = json!(4);
        assert!(event.take_candidate(&scope).is_none());
    }
    #[test]
    fn same_session_revert_cannot_use_destination_takeover() {
        let source = ConversationTarget { cwd: "/work".into(), session_path: Some("/real-a.jsonl".into()), session_id: Some("a".into()) };
        let event = SessionOperationReceipt { current: true, payload: json!({"operation":"revert", "phase":"accepted",
            "selectionEpoch":9, "selectionIntent":4, "effect":{"effectId":"revert-1","adoptedTarget":source.wire(5)}}) };
        let scope = BusinessScope { target: Some(source), epoch: 9, selection: 4, active: true };
        assert!(event.take_candidate(&scope).is_none());
    }
    #[test]
    fn delete_effect_requires_typed_null_draft_and_migrate_accepts_actual_destination_cwd() {
        let scope = BusinessScope { target: Some(ConversationTarget {
            cwd: "/work".into(), session_path: Some("/real-a.jsonl".into()), session_id: Some("a".into()) }), epoch: 9, selection: 4, active: true };
        let mut event = SessionOperationReceipt { current: true, payload: json!({"operation":"delete","phase":"accepted","selectionEpoch":9,"selectionIntent":4,
            "effect":{"effectId":"delete-1","kind":"new-draft","adoptedTarget":{"cwd":"/work","sessionPath":null,"sessionId":null,"selectionRevision":5}}}) };
        assert!(event.take_candidate(&scope).is_some());
        event.payload["partial"] = json!(true); assert!(event.take_candidate(&scope).is_none());
        event.payload.as_object_mut().unwrap().remove("partial");
        event.payload["effect"]["adoptedTarget"]["sessionId"] = json!("invented");
        assert!(event.take_candidate(&scope).is_none());
        event.payload = json!({"operation":"migrate","phase":"accepted","selectionEpoch":9,"selectionIntent":4,
            "effect":{"effectId":"move-1","adoptedTarget":{"cwd":"/registered","sessionPath":"/actual-moved.jsonl","sessionId":"a","selectionRevision":5}}});
        assert!(event.take_candidate(&scope).is_some());
        assert!(event.is_open_result());
        event.payload["operation"] = json!("copy"); assert!(event.take_candidate(&scope).is_none());
    }
    #[test]
    fn organizer_projection_uses_committed_layout_even_without_discovery() {
        let mut value = payload();
        value["organization"]["folders"][0]["collapsed"] = json!(true);
        value["organization"]["folders"].as_array_mut().unwrap().push(json!({
            "cwd":"/work", "id":"child", "name":"Child", "parentId":"f", "order":2
        }));
        value["organization"]["sessions"].as_array_mut().unwrap().push(json!({
            "cwd":"/work", "path":"/catalog-later.jsonl", "folderId":"child", "order":3
        }));
        value["sessions"] = json!([]);
        let snapshot = Snapshot::parse_for_owner(&value, "/work", 7).unwrap();
        let projection = snapshot.organizer;
        assert_eq!((projection.epoch, projection.cwd.as_str(), projection.revision), (7, "/work", 4));
        assert!(projection.archived_paths.contains("/real-a.jsonl"));
        assert!(projection.layout.folders[0].collapsed);
        assert_eq!(projection.layout.folders[1].parent.as_deref(), Some("f"));
        assert_eq!(projection.layout.placements["/catalog-later.jsonl"].order, Some(3));
        assert!(snapshot.sessions.iter().all(|row| !row.discovered));
    }

    #[test]
    fn projects_only_discovered_real_rows_and_keeps_archive_folder() {
        let snapshot = Snapshot::parse(&payload(), "/work").unwrap();
        assert_eq!(snapshot.revision, 4); assert_eq!(snapshot.sessions[0].folder.as_deref(), Some("f"));
        assert_eq!(snapshot.by_path.len(), 2);
        assert!(snapshot.session("/real-b.jsonl").unwrap().discovered);
        assert!(snapshot.sessions[0].archived);
    }
    #[test]
    fn archive_search_matches_saved_titles_and_paths_but_only_real_rows_open() {
        let mut value = payload();
        value["sessions"][0]["sessionId"] = json!("a");
        value["organization"]["sessions"][0]["title"] = json!("Project A");
        value["organization"]["sessions"].as_array_mut().unwrap().push(json!({
            "cwd":"/work", "path":"/OLD.jsonl", "title":"Saved", "archived":true
        }));
        let mut snapshot = Snapshot::parse(&value, "/work").unwrap();
        assert_eq!(snapshot.archive_rows(None, "").as_ref(), &[0, 2]);
        assert_eq!(snapshot.archive_rows(None, "project").as_ref(), &[0]);
        assert_eq!(snapshot.archive_rows(None, "old.jsonl").as_ref(), &[2]);
        let matched = snapshot.archive_rows(None, "real-b");
        assert!(matched.is_empty());
        assert!(Rc::ptr_eq(&matched, &snapshot.archive_rows(None, "real-b")));
        assert_eq!(snapshot.sessions[0].archive_id().map(String::as_str), Some("a"));
        assert!(snapshot.sessions[2].archive_id().is_none());
        snapshot.sessions[0].deleting = true;
        assert!(snapshot.sessions[0].archive_id().is_none());
    }

    #[test]
    fn archive_folders_are_separate_from_sidebar_and_search_crosses_directories() {
        let mut value = payload();
        let org = &mut value["organization"];
        org["folders"].as_array_mut().unwrap().extend([
            json!({"id":"x","cwd":"/work","name":"X","archiveOnly":true}),
            json!({"id":"y","cwd":"/work","name":"Y","archiveOnly":true,"parentId":"x"}),
        ]);
        org["sessions"][0]["archiveFolderId"] = json!("y");
        let snapshot = Snapshot::parse(&value, "/work").unwrap();
        assert_eq!(snapshot.organizer.layout.folders.len(), 1);
        assert!(snapshot.organizer.layout.folders.iter().all(|row| row.id != "x"));
        assert!(snapshot.archive_rows(None, "").is_empty());
        assert_eq!(snapshot.archive_rows(Some("y"), "").as_ref(), &[0]);
        assert_eq!(snapshot.archive_rows(None, "real-a").as_ref(), &[0]);
        assert_eq!(snapshot.sessions[0].folder.as_deref(), Some("f"));
        assert_eq!(snapshot.archive_location(Some("y")), "已归档 / X / Y");
        value["organization"]["folders"][2]["parentId"] = json!("f");
        assert!(Snapshot::parse(&value, "/work").is_none());
    }

    #[test]
    fn archive_restore_waits_for_confirmation_and_committed_snapshot() {
        gpui_platform::headless().run(|cx| {
            gpui_base::init(cx);
            let tickets = Rc::new(Cell::new(0));
            cx.open_window(gpui::WindowOptions::default(), |window, cx| {
                let pane = cx.new(|cx| RustSessionsPanel::new(tickets.clone(), window, cx));
                pane.update(cx, |view, cx| {
                    let scope = BusinessScope { target: Some(ConversationTarget::new_session("/work".into())),
                        epoch: 9, selection: 4, active: true };
                    let reply = |value: Value| Response { connection_epoch: 9, ticket: tickets.get(), id: 1,
                        method: pion_native_dev::agent_wire::AgentMethod::BusinessRequest,
                        result: Ok(json!({"payload":value})) };
                    view.set_scope(scope.clone(), cx);
                    view.open_archive(cx);
                    let mut source = payload();
                    source["organization"]["folders"].as_array_mut().unwrap().push(
                        json!({"id":"x","cwd":"/work","name":"Inbox","archiveOnly":true}));
                    view.receive(&reply(source.clone()), cx);
                    view.start_edit(archive_browser::Action::Move(Item::Session("/real-a.jsonl".into())), window, cx);
                    view.visit(Some("x".into()), cx);
                    view.save_edit(window, cx);
                    assert_eq!(view.pending.as_ref().unwrap().params["args"], json!({"expectedRevision":4,
                        "change":{"type":"setSession","cwd":"/work","path":"/real-a.jsonl","archiveFolderId":"x"}}));
                    source["organization"]["revision"] = json!(5);
                    source["organization"]["sessions"][0]["archiveFolderId"] = json!("x");
                    view.receive(&reply(source.clone()), cx);
                    let first = tickets.get();
                    let change = view.current().unwrap().sessions[0].restore_change("/work");
                    assert_eq!(change, json!({"type":"setSession","cwd":"/work","path":"/real-a.jsonl","archived":false}));
                    let restore = Confirmation { scope, revision: 5, change };
                    view.restore_archive(&restore, false, cx);
                    assert!(view.confirmation.as_ref() == Some(&restore));
                    assert_eq!(tickets.get(), first);
                    view.restore_archive(&restore, true, cx);
                    assert_eq!(tickets.get(), first + 1);
                    assert_eq!(view.current().unwrap().archive_rows(Some("x"), "").as_ref(), &[0]);
                    let mut saved = source;
                    saved["organization"]["revision"] = json!(6);
                    saved["organization"]["sessions"][0].as_object_mut().unwrap().remove("archiveFolderId");
                    saved["organization"]["sessions"][0]["archived"] = json!(false);
                    view.receive(&reply(saved), cx);
                    let snapshot = view.current().unwrap();
                    assert!(snapshot.archive_rows(Some("x"), "").is_empty());
                    assert!(!snapshot.sessions[0].archived);
                    assert_eq!(snapshot.sessions[0].folder.as_deref(), Some("f"));
                    assert!(view.show_archived);
                    view.set_scope(BusinessScope { active: false, ..view.state.scope().clone() }, cx);
                    assert!(!view.show_archived);
                });
                cx.new(|cx| gpui_base::Root::new(pane, window, cx))
            }).unwrap();
            cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
        });
    }

    #[test]
    fn archive_rows_scroll_in_the_workbench_and_only_the_mounted_query_holds_ime() {
        use gpui::{AnyWindowHandle, PlatformInput, ScrollDelta, ScrollEvent, ScrollHandle, point};
        struct Page(Entity<RustSessionsPanel>, ScrollHandle);
        impl Render for Page {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div().id("business-sessions-scroll").w(px(560.)).h(px(360.)).overflow_y_scroll()
                    .track_scroll(&self.1).child(self.0.clone())
            }
        }
        gpui_platform::headless().run(|cx| {
            gpui_base::init(cx);
            let scroll = ScrollHandle::new();
            let mut panel = None;
            let win = cx.open_window(gpui::WindowOptions::default(), |window, cx| {
                let pane = cx.new(|cx| RustSessionsPanel::new(Rc::new(Cell::new(0)), window, cx));
                pane.update(cx, |view, cx| {
                    let mut value = payload();
                    value["organization"]["sessions"] = Value::Array((0..24).map(|i| json!({
                        "cwd":"/work", "path":format!("/archive-{i}.jsonl"), "archived":true
                    })).collect());
                    view.set_scope(BusinessScope { target: Some(ConversationTarget::new_session("/work".into())),
                        epoch: 9, selection: 4, active: true }, cx);
                    view.open_archive(cx);
                    view.receive(&Response { connection_epoch: 9, ticket: 1, id: 1,
                        method: pion_native_dev::agent_wire::AgentMethod::BusinessRequest,
                        result: Ok(json!({"payload":value})) }, cx);
                });
                panel = Some(pane.clone());
                let page = cx.new(|_| Page(pane, scroll.clone()));
                cx.new(|cx| gpui_base::Root::new(page, window, cx))
            }).unwrap();
            let panel = panel.unwrap();
            AnyWindowHandle::from(win).update(cx, |_, window, cx| {
                window.refresh(); window.draw(cx).clear(cx);
                assert!(scroll.max_offset().y > px(800.));
                window.dispatch_event(PlatformInput::Scroll(ScrollEvent { position: point(px(100.), px(280.)),
                    delta: ScrollDelta::Lines(point(0., -2.)), ..Default::default() }), cx);
                window.refresh(); window.draw(cx).clear(cx);
                assert!(scroll.offset().y < px(0.));
                let query = panel.read(cx).archive_query.clone();
                query.focus_handle(cx).focus(window, cx);
                query.update(cx, |input, cx| input.replace_and_mark_text_in_range(None, "海", None, window, cx));
                panel.update(cx, |view, cx| {
                    assert!(view.archive_composing(window, cx));
                    view.set_scope(BusinessScope { active: false, ..view.state.scope().clone() }, cx);
                    assert!(!view.archive_composing(window, cx));
                });
            }).unwrap();
            cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
        });
    }

    #[test]
    fn archive_reentry_waits_for_the_real_flight_and_publishes_late_restores() {
        let published = Rc::new(Cell::new(None));
        let observed = published.clone();
        gpui_platform::headless().run(move |cx| {
            gpui_base::init(cx);
            let tickets = Rc::new(Cell::new(0));
            cx.open_window(gpui::WindowOptions::default(), |window, cx| {
                let pane = cx.new(|cx| RustSessionsPanel::new(tickets.clone(), window, cx));
                cx.subscribe(&pane, move |_, event: &OrganizerProjection, _| {
                    observed.set(Some((event.epoch, event.revision, event.archived_paths.is_empty())));
                }).detach();
                pane.update(cx, |view, cx| {
                    let scope = BusinessScope { target: Some(ConversationTarget::new_session("/work".into())),
                        epoch: 9, selection: 4, active: true };
                    let inactive = BusinessScope { active: false, ..scope.clone() };
                    let reply = |value: Value| Response { connection_epoch: 9, ticket: tickets.get(), id: 1,
                        method: pion_native_dev::agent_wire::AgentMethod::BusinessRequest,
                        result: Ok(json!({"payload":value})) };
                    view.set_scope(scope.clone(), cx);
                    view.open_archive(cx);
                    let first = reply(payload());
                    view.set_scope(inactive.clone(), cx);
                    view.set_scope(scope.clone(), cx);
                    view.open_archive(cx);
                    view.open_archive(cx);
                    assert_eq!(tickets.get(), first.ticket);
                    view.receive(&first, cx);
                    assert!(view.current().is_none());
                    assert_eq!(tickets.get(), first.ticket + 1);
                    view.receive(&reply(payload()), cx);
                    let change = view.current().unwrap().sessions[0].restore_change("/work");
                    view.patch(change, false, cx);
                    let mut saved = payload();
                    saved["organization"]["revision"] = json!(5);
                    saved["organization"]["sessions"][0]["archived"] = json!(false);
                    let commit = reply(saved);
                    view.set_scope(inactive, cx);
                    view.receive(&commit, cx);
                    assert_eq!(tickets.get(), commit.ticket);
                    assert!(view.current().unwrap().archive_rows(None, "").is_empty());
                    assert!(!view.writable && !view.show_archived);
                    view.set_scope(scope, cx);
                    view.open_archive(cx);
                    assert_eq!(tickets.get(), commit.ticket + 1, "a cached visit still requests a fresh snapshot");
                    let mut failure = reply(payload());
                    failure.result = Err("offline".into());
                    view.receive(&failure, cx);
                    assert_eq!(view.notice.as_deref(), Some("offline"));
                    assert_eq!(tickets.get(), failure.ticket);
                    assert!(!view.state.busy() && view.reads.is_empty());
                });
                cx.new(|cx| gpui_base::Root::new(pane, window, cx))
            }).unwrap();
            cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
        });
        assert_eq!(published.get(), Some((9, 5, true)));
    }

    #[test]
    fn project_picker_migration_uses_only_the_selected_source_and_registered_destinations() {
        let mut scope = BusinessScope { target: Some(ConversationTarget { cwd: "/work".into(),
            session_path: Some("/real-b.jsonl".into()), session_id: Some("b".into()) }),
            epoch: 9, selection: 4, active: true };
        let mut value = payload();
        value["sessions"][1]["sessionId"] = json!("b");
        assert!(migration_destinations(&value, &scope).is_none());
        value["mutations"] = json!(["migrate"]);
        value["unsupported"] = json!(["copy","fork","revert","rename","delete"]);
        value["destinations"] = json!([{"cwd":"/registered","title":"Project"}]);
        assert_eq!(migration_destinations(&value, &scope).unwrap(), [("/registered".into(), "Project".into())]);
        scope.target.as_mut().unwrap().session_id = Some("changed".into());
        assert!(migration_destinations(&value, &scope).is_none());
    }

    #[test]
    fn source_capabilities_are_explicit_and_delete_remains_unsupported() {
        let mut value = payload();
        value["mutations"] = json!(["copy", "fork", "revert", "rename"]);
        value["unsupported"] = json!(["delete", "migrate"]);
        let snapshot = Snapshot::parse(&value, "/work").unwrap();
        assert!(snapshot.mutations.contains("rename"));
        value["mutations"] = json!(["delete"]);
        assert!(Snapshot::parse(&value, "/work").is_none());
        value["mutations"] = json!(["copy", "fork", "revert", "rename", "delete", "migrate"]);
        value["unsupported"] = json!([]);
        value["destinations"] = json!([{"cwd":"/registered","title":"Project"}]);
        let full = Snapshot::parse(&value, "/work").unwrap();
        assert!(full.mutations.contains("delete"));
        assert_eq!(full.destinations[0].0, "/registered");
    }
    #[test]
    fn slash_clone_requires_the_exact_discovered_source_and_copy_capability() {
        let mut snapshot = Snapshot::parse(&payload(), "/work").unwrap();
        let mut target = ConversationTarget { cwd: "/work".into(), session_path: Some("/real-b.jsonl".into()), session_id: Some("b".into()) };
        snapshot.sessions[1].identity = target.session_id.clone();
        assert!(!snapshot.clone_source(&target));
        snapshot.mutations.insert("copy".into());
        assert!(snapshot.clone_source(&target));
        target.session_id = Some("a".into());
        assert!(!snapshot.clone_source(&target));
        target.session_id = Some("b".into());
        snapshot.sessions[1].deleting = true;
        assert!(!snapshot.clone_source(&target));
    }
    #[test]
    fn fork_points_preserve_real_ids_and_reject_duplicate_ids_without_text_guessing() {
        let mut value = json!({"points":[{"entryId":"actual-a","preview":"same"},{"entryId":"actual-b","preview":"same"}],"leafId":"actual-leaf"});
        let parsed = ForkPoints::parse(&value).unwrap();
        assert_eq!(parsed.points[0].0, "actual-a");
        assert_eq!(parsed.points[1].0, "actual-b");
        assert_eq!(parsed.leaf.as_deref(), Some("actual-leaf"));
        value["points"][1]["preview"] = json!("界".repeat(2001));
        assert_eq!(ForkPoints::parse(&value).unwrap().points[1].1, "界".repeat(2001));
        value["points"][1]["entryId"] = json!("x".repeat(513));
        assert_eq!(ForkPoints::parse(&value).unwrap().points[1].0.len(), 513);
        value["points"][1]["entryId"] = json!("actual-a");
        assert!(ForkPoints::parse(&value).is_none());
        value["points"][1]["entryId"] = Value::Null;
        assert!(ForkPoints::parse(&value).is_none());
    }
    #[test]
    fn rejects_foreign_cwd_duplicate_paths_and_bad_folder_graph_without_empty_fallback() {
        let mut value = payload(); value["sessions"][0]["cwd"] = json!("/other"); assert!(Snapshot::parse(&value, "/work").is_none());
        value = payload(); value["sessions"][1]["path"] = json!("/real-a.jsonl"); assert!(Snapshot::parse(&value, "/work").is_none());
        value = payload(); value["organization"]["folders"][0]["parentId"] = json!("f"); assert!(Snapshot::parse(&value, "/work").is_none());
        value = payload(); value["organization"]["sessions"][0]["folderId"] = json!("missing"); assert!(Snapshot::parse(&value, "/work").is_none());
    }
}
