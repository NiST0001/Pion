//! Bounded queue projection and embeddable card. No SDK, file reads or optimistic removal.
//! Parent forwards only its captured connection/selection source via `capture_source`;
//! use `apply_event_from` / `apply_state_from` for asynchronous deliveries. Bare apply
//! methods require a one-shot `set_source` first (never derive it from event JSON).
//! Edit admission is OFF by default. Parent enables it only with an empty composer,
//! no attachments and no picker, freezes that admission on QueueEdit dispatch, and
//! rechecks selection + draft/picker identity before consuming QueueEditReady.
//! Every edit result remains retained until explicit `acknowledge_edit`; emission
//! grants no permission to overwrite input. Recovery never dispatches a prompt.
use std::{cell::Cell, collections::{BTreeMap, BTreeSet}, rc::Rc};
use gpui::{div, prelude::*, px, rgb, Context, EventEmitter};
use serde_json::{json, Value};
use crate::{agent_wire::{AgentMethod, Response}, conversation_state::ConversationTarget,
    theme::{self, NativePalette, CARD_RADIUS}};

const ROWS: usize = 256;
const TEXT: usize = 256 * 1024;
const EDITS: usize = 8;
const SAFE: u64 = 9_007_199_254_740_991;
const ADMISSION: &str = "发送准备失败，消息保持未发送；可手动发送或取回编辑。";
const UNKNOWN: &str = "结果待确认；请核对队列状态，当前操作保持隔离。";
#[derive(Clone, Debug)]
pub struct QueueRequest { pub ticket: u64, pub method: AgentMethod, pub params: Value, pub edit_admission: Option<QueueEditAdmission>, pub recovery: bool, pub recovery_of: Option<u64> }
/// Local display intent captured synchronously at the click, never wire authority.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueueEditAdmission { pub token: u64, pub epoch: u64, pub selection: u64 }
#[derive(Clone, Debug)]
pub struct QueueEditReady {
    pub ticket: u64, pub target: ConversationTarget, pub run_id: String,
    pub text: String, pub attachments: Value,
    pub edit_admission: Option<QueueEditAdmission>, pub recovery: bool,
    /// Original unknown ticket; parent retires only this receipt after positive retention.
    pub recovery_of: Option<u64>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
struct Scope { target: ConversationTarget, epoch: u64, selection: u64 }
/// Captured before issuing STATE or when subscribing to the parent's live source.
/// A query receipt becomes stale after any accepted push. Source is not wire data.
#[derive(Clone, Debug)]
pub struct QueueSource { scope: Scope, generation: u64 }
#[derive(Clone, Debug)]
pub struct QueueRow { pub text: String, pub run_id: Option<String>, pub admission_failed: bool }
#[derive(Debug)]
struct Snapshot { scope: Scope, backend: String, revision: u64, rows: Vec<QueueRow>, steering: Vec<String> }
#[derive(Clone, Debug)]
struct Pending { scope: Scope, backend: String, revision: u64, run: String, method: AgentMethod, edit_admission: Option<QueueEditAdmission>, initial_ticket: u64, recovery_of: Option<u64> }
#[derive(Default)]
pub struct QueueState {
    scope: Option<Scope>, active: bool, snapshot: Option<Snapshot>, generation: u64,
    pending: BTreeMap<u64, Pending>, unknown: BTreeMap<u64, Pending>, settled: BTreeMap<u64, Pending>,
    retained: BTreeMap<u64, (Scope, QueueEditReady)>, closed: BTreeSet<u64>,
    edit_enabled: bool, edit_admission: Option<QueueEditAdmission>,
    recovery_enabled: bool, recovery_admission: Option<QueueEditAdmission>,
    expanded: bool, confirming: Option<String>, notice: Option<&'static str>,
}
fn text(v: &Value, max: usize) -> Option<&str> {
    v.as_str().filter(|s| !s.is_empty() && !s.contains('\0') && s.len() <= max)
}
fn number(v: &Value) -> Option<u64> { v.as_u64().filter(|n| *n <= SAFE) }
fn scope_matches(v: &Value, s: &Scope) -> bool {
    v["cwd"].as_str() == Some(s.target.cwd.as_str())
        && v["sessionPath"].as_str() == s.target.session_path.as_deref()
}
impl QueueState {
    pub fn set_scope(&mut self, target: ConversationTarget, epoch: u64, selection: u64, active: bool) {
        let next = Scope { target, epoch, selection };
        if self.scope.as_ref() != Some(&next) {
            self.edit_enabled = false; self.recovery_enabled = false;
            self.edit_admission = None; self.recovery_admission = None;
            self.confirming = None; self.notice = None;
        }
        self.scope = Some(next); self.active = active;
    }
    pub fn capture_source(&self) -> Option<QueueSource> {
        let scope = self.scope.clone()?;
        if !scope.target.valid() || scope.target.session_path.is_none() || self.closed.contains(&scope.epoch) { return None; }
        Some(QueueSource { scope, generation: self.generation })
    }
    fn source_valid(&self, source: &QueueSource) -> bool {
        self.scope.as_ref() == Some(&source.scope) && !self.closed.contains(&source.scope.epoch)
    }
    fn ingest(&mut self, source: &QueueSource, q: &Value, backend: &str) -> bool {
        if !self.source_valid(source) { return false; }
        let s = &q["queueScope"];
        let Some(revision) = number(&s["revision"]) else { return false; };
        if !scope_matches(s, &source.scope) || text(&s["backendId"], 512) != Some(backend) { return false; }
        if let Some(old) = &self.snapshot {
            if old.scope == source.scope && (old.backend != backend || revision <= old.revision) { return false; }
        }
        let (Some(follow), Some(steer)) = (q["followUp"].as_array(), q["steering"].as_array()) else { return false; };
        if follow.len().saturating_add(steer.len()) > ROWS { return false; }
        if q.get("nativeFollowUpCount").is_some() && number(&q["nativeFollowUpCount"]).is_none_or(|n| n > follow.len() as u64) { return false; }
        let ids = q.get("followUpRunIds").and_then(Value::as_array);
        if q.get("followUpRunIds").is_some() && ids.is_none_or(|a| a.len() != follow.len()) { return false; }
        let mut bytes = 0usize;
        let mut seen = BTreeSet::new();
        let mut rows = Vec::with_capacity(follow.len());
        for (index, value) in follow.iter().enumerate() {
            let Some(body) = value.as_str().filter(|s| !s.contains('\0')) else { return false; };
            bytes = bytes.saturating_add(body.len()); if bytes > TEXT { return false; }
            let id = ids.and_then(|a| a.get(index));
            let run = match id {
                None | Some(Value::Null) => None,
                Some(v) => { let Some(id) = text(v, 256) else { return false; }; if !seen.insert(id) { return false; } Some(id.to_owned()) }
            };
            rows.push(QueueRow { text: body.to_owned(), run_id: run, admission_failed: false });
        }
        let mut steering = Vec::with_capacity(steer.len());
        for value in steer {
            let Some(body) = value.as_str().filter(|s| !s.contains('\0')) else { return false; };
            bytes = bytes.saturating_add(body.len()); if bytes > TEXT { return false; }
            steering.push(body.to_owned());
        }
        if let Some(errors) = q["admissionErrors"].as_array() {
            // Bound work even for malformed diagnostics; never copy raw values.
            for error in errors.iter().take(ROWS) {
                if error["code"] == "admission-failed" {
                    if let Some(row) = rows.iter_mut().find(|r| r.run_id.as_deref() == error["runId"].as_str() && r.run_id.is_some()) { row.admission_failed = true; }
                }
            }
        }
        let Some(generation) = self.generation.checked_add(1) else { return false; };
        self.generation = generation;
        self.settled.retain(|_, p| !(p.scope.epoch == source.scope.epoch && p.scope.target == source.scope.target && p.backend == backend && revision > p.revision));
        self.snapshot = Some(Snapshot { scope: source.scope.clone(), backend: backend.to_owned(), revision, rows, steering });
        self.confirming = None; true
    }
    pub fn apply_state(&mut self, source: &QueueSource, info: &Value) -> bool {
        if source.generation != self.generation || !self.source_valid(source) { return false; }
        let t = &source.scope.target;
        let live = &info["liveState"];
        if info["sessionId"].as_str() != t.session_id.as_deref()
            || info["sessionFile"].as_str() != t.session_path.as_deref()
            || !scope_matches(live, &source.scope) || number(&live["revision"]).is_none() { return false; }
        let Some(backend) = text(&live["backendId"], 512) else { return false; };
        self.ingest(source, &info["queuedMessages"], backend)
    }
    pub fn apply_event(&mut self, source: &QueueSource, event: &Value) -> bool {
        if !self.source_valid(source) || event["type"] != "queue_update" { return false; }
        let live = &event["_pionLive"];
        if !scope_matches(live, &source.scope) || number(&live["revision"]).is_none() { return false; }
        let Some(backend) = text(&live["backendId"], 512) else { return false; };
        self.ingest(source, event, backend)
    }
    fn visible(&self) -> bool {
        self.active && self.snapshot.as_ref().is_some_and(|s| self.scope.as_ref() == Some(&s.scope) && !self.closed.contains(&s.scope.epoch))
    }
    fn busy(&self, s: &Scope, backend: &str, run: &str) -> bool {
        self.pending.values().chain(self.unknown.values()).chain(self.settled.values()).any(|p| p.scope.epoch == s.epoch && p.scope.target == s.target && p.backend == backend && p.run == run)
    }
    fn edit_count(&self) -> usize {
        self.retained.len() + self.pending.values().chain(self.unknown.values()).filter(|p| p.method == AgentMethod::QueueEdit).count()
    }
    fn admit(&mut self, ticket: u64, run: &str, method: AgentMethod) -> Option<QueueRequest> {
        if !self.visible() || self.pending.len() + self.unknown.len() + self.settled.len() >= ROWS || ticket > SAFE
            || self.pending.contains_key(&ticket) || self.unknown.contains_key(&ticket) || self.settled.contains_key(&ticket) || self.retained.contains_key(&ticket) { return None; }
        if !matches!(method, AgentMethod::QueueRemove | AgentMethod::QueueEdit | AgentMethod::QueueSend) { return None; }
        if method == AgentMethod::QueueEdit && (!self.edit_enabled || self.edit_count() >= EDITS) { return None; }
        if method == AgentMethod::QueueRemove && self.confirming.as_deref() != Some(run) { return None; }
        let snap = self.snapshot.as_ref()?;
        if !snap.rows.iter().any(|r| r.run_id.as_deref() == Some(run)) || self.busy(&snap.scope, &snap.backend, run) { return None; }
        let params = json!({"target":snap.scope.target.wire(snap.scope.selection), "queue":{"backendId":snap.backend,"revision":snap.revision,"runId":run}});
        self.pending.insert(ticket, Pending { scope: snap.scope.clone(), backend: snap.backend.clone(), revision: snap.revision, run: run.to_owned(), method, edit_admission: self.edit_admission.clone(), initial_ticket: ticket, recovery_of: None });
        if method == AgentMethod::QueueEdit { self.edit_enabled = false; }
        self.confirming = None;
        Some(QueueRequest { ticket, method, params, edit_admission: self.edit_admission.clone(), recovery: false, recovery_of: None })
    }
    /// Explicit reconciliation after the real RPC completed. Keep the original
    /// unknown receipt until a verified same-run retained payload arrives.
    fn recover_unknown(&mut self, ticket: u64, original: u64) -> Option<QueueRequest> {
        let scope = self.scope.as_ref()?;
        let admission = self.recovery_admission.as_ref()?;
        let p = self.unknown.get(&original)?;
        if !self.active || !self.recovery_enabled || p.method != AgentMethod::QueueEdit || p.initial_ticket != original
            || scope.epoch != p.scope.epoch || scope.target != p.scope.target
            || self.closed.contains(&scope.epoch) || admission.epoch != scope.epoch || admission.selection != scope.selection
            || ticket > SAFE || self.pending.contains_key(&ticket) || self.unknown.contains_key(&ticket)
            || self.settled.contains_key(&ticket) || self.retained.contains_key(&ticket)
            || self.pending.values().any(|v| v.recovery_of == Some(original)) { return None; }
        let params = json!({"target":scope.target.wire(scope.selection),
            "queue":{"backendId":p.backend,"revision":p.revision,"runId":p.run}});
        let mut pending = p.clone(); pending.scope = scope.clone();
        // Carry the first unknown ticket across every attempt, never this RPC ticket.
        pending.edit_admission = Some(admission.clone()); pending.recovery_of = Some(p.initial_ticket);
        self.pending.insert(ticket, pending);
        self.recovery_enabled = false;
        Some(QueueRequest { ticket, method: AgentMethod::QueueEdit, params,
            edit_admission: Some(admission.clone()), recovery: true, recovery_of: Some(p.initial_ticket) })
    }
    fn quarantine(&mut self, ticket: u64, p: Pending) {
        // A recovery failure preserves the original unknown slot.
        if p.recovery_of.is_none() { self.unknown.insert(ticket, p); }
    }
    fn receive(&mut self, response: &Response) -> Option<QueueEditReady> {
        let p = self.pending.get(&response.ticket)?;
        if p.scope.epoch != response.connection_epoch || p.method != response.method { return None; }
        let p = self.pending.remove(&response.ticket).unwrap();
        let Ok(v) = &response.result else {
            if self.scope.as_ref() == Some(&p.scope) { self.notice = Some(UNKNOWN); }
            self.quarantine(response.ticket, p); return None;
        };
        if v["target"] != p.scope.target.wire(p.scope.selection) || v["runId"].as_str() != Some(p.run.as_str()) {
            if self.scope.as_ref() == Some(&p.scope) { self.notice = Some(UNKNOWN); }
            self.quarantine(response.ticket, p); return None;
        }
        let phase = v["phase"].as_str().unwrap_or("unknown");
        if phase == "edited" && p.method == AgentMethod::QueueEdit {
            if let Some((body, attachments)) = edit_payload(&v["payload"]) {
                let ready = QueueEditReady { ticket: response.ticket, target: p.scope.target.clone(), run_id: p.run.clone(), text: body, attachments, edit_admission: p.edit_admission.clone(), recovery: p.recovery_of.is_some(), recovery_of: p.recovery_of };
                if let Some(original) = p.recovery_of { self.unknown.remove(&original); }
                self.notice = None;
                self.retained.insert(response.ticket, (p.scope.clone(), ready.clone()));
                self.settled.insert(response.ticket, p.clone());
                // A stale selection keeps the result in the explicit recovery bar.
                if self.active && self.scope.as_ref() == Some(&p.scope) && v["publishable"] == true { return Some(ready); }
                return None;
            }
        } else if (phase == "removed" && p.method == AgentMethod::QueueRemove)
            || (phase == "accepted" && p.method == AgentMethod::QueueSend) || phase == "rejected" {
            if p.recovery_of.is_some() {
                self.notice = Some("核对取回未确认，原结果继续隔离；后端未提供可用的原消息回执。");
            } else { self.settled.insert(response.ticket, p); }
            return None;
        }
        if self.scope.as_ref() == Some(&p.scope) { self.notice = Some(UNKNOWN); }
        self.quarantine(response.ticket, p); None
    }
    fn owner_closed(&mut self, epoch: u64) {
        self.closed.insert(epoch);
        self.pending.retain(|_, p| p.scope.epoch != epoch);
        self.unknown.retain(|_, p| p.scope.epoch != epoch);
        self.settled.retain(|_, p| p.scope.epoch != epoch);
        self.edit_enabled = false; self.recovery_enabled = false;
    }
}
fn edit_payload(v: &Value) -> Option<(String, Value)> {
    let body = v["text"].as_str().filter(|s| s.len() <= TEXT && !s.contains('\0'))?;
    let a = v["attachments"].as_array()?;
    if a.len() > 32 { return None; }
    let mut seen = BTreeSet::new();
    for receipt in a {
        crate::attachment_panel::Attachment::parse(receipt)?;
        if !seen.insert(receipt["id"].as_str()?) { return None; }
    }
    Some((body.to_owned(), v["attachments"].clone()))
}

pub struct QueuePanel { model: QueueState, palette: NativePalette, tickets: Rc<Cell<u64>>, source: Option<QueueSource> }
impl EventEmitter<QueueRequest> for QueuePanel {}
impl EventEmitter<QueueEditReady> for QueuePanel {}
impl QueuePanel {
    pub fn new(tickets: Rc<Cell<u64>>, _cx: &mut Context<Self>) -> Self {
        Self { model: QueueState::default(), palette: NativePalette::default(), tickets, source: None }
    }
    pub fn set_scope(&mut self, target: ConversationTarget, epoch: u64, selection: u64, active: bool, cx: &mut Context<Self>) {
        self.model.set_scope(target, epoch, selection, active); self.source = None; cx.notify();
    }
    pub fn set_palette(&mut self, palette: NativePalette, cx: &mut Context<Self>) { self.palette = palette; cx.notify(); }
    pub fn capture_source(&self) -> Option<QueueSource> { self.model.capture_source() }
    /// Parent-captured source, consumed by the next bare apply call only.
    pub fn set_source(&mut self, source: QueueSource) { self.source = Some(source); }
    pub fn apply_state(&mut self, info: &Value, cx: &mut Context<Self>) -> bool {
        let Some(s) = self.source.take() else { return false; }; self.apply_state_from(&s, info, cx)
    }
    pub fn apply_event(&mut self, event: &Value, cx: &mut Context<Self>) -> bool {
        let Some(s) = self.source.take() else { return false; }; self.apply_event_from(&s, event, cx)
    }
    pub fn apply_state_from(&mut self, s: &QueueSource, info: &Value, cx: &mut Context<Self>) -> bool {
        let ok = self.model.apply_state(s, info); if ok { cx.notify(); } ok
    }
    pub fn apply_event_from(&mut self, s: &QueueSource, event: &Value, cx: &mut Context<Self>) -> bool {
        let ok = self.model.apply_event(s, event); if ok { cx.notify(); } ok
    }
    pub fn set_edit_admission(&mut self, admission: Option<QueueEditAdmission>, enabled: bool, cx: &mut Context<Self>) {
        if self.model.edit_admission != admission || self.model.edit_enabled != enabled {
            self.model.edit_admission = admission; self.model.edit_enabled = enabled; cx.notify();
        }
    }
    /// Parent grants this independently of ordinary new-edit/send admission.
    /// Token certifies its fresh empty-draft/attachment/picker check.
    pub fn set_recovery_admission(&mut self, admission: Option<QueueEditAdmission>, enabled: bool, cx: &mut Context<Self>) {
        if self.model.recovery_admission != admission || self.model.recovery_enabled != enabled {
            self.model.recovery_admission = admission; self.model.recovery_enabled = enabled; cx.notify();
        }
    }
    pub fn receive(&mut self, response: &Response, cx: &mut Context<Self>) {
        if let Some(ready) = self.model.receive(response) { cx.emit(ready); } cx.notify();
    }
    /// Only a synchronous positive "not enqueued" transport receipt; timeout/EOF
    /// without a Closed receipt must keep the real request pending.
    pub fn rejected(&mut self, ticket: u64, cx: &mut Context<Self>) {
        if self.model.pending.remove(&ticket).is_some() { self.model.notice = Some("操作未提交，队列保持原样。"); } cx.notify();
    }
    pub fn owner_closed(&mut self, epoch: u64, cx: &mut Context<Self>) { self.model.owner_closed(epoch); cx.notify(); }
    /// Parent calls after successfully restoring the composer, never on event delivery.
    pub fn acknowledge_edit(&mut self, ticket: u64, cx: &mut Context<Self>) { self.model.retained.remove(&ticket); cx.notify(); }
    pub fn retained_edit(&self, ticket: u64) -> Option<&QueueEditReady> { self.model.retained.get(&ticket).map(|(_, r)| r) }
    fn dispatch(&mut self, run: &str, method: AgentMethod, cx: &mut Context<Self>) {
        let Some(ticket) = self.tickets.get().checked_add(1).filter(|t| *t <= SAFE) else { return; };
        if let Some(request) = self.model.admit(ticket, run, method) { self.tickets.set(ticket); cx.emit(request); cx.notify(); }
    }
}
impl Render for QueuePanel {
    fn render(&mut self, _window: &mut gpui::Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.palette.colors();
        let mut panel = div().w_full().flex().flex_col().gap_1().text_size(px(12.)).text_color(rgb(c.text));
        if !self.model.active { return panel; }
        if self.model.visible() {
            let snap = self.model.snapshot.as_ref().unwrap();
            let count = snap.rows.len() + snap.steering.len();
            let mut card = div().w_full().flex().flex_col().gap_1().p_2().bg(rgb(c.panel)).border_1().border_color(rgb(c.border)).rounded(px(CARD_RADIUS))
                .child(theme::button("queue-toggle", format!("{} 排队消息 · {}", if self.model.expanded { "▾" } else { "▸" }, count), self.palette)
                    .on_click(cx.listener(|this, _, _, cx| { this.model.expanded = !this.model.expanded; cx.notify(); })));
            if self.model.expanded {
                for body in &snap.steering { card = card.child(div().child(format!("引导 · {}", body))); }
                // Snapshot has a strict aggregate text budget. No inner scrolling or
                // cloned wire JSON; children own only their bounded displayed strings.
                for (i, row) in snap.rows.iter().enumerate() {
                    let mut item = div().flex().flex_col().gap_1().child(format!("{}. {}", i + 1, row.text));
                    if row.admission_failed { item = item.child(div().text_color(rgb(c.warm)).child(ADMISSION)); }
                    if let Some(run) = &row.run_id {
                        if self.model.busy(&snap.scope, &snap.backend, run) { item = item.child("操作处理中 / 待确认"); }
                        else {
                            let mut actions = div().flex().gap_2();
                            for (label, method) in [("发送", AgentMethod::QueueSend), ("取回编辑", AgentMethod::QueueEdit), ("移除", AgentMethod::QueueRemove)] {
                                if method == AgentMethod::QueueEdit && (!self.model.edit_enabled || self.model.edit_count() >= EDITS) {
                                    actions = actions.child(div().text_color(rgb(c.muted)).child("取回编辑（请先清空草稿与附件）")); continue;
                                }
                                let id = run.clone(); let scope = snap.scope.clone(); let backend = snap.backend.clone(); let revision = snap.revision;
                                actions = actions.child(theme::button(format!("queue-{}-{}", i, label), label, self.palette).on_click(cx.listener(move |this, _, _, cx| {
                                    if this.model.snapshot.as_ref().is_none_or(|s| s.scope != scope || s.backend != backend || s.revision != revision) { return; }
                                    if method == AgentMethod::QueueRemove { this.model.confirming = Some(id.clone()); cx.notify(); }
                                    else { this.dispatch(&id, method, cx); }
                                })));
                            }
                            item = item.child(actions);
                            if self.model.confirming.as_ref() == Some(run) {
                                let id = run.clone(); let scope = snap.scope.clone(); let revision = snap.revision;
                                item = item.child(div().flex().gap_2().child("确认移除这条未发送消息？")
                                    .child(theme::button(format!("queue-confirm-{i}"), "确认移除", self.palette).on_click(cx.listener(move |this, _, _, cx| {
                                        if this.model.snapshot.as_ref().is_some_and(|s| s.scope == scope && s.revision == revision) { this.dispatch(&id, AgentMethod::QueueRemove, cx); }
                                    })))
                                    .child(theme::button(format!("queue-cancel-{i}"), "取消", self.palette).on_click(cx.listener(|this, _, _, cx| { this.model.confirming = None; cx.notify(); }))));
                            }
                        }
                    } else { item = item.child(div().text_color(rgb(c.muted)).child("原生队列项 · 仅显示")); }
                    card = card.child(item);
                }
            }
            panel = panel.child(card);
        }
        if let Some(notice) = self.model.notice { panel = panel.child(div().text_color(rgb(c.warm)).child(notice)); }
        for (original, p) in &self.model.unknown {
            if p.method != AgentMethod::QueueEdit || self.model.scope.as_ref().is_none_or(|s| s.target != p.scope.target || s.epoch != p.scope.epoch) { continue; }
            let original = *original;
            let pending = self.model.pending.values().any(|v| v.recovery_of == Some(original));
            let mut bar = div().flex().gap_2().child("取回结果待确认 · 原消息保持隔离");
            if self.model.recovery_enabled && !pending {
                bar = bar.child(theme::button(format!("queue-check-{original}"), "核对取回", self.palette).on_click(cx.listener(move |this, _, _, cx| {
                    let Some(ticket) = this.tickets.get().checked_add(1).filter(|t| *t <= SAFE) else { return; };
                    if let Some(request) = this.model.recover_unknown(ticket, original) {
                        this.tickets.set(ticket); cx.emit(request); cx.notify();
                    }
                })));
            } else {
                bar = bar.child(div().text_color(rgb(c.muted)).child(if pending { "正在核对取回" } else { "核对取回（请先清空草稿与附件）" }));
            }
            panel = panel.child(bar);
        }
        for (ticket, (scope, ready)) in &self.model.retained {
            // Recovery may cross selection revisions, but only after explicit user
            // intent for the same real conversation and fresh parent edit admission.
            if self.model.scope.as_ref().is_none_or(|s| s.target != scope.target) { continue; }
            let ticket = *ticket;
            let mut bar = div().flex().gap_2().child("已取回编辑 · 内容保留，等待恢复");
            if self.model.edit_enabled || self.model.recovery_enabled {
                let target = ready.target.clone();
                bar = bar.child(theme::button(format!("queue-recover-{ticket}"), "恢复到空草稿", self.palette).on_click(cx.listener(move |this, _, _, cx| {
                    if !(this.model.edit_enabled || this.model.recovery_enabled) || !this.model.active || this.model.scope.as_ref().is_none_or(|s| s.target != target) { return; }
                    if let Some((_, ready)) = this.model.retained.get(&ticket) {
                        let mut ready = ready.clone(); ready.recovery = true;
                        ready.edit_admission = if this.model.recovery_enabled { this.model.recovery_admission.clone() } else { this.model.edit_admission.clone() };
                        this.model.edit_enabled = false; this.model.recovery_enabled = false; cx.emit(ready); cx.notify();
                    }
                })));
            }
            panel = panel.child(bar);
        }
        panel
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn target() -> ConversationTarget { ConversationTarget { cwd: "/work".into(), session_path: Some("/sdk/a".into()), session_id: Some("a".into()) } }
    fn model() -> QueueState { let mut m = QueueState::default(); m.set_scope(target(), 1, 7, true); m }
    fn push(revision: u64) -> Value { json!({"type":"queue_update", "steering":[], "followUp":["first","native","last"], "followUpRunIds":["r1",null,"r2"], "nativeFollowUpCount":1,
        "queueScope":{"backendId":"b","revision":revision,"cwd":"/work","sessionPath":"/sdk/a"},
        "_pionLive":{"backendId":"b","revision":revision,"cwd":"/work","sessionPath":"/sdk/a"}}) }
    #[test] fn bounded_identity_and_new_revision_errors() {
        let mut m = model(); let source = m.capture_source().unwrap(); let mut p = push(1);
        p["admissionErrors"] = json!([{"runId":"r1","code":"admission-failed","detail":"secret"}]);
        assert!(m.apply_event(&source, &p)); assert!(m.snapshot.as_ref().unwrap().rows[0].admission_failed);
        assert!(!m.apply_event(&source, &push(1))); assert!(m.apply_event(&source, &push(2)));
        assert!(!m.snapshot.as_ref().unwrap().rows[0].admission_failed);
        let mut bad = push(3); bad["followUpRunIds"] = json!(["r1",null,"r1"]);
        assert!(!m.apply_event(&source, &bad)); assert_eq!(m.snapshot.as_ref().unwrap().revision, 2);
        bad = push(3); bad["queueScope"]["backendId"] = json!("foreign"); assert!(!m.apply_event(&source, &bad));
        assert_eq!(m.snapshot.as_ref().unwrap().rows[2].text, "last");
        assert!(m.admit(1, "native", AgentMethod::QueueSend).is_none());
    }
    #[test] fn push_fences_old_query_and_selection() {
        let mut m = model(); let s = m.capture_source().unwrap(); assert!(m.apply_event(&s, &push(1)));
        let info = json!({"sessionId":"a","sessionFile":"/sdk/a","liveState":push(2)["_pionLive"],"queuedMessages":push(2)});
        assert!(!m.apply_state(&s, &info)); let query = m.capture_source().unwrap(); assert!(m.apply_state(&query, &info));
        let mut wrong = info.clone(); wrong["sessionId"] = json!("other");
        assert!(!m.apply_state(&m.capture_source().unwrap(), &wrong));
        m.set_scope(target(), 1, 8, true); assert!(!m.apply_event(&s, &push(3))); assert!(!m.visible());
    }
    #[test] fn actual_pending_and_unknown_do_not_retry() {
        let mut m = model(); let s = m.capture_source().unwrap(); m.apply_event(&s, &push(1));
        assert!(m.admit(1, "r1", AgentMethod::QueueRemove).is_none());
        m.confirming = Some("r1".into()); assert!(m.admit(1, "r1", AgentMethod::QueueRemove).is_some());
        assert!(m.admit(2, "r2", AgentMethod::QueueSend).is_some());
        m.set_scope(target(), 1, 8, false); assert_eq!(m.pending.len(), 2);
        let v = json!({"target":target().wire(7),"runId":"r1","phase":"unknown","publishable":false});
        m.receive(&Response { connection_epoch:1,ticket:1,id:1,method:AgentMethod::QueueRemove,result:Ok(v) });
        assert_eq!(m.unknown.len(), 1); assert_eq!(m.snapshot.as_ref().unwrap().rows.len(), 3);
        m.owner_closed(1); assert!(m.pending.is_empty()); assert!(m.unknown.is_empty());
    }
    #[test] fn positive_receipt_waits_for_new_snapshot_before_readmission() {
        let mut m = model(); let s = m.capture_source().unwrap(); m.apply_event(&s, &push(1));
        m.admit(1, "r1", AgentMethod::QueueSend).unwrap();
        m.receive(&Response { connection_epoch:1,ticket:1,id:1,method:AgentMethod::QueueSend,
            result:Ok(json!({"target":target().wire(7),"runId":"r1","phase":"accepted","publishable":true})) });
        assert!(m.pending.is_empty()); assert!(m.admit(2, "r1", AgentMethod::QueueSend).is_none());
        assert_eq!(m.snapshot.as_ref().unwrap().rows.len(), 3);
        m.apply_event(&s, &push(2)); assert!(m.admit(2, "r1", AgentMethod::QueueSend).is_some());
    }
    #[test] fn edit_receipts_use_shared_six_field_whitelist() {
        let receipt = json!({"id":"attachment-00000000-0000-4000-8000-000000000000","name":"a.png","mimeType":"image/png","width":1,"height":1,"byteLength":42});
        let payload = json!({"text":"original","attachments":[receipt.clone()]});
        assert_eq!(edit_payload(&payload).unwrap().1, payload["attachments"]);
        for field in ["name", "width", "height"] {
            let mut bad = receipt.clone(); bad.as_object_mut().unwrap().remove(field);
            assert!(edit_payload(&json!({"text":"x","attachments":[bad]})).is_none());
        }
        for (key, value) in [("data", json!("forbidden")), ("id", json!("attachment-bad")), ("width", json!(4097)), ("mimeType", json!("image/svg+xml"))] {
            let mut bad = receipt.clone(); bad[key] = value;
            assert!(edit_payload(&json!({"text":"x","attachments":[bad]})).is_none());
        }
        assert!(edit_payload(&json!({"text":"x","attachments":[receipt.clone(),receipt]})).is_none());
    }
    #[test] fn edit_dispatch_and_initial_result_keep_original_click_admission() {
        let mut m = model(); let source = m.capture_source().unwrap(); m.apply_event(&source, &push(1));
        let click = QueueEditAdmission { token: 3, epoch: 1, selection: 7 };
        m.edit_enabled = true; m.edit_admission = Some(click.clone());
        let request = m.admit(1, "r1", AgentMethod::QueueEdit).unwrap(); assert_eq!(request.edit_admission, Some(click.clone()));
        m.edit_admission = Some(QueueEditAdmission { token: 5, epoch: 1, selection: 7 });
        let ready = m.receive(&Response { connection_epoch:1,ticket:1,id:1,method:AgentMethod::QueueEdit,
            result:Ok(json!({"target":target().wire(7),"runId":"r1","phase":"edited","publishable":true,"payload":{"text":"original","attachments":[]}})) }).unwrap();
        assert_eq!(ready.edit_admission, Some(click)); assert!(!ready.recovery); assert!(m.retained.contains_key(&1));
    }
    #[test] fn explicit_unknown_recovery_preserves_fences_and_waits_for_positive_payload() {
        let mut m = model(); let s = m.capture_source().unwrap(); m.apply_event(&s, &push(1));
        m.edit_enabled = true; m.edit_admission = Some(QueueEditAdmission { token: 3, epoch: 1, selection: 7 });
        m.admit(1, "r1", AgentMethod::QueueEdit).unwrap();
        m.recovery_enabled = true; m.recovery_admission = Some(QueueEditAdmission { token: 4, epoch: 1, selection: 7 });
        assert!(m.recover_unknown(2, 1).is_none()); // Original real RPC still held.
        m.receive(&Response { connection_epoch:1,ticket:1,id:1,method:AgentMethod::QueueEdit,
            result:Ok(json!({"target":target().wire(7),"runId":"r1","phase":"unknown","publishable":true})) });
        m.set_scope(target(), 1, 8, true);
        m.recovery_admission = Some(QueueEditAdmission { token: 5, epoch: 1, selection: 8 }); m.recovery_enabled = true;
        // A newer snapshot has no original row: recovery still uses original identity.
        let mut next = push(9); next["followUp"] = json!([]); next["followUpRunIds"] = json!([]); next["nativeFollowUpCount"] = json!(0);
        let source = m.capture_source().unwrap(); assert!(m.apply_event(&source, &next));
        let request = m.recover_unknown(2, 1).unwrap(); assert!(request.recovery);
        assert_eq!(request.params["queue"], json!({"backendId":"b","revision":1,"runId":"r1"}));
        assert_eq!(request.params["target"], target().wire(8));
        assert_eq!(request.edit_admission.as_ref().unwrap().token, 5);
        m.recovery_enabled = true; assert!(m.recover_unknown(3, 1).is_none());
        m.receive(&Response { connection_epoch:1,ticket:2,id:2,method:AgentMethod::QueueEdit,
            result:Ok(json!({"target":target().wire(8),"runId":"r1","phase":"rejected","publishable":true})) });
        assert!(m.unknown.contains_key(&1)); assert_eq!(m.unknown.len(), 1);
        m.recovery_enabled = true; m.recover_unknown(3, 1).unwrap();
        m.receive(&Response { connection_epoch:1,ticket:3,id:3,method:AgentMethod::QueueEdit,
            result:Ok(json!({"target":target().wire(8),"runId":"foreign","phase":"edited","publishable":true,"payload":{"text":"bad","attachments":[]}})) });
        assert!(m.unknown.contains_key(&1)); assert!(m.retained.is_empty());
        m.recovery_enabled = true; m.recover_unknown(4, 1).unwrap();
        let ready = m.receive(&Response { connection_epoch:1,ticket:4,id:4,method:AgentMethod::QueueEdit,
            result:Ok(json!({"target":target().wire(8),"runId":"r1","phase":"edited","publishable":true,"payload":{"text":"original","attachments":[]}})) }).unwrap();
        assert!(ready.recovery); assert_eq!(ready.text, "original"); assert!(m.unknown.is_empty());
        assert!(m.retained.contains_key(&4)); // Parent acknowledgement owns disposal.
    }
    #[test] fn repeated_unknown_recovery_always_retires_the_initial_ticket_only() {
        let mut m = model(); let s = m.capture_source().unwrap(); m.apply_event(&s, &push(1));
        m.edit_enabled = true; m.admit(10, "r1", AgentMethod::QueueEdit).unwrap();
        let response = |ticket, phase: &str, payload| Response { connection_epoch: 1, ticket, id: ticket,
            method: AgentMethod::QueueEdit, result: Ok(json!({"target":target().wire(7),"runId":"r1",
                "phase":phase,"publishable":true,"payload":payload})) };
        m.receive(&response(10, "unknown", Value::Null));
        m.recovery_admission = Some(QueueEditAdmission { token: 6, epoch: 1, selection: 7 });
        for (ticket, phase, payload) in [
            (11, "unknown", Value::Null),
            (12, "edited", Value::Null), // A phase alone grants no retention receipt.
            (13, "rejected", Value::Null),
        ] {
            m.recovery_enabled = true;
            let request = m.recover_unknown(ticket, 10).unwrap();
            assert_eq!(request.recovery_of, Some(10));
            assert_eq!(m.pending[&ticket].initial_ticket, 10);
            m.recovery_enabled = true;
            assert!(m.recover_unknown(ticket + 100, 10).is_none());
            m.receive(&response(ticket, phase, payload));
            assert_eq!(m.unknown.keys().copied().collect::<Vec<_>>(), vec![10]);
            assert!(m.retained.is_empty());
            m.recovery_enabled = true;
            assert!(m.recover_unknown(ticket + 100, ticket).is_none());
        }
        m.recovery_enabled = true;
        assert_eq!(m.recover_unknown(14, 10).unwrap().recovery_of, Some(10));
        let ready = m.receive(&response(14, "edited", json!({"text":"original","attachments":[]}))).unwrap();
        assert_eq!(ready.ticket, 14); assert_eq!(ready.recovery_of, Some(10));
        assert!(m.unknown.is_empty()); assert!(m.retained.contains_key(&14));
        // Parent ACK addresses the payload ticket, not the retired isolation ticket.
        m.retained.remove(&10); assert!(m.retained.contains_key(&14));
        m.retained.remove(&ready.ticket); assert!(m.retained.is_empty());
    }
    #[test] fn late_edit_is_retained_without_publication() {
        let mut m = model(); let s = m.capture_source().unwrap(); m.apply_event(&s, &push(1));
        assert!(m.admit(1, "r1", AgentMethod::QueueEdit).is_none()); m.edit_enabled = true;
        assert!(m.admit(1, "r1", AgentMethod::QueueEdit).is_some()); assert!(!m.edit_enabled);
        m.set_scope(target(), 1, 8, true);
        let response = Response { connection_epoch:1,ticket:1,id:1,method:AgentMethod::QueueEdit,result:Ok(json!({"target":target().wire(7),"runId":"r1","phase":"edited","publishable":true,
            "payload":{"text":"original","attachments":[{"id":"attachment-00000000-0000-4000-8000-000000000000","name":"a.png","mimeType":"image/png","width":1,"height":1,"byteLength":42}]}})) };
        assert!(m.receive(&response).is_none()); assert_eq!(m.retained[&1].1.text, "original");
        assert!(m.pending.is_empty()); assert!(edit_payload(&json!({"text":"x","attachments":[{"id":"x","mimeType":"image/png","byteLength":1,"data":"forbidden"}]})).is_none());
    }
}
