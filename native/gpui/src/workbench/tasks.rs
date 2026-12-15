//! Current branch tasks and read-only run, history and child-session projections.
#[path = "../child_session_view.rs"]
pub mod child_session_view;
#[path = "tasks/dock.rs"]
mod dock;
#[path = "tasks/editor.rs"]
mod editor;
#[path = "tasks/icons.rs"]
mod icons;
#[cfg(test)]
#[path = "tasks_tests.rs"]
mod tests;

use crate::{
    agent_wire::Response,
    business_wire::{BusinessPanelState, BusinessRequest, BusinessScope},
    conversation_state::ConversationTarget,
    p4_models::panel_style,
    scroll::SmoothScrollHandle,
    theme::NativePalette,
};
use child_session_view::{ChildProjection, ChildRow, ChildSurfaceEvent};
use gpui::{
    Context, Div, ElementId, EventEmitter, FocusHandle, Window, div, prelude::*, px,
    rgb,
};
use gpui_base::Button;
use serde_json::{Value, json};
use std::{
    cell::Cell,
    collections::{BTreeMap, HashSet},
    rc::Rc,
    time::{Duration, Instant},
};

#[derive(Clone, Debug)]
pub struct Dependency {
    pub id: String,
    pub state: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Task {
    pub id: Option<String>,
    pub reason: Option<String>,
    pub dependencies: Vec<Dependency>,
    pub title: String,
    pub state: String,
    pub active_form: Option<String>,
    pub description: Option<String>,
}
impl Task {
    fn label(&self) -> String {
        match &self.id {
            Some(id) => format!("#{id}  {}", self.title),
            None => self.title.clone(),
        }
    }

    fn number(&self) -> Option<Div> {
        let id = self.id.as_deref()?;
        Some(div().flex_none().text_size(px(22.)).line_height(px(26.))
            .font_weight(gpui::FontWeight::SEMIBOLD).child(format!("#{id}")))
    }

    fn accessibility_label(&self) -> String {
        let mut label = format!("{}，{}", task_status(&self.state), self.label());
        if let Some(reason) = &self.reason {
            label.push_str(&format!("，{reason}"));
        }
        for (index, dep) in self.dependencies.iter().enumerate() {
            label.push_str(if index == 0 { "，依赖 #" } else { "、#" });
            label.push_str(&dep.id);
            if let Some(state) = &dep.state {
                label.push_str(&format!("（{}）", task_status(state)));
            }
        }
        label
    }

    fn dependency_row(&self, palette: NativePalette) -> Option<Div> {
        if self.dependencies.is_empty() { return None; }
        Some(div().flex().flex_wrap().items_center().gap_x(px(10.)).gap_y(px(4.))
            .text_size(px(15.)).line_height(px(22.)).text_color(rgb(palette.colors().muted))
            .child("依赖")
            .children(self.dependencies.iter().map(|dep| {
                div().flex().flex_none().items_center().gap(px(3.))
                    .when_some(dep.state.as_deref(), |d, state| d.child(icons::mark(state, palette, 18.)))
                    .child(div().text_size(px(18.)).child(format!("#{}", dep.id)))
            })))
    }
}

#[derive(Clone, Debug)]
pub struct Tool {
    pub name: String,
    pub state: String,
}
#[derive(Clone, Debug)]
pub struct Run {
    pub id: String,
    pub state: String,
    pub total: Option<u64>,
    pub tools: Vec<Tool>,
}
#[derive(Clone, Debug)]
pub struct Child {
    pub id: String,
    pub name: String,
    pub state: String,
    pub revision: u64,
    pub runtime: String,
    pub parent_tool_call: String,
    pub truncated: bool,
    pub deadline: Option<Instant>,
}
impl Child {
    pub fn parse(s: &Value, started: Instant) -> Option<Self> {
        let state = string(&s["status"])?;
        if !matches!(state.as_str(), "starting" | "running" | "cancelling" | "completed" | "failed" | "aborted") {
            return None;
        }
        let deadline = if let Some(ms) = s.get("retentionRemainingMs") {
            Some(started + Duration::from_secs_f64(ms.as_f64()
                .filter(|n| (0.0..=1_800_000.0).contains(n))? / 1000.0))
        } else { None };
        let identity = |v| string(v).filter(|s| !s.is_empty());
        Some(Self {
            id: identity(&s["id"])?, name: string(&s["name"])?, state,
            revision: number(&s["revision"])?, runtime: identity(&s["runtimeId"])?,
            parent_tool_call: identity(&s["parentToolCallId"])?,
            truncated: s["truncated"].as_bool()?, deadline,
        })
    }

