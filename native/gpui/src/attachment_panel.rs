//! Text-only, session-owned attachment chips; original bytes stay in Node.
//! Parent subscribes to AttachmentRequest using its common transport allocator.
//! Parent must call set_draft_revision on every composer edit, capture intent()
//! BEFORE queue.edit, and pass that intent to restore. Send captures ids() and
//! calls commit_sent ONLY for a positively accepted send/queue receipt.
//! set_scope never infers allocation: call adopt_same_entity only after the
//! parent's verified null -> actual-path allocation fact for this cached entity.
use std::{cell::Cell, collections::{BTreeMap, BTreeSet}, path::Path, rc::Rc};
use gpui::{div, prelude::*, px, rgb, Context, Entity, EventEmitter, FocusHandle, PathPromptOptions, Subscription, Window};
use serde_json::{json, Value};
use crate::{agent_wire::{AgentMethod, Response}, conversation_state::ConversationTarget,
    project_image_picker::{self, ProjectImageAction, ProjectImagePicker},
    theme::{self, NativePalette, CARD_RADIUS}};

#[derive(Clone, Debug)]
pub struct AttachmentRequest { pub ticket: u64, pub method: AgentMethod, pub params: Value }
#[derive(Clone, Debug)]
pub struct AttachmentPreviewOpen { pub id: String, pub intent: AttachmentDraftIntent }
#[derive(Clone, Debug)]
pub struct AttachmentFocusReturn { pub intent: AttachmentDraftIntent }
#[derive(Clone, Debug, PartialEq, Eq)]
struct Scope { target: ConversationTarget, epoch: u64, selection: u64, draft: usize }
/// Opaque queue-edit/dialog intent: selection changes (including A-B-A), text
/// edits and attachment edits retire it. Visibility changes also retire it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AttachmentDraftIntent { scope: Scope, revision: u64, text_revision: u64 }
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Attachment { id: String, name: String, mime: String, width: u64, height: u64, bytes: u64 }
impl Attachment {
    pub(crate) fn parse(v: &Value) -> Option<Self> {
        let o = v.as_object()?;
        if o.len() != 6 { return None; }
        let id = v["id"].as_str()?;
        let name = v["name"].as_str()?;
        let mime = v["mimeType"].as_str()?;
        let width = v["width"].as_u64()?; let height = v["height"].as_u64()?;
        let bytes = v["byteLength"].as_u64()?;
        if !valid_id(id) || name.is_empty() || name.encode_utf16().count() > 4096
            || name.chars().any(char::is_control) || !matches!(mime, "image/png" | "image/jpeg")
            || width == 0 || height == 0 || width > 4096 || height > 4096
            || width * height > 16_000_000 || bytes == 0 || bytes > 8 * 1024 * 1024 { return None; }
        Some(Self { id: id.into(), name: name.into(), mime: mime.into(), width, height, bytes })
    }
}
fn valid_id(s: &str) -> bool {
    let Some(s) = s.strip_prefix("attachment-") else { return false; };
    let b = s.as_bytes();
    b.len() == 36 && b.iter().enumerate().all(|(i, c)| if [8,13,18,23].contains(&i) { *c == b'-' }
        else { c.is_ascii_digit() || (b'a'..=b'f').contains(c) })
        && b[14] == b'4' && matches!(b[19], b'8' | b'9' | b'a' | b'b')
}
fn selectable(path: &Path) -> bool {
    path.is_absolute() && path.to_str().is_some_and(|s| !s.chars().any(char::is_control) && s.encode_utf16().count() <= 4096)
        && path.extension().and_then(|s| s.to_str()).is_some_and(|s| matches!(s.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg"))
}
struct Draft { target: ConversationTarget, epoch: u64, attachments: Vec<Attachment>, error: Option<&'static str> }
#[derive(Clone)]
struct Pending { scope: Scope, method: AgentMethod, ids: Vec<String> }
#[derive(Default)]
struct Model {
    scope: Option<Scope>, active: bool, revision: u64, text_revision: u64,
    drafts: Vec<Draft>, pending: BTreeMap<u64, Pending>, closed: BTreeSet<u64>,
    dialog: Option<AttachmentDraftIntent>, confirmation: Option<(AttachmentDraftIntent, String)>,
}
impl Model {
    fn bump(&mut self) { self.revision = self.revision.saturating_add(1); self.confirmation = None; }
    fn intent(&self) -> Option<AttachmentDraftIntent> {
        let scope = self.scope.as_ref()?;
        if !self.active || self.closed.contains(&scope.epoch) || self.revision == u64::MAX { return None; }
        Some(AttachmentDraftIntent { scope: scope.clone(), revision: self.revision, text_revision: self.text_revision })
    }
    fn busy(&self, draft: usize) -> bool { self.pending.values().any(|p| p.scope.draft == draft) }
    fn draft_busy(&self) -> bool {
        self.scope.as_ref().is_some_and(|s| self.busy(s.draft)) || self.dialog.is_some() || self.confirmation.is_some()
    }
    fn set_scope(&mut self, target: ConversationTarget, epoch: u64, selection: u64, active: bool) {
        if !target.valid() || epoch == 0 || selection == 0 || selection > 9_007_199_254_740_991 {
            self.active = false; self.scope = None; self.bump(); return;
        }
        let draft = self.drafts.iter().position(|d| d.epoch == epoch && d.target == target).unwrap_or_else(|| {
            self.drafts.push(Draft { target: target.clone(), epoch, attachments: Vec::new(), error: None });
            self.drafts.len() - 1
        });
        let scope = Scope { target, epoch, selection, draft };
        if self.scope.as_ref() != Some(&scope) || self.active != active { self.bump(); }
        self.scope = Some(scope); self.active = active;
    }
    /// Journal/display projection only; an ID alone grants no operation intent.
    fn metadata_ids(&self) -> Vec<String> {
        self.scope.as_ref().map_or_else(Vec::new, |s| self.drafts[s.draft].attachments.iter().map(|a| a.id.clone()).collect())
    }
    fn reference_ids(&self, intent: &AttachmentDraftIntent) -> Option<Vec<String>> {
        if self.intent().as_ref() != Some(intent) || self.draft_busy() { return None; }
        Some(self.drafts[intent.scope.draft].attachments.iter().map(|a| a.id.clone()).collect())
    }
    fn finish_dialog(&mut self, intent: &AttachmentDraftIntent) -> bool {
        if self.dialog.as_ref() != Some(intent) { return false; }
        self.dialog = None;
        self.intent().as_ref() == Some(intent)
    }
    fn owner_closed(&mut self, epoch: u64) {
        self.closed.insert(epoch);
        self.pending.retain(|_, p| p.scope.epoch != epoch);
        // Metadata remains part of the saved draft. Closed retires authority,
        // never the content used by the journal's exact snapshot comparison.
        self.bump();
    }
    fn adopt(&mut self, target: ConversationTarget, epoch: u64, selection: u64) -> bool {
        let Some(old) = self.scope.clone() else { return false; };
        if old.epoch != epoch || old.target.cwd != target.cwd || old.target.session_path.is_some()
            || old.target.session_id.is_some() || target.history_target().is_none()
            || selection == 0 || selection > 9_007_199_254_740_991
            || self.closed.contains(&epoch)
            || self.drafts.iter().enumerate().any(|(i, d)| i != old.draft && d.epoch == epoch && d.target == target) { return false; }
        self.drafts[old.draft].target = target.clone();
        self.scope = Some(Scope { target, selection, ..old }); self.bump(); true
    }
    fn receive(&mut self, response: &Response) -> bool {
        let Some(p) = self.pending.get(&response.ticket) else { return false; };
        if p.scope.epoch != response.connection_epoch || p.method != response.method { return false; }
        let p = self.pending.remove(&response.ticket).unwrap();
        // RPC drain is independent of the visible selection. A receipt always
        // mutates its original draft slot, including after verified allocation.
        let draft = &mut self.drafts[p.scope.draft];
        match &response.result {
            Ok(v) if v["target"] == p.scope.target.wire(p.scope.selection) => {
                if p.method == AgentMethod::AttachmentsPrepare {
                    match Attachment::parse(&v["attachment"]) {
                        Some(a) if draft.attachments.len() < 32 && !draft.attachments.iter().any(|old| old.id == a.id) => {
                            draft.attachments.push(a); draft.error = None;
                        },
                        _ => draft.error = Some("附件回执无效；请核对连接状态。"),
                    }
                } else {
                    draft.attachments.retain(|a| !p.ids.contains(&a.id)); draft.error = None;
                }
            },
            _ => draft.error = Some("附件操作失败；原附件与正文保留，请手动重试。"),
        }
        if self.scope.as_ref().is_some_and(|s| s.draft == p.scope.draft) { self.bump(); }
        true
    }
    fn can_restore(&self, receipts: &Value, intent: &AttachmentDraftIntent) -> bool {
        self.restorable(receipts, intent).is_some()
    }
    fn restorable(&self, receipts: &Value, intent: &AttachmentDraftIntent) -> Option<Vec<Attachment>> {
        if self.intent().as_ref() != Some(intent) || self.dialog.is_some() || self.confirmation.is_some() || self.busy(intent.scope.draft)
            || !self.drafts[intent.scope.draft].attachments.is_empty() { return None; }
        let values = receipts.as_array().filter(|a| a.len() <= 32)?;
        let attachments = values.iter().map(Attachment::parse).collect::<Option<Vec<_>>>()?;
        let unique: BTreeSet<_> = attachments.iter().map(|a| &a.id).collect();
        (unique.len() == attachments.len()).then_some(attachments)
    }
    fn restore(&mut self, receipts: &Value, intent: &AttachmentDraftIntent) -> bool {
        let Some(attachments) = self.restorable(receipts, intent) else { return false; };
        self.drafts[intent.scope.draft].attachments = attachments;
        self.drafts[intent.scope.draft].error = None; self.bump(); true
    }
    fn commit_sent(&mut self, ids: &[String]) {
        // Exact captured IDs only: a late send success never clears newer picks.
        for d in &mut self.drafts { d.attachments.retain(|a| !ids.contains(&a.id)); }
        self.bump();
    }
}

struct ProjectList { intent: AttachmentDraftIntent, generation: u64, query: String }
impl ProjectList {
    fn owns(&self, response: &Response) -> bool {
        response.method == AgentMethod::ReferencesList && response.connection_epoch == self.intent.scope.epoch
    }
    fn current(&self, model: &Model, project: Option<&AttachmentDraftIntent>, generation: u64) -> bool {
        project == Some(&self.intent) && model.intent().as_ref() == Some(&self.intent) && generation == self.generation
    }
}
pub struct AttachmentPanel {
    model: Model, tickets: Rc<Cell<u64>>, palette: NativePalette, composer_focus: Option<FocusHandle>,
    project_picker: Entity<ProjectImagePicker>, _project_subscription: Subscription,
    project: Option<AttachmentDraftIntent>, project_generation: u64,
    project_pending: BTreeMap<u64, ProjectList>, project_entries: Vec<String>,
}
impl EventEmitter<AttachmentRequest> for AttachmentPanel {}
impl EventEmitter<AttachmentPreviewOpen> for AttachmentPanel {}
impl EventEmitter<AttachmentFocusReturn> for AttachmentPanel {}
impl AttachmentPanel {
    pub fn new(tickets: Rc<Cell<u64>>, composer_focus: Option<FocusHandle>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let project_picker = cx.new(|cx| ProjectImagePicker::new(window, cx));
        let subscription = cx.subscribe_in(&project_picker, window, |this, _, event, _, cx| {
            let Some(intent) = this.project.clone().filter(|i| this.model.intent().as_ref() == Some(i)) else { return; };
            match event {
                ProjectImageAction::Search(query) => this.project_search(query.clone(), cx),
                ProjectImageAction::Choose { generation, path } => {
                    if *generation != this.project_generation || !this.project_pending.is_empty()
                        || !this.project_entries.contains(path) || this.model.draft_busy() { return; }
                    let Some(path) = project_image_picker::absolute_candidate(&intent.scope.target.cwd, path) else { return; };
                    this.close_project(cx);
                    this.dispatch(intent.scope, AgentMethod::AttachmentsPrepare, Vec::new(), Some(path), cx);
                },
                ProjectImageAction::Close => { this.close_project(cx); cx.emit(AttachmentFocusReturn { intent }); },
            }
        });
        Self { model: Model::default(), tickets, palette: NativePalette::default(), composer_focus,
            project_picker, _project_subscription: subscription, project: None, project_generation: 0,
            project_pending: BTreeMap::new(), project_entries: Vec::new() }
    }
    fn close_project(&mut self, cx: &mut Context<Self>) {
        self.project = None; self.project_entries.clear();
        self.project_picker.update(cx, |picker, cx| picker.close(cx)); cx.notify();
    }
    fn retire_project(&mut self, cx: &mut Context<Self>) {
        if self.project.as_ref().is_some_and(|i| self.model.intent().as_ref() != Some(i)) { self.close_project(cx); }
    }
    fn open_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(intent) = self.model.intent() else { return; };
        if self.busy() || self.model.drafts[intent.scope.draft].attachments.len() >= 32 { return; }
        self.project = Some(intent);
        let query = self.project_picker.update(cx, |picker, cx| picker.open(window, cx));
        self.project_search(query, cx);
    }
    fn project_search(&mut self, query: String, cx: &mut Context<Self>) {
        let Some(intent) = self.project.clone().filter(|i| self.model.intent().as_ref() == Some(i)) else { return; };
        if !self.project_pending.is_empty() || self.model.draft_busy() || !project_image_picker::valid_query(&query) { return; }
        let Some(generation) = self.project_generation.checked_add(1) else { return; };
        let Some(ticket) = self.tickets.get().checked_add(1).filter(|t| *t <= 9_007_199_254_740_991) else { return; };
        self.project_generation = generation; self.project_entries.clear(); self.tickets.set(ticket);
        let params = json!({"target":intent.scope.target.wire(intent.scope.selection),"query":query,"limit":40});
        self.project_pending.insert(ticket, ProjectList { intent, generation, query });
        self.project_picker.update(cx, |picker, cx| picker.loading(generation, cx));
        cx.emit(AttachmentRequest { ticket, method: AgentMethod::ReferencesList, params }); cx.notify();
    }
    pub fn set_scope(&mut self, target: ConversationTarget, epoch: u64, selection: u64, active: bool, cx: &mut Context<Self>) {
        self.model.set_scope(target, epoch, selection, active); self.retire_project(cx); cx.notify();
    }
    /// Caller supplies the parent's verified allocation fact for THIS Entity.
    /// Keeps original pending receipts attached to their original draft slot;
    /// all dialog/queue-edit intents retire. Cross-session adoption is rejected.
    pub fn adopt_same_entity(&mut self, target: ConversationTarget, epoch: u64, selection: u64, cx: &mut Context<Self>) -> bool {
        let adopted = self.model.adopt(target, epoch, selection); if adopted { self.retire_project(cx); cx.notify(); } adopted
    }
    pub fn set_palette(&mut self, palette: NativePalette, cx: &mut Context<Self>) {
        self.palette = palette; self.project_picker.update(cx, |picker, cx| picker.set_palette(palette, cx)); cx.notify();
    }
    /// Call synchronously on every actual composer edit; no text is copied here.
    pub fn set_draft_revision(&mut self, revision: u64, cx: &mut Context<Self>) {
        if self.model.text_revision != revision { self.model.text_revision = revision; self.model.bump(); self.retire_project(cx); cx.notify(); }
    }
    pub fn intent(&self) -> Option<AttachmentDraftIntent> { self.model.intent() }
    /// Exact live draft receipt; text edits, membership edits, visibility and
    /// A-B-A selection changes retire it. Text chips never enter this order.
    pub fn reference_ids(&self, intent: &AttachmentDraftIntent) -> Option<Vec<String>> {
        if self.busy() { return None; } self.model.reference_ids(intent)
    }
    pub fn ids(&self) -> Vec<String> { self.model.metadata_ids() }
    /// Parent gates Send/queue edit while this draft's real file dialog or RPC
    /// remains pending. Hiding never pretends that an operation has completed.
    pub fn busy(&self) -> bool {
        self.model.draft_busy() || self.project.is_some() || !self.project_pending.is_empty()
    }
    /// Queue edit returns receipt metadata only, in the original image order.
    /// Parent additionally verifies its captured empty composer text receipt.
    pub fn can_restore(&self, receipts: &Value, intent: &AttachmentDraftIntent) -> bool {
        !self.busy() && self.model.can_restore(receipts, intent)
    }
    pub fn restore(&mut self, receipts: &Value, intent: &AttachmentDraftIntent, cx: &mut Context<Self>) -> bool {
        if self.busy() { return false; }
        let restored = self.model.restore(receipts, intent); if restored { cx.notify(); } restored
    }
    pub fn commit_sent(&mut self, captured_ids: &[String], cx: &mut Context<Self>) {
        self.model.commit_sent(captured_ids); self.retire_project(cx); cx.notify();
    }
    pub fn receive(&mut self, response: &Response, cx: &mut Context<Self>) {
        if let Some(p) = self.project_pending.get(&response.ticket) {
            if !p.owns(response) { return; }
            let p = self.project_pending.remove(&response.ticket).unwrap();
            if p.current(&self.model, self.project.as_ref(), self.project_generation) {
                let result = response.result.as_ref().ok()
                    .filter(|v| v["target"] == p.intent.scope.target.wire(p.intent.scope.selection))
                    .and_then(|v| project_image_picker::parse_entries(v, &p.query));
                self.project_entries = result.as_ref().map_or_else(Vec::new, |(entries, _)| entries.iter().map(|e| e.path.clone()).collect());
                self.project_picker.update(cx, |picker, cx| picker.finish(p.generation, &p.query, result, cx));
            }
            cx.notify(); return;
        }
        if self.model.receive(response) { self.retire_project(cx); cx.notify(); }
    }
    /// Positive receipt: transport invocation never occurred. A timeout is kept
    /// pending and must never enter this path.
    pub fn rejected(&mut self, ticket: u64, cx: &mut Context<Self>) {
        if let Some(p) = self.project_pending.get(&ticket) {
            self.receive(&Response { connection_epoch: p.intent.scope.epoch, ticket, id: ticket,
                method: AgentMethod::ReferencesList, result: Err("transport admission rejected".into()) }, cx); return;
        }
        let Some(p) = self.model.pending.get(&ticket).cloned() else { return; };
        self.receive(&Response { connection_epoch: p.scope.epoch, ticket, id: ticket, method: p.method,
            result: Err("transport admission rejected".into()) }, cx);
    }
    /// Only the actual connection owner's positive Closed receipt clears RPCs.
    /// The OS dialog still owns its pending slot until its real future resolves.
    pub fn owner_closed(&mut self, epoch: u64, cx: &mut Context<Self>) {
        self.model.owner_closed(epoch); self.project_pending.retain(|_, p| p.intent.scope.epoch != epoch);
        self.retire_project(cx); cx.notify();
    }
    fn dispatch(&mut self, scope: Scope, method: AgentMethod, ids: Vec<String>, path: Option<String>, cx: &mut Context<Self>) {
        if self.model.intent().as_ref().is_none_or(|intent| intent.scope != scope)
            || self.model.busy(scope.draft) { return; }
        let Some(ticket) = self.tickets.get().checked_add(1).filter(|t| *t <= 9_007_199_254_740_991) else { return; };
        if self.model.pending.contains_key(&ticket) { return; }
        let params = if method == AgentMethod::AttachmentsPrepare { json!({"target":scope.target.wire(scope.selection),"path":path}) }
            else { json!({"target":scope.target.wire(scope.selection),"ids":ids}) };
        self.tickets.set(ticket);
        self.model.pending.insert(ticket, Pending { scope, method, ids });
        cx.emit(AttachmentRequest { ticket, method, params }); cx.notify();
    }
    fn choose(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(intent) = self.model.intent() else { return; };
        if self.busy() || self.model.drafts[intent.scope.draft].attachments.len() >= 32 { return; }
        // gpui-pre 0.3.10 PathPromptOptions has no extension filter. The dialog
        // describes PNG/JPEG; returned paths are checked before Node dispatch.
        // Node independently validates extension, bytes and exact owner scope.
        let picker = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false,
            multiple: false, prompt: Some("选择 PNG / JPEG 附件".into()) });
        self.model.dialog = Some(intent.clone()); cx.notify();
        let composer_focus = self.composer_focus.clone();
        cx.spawn_in(window, async move |weak, cx| {
            let result = picker.await;
            let retired = intent.clone();
            let updated = cx.update(|window, app| weak.update(app, |this, cx| {
                if !this.model.finish_dialog(&intent) { cx.notify(); return; }
                // Only this actual dialog completion may restore its original input.
                // Late Node receipts, hidden panes and retired intents never move focus.
                if let Some(focus) = &composer_focus { focus.focus(window, cx); }
                match result {
                    Ok(Ok(Some(paths))) if paths.len() == 1 && selectable(&paths[0]) => {
                        this.dispatch(intent.scope, AgentMethod::AttachmentsPrepare, Vec::new(), paths[0].to_str().map(str::to_owned), cx);
                    },
                    Ok(Ok(None)) => {}, // Cancellation preserves attachments and text.
                    _ => this.model.drafts[intent.scope.draft].error = Some("请选择一个本地 PNG / JPEG 文件；原附件与正文保留。"),
                }
                cx.notify();
            }));
            if updated.is_err() {
                // The original window is gone: drain only the actual dialog slot.
                let _ = weak.update(cx, |this, cx| { this.model.finish_dialog(&retired); cx.notify(); });
            }
        }).detach();
    }
    fn confirm_remove(&mut self, intent: &AttachmentDraftIntent, id: &str, cx: &mut Context<Self>) {
        if self.model.intent().as_ref() != Some(intent) || self.model.busy(intent.scope.draft) || self.model.dialog.is_some()
            || self.model.confirmation.as_ref() != Some(&(intent.clone(), id.to_owned()))
            || !self.model.drafts[intent.scope.draft].attachments.iter().any(|a| a.id == id) { return; }
        self.model.confirmation = None;
        self.dispatch(intent.scope.clone(), AgentMethod::AttachmentsRelease, vec![id.into()], None, cx);
    }
}
impl Render for AttachmentPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.palette.colors();
        let Some(scope) = self.model.scope.clone().filter(|_| self.model.active) else { return div(); };
        let intent = self.model.intent(); let busy = self.busy();
        let mut panel = div().w_full().flex().flex_col().gap_2().text_size(px(12.)).text_color(rgb(c.text))
            .child(div().flex().gap_2()
                .child(theme::button("pick-attachment", "系统选择器…", self.palette).disabled(busy || intent.is_none())
                    .on_click(cx.listener(|this, _, window, cx| this.choose(window, cx))))
                .child(theme::button("pick-project-attachment", "项目内附件…", self.palette).disabled(busy || intent.is_none())
                    .on_click(cx.listener(|this, _, window, cx| this.open_project(window, cx)))))
            .child(self.project_picker.clone())
            .child(div().text_color(rgb(c.muted)).child("PNG / JPEG · 原文件含 metadata，可能含位置等信息；仅发送后交给模型。双击预览图像可插入编号引用。"));
        for (index, a) in self.model.drafts[scope.draft].attachments.iter().enumerate() {
            let id = a.id.clone(); let captured = intent.clone();
            let preview_id = a.id.clone(); let preview_intent = intent.clone();
            panel = panel.child(div().flex().items_center().gap_2().p_2().rounded(px(CARD_RADIUS)).bg(rgb(c.panel))
                .child(format!("图像 {} · {} · {}×{} · {} B", index + 1, a.name, a.width, a.height, a.bytes))
                .child(theme::button(format!("preview-{}", a.id), "预览", self.palette).disabled(busy || intent.is_none())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if preview_intent.is_some() && this.model.intent() == preview_intent && !this.busy()
                            && this.ids().contains(&preview_id) {
                            if let Some(intent) = preview_intent.clone() { cx.emit(AttachmentPreviewOpen { id: preview_id.clone(), intent }); }
                        }
                    })))
                .child(theme::button(format!("remove-{}", a.id), "移除…", self.palette).disabled(busy || intent.is_none())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(intent) = &captured { if this.model.intent().as_ref() == Some(intent) && !this.busy() {
                            this.model.confirmation = Some((intent.clone(), id.clone())); cx.notify();
                        } }
                    }))));
        }
        if let Some((receipt, id)) = self.model.confirmation.clone().filter(|(i, _)| Some(i) == intent.as_ref()) {
            panel = panel.child(div().flex().flex_col().gap_2()
                .child("移除此附件？正文保持原样，请核对原文中的图像编号。")
                .child(theme::button("confirm-remove-attachment", "确认移除", self.palette).disabled(self.model.busy(scope.draft) || self.model.dialog.is_some())
                    .on_click(cx.listener(move |this, _, _, cx| this.confirm_remove(&receipt, &id, cx))))
                .child(theme::button("cancel-remove-attachment", "取消", self.palette)
                    .on_click(cx.listener(|this, _, _, cx| { this.model.confirmation = None; cx.notify(); }))));
        }
        if busy { panel = panel.child("附件操作进行中…"); }
        if let Some(error) = self.model.drafts[scope.draft].error { panel = panel.child(div().text_color(rgb(c.warm)).child(error)); }
        panel
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn target(name: &str) -> ConversationTarget { ConversationTarget { cwd: "/project".into(), session_path: Some(format!("/sessions/{name}")), session_id: Some(name.into()) } }
    fn attachment(n: u8) -> Value { json!({"id":format!("attachment-00000000-0000-4000-8000-{n:012x}"),"name":"same.png","mimeType":"image/png","width":2,"height":3,"byteLength":100}) }
    fn model() -> Model { let mut m = Model::default(); m.set_scope(target("A"), 1, 1, true); m }
    fn pending(m: &mut Model, ticket: u64, method: AgentMethod, ids: Vec<String>) -> Response {
        let scope = m.scope.clone().unwrap();
        m.pending.insert(ticket, Pending { scope: scope.clone(), method, ids });
        Response { connection_epoch: 1, ticket, id: ticket, method, result: Ok(json!({"target":scope.target.wire(scope.selection),"attachment":attachment(1)})) }
    }
    #[test]
    fn late_prepare_stays_with_original_draft_and_wrong_owner_keeps_slot() {
        let mut m = model(); let response = pending(&mut m, 1, AgentMethod::AttachmentsPrepare, vec![]);
        m.set_scope(target("B"), 1, 2, true);
        let mut wrong = response.clone(); wrong.connection_epoch = 2;
        assert!(!m.receive(&wrong)); assert_eq!(m.pending.len(), 1);
        assert!(m.receive(&response)); assert!(m.pending.is_empty());
        assert!(m.drafts[1].attachments.is_empty()); assert_eq!(m.drafts[0].attachments.len(), 1);
    }
    #[test]
    fn selection_visibility_text_and_attachment_changes_retire_intent() {
        let mut m = model(); let old = m.intent().unwrap();
        m.set_scope(target("B"), 1, 2, true); m.set_scope(target("A"), 1, 1, true);
        assert!(!m.restore(&json!([attachment(1)]), &old));
        let old = m.intent().unwrap(); m.set_scope(target("A"), 1, 1, false); m.set_scope(target("A"), 1, 1, true);
        assert_ne!(m.intent().as_ref(), Some(&old));
        let old = m.intent().unwrap(); m.text_revision += 1;
        assert!(!m.restore(&json!([attachment(1)]), &old));
        let intent = m.intent().unwrap(); assert!(m.restore(&json!([attachment(1),attachment(2)]), &intent));
        assert!(!m.restore(&json!([attachment(3)]), &intent));
    }
    #[test]
    fn removal_and_send_commit_preserve_order_and_new_ids() {
        let mut m = model(); let intent = m.intent().unwrap();
        assert!(m.restore(&json!([attachment(1),attachment(2),attachment(3)]), &intent));
        let id = attachment(2)["id"].as_str().unwrap().to_owned();
        let response = pending(&mut m, 1, AgentMethod::AttachmentsRelease, vec![id]);
        assert_eq!(m.drafts[0].attachments.len(), 3); assert!(m.receive(&response));
        assert_eq!(m.drafts[0].attachments.iter().map(|a| a.id.clone()).collect::<Vec<_>>(), vec![attachment(1)["id"].as_str().unwrap(),attachment(3)["id"].as_str().unwrap()]);
        m.commit_sent(&[attachment(1)["id"].as_str().unwrap().into()]);
        assert_eq!(m.drafts[0].attachments[0].id, attachment(3)["id"].as_str().unwrap());
    }
    #[test]
    fn allocation_requires_explicit_same_entity_adoption() {
        let mut m = Model::default(); m.set_scope(ConversationTarget::new_session("/project".into()), 1, 1, true);
        let response = pending(&mut m, 1, AgentMethod::AttachmentsPrepare, vec![]);
        let old = m.intent().unwrap();
        assert!(m.adopt(target("allocated"), 1, 2)); assert_ne!(m.intent().as_ref(), Some(&old));
        assert!(m.receive(&response)); assert_eq!(m.drafts[0].attachments.len(), 1);
        assert!(!m.adopt(target("other"), 1, 3));
    }
    #[test]
    fn canceled_or_retired_dialog_preserves_draft_and_owner_close_drains_real_pending() {
        let mut m = model(); let intent = m.intent().unwrap();
        assert!(m.restore(&json!([attachment(2)]), &intent));
        let intent = m.intent().unwrap(); m.dialog = Some(intent.clone());
        assert!(m.finish_dialog(&intent)); // Cancel: no prepare, no mutation.
        assert_eq!(m.drafts[0].attachments.len(), 1); assert!(m.pending.is_empty());
        let intent = m.intent().unwrap(); m.dialog = Some(intent.clone());
        m.set_scope(target("B"), 1, 2, true);
        assert!(m.dialog.is_some()); assert!(!m.finish_dialog(&intent));
        assert_eq!(m.drafts[0].attachments.len(), 1);
        let _response = pending(&mut m, 1, AgentMethod::AttachmentsPrepare, vec![]);
        m.owner_closed(2); assert_eq!(m.pending.len(), 1);
        m.owner_closed(1); assert!(m.pending.is_empty()); assert!(m.intent().is_none());
    }
    #[test]
    fn wrong_target_or_failed_release_drains_without_removing_original_ids() {
        let mut m = model(); let intent = m.intent().unwrap();
        assert!(m.restore(&json!([attachment(1)]), &intent));
        let id = m.drafts[0].attachments[0].id.clone();
        let mut response = pending(&mut m, 1, AgentMethod::AttachmentsRelease, vec![id.clone()]);
        response.result = Ok(json!({"target":target("B").wire(1)}));
        assert!(m.receive(&response)); assert_eq!(m.drafts[0].attachments[0].id, id);
        let mut response = pending(&mut m, 2, AgentMethod::AttachmentsRelease, vec![id.clone()]);
        response.result = Err("rejected".into());
        assert!(m.receive(&response)); assert_eq!(m.drafts[0].attachments[0].id, id);
    }
    #[test]
    fn removal_confirmation_blocks_parent_admission_and_restore() {
        let mut m = model(); let intent = m.intent().unwrap();
        m.confirmation = Some((intent.clone(), "id".into()));
        assert!(m.draft_busy()); assert!(!m.restore(&json!([]), &intent));
        m.confirmation = None; assert!(!m.draft_busy());
    }
    #[test]
    fn numbered_reference_requires_original_live_ordered_draft_receipt() {
        let mut m = model(); let initial = m.intent().unwrap();
        assert!(m.restore(&json!([attachment(2), attachment(1)]), &initial));
        let receipt = m.intent().unwrap();
        assert_eq!(m.reference_ids(&receipt).unwrap(), vec![attachment(2)["id"].as_str().unwrap(), attachment(1)["id"].as_str().unwrap()]);
        m.confirmation = Some((receipt.clone(), attachment(2)["id"].as_str().unwrap().into()));
        assert!(m.reference_ids(&receipt).is_none()); m.confirmation = None;
        m.drafts[0].attachments.swap(0, 1); m.bump();
        assert!(m.reference_ids(&receipt).is_none());
        let receipt = m.intent().unwrap();
        m.set_scope(target("B"), 1, 2, true); m.set_scope(target("A"), 1, 1, true);
        assert!(m.reference_ids(&receipt).is_none());
        let receipt = m.intent().unwrap(); m.text_revision += 1;
        assert!(m.reference_ids(&receipt).is_none());
        let receipt = m.intent().unwrap(); m.owner_closed(1);
        assert!(m.reference_ids(&receipt).is_none());
    }
    #[test]
    fn project_list_intent_retires_on_selection_visibility_text_and_owner_without_replacing_draft() {
        let mut m = model(); let intent = m.intent().unwrap();
        let p = ProjectList { intent: intent.clone(), generation: 3, query: "a.png".into() };
        assert!(p.current(&m, Some(&intent), 3));
        assert!(!p.current(&m, Some(&intent), 4)); assert!(!p.current(&m, None, 3));
        let response = Response { connection_epoch: 1, ticket: 44, id: 44, method: AgentMethod::ReferencesList, result: Err("failed".into()) };
        assert!(p.owns(&response));
        let mut wrong = response.clone(); wrong.method = AgentMethod::AttachmentsPrepare; assert!(!p.owns(&wrong));
        wrong = response.clone(); wrong.connection_epoch = 2; assert!(!p.owns(&wrong));
        m.set_scope(target("B"), 1, 2, true); m.set_scope(target("A"), 1, 1, true);
        assert!(!p.current(&m, Some(&intent), 3)); assert!(m.drafts[0].attachments.is_empty());
        let intent = m.intent().unwrap(); let p = ProjectList { intent: intent.clone(), generation: 4, query: String::new() };
        m.text_revision += 1; assert!(!p.current(&m, Some(&intent), 4));
        let intent = m.intent().unwrap(); let p = ProjectList { intent: intent.clone(), generation: 5, query: String::new() };
        m.set_scope(target("A"), 1, 1, false); assert!(!p.current(&m, Some(&intent), 5));
        assert!(p.owns(&response)); // Hidden/retired UI still drains its real list response.
        m.owner_closed(1); assert!(!p.current(&m, Some(&intent), 5));
    }
    #[test]
    fn closed_jpeg_metadata_keeps_saved_content_without_reviving_authority() {
        use pion_native_dev::draft_persistence::{Content, Persistence};
        let mut m = model(); let intent = m.intent().unwrap();
        let mut jpeg = attachment(1); jpeg["mimeType"] = json!("image/jpeg"); jpeg["name"] = json!("draft.jpg");
        assert!(m.restore(&json!([jpeg]), &intent));
        let live = m.intent().unwrap();
        let content = Content { revision: 7, text: "saved".into(), attachments: m.metadata_ids(), references: vec!["reference-id".into()] };
        let mut persistence = Persistence::default(); persistence.loaded = true; persistence.saved = Some(content.clone());
        let response = pending(&mut m, 9, AgentMethod::AttachmentsRelease, content.attachments.clone());
        m.owner_closed(2); assert_eq!(m.pending.len(), 1);
        m.owner_closed(1);
        assert!(m.pending.is_empty()); assert!(!m.receive(&response));
        let after = Content { attachments: m.metadata_ids(), ..content.clone() };
        assert!(persistence.drained(&after));
        assert!(m.intent().is_none()); assert!(m.reference_ids(&live).is_none());
        m.set_scope(target("A"), 1, 1, true); assert!(m.intent().is_none());
        m.set_scope(target("A"), 2, 2, true);
        assert!(m.metadata_ids().is_empty()); assert!(m.reference_ids(&live).is_none());
        assert_eq!(m.drafts[0].attachments.len(), 1); // Display-only old epoch, never moved.
    }
    #[test]
    fn invalid_restore_is_atomic_and_paths_are_checked_without_reading() {
        let mut m = model(); let intent = m.intent().unwrap();
        assert!(m.can_restore(&json!([attachment(1)]), &intent));
        assert_eq!(m.intent().as_ref(), Some(&intent)); assert!(m.drafts[0].attachments.is_empty());
        assert!(!m.can_restore(&json!([attachment(1),attachment(1)]), &intent));
        assert!(!m.restore(&json!([attachment(1),attachment(1)]), &intent));
        let mut bad = attachment(2); bad["data"] = json!("original bytes are forbidden");
        assert!(!m.restore(&json!([attachment(1),bad]), &intent)); assert!(m.drafts[0].attachments.is_empty());
        assert!(selectable(Path::new("/pictures/image.JPEG"))); assert!(!selectable(Path::new("image.png")));
        assert!(!selectable(Path::new("/pictures/image.svg")));
    }
}
