//! Explicit project verification. Opening the pane and changing scope are inert.
use crate::scroll::SmoothViewport;
use std::{cell::Cell, rc::Rc};
use gpui::{div, prelude::*, px, rgb, Context, ElementId, EventEmitter, SharedString, Window};
use gpui_base::Button;
use serde_json::{json, Value};
use crate::{agent_wire::Response, business_wire::{BusinessPanelState, BusinessRequest, BusinessScope}, theme::NativePalette, conversation_state::ConversationTarget};

// Existing native sidecar domain; this pane only uses verification operations.
pub const DOMAIN: &str = "workflows";

const KINDS: [&str; 4] = ["typecheck", "lint", "test", "build"];

struct Output { label: String, tail: String, truncated: bool }
struct Row {
    id: String, revision: u64, created_at: Option<u64>, state: String, stages: Vec<String>, error: Option<String>,
    output: Vec<Output>, repair_prompt: Option<String>,
}
struct Policy { auto_run: bool, auto_repair: bool, max_attempts: u64, kinds: Vec<String> }
fn policy(value: &Value, cwd: &str) -> Option<Policy> {
    if value["cwd"].as_str()? != cwd { return None; }
    let kinds = value["selectedKinds"].as_array()?.iter().map(|entry| {
        let kind = entry.as_str()?;
        KINDS.contains(&kind).then(|| kind.to_owned())
    }).collect::<Option<Vec<_>>>()?;
    if kinds.is_empty() || kinds.len() > 4 { return None; }
    Some(Policy { auto_run: value["autoRun"].as_bool()?, auto_repair: value["autoRepair"].as_bool()?,
        max_attempts: value["maxRepairAttempts"].as_u64().filter(|n| *n <= 3)?, kinds })
}
impl Row {
    fn cancellable(&self) -> bool { matches!(self.state.as_str(), "queued" | "running") }
}
struct Confirmation { scope: BusinessScope, operation: &'static str, args: Value, label: &'static str }
pub struct VerificationPanel {
    state: BusinessPanelState, control: BusinessPanelState, palette: NativePalette,
    runs: Vec<Row>, plan: Vec<String>, notice: String, confirmation: Option<Rc<Confirmation>>,
    output_run: Option<String>, policy: Option<Policy>,
    display_dirty: bool,
}
impl EventEmitter<BusinessRequest> for VerificationPanel {}
fn text(value: &Value) -> Option<String> {
    value.as_str().filter(|s| !s.contains('\0')).map(str::to_owned)
}
fn belongs(value: &Value, target: &ConversationTarget) -> bool {
    value["cwd"].as_str() == Some(target.cwd.as_str()) && target.session_path.as_deref()
        .is_none_or(|path| value["sessionPath"].as_str() == Some(path))
}
fn row(value: &Value, target: &ConversationTarget) -> Option<Row> {
    if !belongs(value, target) { return None; }
    let id = text(&value["id"]).filter(|s| !s.trim().is_empty())?;
    let revision = value["revision"].as_u64().filter(|n| *n <= crate::agent_wire::SAFE_INTEGER)?;
    let state = text(&value["state"])?;
    if !matches!(state.as_str(), "queued" | "running" | "passed" | "failed" | "cancelled" | "interrupted" | "infrastructure-error") { return None; }
    let entries = value["steps"].as_array()?;
    let mut stages = Vec::new();
    let mut output = Vec::new();
    for entry in entries {
        let label = text(&entry["label"])?;
        let phase = text(&entry["state"])?;
        stages.push(format!("{label} · {phase}"));
        if let Some(code) = entry["exitCode"].as_i64() { stages.push(format!("退出码 · {code}")); }
        if let Some(error) = entry.get("error") { stages.push(text(error)?); }
        if let Some(tail) = entry["outputTail"].as_str() {
            output.push(Output { label, tail: tail.chars().filter(|c| !c.is_control() || matches!(*c, '\n' | '\t')).collect(),
                truncated: entry["outputTruncated"].as_bool() == Some(true) });
        }
    }
    let error = match value.get("error") { Some(error) => Some(text(error)?), None => None };
    let repair_prompt = value["repairPrompt"].as_str().filter(|s| !s.is_empty())
        .map(|s| s.chars().filter(|c| !c.is_control() || matches!(*c, '\n' | '\t')).collect());
    Some(Row { id, revision, created_at: value["createdAt"].as_u64(), state, stages, error, output, repair_prompt })
}
impl VerificationPanel {
    pub fn can_dispatch(&self, request: &BusinessRequest) -> bool { self.state.can_dispatch(request) || self.control.can_dispatch(request) }
    pub fn new(tickets: Rc<Cell<u64>>, _window: &mut Window, _cx: &mut Context<Self>) -> Self {
        Self { state: BusinessPanelState::new(DOMAIN, tickets.clone()), control: BusinessPanelState::new(DOMAIN, tickets),
            palette: NativePalette::default(), runs: Vec::new(), plan: Vec::new(),
            notice: String::new(), confirmation: None,
            output_run: None, policy: None, display_dirty: false }
    }
    pub fn set_scope(&mut self, scope: BusinessScope, cx: &mut Context<Self>) {
        let prior = self.state.scope();
        if prior == &scope { return; }
        self.confirmation = None;
        if prior.epoch != scope.epoch || prior.selection != scope.selection || prior.target != scope.target {
            self.runs.clear(); self.plan.clear(); self.output_run = None; self.policy = None;
            self.notice.clear();
        }
        self.control.set_scope(scope.clone()); self.state.set_scope(scope); cx.notify();
    }
    pub fn set_palette(&mut self, palette: NativePalette, cx: &mut Context<Self>) { self.palette = palette; cx.notify(); }
    pub fn display_invalidated(&mut self, epoch: u64, cx: &mut Context<Self>) {
        if epoch == self.state.scope().epoch { self.display_dirty = true; cx.notify(); }
    }
    fn take_display_recovery(&mut self) -> Option<BusinessRequest> {
        if !self.display_dirty || !self.ready() || self.state.busy() { return None; }
        self.display_dirty = false;
        self.state.request("verification.list", json!({}))
    }
    pub fn advance_display_recovery(&mut self, cx: &mut Context<Self>) {
        if let Some(request) = self.take_display_recovery() { cx.emit(request); cx.notify(); }
    }
    fn lane(&self, operation: &str) -> &BusinessPanelState {
        if operation == "verification.cancel" { &self.control } else { &self.state }
    }
    fn request(&mut self, operation: &str, args: Value, cx: &mut Context<Self>) {
        if !self.ready() { return; }
        let lane = if operation == "verification.cancel" { &mut self.control } else { &mut self.state };
        if let Some(request) = lane.request(operation, args) {
            self.notice.clear(); cx.emit(request);
        }
        cx.notify();
    }
    fn stage(&mut self, operation: &'static str, mut args: Value, label: &'static str, cx: &mut Context<Self>) {
        if !self.ready() || self.confirmation.is_some() || self.lane(operation).busy()
            || !self.source_matches(operation, &args) { return; }
        let Some(target) = self.state.scope().target.as_ref() else { return; };
        args["confirmedCwd"] = json!(target.cwd);
        if args.get("id").is_some() { args["confirmedTargetId"] = args["id"].clone(); }
        self.confirmation = Some(Rc::new(Confirmation { scope: self.state.scope().clone(), operation, args, label })); cx.notify();
    }
    fn ready(&self) -> bool {
        let scope = self.state.scope();
        scope.active && scope.epoch != 0 && scope.selection != 0 && scope.target.is_some()
    }
    fn source_matches(&self, operation: &str, args: &Value) -> bool {
        match operation {
            "verification.start" => true,
            "verification.policy.set" => self.policy.is_some(),
            "verification.cancel" | "verification.repair" => self.runs.iter().any(|r| Some(r.id.as_str()) == args["id"].as_str()
                && Some(r.revision) == args["expectedRevision"].as_u64() && if operation == "verification.cancel" {
                    r.cancellable()
                } else {
                    self.state.scope().target.as_ref().is_some_and(|t| t.session_path.is_some())
                        && r.state == "failed" && r.repair_prompt.is_some()
                }),
            _ => false,
        }
    }
    fn confirm(&mut self, shown: &Rc<Confirmation>, cx: &mut Context<Self>) {
        if !self.confirmation.as_ref().is_some_and(|intent| Rc::ptr_eq(intent, shown)) { return; }
        self.confirmation = None;
        if shown.scope != *self.state.scope() || !self.source_matches(shown.operation, &shown.args) {
            self.notice = "原记录已变化，请重新选择并确认".into(); cx.notify(); return;
        }
        self.request(shown.operation, shown.args.clone(), cx);
    }
    pub fn receive(&mut self, response: &Response, cx: &mut Context<Self>) {
        let Some(reply) = self.state.receive(response).or_else(|| self.control.receive(response)) else { return; };
        if !reply.current { cx.notify(); return; }
        if reply.error { self.notice = "请求失败；保留原记录，执行与收尾状态须重新核对".into(); cx.notify(); return; }
        if reply.operation_completed() { self.notice.clear(); cx.notify(); return; }
        let Some(target) = self.state.scope().target.clone() else { return; };
        let payload = reply.payload;
        let valid = match reply.operation.as_str() {
            "verification.discover" => if let Some(lines) = project_plan(&payload["plan"], &target.cwd) {
                self.plan = lines;
                true
            } else { false },
            "verification.list" => payload["runs"].as_array().is_some_and(|entries| adopt_rows(&mut self.runs, entries, &target, false)),
            "verification.detail" | "verification.start" | "verification.cancel" => payload.get("run").is_some_and(|entry| {
                let accepted = adopt_rows(&mut self.runs, std::slice::from_ref(entry), &target, false);
                if accepted && reply.operation == "verification.detail" {
                    self.output_run = entry["id"].as_str().map(str::to_owned);
                }
                accepted
            }),
            "verification.policy.get" | "verification.policy.set" => if let Some(policy) = policy(&payload["policy"], &target.cwd) {
                self.policy = Some(policy); true
            } else { false },
            "verification.repair" => {
                if let Some(id) = text(&payload["repairRunId"]).filter(|id| !id.trim().is_empty()) {
                    self.notice = format!("已提交修复请求 · {id}；会话保留实际运行状态，可在对话中停止");
                    cx.notify(); return;
                }
                false
            },
            _ => false,
        };
        if valid { self.notice.clear(); }
        else { self.notice = "记录校验失败；保留原显示".into(); }
        cx.notify();
    }
    pub fn rejected(&mut self, ticket: u64, cx: &mut Context<Self>) { self.state.rejected(ticket); self.control.rejected(ticket); self.notice = "传输未准入；原记录保留".into(); cx.notify(); }
    pub fn closed(&mut self, epoch: u64, cx: &mut Context<Self>) {
        self.state.owner_closed(epoch); self.control.owner_closed(epoch);
        if self.state.scope().epoch == epoch { self.display_dirty = false; }
        if self.state.scope().epoch == epoch {
            let mut scope = self.state.scope().clone();
            scope.active = false;
            scope.epoch = 0;
            self.set_scope(scope, cx);
            self.notice = "所属连接已关闭".into();
        }
        cx.notify();
    }

