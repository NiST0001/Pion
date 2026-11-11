//! Persistent metadata organizer. It emits business intents only; parent retains
//! SessionView/composer entities, selection, SDK history and service lifetimes.
use std::{cell::Cell, collections::{BTreeMap, BTreeSet}, rc::Rc, time::{SystemTime, UNIX_EPOCH}};
use gpui::{div, prelude::*, px, rgb, Context, Entity, EntityInputHandler, EventEmitter, Focusable, Window};
use gpui_base::input::{InputBase, Textarea, TextareaState};
use serde_json::{json, Value};
use crate::{agent_wire::Response, business_wire::{BusinessPanelState, BusinessRequest, BusinessScope}, theme::{self, NativePalette, CARD_RADIUS}};

#[path = "session_drag.rs"]
mod session_drag;
use session_drag::{DragState, Landing, SessionDrag};

const SAFE: u64 = 9_007_199_254_740_991;
#[derive(Clone, Debug, PartialEq, Eq)]
enum Item { Folder(String), Session(String) }
impl Item {
    fn wire(&self) -> Value { match self { Self::Folder(id) => json!({"kind":"folder","id":id}), Self::Session(path) => json!({"kind":"session","path":path}) } }
    fn key(&self) -> String { self.wire().to_string() }
}
#[derive(Clone)]
struct Folder { id: String, name: String, parent: Option<String>, collapsed: bool, order: Option<u64> }
#[derive(Clone)]
struct Session { path: String, title: String, folder: Option<String>, archived: bool, order: Option<u64>, identity: Option<String>, temporary: bool, deleting: bool }
#[derive(Clone)]
struct Snapshot { cwd: String, revision: u64, folders: Vec<Folder>, sessions: Vec<Session>, mutations: BTreeSet<String>, destinations: Vec<(String, String)> }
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
    fn parse(value: &Value, cwd: &str) -> Option<Self> {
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
        let mut ids = BTreeSet::new(); let mut folders = Vec::new();
        for f in organization["folders"].as_array()? {
            let id = text(&f["id"])?;
            if f["cwd"].as_str()? != cwd || !ids.insert(id.clone()) { return None; }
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
            }
            checked.extend(visiting);
        }
        let mut placements = BTreeMap::new();
        for p in organization["sessions"].as_array()? {
            let path = text(&p["path"])?;
            if p["cwd"].as_str()? != cwd || placements.insert(path, p).is_some() { return None; }
            if optional_text(p, "folderId")?.is_some_and(|id| !ids.contains(&id)) { return None; }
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
            sessions.push(Session { path, title, folder: optional_text(p, "folderId")?, archived: optional_bool(p, "archived")?, order: optional_order(p)?,
                identity: optional_text(s, "id")?.or(optional_text(s, "sessionId")?), temporary: optional_bool(s, "temporary")?, deleting: optional_bool(s, "deleting")? });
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
        Some(Self { cwd: cwd.into(), revision, folders, sessions, mutations, destinations })
    }
    fn siblings(&self, parent: Option<&str>) -> Vec<Item> {
        let mut entries = Vec::new();
        // Same natural order as the shared organization projection.
        for s in &self.sessions { if !s.archived && s.folder.as_deref() == parent { entries.push((Item::Session(s.path.clone()), s.order)); } }
        for f in &self.folders { if f.parent.as_deref() == parent { entries.push((Item::Folder(f.id.clone()), f.order)); } }
        entries.sort_by_key(|(_, rank)| rank.unwrap_or(u64::MAX));
        entries.into_iter().map(|(item, _)| item).collect()
    }
    fn parent(&self, item: &Item) -> Option<Option<String>> { match item {
        Item::Folder(id) => Some(self.folders.iter().find(|f| &f.id == id)?.parent.clone()),
        Item::Session(path) => Some(self.sessions.iter().find(|s| &s.path == path)?.folder.clone()),
    } }
    /// Explicit stack preserves nested order; hidden descendants keep their stable
    /// identity in the snapshot and return with the same key after expansion.
    fn visible(&self) -> Vec<(Item, usize)> {
        let mut result = Vec::new();
        let mut stack: Vec<_> = self.siblings(None).into_iter().rev().map(|item| (item, 0)).collect();
        while let Some((item, depth)) = stack.pop() {
            if let Item::Folder(id) = &item {
                if self.folders.iter().find(|f| &f.id == id).is_some_and(|f| !f.collapsed) {
                    stack.extend(self.siblings(Some(id)).into_iter().rev().map(|item| (item, depth + 1)));
                }
            }
            result.push((item, depth));
        }
        result
    }
}
#[derive(Clone)]
struct Confirmation { scope: BusinessScope, revision: u64, change: Value, operation: &'static str }
/// Root reserves an actual empty composer before the private Node take/adopt
/// transaction. Late facts remain journaled without navigating the current UI.
#[derive(Clone, Debug)]
pub struct SessionOperationReceipt { pub payload: Value, pub current: bool }
impl SessionOperationReceipt {
    pub fn take_candidate(&self, scope: &BusinessScope) -> Option<(String, Value)> {
        if !self.current || !scope.active || self.payload["phase"] != "accepted" || self.payload["partial"] == true
            || self.payload["selectionEpoch"] != scope.epoch || self.payload["selectionIntent"] != scope.selection { return None; }
        let source = scope.target.as_ref()?;
        let revision = scope.selection.checked_add(1).filter(|n| *n <= SAFE)?;
        let effect = &self.payload["effect"];
        let id = effect["effectId"].as_str().filter(|id| !id.is_empty() && id.len() <= 512 && !id.contains('\0'))?;
        let target = &effect["adoptedTarget"];
        if target.as_object()?.len() != 4 || target["selectionRevision"] != revision { return None; }
        if effect["kind"] == "new-draft" {
            if self.payload["operation"] != "delete" || target["cwd"] != source.cwd
                || !target["sessionPath"].is_null() || !target["sessionId"].is_null() { return None; }
        } else if effect.get("kind").is_some()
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
            if id.len() > 200 || !ids.insert(id.clone()) { return None; }
            points.push((id, point["preview"].as_str()?.chars().take(2000).collect()));
        }
        Some(Self { points, leaf })
    }
}

