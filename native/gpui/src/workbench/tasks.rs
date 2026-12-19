//! Current branch tasks and read-only run, history and child-session projections.
#[path = "../child_session_view.rs"]
pub mod child_session_view;
#[path = "tasks/dock.rs"]
mod dock;
#[path = "tasks/editor.rs"]
mod editor;
#[path = "tasks/icons.rs"]
mod icons;
#[path = "tasks/state.rs"]
mod state;
#[path = "tasks/view.rs"]
mod view;
#[cfg(test)]
#[path = "tasks/tests.rs"]
mod tests;

pub use state::{Child, Dependency, Detail, Run, Task, TaskState, Tool, runs, tasks};

use crate::{
    agent_wire::Response,
    business_wire::{BusinessPanelState, BusinessRequest, BusinessScope},
    conversation_state::ConversationTarget,
    p4_models::panel_style,
    scroll::SmoothScrollHandle,
    theme::NativePalette,
};
use child_session_view::{ChildProjection, ChildSurfaceEvent};
use gpui::{
    Context, Div, ElementId, EventEmitter, FocusHandle, Window, div, prelude::*, px,
    rgb,
};
use gpui_base::Button;
use serde_json::{Value, json};
use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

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
        let changed = self.dock != dock || !old.same_selection(&scope);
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
