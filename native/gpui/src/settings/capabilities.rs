//! P4 capabilities/policy projection. Constructors and scope changes perform no IO.
//! Hidden panels retain transport pending; only actual replies/rejection/owner close drain it.
use crate::scroll::SmoothViewport;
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
#[path = "capabilities/tools.rs"]
mod tools;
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
use crate::agent_wire::SAFE_INTEGER as SAFE;
#[derive(Clone)]
struct Item { id: String, group: String, label: String, desired: bool, available: bool }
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
                || (kind == "subagent" && id != "tool:oneiron_subagents") { return None; }
            let group = if kind == "tool" && (row["origin"] == "mcp" || id.starts_with("tool:mcp__")) {
                "mcp".into()
            } else { kind };
            items.push(Item { id, group, label: text(&row["label"])?, desired: row["enabled"].as_bool()?, available: row["available"].as_bool()? });
        }
        let state = v["application"]["state"].as_str()?;
        let status = match state {
            "applied" => "已应用", "pending" => "等待会话空闲", "applying" => "正在应用",
            "failed" => "应用失败", "no-backend" => "尚无活动会话", _ => return None,
        };
        let requested = v["application"]["requestedRevision"].as_u64().filter(|n| *n <= SAFE)?;
        if requested != revision { return None; }
        let application = match v["application"].get("appliedRevision") {
            Some(n) => {
                let applied = n.as_u64().filter(|n| *n <= SAFE)?;
                if applied == requested { status.to_owned() }
                else { format!("{status} · 当前版本 {applied}，目标版本 {requested}") }
            }
            None => status.to_owned(),
        };
        Some(Self { revision, catalogue, items, application })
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
        let source_cwd = text(&v["sourceCwd"]);
        let revision = text(&v["revision"])?;
        let source = match v["source"].as_str()? {
            "default" => PolicySource::Default,
            "local" => PolicySource::Local,
            "inherited" => PolicySource::Inherited,
            _ => return None,
        };
        let rules = v["rules"].as_object()?;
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
    policy: Option<Policy>, policy_draft: Option<[String; 5]>,
    question: Option<String>, question_input: Entity<InputState>, question_unlimited: bool,
    question_baseline: Option<Option<u64>>, question_dirty: bool, _question_subscription: gpui::Subscription,
    page: CapabilitiesPage, owner_scope: BusinessScope, reads: PanelReadQueue, trust: Option<Value>,
    error: Option<&'static str>,
    servers: std::collections::BTreeMap<String, pion_ui::animation::Disclosure>,
    pending: Option<BusinessRequest>, stamp: Rc<()>, caps_fresh: bool,
    notifications: NotificationSettings,
    mcp: pion_ui::animation::Disclosure,
    mcp_frame: Option<std::time::Instant>,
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
        Self { mcp: pion_ui::animation::Disclosure::new(false), mcp_frame: None,
            question_input, question_unlimited: false, question_baseline: None, question_dirty: false, _question_subscription: subscription,
            page: CapabilitiesPage::Tools, owner_scope: BusinessScope { target: None, epoch: 0, selection: 0, active: false }, reads: PanelReadQueue::new(), trust: None, notifications: NotificationSettings::new(tickets.clone()), topbar_inset: px(0.), state: BusinessPanelState::new("capabilities", tickets), palette: NativePalette::default(), snapshot: None, policy: None, policy_draft: None,
            question: None, error: None, servers: Default::default(), pending: None, stamp: Rc::new(()), caps_fresh: false }
    }
    pub fn set_scope(&mut self, scope: BusinessScope, cx: &mut Context<Self>) {
        let epoch_changed = self.owner_scope.epoch != scope.epoch;
        let changed = epoch_changed || self.owner_scope.selection != scope.selection || self.owner_scope.target != scope.target;
        if changed {
            self.reads.retire(); self.trust = None;
            self.stamp = Rc::new(()); self.caps_fresh = false;
            self.snapshot = None; self.policy = None; self.policy_draft = None;
            if epoch_changed { self.question = None; self.question_baseline = None; self.question_dirty = false; }
            self.error = None; self.servers.clear();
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
            CapabilitiesPage::Tools => vec![("snapshot", json!({}))],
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
        let plan_current = self.reads.settled();
        if reply.current && (plan_current || !matches!(reply.operation.as_str(), "snapshot" | "policy.get" | "trust.get" | "question.get" | "mode.get")) {
            if reply.operation != "policy.get" { self.error = None; }
            if reply.operation_completed() {
                self.pump(cx); cx.notify(); return true;
            }
            if matches!(reply.operation.as_str(), "snapshot" | "update") { self.caps_fresh = false; }
            if reply.error {
                self.error = Some("请求失败；请显式重试");
            }
            else if reply.payload["supported"] == false {
                self.error = Some("当前操作待接线（not-supported）");
            }
            else { match reply.operation.as_str() {

                "snapshot" | "update" => { match Snapshot::parse(&reply.payload) {
                    Some(s) if confirms_capabilities(&reply.operation, args, self.snapshot.as_ref(), &s) => {
                        self.caps_fresh = true; self.snapshot = Some(s);
                    }, _ => self.error = Some("能力回执未获确认，请重试"),
                } },
                "policy.get" | "policy.set" | "policy.reset" => {
                    let reading = reply.operation == "policy.get";
                    if let Some(policy) = Policy::parse(&reply.payload)
                        .filter(|policy| self.state.scope().target.as_ref().is_some_and(|t| t.cwd == policy.cwd)) {
                        // Reapply only dirty fields after a deliberate reread.
                        let mut next = policy.rules.clone();
                        if reading {
                            if let (Some(old), Some(draft)) = (&self.policy.as_ref().filter(|old| old.cwd == policy.cwd), &self.policy_draft) {
                                for (i, value) in draft.iter().enumerate() {
                                    if *value != old.rules[i] { next[i] = value.clone(); }
                                }
                            }
                        }
                        self.policy_draft = Some(next); self.policy = Some(policy);
                    } else { self.error = Some("权限回执未获确认，请重试"); }
                },
                "trust.get" | "trust.set" => {
                    // A successful change returns the effective policy, including
                    // inherited decisions and directories with no project resources.
                    if self.state.scope().target.as_ref().is_some_and(|t| reply.payload["cwd"] == t.cwd) {
                        self.trust = Some(reply.payload);
                    }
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
        self.pump(cx); cx.notify(); true
    }
    pub fn rejected(&mut self, ticket: u64, cx: &mut Context<Self>) {
        if self.notifications.rejected(ticket) { self.notifications.pump(cx); cx.notify(); return; }
        let Some(p) = self.pending.as_ref().filter(|p| p.ticket == ticket) else { return; };
        let current = self.state.can_dispatch(p);
        let mutation = !matches!(p.params["operation"].as_str(), Some("snapshot" | "policy.get" | "trust.get" | "question.get" | "mode.get"));
        self.pending = None; self.state.rejected(ticket);
        let plan_current = self.reads.settled();
        if current && (plan_current || mutation) { self.error = Some("请求未进入传输"); }
        self.pump(cx); cx.notify();
    }
    pub fn owner_closed(&mut self, epoch: u64, cx: &mut Context<Self>) {
        self.notifications.owner_closed(epoch);
        self.state.owner_closed(epoch);
        if !self.state.busy() { self.pending = None; self.reads.settled(); }
        if self.state.scope().epoch == epoch {
            self.set_scope(BusinessScope { active: false, ..self.state.scope().clone() }, cx);
            self.error = Some("连接已关闭");
        }
        cx.notify();
    }
    fn request(&mut self, operation: &str, args: Value, cx: &mut Context<Self>) {
        if self.state.scope().target.is_none() && !operation.starts_with("question.") && !matches!(operation, "snapshot" | "update") { self.error = Some("请选择项目以查看项目设置"); cx.notify(); return; }
        if operation == "update" && !self.caps_fresh { return; }
        if operation == "question.set" && self.question.is_none() { return; }

        if let Some(request) = self.state.request(operation, args) { self.emit_request(request, cx); }
    }
    fn emit_request(&mut self, request: BusinessRequest, cx: &mut Context<Self>) {
        self.stamp = Rc::new(()); self.pending = Some(request.clone());
        if request.params["operation"] != "policy.get" { self.error = None; }
        cx.emit(request); cx.notify();
    }
    fn can_act(&self, operation: &str) -> bool {
        self.state.scope().active && !self.state.busy()
            && (self.state.scope().target.is_some() || operation.starts_with("question.") || matches!(operation, "snapshot" | "update"))
    }
    fn command(&self, window: &mut Window, id: &'static str, label: &'static str, operation: &'static str,
        args: Value, cx: &mut Context<Self>) -> panel_style::Projected<gpui_base::Button> {
        let button = self.action(id, label, operation, args, cx).h(px(36.)).text_size(px(16.)).rounded_full();
        panel_style::card_feedback(button, id.into(), Rc::as_ptr(&self.stamp) as usize as u64,
            self.can_act(operation), 18., self.palette, window, cx)
    }
    fn action(&self, id: impl Into<gpui::ElementId>, label: impl Into<gpui::SharedString>, operation: &'static str, args: Value, cx: &mut Context<Self>) -> gpui_base::Button {
        let stamp = self.stamp.clone();

        controls::button(id, label, self.palette).disabled(!self.can_act(operation))
            .on_click(cx.listener(move |this, _, _, cx| {
            if !Rc::ptr_eq(&this.stamp, &stamp) { return; }

            this.request(operation, args.clone(), cx);
        }))
    }
    fn change_action(&self, id: impl Into<gpui::ElementId>, label: impl Into<gpui::SharedString>, change: Value, cx: &mut Context<Self>) -> gpui_base::Button {
        let s = self.snapshot.as_ref().expect("rendered snapshot");
        self.action(id, label, "update", s.change_args(change), cx)
    }
}
impl Render for CapabilitiesPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.palette.colors();
        let scroller = div().id("p4-capabilities").size_full().min_h_0().flex().flex_col().smooth_y(window, cx, None)
            .text_color(rgb(c.text)).text_size(px(14.));
        let (title, detail) = match self.page {
            CapabilitiesPage::Tools => ("工具与能力", "管理工具、技能和扩展的可用范围。"),
            CapabilitiesPage::Security => ("项目安全", "查看项目信任状态，调整权限规则。"),
            CapabilitiesPage::Questions => ("提问设置", "设置 AI 提问的等待时长。"),
            CapabilitiesPage::Notifications => ("系统通知", "会话完成与权限提醒。"),
        };
        let page = panel_style::settings_page(self.palette).child(panel_style::settings_header(title, detail, self.palette));
        let finish = |body| scroller.child(panel_style::scroll_body(self.topbar_inset, page.child(body)));
        if !self.state.scope().active { return finish(div()); }
        if self.page == CapabilitiesPage::Notifications { return finish(self.notifications.section(self.palette, window, cx)); }
        let generation = Rc::as_ptr(&self.stamp) as usize as u64;
        let mut panel = div().w_full().min_w_0().flex().flex_col().gap(px(16.));
        if let Some(error) = self.error { panel = panel.child(div().text_color(rgb(c.warm)).child(error)); }
        if self.error.is_some() {
            panel = panel.child(panel_style::action("caps-retry", "重试", !self.state.busy(), generation, self.palette, window, cx)
                .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))));
        }
        if self.page == CapabilitiesPage::Tools {
            if self.owner_scope.target.is_none() {
                panel = panel.child(panel_style::settings_hint("当前显示全局偏好，选择项目后可查看项目资源。", self.palette));
            }
            if let Some(snapshot) = &self.snapshot {
                let now = cx.background_executor().now();
                let dt = self.mcp_frame.take().map_or(0., |then| now.duration_since(then).as_secs_f64());
                self.mcp.advance(dt, cx.reduce_motion() || self.palette == NativePalette::Contrast);
                for fold in self.servers.values_mut() { fold.advance(dt, cx.reduce_motion() || self.palette == NativePalette::Contrast); }
                if self.mcp.moving() || self.servers.values().any(|s| s.moving()) { self.mcp_frame = Some(now); window.request_animation_frame(); }
                panel = self.tools_catalogue(panel, snapshot, window, cx);
            }
        }
        if self.page == CapabilitiesPage::Security {
            if let Some(target) = &self.state.scope().target {
                panel = panel.child(panel_style::settings_hint(&target.cwd, self.palette));
            } else {
                panel = panel.child("选择项目后显示资源信任与权限。全局提问和通知可直接设置。");
            }
            if let Some(trust) = &self.trust {
                let mut card = panel_style::settings_card("项目资源信任", "", self.palette, cx);
                if trust["requiresTrust"] == false {
                    card = card.child("当前项目无需信任");
                } else {
                    let decision = match trust["decision"].as_str() {
                        Some("trusted") => "已信任", Some("untrusted") => "已拒绝", _ => "使用前询问",
                    };
                    card = card.child(decision);
                    if let Some(message) = text(&trust["error"]) {
                        card = card.child(div().text_color(rgb(c.warm)).child(message));
                    }
                    if trust["source"] == "inherited" && let Some(path) = text(&trust["decisionPath"]) {
                        card = card.child(panel_style::settings_hint(&format!("继承来源：{path}"), self.palette));
                    }
                    let mut actions = panel_style::actions();
                    for (id, label, trusted) in [("trust-on", "信任项目资源", Some(true)), ("trust-off", "拒绝项目资源", Some(false)), ("trust-inherit", "恢复继承", None)] {
                        actions = actions.child(self.command(window, id, label, "trust.set", json!({"trusted":trusted}), cx));
                    }
                    card = card.child(actions);
                }
                panel = panel.child(card);
            }
            if let (Some(policy), Some(draft)) = (&self.policy, &self.policy_draft) {
                let mut card = panel_style::settings_card("项目权限", "仅保存修改过的规则，继承的拒绝规则继续生效。", self.palette, cx);
                let rule = |value: &str| match value { "ask" => "询问", "deny" => "拒绝", "allow" => "允许", _ => "未知" };
                let edit = !self.state.busy();
                let source = match policy.source {
                    PolicySource::Default => "默认规则",
                    PolicySource::Inherited => "继承规则",
                    PolicySource::Local => "本地规则",
                };
                card = card.child(format!("来源：{} {}", source, policy.source_cwd.as_deref().unwrap_or("")));
                if policy.policy_root != policy.cwd {
                    card = card.child(format!("修改将保存到共享项目：{}", policy.policy_root));
                }
                for (i, _category) in CATEGORIES.iter().enumerate() {
                    let label = ["读取文件", "写入文件", "执行命令", "网络访问", "外部工具"][i];
                    let mut line = panel_style::settings_row(label, &format!("已保存 {} · 草稿 {}", rule(&policy.rules[i]), rule(&draft[i])), self.palette);
                    if edit { for decision in ["ask", "deny", "allow"] {
                        let stamp = self.stamp.clone();
                        line = line.child(panel_style::action(format!("caps-policy-{i}-{decision}"), rule(decision), draft[i] != decision, generation, self.palette, window, cx)
                            .when(draft[i] == decision, |b| b.underline().text_color(rgb(self.palette.selection_ink())))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !Rc::ptr_eq(&this.stamp, &stamp) || this.state.busy() { return; }
                                if let Some(draft) = &mut this.policy_draft { draft[i] = decision.into(); }
                                cx.notify();
                            })));
                    } }
                    card = card.child(line);
                }
                if edit {
                    if let Some(patch) = policy.patch(draft) {
                        card = card.child(self.command(window, "caps-policy-save", "保存已修改规则", "policy.set", patch, cx));
                    } else if let Some(reset) = policy.reset_args() {
                        card = card.child(self.command(window, "caps-policy-reset", "重置本项目规则并恢复继承", "policy.reset", reset, cx));
                    }
                }
                panel = panel.child(card);
            }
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
            let card = panel_style::settings_card("等待时间（分钟）", "", self.palette, cx)
                .child(panel_style::input(&self.question_input, self.palette, cx).max_w(px(260.)));
            let mut actions = panel_style::actions().child(panel_style::action("question-unlimited", if self.question_unlimited { "✓ 不自动超时" } else { "不自动超时" }, true, generation, self.palette, window, cx)
                .on_click(cx.listener(|this, _, _, cx| { this.question_unlimited = !this.question_unlimited; this.question_dirty = true; cx.notify(); })));
            let minutes = if self.question_unlimited { Some(None) } else { parse_question_minutes(self.question_input.read(cx).value().as_ref()).map(Some) };
            if let Some(minutes) = minutes { actions = actions.child(self.command(window, "question-save", "保存", "question.set", json!({"timeoutMinutes":minutes}), cx)); }
            actions = actions.child(panel_style::action("question-default", "恢复默认草稿", true, generation, self.palette, window, cx).on_click(cx.listener(|this, _, window, cx| {
                this.question_unlimited = false; this.question_dirty = true;
                this.question_input.update(cx, |input, cx| input.set_value("10", window, cx)); cx.notify();
            })));
            panel = panel.child(card.child(actions));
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
    fn trust_write_adopts_not_required_instead_of_comparing_the_requested_decision() {
        gpui_platform::headless().run(|cx| {
            gpui_base::init(cx);
            cx.open_window(Default::default(), |window, cx| {
                let panel = cx.new(|cx| CapabilitiesPanel::new(Rc::new(Cell::new(0)), window, cx));
                panel.update(cx, |p, cx| {
                    p.set_scope(scope(), cx);
                    p.set_page("security", cx);
                    p.request("trust.set", json!({"trusted":false}), cx);
                    let request = p.pending.as_ref().unwrap();
                    let ticket = request.ticket;
                    let effective = json!({"cwd":"/project","decision":"trusted","requiresTrust":false,"source":"not-required"});
                    let response = Response { connection_epoch: 2, ticket, id: ticket, method: request.method,
                        result: Ok(json!({"payload":effective})) };
                    assert!(p.receive(&response, cx));
                    assert_eq!(p.error, None);
                    assert_eq!(p.trust, Some(effective));
                });
                panel
            }).unwrap();
            cx.to_async().spawn(async |cx| cx.update(|cx| cx.quit())).detach();
        });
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
        receipt["source"] = json!("local");
        receipt["sourceCwd"] = json!("/project/child");
        receipt["rules"]["write"] = json!("deny");
        receipt["rules"]["future"] = json!("ask");
        let local = Policy::parse(&receipt).unwrap();
        assert_eq!(local.reset_args(), Some(json!({"expectedRevision":revision})));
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
        assert_eq!(next.application, "等待会话空闲 · 当前版本 1，目标版本 3");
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