    /// A broadcast carries snapshots, never request completion or selection authority.
    pub fn runs_event(&mut self, epoch: u64, value: &Value, cx: &mut Context<Self>) {
        let scope = self.state.scope();
        if epoch != scope.epoch || epoch == 0 { return; }
        let Some(target) = scope.target.as_ref() else { return; };
        let accepted = value["runs"].as_array().is_some_and(|entries| adopt_rows(&mut self.runs, entries, target, true));
        if accepted && scope.active { cx.notify(); }
    }
}

fn project_plan(plan: &Value, cwd: &str) -> Option<Vec<String>> {
    if plan["cwd"].as_str() != Some(cwd) { return None; }
    let steps = plan["steps"].as_array()?;
    let mut lines: Vec<_> = steps.iter().map(|step| text(&step["label"])).collect::<Option<_>>()?;
    if let Some(warnings) = plan.get("warnings") {
        let warnings = warnings.as_array()?;
        for warning in warnings { lines.push(format!("提示 · {}", text(warning)?)); }
    }
    Some(lines)
}

fn adopt_rows(dest: &mut Vec<Row>, entries: &[Value], target: &ConversationTarget, broadcast: bool) -> bool {
    let mut ids = std::collections::HashSet::new();
    let mut incoming = Vec::new();
    for entry in entries {
        // Only global broadcasts can contain records outside the selected scope.
        if broadcast && !belongs(entry, target) { continue; }
        let Some(row) = row(entry, target) else { return false; };
        if !ids.insert(row.id.clone()) { return false; }
        incoming.push(row);
    }
    // Preserve other known history and never roll back a newer snapshot.
    let positions: std::collections::HashMap<_, _> = dest.iter().enumerate()
        .map(|(index, row)| (row.id.clone(), index)).collect();
    for entry in incoming {
        if let Some(&index) = positions.get(&entry.id) {
            let old = &mut dest[index];
            if old.revision < entry.revision || (!broadcast && old.revision == entry.revision) { *old = entry; }
        } else {
            dest.push(entry);
        }
    }
    dest.sort_by_key(|row| std::cmp::Reverse(row.created_at));
    true
}

