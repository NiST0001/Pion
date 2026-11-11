//! Session-owned interaction cards. Parent embeds this entity above its composer and
//! owns geometry, connection admission, and pending-session navigation indicators.
//! Call `set_tickets` with the SAME allocator used by the parent before dispatch.
//! Push APIs accept complete pending arrays from the CURRENT connection only: parent
//! must fence event.connection_epoch before forwarding. Queries use snapshot receipts.
use std::{cell::Cell, collections::{BTreeMap, BTreeSet}, rc::Rc};
use gpui::{div, prelude::*, px, rgb, Context, Entity, EntityInputHandler, EventEmitter, Focusable, Window};
use gpui_base::input::{InputBase, Textarea, TextareaState};
use serde_json::{json, Value};
use crate::{agent_wire::{AgentMethod, Response}, theme::{self, NativePalette, CARD_RADIUS}};

const CUSTOM: &str = "自定义回答…";
#[derive(Clone, Debug)]
pub struct InteractionRequest { pub ticket: u64, pub method: AgentMethod, pub params: Value }
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum InteractionKind { Permissions, Questions }
impl InteractionKind {
    fn method(self) -> AgentMethod { match self { Self::Permissions => AgentMethod::PermissionResolve, Self::Questions => AgentMethod::QuestionResolve } }
    fn index(self) -> usize { match self { Self::Permissions => 0, Self::Questions => 1 } }
}
#[derive(Clone, Debug, Eq, PartialEq)]
struct Scope { cwd: String, path: Option<String>, epoch: u64, selection: u64 }
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
struct Key { epoch: u64, kind: InteractionKind, id: String }
/// Capture BEFORE issuing permission.pending/question.pending. Any later push of
/// that domain invalidates this receipt, even if a query response arrives last.
#[derive(Clone, Debug)]
pub struct InteractionSnapshotReceipt { scope: Scope, kind: InteractionKind, revision: u64 }
struct Card {
    request: Value, expanded: bool, custom: bool, choice: Option<String>,
    input: Option<Entity<TextareaState>>, error: Option<&'static str>,
}
#[derive(Clone)]
struct Pending { key: Key, scope: Scope }
#[derive(Default)]
struct Model {
    scope: Option<Scope>, active: bool, revisions: [u64; 2],
    cards: BTreeMap<Key, Card>, pending: BTreeMap<u64, Pending>,
    closed: BTreeSet<u64>,
}
fn field<'a>(value: &'a Value, key: &str) -> &'a str { value[key].as_str().unwrap_or("") }
fn valid_identity(value: &Value) -> bool {
    ["id", "cwd", "sessionPath"].iter().all(|key| value[*key].as_str().is_some_and(|s| !s.is_empty() && !s.contains('\0')))
}
fn supported_question(v: &Value) -> bool {
    v["secret"] != true && v["source"] != "provider-auth" && v["scope"] != "global"
        && matches!(v["method"].as_str(), Some("select" | "confirm" | "input" | "editor"))
}
fn remember(v: &Value) -> bool { v["canRemember"] == true && v["risks"].as_array().is_some_and(Vec::is_empty) }
fn custom_allowed(v: &Value) -> bool {
    v["question"] == true && v["method"] == "select" && supported_question(v)
        && v["options"].as_array().is_some_and(|a| a.iter().any(|v| v.as_str() == Some(CUSTOM)))
}
impl Model {
    fn visible(&self, key: &Key) -> bool {
        self.active && self.scope.as_ref().is_some_and(|scope| key.epoch == scope.epoch
            && !self.closed.contains(&scope.epoch) && scope.path.as_deref().is_some_and(|path|
                self.cards.get(key).is_some_and(|card| field(&card.request, "cwd") == scope.cwd
                    && field(&card.request, "sessionPath") == path)))
    }
    fn busy(&self, key: &Key) -> bool { self.pending.values().any(|p| &p.key == key) }
    fn snapshot(&mut self, kind: InteractionKind) -> Option<InteractionSnapshotReceipt> {
        let scope = self.scope.clone()?;
        let index = kind.index();
        self.revisions[index] = self.revisions[index].checked_add(1)?;
        Some(InteractionSnapshotReceipt { scope, kind, revision: self.revisions[index] })
    }
    fn apply_snapshot(&mut self, receipt: &InteractionSnapshotReceipt, value: &Value) -> bool {
        if self.scope.as_ref() != Some(&receipt.scope) || self.revisions[receipt.kind.index()] != receipt.revision { return false; }
        let Some(next) = self.revisions[receipt.kind.index()].checked_add(1) else { return false; };
        let applied = self.ingest(receipt.kind, value);
        if applied { self.revisions[receipt.kind.index()] = next; }
        applied
    }
    fn ingest(&mut self, kind: InteractionKind, value: &Value) -> bool {
        let Some(scope) = &self.scope else { return false; };
        if self.closed.contains(&scope.epoch) { return false; }
        let Some(values) = value.as_array() else { return false; };
        let epoch = scope.epoch;
        let mut present = BTreeSet::new();
        for v in values {
            if !valid_identity(v) || (kind == InteractionKind::Questions && !supported_question(v)) { continue; }
            let key = Key { epoch, kind, id: field(v, "id").to_string() };
            present.insert(key.clone());
            // Immutable first receipt preserves the original deadline, draft and owner.
            self.cards.entry(key).or_insert_with(|| Card { request: v.clone(), expanded: true,
                custom: false, choice: None, input: None, error: None });
        }
        // A complete source array retires ended cards immediately. Actual RPCs
        // retain their independent pending slot until their own response/Closed.
        self.cards.retain(|k, _| k.epoch != epoch || k.kind != kind || present.contains(k));
        true
    }
    fn receive(&mut self, response: &Response) -> bool {
        let Some(p) = self.pending.get(&response.ticket) else { return false; };
        if p.key.epoch != response.connection_epoch || p.key.kind.method() != response.method { return false; }
        let p = self.pending.remove(&response.ticket).unwrap();
        // Success consumes only this exact request even when its original pane
        // is hidden. Selection changes preserve other cards and their drafts.
        if response.result.is_ok() { self.cards.remove(&p.key); }
        if self.scope.as_ref() != Some(&p.scope) { return true; }
        if let Some(next) = self.revisions[p.key.kind.index()].checked_add(1) {
            self.revisions[p.key.kind.index()] = next;
        } else { self.closed.insert(p.key.epoch); }
        if response.result.is_err() {
            if let Some(card) = self.cards.get_mut(&p.key) { card.error = Some("提交失败；答案草稿保留，请确认请求状态后重试。"); }
        }
        true
    }
}

