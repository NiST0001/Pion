//! P4 capabilities/policy projection. Constructors and scope changes perform no IO.
//! Hidden panels retain transport pending; only actual replies/rejection/owner close drain it.
use std::{cell::Cell, rc::Rc};
use gpui::{div, prelude::*, px, rgb, Context, Entity, EntityInputHandler, EventEmitter, Pixels, Window};
use gpui_base::input::{InputEvent, InputState};
use serde_json::{json, Value};
use crate::{agent_wire::Response, business_wire::{BusinessPanelState, BusinessRequest, BusinessScope, PanelReadQueue},
    p4_models::panel_style, theme::NativePalette};
#[path = "panel_controls.rs"]
mod controls;
#[path = "notification_settings.rs"]
mod notification_settings;
use notification_settings::NotificationSettings;
use crate::conversation_state::ConversationMode;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModeOperation { Get, PlanSet, YoloSet }
/// Bounded, validated display receipt. It carries no approval authority.
#[derive(Clone, Debug)]
pub struct ModeChanged {
    pub scope: BusinessScope,
    pub mode: Option<ConversationMode>,
    pub backend_id: String,
    pub backend_active: bool,
    pub operation: ModeOperation,
}
impl ModeChanged {
    pub fn composer_mode(&self, current: &BusinessScope) -> Option<ConversationMode> {
        if self.operation != ModeOperation::PlanSet || !self.backend_active || self.backend_id.is_empty()
            || !current.active || current.target.is_none() || &self.scope != current { return None; }
        self.mode
    }
}
const CATEGORIES: [&str; 5] = ["read", "write", "shell", "network", "external"];
const SAFE: u64 = 9_007_199_254_740_991;
#[derive(Clone)]
struct Item { id: String, kind: String, label: String, desired: bool, available: bool }
struct Snapshot { revision: u64, catalogue: String, items: Vec<Item>, application: String }
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModeSnapshot { pub backend_id: String, mode: Option<String>, pub yolo: bool, pub subagents: Option<bool>, pub active: bool }
impl ModeSnapshot {
    pub fn conversation_mode(&self) -> Option<ConversationMode> {
        match self.mode.as_deref()? {
            "plan" => Some(ConversationMode::Plan),
            "build" => Some(ConversationMode::Build),
            _ => None,
        }
    }
    pub fn parse(v: &Value) -> Option<Self> {
        if v.get("supported").is_some() { return None; }
        let backend_id = text(&v["backendId"])?;
        if backend_id.is_empty() { return None; }
        let mode = match v.get("mode")? {
            Value::Null => None,
            value => Some(value.as_str().filter(|s| matches!(*s, "plan" | "build"))?.to_string()),
        };
        Some(Self { backend_id, mode, yolo: v["yolo"].as_bool()?, subagents: v["subagents"].as_bool(), active: v["active"].as_bool()? })
    }
}
fn text(v: &Value) -> Option<String> {
    v.as_str().map(str::to_owned)
}
fn valid_id(id: &str, kind: &str) -> bool {
    let group = if kind == "subagent" { "tool" } else { kind };
    let Some(suffix) = id.strip_prefix(&format!("{group}:")) else { return false; };
    if group == "tool" {
        !suffix.is_empty()
            && suffix.bytes().enumerate().all(|(i, b)| b.is_ascii_alphanumeric() || b == b'_' || (i > 0 && matches!(b, b'.' | b'-')))
    } else { suffix.len() == 64 && suffix.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) }
}
impl Snapshot {
    fn parse(v: &Value) -> Option<Self> {
        let revision = v["revision"].as_u64().filter(|n| *n <= SAFE)?;
        let catalogue = text(&v["catalogueRevision"])?;
        if catalogue.len() != 64 || !catalogue.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) { return None; }
        let rows = v["items"].as_array()?;
        let mut items = Vec::new();
        let mut ids = std::collections::BTreeSet::new();
        for row in rows {
            let id = text(&row["id"])?; let kind = text(&row["kind"])?;
            if !matches!(kind.as_str(), "tool" | "mcp" | "skill" | "extension" | "subagent") || !ids.insert(id.clone())
                || !valid_id(&id, &kind)
                || (kind == "subagent" && id != "tool:pion_subagents") { return None; }
            items.push(Item { id, kind, label: text(&row["label"])?, desired: row["enabled"].as_bool()?, available: row["available"].as_bool()? });
        }
        let state = v["application"]["state"].as_str()?;
        if !matches!(state, "applied" | "pending" | "applying" | "failed" | "no-backend") { return None; }
        let requested = v["application"]["requestedRevision"].as_u64().filter(|n| *n <= SAFE)?;
        if requested != revision { return None; }
        let applied = match v["application"].get("appliedRevision") {
            None => "未知".into(), Some(n) => n.as_u64().filter(|n| *n <= SAFE)?.to_string(),
        };
        Some(Self { revision, catalogue, items, application: format!("{state} · desired r{requested} · applied r{applied}") })
    }
}
#[derive(Clone, Debug, PartialEq)]
struct Policy { cwd: String, policy_root: String, source_cwd: Option<String>, revision: String, rules: [String; 5], source: PolicySource }
#[derive(Clone, Copy, Debug, PartialEq)]
enum PolicySource { Default, Inherited, Local }
impl Policy {
    fn parse(v: &Value) -> Option<Self> {
        let path = |key: &str| text(&v[key]).filter(|s| !s.is_empty());
        let cwd = path("cwd")?;
        let policy_root = path("policyRoot")?;
        let source_cwd = match v.get("sourceCwd")? { Value::Null => None, _ => Some(path("sourceCwd")?) };
        let revision = text(&v["revision"])?;
        if revision.len() != 64 || !revision.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)) { return None; }
        let source = match (v["source"].as_str()?, source_cwd.as_deref()) {
            ("default", None) => PolicySource::Default,
            ("local", Some(source)) if source == cwd && cwd == policy_root => PolicySource::Local,
            ("inherited", Some(source)) if source != cwd || policy_root != cwd => PolicySource::Inherited,
            _ => return None,
        };
        let rules = v["rules"].as_object()?;
        if rules.len() != CATEGORIES.len() { return None; }
        let values: Option<Vec<_>> = CATEGORIES.iter().map(|key| {
            rules.get(*key)?.as_str().filter(|s| matches!(*s, "allow" | "ask" | "deny")).map(str::to_owned)
        }).collect();
        Some(Self { cwd, policy_root, source_cwd, revision, rules: values?.try_into().ok()?, source })
    }
    fn patch(&self, draft: &[String; 5]) -> Option<Value> {
        let rules: serde_json::Map<_, _> = CATEGORIES.iter().zip(self.rules.iter().zip(draft))
            .filter(|(_, (saved, edit))| saved != edit)
            .map(|(key, (_, value))| (key.to_string(), json!(value))).collect();
        (!rules.is_empty()).then(|| json!({"rules":rules,"expectedRevision":self.revision}))
    }
    fn reset_args(&self) -> Option<Value> { (self.source == PolicySource::Local).then(|| json!({"expectedRevision":self.revision})) }
    fn confirms(&self, args: &Value) -> bool {
        args["rules"].as_object().is_some_and(|rules| !rules.is_empty() && rules.iter().all(|(k, v)| {
            CATEGORIES.iter().position(|category| k == category).is_some_and(|i| v.as_str() == Some(&self.rules[i]))
        }))
    }
}
/// Existing wire arguments for an explicit user action (slash or button).
pub fn yolo_set_args(backend_id: &str, enabled: bool) -> Value {
    if enabled { json!({"expectedBackendId":backend_id,"enabled":true,"confirmed":true}) }
    else { json!({"expectedBackendId":backend_id,"enabled":false}) }
}

