//! Read-only P4 facts. No prompt, session navigation, image decode or stop API.
#[cfg(test)]
#[path = "p4_tasks_tests.rs"]
mod tests;
#[path = "child_session_view.rs"]
pub mod child_session_view;
use child_session_view::{ChildProjection, ChildSurfaceEvent, ChildRow};
use std::{cell::Cell, collections::BTreeMap, rc::Rc, time::{Duration, Instant}};
use gpui::{div, prelude::*, px, rgb, Context, EventEmitter, Window};
use serde_json::{json, Value};
use crate::{agent_wire::Response, business_wire::{BusinessPanelState, BusinessRequest, BusinessScope}, theme::{self, NativePalette, CARD_RADIUS}};

#[derive(Clone)]
struct Task { title: String, state: String }
#[derive(Clone)]
struct Tool { name: String, state: String }
#[derive(Clone)]
struct Run { id: String, state: String, total: Option<u64>, tools: Vec<Tool> }
#[derive(Clone)]
struct Child { id: String, name: String, state: String, revision: u64, runtime: String, parent_tool_call: String, truncated: bool, deadline: Option<Instant> }
struct Detail { id: String, revision: u64, rows: Vec<ChildRow> }
fn string(v: &Value, max: usize) -> Option<String> { v.as_str().filter(|s| s.len() <= max && !s.contains('\0')).map(str::to_owned) }
fn number(v: &Value) -> Option<u64> { v.as_u64().filter(|n| *n <= 9_007_199_254_740_991) }
fn tasks(v: &Value) -> Option<Vec<Task>> {
    v.as_array()?.iter().map(|t| {
        let state = string(&t["status"], 32)?;
        if !matches!(state.as_str(), "pending" | "in_progress" | "completed" | "deleted") { return None; }
        Some(Task { title: string(&t["title"], 2048)?, state })
    }).collect()
}
fn runs(v: &Value) -> Option<Vec<Run>> {
    let values = v.as_array()?; if values.len() > 50 { return None; }
    values.iter().map(|r| {
        let tools = r["tools"].as_array()?; if tools.len() > 200 { return None; }
        Some(Run { id: string(&r["id"], 512)?, state: string(&r["state"], 32)?, total: number(&r["usage"]["total"]),
            tools: tools.iter().map(|t| Some(Tool { name: string(&t["name"], 1024)?, state: string(&t["state"], 32)? })).collect::<Option<Vec<_>>>()? })
    }).collect()
}