pub struct InteractionPanel { model: Model, palette: NativePalette, tickets: Option<Rc<Cell<u64>>> }
impl EventEmitter<InteractionRequest> for InteractionPanel {}
impl InteractionPanel {
    pub fn new(_window: &mut Window, _cx: &mut Context<Self>) -> Self {
        Self { model: Model::default(), palette: NativePalette::default(), tickets: None }
    }
    /// Required for dispatch; deliberately no private allocator fallback. Replacement
    /// is ignored while actual RPCs remain pending; allocator stores last-issued ticket.
    pub fn set_tickets(&mut self, tickets: Rc<Cell<u64>>) {
        if self.model.pending.is_empty() { self.tickets = Some(tickets); }
    }
    pub fn set_palette(&mut self, palette: NativePalette, cx: &mut Context<Self>) { self.palette = palette; cx.notify(); }
    pub fn set_scope(&mut self, cwd: String, session_path: Option<String>, epoch: u64, selection: u64, active: bool, cx: &mut Context<Self>) {
        self.model.scope = Some(Scope { cwd, path: session_path, epoch, selection });
        self.model.active = active;
        cx.notify();
    }
    pub fn snapshot_receipt(&mut self, kind: InteractionKind) -> Option<InteractionSnapshotReceipt> { self.model.snapshot(kind) }
    pub fn apply_snapshot(&mut self, receipt: &InteractionSnapshotReceipt, value: &Value, cx: &mut Context<Self>) -> bool {
        let applied = self.model.apply_snapshot(receipt, value); if applied { cx.notify(); } applied
    }
    fn push(&mut self, kind: InteractionKind, value: &Value, cx: &mut Context<Self>) {
        // Saturation retires query admission instead of allowing revision wraparound.
        let index = kind.index();
        if let Some(next) = self.model.revisions[index].checked_add(1) { self.model.revisions[index] = next; }
        else { if let Some(scope) = &self.model.scope { self.model.closed.insert(scope.epoch); } }
        self.model.ingest(kind, value); cx.notify();
    }
    pub fn update_permissions(&mut self, value: &Value, cx: &mut Context<Self>) { self.push(InteractionKind::Permissions, value, cx); }
    pub fn update_questions(&mut self, value: &Value, cx: &mut Context<Self>) { self.push(InteractionKind::Questions, value, cx); }
    pub fn receive(&mut self, response: &Response, cx: &mut Context<Self>) { if self.model.receive(response) { cx.notify(); } }
    /// Call only on the parent's positive connection-owner-closed receipt, never timeout.
    pub fn owner_closed(&mut self, epoch: u64, cx: &mut Context<Self>) {
        self.model.closed.insert(epoch);
        self.model.pending.retain(|_, p| p.key.epoch != epoch);
        self.model.cards.retain(|k, _| k.epoch != epoch);
        cx.notify();
    }
    fn dispatch(&mut self, key: &Key, selection: u64, answer: Value, window: &mut Window, cx: &mut Context<Self>) {
        if !self.model.visible(key) || self.model.busy(key) || self.model.scope.as_ref().is_none_or(|s| s.selection != selection) { return; }
        let card = &self.model.cards[key];
        if let Some(input) = &card.input {
            if input.update(cx, |s, cx| s.marked_text_range(window, cx).is_some()) { return; }
        }
        let params = match key.kind {
            InteractionKind::Permissions => {
                let Some(resolution) = answer.as_str() else { return; };
                if !matches!(resolution, "deny" | "allow-once") && !(remember(&card.request) && matches!(resolution, "allow-session" | "allow-project")) { return; }
                json!({"requestId":key.id,"resolution":resolution})
            },
            InteractionKind::Questions => json!({"requestId":key.id,"response":answer}),
        };
        if crate::agent_wire::validate_request(crate::agent_wire::AgentMode::Interactive, key.kind.method(), &params).is_err() { return; }
        let Some(tickets) = &self.tickets else { return; };
        let Some(ticket) = tickets.get().checked_add(1).filter(|t| *t <= 9_007_199_254_740_991) else { return; };
        if self.model.pending.contains_key(&ticket) { return; }
        tickets.set(ticket);
        self.model.pending.insert(ticket, Pending { key: key.clone(), scope: self.model.scope.clone().unwrap() });
        self.model.cards.get_mut(key).unwrap().error = None;
        cx.emit(InteractionRequest { ticket, method: key.kind.method(), params }); cx.notify();
    }
    fn submit(&mut self, key: &Key, selection: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(card) = self.model.cards.get(key) else { return; };
        let answer = if card.custom || matches!(field(&card.request, "method"), "input" | "editor") {
            let Some(input) = &card.input else { return; };
            let value = input.read(cx).value().to_string();
            if value.trim().is_empty() { return; }
            if card.custom { json!({"customAnswer": value}) } else { json!({"value":value}) }
        } else {
            let Some(choice) = &card.choice else { return; };
            if !card.request["options"].as_array().is_some_and(|a| a.iter().any(|v| v.as_str() == Some(choice))) { return; }
            json!({"value":choice})
        };
        self.dispatch(key, selection, answer, window, cx);
    }
}
impl Render for InteractionPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.palette.colors();
        let keys: Vec<_> = self.model.cards.keys().filter(|k| self.model.visible(k)).cloned().collect();
        let selection = self.model.scope.as_ref().map_or(0, |s| s.selection);
        let mut panel = div().w_full().flex().flex_col().gap_2();
        for key in keys {
            let busy = self.model.busy(&key);
            let card = self.model.cards.get_mut(&key).unwrap();
            let v = card.request.clone();
            let editable = key.kind == InteractionKind::Questions && (card.custom || matches!(field(&v, "method"), "input" | "editor"));
            if editable && card.input.is_none() {
                let prefill = field(&v, "prefill").to_string();
                let placeholder = if card.custom { "输入自定义回答…" } else { field(&v, "placeholder") }.to_string();
                card.input = Some(cx.new(|cx| TextareaState::new(window, cx).default_value(prefill).placeholder(placeholder).auto_grow(2, 6).submit_on_enter(false)));
            }
            let title = if key.kind == InteractionKind::Permissions { format!("工具权限 · {}", field(&v, "toolName")) } else { field(&v, "title").to_string() };
            let toggle = key.clone();
            let escape = key.clone();
            let mut view = div().id(format!("interaction-card-{}-{:?}-{}", key.epoch, key.kind, key.id)).w_full().flex().flex_col().gap_2().p_3()
                .rounded(px(CARD_RADIUS)).border_1().border_color(rgb(c.border)).bg(rgb(c.panel)).text_color(rgb(c.text))
                .on_key_down(cx.listener(move |this, event: &gpui::KeyDownEvent, window, cx| {
                    if event.keystroke.key == "escape" {
                        let input = this.model.cards.get(&escape).and_then(|card| card.input.clone());
                        if input.is_some_and(|input| input.update(cx, |s, cx| s.marked_text_range(window, cx).is_some())) { return; }
                        if let Some(card) = this.model.cards.get_mut(&escape) { card.expanded = false; }
                        cx.stop_propagation(); cx.notify();
                    }
                }))
                .child(theme::button("interaction-toggle", format!("{} ● {}", if card.expanded { "▾" } else { "▸" }, title), self.palette)
                    .on_click(cx.listener(move |this, _, _, cx| { if let Some(card) = this.model.cards.get_mut(&toggle) { card.expanded = !card.expanded; } cx.notify(); })));
            if !card.expanded { panel = panel.child(view); continue; }
            let body = if key.kind == InteractionKind::Permissions { format!("{}\n{}", field(&v, "summary"), field(&v, "detail")) } else { field(&v, "message").to_string() };
            view = view.child(div().text_size(px(12.)).child(body));
            if let Some(deadline) = v.get("timeoutAt").and_then(Value::as_f64) { view = view.child(div().text_size(px(11.)).text_color(rgb(c.muted)).child(format!("原请求截止时间（Unix ms）：{deadline}"))); }
            if key.kind == InteractionKind::Permissions {
                if let Some(risks) = v["risks"].as_array() { for risk in risks { if let Some(text) = risk.as_str() { view = view.child(div().text_color(rgb(c.warm)).child(text.to_string())); } } }
                for (label, resolution) in [("拒绝", "deny"), ("仅这一次", "allow-once"), ("当前会话允许", "allow-session"), ("此项目允许", "allow-project")] {
                    if matches!(resolution, "allow-session" | "allow-project") && !remember(&v) { continue; }
                    let k = key.clone();
                    view = view.child(theme::button(resolution, label, self.palette).disabled(busy || self.tickets.is_none())
                        .on_click(cx.listener(move |this, _, window, cx| this.dispatch(&k, selection, json!(resolution), window, cx))));
                }
            } else {
                if field(&v, "method") == "select" && !card.custom {
                    if let Some(options) = v["options"].as_array() { for option in options.iter().filter_map(Value::as_str) {
                        let k = key.clone(); let choice = option.to_string();
                        let label = format!("{} {}", if card.choice.as_deref() == Some(option) { "●" } else { "○" }, option);
                        view = view.child(div().id(format!("interaction-option-{choice}")).child(theme::button("choose-option", label, self.palette).disabled(busy)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(card) = this.model.cards.get_mut(&k) { if choice == CUSTOM && custom_allowed(&card.request) { card.custom = true; } else { card.choice = Some(choice.clone()); } } cx.notify();
                            }))));
                    } }
                }
                if editable { if let Some(input) = &card.input {
                    view = view.child(InputBase::new("interaction-answer").w_full().p_2().rounded(px(8.)).border_1().border_color(rgb(c.border)).bg(rgb(c.surface))
                        .focused(input.focus_handle(cx).is_focused(window)).child(Textarea::new(input)));
                } }
                if card.custom {
                    let k = key.clone();
                    view = view.child(theme::button("return-options", "返回选项（保留草稿）", self.palette).disabled(busy)
                        .on_click(cx.listener(move |this, _, _, cx| { if let Some(card) = this.model.cards.get_mut(&k) { card.custom = false; } cx.notify(); })));
                }
                if field(&v, "method") == "confirm" {
                    for (label, confirmed) in [("确认", true), ("否", false)] { let k = key.clone();
                        view = view.child(theme::button(if confirmed { "confirm-yes" } else { "confirm-no" }, label, self.palette).disabled(busy || self.tickets.is_none())
                            .on_click(cx.listener(move |this, _, w, cx| this.dispatch(&k, selection, json!({"confirmed":confirmed}), w, cx))));
                    }
                } else { let k = key.clone();
                    view = view.child(theme::button("submit-answer", "发送答案", self.palette).disabled(busy || self.tickets.is_none())
                        .on_click(cx.listener(move |this, _, w, cx| this.submit(&k, selection, w, cx))));
                }
                let k = key.clone();
                view = view.child(theme::button("cancel-answer", "取消提问", self.palette).disabled(busy || self.tickets.is_none())
                    .on_click(cx.listener(move |this, _, w, cx| this.dispatch(&k, selection, json!({"cancelled":true}), w, cx))));
                view = view.child(div().text_size(px(11.)).text_color(rgb(c.muted)).child("答案将进入模型上下文及会话历史。请勿提供密码或密钥；回答后仍沿工具权限检查。"));
            }
            if busy { view = view.child(div().text_color(rgb(c.warm)).child("正在提交，等待实际响应…")); }
            if let Some(error) = card.error { view = view.child(div().text_color(rgb(c.warm)).child(error)); }
            panel = panel.child(view);
        }
        panel
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn model() -> Model { Model { scope: Some(Scope { cwd: "/p".into(), path: Some("/s".into()), epoch: 7, selection: 1 }), active: true, ..Default::default() } }
    fn permission() -> Value { json!({"id":"r","cwd":"/p","sessionPath":"/s","canRemember":true,"risks":[],"timeoutAt":42}) }
    fn key() -> Key { Key { epoch: 7, kind: InteractionKind::Permissions, id: "r".into() } }
    #[test]
    fn exact_identity_secret_auth_and_inactive_gates() {
        let mut m = model(); let p = permission();
        m.ingest(InteractionKind::Permissions, &json!([p])); assert!(m.visible(&key()));
        m.active = false; assert!(!m.visible(&key())); assert!(m.cards[&key()].expanded);
        m.active = true; m.scope.as_mut().unwrap().path = Some("/other".into()); assert!(!m.visible(&key()));
        let mut missing = permission(); missing.as_object_mut().unwrap().remove("sessionPath");
        assert!(!valid_identity(&missing));
        for v in [json!({"method":"input","secret":true}),json!({"method":"select","scope":"global"}),json!({"method":"editor","source":"provider-auth"})] { assert!(!supported_question(&v)); }
    }
    #[test]
    fn push_invalidates_query_and_preserves_deadline_and_local_state() {
        let mut m = model(); let receipt = m.snapshot(InteractionKind::Permissions).unwrap();
        m.revisions[0] += 1; m.ingest(InteractionKind::Permissions, &json!([permission()]));
        m.cards.get_mut(&key()).unwrap().expanded = false;
        let mut changed = permission(); changed["timeoutAt"] = json!(999);
        m.ingest(InteractionKind::Permissions, &json!([changed]));
        assert!(!m.cards[&key()].expanded); assert_eq!(m.cards[&key()].request["timeoutAt"],42);
        assert!(!m.apply_snapshot(&receipt,&json!([]))); assert!(m.cards.contains_key(&key()));
    }
    #[test]
    fn real_pending_survives_push_and_old_epoch_response_and_selection_drains_only() {
        let mut m = model(); m.ingest(InteractionKind::Permissions,&json!([permission()]));
        m.pending.insert(3,Pending {key:key(),scope:m.scope.clone().unwrap()});
        m.ingest(InteractionKind::Permissions,&json!([])); assert!(m.busy(&key())); assert!(!m.cards.contains_key(&key()));
        let mut response = Response {connection_epoch:8,ticket:3,id:1,method:AgentMethod::PermissionResolve,result:Ok(Value::Null)};
        assert!(!m.receive(&response)); assert!(m.busy(&key()));
        response.connection_epoch=7; m.scope.as_mut().unwrap().selection=2;
        assert!(m.receive(&response)); assert!(!m.busy(&key())); assert!(!m.cards.contains_key(&key()));
    }
    #[test]
    fn snapshots_are_latest_query_only_and_consumed_once() {
        let mut m = model();
        let old = m.snapshot(InteractionKind::Permissions).unwrap();
        let latest = m.snapshot(InteractionKind::Permissions).unwrap();
        assert!(!m.apply_snapshot(&old, &json!([])));
        assert!(m.apply_snapshot(&latest, &json!([permission()])));
        assert!(!m.apply_snapshot(&latest, &json!([])));
        assert!(m.cards.contains_key(&key()));
    }
    #[test]
    fn response_drains_only_exact_request_and_invalidates_old_query() {
        let mut m = model();
        let mut other = permission(); other["id"] = json!("other");
        m.ingest(InteractionKind::Permissions, &json!([permission(), other]));
        let receipt = m.snapshot(InteractionKind::Permissions).unwrap();
        m.pending.insert(3, Pending { key: key(), scope: m.scope.clone().unwrap() });
        let mut response = Response { connection_epoch: 7, ticket: 3, id: 1, method: AgentMethod::QuestionResolve, result: Ok(Value::Null) };
        assert!(!m.receive(&response)); assert!(m.busy(&key()));
        response.method = AgentMethod::PermissionResolve;
        assert!(m.receive(&response)); assert!(!m.cards.contains_key(&key()));
        assert_eq!(m.cards.len(), 1);
        assert!(!m.apply_snapshot(&receipt, &json!([permission()])));
    }
    #[test]
    fn hidden_success_consumes_exact_card_and_ended_failure_keeps_only_rpc_slot() {
        let mut m = model();
        let mut other = permission(); other["id"] = json!("other");
        m.ingest(InteractionKind::Permissions, &json!([permission(), other]));
        m.pending.insert(3, Pending { key: key(), scope: m.scope.clone().unwrap() });
        m.scope.as_mut().unwrap().selection = 2;
        let mut response = Response { connection_epoch: 7, ticket: 3, id: 1, method: AgentMethod::PermissionResolve, result: Ok(Value::Null) };
        assert!(m.receive(&response)); assert!(!m.cards.contains_key(&key())); assert_eq!(m.cards.len(), 1);
        m.ingest(InteractionKind::Permissions, &json!([permission()]));
        m.pending.insert(4, Pending { key: key(), scope: m.scope.clone().unwrap() });
        m.ingest(InteractionKind::Permissions, &json!([]));
        assert!(!m.visible(&key())); assert!(m.busy(&key()));
        response.ticket = 4; response.result = Err("request ended".into());
        assert!(m.receive(&response)); assert!(!m.busy(&key())); assert!(m.cards.is_empty());
    }
    #[test]
    fn risk_and_custom_answer_gates_are_literal() {
        let mut v=permission(); assert!(remember(&v)); v["canRemember"]=json!(false); assert!(!remember(&v));
        v["canRemember"]=json!(true); v["risks"]=json!(["danger"]); assert!(!remember(&v));
        let mut q=json!({"question":true,"method":"select","options":[CUSTOM]}); assert!(custom_allowed(&q));
        q["question"]=json!(false); assert!(!custom_allowed(&q));
    }
}