pub fn confirms_mode(operation: &str, args: &Value, mode: &ModeSnapshot) -> bool {
    if operation == "mode.get" { return true; }
    if !mode.active || args["expectedBackendId"] != mode.backend_id { return false; }
    match (operation, args["enabled"].as_bool()) {
        ("plan.set", Some(want)) => mode.mode.as_deref() == Some(if want { "plan" } else { "build" }),
        ("yolo.set", Some(want)) => want == mode.yolo,
        ("subagents.set", Some(want)) => mode.subagents == Some(want),
        _ => false,
    }
}
fn confirms_capabilities(operation: &str, args: &Value, old: Option<&Snapshot>, next: &Snapshot) -> bool {
    if operation == "snapshot" { return old.is_none_or(|s| next.revision >= s.revision); }
    let Some(expected) = args["expectedRevision"].as_u64() else { return false; };
    if old.is_none_or(|s| s.revision != expected || args["catalogueRevision"] != s.catalogue)
        || expected.checked_add(1) != Some(next.revision) { return false; }
    let change = &args["change"];
    change["type"] == "preset" || (change["type"] == "toggle" && next.items.iter().any(|item| {
        change["id"] == item.id && change["enabled"].as_bool() == Some(item.desired)
    }))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CapabilitiesPage { Tools, Security, Questions, Notifications }
pub type RustCapabilitiesPanel = CapabilitiesPanel;
pub struct CapabilitiesPanel {
    state: BusinessPanelState, palette: NativePalette, snapshot: Option<Snapshot>,
    policy: Option<Policy>, policy_draft: Option<[String; 5]>, policy_fresh: bool, confirm_reset: bool,
    question: Option<String>, question_input: Entity<InputState>, question_unlimited: bool,
    question_baseline: Option<Option<u64>>, question_dirty: bool, _question_subscription: gpui::Subscription,
    page: CapabilitiesPage, owner_scope: BusinessScope, reads: PanelReadQueue, trust: Option<Value>,
    error: Option<&'static str>,
    mode: Option<ModeSnapshot>, confirm_plan_exit: bool,
    pending: Option<BusinessRequest>, stamp: Rc<()>, caps_fresh: bool,
    notifications: NotificationSettings,
    topbar_inset: Pixels,
}
impl EventEmitter<BusinessRequest> for CapabilitiesPanel {}
impl EventEmitter<ModeChanged> for CapabilitiesPanel {}
impl CapabilitiesPanel {
    pub fn can_dispatch(&self, request: &BusinessRequest) -> bool { self.state.can_dispatch(request) || self.notifications.can_dispatch(request) }
    pub fn new(tickets: Rc<Cell<u64>>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let question_input = cx.new(|cx| InputState::new(window, cx).default_value("10"));
        let subscription = cx.subscribe(&question_input, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                let draft = if this.question_unlimited { Some(None) } else { parse_question_minutes(this.question_input.read(cx).value().as_ref()).map(Some) };
                this.question_dirty = this.question_baseline.is_none() || draft != this.question_baseline;
                cx.notify();
            }
        });
        Self { question_input, question_unlimited: false, question_baseline: None, question_dirty: false, _question_subscription: subscription,
            page: CapabilitiesPage::Tools, owner_scope: BusinessScope { target: None, epoch: 0, selection: 0, active: false }, reads: PanelReadQueue::new(), trust: None, notifications: NotificationSettings::new(tickets.clone()), topbar_inset: px(0.), state: BusinessPanelState::new("capabilities", tickets), palette: NativePalette::default(), snapshot: None, policy: None, policy_draft: None, policy_fresh: false, confirm_reset: false,
            question: None, error: None, mode: None, confirm_plan_exit: false, pending: None, stamp: Rc::new(()), caps_fresh: false }
    }
    pub fn set_scope(&mut self, scope: BusinessScope, cx: &mut Context<Self>) {
        let epoch_changed = self.owner_scope.epoch != scope.epoch;
        let changed = epoch_changed || self.owner_scope.selection != scope.selection || self.owner_scope.target != scope.target;
        if changed {
            self.reads.retire(); self.trust = None;
            self.stamp = Rc::new(()); self.caps_fresh = false;
            self.snapshot = None; self.policy = None; self.policy_draft = None; self.policy_fresh = false;
            if epoch_changed { self.question = None; self.question_baseline = None; self.question_dirty = false; }
            self.error = None; self.mode = None; self.confirm_plan_exit = false; self.confirm_reset = false;
        }
        self.notifications.set_scope(&scope);
        self.owner_scope = scope;
        self.sync_scope(); cx.notify();
    }
    fn sync_scope(&mut self) {
        let mut scope = self.owner_scope.clone();
        if self.page == CapabilitiesPage::Questions { scope.target = None; scope.selection = 1; }
        self.state.set_scope(scope);
    }
    pub fn set_page(&mut self, page: &str, cx: &mut Context<Self>) {
        let page = match page { "security" | "permissions" | "trust" => CapabilitiesPage::Security,
            "questions" => CapabilitiesPage::Questions, "notifications" => CapabilitiesPage::Notifications, _ => CapabilitiesPage::Tools };
        if self.page != page { self.page = page; self.reads.retire(); self.sync_scope(); }
        cx.notify();
    }
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.error = None;
        let reads = match self.page {
            CapabilitiesPage::Tools => {
                let mut reads = vec![("snapshot", json!({}))];
                if self.owner_scope.target.is_some() { reads.push(("mode.get", json!({}))); }
                reads
            },
            CapabilitiesPage::Security if self.owner_scope.target.is_some() => vec![("trust.get", json!({})), ("policy.get", json!({}))],
            CapabilitiesPage::Questions => vec![("question.get", json!({}))],
            CapabilitiesPage::Notifications => { self.notifications.refresh(cx); vec![] },
            _ => vec![],
        };
        self.reads.restart(reads); self.pump(cx); cx.notify();
    }
    fn pump(&mut self, cx: &mut Context<Self>) {
        if let Some(request) = self.reads.next(&mut self.state) { self.emit_request(request, cx); }
    }
    pub fn settings_composing(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.page == CapabilitiesPage::Questions && self.question_input.update(cx, |input, cx| input.marked_text_range(window, cx).is_some())
    }
    pub fn set_palette(&mut self, palette: NativePalette, cx: &mut Context<Self>) { self.palette = palette; cx.notify(); }
    pub fn set_topbar_inset(&mut self, inset: Pixels, cx: &mut Context<Self>) {
        if self.topbar_inset == inset { return; }
        self.topbar_inset = inset;
        cx.notify();
    }
    pub fn receive(&mut self, response: &Response, cx: &mut Context<Self>) -> bool {
        if self.notifications.receive(response) { self.notifications.pump(cx); cx.notify(); return true; }
        let Some(reply) = self.state.receive(response) else { return false; };
        let pending = self.pending.take();
        let args = pending.as_ref().map(|p| &p.params["args"]).unwrap_or(&Value::Null);
        let plan_current = self.reads.settled(!reply.error);
        if reply.current && (plan_current || !matches!(reply.operation.as_str(), "snapshot" | "policy.get" | "trust.get" | "question.get" | "mode.get")) {
            self.error = None;
            if reply.operation_completed() {
                self.pump(cx); cx.notify(); return true;
            }
            if reply.operation.starts_with("policy.") { self.policy_fresh = false; }
            if matches!(reply.operation.as_str(), "snapshot" | "update") { self.caps_fresh = false; }
            if reply.error {
                self.error = Some("请求失败；请显式重试");
            }
            else if reply.payload["supported"] == false {
                self.error = Some("当前操作待接线（not-supported）");
            }
            else { match reply.operation.as_str() {
                "mode.get" | "yolo.set" | "plan.set" => {
                    match ModeSnapshot::parse(&reply.payload) {
                        Some(mode) if confirms_mode(&reply.operation, args, &mode) => {
                            let operation = match reply.operation.as_str() {
                                "plan.set" => ModeOperation::PlanSet, "yolo.set" => ModeOperation::YoloSet, _ => ModeOperation::Get,
                            };
                            cx.emit(ModeChanged { scope: self.state.scope().clone(),
                                mode: mode.conversation_mode(),
                                backend_id: mode.backend_id.clone(), backend_active: mode.active, operation });
                            self.mode = Some(mode);
                        }, _ => self.error = Some("模式请求失败，可用 /debug 查看诊断"),
                    }
                },
                "snapshot" | "update" => { match Snapshot::parse(&reply.payload) {
                    Some(s) if confirms_capabilities(&reply.operation, args, self.snapshot.as_ref(), &s) => {
                        self.caps_fresh = true; self.snapshot = Some(s);
                    }, _ => self.error = Some("能力回执未获确认，请重试"),
                } },
                "policy.get" | "policy.set" | "policy.reset" => {
                    let saving = reply.operation == "policy.set";
                    let reading = reply.operation == "policy.get";
                    let parsed = Policy::parse(&reply.payload)
                        .filter(|policy| self.state.scope().target.as_ref().is_some_and(|t| t.cwd == policy.cwd))
                        .filter(|policy| reading || self.policy.as_ref().is_some_and(|old| {
                        old.cwd == policy.cwd && old.policy_root == policy.policy_root && args["expectedRevision"] == old.revision
                            && if saving { policy.source_cwd.as_ref() == Some(&policy.policy_root) && policy.confirms(args) }
                            else { old.reset_args().is_some() && policy.source != PolicySource::Local }
                    }));
                    if let Some(policy) = parsed {
                        // Reapply only dirty fields after a deliberate reread.
                        let mut next = policy.rules.clone();
                        if reading {
                            if let (Some(old), Some(draft)) = (&self.policy.as_ref().filter(|old| old.cwd == policy.cwd), &self.policy_draft) {
                                for (i, value) in draft.iter().enumerate() {
                                    if *value != old.rules[i] { next[i] = value.clone(); }
                                }
                            }
                        }
                        self.policy_fresh = true; self.policy_draft = Some(next); self.policy = Some(policy);
                    } else { self.error = Some("权限回执未获确认，请重试"); }
                },
                "trust.get" | "trust.set" => {
                    let v = &reply.payload;
                    if v["cwd"].as_str() == self.state.scope().target.as_ref().map(|t| t.cwd.as_str())
                        && v["requiresTrust"].is_boolean()
                        && matches!(v["decision"].as_str(), Some("trusted" | "untrusted" | "ask"))
                        && matches!(v["source"].as_str(), Some("not-required" | "saved" | "inherited" | "default"))
                        && (reply.operation == "trust.get" || match args["trusted"].as_bool() {
                            Some(true) => v["decision"] == "trusted", Some(false) => v["decision"] == "untrusted",
                            None => v["source"] != "saved",
                        }) {
                        self.trust = Some(v.clone());
                    } else { self.error = Some("项目信任回执无效"); }
                },
                "question.get" | "question.set" => {
                    let question = match &reply.payload["timeoutMinutes"] {
                        Value::Null if reply.payload.get("timeoutMinutes").is_some() => Some("不自动超时".into()),
                        n => n.as_u64().filter(|n| (1..=QUESTION_MAX_MINUTES).contains(n)).map(|n| format!("{n} 分钟")),
                    };
                    if question.is_none() {
                        self.error = Some("提问设置回执无效");
                    } else {
                        let minutes = reply.payload["timeoutMinutes"].as_u64();
                        let draft = if self.question_unlimited { Some(None) } else { parse_question_minutes(self.question_input.read(cx).value().as_ref()).map(Some) };
                        let matches_saved = reply.operation == "question.set" && draft.map(|v| json!(v)).as_ref() == Some(&args["timeoutMinutes"]);
                        if !self.question_dirty || matches_saved {
                            self.question_unlimited = minutes.is_none(); self.question_dirty = false;
                        }
                        self.question_baseline = Some(minutes); self.question = question;
                    }
                }, _ => self.error = Some("操作待接线"),
            } }
        }
        if plan_current && self.error.is_some() { self.reads.retire(); }
        self.pump(cx); cx.notify(); true
    }
    pub fn rejected(&mut self, ticket: u64, cx: &mut Context<Self>) {
        if self.notifications.rejected(ticket) { self.notifications.pump(cx); cx.notify(); return; }
        let Some(p) = self.pending.as_ref().filter(|p| p.ticket == ticket) else { return; };
        let current = self.state.can_dispatch(p);
        let mutation = !matches!(p.params["operation"].as_str(), Some("snapshot" | "policy.get" | "trust.get" | "question.get" | "mode.get"));
        self.pending = None; self.state.rejected(ticket);
        let plan_current = self.reads.settled(false);
        if current && (plan_current || mutation) { self.error = Some("请求未进入传输"); }
        self.pump(cx); cx.notify();
    }
    pub fn owner_closed(&mut self, epoch: u64, cx: &mut Context<Self>) {
        self.notifications.owner_closed(epoch);
        self.state.owner_closed(epoch);
        if !self.state.busy() { self.pending = None; self.reads.settled(false); }
        if self.state.scope().epoch == epoch {
            self.set_scope(BusinessScope { active: false, ..self.state.scope().clone() }, cx);
            self.error = Some("连接已关闭");
        }
        cx.notify();
    }
    fn request(&mut self, operation: &str, args: Value, cx: &mut Context<Self>) {
        if self.state.scope().target.is_none() && !operation.starts_with("question.") && !matches!(operation, "snapshot" | "update") { self.error = Some("请选择项目以查看项目设置"); cx.notify(); return; }
        if operation == "update" && !self.caps_fresh { return; }
        let policy = self.policy.as_ref().zip(self.policy_draft.as_ref());
        if operation == "policy.set" && (!self.policy_fresh || policy.and_then(|(p, d)| p.patch(d)).as_ref() != Some(&args)) { return; }
        if operation == "policy.reset" && (!self.policy_fresh || !self.confirm_reset || !policy.is_some_and(|(p, d)| p.reset_args().as_ref() == Some(&args) && &p.rules == d)) { return; }
        if operation == "question.set" && self.question.is_none() { return; }
        if operation == "yolo.set" && args["enabled"] == true && args["confirmed"] != true { return; }
        if operation == "plan.set" && args["enabled"] == false && (!self.confirm_plan_exit
            || self.mode.as_ref().and_then(ModeSnapshot::conversation_mode) != Some(ConversationMode::Plan)) { return; }
        if matches!(operation, "plan.set" | "yolo.set")
            && !self.mode.as_ref().is_some_and(|m| m.active && args["expectedBackendId"].as_str() == Some(m.backend_id.as_str())) {
            self.error = Some("当前运行时已变化，请重新读取"); cx.notify(); return;
        }
        if let Some(request) = self.state.request(operation, args) { self.emit_request(request, cx); }
    }
    fn emit_request(&mut self, request: BusinessRequest, cx: &mut Context<Self>) {
        self.stamp = Rc::new(()); self.pending = Some(request.clone());
        self.error = None; self.confirm_plan_exit = false; self.confirm_reset = false;
        cx.emit(request); cx.notify();
    }
    fn action(&self, id: impl Into<gpui::ElementId>, label: impl Into<gpui::SharedString>, operation: &'static str, args: Value, cx: &mut Context<Self>) -> gpui_base::Button {
        let stamp = self.stamp.clone();
        let mode_backend = self.mode.as_ref().map(|m| m.backend_id.clone());
        controls::button(id, label, self.palette).disabled(!self.state.scope().active || (self.state.scope().target.is_none() && !operation.starts_with("question.") && !matches!(operation, "snapshot" | "update")) || self.state.busy())
            .on_click(cx.listener(move |this, _, _, cx| {
            if !Rc::ptr_eq(&this.stamp, &stamp) { return; }
            if matches!(operation, "plan.set" | "yolo.set")
                && (this.mode.as_ref().map(|m| m.backend_id.clone()) != mode_backend
                    || !this.mode.as_ref().is_some_and(|m| m.active)
                    || args["expectedBackendId"].as_str() != mode_backend.as_deref()) { return; }
            this.request(operation, args.clone(), cx);
        }))
    }
    fn change_action(&self, id: impl Into<gpui::ElementId>, label: impl Into<gpui::SharedString>, change: Value, cx: &mut Context<Self>) -> gpui_base::Button {
        let s = self.snapshot.as_ref().expect("rendered snapshot");
        self.action(id, label, "update", json!({"expectedRevision":s.revision,"catalogueRevision":s.catalogue,"change":change}), cx)
    }
}
impl Render for CapabilitiesPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.palette.colors();
        let scroller = div().id("p4-capabilities").size_full().min_h_0().flex().flex_col().overflow_y_scroll()
            .text_color(rgb(c.text)).text_size(px(12.));
        let (title, detail) = match self.page {
            CapabilitiesPage::Tools => ("工具与能力", "管理工具、技能和扩展的可用范围。"),
            CapabilitiesPage::Security => ("项目安全", "查看项目信任状态，调整权限规则。"),
            CapabilitiesPage::Questions => ("提问设置", "设置 AI 提问的等待时长。"),
            CapabilitiesPage::Notifications => ("系统通知", "会话完成与权限提醒。"),
        };
        let page = panel_style::settings_page(self.palette).child(panel_style::settings_header(title, detail, self.palette));
        let finish = |body| scroller.child(panel_style::scroll_body(self.topbar_inset, page.child(body)));
        if !self.state.scope().active { return finish(div()); }
        if self.page == CapabilitiesPage::Notifications { return finish(self.notifications.section(self.palette, cx)); }
        let mut panel = panel_style::settings_surface(self.palette, cx);

        if let Some(error) = self.error { panel = panel.child(div().text_color(rgb(c.warm)).child(error)); }
        if self.error.is_some() {
            panel = panel.child(controls::button("caps-retry", "重试", self.palette).disabled(self.state.busy())
                .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))));
        }
        if self.page == CapabilitiesPage::Tools {
        if self.owner_scope.target.is_none() { panel = panel.child("当前显示全局资源偏好；选择项目后补充项目资源与现存会话模式。"); }
        if let Some(s) = &self.snapshot {
            panel = panel.child(format!("{} · catalogue {}", s.application, s.catalogue));
            if self.caps_fresh && !self.state.busy() {
                let mut presets = div().flex().flex_wrap().gap_2();
                for (preset, label) in [("minimal", "极简"), ("standard", "标准"), ("no-skills", "无 Skill")] {
                    presets = presets.child(self.change_action(format!("caps-{preset}"), label, json!({"type":"preset","preset":preset}), cx));
                }
                panel = panel.child(presets).child("预设仅本次批量保存；开启仍受信任、权限及计划模式约束");
            }
            for (kind, heading) in [("tool", "编码工具"), ("subagent", "子代理"), ("mcp", "MCP"), ("skill", "Skill"), ("extension", "扩展")] {
                panel = panel.child(div().pt_3().text_size(px(18.)).font_weight(gpui::FontWeight::SEMIBOLD).child(heading));
                for (i, row) in s.items.iter().enumerate().filter(|(_, r)| r.kind == kind) {
                    let label = format!("{} · {} · {}", row.label, if row.desired { "已开启" } else { "已关闭" }, if row.available { "可用" } else { "当前不可用" });
                    if self.state.busy() || !self.caps_fresh { panel = panel.child(label); }
                    else {
                        let id = row.id.clone(); let enabled = !row.desired;
                        panel = panel.child(self.change_action(format!("caps-item-{i}"), label, json!({"type":"toggle","id":id,"enabled":enabled}), cx));
                    }
                }
            }
        }
        }
        if self.page == CapabilitiesPage::Security {
        if let Some(trust) = &self.trust {
            panel = panel.child(format!("项目资源信任：{} · 来源 {} · 需要信任 {}", trust["decision"].as_str().unwrap_or(""), trust["source"].as_str().unwrap_or(""), trust["requiresTrust"].as_bool().unwrap_or(false)));
            if let Some(path) = text(&trust["decisionPath"]) { panel = panel.child(format!("继承来源：{path}")); }
            panel = panel.child("信任后项目扩展、技能及 MCP 可按原策略加载；权限确认继续独立生效。");
            for (id, label, trusted) in [("trust-on", "信任项目资源", Some(true)), ("trust-off", "拒绝项目资源", Some(false)), ("trust-inherit", "恢复继承", None)] {
                panel = panel.child(self.action(id, label, "trust.set", json!({"trusted":trusted}), cx));
            }
        }
        if self.owner_scope.target.is_none() { panel = panel.child("选择项目后显示资源信任与权限。全局提问和通知可直接设置。"); }
        if let Some(target) = &self.state.scope().target {
            panel = panel.child(format!("当前项目：{} · 权限/信任选择仅归此 owner 与 cwd", target.cwd));
        }
        panel = panel.child("项目权限 · 局部补丁沿真实策略 owner 合并继承 deny");

        if let (Some(policy), Some(draft)) = (&self.policy, &self.policy_draft) {
            let edit = self.policy_fresh && !self.state.busy();
            let source = match policy.source {
                PolicySource::Default => "默认规则",
                PolicySource::Inherited => "继承规则",
                PolicySource::Local => "本地规则",
            };
            panel = panel.child(format!("{}来源：{} {}", if self.policy_fresh { "" } else { "上次读取 · " }, source, policy.source_cwd.as_deref().unwrap_or("")));
            if policy.policy_root != policy.cwd {
                panel = panel.child(format!("修改将保存到共享项目：{}", policy.policy_root));
            }
            for (i, _category) in CATEGORIES.iter().enumerate() {
                let label = ["读取文件", "写入文件", "执行命令", "网络访问", "外部工具"][i];
                let mut line = panel_style::settings_row(label, &format!("已保存 {} · 草稿 {}", policy.rules[i], draft[i]), self.palette);
                if edit { for decision in ["ask", "deny", "allow"] {
                    let stamp = self.stamp.clone();
                    line = line.child(controls::button(format!("caps-policy-{i}-{decision}"), decision, self.palette)
                        .disabled(draft[i] == decision).on_click(cx.listener(move |this, _, _, cx| {
                            if !Rc::ptr_eq(&this.stamp, &stamp) || !this.policy_fresh || this.state.busy() { return; }
                            if let Some(draft) = &mut this.policy_draft { draft[i] = decision.into(); }
                            this.confirm_reset = false; cx.notify();
                        })));
                } }
                panel = panel.child(line);
            }
            if edit {
                if let Some(patch) = policy.patch(draft) {
                    panel = panel.child(self.action("caps-policy-save", "保存已修改规则", "policy.set", patch, cx));
                } else if let Some(reset) = policy.reset_args() {
                    if self.confirm_reset {
                        panel = panel.child(self.action("caps-policy-reset", "确认重置（将恢复继承或默认规则）", "policy.reset", reset, cx));
                    } else {
                        let stamp = self.stamp.clone();
                        panel = panel.child(controls::button("caps-reset-arm", "重置本项目规则…", self.palette)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if Rc::ptr_eq(&this.stamp, &stamp) && !this.state.busy() && this.policy_draft.as_ref().zip(this.policy.as_ref()).is_some_and(|(d, p)| d == &p.rules) {
                                    this.confirm_reset = true; cx.notify();
                                }
                            })));
                    }
                }
            }
        }
        panel = panel.child("工具请求的风险/canRemember:false 仍沿原审批；此页仅项目规则设置");
        }
        if self.page == CapabilitiesPage::Questions {
            if !self.question_dirty {
                if let Some(Some(minutes)) = self.question_baseline {
                    let value = minutes.to_string();
                    if self.question_input.read(cx).value().as_ref() != value
                        && !self.question_input.update(cx, |input, cx| input.marked_text_range(window, cx).is_some()) {
                        self.question_input.update(cx, |input, cx| input.set_value(value, window, cx));
                    }
                }
            }
            // Input changes are owned by this persistent form, independent of visibility gates.
            panel = panel.child("为下一道提问设置等待时间；当前提问继续使用原期限。")
                .child(panel_style::input(&self.question_input, self.palette, cx));
            panel = panel.child(controls::button("question-unlimited", if self.question_unlimited { "不自动超时 ✓" } else { "不自动超时" }, self.palette)
                .on_click(cx.listener(|this, _, _, cx| { this.question_unlimited = !this.question_unlimited; this.question_dirty = true; cx.notify(); })));
            let minutes = if self.question_unlimited { Some(None) } else { parse_question_minutes(self.question_input.read(cx).value().as_ref()).map(Some) };
            panel = panel.child("正整数分钟数；也可关闭自动超时。");
            if let Some(minutes) = minutes { panel = panel.child(self.action("question-save", "保存", "question.set", json!({"timeoutMinutes":minutes}), cx)); }
            panel = panel.child(controls::button("question-default", "恢复默认草稿", self.palette).on_click(cx.listener(|this, _, window, cx| {
                this.question_unlimited = false; this.question_dirty = true;
                this.question_input.update(cx, |input, cx| input.set_value("10", window, cx)); cx.notify();
            })));
        }
        if self.page == CapabilitiesPage::Tools {
        panel = panel.child("会话模式 · 仅操作现存活动后台，沿用执行层白名单及 deny");
        if let Some(mode) = &self.mode {
            panel = panel.child(format!("{} · mode {} · YOLO {} · active {}", mode.backend_id,
                mode.mode.as_deref().unwrap_or("unknown"), mode.yolo, mode.active));
            if mode.active && !self.state.busy() {
                if mode.conversation_mode() == Some(ConversationMode::Plan) {
                    if self.confirm_plan_exit {
                        panel = panel.child(if mode.yolo { "退出计划模式将恢复可用构建工具；当前 YOLO 已开启。" } else { "退出计划模式将恢复可用构建工具。" })
                            .child(self.action("caps-plan-confirm", "确认退出计划模式", "plan.set", json!({"expectedBackendId":mode.backend_id,"enabled":false}), cx))
                            .child(controls::button("caps-plan-cancel", "取消", self.palette).on_click(cx.listener(|this, _, _, cx| {
                                this.stamp = Rc::new(());
                                this.confirm_plan_exit = false; cx.notify();
                            })));
                    } else {
                        let stamp = self.stamp.clone();
                        panel = panel.child(controls::button("caps-plan-prepare", "退出计划模式…", self.palette).on_click(cx.listener(move |this, _, _, cx| {
                            if Rc::ptr_eq(&this.stamp, &stamp) && !this.state.busy()
                                && this.mode.as_ref().is_some_and(|m| m.active && m.conversation_mode() == Some(ConversationMode::Plan)) {
                                this.stamp = Rc::new(());
                                this.confirm_plan_exit = true; cx.notify();
                            }
                        })));
                    }
                } else if mode.conversation_mode() == Some(ConversationMode::Build) {
                    panel = panel.child(self.action("caps-plan-on", "开启计划模式", "plan.set", json!({"expectedBackendId":mode.backend_id,"enabled":true}), cx));
                }
                let label = if mode.yolo { "关闭 YOLO" } else { "开启 YOLO" };
                panel = panel.child(self.action("caps-yolo", label, "yolo.set", yolo_set_args(&mode.backend_id, !mode.yolo), cx));
            }
        }
        }
        finish(panel)
    }
}
const QUESTION_MAX_MINUTES: u64 = 0x7fff_ffff / 60_000;
fn parse_question_minutes(value: &str) -> Option<u64> {
    if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) { return None; }
    value.parse::<u64>().ok().filter(|n| (1..=QUESTION_MAX_MINUTES).contains(n))
}