pub struct RustTasksPanel {
    transport: BusinessPanelState, palette: NativePalette, scope: Option<Value>, tasks: Option<Vec<Task>>, task_unknown: bool, runs_unknown: bool, runs: Vec<Run>,
    persisted_tasks: Option<Vec<Task>>, persisted_receipt: Option<(String, Option<String>)>,
    children: Vec<Child>, detail: Option<Detail>, expanded_run: Option<String>, notice: Option<&'static str>,
    deadlines: BTreeMap<String, Instant>, request_started: Option<Instant>, list_revision: Option<u64>, requested_child: Option<Child>,
}
impl EventEmitter<BusinessRequest> for RustTasksPanel {}
impl EventEmitter<ChildSurfaceEvent> for RustTasksPanel {}
impl RustTasksPanel {
    pub fn can_dispatch(&self, request: &BusinessRequest) -> bool { self.transport.can_dispatch(request) }
    pub fn new(tickets: Rc<Cell<u64>>, _window: &mut Window, _cx: &mut Context<Self>) -> Self {
        Self { transport: BusinessPanelState::new("tasks", tickets), palette: NativePalette::default(), scope: None,
            persisted_tasks: None, persisted_receipt: None, tasks: None, task_unknown: true, runs_unknown: true, runs: Vec::new(), children: Vec::new(), detail: None, expanded_run: None, notice: None, deadlines: BTreeMap::new(), request_started: None, list_revision: None, requested_child: None }
    }
    pub fn set_palette(&mut self, palette: NativePalette, cx: &mut Context<Self>) { self.palette = palette; cx.notify(); }
    pub fn set_scope(&mut self, scope: BusinessScope, cx: &mut Context<Self>) {
        let old = self.transport.scope().clone();
        let changed = old.target != scope.target || old.epoch != scope.epoch || old.selection != scope.selection;
        self.transport.set_scope(scope);
        if changed {
            cx.emit(ChildSurfaceEvent::Retired { epoch: old.epoch, selection: old.selection });
            self.requested_child = None; self.persisted_tasks = None; self.persisted_receipt = None; self.scope = None; self.tasks = None; self.task_unknown = true; self.runs_unknown = true; self.runs.clear(); self.children.clear(); self.detail = None; self.deadlines.clear(); self.list_revision = None; self.expanded_run = None; self.notice = None; }
        cx.notify();
    }
    fn request(&mut self, operation: &str, args: Value, cx: &mut Context<Self>) {
        if let Some(request) = self.transport.request(operation, args) { self.request_started = Some(Instant::now()); cx.emit(request); cx.notify(); }
    }
    fn scope_valid(&self, v: &Value) -> bool {
        let Some(t) = &self.transport.scope().target else { return false; };
        v["cwd"].as_str() == Some(t.cwd.as_str()) && v["sessionPath"].as_str() == t.session_path.as_deref()
            && v["sessionId"].as_str() == t.session_id.as_deref() && string(&v["backendId"], 512).is_some_and(|s| !s.is_empty())
            && number(&v["revision"]).is_some()
    }
    pub fn receive(&mut self, response: &Response, cx: &mut Context<Self>) {
        let Some(reply) = self.transport.receive(response) else { return; };
        let started = self.request_started.take().unwrap_or_else(Instant::now);
        if !reply.current { cx.notify(); return; }
        let v = reply.payload;
        if !reply.error && reply.operation == "snapshot" && v["status"] == "persisted-display" {
            let valid = v["taskState"] == "unavailable" && v["runsState"] == "unavailable" && v["childrenState"] == "unavailable"
                && self.persisted_display(&v["persistedDisplay"]);
            if valid {
                // No backend facts are synthesized by a historical display.
                self.task_unknown = true; self.runs_unknown = true; self.scope = None; self.detail = None; self.children.clear();
                cx.emit(ChildSurfaceEvent::Retired { epoch: self.transport.scope().epoch, selection: self.transport.scope().selection });
            }
            self.notice = if valid { None } else { Some("历史任务快照未确认，保留旧内容。") };
            cx.notify(); return;
        }
        if v["status"] == "unavailable" {
            if reply.operation == "snapshot" {
                self.scope = None; self.detail = None; self.children.clear();
                cx.emit(ChildSurfaceEvent::Retired { epoch: self.transport.scope().epoch, selection: self.transport.scope().selection });
            }
            if reply.operation == "subagent.detail" { self.requested_child = None; }
            self.notice = Some("当前后端/保留来源 unavailable；子会话仅读既有内存快照。"); cx.notify(); return;
        }
        if reply.error || !self.scope_valid(&v["scope"]) {
            self.notice = Some("读取未确认，保留已知快照；可重试。"); cx.notify(); return;
        }
        if reply.operation == "snapshot" && self.scope.as_ref().is_some_and(|old| old["backendId"] != v["scope"]["backendId"]) {
            cx.emit(ChildSurfaceEvent::Retired { epoch: self.transport.scope().epoch, selection: self.transport.scope().selection });
        }
        if reply.operation != "snapshot" && self.scope.as_ref() != Some(&v["scope"]) {
            self.notice = Some("所属后端已变化，请刷新任务快照。"); cx.notify(); return;
        }
        let accepted = match reply.operation.as_str() {
            "snapshot" => self.snapshot(&v),
            "subagent.list" => self.child_list(&v, started),
            "subagent.detail" => {
                let accepted = self.child_detail(&v);
                if accepted {
                    if let (Some(child), Some(detail)) = (self.requested_child.as_ref(), self.detail.as_ref()) {
                        cx.emit(ChildSurfaceEvent::Open(ChildProjection { scope: self.transport.scope().clone(),
                            backend: v["scope"]["backendId"].as_str().unwrap().into(), id: child.id.clone(), runtime: child.runtime.clone(),
                            parent_tool_call: child.parent_tool_call.clone(), revision: detail.revision, name: child.name.clone(),
                            rows: detail.rows.clone(), truncated: child.truncated, deadline: child.deadline }));
                    }
                }
                self.requested_child = None;
                accepted
            },
            "run.detail" => {
                if let Some(mut parsed) = runs(&json!([v["run"].clone()])) {
                    let run = parsed.remove(0);
                    if let Some(old) = self.runs.iter_mut().find(|r| r.id == run.id) { *old = run; true } else { false }
                } else { false }
            },
            _ => false,
        };
        self.notice = if accepted { None } else { Some("快照格式未确认，保留旧内容。") };
        if accepted && reply.operation == "snapshot" { self.request("subagent.list", json!({}), cx); }
        if accepted { self.arm_deadline(cx); }
        cx.notify();
    }
    fn arm_deadline(&self, cx: &mut Context<Self>) {
        // Original monotonic deadlines survive reads, including list refreshes.
        let now = Instant::now();
        if let Some(deadline) = self.children.iter().filter_map(|c| c.deadline).filter(|d| *d > now).min() {
            let epoch = self.transport.scope().epoch;
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(deadline.saturating_duration_since(now)).await;
                let _ = this.update(cx, |this, cx| {
                    if this.transport.scope().epoch == epoch {
                        if this.detail.as_ref().is_some_and(|d| !this.children.iter().any(|c| c.id == d.id && c.revision == d.revision && c.deadline.is_none_or(|deadline| deadline > Instant::now()))) { this.detail = None; }
                        this.arm_deadline(cx); cx.notify();
                    }
                });
            }).detach();
        }
    }
    fn persisted_display(&mut self, v: &Value) -> bool {
        let Some(target) = &self.transport.scope().target else { return false; };
        if target.session_path.is_none() || target.session_id.is_none() || v.get("leafId").is_none()
            || v["status"] != "persisted-display" || v["target"]["cwd"].as_str() != Some(target.cwd.as_str())
            || v["target"]["sessionPath"].as_str() != target.session_path.as_deref()
            || v["target"]["sessionId"].as_str() != target.session_id.as_deref()
            || number(&v["target"]["selectionRevision"]) != Some(self.transport.scope().selection) { return false; }
        let Some(revision) = string(&v["sourceRevision"], 68).filter(|s| s.len() == 68 && s.starts_with("nh1:") && s[4..].bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())) else { return false; };
        let leaf = if v["leafId"].is_null() { None } else {
            let Some(id) = string(&v["leafId"], 2048).filter(|s| !s.is_empty()) else { return false; }; Some(id)
        };
        let Some(parsed) = tasks(&v["tasks"]) else { return false; };
        self.persisted_tasks = Some(parsed); self.persisted_receipt = Some((revision, leaf)); true
    }
    fn snapshot(&mut self, v: &Value) -> bool {
        let Some(parsed_runs) = runs(&v["runs"]) else { return false; };
        let tasks = if v["taskState"] == "available" {
            let Some(parsed) = tasks(&v["tasks"]) else { return false; };
            Some(parsed)
        } else if v["taskState"] == "unavailable" { None } else { return false; };
        if v.get("persistedDisplay").is_some() && !self.persisted_display(&v["persistedDisplay"]) { return false; }
        if self.scope.as_ref().is_some_and(|old| old["backendId"] != v["scope"]["backendId"]) {
            self.tasks = None; self.children.clear(); self.detail = None; self.deadlines.clear(); self.list_revision = None;
        }
        self.scope = Some(v["scope"].clone());
        self.runs_unknown = v["runsState"] != "available";
        if !self.runs_unknown { self.runs = parsed_runs; }
        self.task_unknown = tasks.is_none();
        if tasks.is_some() { self.tasks = tasks; }
        true
    }
    fn child_list(&mut self, v: &Value, started: Instant) -> bool {
        if v["readOnly"] != true { return false; }
        let Some(revision) = number(&v["revision"]) else { return false; };
        if self.list_revision.is_some_and(|old| revision < old) { return false; }
        let Some(values) = v["sessions"].as_array() else { return false; }; if values.len() > 256 { return false; }
        let mut parsed = Vec::new(); let mut deadlines = self.deadlines.clone();
        for s in values {
            if s["backendId"] != v["scope"]["backendId"] || s["cwd"] != v["scope"]["cwd"]
                || s["parentSessionPath"] != v["scope"]["sessionPath"] || s["parentSessionId"] != v["scope"]["sessionId"] { return false; }
            let (Some(id), Some(name), Some(state), Some(revision), Some(runtime)) = (string(&s["id"], 512), string(&s["name"], 1024), string(&s["status"], 32), number(&s["revision"]), string(&s["runtimeId"], 512)) else { return false; };
            let Some(parent_tool_call) = string(&s["parentToolCallId"], 512).filter(|s| !s.is_empty()) else { return false; };
            if parsed.iter().any(|c: &Child| c.id == id) || self.children.iter().any(|old| old.id == id && (old.runtime != runtime || old.parent_tool_call != parent_tool_call || old.revision > revision)) { return false; }
            let key = format!("{}:{}", runtime, id);
            let deadline = if s.get("retentionRemainingMs").is_some() {
                let Some(ms) = s["retentionRemainingMs"].as_f64().filter(|n| n.is_finite() && *n >= 0.0 && *n <= 1_800_000.0) else { return false; };
                // Request start is conservative: transit/queue time never renews TTL.
                let proposed = started + Duration::from_secs_f64(ms / 1000.0);
                let deadline = deadlines.entry(key).or_insert(proposed); *deadline = (*deadline).min(proposed); Some(*deadline)
            } else { deadlines.get(&key).copied() };
            let Some(truncated) = s["truncated"].as_bool() else { return false; };
            if !matches!(state.as_str(), "starting" | "running" | "cancelling" | "completed" | "failed" | "aborted") || id.is_empty() || runtime.is_empty() { return false; }
            parsed.push(Child { id, name, state, revision, runtime, parent_tool_call, truncated, deadline });
        }
        if self.detail.as_ref().is_some_and(|d| !parsed.iter().any(|c| c.id == d.id && c.revision == d.revision)) { self.detail = None; }
        deadlines.retain(|key, _| parsed.iter().any(|c| *key == format!("{}:{}", c.runtime, c.id)));
        self.children = parsed; self.deadlines = deadlines; self.list_revision = Some(revision); true
    }
    fn child_detail(&mut self, v: &Value) -> bool {
        if v["readOnly"] != true { return false; }
        let s = &v["session"];
        let Some(requested) = self.requested_child.as_ref() else { return false; };
        let Some(child) = self.children.iter().find(|c| c.id == requested.id && c.runtime == requested.runtime && c.revision == requested.revision && s["id"].as_str() == Some(c.id.as_str()) && s["runtimeId"].as_str() == Some(c.runtime.as_str()) && number(&s["revision"]) == Some(c.revision) && c.deadline.is_none_or(|d| d > Instant::now())) else { return false; };
        if s["backendId"] != v["scope"]["backendId"] || s["cwd"] != v["scope"]["cwd"]
            || s["parentSessionPath"] != v["scope"]["sessionPath"] || s["parentSessionId"] != v["scope"]["sessionId"]
            || s["parentToolCallId"].as_str() != Some(child.parent_tool_call.as_str()) || s["truncated"].as_bool() != Some(child.truncated) { return false; }
        let Some(values) = s["rows"].as_array() else { return false; }; if values.len() > 200 { return false; }
        let mut bytes = 0usize; let mut rows = Vec::new();
        for row in values {
            let (Some(kind), Some(body)) = (string(&row["kind"], 16), string(&row["text"], 256 * 1024)) else { return false; };
            if !matches!(kind.as_str(), "assistant" | "thinking" | "tool") { return false; }
            bytes = bytes.saturating_add(body.len()); if bytes > 256 * 1024 { return false; }
            let Some(id) = string(&row["id"], 2048).filter(|id| !id.is_empty()) else { return false; };
            if rows.iter().any(|old: &ChildRow| old.id == id) { return false; }
            let tool_name = if row.get("toolName").is_some() { let Some(name) = string(&row["toolName"], 1024) else { return false; }; Some(name) } else { None };
            let state = if row.get("state").is_some() { let Some(state) = string(&row["state"], 32).filter(|s| matches!(s.as_str(), "running" | "completed" | "failed")) else { return false; }; Some(state) } else { None };
            rows.push(ChildRow { id, kind, text: body, tool_name, state });
        }
        self.detail = Some(Detail { id: child.id.clone(), revision: child.revision, rows }); true
    }
    pub fn rejected(&mut self, ticket: u64, cx: &mut Context<Self>) { self.transport.rejected(ticket); self.notice = Some("读取未送出，可重试。"); cx.notify(); }
    pub fn closed(&mut self, epoch: u64, cx: &mut Context<Self>) {
        self.transport.owner_closed(epoch);
        if self.transport.scope().epoch == epoch {
            let mut scope = self.transport.scope().clone(); scope.active = false; self.transport.set_scope(scope);
            self.persisted_tasks = None; self.persisted_receipt = None;
            cx.emit(ChildSurfaceEvent::Retired { epoch, selection: self.transport.scope().selection });
            self.requested_child = None; self.list_revision = None;
            self.detail = None; self.children.clear(); self.tasks = None; self.runs.clear(); self.scope = None;
            self.task_unknown = true; self.runs_unknown = true;
        }
        cx.notify();
    }
    pub fn owner_closed(&mut self, epoch: u64, cx: &mut Context<Self>) { self.closed(epoch, cx); }
}
impl Render for RustTasksPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.palette.colors(); let busy = self.transport.busy();
        let mut root = div().id("p4-tasks").flex().flex_col().gap_2().p_3().rounded(px(CARD_RADIUS)).bg(rgb(c.panel)).text_color(rgb(c.text))
            .child(div().child("任务与运行 · 当前后端有限窗口"))
            .child(theme::button("p4-tasks-refresh", "刷新只读快照", self.palette).disabled(busy || !self.transport.scope().active)
                .on_click(cx.listener(|this, _, _, cx| this.request("snapshot", json!({}), cx))));
        if let Some(notice) = self.notice { root = root.child(div().text_color(rgb(c.warm)).child(notice)); }
        if let Some(tasks) = &self.persisted_tasks {
            root = root.child("历史分支快照 · 仅显示，与实时任务独立");
            if tasks.is_empty() { root = root.child("历史任务已清空"); }
            for task in tasks.iter().filter(|t| t.state != "deleted") { root = root.child(format!("{} · {}", task.state, task.title)); }
        }
        if self.task_unknown { root = root.child("实时任务快照待确认；已知内容保留"); }
        if self.runs_unknown { root = root.child("运行来源待确认；已知内容保留"); }
        if let Some(tasks) = &self.tasks {
            let completed = tasks.iter().filter(|t| t.state == "completed").count();
            let visible = tasks.iter().any(|t| matches!(t.state.as_str(), "pending" | "in_progress"));
            let label = if self.task_unknown { "既有实时快照（当前待确认）" } else { "实时任务权威快照" };
            root = root.child(format!("{label} · 任务进度 {completed}/{}", tasks.len()));
            if visible { for task in tasks.iter().filter(|t| t.state != "deleted") { root = root.child(format!("{} · {}", task.state, task.title)); } }
        }
        for (index, run) in self.runs.iter().enumerate() {
            let id = run.id.clone(); let expanded = self.expanded_run.as_ref() == Some(&id);
            let scope = self.scope.clone();
            root = root.child(theme::button(format!("p4-run-{index}"), format!("{} · {} · {} tokens", run.id, run.state, run.total.map(|n| n.to_string()).unwrap_or_else(|| "待确认".into())), self.palette)
                .disabled(busy || self.scope.is_none()).on_click(cx.listener(move |this, _, _, cx| {
                    if this.expanded_run.as_ref() == Some(&id) { this.expanded_run = None; }
                    else { this.expanded_run = Some(id.clone()); if let Some(s) = &scope { this.request("run.detail", json!({"id":id,"backendId":s["backendId"],"revision":s["revision"]}), cx); } }
                    cx.notify();
                })));
            if expanded { for tool in &run.tools { root = root.child(format!("工具尝试 · {} · {}", tool.name, tool.state)); } }
        }
        root = root.child("子代理 · 只读临时投影");
        for (index, child) in self.children.iter().enumerate().filter(|(_, c)| c.deadline.is_none_or(|d| d > Instant::now())) {
            let id = child.id.clone(); let scope = self.scope.clone(); let captured_child = child.clone();
            root = root.child(theme::button(format!("p4-child-{index}"), format!("{} · {}", child.name, child.state), self.palette).disabled(busy || self.scope.is_none())
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(s) = &scope {
                        this.requested_child = Some(captured_child.clone());
                        this.request("subagent.detail", json!({"id":id,"backendId":s["backendId"],"revision":s["revision"]}), cx);
                    }
                })));
            // Details are emitted into the independent Root read-only surface.
            // This list never embeds child bodies beside the live parent composer.
        }
        root
    }
}
