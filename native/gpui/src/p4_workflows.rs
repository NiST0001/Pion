//! P4 explicit-intent verification/workflow panel. Constructors and scope changes are inert.
use std::{cell::Cell, rc::Rc};
use gpui::{div, prelude::*, px, rgb, Context, Entity, EntityInputHandler, EventEmitter, Window};
use gpui_base::input::{InputBase, Textarea, TextareaState};
use serde_json::{json, Value};
use crate::{agent_wire::Response, business_wire::{BusinessPanelState, BusinessRequest, BusinessScope}, theme::{self, NativePalette}};

#[derive(Clone)]
struct Row { id: String, revision: u64, state: String, summary: String, stages: Vec<String>, roles: Vec<String>, actions: Vec<(&'static str, &'static str, Value)>, error: Option<String> }
fn transition_actions(value: &Value) -> Vec<(&'static str, &'static str, Value)> {
    let mut actions = Vec::new();
    let args = json!({"id":value["id"],"expectedRevision":value["revision"]});
    let plan = bounded(&value["plan"], 262144).filter(|p| !p.trim().is_empty());
    match value["state"].as_str().unwrap_or("") {
        "awaiting_plan" if plan.is_some() => {
            let mut args = args; args["expectedPlan"] = json!(plan.unwrap());
            actions.push(("workflow.approvePlan", "批准当前冻结计划并执行…", args));
        }
        "blocked" => {
            if value["blockedReason"] == "no-verification" { actions.push(("workflow.waiveTests", "人工豁免缺失验证（测试仍未通过）…", args.clone())); }
            if plan.is_some() && value["worktrees"]["implementer"].as_str().is_some() && value["repairAttempts"].as_u64().zip(value["maxRepairAttempts"].as_u64()).is_some_and(|(a, max)| a < max) {
                actions.push(("workflow.repair", "修复候选（消耗一次修复额度）…", args));
            }
        }
        "interrupted" => actions.push(("workflow.resume", "恢复中断工作流（可能派发模型）…", args)),
        "awaiting_merge" if value["review"]["verdict"] == "pass" && matches!(value["verification"]["state"].as_str(), Some("passed" | "waived")) => {
            let mut args = args;
            let fields = [("expectedBaseOid", "baseOid"), ("expectedCandidateOid", "candidateOid"), ("expectedTargetBranch", "targetBranch"), ("expectedCandidateBranch", "candidateBranch")];
            if fields.iter().all(|(_, field)| bounded(&value[*field], 4096).is_some_and(|s| !s.is_empty())) {
                for (key, field) in fields { args[key] = value[field].clone(); }
                actions.push(("workflow.merge", "快进合并已审查候选（重新核对真实 Git）…", args));
            }
        }
        _ => {}
    }
    actions
}
#[derive(Clone)]
struct Confirmation { scope: BusinessScope, operation: String, args: Value, label: String }
pub struct RustWorkflowsPanel {
    state: BusinessPanelState, control: BusinessPanelState, palette: NativePalette, goal: Entity<TextareaState>,
    runs: Vec<Row>, workflows: Vec<Row>, plan: Vec<String>, notice: String,
    confirmation: Option<Confirmation>, cleanup_available: bool, recreate_available: bool, available_operations: Vec<String>,
}
impl EventEmitter<BusinessRequest> for RustWorkflowsPanel {}
fn is_cancel(operation: &str) -> bool { matches!(operation, "workflow.cancel" | "verification.cancel") }
fn lane_busy(state: &BusinessPanelState, control: &BusinessPanelState, operation: &str) -> bool {
    if is_cancel(operation) { control.busy() } else { state.busy() }
}
fn bounded(value: &Value, max: usize) -> Option<String> {
    value.as_str().filter(|s| s.len() <= max && !s.contains('\0')).map(str::to_owned)
}
fn row(value: &Value, cwd: &str, workflow: bool) -> Option<Row> {
    if value["cwd"].as_str() != Some(cwd) { return None; }
    let id = bounded(&value["id"], 256).filter(|s| !s.is_empty())?;
    let revision = value["revision"].as_u64().filter(|n| *n <= 9_007_199_254_740_991)?;
    let state = bounded(&value["state"], 64)?;
    let valid_states: &[&str] = if workflow {
        &["draft", "awaiting_start", "preparing", "planning", "awaiting_plan", "implementing", "integrating", "reviewing", "testing", "awaiting_merge", "merging", "completed", "waiting_permission", "blocked", "failed", "cancelling", "cancelled", "interrupted", "stale"]
    } else { &["queued", "running", "passed", "failed", "cancelled", "interrupted", "infrastructure-error"] };
    if !valid_states.contains(&state.as_str()) { return None; }
    let summary = if workflow { bounded(&value["goal"], 32768)? } else { id.clone() };
    let entries = value[if workflow { "workers" } else { "steps" }].as_array()?;
    if entries.len() > 256 { return None; }
    let mut stages = Vec::new();
    let mut roles = Vec::new();
    for entry in entries {
        let label = bounded(&entry[if workflow { "role" } else { "label" }], 4096)?;
        let phase = bounded(&entry[if workflow { "status" } else { "state" }], 64)?;
        stages.push(format!("{} · {}", label, phase));
        if let Some(error) = entry.get("error") { stages.push(bounded(error, 65536)?); }
    }
    if workflow {
        let paths = value["worktrees"].as_object().filter(|paths| paths.len() <= 4)?;
        for (role, path) in paths {
            if !["planner", "implementer", "reviewer", "tester"].contains(&role.as_str()) { return None; }
            stages.push(format!("保留工作树 · {} · {}", role, bounded(path, 4096)?));
            if ["reviewer", "tester"].contains(&role.as_str()) { roles.push(role.clone()); }
        }
        if let Some(completed) = value.get("cleanupCompletedAt") {
            completed.as_u64().filter(|n| *n <= 9_007_199_254_740_991)?;
            stages.push("原服务已记录清理完成".into());
        }
    }
    let error = value.get("error").map(|v| bounded(v, 65536)).transpose_option()?;
    if workflow {
        if let Some(plan) = value.get("plan") { stages.push(format!("当前计划 · {}", bounded(plan, 262144)?)); }
        if let Some(review) = value.get("review") { stages.push(format!("审查 · {} · {}", bounded(&review["verdict"], 64)?, bounded(&review["summary"], 65536)?)); }
        if let Some(result) = value.get("verification") { stages.push(format!("验证 · {} · {}", bounded(&result["state"], 64)?, bounded(&result["summary"], 65536)?)); }
        if value.get("testsWaivedAt").is_some() { stages.push("人工豁免记录；测试仍未通过".into()); }
        for field in ["baseOid", "candidateOid", "targetBranch", "candidateBranch", "mergeOid", "blockedReason", "interruptedFrom"] {
            if let Some(v) = value.get(field) { stages.push(format!("{} · {}", field, bounded(v, 4096)?)); }
        }
        if let (Some(a), Some(max)) = (value["repairAttempts"].as_u64(), value["maxRepairAttempts"].as_u64()) { stages.push(format!("修复额度 · {}/{}", a, max)); }
    }
    let actions = if workflow { transition_actions(value) } else { Vec::new() };
    Some(Row { id, revision, state, summary, stages, roles, actions, error })
}
// Keep absent optional fields distinct from malformed fields.
trait TransposeOption<T> { fn transpose_option(self) -> Option<Option<T>>; }
impl<T> TransposeOption<T> for Option<Option<T>> {
    fn transpose_option(self) -> Option<Option<T>> { match self { None => Some(None), Some(Some(v)) => Some(Some(v)), Some(None) => None } }
}
impl RustWorkflowsPanel {
    pub fn can_dispatch(&self, request: &BusinessRequest) -> bool { self.state.can_dispatch(request) || self.control.can_dispatch(request) }
    pub fn new(tickets: Rc<Cell<u64>>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let goal = cx.new(|cx| TextareaState::new(window, cx).placeholder("明确输入工作流目标；创建后单独确认启动").auto_grow(2, 4).submit_on_enter(false));
        Self { state: BusinessPanelState::new("workflows", tickets.clone()), control: BusinessPanelState::new("workflows", tickets), palette: NativePalette::default(), goal,
            runs: Vec::new(), workflows: Vec::new(), plan: Vec::new(), notice: "仅显式读取；创建、执行、取消与清理均单独确认".into(), confirmation: None, cleanup_available: false, recreate_available: false, available_operations: Vec::new() }
    }
    pub fn set_scope(&mut self, scope: BusinessScope, cx: &mut Context<Self>) {
        if self.state.scope() != &scope {
            self.confirmation = None; self.cleanup_available = false; self.recreate_available = false; self.available_operations.clear(); self.runs.clear(); self.workflows.clear(); self.plan.clear();
            self.notice = "目标已变化；请显式读取记录".into();
        }
        self.control.set_scope(scope.clone()); self.state.set_scope(scope); cx.notify();
    }
    pub fn set_palette(&mut self, palette: NativePalette, cx: &mut Context<Self>) { self.palette = palette; cx.notify(); }
    fn request(&mut self, operation: &str, args: Value, cx: &mut Context<Self>) {
        let lane = if is_cancel(operation) { &mut self.control } else { &mut self.state };
        if let Some(request) = lane.request(operation, args) {
            self.notice = "请求处理中；实际收口前保持占用".into(); cx.emit(request);
        } else { self.notice = "请求尚未准入；请核对目标与实际在途状态".into(); }
        cx.notify();
    }
    fn stage(&mut self, operation: &str, mut args: Value, label: String, cx: &mut Context<Self>) {
        let busy = lane_busy(&self.state, &self.control, operation);
        if busy || !self.state.scope().active { return; }
        if is_cancel(operation) && (args["id"].as_str().is_none_or(str::is_empty) || args["expectedRevision"].as_u64().is_none()) { return; }
        let Some(target) = self.state.scope().target.as_ref() else { return; };
        args["confirmedCwd"] = json!(target.cwd);
        if args.get("id").is_some() { args["confirmedTargetId"] = args["id"].clone(); }
        if operation == "workflow.recreateRole" { args["confirmedRole"] = args["role"].clone(); }
        self.confirmation = Some(Confirmation { scope: self.state.scope().clone(), operation: operation.into(), args, label }); cx.notify();
    }
    fn confirm(&mut self, cx: &mut Context<Self>) {
        let Some(intent) = self.confirmation.take() else { return; };
        if &intent.scope != self.state.scope() { self.notice = "确认目标已退休".into(); cx.notify(); return; }
        self.request(&intent.operation, intent.args, cx);
    }
    pub fn receive(&mut self, response: &Response, cx: &mut Context<Self>) {
        let Some(reply) = self.state.receive(response).or_else(|| self.control.receive(response)) else { return; };
        if !reply.current { cx.notify(); return; }
        if reply.error { self.notice = "请求失败；保留原记录，执行与收尾状态须重新核对".into(); cx.notify(); return; }
        let Some(cwd) = self.state.scope().target.as_ref().map(|t| t.cwd.clone()) else { return; };
        let payload = reply.payload;
        let cleanup_available = payload.get("cleanupAvailable").and_then(Value::as_bool).unwrap_or(false);
        let carries_cleanup_capability = matches!(reply.operation.as_str(), "workflow.list" | "workflow.detail" | "workflow.cleanup" | "workflow.recreateRole");
        let valid = if reply.operation == "verification.discover" {
            let plan = &payload["plan"];
            if plan["cwd"].as_str() != Some(cwd.as_str()) { false } else if let Some(steps) = plan["steps"].as_array().filter(|s| s.len() <= 256) {
                let labels: Option<Vec<_>> = steps.iter().map(|s| bounded(&s["label"], 4096)).collect();
                if let Some(labels) = labels { self.plan = labels; true } else { false }
            } else { false }
        } else {
            let workflow = reply.operation.starts_with("workflow.");
            let list = reply.operation.ends_with(".list");
            let entries = if list { payload[if workflow { "workflows" } else { "runs" }].as_array().cloned() }
                else { payload.get(if workflow { "workflow" } else { "run" }).map(|v| vec![v.clone()]) };
            if let Some(entries) = entries.filter(|e| e.len() <= 1024) {
                let parsed: Option<Vec<_>> = entries.iter().map(|v| row(v, &cwd, workflow)).collect();
                if let Some(rows) = parsed {
                    let dest = if workflow { &mut self.workflows } else { &mut self.runs };
                    let monotonic = rows.iter().all(|r| dest.iter().find(|old| old.id == r.id).is_none_or(|old| r.revision >= old.revision));
                    let unique = rows.iter().enumerate().all(|(i, r)| !rows[..i].iter().any(|old| old.id == r.id));
                    if monotonic && unique {
                        if list { *dest = rows; } else { for r in rows { dest.retain(|old| old.id != r.id); dest.insert(0, r); } }
                        true
                    } else { false }
                } else { false }
            } else { false }
        };
        if valid && reply.operation.starts_with("workflow.") {
            if let Some(operations) = payload.get("availableOperations").and_then(Value::as_array) {
                self.available_operations = operations.iter().filter_map(|v| bounded(v, 64)).collect();
            }
        }
        if carries_cleanup_capability {
            self.cleanup_available = valid && cleanup_available;
            self.recreate_available = valid && payload.get("recreateAvailable").and_then(Value::as_bool).unwrap_or(false);
        }
        self.notice = if valid { "已接纳原服务记录；取消状态仅作显示，实际资源由原服务持有" } else { "记录校验失败；保留原显示" }.into();
        cx.notify();
    }
    pub fn rejected(&mut self, ticket: u64, cx: &mut Context<Self>) { self.state.rejected(ticket); self.control.rejected(ticket); self.notice = "传输未准入；原记录保留".into(); cx.notify(); }
    pub fn closed(&mut self, epoch: u64, cx: &mut Context<Self>) { self.state.owner_closed(epoch); self.control.owner_closed(epoch); self.confirmation = None; self.cleanup_available = false; self.recreate_available = false; self.available_operations.clear(); self.notice = "所属连接已关闭；原服务生命周期由组合入口持有".into(); cx.notify(); }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{agent_wire::AgentMethod, conversation_state::ConversationTarget};
    #[test]
    fn transitions_capture_frozen_plan_repair_cap_and_exact_merge_source() {
        let mut source = json!({"id":"w1","revision":4,"state":"awaiting_plan","plan":"frozen plan","worktrees":{"implementer":"/candidate"},"repairAttempts":0,"maxRepairAttempts":1});
        let actions = transition_actions(&source);
        assert_eq!(actions[0].0, "workflow.approvePlan");
        assert_eq!(actions[0].2["expectedPlan"], "frozen plan");
        source["state"] = json!("blocked"); source["blockedReason"] = json!("no-verification");
        assert_eq!(transition_actions(&source).len(), 2);
        source["repairAttempts"] = json!(1);
        let actions = transition_actions(&source);
        assert_eq!(actions.len(), 1); assert_eq!(actions[0].0, "workflow.waiveTests");
        assert!(actions[0].1.contains("人工豁免"));
        source["state"] = json!("awaiting_merge"); source["review"] = json!({"verdict":"pass"}); source["verification"] = json!({"state":"waived"});
        assert!(transition_actions(&source).is_empty());
        source["baseOid"] = json!("base"); source["candidateOid"] = json!("candidate"); source["targetBranch"] = json!("main"); source["candidateBranch"] = json!("candidate-branch");
        let actions = transition_actions(&source);
        assert_eq!(actions[0].0, "workflow.merge"); assert_eq!(actions[0].2["expectedBaseOid"], "base");
        source["verification"]["state"] = json!("failed"); assert!(transition_actions(&source).is_empty());
        source["state"] = json!("interrupted"); assert_eq!(transition_actions(&source)[0].0, "workflow.resume");
        source["state"] = json!("implementing"); assert!(transition_actions(&source).is_empty());
    }
    #[test]
    fn workflow_cleanup_projects_only_original_retained_paths_and_completion_receipt() {
        let mut source = json!({"id":"w1","cwd":"/project","revision":5,"state":"failed","goal":"goal",
            "workers":[],"worktrees":{"reviewer":"/project/retained"},"error":"original partial cleanup"});
        let retained = row(&source, "/project", true).unwrap();
        assert!(retained.stages.iter().any(|line| line.contains("/project/retained")));
        assert!(!retained.stages.iter().any(|line| line.contains("清理完成")));
        assert_eq!(retained.error.as_deref(), Some("original partial cleanup"));
        assert_eq!(retained.roles, vec!["reviewer".to_owned()]);
        source["worktrees"] = json!({}); source["cleanupCompletedAt"] = json!(123);
        assert!(row(&source, "/project", true).unwrap().stages.iter().any(|line| line.contains("清理完成")));
        source["cleanupCompletedAt"] = json!("invented");
        assert!(row(&source, "/project", true).is_none());
    }
    #[test]
    fn pending_cleanup_occupies_mutation_lane_while_cancel_is_independent() {
        let tickets = Rc::new(Cell::new(0));
        let mut state = BusinessPanelState::new("workflows", tickets.clone());
        let mut control = BusinessPanelState::new("workflows", tickets);
        let scope = BusinessScope { target: Some(ConversationTarget::new_session("/project".into())), epoch: 1, selection: 1, active: true };
        state.set_scope(scope.clone()); control.set_scope(scope);
        let cleanup = state.request("workflow.cleanup", json!({"id":"w1","expectedRevision":4})).unwrap();
        assert!(lane_busy(&state, &control, "workflow.start"));
        assert!(!lane_busy(&state, &control, "workflow.cancel"));
        assert!(control.request("workflow.cancel", json!({"id":"w1","expectedRevision":4})).is_some());
        assert!(state.can_dispatch(&cleanup));
        assert!(state.busy());
    }
    #[test]
    fn pending_start_keeps_its_slot_while_exact_cancel_uses_independent_transport() {
        let tickets = Rc::new(Cell::new(0));
        let mut state = BusinessPanelState::new("workflows", tickets.clone());
        let mut control = BusinessPanelState::new("workflows", tickets);
        let scope = BusinessScope { target: Some(ConversationTarget::new_session("/project".into())), epoch: 1, selection: 1, active: true };
        state.set_scope(scope.clone()); control.set_scope(scope.clone());
        let start = state.request("workflow.start", json!({"id":"run","expectedRevision":4})).unwrap();
        assert!(lane_busy(&state, &control, "workflow.list"));
        assert!(!lane_busy(&state, &control, "workflow.cancel"));
        let cancel = control.request("workflow.cancel", json!({"id":"run","expectedRevision":4})).unwrap();
        assert!(state.can_dispatch(&start)); assert!(control.can_dispatch(&cancel));
        assert_ne!(start.ticket, cancel.ticket);
        let mut payload = cancel.params.clone(); payload["payload"] = json!({"workflow":{}});
        let response = Response { ticket: cancel.ticket, connection_epoch: 1, id: 2, method: AgentMethod::BusinessRequest, result: Ok(payload) };
        assert!(state.receive(&response).is_none());
        assert!(control.receive(&response).unwrap().current);
        assert!(state.busy()); assert!(!control.busy());
        let mut changed = scope; changed.selection = 2;
        state.set_scope(changed.clone()); control.set_scope(changed);
        assert!(state.busy()); // metadata/selection replacement is no completion proof
        state.owner_closed(2); assert!(state.busy());
        state.owner_closed(1); assert!(!state.busy()); // actual owner drain only
    }
}
impl Render for RustWorkflowsPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.palette.colors();
        let busy = self.state.busy();
        let mut panel = div().id("p4-workflows-panel").flex().flex_col().gap_2().p_3().size_full().overflow_y_scroll()
            .bg(rgb(c.panel)).text_color(rgb(c.text)).text_size(px(12.))
            .child("验证与工作流 · 显式意图")
            .child(self.state.scope().target.as_ref().map(|t| t.cwd.clone()).unwrap_or_else(|| "尚未选择项目".into()))
            .child(div().text_color(rgb(c.muted)).child(self.notice.clone()))
            .child(div().flex().flex_wrap().gap_2()
                .child(theme::button("p4-discover", "发现验证计划", self.palette).disabled(busy).on_click(cx.listener(|this, _, _, cx| this.request("verification.discover", json!({}), cx))))
                .child(theme::button("p4-runs", "读取验证记录", self.palette).disabled(busy).on_click(cx.listener(|this, _, _, cx| this.request("verification.list", json!({}), cx))))
                .child(theme::button("p4-workflows", "读取工作流", self.palette).disabled(busy).on_click(cx.listener(|this, _, _, cx| this.request("workflow.list", json!({}), cx)))));
        for label in &self.plan { panel = panel.child(format!("计划 · {}", label)); }
        let mut kinds = div().flex().flex_wrap().gap_2();
        for (index, (kind, label)) in [("typecheck", "执行类型检查"), ("lint", "执行 lint"), ("test", "执行测试"), ("build", "执行构建")].into_iter().enumerate() {
            kinds = kinds.child(theme::button(("p4-verify-kind", index), label, self.palette).disabled(busy)
                .on_click(cx.listener(move |this, _, _, cx| this.stage("verification.start", json!({"kinds":[kind]}), label.into(), cx))));
        }
        panel = panel.child(kinds).child(InputBase::new("p4-workflow-goal").w_full().p_2().border_1().border_color(rgb(c.border)).child(Textarea::new(&self.goal)))
            .child(theme::button("p4-workflow-create", "创建工作流…", self.palette).disabled(busy).on_click(cx.listener(|this, _, window, cx| {
                if this.goal.update(cx, |goal, cx| goal.marked_text_range(window, cx).is_some()) { return; }
                let goal = this.goal.read(cx).value().to_string();
                if goal.trim().is_empty() || goal.len() > 32768 { this.notice = "请填写有界工作流目标".into(); cx.notify(); return; }
                this.stage("workflow.create", json!({"goal":goal}), "创建工作流（随后单独启动）".into(), cx);
            })));
        for (workflow, rows) in [(false, self.runs.clone()), (true, self.workflows.clone())] {
            panel = panel.child(format!("{} · {} 条（显示前 64 条）", if workflow { "工作流" } else { "验证记录" }, rows.len()));
            for (index, r) in rows.into_iter().take(64).enumerate() {
                let prefix = if workflow { "workflow" } else { "verification" };
                let args = json!({"id":r.id,"expectedRevision":r.revision});
                let detail_args = args.clone();
                let cancel_args = args.clone();
                let cleanup_args = args.clone();
                let role_base_args = args.clone();
                let mut card = div().p_2().border_1().border_color(rgb(c.border)).flex().flex_col().gap_1()
                    .child(format!("{} · {} · r{}", r.id, r.state, r.revision)).child(r.summary)
                    .child(theme::button((if workflow { "p4-w-detail" } else { "p4-v-detail" }, index), "读取详情", self.palette).disabled(busy)
                        .on_click(cx.listener(move |this, _, _, cx| this.request(&format!("{}.detail", prefix), detail_args.clone(), cx))));
                for stage in r.stages { card = card.child(stage); }
                if let Some(error) = r.error { card = card.child(div().text_color(rgb(c.warm)).child(error)); }
                if workflow {
                    for (action_index, (operation, label, action_args)) in r.actions.into_iter().enumerate() {
                        card = card.child(theme::button(("p4-w-transition", index * 5 + action_index), label, self.palette)
                            .disabled(busy || !self.available_operations.iter().any(|op| op == operation))
                            .on_click(cx.listener(move |this, _, _, cx| this.stage(operation, action_args.clone(), label.into(), cx))));
                    }
                    card = card.child(theme::button(("p4-w-cleanup", index), "清理工作树与候选分支…", self.palette).disabled(busy || !self.cleanup_available)
                        .on_click(cx.listener(move |this, _, _, cx| this.stage("workflow.cleanup", cleanup_args.clone(), "清理所选工作流；仅移除已登记且 clean（含 ignored）的工作树，保留独有提交和失败记录".into(), cx))));
                    for (role_index, role) in r.roles.into_iter().enumerate() {
                        let mut role_args = role_base_args.clone(); role_args["role"] = json!(role);
                        let label = format!("重建角色 {}（仅工作树维护，保留失败记录）", role);
                        card = card.child(theme::button(("p4-w-rebuild", index * 2 + role_index), format!("重建 {}…", role), self.palette)
                            .disabled(busy || !self.recreate_available || r.state != "failed")
                            .on_click(cx.listener(move |this, _, _, cx| this.stage("workflow.recreateRole", role_args.clone(), label.clone(), cx))));
                    }
                    card = card.child(theme::button(("p4-w-start", index), "启动工作流…", self.palette).disabled(busy || !matches!(r.state.as_str(), "draft" | "awaiting_start"))
                        .on_click(cx.listener(move |this, _, _, cx| this.stage("workflow.start", args.clone(), "启动所选工作流（可能创建 worktree 与派发模型）".into(), cx))));
                }
                card = card.child(theme::button((if workflow { "p4-w-cancel" } else { "p4-v-cancel" }, index), "取消所选运行…", self.palette).disabled(self.control.busy())
                    .on_click(cx.listener(move |this, _, _, cx| this.stage(&format!("{}.cancel", prefix), cancel_args.clone(), "取消所选运行；等待实际收尾".into(), cx))));
                panel = panel.child(card);
            }
        }
        if let Some(intent) = &self.confirmation {
            panel = panel.child(div().p_3().border_1().border_color(rgb(c.warm)).flex().flex_col().gap_2()
                .child(format!("确认：{}", intent.label))
                .child(format!("cwd：{}", intent.args["confirmedCwd"].as_str().unwrap_or("")))
                .child(format!("目标：{}", intent.args["id"].as_str().unwrap_or("新运行")))
                .child(format!("原记录修订：{}", intent.args["expectedRevision"]))
                .when(intent.args.get("expectedPlan").is_some(), |v| v.child(format!("批准的冻结计划：{}", intent.args["expectedPlan"].as_str().unwrap_or(""))))
                .when(intent.operation == "workflow.merge", |v| v.child(format!("基准 {} · 候选 {} · 目标 {} · 候选分支 {}", intent.args["expectedBaseOid"], intent.args["expectedCandidateOid"], intent.args["expectedTargetBranch"], intent.args["expectedCandidateBranch"])))
                .when(intent.args.get("role").is_some(), |v| v.child(format!("角色：{}", intent.args["role"].as_str().unwrap_or(""))))
                .when(intent.args.get("goal").is_some(), |v| v.child(intent.args["goal"].as_str().unwrap_or("").to_owned()))
                .child(theme::button("p4-workflows-confirm", "确认执行", self.palette).disabled(lane_busy(&self.state, &self.control, &intent.operation)).on_click(cx.listener(|this, _, _, cx| this.confirm(cx))))
                .child(theme::button("p4-workflows-dismiss", "返回", self.palette).on_click(cx.listener(|this, _, _, cx| { this.confirmation = None; cx.notify(); }))));
        }
        panel
    }
}