fn glass_button(id: impl Into<ElementId>, label: impl Into<SharedString>, palette: NativePalette) -> Button {
    let c = palette.colors();
    let label = label.into();
    Button::new(id).h_auto().px_2().py_1().rounded(px(5.)).border_0()
        .when(palette == NativePalette::Contrast, |b| b.border_1().border_color(rgb(c.border)))
        .text_color(rgb(c.text))
        .hover(|style| style.underline()).focus_visible(|style| style.underline())
        .styles(|styles| styles.disabled(|style| style.text_color(rgb(c.muted))))
        .accessibility_label(label.clone()).child(label)
}
impl Render for VerificationPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.palette.colors();
        let high_contrast = self.palette == NativePalette::Contrast;
        let ready = self.ready();
        let busy = !ready || self.state.busy();
        let mut panel = div().id(if self.confirmation.is_some() { "p4-verification-confirmation" }
            else { "p4-verification-section" }).flex().flex_col().gap_2().p_3().size_full().min_h_0().smooth_y(window, cx, None)
            .text_color(rgb(c.text)).text_size(px(13.))
            .child("项目验证")
            .when_some(self.state.scope().target.as_ref(), |p, t| p.child(t.cwd.clone()))
            .when(!self.notice.is_empty(), |p| p.child(div().text_color(rgb(c.muted)).child(self.notice.clone())));
        if let Some(intent) = self.confirmation.clone() {
            let shown = intent.clone();
            let dismiss = intent.clone();
            let stale = !self.source_matches(intent.operation, &intent.args);
            return panel.child(div().p_3().flex().flex_col().gap_2()
                .when(high_contrast, |d| d.border_1().border_color(rgb(c.warm)))
                .child(div().text_color(rgb(c.warm)).child(format!("确认：{}", intent.label)))
                .when(stale, |v| v.child("原记录已更新，请返回后重新选择"))
                .child(format!("项目：{}", intent.args["confirmedCwd"].as_str().unwrap_or("")))
                .when_some(intent.scope.target.as_ref().and_then(|t| t.session_path.clone()), |v, path| v.child(format!("会话：{path}")))
                .when_some(intent.args["id"].as_str(), |v, id| v.child(format!("目标：{id} · r{}", intent.args["expectedRevision"])))
                .when(intent.operation == "verification.policy.set", |v| v.child(format!("自动验证：{} · 自动修复：{} · 次数上限：{} · 检查项：{}",
                    intent.args.get("autoRun").map(Value::to_string).unwrap_or_else(|| "保持".into()),
                    intent.args.get("autoRepair").map(Value::to_string).unwrap_or_else(|| "保持".into()),
                    intent.args.get("maxRepairAttempts").map(Value::to_string).unwrap_or_else(|| "保持".into()),
                    intent.args.get("selectedKinds").map(Value::to_string).unwrap_or_else(|| "保持".into()))))
                .when_some(self.runs.iter().find(|r| intent.operation == "verification.repair" && intent.args["id"].as_str() == Some(r.id.as_str())
                    && intent.args["expectedRevision"].as_u64() == Some(r.revision)).and_then(|r| r.repair_prompt.clone()), |v, prompt| {
                    v.child("将向此会话发送以下修复请求：").child(prompt)
                })
                .child(div().flex().gap_2()
                    .child(glass_button("p4-verification-dismiss", "返回", self.palette).on_click(cx.listener(move |this, _, _, cx| {
                        if this.confirmation.as_ref().is_some_and(|current| Rc::ptr_eq(current, &dismiss)) { this.confirmation = None; cx.notify(); }
                    })))
                    .child(glass_button("p4-verification-confirm", "确认执行", self.palette).disabled(stale || !ready || self.lane(intent.operation).busy()).on_click(cx.listener(move |this, _, _, cx| this.confirm(&shown, cx))))));
        }
        panel = panel.child(div().flex().flex_wrap().gap_2()
            .child(glass_button("p4-discover", "发现验证计划", self.palette).disabled(busy).on_click(cx.listener(|this, _, _, cx| this.request("verification.discover", json!({}), cx))))
            .child(glass_button("p4-runs", "读取验证记录", self.palette).disabled(busy).on_click(cx.listener(|this, _, _, cx| this.request("verification.list", json!({}), cx)))));
        panel = panel.child(glass_button("verification-policy", "读取项目自动验证设置", self.palette).disabled(busy)
            .on_click(cx.listener(|this, _, _, cx| this.request("verification.policy.get", json!({}), cx))));
        if let Some(policy) = &self.policy {
            let auto_run = !policy.auto_run;
            let auto_repair = !policy.auto_repair;
            let mut controls = div().flex().flex_wrap().gap_2()
                .child(glass_button("auto-run", if auto_run { "自动验证：关" } else { "自动验证：开" }, self.palette).disabled(busy)
                    .on_click(cx.listener(move |this, _, _, cx| this.stage("verification.policy.set", json!({"autoRun":auto_run}), "修改轮次结束后的自动验证", cx))))
                .child(glass_button("auto-repair", if auto_repair { "自动修复：关" } else { "自动修复：开" }, self.palette).disabled(busy)
                    .on_click(cx.listener(move |this, _, _, cx| this.stage("verification.policy.set", json!({"autoRepair":auto_repair}), "修改验证失败后的自动修复，可发送模型请求", cx))));
            for limit in 0_u64..=3 {
                controls = controls.child(glass_button(("repair-limit", limit as usize), format!("修复上限 {limit}"), self.palette)
                    .disabled(busy || limit == policy.max_attempts).on_click(cx.listener(move |this, _, _, cx| {
                        this.stage("verification.policy.set", json!({"maxRepairAttempts":limit}), "修改自动修复次数上限", cx)
                    })));
            }
            for (index, kind) in KINDS.into_iter().enumerate() {
                let mut next = policy.kinds.clone();
                let enabled = next.iter().any(|k| k == kind);
                if enabled { next.retain(|k| k != kind); } else { next.push(kind.into()); }
                controls = controls.child(glass_button(("auto-kind", index), format!("{} {kind}", if enabled { "✓" } else { "○" }), self.palette)
                    .disabled(busy || next.is_empty()).on_click(cx.listener(move |this, _, _, cx| {
                        this.stage("verification.policy.set", json!({"selectedKinds":next}), "修改自动验证检查项", cx)
                    })));
            }
            panel = panel.child(format!("项目策略 · 自动修复上限 {} · 检查项至少保留一项", policy.max_attempts)).child(controls);
        }
        for label in &self.plan { panel = panel.child(format!("计划 · {label}")); }
        let mut kinds = div().flex().flex_wrap().gap_2();
        for (index, (kind, label)) in [("typecheck", "执行类型检查"), ("lint", "执行 lint"), ("test", "执行测试"), ("build", "执行构建")].into_iter().enumerate() {
            kinds = kinds.child(glass_button(("p4-verify-kind", index), label, self.palette).disabled(busy)
                .on_click(cx.listener(move |this, _, _, cx| this.stage("verification.start", json!({"kinds":[kind]}), label, cx))));
        }
        panel = panel.child(kinds).child(format!("验证记录 · {} 条", self.runs.len()));
        for r in &self.runs {
            let args = json!({"id":r.id,"expectedRevision":r.revision});
            let detail_args = args.clone();
            let repair_args = args.clone();
            let showing = self.output_run.as_deref() == Some(r.id.as_str());
            let mut card = div().id(SharedString::from(format!("verification:{}", r.id))).p_2().flex().flex_col().gap_1()
                .when(high_contrast, |d| d.border_1().border_color(rgb(c.border)))
                .child(format!("{} · {} · r{}", r.id, r.state, r.revision))
                .child(glass_button("detail", if showing { "刷新此运行的输出" } else { "查看此运行的输出" }, self.palette).disabled(busy)
                    .on_click(cx.listener(move |this, _, _, cx| this.request("verification.detail", detail_args.clone(), cx))));
            for stage in &r.stages { card = card.child(stage.clone()); }
            if let Some(error) = &r.error { card = card.child(div().text_color(rgb(c.warm)).child(error.clone())); }
            card = card.child(glass_button("cancel", "取消所选运行…", self.palette).disabled(!ready || self.control.busy() || !r.cancellable())
                .on_click(cx.listener(move |this, _, _, cx| this.stage("verification.cancel", args.clone(), "取消所选运行；等待实际收尾", cx))));
            if r.state == "failed" && r.repair_prompt.is_some() {
                card = card.child(glass_button("repair", "请求 Agent 修复…", self.palette)
                    .disabled(busy || !self.source_matches("verification.repair", &repair_args))
                    .on_click(cx.listener(move |this, _, _, cx| this.stage("verification.repair", repair_args.clone(), "向所属会话发送修复请求", cx))));
            }
            if showing {
                card = card.child(glass_button("hide-output", "收起输出", self.palette).on_click(cx.listener(|this, _, _, cx| {
                    this.output_run = None; cx.notify();
                })));
                for output in &r.output {
                    card = card.child(div().flex().flex_col().gap_1().p_1()
                        .when(high_contrast, |d| d.border_1().border_color(rgb(c.border)))
                        .child(format!("{} · {}", output.label, if output.truncated { "输出末尾（已截断）" } else { "命令输出" }))
                        .child(if output.tail.is_empty() { "暂无捕获输出".into() } else { output.tail.clone() }));
                }
            }
            panel = panel.child(card);
        }
        panel
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn display_hint_reads_only_list_and_keeps_one_trailing_attempt() {
        use super::*;
        let tickets = Rc::new(Cell::new(0));
        let mut pane = VerificationPanel {
            state: BusinessPanelState::new(DOMAIN, tickets.clone()),
            control: BusinessPanelState::new(DOMAIN, tickets), palette: NativePalette::default(),
            runs: vec![], plan: vec![], notice: String::new(), confirmation: None,
            output_run: None, policy: None, display_dirty: true,
        };
        let scope = BusinessScope { epoch: 7, selection: 3,
            target: Some(ConversationTarget::new_session("/project".into())), active: false };
        pane.state.set_scope(scope.clone());
        assert!(pane.take_display_recovery().is_none());
        assert!(pane.display_dirty);
        pane.state.set_scope(BusinessScope { active: true, ..scope });
        let first = pane.take_display_recovery().unwrap();
        assert_eq!(first.params["operation"], "verification.list");
        assert_eq!(first.params["target"], pane.state.scope().target.as_ref().unwrap().wire(3));
        pane.display_dirty = true;
        assert!(pane.take_display_recovery().is_none());
        assert!(pane.display_dirty);
        pane.state.rejected(first.ticket);
        let trailing = pane.take_display_recovery().unwrap();
        assert_eq!(trailing.params["operation"], "verification.list");
        pane.state.rejected(trailing.ticket);
        assert!(pane.take_display_recovery().is_none());
        assert!(!pane.display_dirty);
    }
    use super::*;
    use crate::agent_wire::AgentMethod;

    #[test]
    fn session_history_merges_events_and_late_lists_without_rolling_back() {
        let mut target = ConversationTarget::new_session("/project".into());
        target.session_path = Some("/sessions/a.jsonl".into());
        let mut older = json!({"id":"run", "cwd":"/project", "sessionPath":"/sessions/a.jsonl", "revision":1, "state":"running", "steps":[], "createdAt":10});
        let mut newer = older.clone();
        newer["revision"] = json!(2);
        newer["state"] = json!("cancelled");
        let mut other = older.clone();
        other["sessionPath"] = json!("/sessions/b.jsonl");
        let mut rows = Vec::new();
        assert!(adopt_rows(&mut rows, &[newer, other.clone()], &target, true));
        assert!(!adopt_rows(&mut rows, &[other], &target, false));
        assert!(adopt_rows(&mut rows, &[older.clone()], &target, false));
        older["id"] = json!("old-run");
        assert!(adopt_rows(&mut rows, &[older], &target, false));
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].state, "cancelled");
        assert!(!rows[0].cancellable());
        assert!(rows[1].cancellable());
    }

    #[test]
    fn long_run_metadata_and_service_tail_survive_projection() {
        let target = ConversationTarget::new_session("/project".into());
        let tail = "界".repeat(24_000);
        let snapshot = json!({"id":"run", "cwd":"/project", "revision":1, "state":"failed",
            "steps":[{"label":"x".repeat(4097), "state":"failed", "outputTail":tail, "outputTruncated":true}]});
        let result = row(&snapshot, &target).unwrap();
        assert_eq!(result.output[0].tail, tail);
        assert!(result.output[0].truncated);
    }

    #[test]
    fn detail_refresh_adopts_output_at_the_same_revision_without_rolling_back() {
        let target = ConversationTarget::new_session("/project".into());
        let mut snapshot = json!({"id":"run", "cwd":"/project", "revision":2, "state":"running",
            "steps":[{"label":"test", "state":"running", "outputTail":"first", "outputTruncated":false}]});
        let mut rows = Vec::new();
        assert!(adopt_rows(&mut rows, &[snapshot.clone()], &target, true));
        snapshot["steps"][0]["outputTail"] = json!("second\nthird");
        snapshot["steps"][0]["outputTruncated"] = json!(true);
        assert!(adopt_rows(&mut rows, &[snapshot.clone()], &target, false));
        snapshot["revision"] = json!(1);
        snapshot["steps"][0]["outputTail"] = json!("stale");
        assert!(adopt_rows(&mut rows, &[snapshot], &target, false));
        assert_eq!(rows[0].output[0].tail, "second\nthird");
        assert!(rows[0].output[0].truncated);
    }

    #[test]
    fn pending_start_keeps_its_slot_while_cancel_uses_independent_transport() {
        let tickets = Rc::new(Cell::new(0));
        let mut state = BusinessPanelState::new(DOMAIN, tickets.clone());
        let mut control = BusinessPanelState::new(DOMAIN, tickets);
        let scope = BusinessScope { target: Some(ConversationTarget::new_session("/project".into())), epoch: 1, selection: 1, active: true };
        state.set_scope(scope.clone()); control.set_scope(scope.clone());
        let start = state.request("verification.start", json!({"kinds":["test"],"confirmedCwd":"/project"})).unwrap();
        assert!(state.busy());
        assert!(!control.busy());
        let cancel = control.request("verification.cancel", json!({"id":"run","expectedRevision":4,"confirmedCwd":"/project","confirmedTargetId":"run"})).unwrap();
        assert!(state.can_dispatch(&start)); assert!(control.can_dispatch(&cancel));
        assert_ne!(start.ticket, cancel.ticket);
        let mut payload = cancel.params.clone(); payload["payload"] = json!({"run":{}});
        let response = Response { ticket: cancel.ticket, connection_epoch: 1, id: 2, method: AgentMethod::BusinessRequest, result: Ok(payload) };
        assert!(state.receive(&response).is_none());
        assert!(control.receive(&response).unwrap().current);
        assert!(state.busy()); assert!(!control.busy());
        let mut changed = scope; changed.selection = 2;
        state.set_scope(changed.clone()); control.set_scope(changed);
        assert!(state.busy());
        state.owner_closed(2); assert!(state.busy());
        state.owner_closed(1); assert!(!state.busy());
    }
}
