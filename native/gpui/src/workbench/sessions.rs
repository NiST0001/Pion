//! Persistent metadata organizer. It emits business intents only; parent retains
//! SessionView/composer entities, selection, SDK history and service lifetimes.
use std::{cell::Cell, collections::{BTreeMap, BTreeSet}, rc::Rc, time::{SystemTime, UNIX_EPOCH}};
use gpui::{div, prelude::*, px, rgb, Context, Entity, EntityInputHandler, EventEmitter, Focusable, Window};
use gpui_base::{Button, input::{InputBase, InputEvent, InputState, Textarea, TextareaState}};
use pion_native_dev::p4_models::panel_style;
use serde_json::{json, Value};
use pion_native_dev::{agent_wire::Response, business_wire::{BusinessPanelState, BusinessReply, BusinessRequest, BusinessScope, PanelReadQueue}, conversation_state::ConversationTarget, theme::NativePalette};

const CARD_RADIUS: f32 = 12.;
fn button(id: impl Into<gpui::ElementId>, label: impl Into<gpui::SharedString>, palette: NativePalette) -> Button {
    let c = palette.colors();
    let label = label.into();
    Button::new(id).accessibility_label(label.clone()).h(px(30.)).px_2().rounded(px(8.))
        .border_0().when(palette == NativePalette::Contrast, |b| b.border_1().border_color(rgb(c.border)))
        .when(palette == NativePalette::Contrast, |b| b.bg(rgb(c.panel))).text_color(rgb(c.text))
        .focus_visible(move |style| style.border_1().border_color(rgb(c.accent)).underline()).child(label)
}

#[path = "sessions/archive.rs"]
mod archive;
#[path = "sessions/archive_browser.rs"]
mod archive_browser;
#[path = "sessions/tree.rs"]
mod tree;
use tree::Member;
#[path = "../session_drag.rs"]
pub(crate) mod session_drag;
#[path = "../session_takeover.rs"]
pub mod takeover;
use session_drag::{DragState, Landing, SessionDrag};

use crate::{controls::primary_activation, sidebar::organizer::{OrganizerFolder, OrganizerLayout, OrganizerPlacement, RowOrganizerAction, RowOrganizerIntent}};

use crate::agent_wire::SAFE_INTEGER as SAFE;
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Item { Folder(String), Session(String) }
impl Item {
    fn wire(&self) -> Value { match self { Self::Folder(id) => json!({"kind":"folder","id":id}), Self::Session(path) => json!({"kind":"session","path":path}) } }
    fn key(&self) -> String { self.wire().to_string() }