    pub fn projection(&self, scope: &BusinessScope, backend: &str, s: &Value) -> Option<ChildProjection> {
        let parent = scope.target.as_ref()?;
        if s["id"] != self.id || s["runtimeId"] != self.runtime || number(&s["revision"]) != Some(self.revision)
            || s["backendId"] != backend || s["cwd"] != parent.cwd
            || s["parentSessionId"].as_str() != parent.session_id.as_deref()
            || s["parentSessionPath"].as_str() != parent.session_path.as_deref()
            || s["parentToolCallId"] != self.parent_tool_call || s["truncated"].as_bool() != Some(self.truncated)
        { return None; }
        let values = s["rows"].as_array()?;
        let mut rows = Vec::with_capacity(values.len());
        let mut ids = HashSet::with_capacity(values.len());
        for row in values {
            let (kind, body) = (string(&row["kind"])?, string(&row["text"])?);
            if !matches!(kind.as_str(), "assistant" | "thinking" | "tool") {
                return None;
            }
            let id = text(&row["id"]).filter(|id| !id.is_empty())?;
            if !ids.insert(id) { return None; }
            let tool_name = if row.get("toolName").is_some() {
                Some(string(&row["toolName"])?)
            } else {
                None
            };
            let state = if row.get("state").is_some() {
                Some(
                    string(&row["state"])
                        .filter(|s| matches!(s.as_str(), "running" | "completed" | "failed"))?,
                )
            } else {
                None
            };
            rows.push(ChildRow {
                id: id.to_owned(),
                kind,
                text: body,
                tool_name,
                state,
            });
        }
        Some(ChildProjection {
            scope: scope.clone(), backend: backend.to_owned(), rows,
            id: self.id.clone(), runtime: self.runtime.clone(), parent_tool_call: self.parent_tool_call.clone(),
            revision: self.revision, name: self.name.clone(), truncated: self.truncated, deadline: self.deadline,
        })
    }
}
#[derive(Clone)]
pub struct Detail {
    pub id: String,
    pub revision: u64,
    pub rows: Vec<ChildRow>,
}
fn text(v: &Value) -> Option<&str> {
    v.as_str().filter(|s| !s.contains('\0'))
}
fn string(v: &Value) -> Option<String> {
    text(v).map(str::to_owned)
}
fn number(v: &Value) -> Option<u64> {
    v.as_u64().filter(|n| *n <= crate::agent_wire::SAFE_INTEGER)
}
pub fn tasks(v: &Value) -> Option<Vec<Task>> {
    let values = v.as_array()?;
    let id = |v: &Value| if v.is_number() { Some(v.to_string()) } else { string(v) };
    let states: BTreeMap<_, _> = values.iter().filter_map(|t| {
        Some((id(&t["id"])?, t["status"].as_str()?))
    }).collect();
    values
        .iter()
        .map(|t| {
            let state = string(&t["status"])?;
            if !matches!(
                state.as_str(),
                "pending" | "in_progress" | "completed" | "deleted" | "waiting" | "blocked" | "cancelled"
            ) {
                return None;
            }
            let dependencies = t["blockedBy"].as_array().into_iter().flatten().filter_map(id)
                .map(|id| Dependency { state: states.get(&id).copied().map(str::to_owned), id })
                .collect();
            Some(Task {
                id: id(&t["id"]),
                reason: string(&t["reason"]).filter(|s| !s.is_empty()),
                dependencies,
                title: string(&t["title"])?,
                state,
                active_form: string(&t["activeForm"]),
                description: string(&t["description"]),
            })
        })
        .collect()
}
pub fn runs(v: &Value) -> Option<Vec<Run>> {
    let values = v.as_array()?;
    values
        .iter()
        .map(|r| {
            let tools = r["tools"].as_array()?;
            Some(Run {
                id: string(&r["id"])?,
                state: string(&r["state"])?,
                total: number(&r["usage"]["total"]),
                tools: tools
                    .iter()
                    .map(|t| {
                        Some(Tool {
                            name: string(&t["name"])?,
                            state: string(&t["state"])?,
                        })
                    })
                    .collect::<Option<Vec<_>>>()?,
            })
        })
        .collect()
}

/// Display state only. Request ownership and actual pending remain in business_wire.
pub struct TaskState {
    pub scope: Option<Value>,
    pub tasks: Option<Vec<Task>>,
    pub task_unknown: bool,
    pub runs_unknown: bool,
    pub runs: Vec<Run>,
    pub persisted_tasks: Option<Vec<Task>>,
    pub persisted_receipt: Option<(String, Option<String>)>,
    pub children: Vec<Child>,
    pub detail: Option<Detail>,
    deadlines: BTreeMap<(String, String), Instant>,
    list_revision: Option<u64>,
    owner: Option<BusinessScope>,
    last_source: Option<Value>,
}
impl Default for TaskState {
    fn default() -> Self {
        Self {
            scope: None,
            tasks: None,
            task_unknown: true,
            runs_unknown: true,
            runs: Vec::new(),
            persisted_tasks: None,
            persisted_receipt: None,
            children: Vec::new(),
            detail: None,
            deadlines: BTreeMap::new(),
            list_revision: None,
            owner: None,
            last_source: None,
        }
    }
}
impl TaskState {
    fn live_task_note(&self) -> Option<&'static str> {
        if !self.task_unknown {
            None
        } else if self.tasks.is_some() {
            Some("既有快照")
        } else {
            self.scope.is_some().then_some("任务数据不可用")
        }
    }

