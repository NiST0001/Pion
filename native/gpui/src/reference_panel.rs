//! Persistent text-reference projection. Original text/FDs stay in Node; IDs
//! associate private display receipts and carry no SDK message/entry identity.
//! Parent owns the existing composer Entity, revision and controlled spans.
//! Call set_draft_revision on each edit, then set_trigger(trailing_trigger(text))
//! (or set_query + set_trigger_range). No keyboard handlers or input replacement
//! live here. ReferenceInsert is an intent: parent MUST recheck its exact owner,
//! cached composer Entity, selection, draft revision and trigger span before edit.
//! Rejected insert intents leave their receipt on the original draft for recovery.
//! Only a real response/positive non-invocation/owner Closed drains a request.
use std::{cell::Cell, collections::{BTreeMap, BTreeSet}, ops::Range, rc::Rc};
use gpui::{div, prelude::*, px, rgb, Context, EventEmitter, Window};
use serde_json::{json, Value};
use crate::{agent_wire::{AgentMethod, Response}, conversation_state::ConversationTarget,
    theme::{self, NativePalette, CARD_RADIUS}};

const SAFE: u64 = 9_007_199_254_740_991;
#[derive(Clone, Debug)]
pub struct ReferenceRequest { pub ticket: u64, pub method: AgentMethod, pub params: Value }
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReferenceTrigger {
    pub query: String,
    /// UTF-16 offsets in the complete composer text, matching the native editor.
    pub range: Range<usize>,
}
#[derive(Clone, Debug)]
pub struct ReferenceInsert {
    pub epoch: u64, pub selection: u64, pub target: ConversationTarget,
    pub draft_revision: u64, pub reference_id: String, pub token: String,
    pub replacement_trigger_range: Range<usize>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
struct Scope { target: ConversationTarget, epoch: u64, selection: u64, draft: usize }
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReferenceDraftIntent { scope: Scope, revision: u64, text_revision: u64 }
#[derive(Clone, Debug, PartialEq, Eq)]
struct Candidate { path: String, label: String }
#[derive(Clone, Debug)]
struct Reference { id: String, name: String, path: String, bytes: u64 }
impl Reference {
    fn parse(v: &Value) -> Option<Self> {
        if v.as_object()?.len() != 5 || v["mimeType"] != "text/plain" { return None; }
        let id = v["id"].as_str()?; let name = v["name"].as_str()?;
        let path = v["path"].as_str()?; let bytes = v["byteLength"].as_u64()?;
        if !valid_id(id) || !safe_text(name, 4096) || name.is_empty() || !relative_path(path)
            || bytes > SAFE { return None; }
        Some(Self { id: id.into(), name: name.into(), path: path.into(), bytes })
    }
}
fn safe_text(s: &str, max: usize) -> bool {
    s.encode_utf16().count() <= max && !s.chars().any(|c| c.is_control()
        || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{fffd}'))
}
fn relative_path(s: &str) -> bool {
    !s.is_empty() && safe_text(s, 1024) && !s.contains(['\\', ':'])
        && s.split('/').all(|p| !p.is_empty() && !matches!(p, "." | "..") && !p.eq_ignore_ascii_case(".git"))
}
fn valid_id(s: &str) -> bool {
    let Some(s) = s.strip_prefix("reference-") else { return false; };
    let b = s.as_bytes();
    b.len() == 36 && b.iter().enumerate().all(|(i, c)| if [8, 13, 18, 23].contains(&i) { *c == b'-' }
        else { c.is_ascii_digit() || (b'a'..=b'f').contains(c) })
        && b[14] == b'4' && matches!(b[19], b'8' | b'9' | b'a' | b'b')
}
/// Tail-only trigger; an email/inline word never opens the menu. No caret move,
/// Enter handling, IME processing or guessed body/string-diff identity here.
/// Parent calls this after a committed edit, not during an IME composition.
pub fn trailing_trigger(text: &str) -> Option<ReferenceTrigger> {
    let (start, _) = text.char_indices().rev().find(|(_, c)| matches!(c, '@' | '＠'))?;
    if start > 0 && !text[..start].chars().next_back()?.is_whitespace() { return None; }
    let marker = text[start..].chars().next()?;
    let query = &text[start + marker.len_utf8()..];
    if !safe_text(query, 256) || query.chars().any(|c| c.is_whitespace() || matches!(c, '@' | '＠' | '"')) { return None; }
    Some(ReferenceTrigger { query: query.into(), range: text[..start].encode_utf16().count()..text.encode_utf16().count() })
}
struct Draft { target: ConversationTarget, epoch: u64, refs: Vec<Reference>, error: Option<&'static str> }
#[derive(Clone)]
enum Operation {
    List { generation: u64, query: String },
    Prepare { intent: ReferenceDraftIntent, generation: u64, path: String, range: Range<usize> },
    Release { ids: Vec<String> },
}
#[derive(Clone)]
struct Pending { scope: Scope, method: AgentMethod, operation: Operation }
#[derive(Default)]
struct Model {
    scope: Option<Scope>, active: bool, revision: u64, text_revision: u64,
    generation: u64, query: Option<String>, trigger_range: Option<Range<usize>>,
    attempted: Option<u64>, entries: Vec<Candidate>, truncated: bool,
    drafts: Vec<Draft>, pending: BTreeMap<u64, Pending>, closed: BTreeSet<u64>,
    confirmation: Option<(ReferenceDraftIntent, String)>,
}
impl Model {
    fn retire_menu(&mut self) {
        self.generation = self.generation.saturating_add(1);
        self.entries.clear(); self.truncated = false; self.confirmation = None;
    }
    fn bump(&mut self) { self.revision = self.revision.saturating_add(1); self.confirmation = None; }
    fn intent(&self) -> Option<ReferenceDraftIntent> {
        let scope = self.scope.as_ref()?;
        if !self.active || self.closed.contains(&scope.epoch) || self.revision == u64::MAX || self.generation == u64::MAX { return None; }
        Some(ReferenceDraftIntent { scope: scope.clone(), revision: self.revision, text_revision: self.text_revision })
    }
    fn set_scope(&mut self, target: ConversationTarget, epoch: u64, selection: u64, active: bool) {
        if !target.valid() || epoch == 0 || selection == 0 || selection > SAFE {
            self.scope = None; self.active = false; self.query = None; self.trigger_range = None;
            self.retire_menu(); self.bump(); return;
        }
        let draft = self.drafts.iter().position(|d| d.epoch == epoch && d.target == target).unwrap_or_else(|| {
            self.drafts.push(Draft { target: target.clone(), epoch, refs: Vec::new(), error: None }); self.drafts.len() - 1
        });
        let next = Scope { target, epoch, selection, draft };
        if self.scope.as_ref() != Some(&next) || self.active != active {
            self.query = None; self.trigger_range = None; self.retire_menu(); self.bump();
        }
        self.scope = Some(next); self.active = active;
    }
    fn set_query(&mut self, query: Option<String>) {
        let query = query.filter(|q| safe_text(q, 256) && !q.chars().any(char::is_whitespace));
        if self.query != query { self.query = query; self.trigger_range = None; self.retire_menu(); self.bump(); }
    }
    fn set_text_revision(&mut self, revision: u64) {
        if self.text_revision != revision {
            self.text_revision = revision; self.trigger_range = None;
            // The caller immediately supplies the freshly parsed trigger. Old
            // candidate/insert/confirmation intents retire even for query ABA.
            self.query = None; self.retire_menu(); self.bump();
        }
    }
    fn busy(&self) -> bool {
        // Filename discovery alone never gates Enter/Send. Mutating snapshot
        // requests and confirmation do protect the parent's captured IDs.
        self.scope.as_ref().is_some_and(|s| self.pending.values().any(|p|
            p.scope.draft == s.draft && !matches!(&p.operation, Operation::List { .. })))
            || self.confirmation.is_some()
    }
    fn list_request(&mut self) -> Option<(Scope, Operation)> {
        // Global serial slot, also across cwd/owner switches. A hidden old query
        // drains for real before exactly one latest visible query is dispatched.
        if !self.pending.is_empty() || self.attempted == Some(self.generation) { return None; }
        let intent = self.intent()?; let query = self.query.clone()?;
        self.attempted = Some(self.generation);
        Some((intent.scope, Operation::List { generation: self.generation, query }))
    }
    fn insert(&self, reference: &Reference, intent: &ReferenceDraftIntent, range: Range<usize>) -> Option<ReferenceInsert> {
        if self.intent().as_ref() != Some(intent) { return None; }
        Some(ReferenceInsert { epoch: intent.scope.epoch, selection: intent.scope.selection,
            target: intent.scope.target.clone(), draft_revision: intent.text_revision,
            reference_id: reference.id.clone(), token: format!("@{}", serde_json::to_string(&reference.path).ok()?),
            replacement_trigger_range: range })
    }
    fn receive(&mut self, response: &Response) -> (bool, Option<ReferenceInsert>) {
        let Some(p) = self.pending.get(&response.ticket) else { return (false, None); };
        if p.scope.epoch != response.connection_epoch || p.method != response.method { return (false, None); }
        let p = self.pending.remove(&response.ticket).unwrap();
        let current = self.scope.as_ref() == Some(&p.scope) && self.active && !self.closed.contains(&p.scope.epoch);
        let Ok(v) = &response.result else {
            self.drafts[p.scope.draft].error = Some("参考操作失败；正文与已有参考保留，请手动重试。");
            return (true, None);
        };
        if v["target"] != p.scope.target.wire(p.scope.selection) {
            self.drafts[p.scope.draft].error = Some("参考回执归属无效；正文与已有参考保留。");
            return (true, None);
        }
        match p.operation {
            Operation::List { generation, query } => {
                if !current || generation != self.generation || self.query.as_ref() != Some(&query) { return (true, None); }
                let entries = (|| {
                    if v["query"].as_str() != Some(query.as_str()) || !v["truncated"].is_boolean() { return None; }
                    let values = v["entries"].as_array().filter(|a| a.len() <= 40)?;
                    let mut seen = BTreeSet::new(); let mut entries = Vec::new();
                    for value in values {
                        if value.as_object()?.len() != 2 { return None; }
                        let path = value["path"].as_str()?; let label = value["label"].as_str()?;
                        if !relative_path(path) || label.is_empty() || !safe_text(label, 1024) || !seen.insert(path) { return None; }
                        entries.push(Candidate { path: path.into(), label: label.into() });
                    }
                    Some(entries)
                })();
                match entries {
                    Some(entries) => { self.entries = entries; self.truncated = v["truncated"] == true; self.drafts[p.scope.draft].error = None; },
                    None => self.drafts[p.scope.draft].error = Some("参考列表回执无效；请修改查询或手动重试。"),
                }
            },
            Operation::Prepare { intent, generation, path, range } => {
                let Some(reference) = Reference::parse(&v["reference"]).filter(|r| r.path == path) else {
                    self.drafts[p.scope.draft].error = Some("文本参考回执无效；原正文保留。"); return (true, None);
                };
                // Preserve the metadata in its original draft even when text,
                // selection/visibility changes. Late replies never emit edits.
                if self.drafts.iter().any(|d| d.refs.iter().any(|r| r.id == reference.id)) {
                    self.drafts[p.scope.draft].error = Some("参考标识重复；原正文保留。"); return (true, None);
                }
                let insertion = if current && generation == self.generation {
                    self.insert(&reference, &intent, range)
                } else { None };
                self.drafts[p.scope.draft].refs.push(reference);
                self.drafts[p.scope.draft].error = None;
                self.bump();
                if insertion.is_some() { self.query = None; self.trigger_range = None; self.retire_menu(); }
                return (true, insertion);
            },
            Operation::Release { ids } => {
                self.drafts[p.scope.draft].refs.retain(|r| !ids.contains(&r.id));
                self.drafts[p.scope.draft].error = None; self.bump();
                // No body mutation: hand-written and edited tokens stay intact.
            },
        }
        (true, None)
    }
    fn restorable(&self, receipts: &Value, intent: &ReferenceDraftIntent) -> Option<Vec<Reference>> {
        if self.intent().as_ref() != Some(intent) || self.busy()
            || !self.drafts[intent.scope.draft].refs.is_empty() { return None; }
        let values = receipts.as_array().filter(|a| a.len() <= 32)?;
        let refs = values.iter().map(Reference::parse).collect::<Option<Vec<_>>>()?;
        let mut ids = BTreeSet::new();
        if refs.iter().any(|r| !ids.insert(r.id.clone()) || self.drafts.iter().any(|d| d.refs.iter().any(|old| old.id == r.id))) { return None; }
        Some(refs)
    }
    fn restore(&mut self, receipts: &Value, intent: &ReferenceDraftIntent) -> bool {
        let Some(refs) = self.restorable(receipts, intent) else { return false; };
        self.drafts[intent.scope.draft].refs = refs;
        self.drafts[intent.scope.draft].error = None; self.bump(); true
    }
    fn adopt(&mut self, target: ConversationTarget, epoch: u64, selection: u64) -> bool {
        let Some(old) = self.scope.clone() else { return false; };
        if old.epoch != epoch || old.target.cwd != target.cwd || old.target.session_path.is_some()
            || old.target.session_id.is_some() || target.history_target().is_none() || selection == 0 || selection > SAFE
            || self.closed.contains(&epoch) || self.drafts.iter().enumerate().any(|(i, d)| i != old.draft && d.epoch == epoch && d.target == target) { return false; }
        self.drafts[old.draft].target = target.clone(); self.scope = Some(Scope { target, selection, ..old });
        self.query = None; self.trigger_range = None; self.retire_menu(); self.bump(); true
    }
    /// Display/journal identity only; live intent still gates every operation.
    fn metadata_ids(&self) -> Vec<String> {
        self.scope.as_ref().map_or_else(Vec::new, |s| self.drafts[s.draft].refs.iter().map(|r| r.id.clone()).collect())
    }
    fn owner_closed(&mut self, epoch: u64) {
        self.closed.insert(epoch); self.pending.retain(|_, p| p.scope.epoch != epoch);
        // Keep saved display metadata; intent()/dispatch still retire this epoch.
        if self.scope.as_ref().is_some_and(|s| s.epoch == epoch) {
            self.query = None; self.trigger_range = None; self.retire_menu(); self.bump();
        }
    }
}

pub struct ReferencePanel { model: Model, tickets: Rc<Cell<u64>>, palette: NativePalette }
impl EventEmitter<ReferenceRequest> for ReferencePanel {}
impl EventEmitter<ReferenceInsert> for ReferencePanel {}
impl ReferencePanel {
    pub fn new(tickets: Rc<Cell<u64>>, _window: &mut Window, _cx: &mut Context<Self>) -> Self {
        Self { model: Model::default(), tickets, palette: NativePalette::default() }
    }
    pub fn set_palette(&mut self, palette: NativePalette, cx: &mut Context<Self>) { self.palette = palette; cx.notify(); }
    pub fn set_scope(&mut self, target: ConversationTarget, epoch: u64, selection: u64, active: bool, cx: &mut Context<Self>) {
        self.model.set_scope(target, epoch, selection, active); self.pump(cx); cx.notify();
    }
    pub fn set_draft_revision(&mut self, revision: u64, cx: &mut Context<Self>) {
        self.model.set_text_revision(revision); cx.notify();
    }
    /// Query-only integration must also supply the exact UTF-16 trigger range
    /// before candidates can be clicked. Prefer set_trigger for atomic updates.
    pub fn set_query(&mut self, query: Option<String>, cx: &mut Context<Self>) {
        self.model.set_query(query); self.pump(cx); cx.notify();
    }
    pub fn set_trigger_range(&mut self, range: Option<Range<usize>>, cx: &mut Context<Self>) {
        let range = range.filter(|r| r.start < r.end);
        if self.model.trigger_range != range {
            self.model.trigger_range = range; self.model.bump();
        }
        cx.notify();
    }
    pub fn set_trigger(&mut self, trigger: Option<ReferenceTrigger>, cx: &mut Context<Self>) {
        let (query, range) = trigger.map_or((None, None), |t| (Some(t.query), Some(t.range)));
        self.model.set_query(query);
        let range = range.filter(|r| r.start < r.end);
        if self.model.trigger_range != range { self.model.trigger_range = range; self.model.bump(); }
        self.pump(cx); cx.notify();
    }
    pub fn intent(&self) -> Option<ReferenceDraftIntent> { self.model.intent() }
    pub fn ids(&self) -> Vec<String> { self.model.metadata_ids() }
    /// Mutating prepare/release/confirmation only; a pending filename query
    /// leaves Enter/Send available while retaining its actual transport slot.
    pub fn busy(&self) -> bool { self.model.busy() }
    pub fn can_restore(&self, receipts: &Value, intent: &ReferenceDraftIntent) -> bool {
        self.model.restorable(receipts, intent).is_some()
    }
    pub fn restore(&mut self, receipts: &Value, intent: &ReferenceDraftIntent, cx: &mut Context<Self>) -> bool {
        let restored = self.model.restore(receipts, intent); if restored { cx.notify(); } restored
    }
    pub fn adopt_same_entity(&mut self, target: ConversationTarget, epoch: u64, selection: u64, cx: &mut Context<Self>) -> bool {
        let adopted = self.model.adopt(target, epoch, selection); if adopted { cx.notify(); } adopted
    }
    /// Only positively accepted Send/queue receipts call this with captured IDs.
    /// Node owns snapshot consumption; this only clears matching local metadata.
    pub fn commit_sent(&mut self, captured_ids: &[String], cx: &mut Context<Self>) {
        let current_changed = self.model.scope.as_ref().is_some_and(|s|
            self.model.drafts[s.draft].refs.iter().any(|r| captured_ids.contains(&r.id)));
        for draft in &mut self.model.drafts { draft.refs.retain(|r| !captured_ids.contains(&r.id)); }
        if current_changed { self.model.bump(); }
        // A delayed send receipt clears captured metadata only. The composer may
        // already hold a new draft/query; the parent owns its successful clear.
        cx.notify();
    }
    pub fn receive(&mut self, response: &Response, cx: &mut Context<Self>) {
        let (handled, insertion) = self.model.receive(response);
        if handled {
            if let Some(insertion) = insertion { cx.emit(insertion); }
            self.pump(cx); cx.notify();
        }
    }
    /// Positive pre-invocation rejection only. Timeout/stop/unknown keeps pending.
    pub fn rejected(&mut self, ticket: u64, cx: &mut Context<Self>) {
        let Some(p) = self.model.pending.get(&ticket).cloned() else { return; };
        self.receive(&Response { connection_epoch: p.scope.epoch, ticket, id: ticket, method: p.method,
            result: Err("transport admission rejected".into()) }, cx);
    }
    pub fn owner_closed(&mut self, epoch: u64, cx: &mut Context<Self>) {
        self.model.owner_closed(epoch); self.pump(cx); cx.notify();
    }
    fn pump(&mut self, cx: &mut Context<Self>) {
        if let Some((scope, operation)) = self.model.list_request() { self.dispatch(scope, operation, cx); }
    }
    fn dispatch(&mut self, scope: Scope, operation: Operation, cx: &mut Context<Self>) {
        if !self.model.pending.is_empty()
            || self.model.intent().as_ref().is_none_or(|intent| intent.scope != scope) { return; }
        let Some(ticket) = self.tickets.get().checked_add(1).filter(|t| *t <= SAFE) else { return; };
        let target = scope.target.wire(scope.selection);
        let (method, params) = match &operation {
            Operation::List { query, .. } => (AgentMethod::ReferencesList, json!({"target":target,"query":query,"limit":40})),
            Operation::Prepare { path, .. } => (AgentMethod::ReferencesPrepare, json!({"target":target,"path":path})),
            Operation::Release { ids } => (AgentMethod::ReferencesRelease, json!({"target":target,"ids":ids})),
        };
        self.tickets.set(ticket); self.model.pending.insert(ticket, Pending { scope, method, operation });
        cx.emit(ReferenceRequest { ticket, method, params }); cx.notify();
    }
    fn choose(&mut self, intent: ReferenceDraftIntent, generation: u64, path: String, cx: &mut Context<Self>) {
        if self.model.intent().as_ref() != Some(&intent) || generation != self.model.generation
            || !self.model.pending.is_empty() || !self.model.entries.iter().any(|e| e.path == path) { return; }
        let Some(range) = self.model.trigger_range.clone() else { return; };
        self.dispatch(intent.scope.clone(), Operation::Prepare { intent, generation, path, range }, cx);
    }
    fn confirm_remove(&mut self, intent: ReferenceDraftIntent, id: String, cx: &mut Context<Self>) {
        if self.model.intent().as_ref() != Some(&intent) || !self.model.pending.is_empty()
            || self.model.confirmation.as_ref() != Some(&(intent.clone(), id.clone()))
            || !self.model.drafts[intent.scope.draft].refs.iter().any(|r| r.id == id) { return; }
        self.model.confirmation = None;
        self.dispatch(intent.scope, Operation::Release { ids: vec![id] }, cx);
    }
}
impl Render for ReferencePanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(scope) = self.model.scope.clone().filter(|s| self.model.active && !self.model.closed.contains(&s.epoch)) else { return div(); };
        let c = self.palette.colors(); let intent = self.model.intent();
        let busy = !self.model.pending.is_empty() || self.model.confirmation.is_some();
        let generation = self.model.generation;
        let mut panel = div().w_full().flex().flex_col().gap_2().text_size(px(12.)).text_color(rgb(c.text));
        if self.model.query.is_some() {
            let mut menu = div().id("reference-candidate-menu").flex().flex_col().gap_2().max_h(px(240.)).overflow_y_scroll()
                .child(div().text_color(rgb(c.muted)).child("点击文件添加文本快照 · Enter 仍发送"));
            for (index, entry) in self.model.entries.iter().enumerate() {
                let path = entry.path.clone(); let captured = intent.clone();
                menu = menu.child(theme::button(format!("reference-candidate-{index}"), format!("{} · {}", entry.label, entry.path), self.palette)
                    .disabled(busy || captured.is_none() || self.model.trigger_range.is_none())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(intent) = captured.clone() { this.choose(intent, generation, path.clone(), cx); }
                    })));
            }
            if busy { menu = menu.child(div().text_color(rgb(c.muted)).child("正在等待参考操作返回…")); }
            else if self.model.entries.is_empty() { menu = menu.child(div().text_color(rgb(c.muted)).child("暂无候选文件")); }
            if self.model.truncated { menu = menu.child(div().text_color(rgb(c.muted)).child("候选较多，请继续输入筛选")); }
            panel = panel.child(menu);
        }
        for (index, reference) in self.model.drafts[scope.draft].refs.iter().enumerate() {
            let id = reference.id.clone(); let captured = intent.clone();
            panel = panel.child(div().flex().items_center().gap_2().p_2().rounded(px(CARD_RADIUS)).bg(rgb(c.panel))
                .child(format!("文本 · {} · {} · {} B", reference.name, reference.path, reference.bytes))
                .child(theme::button(format!("reference-remove-{index}"), "移除", self.palette).disabled(busy || captured.is_none())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(intent) = captured.clone().filter(|i| this.model.intent().as_ref() == Some(i)) {
                            this.model.confirmation = Some((intent, id.clone())); cx.notify();
                        }
                    }))));
        }
        if let Some((captured, id)) = self.model.confirmation.clone() {
            panel = panel.child(div().flex().flex_col().gap_2()
                .child("移除文本快照？正文保留，请核对原文引用。")
                .child(theme::button("reference-confirm-remove", "确认移除", self.palette)
                    .on_click(cx.listener(move |this, _, _, cx| this.confirm_remove(captured.clone(), id.clone(), cx))))
                .child(theme::button("reference-cancel-remove", "取消", self.palette)
                    .on_click(cx.listener(|this, _, _, cx| { this.model.confirmation = None; cx.notify(); }))));
        }
        if let Some(error) = self.model.drafts[scope.draft].error { panel = panel.child(div().text_color(rgb(c.muted)).child(error)); }
        panel
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn target(cwd: &str) -> ConversationTarget { ConversationTarget::new_session(cwd.into()) }
    fn model() -> Model { let mut m = Model::default(); m.set_scope(target("/project"), 1, 1, true); m }
    fn list(m: &mut Model, ticket: u64) -> Pending {
        let (scope, operation) = m.list_request().unwrap();
        let p = Pending { scope, method: AgentMethod::ReferencesList, operation };
        m.pending.insert(ticket, p.clone()); p
    }
    fn response(ticket: u64, p: &Pending, result: Value) -> Response {
        Response { connection_epoch: p.scope.epoch, ticket, id: ticket, method: p.method, result: Ok(result) }
    }
    fn listed(p: &Pending, query: &str) -> Value {
        json!({"target":p.scope.target.wire(p.scope.selection),"query":query,"entries":[{"path":"src/a.rs","label":"a.rs"}],"truncated":false})
    }
    #[test]
    fn restore_preflight_is_read_only_and_rejects_bad_receipts_and_retired_intents() {
        let mut m = model(); let intent = m.intent().unwrap();
        let receipt = json!({"id":"reference-d80d353f-08d4-44f4-9c17-06f376b33c45","name":"a.rs","path":"src/a.rs","byteLength":12,"mimeType":"text/plain"});
        let valid = json!([receipt.clone()]);
        assert!(m.restorable(&valid, &intent).is_some());
        assert!(m.drafts[0].refs.is_empty()); assert_eq!(m.intent().as_ref(), Some(&intent));
        assert!(!m.restore(&json!([receipt.clone(), receipt.clone()]), &intent));
        let mut bad = receipt; bad["data"] = json!("forbidden bytes");
        assert!(!m.restore(&json!([bad]), &intent)); assert!(m.drafts[0].refs.is_empty());
        m.set_text_revision(1); assert!(!m.restore(&valid, &intent));
        let fresh = m.intent().unwrap(); assert!(m.restore(&valid, &fresh));
        assert_eq!(m.drafts[0].refs.len(), 1); assert!(!m.restore(&valid, &fresh));
    }
    #[test]
    fn trigger_is_tail_only_utf16_and_excludes_email() {
        assert!(trailing_trigger("mail@example.com").is_none());
        assert!(trailing_trigger("word＠file").is_none());
        assert!(trailing_trigger("@file trailing").is_none());
        assert_eq!(trailing_trigger("😀 ＠src/a").unwrap(), ReferenceTrigger { query: "src/a".into(), range: 3..9 });
        assert_eq!(trailing_trigger("@").unwrap().range, 0..1);
        assert!(trailing_trigger("@a\n").is_none());
    }
    #[test]
    fn latest_query_waits_for_actual_response_and_aba_is_retired() {
        let mut m = model(); m.set_query(Some("a".into())); let p = list(&mut m, 1);
        m.set_query(Some("b".into())); m.set_query(Some("a".into()));
        assert!(m.list_request().is_none());
        assert!(m.receive(&response(1, &p, listed(&p, "a"))).0);
        assert!(m.entries.is_empty());
        let latest = list(&mut m, 2);
        assert!(m.receive(&response(2, &latest, listed(&latest, "a"))).0);
        assert_eq!(m.entries.len(), 1); assert!(m.list_request().is_none());
    }
    #[test]
    fn owner_method_and_target_are_checked_and_errors_do_not_loop() {
        let mut m = model(); m.set_query(Some("a".into())); let p = list(&mut m, 1);
        let mut wrong = response(1, &p, listed(&p, "a")); wrong.connection_epoch = 2;
        assert!(!m.receive(&wrong).0); assert_eq!(m.pending.len(), 1);
        wrong.connection_epoch = 1; wrong.method = AgentMethod::ReferencesPrepare;
        assert!(!m.receive(&wrong).0); assert_eq!(m.pending.len(), 1);
        let mut bad = listed(&p, "a"); bad["target"]["cwd"] = json!("/other");
        assert!(m.receive(&response(1, &p, bad)).0);
        assert!(m.entries.is_empty()); assert!(m.list_request().is_none());
    }
    #[test]
    fn hidden_and_cwd_switch_keep_actual_pending_but_drop_candidates() {
        let mut m = model(); m.set_query(Some("a".into())); let p = list(&mut m, 1);
        m.set_scope(target("/other"), 1, 2, true); m.set_query(Some("b".into()));
        assert!(m.list_request().is_none()); m.receive(&response(1, &p, listed(&p, "a")));
        assert!(m.entries.is_empty()); let p = list(&mut m, 2);
        m.set_scope(target("/other"), 1, 2, false);
        assert_eq!(m.pending.len(), 1); m.receive(&response(2, &p, listed(&p, "b")));
        assert!(m.entries.is_empty()); assert!(m.list_request().is_none());
    }
    fn prepare(m: &mut Model) -> Pending {
        m.set_query(Some("src".into())); m.trigger_range = Some(0..4);
        let intent = m.intent().unwrap();
        let p = Pending { scope: intent.scope.clone(), method: AgentMethod::ReferencesPrepare,
            operation: Operation::Prepare { intent, generation: m.generation, path: "src/a.rs".into(), range: 0..4 } };
        m.pending.insert(7, p.clone()); p
    }
    fn prepared(p: &Pending) -> Value {
        json!({"target":p.scope.target.wire(p.scope.selection),"reference":{
            "id":"reference-12345678-1234-4123-8123-123456789abc","name":"a.rs","path":"src/a.rs","byteLength":0,"mimeType":"text/plain"}})
    }
    #[test]
    fn fresh_prepare_emits_captured_insert_and_late_edit_preserves_metadata_only() {
        let mut m = model(); let p = prepare(&mut m);
        let (_, insert) = m.receive(&response(7, &p, prepared(&p)));
        let insert = insert.unwrap(); assert_eq!(insert.token, "@\"src/a.rs\"");
        assert_eq!(insert.draft_revision, 0); assert_eq!(insert.replacement_trigger_range, 0..4);
        let mut m = model(); let p = prepare(&mut m); m.set_text_revision(1);
        assert!(m.receive(&response(7, &p, prepared(&p))).1.is_none());
        assert_eq!(m.drafts[0].refs.len(), 1);
    }
    #[test]
    fn late_prepare_retains_original_draft_and_adoption_does_not_emit_insert() {
        let mut m = model(); let p = prepare(&mut m);
        m.set_scope(target("/other"), 1, 2, true);
        assert!(m.receive(&response(7, &p, prepared(&p))).1.is_none());
        assert_eq!(m.drafts[0].refs.len(), 1); assert!(m.drafts[1].refs.is_empty());
        let mut m = model(); let p = prepare(&mut m);
        let actual = ConversationTarget { cwd: "/project".into(), session_path: Some("/sessions/a.jsonl".into()), session_id: Some("a".into()) };
        assert!(m.adopt(actual, 1, 2)); assert!(m.receive(&response(7, &p, prepared(&p))).1.is_none());
        assert_eq!(m.drafts[0].refs.len(), 1);
    }
    #[test]
    fn list_failure_keeps_enter_available_and_does_not_retry() {
        let mut m = model(); m.set_query(Some("a".into())); let p = list(&mut m, 1);
        assert!(!m.busy());
        let failed = Response { connection_epoch: 1, ticket: 1, id: 1,
            method: AgentMethod::ReferencesList, result: Err("query failed".into()) };
        assert!(m.receive(&failed).0); assert!(m.list_request().is_none());
        assert!(!m.receive(&response(1, &p, listed(&p, "a"))).0);
    }
    #[test]
    fn release_updates_exact_original_ids_without_any_insert() {
        let mut m = model(); let p = prepare(&mut m);
        m.receive(&response(7, &p, prepared(&p)));
        let id = m.drafts[0].refs[0].id.clone();
        let release = Pending { scope: m.scope.clone().unwrap(), method: AgentMethod::ReferencesRelease,
            operation: Operation::Release { ids: vec![id] } };
        m.pending.insert(8, release.clone()); assert!(m.busy());
        m.set_scope(target("/other"), 1, 2, true);
        let result = m.receive(&response(8, &release, json!({"target":release.scope.target.wire(release.scope.selection)})));
        assert!(result.0); assert!(result.1.is_none()); assert!(m.drafts[0].refs.is_empty());
    }
    #[test]
    fn closed_reference_metadata_preserves_saved_snapshot_and_retires_old_scope() {
        use pion_native_dev::draft_persistence::{Content, Persistence};
        let mut m = model(); let intent = m.intent().unwrap();
        let receipt = json!({"id":"reference-d80d353f-08d4-44f4-9c17-06f376b33c45","name":"a.rs","path":"src/a.rs","byteLength":12,"mimeType":"text/plain"});
        assert!(m.restore(&json!([receipt]), &intent));
        let live = m.intent().unwrap();
        let content = Content { revision: 8, text: "saved".into(), attachments: vec!["jpeg-id".into()], references: m.metadata_ids() };
        let mut p = Persistence::default(); p.loaded = true; p.saved = Some(content.clone());
        m.owner_closed(1);
        let after = Content { references: m.metadata_ids(), ..content.clone() };
        assert!(p.drained(&after)); assert!(m.intent().is_none());
        m.set_scope(target("/project"), 2, 2, true);
        assert!(m.metadata_ids().is_empty()); assert_ne!(m.intent().as_ref(), Some(&live));
        assert_eq!(m.drafts[0].refs.len(), 1);
    }
    #[test]
    fn private_ids_paths_and_owner_closed_are_strict() {
        assert!(valid_id("reference-12345678-1234-4123-8123-123456789abc"));
        assert!(!valid_id("attachment-12345678-1234-4123-8123-123456789abc"));
        assert!(!valid_id("reference-12345678-1234-1123-8123-123456789abc"));
        for path in ["/etc/passwd", "../a", "a/../b", "a\\b", "a/.git/config", "file:a"] { assert!(!relative_path(path)); }
        let mut m = model(); let p = prepare(&mut m); m.owner_closed(1);
        assert!(m.pending.is_empty()); assert!(m.intent().is_none());
        assert!(!m.receive(&response(7, &p, prepared(&p))).0); assert!(m.drafts[0].refs.is_empty());
    }
}