#[cfg(test)]
mod mode_tests {
    use super::*;
    use crate::{agent_wire::AgentMethod, conversation_state::ConversationTarget};
    fn scope() -> BusinessScope {
        BusinessScope { target: Some(ConversationTarget::new_session("/project".into())), epoch: 2, selection: 3, active: true }
    }
    fn event() -> ModeChanged {
        ModeChanged { scope: scope(), mode: Some(ConversationMode::Plan), backend_id: "backend-1".into(),
            backend_active: true, operation: ModeOperation::PlanSet }
    }
    #[test]
    fn question_minutes_require_an_exact_positive_integer() {
        for value in ["1", "10", "300", "301", "35791"] { assert!(parse_question_minutes(value).is_some()); }
        for value in ["", "0", "1.5", " 10", "-1", "1e2", "35792", "9007199254740992"] { assert!(parse_question_minutes(value).is_none()); }
    }
    #[test]
    fn only_explicit_successful_plan_receipt_changes_composer_mode() {
        let mut e = event();
        assert_eq!(e.composer_mode(&scope()), Some(ConversationMode::Plan));
        e.mode = Some(ConversationMode::Build);
        assert_eq!(e.composer_mode(&scope()), Some(ConversationMode::Build));
        for operation in [ModeOperation::Get, ModeOperation::YoloSet] {
            e.operation = operation; assert_eq!(e.composer_mode(&scope()), None);
        }
        e = event(); e.backend_active = false; assert_eq!(e.composer_mode(&scope()), None);
        e = event(); e.mode = None; assert_eq!(e.composer_mode(&scope()), None);
    }
    #[test]
    fn cross_owner_selection_target_and_hidden_scope_keep_local_composer() {
        let e = event();
        let mut changed = scope(); changed.epoch += 1; assert_eq!(e.composer_mode(&changed), None);
        changed = scope(); changed.selection += 1; assert_eq!(e.composer_mode(&changed), None);
        changed = scope(); changed.active = false; assert_eq!(e.composer_mode(&changed), None);
        changed = scope(); changed.target = Some(ConversationTarget::new_session("/other".into()));
        assert_eq!(e.composer_mode(&changed), None);
        changed = scope(); changed.target = None; assert_eq!(e.composer_mode(&changed), None);
    }
    #[test]
    fn policy_edit_carries_only_dirty_fields_and_reset_needs_local_evidence() {
        let revision = "a".repeat(64);
        let mut receipt = json!({"cwd":"/project/child","policyRoot":"/project/child","source":"inherited","sourceCwd":"/project","revision":revision,
            "rules":{"read":"allow","write":"ask","shell":"deny","network":"deny","external":"ask"}});
        let saved = Policy::parse(&receipt).unwrap();
        assert!(saved.reset_args().is_none());
        assert_eq!(saved.patch(&saved.rules), None);
        let mut draft = saved.rules.clone();
        draft[1] = "deny".into();
        let patch = saved.patch(&draft).unwrap();
        assert_eq!(patch, json!({"rules":{"write":"deny"},"expectedRevision":revision}));
        assert!(!saved.confirms(&patch));
        receipt["source"] = json!("local");
        assert!(Policy::parse(&receipt).is_none());
        receipt["sourceCwd"] = json!("/project/child");
        receipt["rules"]["write"] = json!("deny");
        let local = Policy::parse(&receipt).unwrap();
        assert!(local.confirms(&patch) && local.reset_args().is_some());
        assert_eq!(local.rules[2], "deny");
        receipt["source"] = json!("saved");
        assert!(Policy::parse(&receipt).is_none());
    }
    #[test]
    fn capability_write_receipt_requires_revision_and_actual_desired_state() {
        let catalogue = "a".repeat(64);
        let mut v = json!({"revision":2, "catalogueRevision":catalogue,
            "items":[{"id":"tool:read","kind":"tool","label":"read","enabled":false,"available":true}],
            "application":{"state":"pending","requestedRevision":2,"appliedRevision":1}});
        let old = Snapshot::parse(&v).unwrap();
        let args = json!({"expectedRevision":2,"catalogueRevision":catalogue,
            "change":{"type":"toggle","id":"tool:read","enabled":true}});
        assert!(!confirms_capabilities("update", &args, Some(&old), &old));
        v["revision"] = json!(3); v["application"]["requestedRevision"] = json!(3);
        assert!(!confirms_capabilities("update", &args, Some(&old), &Snapshot::parse(&v).unwrap()));
        v["items"][0]["enabled"] = json!(true);
        let next = Snapshot::parse(&v).unwrap();
        assert!(confirms_capabilities("update", &args, Some(&old), &next));
        assert!(next.application.contains("pending · desired r3 · applied r1"));
    }
    #[test]
    fn explicit_yolo_toggle_uses_existing_wire_arguments() {
        let mut state = BusinessPanelState::new("capabilities", Rc::new(Cell::new(0)));
        state.set_scope(scope());
        let request = state.request("yolo.set", yolo_set_args("b", true)).unwrap();
        assert_eq!(request.params["args"], json!({"expectedBackendId":"b","enabled":true,"confirmed":true}));
        assert_eq!(yolo_set_args("b", false), json!({"expectedBackendId":"b","enabled":false}));
    }
    #[test]
    fn mode_snapshot_identity_and_local_revision_gate_precede_event_emission() {
        let valid = json!({"backendId":"b","mode":"plan","yolo":true,"active":true});
        assert!(ModeSnapshot::parse(&valid).is_some());
        assert!(ModeSnapshot::parse(&json!({"backendId":"b".repeat(257),"mode":"plan","yolo":true,"active":true})).is_some());
        for bad in [json!({"backendId":"","mode":"plan","yolo":true,"active":true}),
            json!({"backendId":"b","mode":"unknown","yolo":true,"active":true})] {
            assert!(ModeSnapshot::parse(&bad).is_none());
        }
        let mut state = BusinessPanelState::new("capabilities", Rc::new(Cell::new(0)));
        state.set_scope(scope());
        let request = state.request("plan.set", json!({"expectedBackendId":"b","enabled":true})).unwrap();
        state.set_scope(BusinessScope { active: false, ..scope() }); state.set_scope(scope());
        let mut result = request.params; result["payload"] = valid;
        let reply = state.receive(&Response { ticket: request.ticket, connection_epoch: 2, id: 1,
            method: AgentMethod::BusinessRequest, result: Ok(result) }).unwrap();
        assert!(!reply.current); assert!(!reply.error);
    }
}