    fn run_window_note(&self) -> Option<&'static str> {
        match (self.runs_unknown, self.runs.is_empty()) {
            (true, false) => Some("既有快照"),
            (true, true) => self.scope.is_some().then_some("运行数据不可用"),
            (false, true) => Some("窗口内暂无运行"),
            (false, false) => None,
        }
    }

    pub fn scope_valid(scope: &BusinessScope, v: &Value) -> bool {
        let Some(t) = &scope.target else {
            return false;
        };
        v["cwd"].as_str() == Some(t.cwd.as_str())
            && v["sessionPath"].as_str() == t.session_path.as_deref()
            && v["sessionId"].as_str() == t.session_id.as_deref()
            && string(&v["backendId"]).is_some_and(|s| !s.is_empty())
            && number(&v["revision"]).is_some()
    }
    pub fn persisted_display(&mut self, scope: &BusinessScope, v: &Value) -> bool {
        let Some(target) = &scope.target else {
            return false;
        };
        if target.session_path.is_none()
            || target.session_id.is_none()
            || v.get("leafId").is_none()
            || v["status"] != "persisted-display"
            || v["target"]["cwd"].as_str() != Some(target.cwd.as_str())
            || v["target"]["sessionPath"].as_str() != target.session_path.as_deref()
            || v["target"]["sessionId"].as_str() != target.session_id.as_deref()
            || number(&v["target"]["selectionRevision"]) != Some(scope.selection)
        {
            return false;
        }
        let Some(revision) = string(&v["sourceRevision"]).filter(|s| {
            s.len() == 68
                && s.starts_with("nh1:")
                && s[4..]
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        }) else {
            return false;
        };
        let leaf = if v["leafId"].is_null() {
            None
        } else {
            let Some(id) = string(&v["leafId"]).filter(|s| !s.is_empty()) else {
                return false;
            };
            Some(id)
        };
        let Some(parsed) = tasks(&v["tasks"]) else {
            return false;
        };
        self.persisted_tasks = Some(parsed);
        self.persisted_receipt = Some((revision, leaf));
        true
    }
    pub fn persisted_snapshot(&mut self, scope: &BusinessScope, v: &Value) -> bool {
        if !scope.active {
            return false;
        }
        if v["status"] != "persisted-display"
            || v["taskState"] != "unavailable"
            || v["runsState"] != "unavailable"
            || v["childrenState"] != "unavailable"
            || !self.persisted_display(scope, &v["persistedDisplay"])
        {
            return false;
        }
        if self.owner.as_ref().is_some_and(|old| {
            old.target != scope.target
                || old.epoch != scope.epoch
                || old.selection != scope.selection
        }) {
            self.tasks = None;
            self.runs.clear();
            self.deadlines.clear();
            self.list_revision = None;
            self.last_source = None;
        }
        self.suspend_live();
        self.owner = Some(scope.clone());
        true
    }
    fn suspend_live(&mut self) {
        self.task_unknown = true;
        self.runs_unknown = true;
        self.scope = None;
        self.detail = None;
        self.children.clear();
    }
    pub fn snapshot(&mut self, scope: &BusinessScope, v: &Value) -> bool {
        if !scope.active || !Self::scope_valid(scope, &v["scope"]) {
            return false;
        }
        if !matches!(v["runsState"].as_str(), Some("available" | "unavailable")) {
            return false;
        }
        let Some(parsed_runs) = runs(&v["runs"]) else {
            return false;
        };
        let parsed_tasks = if v["taskState"] == "available" {
            let Some(parsed) = tasks(&v["tasks"]) else {
                return false;
            };
            Some(parsed)
        } else if v["taskState"] == "unavailable" {
            None
        } else {
            return false;
        };
        let owner_changed = self.owner.as_ref().is_some_and(|old| {
            old.target != scope.target
                || old.epoch != scope.epoch
                || old.selection != scope.selection
        });
        if v.get("persistedDisplay").is_some()
            && !self.persisted_display(scope, &v["persistedDisplay"])
        {
            return false;
        }
        let backend_changed = self
            .last_source
            .as_ref()
            .is_none_or(|old| old["backendId"] != v["scope"]["backendId"]);
        if owner_changed || backend_changed {
            self.tasks = None;
            self.children.clear();
            self.detail = None;
            self.deadlines.clear();
            self.list_revision = None;
        }
        if owner_changed
            || self.last_source.as_ref().is_none_or(|old| {
                backend_changed || old["usageBackendId"] != v["scope"]["usageBackendId"]
            })
        {
            self.runs.clear();
        }
        if owner_changed && v.get("persistedDisplay").is_none() {
            self.persisted_tasks = None;
            self.persisted_receipt = None;
        }
        self.owner = Some(scope.clone());
        self.last_source = Some(v["scope"].clone());
        self.scope = self.last_source.clone();
        self.runs_unknown = v["runsState"] != "available";
        if !self.runs_unknown {
            self.runs = parsed_runs;
        }
        self.task_unknown = parsed_tasks.is_none();
        if parsed_tasks.is_some() {
            self.tasks = parsed_tasks;
        }
        true
    }
    fn current_scope(&self, scope: &BusinessScope, v: &Value) -> bool {
        scope.active
            && self.owner.as_ref().is_some_and(|old| {
                old.target == scope.target
                    && old.epoch == scope.epoch
                    && old.selection == scope.selection
            })
            && Self::scope_valid(scope, &v["scope"])
            && self.scope.as_ref() == Some(&v["scope"])
    }
    pub fn run_detail(&mut self, scope: &BusinessScope, v: &Value) -> bool {
        if !self.current_scope(scope, v) {
            return false;
        }
        let Some(mut parsed) = runs(&Value::Array(vec![v["run"].clone()])) else {
            return false;
        };
        let run = parsed.remove(0);
        if let Some(old) = self.runs.iter_mut().find(|r| r.id == run.id) {
            *old = run;
            true
        } else {
            false
        }
    }
    pub fn child_list(&mut self, scope: &BusinessScope, v: &Value, started: Instant) -> bool {
        if !self.current_scope(scope, v) || v["readOnly"] != true {
            return false;
        }
        let Some(revision) = number(&v["revision"]) else {
            return false;
        };
        if self.list_revision.is_some_and(|old| revision < old) {
            return false;
        }
        let Some(values) = v["sessions"].as_array() else {
            return false;
        };
        let mut parsed = Vec::new();
        let mut deadlines = self.deadlines.clone();
        for s in values {
            if s["backendId"] != v["scope"]["backendId"]
                || s["cwd"] != v["scope"]["cwd"]
                || s["parentSessionPath"] != v["scope"]["sessionPath"]
                || s["parentSessionId"] != v["scope"]["sessionId"]
            {
                return false;
            }
            let Some(mut child) = Child::parse(s, started) else { return false; };
            if parsed.iter().any(|c: &Child| c.id == child.id)
                || self.children.iter().any(|old| old.id == child.id && (old.runtime != child.runtime
                    || old.parent_tool_call != child.parent_tool_call || old.revision > child.revision))
            { return false; }
            let key = (child.runtime.clone(), child.id.clone());
            if let Some(deadline) = child.deadline {
                let previous = deadlines.entry(key.clone()).or_insert(deadline);
                *previous = (*previous).min(deadline);
            }
            child.deadline = deadlines.get(&key).copied();
            parsed.push(child);
        }
        if self.detail.as_ref().is_some_and(|d| {
            !parsed
                .iter()
                .any(|c| c.id == d.id && c.revision == d.revision)
        }) {
            self.detail = None;
        }
        deadlines
            .retain(|(runtime, id), _| parsed.iter().any(|c| c.runtime == *runtime && c.id == *id));
        self.children = parsed;
        self.deadlines = deadlines;
        self.list_revision = Some(revision);
        true
    }
    pub fn child_detail(
        &mut self,
        scope: &BusinessScope,
        v: &Value,
        requested: &Child,
        now: Instant,
    ) -> Option<ChildProjection> {
        if !self.current_scope(scope, v) || v["readOnly"] != true {
            return None;
        }
        let s = &v["session"];
        let child = self.children.iter().find(|c| {
            c.id == requested.id
                && c.runtime == requested.runtime
                && c.revision == requested.revision
                && c.deadline.is_none_or(|d| d > now)
        })?;
        let projection = child.projection(scope, v["scope"]["backendId"].as_str()?, s)?;
        self.detail = Some(Detail {
            id: child.id.clone(),
            revision: child.revision,
            rows: projection.rows.clone(),
        });
        Some(projection)
    }
}