    pub(crate) fn reorder(cwd: &str, parent: Option<&str>, items: &[Item]) -> Value {
        let mut change = json!({"type":"reorderItems","cwd":cwd,"items":items.iter().map(Item::wire).collect::<Vec<_>>()});
        if let Some(parent) = parent { change["parentId"] = json!(parent); }
        change
    }
}
struct Folder { id: String, name: String, parent: Option<String>, collapsed: bool, order: Option<u64> }
struct Session { path: String, title: String, folder: Option<String>, archive_folder: Option<String>, archived: bool, order: Option<u64>, identity: Option<String>, temporary: bool, deleting: bool, discovered: bool }
impl Session {
    fn archive_change(&self, cwd: &str) -> Value {
        let mut change = json!({"type":"setSession","cwd":cwd,"path":self.path,"archived":!self.archived});
        if !self.archived && !self.title.is_empty() { change["title"] = json!(self.title); }
        change
    }
}
struct Snapshot {
    cwd: String, revision: u64, folders: Vec<Folder>, sessions: Vec<Session>,
    mutations: BTreeSet<String>, destinations: Vec<(String, String)>, members: Rc<Value>,
    organizer: OrganizerProjection,
    tree: std::cell::OnceCell<tree::Tree>,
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
        let mut paths = BTreeSet::new(); let mut sessions = Vec::new();
        let absent = Value::Null;
        for s in value["sessions"].as_array()? {
            let path = text(&s["path"])?;
            if s["cwd"].as_str()? != cwd || !paths.insert(path.clone()) { return None; }
            let p = placements.get(&path).copied().unwrap_or(&absent);
            let title = p["title"].as_str().or_else(|| s["title"].as_str()).unwrap_or(&path).to_owned();
            sessions.push(Session { path, title, folder: optional_text(p, "folderId")?, archive_folder: optional_text(p, "archiveFolderId")?, archived: optional_bool(p, "archived")?, order: optional_order(p)?,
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
            if !paths.contains(&path) && p["archived"] == true {
                sessions.push(Session { title: p["title"].as_str().unwrap_or(&path).to_owned(), path,
                    folder: optional_text(p, "folderId")?, archive_folder: optional_text(p, "archiveFolderId")?, archived: true, order: optional_order(p)?,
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
        let mut snapshot = Self { cwd: cwd.into(), revision, folders, sessions, mutations, destinations, members: Rc::new(Value::Null),
            organizer, tree: Default::default(), archive_folders, archive: Default::default() };
        snapshot.members = Rc::new(snapshot.build_members());
        Some(snapshot)
    }

    fn create_folder(&self, name: &str, parent: Option<&str>, archive: bool) -> Option<Value> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?;
        let mut change = json!({"type":"createFolder","cwd":self.cwd,"id":format!("native-folder-{}", now.as_nanos()),"name":name});
        if let Some(id) = parent { change["parentId"] = json!(id); }
        if archive { change["archiveOnly"] = json!(true); }
        Some(change)
    }

    fn selectable(&self, item: &Item) -> Option<(Option<String>, bool)> {
        match item {
            Item::Folder(id) => self.folder(id).map(|_| (None, true)),
            Item::Session(path) => self.session(path)
                .map(|row| (row.identity.clone(), row.discovered)),
        }
    }
    fn clone_source(&self, target: &ConversationTarget) -> bool {
        self.cwd == target.cwd && self.mutations.contains("copy")
            && target.session_path.as_ref().is_some_and(|path| self.active_source(Some(&Item::Session(path.clone())), target))
    }
    fn active_source(&self, item: Option<&Item>, target: &ConversationTarget) -> bool {
        let Some(Item::Session(path)) = item else { return false; };
        target.session_path.as_ref() == Some(path) && self.session(path).is_some_and(|row|
            row.identity.is_some() && row.identity == target.session_id && row.discovered && !row.temporary && !row.deleting)
    }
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
struct Confirmation { scope: BusinessScope, revision: u64, change: Value, operation: &'static str }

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
pub(crate) enum RewindDisplay { Pending(&'static str), Notice(&'static str), Confirm(u64) }

enum OrganizerOpen {
    Row(RowOrganizerIntent),
    Migrate(String),
}

pub struct RustSessionsPanel {
    state: BusinessPanelState, palette: NativePalette,
    snapshots: BTreeMap<(u64, String), Rc<Snapshot>>, input: Entity<TextareaState>,
    pub(crate) scroll: gpui::ScrollHandle,
    browser: archive_browser::Browser, archive_name: Entity<InputState>,
    archive_query: Entity<InputState>, archive_search: String, _archive_subscription: gpui::Subscription,
    writable: bool, source_scope: Option<BusinessScope>, result: Option<SessionOperationReceipt>, result_scope: Option<BusinessScope>,
    open_pending: bool,
    slash_clone: Option<SlashClone>, clone_flight: Option<u64>,
    rewind: Option<RewindDisplay>,
    selected: Option<Item>, destination: Option<String>, migration_destination: Option<String>, confirmation: Option<Confirmation>,
    show_archived: bool, notice: Option<String>, reads: PanelReadQueue, pending: Option<BusinessRequest>,
    fork_points: Option<ForkPoints>, selected_entry: Option<String>,
    drag: DragState,
    organizer_selection: Option<ConversationTarget>,
    organizer_row: Option<(u64, OrganizerOpen)>,
}
impl EventEmitter<BusinessRequest> for RustSessionsPanel {}
impl EventEmitter<SessionOperationReceipt> for RustSessionsPanel {}
impl EventEmitter<SessionOpenIntent> for RustSessionsPanel {}
impl EventEmitter<OrganizerProjection> for RustSessionsPanel {}
impl EventEmitter<RewindAction> for RustSessionsPanel {}
impl RustSessionsPanel {
    pub fn can_dispatch(&self, request: &BusinessRequest) -> bool { self.state.can_dispatch(request) }
    pub fn new(tickets: Rc<Cell<u64>>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| TextareaState::new(window, cx).placeholder("新文件夹或所选项的新名称").auto_grow(1, 2));
        let archive_query = cx.new(|cx| InputState::new(window, cx).placeholder("搜索已归档会话的名称或路径"));
        let subscription = cx.subscribe(&archive_query, |this, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.archive_search = input.read(cx).value().trim().to_lowercase();
                this.confirmation = None;
                this.scroll.set_offset(Default::default());
                cx.notify();
            }
        });
        Self { state: BusinessPanelState::new("sessions", tickets), palette: NativePalette::default(), snapshots: BTreeMap::new(), input,
            scroll: gpui::ScrollHandle::new(), browser: Default::default(), archive_name: cx.new(|cx| InputState::new(window, cx).placeholder("文件夹名称")),
            archive_query, archive_search: String::new(), _archive_subscription: subscription,
            writable: false, source_scope: None, result: None, result_scope: None, open_pending: false, slash_clone: None, clone_flight: None, rewind: None,
            selected: None, destination: None, migration_destination: None, confirmation: None, show_archived: false, notice: None,
            reads: PanelReadQueue::new(), pending: None,
            fork_points: None, selected_entry: None, drag: DragState::default(), organizer_selection: None, organizer_row: None }
    }
    pub fn set_scope(&mut self, scope: BusinessScope, cx: &mut Context<Self>) {
        let old = self.state.scope();
        if old != &scope {
            self.reads.retire();
            if !scope.active { self.show_archived = false; }
            let same_tree = old.epoch == scope.epoch && old.target.as_ref().map(|t| &t.cwd) == scope.target.as_ref().map(|t| &t.cwd);
            if !same_tree { self.selected = None; self.destination = None; self.writable = false; self.browser = Default::default(); }
            self.organizer_selection = None;
            self.organizer_row = None;
            self.slash_clone = None;
            self.rewind = None;
            self.drag.retire(); self.migration_destination = None; self.confirmation = None; self.notice = None;
            self.fork_points = None; self.selected_entry = None; self.result_scope = None; self.source_scope = None; self.open_pending = false;
        }
        self.state.set_scope(scope); cx.notify();
    }
    pub fn set_palette(&mut self, palette: NativePalette, cx: &mut Context<Self>) { self.palette = palette; cx.notify(); }
    fn current(&self) -> Option<&Rc<Snapshot>> {
        let target = self.state.scope().target.as_ref()?;
        self.snapshots.get(&(self.state.scope().epoch, target.cwd.clone()))
    }
    pub fn refresh(&mut self, cx: &mut Context<Self>) { self.command_snapshot(cx); }
    /// Explicit sidebar routes may use these on the same resident entity.
    pub fn open_archive(&mut self, cx: &mut Context<Self>) {
        self.show_archived = true;
        self.browser.reset_action();
        self.confirmation = None;
        self.organizer_selection = None;
        self.organizer_row = None;
        self.refresh(cx);
        cx.notify();
    }
    pub fn focus_folder_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_archived = false;
        self.destination = None;
        self.confirmation = None;
        self.organizer_selection = None;
        if self.current().is_none() && !self.state.busy() { self.refresh(cx); }
        self.input.focus_handle(cx).focus(window, cx);
        cx.notify();
    }
    pub(crate) fn organizer_projection(&self, epoch: u64, cwd: &str) -> Option<&OrganizerProjection> {
        self.snapshots.get(&(epoch, cwd.to_owned())).map(|snapshot| &snapshot.organizer)
    }
    pub(crate) fn select_organizer_session(&mut self, path: &str, cx: &mut Context<Self>) {
        let scope = self.state.scope();
        let Some(target) = scope.target.as_ref().filter(|target| scope.active
            && target.session_path.as_deref() == Some(path) && target.session_id.is_some()).cloned() else { return; };
        self.show_archived = false;
        self.confirmation = None;
        self.organizer_selection = None;
        if !self.select_organizer_target(&target) {
            self.selected = None;
            self.organizer_selection = Some(target);
            if !self.state.busy() { self.refresh(cx); }
        }
        cx.notify();
    }
    pub(crate) fn open_row_organizer(&mut self, intent: &RowOrganizerIntent, window: &mut Window, cx: &mut Context<Self>) {
        if !row_organizer_scope(intent, self.state.scope()) { return; }
        self.show_archived = false;
        self.confirmation = None;
        self.organizer_selection = None;
        if let Some(ticket) = self.command_snapshot(cx) {
            self.selected = None;
            self.destination = None;
            self.organizer_row = Some((ticket, OrganizerOpen::Row(intent.clone())));
            if intent.action == RowOrganizerAction::Rename { self.input.focus_handle(cx).focus(window, cx); }
        }
    }

    pub(crate) fn prepare_migration(&mut self, destination: String, cx: &mut Context<Self>) {
        self.show_archived = false;
        self.organizer_selection = None;
        if let Some(ticket) = self.command_snapshot(cx) {
            self.organizer_row = Some((ticket, OrganizerOpen::Migrate(destination)));
        } else {
            self.notice = Some("会话整理正在使用中，请稍后重新选择项目。".into());
        }
    }

    fn apply_row_organizer(&mut self, intent: RowOrganizerIntent, cx: &mut Context<Self>) {
        if !row_organizer_scope(&intent, self.state.scope()) || !self.select_organizer_target(&intent.target) {
            self.notice = Some("目标会话已变化；请从侧栏重新打开菜单。".into());
            return;
        }
        let Some(snapshot) = self.current() else { return; };
        let Some(row) = intent.target.session_path.as_deref().and_then(|path| snapshot.session(path)) else { return; };
        use RowOrganizerAction::*;
        if row.archived {
            self.notice = Some("目标会话已归档；原设置已保留。".into());
            return;
        }
        let operation = match intent.action {
            Archive => {
                self.patch(row.archive_change(&snapshot.cwd), false, cx);
                return;
            },
            Move => return, // Existing explicit root/folder destination controls.
            Rename => "rename",
            Copy => "copy",
            Fork => "fork",
            Delete => "delete",
        };
        if !snapshot.mutations.contains(operation) {
            self.notice = Some("当前会话的源操作暂不可用；原会话与草稿保留。".into());
            return;
        }
        match intent.action {
            Copy | Delete => self.source_confirm(operation, None, cx),
            Fork => self.source_request("forkPoints", json!({}), cx),
            Rename | Archive | Move => {},
        }
    }

    fn select_organizer_target(&mut self, target: &ConversationTarget) -> bool {
        let Some(path) = target.session_path.as_ref() else { return false; };
        if !self.current().is_some_and(|snapshot| snapshot.sessions.iter().any(|row|
            &row.path == path && row.identity == target.session_id && row.discovered && !row.temporary && !row.deleting)) {
            return false;
        }
        self.selected = Some(Item::Session(path.clone()));
        true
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
            self.result_scope = Some(self.state.scope().clone());
            self.notice = Some("新会话已保留。请先处理当前输入，再点击打开。".into()); cx.notify();
        }
    }
    pub(crate) fn set_rewind_display(&mut self, display: Option<RewindDisplay>, cx: &mut Context<Self>) {
        if self.rewind != display { self.rewind = display; cx.notify(); }
    }

    fn rewind_controls(&self, target: &ConversationTarget, cx: &mut Context<Self>) -> impl IntoElement {
        let scope = self.state.scope().clone();
        let mut section = div().flex().flex_col().gap_1()
            .child(format!("当前打开的会话 · {}", target.session_path.as_deref().unwrap_or_default()));
        if let Some(RewindDisplay::Confirm(token)) = self.rewind {
            let cancel_scope = scope.clone();
            let yes = button("sessions-rewind-recover", "确认取回草稿", self.palette).disabled(self.state.busy())
                .on_click(cx.listener(move |this, click, _, cx| {
                    if primary_activation(click) && !this.state.busy() && this.state.scope() == &scope
                        && this.rewind == Some(RewindDisplay::Confirm(token)) {
                        this.set_rewind_display(None, cx);
                        cx.emit(RewindAction { scope: scope.clone(), action: RewindClick::Confirm(token) });
                    }
                }));
            let no = button("sessions-rewind-cancel", "取消", self.palette).on_click(cx.listener(move |this, click, _, cx| {
                if primary_activation(click) && this.state.scope() == &cancel_scope
                    && this.rewind == Some(RewindDisplay::Confirm(token)) {
                    this.set_rewind_display(None, cx);
                    cx.emit(RewindAction { scope: cancel_scope.clone(), action: RewindClick::Cancel(token) });
                }
            }));
            section = section.child(confirmation_controls(
                "撤销的历史结果仍未知。只将保留的文字和图片取回原会话的空草稿，历史记录保持原状。".into(), yes, no, true));
        } else {
            let pending = matches!(self.rewind, Some(RewindDisplay::Pending(_)));
            section = section.child(button("sessions-rewind-status", "查看当前会话的撤销状态", self.palette)
                .disabled(pending || self.state.busy()).on_click(cx.listener(move |this, click, _, cx| {
                    if primary_activation(click) && !this.state.busy() && this.state.scope() == &scope
                        && !matches!(this.rewind, Some(RewindDisplay::Pending(_) | RewindDisplay::Confirm(_))) {
                        cx.emit(RewindAction { scope: scope.clone(), action: RewindClick::Status });
                    }
                })));
            if let Some(RewindDisplay::Notice(text)) = self.rewind { section = section.child(text); }
        }
        section
    }

    pub fn command_snapshot(&mut self, cx: &mut Context<Self>) -> Option<u64> {
        // Row commands need their own immediate ticket. Archive navigation can
        // wait behind any submitted operation, keeping only the latest visit.
        if !self.state.scope().active || (self.state.busy() && !self.show_archived) {
            cx.notify(); return None;
        }
        self.reads.restart([("snapshot", json!({}))]);
        self.pump_reads(cx)
    }
    fn pump_reads(&mut self, cx: &mut Context<Self>) -> Option<u64> {
        let request = self.reads.next(&mut self.state)?;
        // Keep the previous projection visible; only a verified snapshot re-arms writes.
        self.writable = false; self.source_scope = None;
        Some(self.submit(request, cx))
    }
    fn submit(&mut self, request: BusinessRequest, cx: &mut Context<Self>) -> u64 {
        let ticket = request.ticket;
        self.pending = Some(request.clone());
        self.drag.retire(); self.confirmation = None;
        cx.emit(request); cx.notify(); ticket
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
        let row = self.organizer_row.take().filter(|(ticket, _)| *ticket == response.ticket);
        if reply.operation == "snapshot" && !self.reads.settled() { return; }
        // Only the host owns mutation/FD isolation. A settled RPC error supplies
        // a diagnostic, not a receipt about what changed on disk.
        if let Some(error) = reply_error(&reply, response) {
            self.notice = Some(error.into());
            if reply.operation == "forkPoints" { self.fork_points = None; self.selected_entry = None; }
            return;
        }
        if ["copy", "fork", "rename", "delete", "migrate"].contains(&reply.operation.as_str()) {
            let Some(phase) = MutationPhase::read(&reply) else {
                if reply.current { self.notice = Some(INVALID_MUTATION_RECEIPT.into()); }
                return;
            };
            let current = reply.current && reply.payload["displayCurrent"] == true
                && reply.payload["selectionEpoch"] == self.state.scope().epoch
                && reply.payload["selectionIntent"] == self.state.scope().selection;
            let creates = matches!(reply.operation.as_str(), "copy" | "fork");
            if current {
                self.notice = Some(phase.notice(&reply.payload).unwrap_or(if creates {
                    "创建请求已收口；以实际新会话标识确认结果。"
                } else { "源会话变更已接受。" }).into());
                if phase != MutationPhase::Rejected { self.fork_points = None; self.selected_entry = None; }
            }
            let receipt = SessionOperationReceipt { payload: reply.payload, current };
            if creates || reply.operation == "migrate" {
                if receipt.created_target().is_some() {
                    self.result = Some(receipt); self.open_pending = false;
                    self.result_scope = current.then(|| self.state.scope().clone());
                }
            } else { cx.emit(receipt); }
            return;
        }
        // A committed archive edit also advances the original tree's revision
        // after navigation. Publish it without reopening or arming that editor.
        let Some(cwd) = request.params["target"]["cwd"].as_str() else { return; };
        let key = (response.connection_epoch, cwd.to_owned());
        if !reply.current {
            let change = &request.params["args"]["change"];
            let archive_edit = change["archived"].is_boolean() || change.get("archiveFolderId").is_some()
                || change["archiveOnly"] == true || change["id"].as_str().is_some_and(|id|
                    self.snapshots.get(&key).is_some_and(|snapshot| snapshot.archive_folders.contains_key(id)));
            if reply.error || reply.operation != "patch" || !archive_edit { return; }
        }
        if reply.operation == "forkPoints" {
            self.fork_points = ForkPoints::parse(&reply.payload);
            self.selected_entry = None;
            if self.fork_points.is_none() { self.notice = Some("真实 entry 读取失败；分叉与撤销保持停用。".into()); }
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
                self.drag.sync(self.state.scope(), &snapshot);
                if self.selected.as_ref().is_some_and(|item| snapshot.selectable(item).is_none()
                    || self.snapshots.get(&key).is_some_and(|old| old.selectable(item) != snapshot.selectable(item))) {
                    self.selected = None; self.confirmation = None;
                }
                if self.destination.as_ref().is_some_and(|id| !snapshot.folders.iter().any(|row| &row.id == id)) { self.destination = None; }
                self.snapshots.retain(|(epoch, _), _| *epoch == key.0);
                if self.snapshots.len() >= 8 && !self.snapshots.contains_key(&key) { self.snapshots.pop_first(); }
                self.snapshots.insert(key, Rc::new(snapshot)); self.notice = None; self.writable = true;
                if let Some(target) = self.organizer_selection.take() {
                    if !self.select_organizer_target(&target) { self.notice = Some("当前会话尚未出现在已核验列表中。".into()); }
                }
                self.source_scope = Some(self.state.scope().clone());
                match row {
                    Some((_, OrganizerOpen::Row(intent))) => self.apply_row_organizer(intent, cx),
                    Some((_, OrganizerOpen::Migrate(destination))) => {
                        if let Some(target) = self.state.scope().target.clone()
                            && self.select_organizer_target(&target) {
                            self.migration_destination = Some(destination);
                            self.source_confirm("migrate", None, cx);
                        }
                        if self.confirmation.is_none() {
                            self.notice = Some("当前会话或目标项目暂不可迁移，原会话保留。".into());
                        }
                    }
                    None => {}
                }
            },
            _ if reply.current => self.notice = Some("整理回执无效；原列表保留。".into()),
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
            self.organizer_row = None;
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
        if confirm { self.confirmation = Some(Confirmation { scope: self.state.scope().clone(), revision, change, operation: "patch" }); cx.notify(); return; }
        if let Some(request) = self.state.request("patch", json!({"expectedRevision":revision,"change":change})) {
            self.writable = false;
            self.submit(request, cx);
        }
    }
    fn drop_item(&mut self, drag: &SessionDrag, landing: Landing, cx: &mut Context<Self>) {
        if self.state.busy() || !self.state.scope().active || !self.writable { self.drag.clear(drag); cx.notify(); return; }
        let Some(snapshot) = self.current().cloned() else { self.drag.clear(drag); return; };
        let scope = self.state.scope().clone();
        if let Some(change) = self.drag.consume(drag, &scope, &snapshot, &landing) { self.patch(change, false, cx); }
        cx.notify();
    }
    fn source_request(&mut self, operation: &'static str, args: Value, cx: &mut Context<Self>) {
        if !self.writable || self.source_scope.as_ref() != Some(self.state.scope()) { return; }
        if let Some(request) = self.state.request(operation, args) {
            self.submit(request, cx);
        }
    }
    fn source_confirm(&mut self, operation: &'static str, name: Option<String>, cx: &mut Context<Self>) {
        if operation == "revert" || self.state.busy() || !self.writable || self.source_scope.as_ref() != Some(self.state.scope()) { return; }
        let Some(snapshot) = self.current() else { return; };
        let scope = self.state.scope();
        let Some(target) = scope.target.as_ref() else { return; };
        // A metadata row click never changes root selection or supplies a target.
        if !snapshot.mutations.contains(operation) || !snapshot.active_source(self.selected.as_ref(), target) { return; }
        let mut args = json!({"selectionEpoch":scope.epoch,"selectionIntent":scope.selection,"confirmed":true});
        if operation == "fork" {
            let Some(id) = &self.selected_entry else { return; };
            let Some(points) = &self.fork_points else { return; };
            if !points.points.iter().any(|(entry, _)| entry == id) { return; }
            args["entryId"] = json!(id);
            args["expectedLeafId"] = json!(points.leaf);
        }
        if operation == "rename" { let Some(name) = name else { return; }; args["name"] = json!(name); }
        if operation == "migrate" {
            let Some(destination) = &self.migration_destination else { return; };
            if !snapshot.destinations.iter().any(|(cwd, _)| cwd == destination) { return; }
            args["destinationCwd"] = json!(destination);
        }
        self.confirmation = Some(Confirmation { scope: scope.clone(), revision: snapshot.revision, change: args, operation });
        cx.notify();
    }
    fn name(&mut self, create: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.input.update(cx, |state, cx| state.marked_text_range(window, cx).is_some()) { return; }
        let name = self.input.read(cx).value().to_string();
        if name.trim().is_empty() || name.contains('\0') { return; }
        let Some(snapshot) = self.current() else { return; };
        let change = if create {
            let Some(change) = snapshot.create_folder(&name, self.destination.as_deref(), false) else { return; };
            change
        } else { match &self.selected {
            Some(Item::Folder(id)) => json!({"type":"renameFolder","id":id,"name":name}),
            Some(Item::Session(_)) => { self.source_confirm("rename", Some(name), cx); return; },
            None => return,
        } };
        self.patch(change, false, cx);
    }
    fn move_selected(&mut self, cx: &mut Context<Self>) {
        let Some(snapshot) = self.current() else { return; };
        let Some(item) = self.selected.as_ref() else { return; };
        if let Some(change) = snapshot.drop_change(item, &Landing::Into(self.destination.clone())) {
            self.patch(change, true, cx);
        }
    }
    fn reorder(&mut self, down: bool, cx: &mut Context<Self>) {
        let Some(snapshot) = self.current() else { return; };
        let Some(selected) = &self.selected else { return; };
        let Some(parent) = snapshot.parent(selected) else { return; };
        let mut items = snapshot.siblings(parent.as_deref());
        if items.iter().any(|item| !snapshot.draggable(item)) { return; }
        let Some(index) = items.iter().position(|item| item == selected) else { return; };
        let next = if down { index.checked_add(1).filter(|i| *i < items.len()) } else { index.checked_sub(1) };
        let Some(next) = next else { return; }; items.swap(index, next);
        let mut change = json!({"type":"reorderItems","cwd":snapshot.cwd,"expectedRevision":snapshot.revision,"items":items.iter().map(Item::wire).collect::<Vec<_>>()});
        if let Some(parent) = parent { change["parentId"] = json!(parent); }
        self.patch(change, false, cx);
    }
    fn render_confirmation(&self, confirmation: Confirmation, snapshot: &Snapshot, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let prompt = match confirmation.operation {
            "copy" => format!("将当前会话的活动分支复制为新会话？原会话保持不变。\n{}",
                confirmation.scope.target.as_ref().and_then(|t| t.session_path.as_deref()).unwrap_or_default()),
            "patch" => "确认修改所选显示分类？".to_owned(),
            "delete" => format!("确认永久删除会话历史：{}？项目文件保持原状。",
                confirmation.scope.target.as_ref().and_then(|t| t.session_path.as_deref()).unwrap_or_default()),
            "migrate" => "确认迁移会话历史？".to_owned(),
            _ => "确认源会话变更？撤销保留旧分支；项目文件保持原状，草稿由根 owner 保护。".to_owned(),
        };
        let copying = confirmation.operation == "copy";
        let migration = (confirmation.operation == "migrate").then(|| {
            let p = self.palette;
            let destination = confirmation.change["destinationCwd"].as_str().unwrap_or("未知");
            let location = |title: &'static str, path: &str| div().flex().flex_col().gap_1()
                .child(panel_style::settings_hint(title, p))
                .child(div().text_size(px(17.)).whitespace_normal().child(path.to_owned()));
            panel_style::settings_card(&prompt, "", p, cx)
                .max_w(px(660.)).self_center().gap_4().p(px(24.)).mt(px(24.))
                .child(location("来源项目", &snapshot.cwd))
                .child(location("迁移到", destination))
                .child(div().text_color(rgb(p.colors().warm)).child("迁移后将移除原会话历史，项目文件保持原状。"))
        });
        let confirm = button("sessions-confirm", if copying { "确认复制" } else if migration.is_some() { "确认迁移" } else { "确认" }, self.palette)
            .disabled(copying && (self.state.busy() || !self.writable))
            .on_click(cx.listener(move |this, _, _, cx| {
                if this.confirmation.as_ref() != Some(&confirmation) || this.state.scope() != &confirmation.scope
                    || this.current().is_none_or(|s| s.revision != confirmation.revision) { return; }
                if confirmation.operation != "patch" && !this.current().is_some_and(|s| s.mutations.contains(confirmation.operation)
                    && confirmation.scope.target.as_ref().is_some_and(|t| s.active_source(this.selected.as_ref(), t))) { return; }
                if confirmation.operation == "patch" { this.patch(confirmation.change.clone(), false, cx); }
                else { this.source_request(confirmation.operation, confirmation.change.clone(), cx); }
            }));
        let cancel = button("sessions-cancel", "取消", self.palette)
            .on_click(cx.listener(|this, _, _, cx| { this.confirmation = None; cx.notify(); }));
        if let Some(card) = migration {
            let mut action = |button: Button, id: &'static str| panel_style::card_feedback(
                button.h(px(38.)).px_4().rounded_full().text_size(px(15.)), id.into(),
                snapshot.revision, true, 19., self.palette, window, cx);
            return card.child(div().flex().justify_end().gap_3()
                .child(action(cancel, "sessions-cancel"))
                .child(action(confirm.text_color(rgb(self.palette.selection_ink())), "sessions-confirm")));
        }
        confirmation_controls(prompt, confirm, cancel, copying)
    }
}
fn row_organizer_scope(intent: &RowOrganizerIntent, scope: &BusinessScope) -> bool {
    scope.active && scope.selection == intent.selection && scope.target.as_ref().is_some_and(|target|
        target.cwd == intent.target.cwd && (!intent.action.needs_selection() || target == &intent.target))
}