pub struct RustSessionsPanel {
    state: BusinessPanelState, palette: NativePalette,
    snapshots: BTreeMap<(u64, String), Snapshot>, input: Entity<TextareaState>,
    selected: Option<Item>, destination: Option<String>, migration_destination: Option<String>, confirmation: Option<Confirmation>,
    show_archived: bool, notice: Option<&'static str>, pending_ticket: Option<(u64, u64)>,
    fork_points: Option<ForkPoints>, selected_entry: Option<String>, mutation_unknown: bool,
    drag: DragState,
}
pub type SessionsPanel = RustSessionsPanel;
impl EventEmitter<BusinessRequest> for RustSessionsPanel {}
impl EventEmitter<SessionOperationReceipt> for RustSessionsPanel {}
impl RustSessionsPanel {
    pub fn can_dispatch(&self, request: &BusinessRequest) -> bool { self.state.can_dispatch(request) }
    pub fn new(tickets: Rc<Cell<u64>>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| TextareaState::new(window, cx).placeholder("新文件夹或所选项的新名称").auto_grow(1, 2));
        Self { state: BusinessPanelState::new("sessions", tickets), palette: NativePalette::default(), snapshots: BTreeMap::new(), input,
            selected: None, destination: None, migration_destination: None, confirmation: None, show_archived: false, notice: None, pending_ticket: None,
            fork_points: None, selected_entry: None, mutation_unknown: false, drag: DragState::default() }
    }
    pub fn set_scope(&mut self, scope: BusinessScope, cx: &mut Context<Self>) {
        if self.state.scope() != &scope { self.drag.retire(); self.selected = None; self.destination = None; self.migration_destination = None; self.confirmation = None; self.notice = None; self.fork_points = None; self.selected_entry = None; }
        self.state.set_scope(scope); cx.notify();
    }
    pub fn set_palette(&mut self, palette: NativePalette, cx: &mut Context<Self>) { self.palette = palette; cx.notify(); }
    fn current(&self) -> Option<&Snapshot> {
        let target = self.state.scope().target.as_ref()?;
        self.snapshots.get(&(self.state.scope().epoch, target.cwd.clone()))
    }
    pub fn refresh(&mut self, cx: &mut Context<Self>) { self.command_snapshot(cx); }
    pub fn command_snapshot(&mut self, cx: &mut Context<Self>) -> Option<u64> {
        let Some(request) = self.state.request("snapshot", json!({})) else {
            self.notice = Some("会话操作仍在进行，请稍后重新执行命令"); cx.notify(); return None;
        };
        let ticket = request.ticket;
        self.pending_ticket = Some((ticket, self.state.scope().epoch));
        // A failed refresh must leave no cached snapshot eligible for a command.
        if let Some(target) = &self.state.scope().target { self.snapshots.remove(&(self.state.scope().epoch, target.cwd.clone())); }
        self.confirmation = None; cx.emit(request); cx.notify(); Some(ticket)
    }
    /// Slash clone uses the same source confirmation and private effect journal as copy.
    pub fn command_apply(&mut self, kind: &str, argument: &str, cx: &mut Context<Self>) {
        if kind != "clone-session" || !argument.is_empty() || !self.state.scope().active || self.state.busy() || self.mutation_unknown { return; }
        let Some(target) = self.state.scope().target.as_ref() else { return; };
        let Some(path) = target.session_path.clone() else { self.notice = Some("请先选择已保存的真实会话"); cx.notify(); return; };
        let eligible = self.current().is_some_and(|snapshot| snapshot.mutations.contains("copy") && snapshot.sessions.iter().any(|row|
            row.path == path && !row.temporary && !row.deleting && row.identity.as_ref() == target.session_id.as_ref()));
        if !eligible { self.notice = Some("当前会话复制待可用；未发起复制"); cx.notify(); return; }
        self.selected = Some(Item::Session(path));
        self.source_confirm("copy", None, cx);
        if let Some(confirmation) = self.confirmation.take() {
            if confirmation.operation == "copy" && confirmation.scope == *self.state.scope()
                && self.current().is_some_and(|s| s.revision == confirmation.revision) {
                self.source_request("copy", confirmation.change, cx);
            }
        }
    }
    pub fn receive(&mut self, response: &Response, cx: &mut Context<Self>) {
        let Some(reply) = self.state.receive(response) else { return; };
        self.pending_ticket = None;
        if ["copy", "fork", "revert", "rename", "delete", "migrate"].contains(&reply.operation.as_str()) {
            let phase = reply.payload["phase"].as_str();
            let accepted = phase == Some("accepted"); let unknown = phase == Some("unknown");
            let partial = reply.payload["partial"] == true;
            let valid = !reply.error && reply.payload["operation"] == reply.operation
                && matches!(phase, Some("accepted" | "unknown" | "pre-mutation-rejected"));
            if !valid || unknown || partial { self.mutation_unknown = true; }
            let current = valid && reply.current && reply.payload["displayCurrent"] == true
                && reply.payload["selectionEpoch"] == self.state.scope().epoch
                && reply.payload["selectionIntent"] == self.state.scope().selection;
            if valid { cx.emit(SessionOperationReceipt { payload: reply.payload, current }); }
            if !current { cx.notify(); return; }
            self.notice = Some(if !valid || unknown { "实际调用结果未知；操作已隔离，请勿重试。" }
                else if partial { "会话文件已部分变更；后续元数据或 FD 收尾已隔离，请勿重复操作。" }
                else if accepted { "源端口已接受；接管交由根选择 owner。" } else { "变更前拒绝；原会话与草稿保留。" });
            self.fork_points = None; self.selected_entry = None;
            cx.notify(); return;
        }
        if !reply.current { cx.notify(); return; }
        if reply.operation == "forkPoints" {
            self.fork_points = if reply.error { None } else { ForkPoints::parse(&reply.payload) };
            self.selected_entry = None;
            if self.fork_points.is_none() { self.notice = Some("真实 entry 读取失败；分叉与撤销保持停用。"); }
            cx.notify(); return;
        }
        if reply.error { self.notice = Some("整理操作失败；原列表与输入保留，请显式刷新核对。"); cx.notify(); return; }
        let Some(cwd) = self.state.scope().target.as_ref().map(|t| t.cwd.clone()) else { return; };
        let key = (self.state.scope().epoch, cwd.clone());
        match Snapshot::parse(&reply.payload, &cwd) {
            Some(snapshot) if self.snapshots.get(&key).is_none_or(|old| old.revision <= snapshot.revision) => {
                self.drag.sync(self.state.scope(), &snapshot);
                self.snapshots.insert(key, snapshot); self.notice = None;
            },
            _ => self.notice = Some("整理回执无效；原列表保留。"),
        }
        cx.notify();
    }
    /// Only the transport's positive non-admission receipt drains this request.
    pub fn rejected(&mut self, ticket: u64, cx: &mut Context<Self>) {
        if self.pending_ticket.is_none_or(|(own, _)| own != ticket) { return; }
        self.state.rejected(ticket); self.pending_ticket = None;
        self.notice = Some("请求未提交；原列表保留。"); cx.notify();
    }
    pub fn closed(&mut self, epoch: u64, cx: &mut Context<Self>) {
        self.state.owner_closed(epoch);
        if self.pending_ticket.is_some_and(|(_, own_epoch)| own_epoch == epoch) { self.pending_ticket = None; }
        if self.state.scope().epoch == epoch {
            let mut scope = self.state.scope().clone(); scope.active = false; self.state.set_scope(scope);
            self.confirmation = None; self.drag.retire();
        }
        cx.notify();
    }
    pub fn owner_closed(&mut self, epoch: u64, cx: &mut Context<Self>) { self.closed(epoch, cx); }
    fn patch(&mut self, change: Value, confirm: bool, cx: &mut Context<Self>) {
        if self.state.busy() || !self.state.scope().active { return; }
        let Some(snapshot) = self.current() else { return; };
        let revision = snapshot.revision;
        if confirm { self.confirmation = Some(Confirmation { scope: self.state.scope().clone(), revision, change, operation: "patch" }); cx.notify(); return; }
        if let Some(request) = self.state.request("patch", json!({"expectedRevision":revision,"change":change})) {
            self.drag.retire();
            self.pending_ticket = Some((request.ticket, self.state.scope().epoch));
            self.confirmation = None; cx.emit(request); cx.notify();
        }
    }
    fn drop_item(&mut self, drag: &SessionDrag, landing: Landing, cx: &mut Context<Self>) {
        if self.state.busy() || !self.state.scope().active { self.drag.clear(drag); cx.notify(); return; }
        let Some(snapshot) = self.current().cloned() else { self.drag.clear(drag); return; };
        let scope = self.state.scope().clone();
        if let Some(change) = self.drag.consume(drag, &scope, &snapshot, &landing) { self.patch(change, false, cx); }
        cx.notify();
    }
    fn source_request(&mut self, operation: &'static str, args: Value, cx: &mut Context<Self>) {
        if self.mutation_unknown { return; }
        if let Some(request) = self.state.request(operation, args) {
            self.pending_ticket = Some((request.ticket, self.state.scope().epoch));
            self.confirmation = None; cx.emit(request); cx.notify();
        }
    }
    fn source_confirm(&mut self, operation: &'static str, name: Option<String>, cx: &mut Context<Self>) {
        if self.state.busy() || self.mutation_unknown { return; }
        let Some(snapshot) = self.current() else { return; };
        let scope = self.state.scope();
        let Some(target) = scope.target.as_ref() else { return; };
        // A metadata row click never changes root selection or supplies a target.
        if !snapshot.mutations.contains(operation) || !matches!(&self.selected, Some(Item::Session(path)) if target.session_path.as_ref() == Some(path)) { return; }
        let mut args = json!({"selectionEpoch":scope.epoch,"selectionIntent":scope.selection,"confirmed":true});
        if operation == "fork" || operation == "revert" {
            let Some(id) = &self.selected_entry else { return; };
            let Some(points) = &self.fork_points else { return; };
            if !points.points.iter().any(|(entry, _)| entry == id) { return; }
            args["entryId"] = json!(id);
            if operation == "revert" { args["expectedLeafId"] = json!(points.leaf); }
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
            let Ok(now) = SystemTime::now().duration_since(UNIX_EPOCH) else { return; };
            // Display-only folder key; collision is rejected by the original Store.
            let mut value = json!({"type":"createFolder","cwd":snapshot.cwd,"id":format!("native-folder-{}", now.as_nanos()),"name":name});
            if let Some(id) = &self.destination { value["parentId"] = json!(id); } value
        } else { match &self.selected {
            Some(Item::Folder(id)) => json!({"type":"renameFolder","id":id,"name":name}),
            Some(Item::Session(_)) => { self.source_confirm("rename", Some(name), cx); return; },
            None => return,
        } };
        self.patch(change, false, cx);
    }
    fn move_selected(&mut self, cx: &mut Context<Self>) {
        let Some(snapshot) = self.current() else { return; };
        let change = match &self.selected {
            Some(Item::Folder(id)) => {
                let mut value = json!({"type":"moveFolder","id":id});
                if let Some(parent) = &self.destination { value["parentId"] = json!(parent); } value
            },
            Some(Item::Session(path)) => json!({"type":"setSession","cwd":snapshot.cwd,"path":path,"folderId":self.destination}),
            None => return,
        };
        self.patch(change, true, cx);
    }
    fn reorder(&mut self, down: bool, cx: &mut Context<Self>) {
        let Some(snapshot) = self.current() else { return; };
        let Some(selected) = &self.selected else { return; };
        let Some(parent) = snapshot.parent(selected) else { return; };
        let mut items = snapshot.siblings(parent.as_deref());
        let Some(index) = items.iter().position(|item| item == selected) else { return; };
        let next = if down { index.checked_add(1).filter(|i| *i < items.len()) } else { index.checked_sub(1) };
        let Some(next) = next else { return; }; items.swap(index, next);
        let mut change = json!({"type":"reorderItems","cwd":snapshot.cwd,"expectedRevision":snapshot.revision,"items":items.iter().map(Item::wire).collect::<Vec<_>>()});
        if let Some(parent) = parent { change["parentId"] = json!(parent); }
        self.patch(change, false, cx);
    }
}
impl Render for RustSessionsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.palette.colors();
        let mut panel = div().w_full().flex().flex_col().gap_2().p_2().rounded(px(CARD_RADIUS)).border_1().border_color(rgb(c.border))
            .text_size(px(12.)).text_color(rgb(c.text)).bg(rgb(c.panel))
            .child(div().flex().justify_between().child("会话文件夹与归档")
                .child(theme::button("sessions-refresh", "刷新", self.palette).on_click(cx.listener(|this, _, _, cx| this.refresh(cx)))));
        if !self.state.scope().active { return panel.child("选择会话后可整理显示元数据。"); }
        let Some(snapshot) = self.current().cloned() else { return panel.child("请刷新读取整理元数据；读取失败时保留原数据。"); };
        let root_scope = self.state.scope().clone();
        let root_revision = snapshot.revision;
        panel = panel.child(div().id("sessions-worktree-title").p_1().border_1().border_color(rgb(c.border))
            .child(format!("{} · revision {} · 拖到此处归回根级", snapshot.cwd, snapshot.revision))
            .drag_over::<SessionDrag>(move |style, _, _, _| style.border_color(rgb(c.accent)))
            .on_drop(cx.listener(move |this, drag: &SessionDrag, _, cx| {
                if this.state.scope() == &root_scope && this.current().is_some_and(|s| s.revision == root_revision) {
                    this.drop_item(drag, Landing::Into(None), cx);
                } else { this.drag.clear(drag); cx.notify(); }
            })));
        let mut rows = div().flex().flex_col().gap_1();
        for (item, depth) in snapshot.visible() {
            let (label, collapsed) = match &item {
                Item::Folder(id) => { let f = snapshot.folders.iter().find(|f| &f.id == id).unwrap(); (format!("{} {}", if f.collapsed { "▸" } else { "▾" }, f.name), Some((id.clone(), f.collapsed))) },
                Item::Session(path) => (snapshot.sessions.iter().find(|s| &s.path == path).unwrap().title.clone(), None),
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
            // Constant border/handle slots retain row geometry during pending and hover.
            let mut row = div().id(gpui::SharedString::from(format!("sessions-row-{key}"))).relative().flex().items_center().gap_1()
                .border_t_1().border_b_1().border_color(rgb(c.border))
                .when(matches!(hover_landing, Some(Landing::Before(_))), |row| row.child(div().absolute().top_0().left_0().w_full().h(px(1.)).bg(rgb(c.accent))))
                .when(matches!(hover_landing, Some(Landing::After(_))), |row| row.child(div().absolute().bottom_0().left_0().w_full().h(px(1.)).bg(rgb(c.accent))))
                .when(matches!(hover_landing, Some(Landing::Into(_))), |row| row.bg(rgb(c.border)))
                .pl(px((depth.min(12) * 12) as f32))
                .child(gpui::canvas(move |actual, _, _| measured_bounds.set(Some(actual)), |_, _, _, _| {}).absolute().size_full())
                .on_drag_move(cx.listener(move |this, event: &gpui::DragMoveEvent<SessionDrag>, _, cx| {
                    let drag = event.drag(cx).clone();
                    if !event.bounds.contains(&event.event.position) {
                        if this.drag.leave(&drag, &hover_item) { cx.notify(); } return;
                    }
                    if this.state.busy() || this.state.scope() != &hover_scope { return; }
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
                            if this.state.busy() { return; }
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
                .child(theme::button(format!("sessions-select-{key}"), format!("{}{}", if selected { "● " } else { "" }, label.chars().take(200).collect::<String>()), self.palette)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.state.scope() != &scope || this.current().is_none_or(|s| s.revision != revision) { return; }
                        this.selected = Some(selected_item.clone()); this.confirmation = None; cx.notify();
                    })));
            if let Some((id, collapsed)) = collapsed {
                let target = id.clone(); let scope = self.state.scope().clone();
                row = row.child(theme::button(format!("sessions-collapse-{id}"), "折叠/展开", self.palette).on_click(cx.listener(move |this, _, _, cx| {
                    if this.state.scope() == &scope && this.current().is_some_and(|s| s.revision == revision) { this.patch(json!({"type":"setFolderCollapsed","id":target,"collapsed":!collapsed}), false, cx); }
                })));
            }
            rows = rows.child(row);
        }
        panel = panel.child(rows).child(theme::button("sessions-archive-toggle", if self.show_archived { "收起归档" } else { "显示归档" }, self.palette)
            .on_click(cx.listener(|this, _, _, cx| { this.show_archived = !this.show_archived; cx.notify(); })));
        if self.show_archived {
            for session in snapshot.sessions.iter().filter(|s| s.archived) {
                let path = session.path.clone(); let item = Item::Session(path.clone()); let scope = self.state.scope().clone();
                panel = panel.child(div().id(gpui::SharedString::from(format!("sessions-archived-{path}")))
                    .child(theme::button(format!("sessions-archived-select-{path}"), format!("归档 · {}", session.title.chars().take(200).collect::<String>()), self.palette)
                        .on_click(cx.listener(move |this, _, _, cx| { if this.state.scope() == &scope { this.selected = Some(item.clone()); this.confirmation = None; cx.notify(); } }))));
            }
        }
        let focused = self.input.focus_handle(cx).is_focused(window);
        panel = panel.child(InputBase::new("sessions-name").w_full().p_2().border_1().border_color(rgb(c.border)).focused(focused)
            .accessibility_label("文件夹或会话显示名称").child(Textarea::new(&self.input)));
        if self.state.busy() { return panel.child("保存或读取中 · 原列表与草稿保留"); }
        panel = panel.child(div().flex().gap_2()
            .child(theme::button("sessions-create", "新建文件夹", self.palette).on_click(cx.listener(|this, _, window, cx| this.name(true, window, cx))))
            .child(theme::button("sessions-rename", "明确改名", self.palette).on_click(cx.listener(|this, _, window, cx| this.name(false, window, cx))))
            .child(theme::button("sessions-up", "上移", self.palette).on_click(cx.listener(|this, _, _, cx| this.reorder(false, cx))))
            .child(theme::button("sessions-down", "下移", self.palette).on_click(cx.listener(|this, _, _, cx| this.reorder(true, cx)))));
        // Explicit destination controls include root. They do not navigate or select SDK sessions.
        panel = panel.child(format!("归类目标：{}", self.destination.as_deref().unwrap_or("根级")))
            .child(theme::button("sessions-destination-root", "目标：根级", self.palette).on_click(cx.listener(|this, _, _, cx| { this.destination = None; this.confirmation = None; cx.notify(); })));
        for folder in &snapshot.folders {
            let id = folder.id.clone(); let scope = self.state.scope().clone();
            panel = panel.child(theme::button(format!("sessions-destination-{id}"), format!("目标：{}", folder.name), self.palette)
                .on_click(cx.listener(move |this, _, _, cx| { if this.state.scope() == &scope { this.destination = Some(id.clone()); this.confirmation = None; cx.notify(); } })));
        }
        panel = panel.child(theme::button("sessions-move", "归类所选项…", self.palette).on_click(cx.listener(|this, _, _, cx| this.move_selected(cx))));
        match &self.selected {
            Some(Item::Session(path)) => {
                if let Some(session) = snapshot.sessions.iter().find(|s| &s.path == path) {
                    let change = json!({"type":"setSession","cwd":snapshot.cwd,"path":path,"archived":!session.archived});
                    let selected = self.selected.clone(); let scope = self.state.scope().clone(); let revision = snapshot.revision;
                    panel = panel.child(theme::button("sessions-archive", if session.archived { "恢复所选归档…" } else { "归档所选会话…" }, self.palette)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.selected == selected && this.state.scope() == &scope && this.current().is_some_and(|s| s.revision == revision) { this.patch(change.clone(), true, cx); }
                        })));
                }
            },
            Some(Item::Folder(id)) => {
                let change = json!({"type":"deleteFolder","id":id});
                let selected = self.selected.clone(); let scope = self.state.scope().clone(); let revision = snapshot.revision;
                panel = panel.child(theme::button("sessions-delete-folder", "删除文件夹（直属内容提升）…", self.palette)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.selected == selected && this.state.scope() == &scope && this.current().is_some_and(|s| s.revision == revision) { this.patch(change.clone(), true, cx); }
                    })));
            }, None => {},
        }
        if let Some(confirmation) = self.confirmation.clone() {
            let prompt = match confirmation.operation {
                "patch" => "确认修改所选显示分类？".to_owned(),
                "delete" => format!("确认删除当前会话历史？实际项目：{}。项目文件保持原状，草稿由根 owner 保护。", snapshot.cwd),
                "migrate" => format!("确认迁移会话历史？{} → {}。原历史移除，项目文件保持原状。", snapshot.cwd, confirmation.change["destinationCwd"].as_str().unwrap_or("未知")),
                _ => "确认源会话变更？撤销保留旧分支；项目文件保持原状，草稿由根 owner 保护。".to_owned(),
            };
            panel = panel.child(div().flex().gap_2().child(prompt)
                .child(theme::button("sessions-confirm", "确认", self.palette).on_click(cx.listener(move |this, _, _, cx| {
                    if this.state.scope() == &confirmation.scope && this.current().is_some_and(|s| s.revision == confirmation.revision) {
                        if confirmation.operation == "patch" { this.patch(confirmation.change.clone(), false, cx); }
                        else { this.source_request(confirmation.operation, confirmation.change.clone(), cx); }
                    }
                })))
                .child(theme::button("sessions-cancel", "取消", self.palette).on_click(cx.listener(|this, _, _, cx| { this.confirmation = None; cx.notify(); }))));
        }
        if self.mutation_unknown {
            panel = panel.child("会话变更未知 · 本实例保持隔离，刷新保留未知事实。");
        } else if self.state.scope().target.as_ref().is_some_and(|t| matches!(&self.selected, Some(Item::Session(path)) if t.session_path.as_ref() == Some(path))) {
            panel = panel.child("源操作仅作用于根工作区当前真实会话；选择其他行仅整理元数据。");
            for (operation, label) in [("copy", "复制当前会话…"), ("fork", "从所选真实 entry 分叉…"), ("revert", "撤销至所选真实 entry 前…"), ("delete", "删除当前会话历史…") ] {
                if snapshot.mutations.contains(operation) {
                    panel = panel.child(theme::button(format!("sessions-source-{operation}"), label, self.palette)
                        .on_click(cx.listener(move |this, _, _, cx| this.source_confirm(operation, None, cx))));
                }
            }
            if snapshot.mutations.contains("migrate") {
                for (cwd, title) in &snapshot.destinations {
                    let destination = cwd.clone(); let scope = self.state.scope().clone();
                    panel = panel.child(theme::button(format!("sessions-project-{cwd}"), format!("迁移目标：{title} · {cwd}"), self.palette)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.state.scope() == &scope { this.migration_destination = Some(destination.clone()); this.source_confirm("migrate", None, cx); }
                        })));
                }
            }
            if snapshot.mutations.contains("fork") || snapshot.mutations.contains("revert") {
                panel = panel.child(theme::button("sessions-fork-points", "读取真实分叉点", self.palette)
                    .on_click(cx.listener(|this, _, _, cx| this.source_request("forkPoints", json!({}), cx))));
                if let Some(points) = &self.fork_points {
                    for (id, preview) in &points.points {
                        let entry = id.clone(); let scope = self.state.scope().clone();
                        panel = panel.child(theme::button(format!("sessions-entry-{id}"), format!("{} {} · {}", if self.selected_entry.as_ref() == Some(id) { "●" } else { "○" }, id, preview.chars().take(100).collect::<String>()), self.palette)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.state.scope() == &scope { this.selected_entry = Some(entry.clone()); this.confirmation = None; cx.notify(); }
                            })));
                    }
                }
            }
        }
        panel = panel.child(div().text_color(rgb(c.muted)).child("仅已注入真实源端口的操作开放；迁移目标来自已登记项目/工作树。accepted 后按根 owner 收据接管，partial / unknown 保持隔离。"));
        if let Some(notice) = self.notice { panel = panel.child(div().text_color(rgb(c.warm)).child(notice)); }
        panel
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn payload() -> Value { json!({"cwd":"/work","organization":{"version":1,"revision":4,"folders":[{"cwd":"/work","id":"f","name":"Folder"}],"sessions":[{"cwd":"/work","path":"/real-a.jsonl","folderId":"f","archived":true}]},"sessions":[{"cwd":"/work","path":"/real-a.jsonl","title":"A"},{"cwd":"/work","path":"/real-b.jsonl","title":"B"}],"unsupported":["copy","fork","revert","rename","delete","migrate"]}) }
    #[test]
    fn takeover_candidate_requires_current_accepted_exact_scope_and_a_fresh_reserved_revision() {
        let mut scope = BusinessScope { target: Some(crate::conversation_state::ConversationTarget {
            cwd: "/work".into(), session_path: Some("/real-a.jsonl".into()), session_id: Some("a".into()) }), epoch: 9, selection: 4, active: true };
        let mut event = SessionOperationReceipt { current: true, payload: json!({"phase":"accepted","selectionEpoch":9,"selectionIntent":4,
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
    fn delete_effect_requires_typed_null_draft_and_migrate_accepts_actual_destination_cwd() {
        let scope = BusinessScope { target: Some(crate::conversation_state::ConversationTarget {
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
        event.payload["operation"] = json!("copy"); assert!(event.take_candidate(&scope).is_none());
    }
    #[test]
    fn projects_only_discovered_real_rows_and_keeps_archive_folder() {
        let snapshot = Snapshot::parse(&payload(), "/work").unwrap();
        assert_eq!(snapshot.revision, 4); assert_eq!(snapshot.sessions[0].folder.as_deref(), Some("f"));
        assert_eq!(snapshot.visible(), vec![(Item::Session("/real-b.jsonl".into()), 0), (Item::Folder("f".into()), 0)]);
        assert!(snapshot.sessions[0].archived);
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
    fn fork_points_preserve_real_ids_and_reject_duplicate_ids_without_text_guessing() {
        let mut value = json!({"points":[{"entryId":"actual-a","preview":"same"},{"entryId":"actual-b","preview":"same"}],"leafId":"actual-leaf"});
        let parsed = ForkPoints::parse(&value).unwrap();
        assert_eq!(parsed.points[0].0, "actual-a");
        assert_eq!(parsed.points[1].0, "actual-b");
        assert_eq!(parsed.leaf.as_deref(), Some("actual-leaf"));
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