#[derive(Clone, PartialEq, Eq)]
enum Selection {
    Live(usize),
    History(usize),
    Run(String),
}

#[derive(Clone)]
enum Read {
    Snapshot,
    Edit(Value),
    History(ConversationTarget, Rc<()>),
    Children,
    Run(String),
    Child(Child),
}
impl Read {
    fn operation(&self) -> &'static str {
        match self {
            Self::Snapshot => "snapshot",
            Self::Edit(_) => "edit",
            Self::History(..) => "history.read",
            Self::Children => "subagent.list",
            Self::Run(_) => "run.detail",
            Self::Child(_) => "subagent.detail",
        }
    }
    fn args(&self, source: Option<&Value>, selection: u64) -> Option<Value> {
        let id = match self {
            Self::Edit(change) => return Some(json!({"backendId":source?["backendId"], "change":change})),
            Self::Run(id) => id,
            Self::Child(child) => &child.id,
            Self::History(target, _) => return Some(json!({"historyTarget": target.wire(selection)})),
            _ => return Some(json!({})),
        };
        let source = source?;
        Some(json!({"id":id,"backendId":source["backendId"],"revision":source["revision"]}))
    }
}

struct RowHistory {
    target: ConversationTarget,
    title: String,
    generation: Rc<()>,
    initial_pending: bool,
    display: TaskState,
}

pub struct RustTasksPanel {
    menu: Option<editor::Menu>,
    form: Option<editor::Form>,
    transport: BusinessPanelState,
    history: Option<RowHistory>,
    dock: bool,
    snapshot_queued: bool,
    pending: Option<(u64, Instant, Read)>,
    display: TaskState,
    selection: Option<Selection>,
    child: Option<ChildProjection>,
    children_current: bool,
    expiry: Option<gpui::Task<()>>,
    palette: NativePalette,
    notice: Option<&'static str>,
    tree_scroll: SmoothScrollHandle,
    detail_scroll: SmoothScrollHandle,
    child_scroll: SmoothScrollHandle,
    close_focus: FocusHandle,
    focus_child: bool,
}
impl EventEmitter<BusinessRequest> for RustTasksPanel {}
impl EventEmitter<ChildSurfaceEvent> for RustTasksPanel {}