fn confirmation_controls(prompt: String, confirm: Button, cancel: Button, stacked: bool) -> gpui::Div {
    let row = div().flex().gap_2().child(prompt);
    if stacked { row.flex_col().child(div().flex().gap_2().child(confirm).child(cancel)) }
    else { row.child(confirm).child(cancel) }
}
impl Render for RustSessionsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.show_archived { return panel_style::scroll_body(px(0.), self.archive_page(window, cx)); }
        let c = self.palette.colors();
        let high_contrast = self.palette == NativePalette::Contrast;
        let mut panel = div().w_full().flex().flex_col().gap_2().p_2().rounded(px(CARD_RADIUS))
            .text_size(px(12.)).text_color(rgb(c.text))
            .when(high_contrast, |d| d.bg(rgb(c.panel)).border_1().border_color(rgb(c.border)))
            .child(div().flex().justify_between().child("会话文件夹与归档")
                .child(button("sessions-refresh", "刷新", self.palette)
                    .on_click(cx.listener(|this, _, _, cx| this.refresh(cx)))));
        if let Some(notice) = &self.notice { panel = panel.child(div().text_color(rgb(c.warm)).child(notice.clone())); }
        if let Some(confirmation) = self.confirmation.clone().filter(|c| c.operation == "migrate")
            && let Some(snapshot) = self.current() {
            return div().w_full().flex().flex_col().p_3().child(self.render_confirmation(confirmation, snapshot, window, cx));
        }
        if let Some(target) = self.state.scope().target.as_ref().filter(|t| self.state.scope().active
            && t.session_path.is_some() && t.session_id.is_some()) {
            panel = panel.child(self.rewind_controls(target, cx));
        }
        if let Some((receipt, target)) = self.result.as_ref().and_then(|receipt| Some((receipt, receipt.created_target()?))) {
            let scope = self.result_scope.clone();
            let payload = receipt.payload.clone();
            panel = panel.child(div().id("sessions-created-result").flex().flex_col().gap_1()
                .child(match receipt.payload["operation"].as_str() {
                    Some("copy") => "已创建副本", Some("migrate") => "会话已迁移", _ => "已创建分叉",
                })
                .child(format!("{} · {}", target.session_id.as_deref().unwrap_or_default(), target.session_path.as_deref().unwrap_or_default()))
                .when_some(receipt.payload["warning"].as_str(), |row, warning| row.child(warning.to_owned()))
                .child(button("sessions-created-open", if receipt.payload["operation"] == "migrate" { "打开迁移后的会话" } else { "打开新会话" }, self.palette)
                    .disabled(scope.is_none() || self.state.busy())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.state.busy() || !this.state.scope().active || scope.as_ref() != Some(this.state.scope())
                            || this.result_scope != scope || this.result.as_ref().is_none_or(|r| r.payload != payload) { return; }
                        this.result_scope = None; this.open_pending = true;
                        if let Some(receipt) = &this.result { cx.emit(receipt.clone()); }
                        cx.notify();
                    }))));
        }
        if !self.state.scope().active { return panel; }
        // Keep the requested focus target mounted while the first read is pending.
        let focused = self.input.focus_handle(cx).is_focused(window);
        panel = panel.child(panel_style::raised(InputBase::new("sessions-name").w_full().p_2(), self.palette, c.surface, 8., cx).focused(focused)
            .when(high_contrast, |d| d.border_1().border_color(rgb(c.border)))
            .when(focused && window.is_window_active() && window.last_input_was_keyboard(), |d| {
                d.border_1().border_color(rgb(c.accent)).when(high_contrast, |d| d.border_2())
            })
            .accessibility_label("文件夹或会话显示名称").child(Textarea::new(&self.input)));
        let Some(snapshot) = self.current() else { return panel; };
        let disabled = self.state.busy() || !self.writable;
        panel = panel.child(button("sessions-create", "新建文件夹", self.palette).disabled(disabled)
            .on_click(cx.listener(|this, _, window, cx| this.name(true, window, cx))));
        let root_scope = self.state.scope().clone();
        let root_revision = snapshot.revision;
        panel = panel.child(div().id("sessions-worktree-title").p_1()
            .when(high_contrast, |d| d.border_1().border_color(rgb(c.border)))
            .child(format!("{} · revision {} · 拖到此处归回根级", snapshot.cwd, snapshot.revision))
            .on_drop(cx.listener(move |this, drag: &SessionDrag, _, cx| {
                if this.state.scope() == &root_scope && this.current().is_some_and(|s| s.revision == root_revision) {
                    this.drop_item(drag, Landing::Into(None), cx);
                } else { this.drag.clear(drag); cx.notify(); }
            })));
        let mut rows = div().flex().flex_col().gap_1();
        for &(member, depth) in &snapshot.tree().visible {
            let item = snapshot.item(member);
            let (label, collapsed) = match member {
                Member::Folder(i) => {
                    let f = &snapshot.folders[i];
                    (format!("{} {}", if f.collapsed { "▸" } else { "▾" }, f.name), Some((f.id.clone(), f.collapsed)))
                }
                Member::Session(i) => (snapshot.sessions[i].title.clone(), None),
            };
            let selected = self.selected.as_ref() == Some(&item);
            let key = item.key(); let selected_item = item.clone(); let scope = self.state.scope().clone(); let revision = snapshot.revision;
            let payload = self.drag.payload(self.state.scope(), &snapshot, item.clone());
            let weak = cx.entity().downgrade();
            let preview_label = label.clone(); let preview_palette = self.palette;
            let bounds = Rc::new(Cell::new(None)); let measured_bounds = bounds.clone(); let drop_bounds = bounds.clone();
            let hover_item = item.clone(); let drop_item = item.clone();
            let hover_scope = self.state.scope().clone(); let drop_scope = hover_scope.clone();
            let hover_landing = self.drag.hover.as_ref().filter(|(_, target, _)| target == &item).map(|(_, _, landing)| landing.clone());
            // Keep the measured row and insertion slots stable across visual states.
            let mut row = div().id(gpui::SharedString::from(format!("sessions-row-{key}"))).relative().flex().items_center().gap_1()
                .border_t_1().border_b_1().border_color(if high_contrast { rgb(c.border) } else { gpui::rgba(0) })
                .when(matches!(hover_landing, Some(Landing::Before(_))), |row| row.child(div().absolute().top_0().left_0().w_full().h(px(1.)).bg(rgb(c.accent))))
                .when(matches!(hover_landing, Some(Landing::After(_))), |row| row.child(div().absolute().bottom_0().left_0().w_full().h(px(1.)).bg(rgb(c.accent))))
                .when(matches!(hover_landing, Some(Landing::Into(_))), |row| {
                    if high_contrast { row.bg(rgb(c.border)) } else { row.bg(panel_style::hover_tint(0.24)) }
                })
                .pl(px((depth.min(12) * 12) as f32))
                .child(gpui::canvas(move |actual, _, _| measured_bounds.set(Some(actual)), |_, _, _, _| {}).absolute().size_full())
                .on_drag_move(cx.listener(move |this, event: &gpui::DragMoveEvent<SessionDrag>, _, cx| {
                    let drag = event.drag(cx).clone();
                    if !event.bounds.contains(&event.event.position) {
                        if this.drag.leave(&drag, &hover_item) { cx.notify(); } return;
                    }
                    if this.state.busy() || !this.writable || this.state.scope() != &hover_scope { return; }
                    let Some(snapshot) = this.current() else { return; };
                    if !this.drag.valid(&drag, this.state.scope(), snapshot) { return; }
                    let intent = session_drag::landing(&hover_item, event.event.position, Some(event.bounds));
                    if snapshot.drop_change(&drag.item, &intent).is_some() {
                        this.drag.hover(&drag, hover_item.clone(), intent); cx.notify();
                    } else if this.drag.leave(&drag, &hover_item) { cx.notify(); }
                }))
                .on_drop(cx.listener(move |this, drag: &SessionDrag, window, cx| {
                    if this.state.scope() != &drop_scope || this.current().is_none_or(|s| s.revision != revision) {
                        this.drag.clear(drag); cx.notify(); return;
                    }
                    this.drop_item(drag, session_drag::landing(&drop_item, window.mouse_position(), drop_bounds.get()), cx);
                }))
                .child(div().id(gpui::SharedString::from(format!("sessions-drag-{key}"))).w(px(18.)).child("⠿")
                    .on_drag(payload, move |drag, _, window, cx| {
                        let preview = session_drag::preview(preview_label.clone(), preview_palette, window, cx);
                        let _ = weak.update(cx, |this, cx| {
                            if this.state.busy() || !this.writable { return; }
                            if let Some(snapshot) = this.current().cloned() {
                                this.drag.begin(drag, this.state.scope(), &snapshot);
                                let own_drag = drag.clone();
                                cx.observe_release(&preview, move |this, _, cx| {
                                    this.drag.clear(&own_drag); cx.notify();
                                }).detach();
                                cx.notify();
                            }
                        });
                        preview
                    }))
                .child(button(format!("sessions-select-{key}"), format!("{}{}", if selected { "● " } else { "" }, label), self.palette)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.state.scope() != &scope || this.current().is_none_or(|s| s.revision != revision) { return; }
                        this.organizer_selection = None;
                        this.selected = Some(selected_item.clone()); this.confirmation = None; cx.notify();
                    })));
            if let Some((id, collapsed)) = collapsed {
                let target = id.clone(); let scope = self.state.scope().clone();
                row = row.child(button(format!("sessions-collapse-{id}"), "折叠/展开", self.palette).disabled(disabled).on_click(cx.listener(move |this, _, _, cx| {
                    if this.state.scope() == &scope && this.current().is_some_and(|s| s.revision == revision) { this.patch(json!({"type":"setFolderCollapsed","id":target,"collapsed":!collapsed}), false, cx); }
                })));
            }
            rows = rows.child(row);
        }
        panel = panel.child(rows).child(div().flex().flex_wrap().gap_2()
            .child(button("sessions-rename", "明确改名", self.palette).on_click(cx.listener(|this, _, window, cx| this.name(false, window, cx))))
            .child(button("sessions-up", "上移", self.palette).on_click(cx.listener(|this, _, _, cx| this.reorder(false, cx))))
            .child(button("sessions-down", "下移", self.palette).on_click(cx.listener(|this, _, _, cx| this.reorder(true, cx)))));
        // Explicit destination controls include root. They do not navigate or select SDK sessions.
        panel = panel.child(format!("归类目标：{}", self.destination.as_deref().unwrap_or("根级")))
            .child(button("sessions-destination-root", "目标：根级", self.palette).on_click(cx.listener(|this, _, _, cx| { this.destination = None; this.confirmation = None; cx.notify(); })));
        for folder in &snapshot.folders {
            let id = folder.id.clone(); let scope = self.state.scope().clone();
            panel = panel.child(button(format!("sessions-destination-{id}"), format!("目标：{}", folder.name), self.palette)
                .on_click(cx.listener(move |this, _, _, cx| { if this.state.scope() == &scope { this.destination = Some(id.clone()); this.confirmation = None; cx.notify(); } })));
        }
        panel = panel.child(button("sessions-move", "归类所选项…", self.palette).on_click(cx.listener(|this, _, _, cx| this.move_selected(cx))));
        match &self.selected {
            Some(Item::Session(path)) => {
                if let Some(session) = snapshot.session(path) {
                    let change = session.archive_change(&snapshot.cwd);
                    let selected = self.selected.clone(); let scope = self.state.scope().clone(); let revision = snapshot.revision;
                    panel = panel.child(button("sessions-archive", if session.archived { "恢复所选归档…" } else { "归档所选会话…" }, self.palette)
                        .disabled(disabled || session.temporary || session.deleting)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.selected == selected && this.state.scope() == &scope && this.current().is_some_and(|s| s.revision == revision) { this.patch(change.clone(), true, cx); }
                        })));
                }
            },
            Some(Item::Folder(id)) => {
                let change = json!({"type":"deleteFolder","id":id});
                let selected = self.selected.clone(); let scope = self.state.scope().clone(); let revision = snapshot.revision;
                panel = panel.child(button("sessions-delete-folder", "删除文件夹（直属内容提升）…", self.palette)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.selected == selected && this.state.scope() == &scope && this.current().is_some_and(|s| s.revision == revision) { this.patch(change.clone(), true, cx); }
                    })));
            }, None => {},
        }
        if let Some(confirmation) = self.confirmation.clone() {
            panel = panel.child(self.render_confirmation(confirmation, snapshot, window, cx));
        }
        if self.source_scope.as_ref() == Some(self.state.scope())
            && self.state.scope().target.as_ref().is_some_and(|t| snapshot.active_source(self.selected.as_ref(), t)) {
            panel = panel.child("源操作仅作用于根工作区当前真实会话；选择其他行仅整理元数据。");
            for (operation, label) in [("copy", "复制当前会话…"), ("fork", "从所选真实 entry 分叉…"), ("delete", "删除当前会话历史…") ] {
                if snapshot.mutations.contains(operation) {
                    panel = panel.child(button(format!("sessions-source-{operation}"), label, self.palette)
                        .on_click(cx.listener(move |this, _, _, cx| this.source_confirm(operation, None, cx))));
                }
            }
            if snapshot.mutations.contains("migrate") {
                for (cwd, title) in &snapshot.destinations {
                    let destination = cwd.clone(); let scope = self.state.scope().clone();
                    panel = panel.child(button(format!("sessions-project-{cwd}"), format!("迁移目标：{title} · {cwd}"), self.palette)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.state.scope() == &scope { this.migration_destination = Some(destination.clone()); this.source_confirm("migrate", None, cx); }
                        })));
                }
            }
            if snapshot.mutations.contains("fork") {
                panel = panel.child(button("sessions-fork-points", "读取真实分叉点", self.palette)
                    .on_click(cx.listener(|this, _, _, cx| this.source_request("forkPoints", json!({}), cx))));
                if let Some(points) = &self.fork_points {
                    for (id, preview) in &points.points {
                        let entry = id.clone(); let scope = self.state.scope().clone();
                        panel = panel.child(button(format!("sessions-entry-{id}"), format!("{} {} · {}", if self.selected_entry.as_ref() == Some(id) { "●" } else { "○" }, id, preview), self.palette)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.state.scope() == &scope { this.selected_entry = Some(entry.clone()); this.confirmation = None; cx.notify(); }
                            })));
                    }
                }
            }
        }
        panel
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn payload() -> Value { json!({"cwd":"/work","organization":{"version":1,"revision":4,"folders":[{"cwd":"/work","id":"f","name":"Folder"}],"sessions":[{"cwd":"/work","path":"/real-a.jsonl","folderId":"f","archived":true}]},"sessions":[{"cwd":"/work","path":"/real-a.jsonl","title":"A"},{"cwd":"/work","path":"/real-b.jsonl","title":"B"}],"unsupported":["copy","fork","revert","rename","delete","migrate"]}) }
    #[test]
    fn row_organizer_metadata_does_not_require_the_target_selected_but_delete_does() {
        let a = ConversationTarget { cwd: "/work".into(), session_path: Some("/saved/a.jsonl".into()), session_id: Some("a".into()) };
        let b = ConversationTarget { cwd: "/work".into(), session_path: Some("/saved/b.jsonl".into()), session_id: Some("b".into()) };
        let mut scope = BusinessScope { target: Some(a), epoch: 9, selection: 4, active: true };
        let mut intent = RowOrganizerIntent { route: "b".into(), target: b.clone(), selection: 4, action: RowOrganizerAction::Archive };
        assert!(row_organizer_scope(&intent, &scope));
        intent.action = RowOrganizerAction::Delete;
        assert!(!row_organizer_scope(&intent, &scope));
        scope.target = Some(b);
        assert!(row_organizer_scope(&intent, &scope));
        intent.target.session_id = Some("replacement-at-the-same-path".into());
        assert!(!row_organizer_scope(&intent, &scope));
        intent.action = RowOrganizerAction::Archive;
        scope.selection += 1;
        assert!(!row_organizer_scope(&intent, &scope));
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
        assert_eq!(snapshot.tree().visible.iter().map(|&(row, depth)| (snapshot.item(row), depth)).collect::<Vec<_>>(), vec![(Item::Session("/real-b.jsonl".into()), 0), (Item::Folder("f".into()), 0)]);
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
        assert!(snapshot.folder("x").is_none());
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
                    let change = view.current().unwrap().sessions[0].archive_change("/work");
                    assert_eq!(change, json!({"type":"setSession","cwd":"/work","path":"/real-a.jsonl","archived":false}));
                    let restore = Confirmation { scope, revision: 5, change, operation: "patch" };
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
                    view.focus_folder_name(window, cx);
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
                    let change = view.current().unwrap().sessions[0].archive_change("/work");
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
    fn project_picker_migration_waits_for_a_matching_snapshot_then_confirmation() {
        gpui_platform::headless().run(|cx| {
            gpui_base::init(cx);
            let tickets = Rc::new(Cell::new(0));
            cx.open_window(gpui::WindowOptions::default(), |window, cx| {
                let pane = cx.new(|cx| RustSessionsPanel::new(tickets.clone(), window, cx));
                pane.update(cx, |view, cx| {
                    let scope = BusinessScope { target: Some(ConversationTarget { cwd: "/work".into(),
                        session_path: Some("/real-b.jsonl".into()), session_id: Some("b".into()) }),
                        epoch: 9, selection: 4, active: true };
                    view.set_scope(scope.clone(), cx);
                    let mut value = payload();
                    value["sessions"][1]["sessionId"] = json!("b");
                    value["mutations"] = json!(["migrate"]);
                    value["unsupported"] = json!(["copy","fork","revert","rename","delete"]);
                    value["destinations"] = json!([{"cwd":"/registered","title":"Project"}]);
                    for (destination, offered) in [("/missing", false), ("/registered", true)] {
                        view.prepare_migration(destination.into(), cx);
                        let ticket = tickets.get();
                        assert!(view.confirmation.is_none());
                        view.receive(&Response { connection_epoch: 9, ticket, id: 1,
                            method: pion_native_dev::agent_wire::AgentMethod::BusinessRequest,
                            result: Ok(json!({"payload":value})) }, cx);
                        assert_eq!(view.confirmation.is_some(), offered);
                        assert_eq!(tickets.get(), ticket, "selection sends no mutation");
                    }
                    let confirmation = view.confirmation.as_ref().unwrap();
                    assert_eq!(confirmation.operation, "migrate");
                    assert_eq!(confirmation.change["destinationCwd"], "/registered");
                    view.set_scope(BusinessScope { selection: 5, ..scope }, cx);
                    assert!(view.confirmation.is_none());
                });
                cx.new(|cx| gpui_base::Root::new(pane, window, cx))
            }).unwrap();
            cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
        });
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
    fn archiving_keeps_the_complete_selected_title() {
        let mut snapshot = Snapshot::parse(&payload(), "/work").unwrap();
        let session = &mut snapshot.sessions[1];
        session.title = "长标题".repeat(100);
        assert_eq!(session.archive_change("/work")["title"], session.title);
        session.archived = true;
        assert!(session.archive_change("/work").get("title").is_none());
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