impl RustTasksPanel {
    pub fn new(tickets: Rc<Cell<u64>>, _: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            menu: None, form: None,
            transport: BusinessPanelState::new("tasks", tickets),
            history: None,
            dock: false,
            snapshot_queued: false,
            pending: None,
            display: TaskState::default(),
            selection: None,
            child: None,
            children_current: false,
            expiry: None,
            palette: NativePalette::default(),
            notice: None,
            tree_scroll: Default::default(),
            detail_scroll: Default::default(),
            child_scroll: Default::default(),
            close_focus: cx.focus_handle(),
            focus_child: false,
        }
    }
    pub fn can_dispatch(&self, request: &BusinessRequest) -> bool {
        self.child.is_none() && self.transport.can_dispatch(request)
            && self.pending.as_ref().is_some_and(|(ticket, _, read)| *ticket == request.ticket && match read {
                Read::History(target, generation) => self.history.as_ref().is_some_and(|h|
                    &h.target == target && Rc::ptr_eq(&h.generation, generation)),
                _ => self.history.is_none(),
            })
    }
    pub fn child_surface_open(&self) -> bool {
        self.child.is_some()
    }
    pub fn set_palette(&mut self, palette: NativePalette, cx: &mut Context<Self>) {
        self.palette = palette;
        cx.notify();
    }
    pub fn set_scope(&mut self, scope: BusinessScope, cx: &mut Context<Self>) {
        self.set_presentation(scope, false, cx);
    }
    pub fn set_presentation(&mut self, scope: BusinessScope, dock: bool, cx: &mut Context<Self>) {
        let old = self.transport.scope();
        if old == &scope && self.dock == dock { return; }
        let changed = self.dock != dock || (old.epoch, old.selection, &old.target)
            != (scope.epoch, scope.selection, &scope.target);
        if changed || !scope.active {
            self.menu = None;
            self.dismiss_child(cx);
            self.close_row_history(cx);
        }
        if changed {
            self.form = None;
            self.display = TaskState::default();
            self.children_current = false;
            self.expiry = None;
            self.reset_history_view();
        } else if !scope.active {
            self.tree_scroll.cancel();
            self.detail_scroll.cancel();
        }
        self.dock = dock;
        self.snapshot_queued = false;
        self.transport.set_scope(scope);
        self.refresh_dock(cx);
        cx.notify();
    }
    pub fn refresh_dock(&mut self, cx: &mut Context<Self>) {
        if !self.dock || !self.transport.scope().active { return; }
        self.snapshot_queued = self.transport.busy();
        if !self.snapshot_queued { self.request(Read::Snapshot, cx); }
    }
    pub fn dismiss_child(&mut self, cx: &mut Context<Self>) {
        if let Some(child) = self.child.take() {
            self.child_scroll.cancel();
            self.display.detail = None;
            self.focus_child = false;
            cx.emit(ChildSurfaceEvent::Retired {
                epoch: child.scope.epoch,
                selection: child.scope.selection,
            });
            cx.notify();
        }
    }
    /// Open the persisted branch of an exact catalog row while retaining the
    /// active conversation scope as the workbench transport lease.
    pub fn open_row_history(&mut self, target: ConversationTarget, title: String, cx: &mut Context<Self>) -> bool {
        if !self.transport.scope().active
            || self.transport.scope().target.as_ref().is_none_or(|selected| selected.cwd != target.cwd)
            || self.child.is_some() || target.history_target().is_none() {
            return false;
        }
        let initial_pending = self.transport.busy();
        self.history = Some(RowHistory { target, title, generation: Rc::new(()), initial_pending, display: TaskState::default() });
        self.reset_history_view();
        if !initial_pending {
            self.refresh_row_history(cx);
        }
        cx.notify();
        true
    }

    pub fn row_history_target(&self) -> Option<&ConversationTarget> {
        self.history.as_ref().map(|history| &history.target)
    }

    pub fn retire_row_history(&mut self, cx: &mut Context<Self>) {
        self.close_row_history(cx);
    }

    fn refresh_row_history(&mut self, cx: &mut Context<Self>) {
        if let Some(history) = &self.history {
            self.request(Read::History(history.target.clone(), history.generation.clone()), cx);
        }
    }

    fn start_queued_read(&mut self, cx: &mut Context<Self>) -> bool {
        if self.transport.busy() || !self.transport.scope().active { return false; }
        if std::mem::take(&mut self.snapshot_queued) {
            self.request(Read::Snapshot, cx);
            return true;
        }
        let start = self.history.as_mut().is_some_and(|history| std::mem::take(&mut history.initial_pending));
        if start { self.refresh_row_history(cx); }
        start
    }

    fn reset_history_view(&mut self) {
        self.selection = None;
        self.notice = None;
        self.tree_scroll = Default::default();
        self.detail_scroll = Default::default();
    }

    fn close_row_history(&mut self, cx: &mut Context<Self>) {
        if self.history.take().is_some() {
            self.reset_history_view();
            cx.notify();
        }
    }

    fn request(&mut self, read: Read, cx: &mut Context<Self>) {
        if self.child.is_some() {
            return;
        }
        let Some(args) = read.args(self.display.scope.as_ref(), self.transport.scope().selection) else {
            return;
        };
        if let Some(request) = self.transport.request(read.operation(), args) {
            self.pending = Some((request.ticket, Instant::now(), read));
            self.notice = None;
            cx.emit(request);
            cx.notify();
        }
    }
    pub fn receive(&mut self, response: &Response, cx: &mut Context<Self>) {
        let Some(reply) = self.transport.receive(response) else {
            return;
        };
        let Some((ticket, started, read)) = self.pending.take() else {
            return;
        };
        if let Read::Edit(change) = &read {
            if reply.current && ticket == response.ticket {
                if !reply.error && reply.payload["status"] == "applied" {
                    if matches!(change["action"].as_str(), Some("create" | "update")) { self.form = None; }
                    self.selection = None;
                    self.snapshot_queued = true;
                } else {
                    self.notice = Some("任务操作失败，请检查会话、任务工具和运行模式。");
                }
            }
            self.start_queued_read(cx);
            cx.notify();
            return;
        }
        if self.start_queued_read(cx) || !reply.current || ticket != response.ticket || read.operation() != reply.operation {
            cx.notify();
            return;
        }
        let v = &reply.payload;
        let scope = self.transport.scope().clone();
        if let Read::History(target, generation) = &read {
            if let Some(history) = self.history.as_mut().filter(|h| &h.target == target && Rc::ptr_eq(&h.generation, generation)) {
                let row_scope = BusinessScope { target: Some(target.clone()), ..scope };
                if !reply.error && history.display.persisted_snapshot(&row_scope, v) {
                    self.selection = None;
                    self.notice = None;
                } else {
                    self.notice = Some("历史分支快照未确认；可重试。");
                }
            }
            cx.notify();
            return;
        }
        if self.history.is_some() {
            // A read from the live view can settle after the row browser opens.
            cx.notify();
            return;
        }
        if reply.error {
            self.notice = Some("读取未确认，保留已知快照；可重试。");
            cx.notify();
            return;
        }
        if v["status"] == "unavailable" {
            match read {
                Read::Snapshot => {
                    self.display.suspend_live();
                    self.children_current = false;
                    self.dismiss_child(cx);
                }
                Read::Children => {
                    self.children_current = false;
                }
                _ => {}
            }
            self.notice = Some("所选来源当前不可用；保留已知快照。");
            cx.notify();
            return;
        }
        let accepted = match read {
            Read::Snapshot => {
                let replace_editor = self.display.last_source.as_ref().is_some_and(|old|
                    v["scope"]["backendId"].is_string() && old["backendId"] != v["scope"]["backendId"]);
                let accepted = if v["status"] == "persisted-display" {
                    self.display.persisted_snapshot(&scope, v)
                } else {
                    self.display.snapshot(&scope, v)
                };
                if accepted {
                    self.menu = None;
                    if replace_editor { self.form = None; }
                    self.selection = None;
                    self.children_current = false;
                    if !self.dock && self.display.scope.is_some() {
                        self.request(Read::Children, cx);
                    }
                }
                accepted
            }
            Read::Edit(_) | Read::History(..) => unreachable!("handled independently above"),
            Read::Children => {
                let accepted = self.display.child_list(&scope, v, started);
                self.children_current = accepted;
                accepted
            }
            Read::Run(id) => {
                v["run"]["id"].as_str() == Some(&id) && self.display.run_detail(&scope, v)
            }
            Read::Child(requested) => {
                let now = Instant::now();
                if let Some(mut child) = self.display.child_detail(&scope, v, &requested, now) {
                    // An open snapshot is not subscribed. Even a running child may
                    // settle immediately after this read, so bound local retention.
                    let limit = started + Duration::from_secs(30 * 60);
                    child.deadline = Some(child.deadline.map_or(limit, |d| d.min(limit)));
                    if !child.current(&scope, now) {
                        self.display.detail = None;
                        self.notice = Some("子会话保留期限已结束。");
                        cx.notify();
                        return;
                    }
                    self.tree_scroll.cancel();
                    self.detail_scroll.cancel();
                    self.child_scroll = Default::default();
                    self.focus_child = true;
                    self.child = Some(child.clone());
                    cx.emit(ChildSurfaceEvent::Open(child));
                    true
                } else {
                    false
                }
            }
        };
        self.notice = (!accepted).then_some("快照归属或格式未确认，保留已知内容。");
        self.arm_expiry(cx);
        cx.notify();
    }
    fn arm_expiry(&mut self, cx: &mut Context<Self>) {
        let now = Instant::now();
        if self
            .child
            .as_ref()
            .is_some_and(|p| !p.current(self.transport.scope(), now))
        {
            self.dismiss_child(cx);
            self.notice = Some("子会话保留期限已结束。");
        }
        self.expiry = self
            .display
            .children
            .iter()
            .filter_map(|c| c.deadline)
            .chain(self.child.as_ref().and_then(|c| c.deadline))
            .filter(|d| *d > now)
            .min()
            .map(|deadline| {
                cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(deadline.saturating_duration_since(Instant::now()))
                        .await;
                    let _ = this.update(cx, |this, cx| {
                        this.arm_expiry(cx);
                        cx.notify();
                    });
                })
            });
    }
    pub fn rejected(&mut self, ticket: u64, cx: &mut Context<Self>) {
        self.transport.rejected(ticket);
        if self.pending.as_ref().is_some_and(|p| p.0 == ticket) {
            if let Some((_, _, read)) = self.pending.take() {
                let editing = matches!(read, Read::Edit(_));
                let current = match read {
                    Read::History(target, generation) => self.history.as_ref().is_some_and(|h|
                        h.target == target && Rc::ptr_eq(&h.generation, &generation)),
                    _ => self.history.is_none(),
                };
                if current { self.notice = Some(if editing { "任务操作未送出，可重试。" } else { "读取未送出，可重试。" }); }
                self.start_queued_read(cx);
            }
            cx.notify();
        }
    }
    pub fn closed(&mut self, epoch: u64, cx: &mut Context<Self>) {
        self.transport.owner_closed(epoch);
        if !self.transport.busy() {
            self.pending = None;
        }
        if self.transport.scope().epoch == epoch {
            self.set_scope(
                BusinessScope {
                    target: None,
                    epoch,
                    selection: 0,
                    active: false,
                },
                cx,
            );
        }
        cx.notify();
    }
    pub fn owner_closed(&mut self, epoch: u64, cx: &mut Context<Self>) {
        self.closed(epoch, cx);
    }

    fn select(&mut self, selection: Selection, cx: &mut Context<Self>) {
        if self.child.is_some() || !self.transport.scope().active {
            return;
        }
        self.detail_scroll = Default::default();
        self.selection = Some(selection);
        cx.notify();
    }

    fn history_display(&self) -> &TaskState {
        self.history.as_ref().map_or(&self.display, |h| &h.display)
    }

    fn task_group(&self, history: bool, enabled: bool, cx: &Context<Self>) -> Div {
        let (title, tasks) = if history {
            ("历史分支任务 · 只读", &self.history_display().persisted_tasks)
        } else {
            ("实时任务 · 当前后端", &self.display.tasks)
        };
        let colors = self.palette.colors();
        let mut group = div().flex().flex_col().flex_shrink_0().gap_1().child(title);
        if !history {
            group = group.when_some(self.display.live_task_note(), |d, note| {
                d.child(div().text_color(rgb(colors.muted)).child(note))
            });
        }
        if let Some(tasks) = tasks {
            let progress = dock::Progress::count(tasks);
            group = group.child(progress.caption(self.palette)
                .id(if history { "history-task-summary" } else { "live-task-summary" })
                .role(gpui::Role::Group).aria_label(progress.label()));
            if history || progress.open() {
                for (index, task) in tasks
                    .iter()
                    .enumerate()
                    .filter(|(_, t)| t.state != "deleted")
                {
                    let selection = if history {
                        Selection::History(index)
                    } else {
                        Selection::Live(index)
                    };
                    group = group.child(
                        control_button(
                            (if history { "history-task" } else { "live-task" }, index),
                            self.palette,
                            enabled,
                            self.selection.as_ref() == Some(&selection),
                        )
                        .accessibility_label(task.accessibility_label())
                        .child(div().flex().items_center().min_w_0().gap_2()
                            .child(icons::mark(&task.state, self.palette, icons::SIZE))
                            .children(task.number())
                            .child(div().min_w_0().truncate().child(task.title.clone())))
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.select(selection.clone(), cx)),
                        ),
                    );
                }
            }
        }
        group
    }
}

impl Render for RustTasksPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.palette.colors();
        let now = Instant::now();
        let root = div()
            .id("p4-tasks")
            .w_full()
            .h_full()
            .when(!self.dock, |d| d.max_h(px(640.)))
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .flex()
            .flex_col()
            .gap_2()
            .when(!self.dock, |d| d.p_3())
            .when(self.palette == NativePalette::Contrast, |d| d.bg(rgb(colors.panel)))
            .text_color(rgb(colors.text))
            .text_size(px(13.));
        // Replace only this workbench panel's controls, retaining its state and list scroll.
        if let Some(child) = &self.child {
            if self.focus_child {
                self.close_focus.focus(window, cx);
                self.focus_child = false;
            }
            let close = control("p4-close-child", "关闭只读查看", self.palette, true, false)
                .self_start()
                .track_focus(&self.close_focus)
                .on_click(cx.listener(|this, _, window, cx| {
                    window.blur(cx);
                    this.dismiss_child(cx);
                }));
            return root
                .child(close)
                .child(if child.current(self.transport.scope(), now) {
                    child_session_view::read_only_body(child, &self.child_scroll, self.palette, cx)
                } else {
                    div().child("子会话保留期限已结束。")
                });
        }
        let enabled = self.transport.scope().active;
        let available = enabled && !self.transport.busy();
        if let Some(history) = &self.history {
            return root.child(div().flex().flex_wrap().gap_2().items_center()
                .child(format!("任务历史 · {}", history.title))
                .child(control("row-history-refresh", "刷新只读快照", self.palette, available, false)
                    .on_click(cx.listener(|this, _, _, cx| this.refresh_row_history(cx))))
                .child(control("row-history-close", "返回任务与运行", self.palette, enabled, false)
                    .on_click(cx.listener(|this, _, _, cx| this.close_row_history(cx)))))
                .when_some(self.notice, |d, notice| d.child(div().text_color(rgb(colors.warm)).child(notice)))
                .child(div().flex_1().min_h_0().flex().gap_2()
                    .child(task_column(self.palette, colors.surface, cx)
                        .child(panel_style::scroll_viewport("row-history-tree", &self.tree_scroll, self.palette, cx)
                            .size_full().p_2().child(self.task_group(true, enabled, cx))))
                    .child(task_column(self.palette, colors.background, cx)
                        .child(panel_style::scroll_viewport("row-history-detail", &self.detail_scroll, self.palette, cx)
                            .size_full().p_2().child(self.render_detail()))));
        }
        if self.dock {
            return root.child(self.dock_page(window, cx));
        }
        let refresh = control(
            "p4-tasks-refresh",
            "刷新只读快照",
            self.palette,
            available,
            false,
        )
        .on_click(cx.listener(|this, _, _, cx| this.request(Read::Snapshot, cx)));
        let mut tree = panel_style::scroll_viewport("task-tree", &self.tree_scroll, self.palette, cx)
            .size_full()
            .min_h_0()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_3()
            .p_2()
            .child(self.task_group(false, enabled, cx))
            .child(self.task_group(true, enabled, cx));
        let mut runs = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap_1()
            .child("运行 · 当前后端有限窗口")
            .when_some(self.display.run_window_note(), |d, note| d.child(note));
        for run in &self.display.runs {
            let id = run.id.clone();
            let selection = Selection::Run(id.clone());
            runs = runs.child(
                control(
                    (
                        ElementId::from("task-run"),
                        gpui::SharedString::from(id.clone()),
                    ),
                    format!("{} · {}", run.state, run.id),
                    self.palette,
                    enabled,
                    self.selection.as_ref() == Some(&selection),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.select(selection.clone(), cx);
                    if !this.display.runs_unknown {
                        this.request(Read::Run(id.clone()), cx);
                    }
                })),
            );
        }
        tree = tree.child(runs);
        let mut children = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap_1()
            .child("子会话 · 临时只读");
        let listed: Vec<_> = self
            .display
            .children
            .iter()
            .filter(|c| c.deadline.is_none_or(|d| d > now))
            .collect();
        if listed.is_empty() {
            if self.children_current {
                children = children.child("暂无保留的子会话");
            }
        } else if !self.children_current {
            children = children.child("既有快照");
        }
        for child in listed {
            let child = child.clone();
            children = children.child(
                control(
                    (
                        ElementId::from("task-child"),
                        gpui::SharedString::from(child.id.clone()),
                    ),
                    format!("{} · {}", child.state, child.name),
                    self.palette,
                    available && self.children_current,
                    false,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.children_current && child.deadline.is_none_or(|d| d > Instant::now()) {
                        this.request(Read::Child(child.clone()), cx);
                    }
                })),
            );
        }
        tree = tree.child(children);
        let detail = panel_style::scroll_viewport("task-detail", &self.detail_scroll, self.palette, cx)
            .size_full()
            .min_h_0()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            .child(self.render_detail());
        root.child(
            div()
                .flex_shrink_0()
                .flex()
                .flex_wrap()
                .gap_2()
                .items_center()
                .child("任务与运行")
                .child(refresh),
        )
        .when_some(self.notice, |d, notice| {
            d.child(
                div()
                    .flex_shrink_0()
                    .text_color(rgb(colors.warm))
                    .child(notice),
            )
        })
        .child(
            div()
                .flex_1()
                .min_h_0()
                .min_w_0()
                .flex()
                .gap_2()
                .child(task_column(self.palette, colors.surface, cx).child(tree))
                .child(task_column(self.palette, colors.background, cx).child(detail)),
        )
    }
}

impl RustTasksPanel {
    fn render_detail(&self) -> Div {
        let detail = div().flex().flex_col().flex_shrink_0().gap_2();
        match &self.selection {
            Some(Selection::Live(i) | Selection::History(i)) => {
                let history = matches!(self.selection, Some(Selection::History(_)));
                let (label, tasks) = if history {
                    ("历史任务详情 · 分支快照", &self.history_display().persisted_tasks)
                } else if self.display.task_unknown {
                    ("实时任务详情 · 既有快照", &self.display.tasks)
                } else {
                    ("实时任务详情 · 当前后端", &self.display.tasks)
                };
                if let Some(task) = tasks.as_ref().and_then(|t| t.get(*i)) {
                    return detail
                        .child(label)
                        .child(div().id("task-detail-title").role(gpui::Role::Group)
                            .aria_label(task.accessibility_label()).flex().items_start().gap_2()
                            .child(icons::mark(&task.state, self.palette, icons::SIZE))
                            .children(task.number())
                            .child(div().min_w_0().whitespace_normal().child(task.title.clone())))
                        .when_some(task.reason.clone(), |d, text| d.child(text))
                        .children(task.dependency_row(self.palette))
                        .when_some(task.active_form.clone().filter(|_| task.state == "in_progress"), |d, text| d.child(text))
                        .when_some(task.description.clone(), |d, text| d.child(text));
                }
            }
            Some(Selection::Run(id)) => {
                if let Some(run) = self.display.runs.iter().find(|r| r.id == *id) {
                    return detail
                        .child(if self.display.runs_unknown {
                            "运行详情 · 既有快照"
                        } else {
                            "运行详情 · 当前后端有限窗口"
                        })
                        .child(run.id.clone())
                        .child(run.state.clone())
                        .child(
                            run.total
                                .map_or_else(|| "Token：待确认".into(), |n| format!("Token：{n}")),
                        )
                        .children(
                            run.tools.iter().map(|t| {
                                div().child(format!("工具记录 · {} · {}", crate::history_projection::display_tool_name(&t.name), t.state))
                            }),
                        );
                }
            }
            None => {}
        }
        detail
    }
}

fn task_column(palette: NativePalette, solid: u32, cx: &gpui::App) -> Div {
    // Keep the material fixed to the viewport, outside its scrolling children.
    panel_style::raised(div().flex_1().min_w_0().min_h_0(), palette, solid, 8., cx)
}

fn task_status(state: &str) -> &'static str {
    match state {
        "pending" => "待处理",
        "in_progress" => "进行中",
        "blocked" => "受阻",
        "waiting" => "等待确认",
        "cancelled" => "已取消",
        "completed" => "已完成",
        _ => "已删除",
    }
}

fn control(
    id: impl Into<ElementId>,
    label: impl Into<gpui::SharedString>,
    palette: NativePalette,
    enabled: bool,
    selected: bool,
) -> Button {
    let label = label.into();
    control_button(id, palette, enabled, selected)
        .accessibility_label(label.clone())
        .child(div().min_w_0().truncate().child(label))
}

fn control_button(
    id: impl Into<ElementId>,
    palette: NativePalette,
    enabled: bool,
    selected: bool,
) -> Button {
    let colors = palette.colors();
    Button::new(id)
        .tab_stop(enabled)
        .disabled(!enabled)
        .min_w_0()
        .max_w(gpui::relative(1.))
        .flex_shrink_0()
        .px_2()
        .py_1()
        .rounded(px(6.))
        .border_0()
        .when(palette == NativePalette::Contrast, |b| {
            b.border_1().border_color(rgb(colors.border)).bg(rgb(colors.panel))
        })
        .when(selected, |b| b.bg(panel_style::highlight(palette, 0.24)))
        .when(selected && palette == NativePalette::Contrast, |b| {
            b.font_weight(gpui::FontWeight::BOLD)
        })
        .text_color(rgb(if enabled { colors.text } else { colors.muted }))
        .focus_visible(|style| style.underline())
}
