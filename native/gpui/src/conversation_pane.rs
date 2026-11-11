//! Ordinary-workspace conversation entity. Parent owns the unique transport,
//! actual request slots and shutdown drain. This entity emits intentions only.
use std::{cell::Cell, collections::BTreeMap, rc::Rc};
use gpui::{div, prelude::*, px, rgb, Context, Entity, EntityInputHandler, EventEmitter,
    AnyElement, Focusable, KeyBinding, Subscription, Window};
use gpui_base::input::{InputBase, InputEvent, Textarea, TextareaState};
use serde_json::{json, Value};
use pion_native_dev::draft_persistence::{Content as PersistedContent, DraftKey, Flight as DraftFlight, Persistence, CloseFreeze};
use crate::{agent_wire::{AgentMethod, Response},
    attachment_panel::{AttachmentPanel, AttachmentRequest, AttachmentDraftIntent, AttachmentPreviewOpen, AttachmentFocusReturn},
    reference_panel::{ReferencePanel, ReferenceRequest, ReferenceInsert, ReferenceDraftIntent, trailing_trigger},
    image_preview::{ImagePreview, PreviewRequest, PreviewReference},
    generated_image_panel::{GeneratedImagePanel, GeneratedRequest, GeneratedReference},
    image_reference::{ImageReferenceGuard, insertion as image_reference_insertion},
    queue_panel::{QueuePanel, QueueRequest, QueueEditReady, QueueEditAdmission, QueueSource},
    conversation_state::{Admission, AllocationFact, ConversationMode, ConversationTarget, DraftReceipt, SendReceipt, SendOutcome},
    history_browser::HistoryTarget,
    interaction_panel::{InteractionPanel, InteractionRequest, InteractionKind, InteractionSnapshotReceipt},
    theme::{self, NativePalette, CARD_RADIUS}};

// Bind at the Textarea's Input context depth, after gpui_base::init. Bound
// actions run before even capture_key_down (GPUI window.rs dispatch_key_event).
// The dedicated ancestor scopes this binding to this composer, never buttons.
gpui::actions!(conversation_composer, [QueueDraft]);
const COMPOSER_CONTEXT: &str = "PionConversationComposer";
const QUEUE_CONTEXT: &str = "PionConversationComposer > Input";
pub fn init(cx: &mut gpui::App) {
    cx.bind_keys([KeyBinding::new("tab", QueueDraft, Some(QUEUE_CONTEXT))]);
}
fn readonly_request_admitted(readonly: bool, method: AgentMethod) -> bool {
    !readonly || matches!(method, AgentMethod::ConversationSelect | AgentMethod::State | AgentMethod::TrustGet | AgentMethod::PolicyGet
        | AgentMethod::Permissions | AgentMethod::Questions)
}
fn queue_tab_admitted(active: bool, focused: bool, composing: bool, text: &str, resources: bool) -> bool {
    active && focused && !composing && (!text.trim().is_empty() || resources)
}
fn composer_trigger(text: &str, selection: Option<std::ops::Range<usize>>, composing: bool) -> Option<crate::reference_panel::ReferenceTrigger> {
    let tail = text.encode_utf16().count();
    if composing || selection != Some(tail..tail) { return None; }
    trailing_trigger(text)
}

#[derive(Clone, Debug)]
pub struct ConversationRequest { pub ticket: u64, pub method: AgentMethod, pub params: Value, explicit_send: bool }
impl ConversationRequest {
    pub fn explicit_copy(&self) -> bool {
        self.explicit_send && self.method == AgentMethod::ConversationSend && self.params["kind"] == "send"
            && self.params["message"].as_str().is_some_and(|s| s.trim() == "/copy")
    }
}
#[derive(Clone, Debug)]
pub enum ConversationUpdate { Snapshot(Value), AllocatedTarget(HistoryTarget) }
struct Pending { method: AgentMethod, epoch: u64, selection: u64, retired: bool,
    snapshot: Option<InteractionSnapshotReceipt>, send: Option<SendReceipt>, queue_source: Option<QueueSource> }
#[derive(Clone)]
struct PanelPending { method: AgentMethod, epoch: u64, selection: u64, params: Value, recovery_of: Option<u64> }
impl PanelPending {
    fn matches_recovery(&self, epoch: u64, params: &Value) -> bool {
        self.method == AgentMethod::QueueEdit && self.epoch == epoch
            && self.params["target"]["cwd"] == params["target"]["cwd"]
            && self.params["target"]["sessionPath"] == params["target"]["sessionPath"]
            && self.params["target"]["sessionId"] == params["target"]["sessionId"]
            && self.params["queue"] == params["queue"]
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmptyDraftReceipt { pub revision: u64, pub epoch: u64, pub selection: u64, pub target: ConversationTarget }
struct QueueEditCapture { draft: DraftReceipt, attachments: AttachmentDraftIntent, references: ReferenceDraftIntent, epoch: u64, selection: u64, token: u64 }
struct GeneratedReferenceCapture {
    id: String, draft: DraftReceipt, cursor: std::ops::Range<usize>, epoch: u64, selection: u64,
    target: ConversationTarget,
}
struct ImageReferenceCapture {
    id: String, generation: u64, attachments: AttachmentDraftIntent, draft: DraftReceipt,
    cursor: std::ops::Range<usize>,
}
#[derive(PartialEq, Eq)]
struct QueueEditFingerprint { draft: DraftReceipt, attachments: Option<AttachmentDraftIntent>, references: Option<ReferenceDraftIntent>, target: ConversationTarget, epoch: u64, selection: u64, available: bool }
#[derive(Default)]
struct QueueEditClock { token: u64, fingerprint: Option<QueueEditFingerprint> }
impl QueueEditClock {
    fn sync(&mut self, next: QueueEditFingerprint) {
        if self.fingerprint.as_ref() != Some(&next) {
            self.token = self.token.saturating_add(1); self.fingerprint = Some(next);
        }
    }
}

pub struct ConversationPane {
    target: ConversationTarget,
    epoch: u64,
    selection: u64,
    active: bool,
    // UI-only child projection gate; transport and positive facts stay owned here.
    readonly_surface: bool,
    close_freeze: CloseFreeze,
    tickets: Rc<Cell<u64>>,
    pending: BTreeMap<u64, Pending>,
    admission: Admission,
    mode: ConversationMode,
    palette: NativePalette,
    // The same Textarea/InputBase composition as Composer, with business submit
    // receipts in place of Composer's intentionally local-only preview event.
    input: Entity<TextareaState>,
    draft_revision: u64,
    persistence: Persistence,
    persistence_restore: Option<(u64, AttachmentDraftIntent, ReferenceDraftIntent)>,
    session_effect_reservation: Option<EmptyDraftReceipt>,
    _input_subscription: Subscription,
    interactions: Entity<InteractionPanel>,
    _interaction_subscription: Subscription,
    interaction_pending: BTreeMap<u64, (AgentMethod, u64)>,
    attachments: Entity<AttachmentPanel>,
    queue: Entity<QueuePanel>,
    _attachment_subscription: Subscription,
    _attachment_focus_subscription: Subscription,
    _attachment_observation: Subscription,
    _queue_subscription: Subscription,
    _queue_edit_subscription: Subscription,
    attachment_pending: BTreeMap<u64, PanelPending>,
    queue_pending: BTreeMap<u64, PanelPending>,
    queue_edits: BTreeMap<u64, QueueEditCapture>,
    queue_edit_clock: QueueEditClock,
    queue_edit_unknown: BTreeMap<u64, PanelPending>,
    references: Entity<ReferencePanel>,
    generated: Entity<GeneratedImagePanel>,
    generated_captures: BTreeMap<u64, GeneratedReferenceCapture>,
    _generated_request_subscription: Subscription,
    _generated_reference_subscription: Subscription,
    _generated_observation: Subscription,
    preview: Entity<ImagePreview>,
    preview_id: Option<String>,
    image_reference_capture: Option<ImageReferenceCapture>,
    image_reference_guard: ImageReferenceGuard,
    _preview_reference_subscription: Subscription,
    reference_pending: BTreeMap<u64, PanelPending>,
    preview_pending: BTreeMap<u64, PanelPending>,
    _reference_subscription: Subscription,
    _reference_insert_subscription: Subscription,
    _reference_observation: Subscription,
    _preview_subscription: Subscription,
    _preview_observation: Subscription,
    _preview_open_subscription: Subscription,
    policy: Value,
    notice: String,
    command_notice: Option<String>,
    allocation: AllocationFact,
}
impl EventEmitter<ConversationRequest> for ConversationPane {}
impl EventEmitter<ConversationUpdate> for ConversationPane {}
impl ConversationPane {
    pub fn new(target: HistoryTarget, epoch: u64, selection: u64, tickets: Rc<Cell<u64>>,
        window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::with_target(target.into(), epoch, selection, tickets, window, cx)
    }
    /// Explicit null/null target; no guessed path and no SDK allocation until a
    /// subsequent user send. Select merely registers the intention at the host.
    pub fn new_session(cwd: String, epoch: u64, selection: u64, tickets: Rc<Cell<u64>>,
        window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::with_target(ConversationTarget::new_session(cwd), epoch, selection, tickets, window, cx)
    }
    fn with_target(target: ConversationTarget, epoch: u64, selection: u64, tickets: Rc<Cell<u64>>,
        window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| TextareaState::new(window, cx).placeholder("输入消息…")
            .auto_grow(3, 8).submit_on_enter(true));
        let subscription = cx.subscribe_in(&input, window, |this, _, event, window, cx| {
            match event {
                InputEvent::Change => {
                    // Saturation permanently disables submission; no receipt wrap.
                    this.draft_revision = this.draft_revision.saturating_add(1);
                    this.image_reference_capture = None;
                    this.generated_captures.clear();
                    if this.input.read(cx).value().is_empty() { this.image_reference_guard.clear(); }
                    this.attachments.update(cx, |panel, cx| panel.set_draft_revision(this.draft_revision, cx));
                    this.sync_reference_trigger(window, cx);
                    this.sync_queue_edit(cx);
                    cx.notify();
                },
                InputEvent::PressEnter { secondary: false, shift: false } => this.submit(false, window, cx),
                _ => {},
            }
        });
        let interactions = cx.new(|cx| {
            let mut panel = InteractionPanel::new(window, cx);
            panel.set_tickets(tickets.clone());
            panel
        });
        let interaction_subscription = cx.subscribe(&interactions, |this, _, event: &InteractionRequest, cx| {
            // Panel owns request-level pending; parent owns actual transport admission.
            if this.readonly_surface {
                this.interactions.update(cx, |panel, cx| panel.receive(&Response {
                    connection_epoch: this.epoch, ticket: event.ticket, id: event.ticket, method: event.method,
                    result: Err("readonly surface admission rejected".into()),
                }, cx)); return;
            }
            this.interaction_pending.insert(event.ticket, (event.method, this.epoch));
            cx.emit(ConversationRequest { ticket: event.ticket, method: event.method, params: event.params.clone(), explicit_send: false });
        });
        // Restore chooser focus only through this entity's current UI gate.
        let attachments = cx.new(|cx| AttachmentPanel::new(tickets.clone(), None, window, cx));
        let attachment_subscription = cx.subscribe_in(&attachments, window, |this, _, event: &AttachmentRequest, window, cx| {
            if this.readonly_surface || !this.active || !this.admission.selected
                || !matches!(event.method, AgentMethod::ReferencesList | AgentMethod::AttachmentsPrepare | AgentMethod::AttachmentsRelease)
                || event.params["target"] != this.target.wire(this.selection) {
                this.attachments.update(cx, |panel, cx| panel.rejected(event.ticket, cx)); return;
            }
            if event.method == AgentMethod::AttachmentsPrepare { window.focus(&this.input.focus_handle(cx), cx); }
            this.attachment_pending.insert(event.ticket, PanelPending { method: event.method, epoch: this.epoch, selection: this.selection, params: event.params.clone(), recovery_of: None });
            this.sync_queue_edit(cx);
            cx.emit(ConversationRequest { ticket: event.ticket, method: event.method, params: event.params.clone(), explicit_send: false });
        });
        let attachment_focus_subscription = cx.subscribe_in(&attachments, window, |this, _, event: &AttachmentFocusReturn, window, cx| {
            if !this.readonly_surface && this.active && this.admission.selected
                && this.attachments.read(cx).intent().as_ref() == Some(&event.intent) {
                window.focus(&this.input.focus_handle(cx), cx);
            }
        });
        let attachment_observation = cx.observe(&attachments, |this, _, cx| { this.sync_queue_edit(cx); cx.notify(); });
        let queue = cx.new(|cx| QueuePanel::new(tickets.clone(), cx));
        let queue_subscription = cx.subscribe(&queue, |this, _, event: &QueueRequest, cx| {
            if this.readonly_surface || !this.active || !this.admission.selected || event.params["target"] != this.target.wire(this.selection) {
                this.queue.update(cx, |panel, cx| panel.rejected(event.ticket, cx)); return;
            }
            if event.method == AgentMethod::QueueSend && !this.queue_edit_unknown.is_empty() {
                this.queue.update(cx, |panel, cx| panel.rejected(event.ticket, cx)); return;
            }
            if event.method == AgentMethod::QueueEdit {
                this.sync_queue_edit(cx);
                if event.recovery && !event.recovery_of.is_some_and(|root| this.queue_edit_unknown.get(&root).is_some_and(|p|
                    p.matches_recovery(this.epoch, &event.params))) {
                    this.queue.update(cx, |panel, cx| panel.rejected(event.ticket, cx)); return;
                }
                let Some(capture) = this.capture_queue_edit_with_recovery(event.edit_admission.as_ref(), event.recovery, cx) else {
                    this.queue.update(cx, |panel, cx| panel.rejected(event.ticket, cx)); return;
                };
                this.queue_edits.insert(event.ticket, capture);
            }
            this.queue_pending.insert(event.ticket, PanelPending { method: event.method, epoch: this.epoch, selection: this.selection, params: event.params.clone(), recovery_of: event.recovery_of });
            this.sync_queue_edit(cx);
            cx.emit(ConversationRequest { ticket: event.ticket, method: event.method, params: event.params.clone(), explicit_send: false });
        });
        let queue_edit_subscription = cx.subscribe_in(&queue, window, |this, _, event: &QueueEditReady, window, cx| {
            this.restore_queue_edit(event, window, cx);
        });
        let references = cx.new(|cx| ReferencePanel::new(tickets.clone(), window, cx));
        let reference_subscription = cx.subscribe_in(&references, window, |this, _, event: &ReferenceRequest, window, cx| {
            if this.readonly_surface || !this.active || !this.admission.selected || event.params["target"] != this.target.wire(this.selection) {
                this.references.update(cx, |panel, cx| panel.rejected(event.ticket, cx)); return;
            }
            // The explicit menu click returns focus immediately; the later file
            // receipt may insert only its captured span, and never steals focus.
            if event.method == AgentMethod::ReferencesPrepare { window.focus(&this.input.focus_handle(cx), cx); }
            this.reference_pending.insert(event.ticket, PanelPending { method: event.method, epoch: this.epoch,
                selection: this.selection, params: event.params.clone(), recovery_of: None });
            this.sync_queue_edit(cx);
            cx.emit(ConversationRequest { ticket: event.ticket, method: event.method, params: event.params.clone(), explicit_send: false });
        });
        let reference_insert_subscription = cx.subscribe_in(&references, window, |this, _, event: &ReferenceInsert, window, cx| {
            this.insert_reference(event, window, cx);
        });
        let reference_observation = cx.observe(&references, |this, _, cx| { this.sync_queue_edit(cx); cx.notify(); });
        let generated = cx.new(|_| GeneratedImagePanel::new(tickets.clone()));
        let generated_request_subscription = cx.subscribe_in(&generated, window, |this, _, event: &GeneratedRequest, window, cx| {
            if this.readonly_surface || !this.active || !this.admission.selected || this.session_effect_reservation.is_some()
                || event.params["target"] != this.target.wire(this.selection) {
                this.generated.update(cx, |panel, cx| panel.rejected(event.ticket, cx)); return;
            }
            if event.method == AgentMethod::GeneratedReference {
                if !this.generated_reference_ready(cx) { this.generated.update(cx, |panel, cx| panel.rejected(event.ticket, cx)); return; }
                let cursor = this.input.update(cx, |input, cx| {
                    if input.marked_text_range(window, cx).is_some() { return None; }
                    input.selected_text_range(false, window, cx).map(|s| s.range)
                });
                let Some(cursor) = cursor else { this.generated.update(cx, |panel, cx| panel.rejected(event.ticket, cx)); return; };
                let Some(id) = event.params["id"].as_str() else { return; };
                this.generated_captures.clear();
                let draft = this.draft(cx);
                this.generated_captures.insert(event.ticket, GeneratedReferenceCapture { id: id.into(), draft, cursor,
                    epoch: this.epoch, selection: this.selection, target: this.target.clone() });
            }
            cx.emit(ConversationRequest { ticket: event.ticket, method: event.method, params: event.params.clone(), explicit_send: false });
        });
        let generated_reference_subscription = cx.subscribe_in(&generated, window, |this, _, event: &GeneratedReference, window, cx| {
            this.insert_generated_reference(event, window, cx);
        });
        let generated_observation = cx.observe(&generated, |_, _, cx| cx.notify());
        let preview = cx.new(|cx| ImagePreview::new(tickets.clone(), window, cx));
        let preview_subscription = cx.subscribe(&preview, |this, _, event: &PreviewRequest, cx| {
            if this.readonly_surface || !this.active || !this.admission.selected || event.params["target"] != this.target.wire(this.selection)
                || !event.params["id"].as_str().is_some_and(|id| this.attachments.read(cx).ids().iter().any(|member| member == id)) {
                this.preview.update(cx, |panel, cx| panel.rejected(event.ticket, cx)); return;
            }
            this.preview_pending.insert(event.ticket, PanelPending { method: event.method, epoch: this.epoch,
                selection: this.selection, params: event.params.clone(), recovery_of: None });
            cx.emit(ConversationRequest { ticket: event.ticket, method: event.method, params: event.params.clone(), explicit_send: false });
        });
        let preview_observation = cx.observe(&preview, |this, _, cx| { this.sync_queue_edit(cx); cx.notify(); });
        let preview_open_subscription = cx.subscribe_in(&attachments, window, |this, _, event: &AttachmentPreviewOpen, window, cx| {
            if this.readonly_surface || !this.active || !this.admission.selected || this.attachments.read(cx).busy() || this.references.read(cx).busy()
                || this.admission.attempt.is_some() || !this.queue_edit_unknown.is_empty()
                || this.queue_pending.values().any(|p| p.method == AgentMethod::QueueEdit)
                || this.preview.read(cx).busy() || this.preview.read(cx).is_open()
                || !this.attachments.read(cx).ids().contains(&event.id) { return; }
            if this.attachments.read(cx).reference_ids(&event.intent).is_none() { return; }
            let cursor = this.input.update(cx, |input, cx| {
                if input.marked_text_range(window, cx).is_some() { return None; }
                input.selected_text_range(false, window, cx).map(|s| s.range)
            });
            let Some(cursor) = cursor else { return; };
            let draft = this.draft(cx);
            if this.preview.update(cx, |panel, cx| panel.open(&event.id, window, cx)) {
                this.preview_id = Some(event.id.clone());
                this.image_reference_capture = this.preview.read(cx).reference_generation().map(|generation|
                    ImageReferenceCapture { id: event.id.clone(), generation, attachments: event.intent.clone(), draft, cursor });
                cx.notify();
            }
        });
        let preview_reference_subscription = cx.subscribe_in(&preview, window, |this, _, event: &PreviewReference, window, cx| {
            this.insert_image_reference(event, window, cx);
        });
        Self { target, epoch, selection, active: false, readonly_surface: false, close_freeze: CloseFreeze::default(), tickets, pending: BTreeMap::new(),
            admission: Admission::default(), mode: ConversationMode::Build, palette: NativePalette::default(),
            input, draft_revision: 0, persistence: Persistence::default(), persistence_restore: None, session_effect_reservation: None, _input_subscription: subscription, interactions,
            _interaction_subscription: interaction_subscription, interaction_pending: BTreeMap::new(),
            attachments, queue, _attachment_subscription: attachment_subscription,
            _attachment_focus_subscription: attachment_focus_subscription,
            _attachment_observation: attachment_observation, _queue_subscription: queue_subscription,
            _queue_edit_subscription: queue_edit_subscription, attachment_pending: BTreeMap::new(),
            queue_pending: BTreeMap::new(), queue_edits: BTreeMap::new(), queue_edit_clock: QueueEditClock::default(), queue_edit_unknown: BTreeMap::new(),
            references, generated, generated_captures: BTreeMap::new(),
            _generated_request_subscription: generated_request_subscription,
            _generated_reference_subscription: generated_reference_subscription, _generated_observation: generated_observation,
            preview, preview_id: None, image_reference_capture: None,
            image_reference_guard: ImageReferenceGuard::default(), _preview_reference_subscription: preview_reference_subscription,
            reference_pending: BTreeMap::new(), preview_pending: BTreeMap::new(),
            _reference_subscription: reference_subscription, _reference_insert_subscription: reference_insert_subscription,
            _reference_observation: reference_observation, _preview_subscription: preview_subscription, _preview_observation: preview_observation,
            _preview_open_subscription: preview_open_subscription,
            policy: Value::Null, allocation: AllocationFact::default(), command_notice: None, notice: "选择回执确认后可编辑并发送。".into() }
    }
    pub fn set_palette(&mut self, palette: NativePalette, cx: &mut Context<Self>) {
        self.palette = palette;
        self.interactions.update(cx, |panel, cx| panel.set_palette(palette, cx));
        self.attachments.update(cx, |panel, cx| panel.set_palette(palette, cx));
        self.references.update(cx, |panel, cx| panel.set_palette(palette, cx));
        self.preview.update(cx, |panel, cx| panel.set_palette(palette, cx));
        self.generated.update(cx, |panel, cx| panel.set_palette(palette, cx));
        self.queue.update(cx, |panel, cx| panel.set_palette(palette, cx)); cx.notify();
    }
    fn sync_interaction_scope(&mut self, cx: &mut Context<Self>) {
        let actual_available = self.active && self.admission.selected && self.session_effect_reservation.is_none();
        let available = actual_available && !self.readonly_surface;
        self.interactions.update(cx, |panel, cx| panel.set_scope(self.target.cwd.clone(),
            self.target.session_path.clone(), self.epoch, self.selection, available, cx));
        self.attachments.update(cx, |panel, cx| panel.set_scope(self.target.clone(), self.epoch,
            self.selection, available, cx));
        self.queue.update(cx, |panel, cx| panel.set_scope(self.target.clone(), self.epoch,
            self.selection, available, cx));
        self.references.update(cx, |panel, cx| panel.set_scope(self.target.clone(), self.epoch,
            self.selection, available, cx));
        self.preview.update(cx, |panel, cx| panel.set_scope(self.target.clone(), self.epoch,
            self.selection, available && !self.readonly_surface, cx));
        // Generated view keeps its cached entries/preview and original transport.
        // Its emitted intentions are independently gated by this entity.
        self.generated.update(cx, |panel, cx| panel.set_scope(self.target.clone(), self.epoch,
            self.selection, actual_available, cx));
        self.sync_queue_edit(cx);
    }
    pub fn set_readonly_surface(&mut self, readonly: bool, cx: &mut Context<Self>) {
        let readonly = self.close_freeze.readonly(readonly);
        if self.readonly_surface == readonly { return; }
        self.readonly_surface = readonly;
        if readonly {
            // These are insertion intentions only, never actual request slots.
            self.generated_captures.clear();
            self.image_reference_capture = None;
        }
        // Cached gpui-base exposes set_readonly; keyboard and IME writes use it.
        self.input.update(cx, |input, cx| input.set_readonly(readonly, cx));
        // Retire UI chooser/focus intentions (including an open-close ABA),
        // while every panel keeps its original actual pending and positive facts.
        self.sync_interaction_scope(cx);
        cx.notify();
    }
    pub fn set_active(&mut self, active: bool, epoch: u64, selection: u64, cx: &mut Context<Self>) {
        // A frozen close snapshot keeps its original selection and epoch.
        if self.close_freeze.frozen() && (active || epoch != self.epoch || selection != self.selection) { return; }
        if self.active == active && self.epoch == epoch && self.selection == selection { return; }
        self.generated_captures.clear();
        for p in self.pending.values_mut() { p.retired = true; }
        self.active = active;
        self.epoch = epoch; self.selection = selection;
        if active && self.persistence.loaded && self.persistence.loaded_target.as_ref() != Some(&self.target.wire(selection)) {
            self.persistence.needs_bind = true;
            self.persistence.bind_target = Some(self.target.wire(selection));
        }
        self.admission.selected = false; self.admission.trusted = false; self.admission.policy_ready = false;
        // Hiding retires admission only. Cards, answer drafts and composer survive.
        self.sync_interaction_scope(cx);
        if active && self.allocation.pending() {
            // Only this cached entity can publish its original send's fact. The
            // parent adopts it at a new scope before registering actualTarget.
            self.publish_allocation(cx);
        } else if active {
            if !self.target.valid() || epoch == 0 || selection == 0 || selection > 9_007_199_254_740_991 {
                self.notice = "目标或选择修订无效；发送关闭。".into();
            } else {
                self.notice = "正在登记会话选择…".into();
                self.request(AgentMethod::ConversationSelect, json!({"target":self.target.wire(selection),"viewEpoch":self.epoch}), cx);
            }
        }
        cx.notify();
    }
    pub fn owns_copy_request(&self, ticket: u64, epoch: u64, selection: u64) -> bool {
        !self.readonly_surface && !self.close_freeze.frozen() && self.active && self.admission.selected
            && self.epoch == epoch && self.selection == selection && self.pending.get(&ticket).is_some_and(|p|
                !p.retired && p.epoch == epoch && p.selection == selection && p.method == AgentMethod::ConversationSend
                && p.send.as_ref().is_some_and(|s| s.draft.text.trim() == "/copy" && s.target == self.target))
    }
    fn request(&mut self, method: AgentMethod, params: Value, cx: &mut Context<Self>) -> bool {
        self.request_from(method, params, false, cx)
    }
    fn explicit_send(&mut self, params: Value, cx: &mut Context<Self>) -> bool {
        self.request_from(AgentMethod::ConversationSend, params, true, cx)
    }
    fn request_from(&mut self, method: AgentMethod, params: Value, explicit_send: bool, cx: &mut Context<Self>) -> bool {
        if method == AgentMethod::ConversationSend && !self.persistence.drained(&self.persistence_content(cx)) {
            self.notice = "正在保存草稿；保存完成后可发送。".into(); cx.notify(); return false;
        }
        if !self.active || !readonly_request_admitted(self.readonly_surface, method) || (self.session_effect_reservation.is_some() && matches!(method, AgentMethod::ConversationSend | AgentMethod::QueueSend)) { return false; }
        let Some(ticket) = self.tickets.get().checked_add(1).filter(|t| *t <= 9_007_199_254_740_991) else {
            self.notice = "请求编号已用尽。".into(); return false;
        };
        self.tickets.set(ticket);
        let kind = match method { AgentMethod::Permissions => Some(InteractionKind::Permissions),
            AgentMethod::Questions => Some(InteractionKind::Questions), _ => None };
        let snapshot = kind.and_then(|kind| self.interactions.update(cx, |panel, _| panel.snapshot_receipt(kind)));
        if kind.is_some() && snapshot.is_none() { return false; }
        let send = (method == AgentMethod::ConversationSend).then(|| SendReceipt {
            ticket, epoch: self.epoch, selection: self.selection, target: self.target.clone(), draft: self.draft(cx) });
        if let Some(receipt) = &send {
            if crate::p4_commands::native_command(&receipt.draft.text) {
                if !self.command_ready() { return false; }
                self.admission.attempt = Some(receipt.clone());
            } else if !self.admission.begin(receipt.clone()) { return false; }
        }
        let queue_source = (method == AgentMethod::State).then(|| self.queue.read(cx).capture_source()).flatten();
        self.pending.insert(ticket, Pending { method, epoch: self.epoch, selection: self.selection, retired: false, snapshot, send, queue_source });
        self.sync_queue_edit(cx);
        cx.emit(ConversationRequest { ticket, method, params, explicit_send }); true
    }
    fn sync_reference_trigger(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.readonly_surface { return; }
        let text = self.input.read(cx).value().to_string();
        let trigger = self.input.update(cx, |input, cx| {
            let composing = input.marked_text_range(window, cx).is_some();
            let selection = input.selected_text_range(false, window, cx).map(|s| s.range);
            composer_trigger(&text, selection, composing)
        });
        self.references.update(cx, |panel, cx| {
            panel.set_draft_revision(self.draft_revision, cx);
            panel.set_trigger(trigger, cx);
        });
    }
    fn insert_reference(&mut self, intent: &ReferenceInsert, window: &mut Window, cx: &mut Context<Self>) {
        if self.readonly_surface || !self.active || !self.admission.selected || intent.epoch != self.epoch || intent.selection != self.selection
            || intent.target != self.target || intent.draft_revision != self.draft_revision || self.draft_revision == u64::MAX
            || !self.input.read(cx).is_editable()
            || !self.references.read(cx).ids().contains(&intent.reference_id) { return; }
        let text = self.input.read(cx).value().to_string();
        let trigger = self.input.update(cx, |input, cx| {
            let composing = input.marked_text_range(window, cx).is_some();
            let selection = input.selected_text_range(false, window, cx).map(|s| s.range);
            composer_trigger(&text, selection, composing)
        });
        if trigger.is_none_or(|t| t.range != intent.replacement_trigger_range) { return; }
        self.input.update(cx, |input, cx| input.replace_text_in_range(Some(intent.replacement_trigger_range.clone()), &intent.token, window, cx));
        // Retire this insertion synchronously, before any queued duplicate intent.
        self.draft_revision = self.draft_revision.saturating_add(1);
        self.attachments.update(cx, |panel, cx| panel.set_draft_revision(self.draft_revision, cx));
        self.sync_reference_trigger(window, cx);
        self.sync_queue_edit(cx); cx.notify();
    }
    fn insert_image_reference(&mut self, event: &PreviewReference, window: &mut Window, cx: &mut Context<Self>) {
        let Some(capture) = self.image_reference_capture.take() else { return; };
        if self.readonly_surface || !self.active || !self.admission.selected || self.admission.attempt.is_some()
            || self.session_effect_reservation.is_some() || !self.queue_edit_unknown.is_empty()
            || self.queue_pending.values().any(|p| p.method == AgentMethod::QueueEdit)
            || self.references.read(cx).busy() || !self.input.read(cx).is_editable()
            || event.id != capture.id || event.generation != capture.generation
            || self.draft_revision == u64::MAX || self.draft(cx) != capture.draft { return; }
        let Some(ids) = self.attachments.read(cx).reference_ids(&capture.attachments) else { return; };
        if !self.image_reference_guard.permits(&ids) {
            self.notice = "图像顺序已变化；请恢复原顺序或清空正文后重新引用。".into(); cx.notify(); return;
        }
        let current_cursor = self.input.update(cx, |input, cx| {
            if input.marked_text_range(window, cx).is_some() { return None; }
            input.selected_text_range(false, window, cx).map(|s| s.range)
        });
        if current_cursor.as_ref() != Some(&capture.cursor) { return; }
        let Some(plan) = image_reference_insertion(&capture.draft.text, capture.cursor, &event.id, &ids) else { return; };
        if !self.image_reference_guard.bind(&ids) { return; }
        self.input.update(cx, |input, cx| input.replace_text_in_range(Some(plan.range), &plan.text, window, cx));
        // Synchronously retire the old draft receipt before queued input events.
        self.draft_revision = self.draft_revision.saturating_add(1);
        self.attachments.update(cx, |panel, cx| panel.set_draft_revision(self.draft_revision, cx));
        self.sync_reference_trigger(window, cx); self.sync_queue_edit(cx);
        window.focus(&self.input.focus_handle(cx), cx);
        self.notice = "已插入图像编号；发送仍由用户明确触发。".into(); cx.notify();
    }
    fn generated_reference_ready(&self, cx: &Context<Self>) -> bool {
        !self.readonly_surface && self.active && self.admission.selected && self.admission.attempt.is_none()
            && self.session_effect_reservation.is_none() && self.queue_edit_unknown.is_empty()
            && !self.queue_pending.values().any(|p| p.method == AgentMethod::QueueEdit)
            && !self.attachments.read(cx).busy() && !self.references.read(cx).busy()
            && !self.preview.read(cx).is_open() && self.input.read(cx).is_editable()
    }
    fn insert_generated_reference(&mut self, event: &GeneratedReference, window: &mut Window, cx: &mut Context<Self>) {
        let Some(capture) = self.generated_captures.remove(&event.ticket) else { return; };
        if !self.generated_reference_ready(cx) || self.draft_revision == u64::MAX || event.id != capture.id
            || capture.epoch != self.epoch || capture.selection != self.selection || capture.target != self.target
            || capture.draft != self.draft(cx) { return; }
        let cursor = self.input.update(cx, |input, cx| {
            if input.marked_text_range(window, cx).is_some() { return None; }
            input.selected_text_range(false, window, cx).map(|s| s.range)
        });
        if cursor.as_ref() != Some(&capture.cursor) { return; }
        let Ok(path) = serde_json::to_string(&event.path) else { return; };
        let token = format!("@{} ", path);
        if capture.draft.text.encode_utf16().count().saturating_add(token.encode_utf16().count()) > 12000 { return; }
        self.input.update(cx, |input, cx| input.replace_text_in_range(Some(capture.cursor), &token, window, cx));
        self.draft_revision = self.draft_revision.saturating_add(1);
        self.attachments.update(cx, |panel, cx| panel.set_draft_revision(self.draft_revision, cx));
        self.sync_reference_trigger(window, cx); self.sync_queue_edit(cx);
        self.notice = "已引用生成图路径；原图像素保留私有，发送仍由用户触发。".into(); cx.notify();
    }
    /// Root forwards only its validated native-generated-image source event.
    pub fn generated_source_changed(&mut self, epoch: u64, target: &Value, cx: &mut Context<Self>) {
        if epoch != self.epoch || target != &self.target.wire(self.selection) { return; }
        self.generated_captures.clear();
        self.generated.update(cx, |panel, cx| panel.source_changed(epoch, target, cx));
    }
    /// Root mounts this once outside composer/history scroll clips.
    pub fn render_overlays(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.readonly_surface { return div().into_any_element(); }
        if self.preview_id.as_ref().is_some_and(|id| !self.attachments.read(cx).ids().contains(id))
            || self.attachments.read(cx).busy() || self.references.read(cx).busy() {
            if self.preview.read(cx).is_open() { self.preview.update(cx, |panel, cx| panel.close(window, cx)); }
            self.preview_id = None;
        }
        self.preview.clone().into_any_element()
    }
    /// Capture actual composer state including IME and all real transport slots.
    pub fn capture_empty_draft_receipt(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<EmptyDraftReceipt> {
        if !self.queue_edit_available(cx) || !self.pending.is_empty() || !self.interaction_pending.is_empty()
            || !self.attachment_pending.is_empty() || !self.reference_pending.is_empty() || !self.preview_pending.is_empty()
            || self.generated.read(cx).busy()
            || !self.queue_pending.is_empty() || self.input.update(cx, |s, cx| s.marked_text_range(window, cx).is_some()) { return None; }
        let receipt = EmptyDraftReceipt { revision: self.draft_revision, epoch: self.epoch, selection: self.selection, target: self.target.clone() };
        self.session_effect_reservation = Some(receipt.clone()); self.sync_interaction_scope(cx); cx.notify(); Some(receipt)
    }
    pub fn session_effect_reserved(&mut self, receipt: &EmptyDraftReceipt, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.session_effect_reservation.as_ref() == Some(receipt) && receipt.revision == self.draft_revision
            && receipt.epoch == self.epoch && receipt.selection == self.selection && receipt.target == self.target
            && self.input.read(cx).value().is_empty() && self.attachments.read(cx).ids().is_empty()
            && self.references.read(cx).ids().is_empty() && !self.attachments.read(cx).busy() && !self.references.read(cx).busy()
            && self.pending.is_empty() && self.attachment_pending.is_empty() && self.reference_pending.is_empty()
            && self.queue_pending.is_empty() && self.preview_pending.is_empty() && self.interaction_pending.is_empty()
            && !self.generated.read(cx).busy()
            && !self.input.update(cx, |s, cx| s.marked_text_range(window, cx).is_some())
    }
    pub fn release_session_effect(&mut self, receipt: &EmptyDraftReceipt, cx: &mut Context<Self>) {
        if self.session_effect_reservation.as_ref() == Some(receipt) { self.session_effect_reservation = None; self.sync_interaction_scope(cx); cx.notify(); }
    }
    /// Only Root's freshly created, never displayed composer accepts an adopted
    /// target. Old cached composers and their drafts stay untouched.
    pub fn apply_session_effect(&mut self, target: &ConversationTarget, epoch: u64, selection: u64,
        draft_revision: u64, text: &str, attachments: &Value, window: &mut Window, cx: &mut Context<Self>) -> Option<u64> {
        if self.close_freeze.frozen() || self.active || self.target != *target || self.draft_revision != 0 || !self.input.read(cx).value().is_empty()
            || !self.pending.is_empty() || !self.attachments.read(cx).ids().is_empty() || !self.references.read(cx).ids().is_empty()
            || draft_revision >= 9_007_199_254_740_991 || text.encode_utf16().count() > 12_000 || text.contains('\0') { return None; }
        self.active = true; self.epoch = epoch; self.selection = selection;
        self.admission.selected = true; self.sync_interaction_scope(cx);
        let intent = self.attachments.read(cx).intent()?;
        if !self.attachments.update(cx, |panel, cx| panel.restore(attachments, &intent, cx)) { self.active = false; self.admission.selected = false; self.sync_interaction_scope(cx); return None; }
        self.input.update(cx, |s, cx| s.set_value(text.to_owned(), window, cx));
        self.draft_revision = draft_revision + 1;
        self.attachments.update(cx, |panel, cx| panel.set_draft_revision(self.draft_revision, cx));
        self.sync_reference_trigger(window, cx); self.sync_queue_edit(cx); cx.notify(); Some(self.draft_revision)
    }
    fn draft(&self, cx: &Context<Self>) -> DraftReceipt {
        DraftReceipt { revision: self.draft_revision, text: self.input.read(cx).value().to_string(),
            attachment_ids: self.attachments.read(cx).ids(), reference_ids: self.references.read(cx).ids() }
    }
    fn queue_edit_scope_available(&self, cx: &Context<Self>) -> bool {
        !self.readonly_surface && self.session_effect_reservation.is_none() && self.active && self.admission.selected && self.admission.attempt.is_none() && !self.admission.unknown
            && !self.allocation.pending() && self.draft_revision < u64::MAX
            && self.input.read(cx).value().is_empty() && self.attachments.read(cx).ids().is_empty()
            && self.references.read(cx).ids().is_empty() && !self.references.read(cx).busy()
            && !self.attachments.read(cx).busy() && !self.preview.read(cx).is_open()
    }
    fn queue_edit_available(&self, cx: &Context<Self>) -> bool {
        self.queue_edit_recovery_available(cx) && self.queue_edit_unknown.is_empty()
    }
    fn queue_edit_recovery_available(&self, cx: &Context<Self>) -> bool {
        self.queue_edit_scope_available(cx) && !self.queue_pending.values().any(|p| p.method == AgentMethod::QueueEdit)
    }
    fn sync_queue_edit(&mut self, cx: &mut Context<Self>) {
        // The operation's own transport freeze does not retire its original click.
        // All composer/picker/scope changes do; repeated notifications stay stable.
        self.queue_edit_clock.sync(QueueEditFingerprint { draft: self.draft(cx),
            attachments: self.attachments.read(cx).intent(), references: self.references.read(cx).intent(),
            target: self.target.clone(), epoch: self.epoch, selection: self.selection,
            available: self.queue_edit_scope_available(cx) });
        let enabled = self.queue_edit_available(cx) && self.queue_edit_clock.token < u64::MAX;
        let admission = enabled.then(|| QueueEditAdmission { token: self.queue_edit_clock.token, epoch: self.epoch, selection: self.selection });
        self.queue.update(cx, |panel, cx| panel.set_edit_admission(admission, enabled, cx));
        let recovery_enabled = self.queue_edit_recovery_available(cx) && self.queue_edit_clock.token < u64::MAX;
        let recovery = recovery_enabled.then(|| QueueEditAdmission { token: self.queue_edit_clock.token, epoch: self.epoch, selection: self.selection });
        self.queue.update(cx, |panel, cx| panel.set_recovery_admission(recovery, recovery_enabled, cx));
        let frozen = !self.active || self.session_effect_reservation.is_some() || !self.queue_edit_unknown.is_empty() || self.queue_pending.values().any(|p| p.method == AgentMethod::QueueEdit);
        self.input.update(cx, |input, cx| input.set_disabled(frozen, cx));
    }
    fn capture_queue_edit_with_recovery(&self, admission: Option<&QueueEditAdmission>, recovery: bool, cx: &Context<Self>) -> Option<QueueEditCapture> {
        let admission = admission?;
        if !(if recovery { self.queue_edit_recovery_available(cx) } else { self.queue_edit_available(cx) }) || admission.token != self.queue_edit_clock.token
            || admission.token == u64::MAX || admission.epoch != self.epoch || admission.selection != self.selection { return None; }
        Some(QueueEditCapture { draft: self.draft(cx), attachments: self.attachments.read(cx).intent()?, references: self.references.read(cx).intent()?,
            epoch: self.epoch, selection: self.selection, token: admission.token })
    }
    fn restore_queue_edit(&mut self, ready: &QueueEditReady, window: &mut Window, cx: &mut Context<Self>) {
        // The original request capture is used exactly once. A retained card's
        // explicit recovery click obtains a fresh empty-composer intention.
        self.sync_queue_edit(cx);
        if self.queue.read(cx).retained_edit(ready.ticket).is_none_or(|r| r.run_id != ready.run_id || r.target != ready.target) { return; }
        let capture = if ready.recovery { self.capture_queue_edit_with_recovery(ready.edit_admission.as_ref(), true, cx) }
            else { self.queue_edits.remove(&ready.ticket).filter(|c| ready.edit_admission.as_ref().is_some_and(|a|
                a.token == c.token && a.epoch == c.epoch && a.selection == c.selection)) };
        let Some(capture) = capture else { self.sync_queue_edit(cx); return; };
        if !(if ready.recovery { self.queue_edit_recovery_available(cx) } else { self.queue_edit_available(cx) })
            || ready.target != self.target || capture.epoch != self.epoch
            || capture.selection != self.selection || capture.token != self.queue_edit_clock.token || capture.draft != self.draft(cx)
            || self.attachments.read(cx).intent().as_ref() != Some(&capture.attachments)
            || self.references.read(cx).intent().as_ref() != Some(&capture.references) {
            self.notice = "取回内容已保留；请在所属会话的空草稿中显式恢复。".into();
            self.sync_queue_edit(cx); cx.notify(); return;
        }
        if !self.attachments.update(cx, |panel, cx| panel.restore(&ready.attachments, &capture.attachments, cx)) {
            self.notice = "附件恢复回执待确认；原取回内容保留。".into(); cx.notify(); return;
        }
        self.input.update(cx, |s, cx| s.set_value(ready.text.clone(), window, cx));
        // Programmatic writes also retire draft/dialog intentions synchronously.
        self.draft_revision = self.draft_revision.saturating_add(1);
        self.attachments.update(cx, |panel, cx| panel.set_draft_revision(self.draft_revision, cx));
        self.sync_reference_trigger(window, cx);
        self.queue_edits.remove(&ready.ticket);
        self.queue.update(cx, |panel, cx| panel.acknowledge_edit(ready.ticket, cx));
        self.notice = "已恢复原文与附件；发送仍由用户明确触发。".into();
        self.sync_queue_edit(cx); cx.notify();
    }
    fn queue_draft(&mut self, _: &QueueDraft, window: &mut Window, cx: &mut Context<Self>) {
        if self.readonly_surface { cx.stop_propagation(); return; }
        let focused = self.input.focus_handle(cx).is_focused(window);
        let composing = self.input.update(cx, |s, cx| s.marked_text_range(window, cx).is_some());
        if !queue_tab_admitted(self.active && !self.readonly_surface, focused, composing, &self.input.read(cx).value(),
            !self.attachments.read(cx).ids().is_empty() || !self.references.read(cx).ids().is_empty()) {
            // Let the framework's original Tab bindings handle empty drafts and
            // other focus owners. submit remains the sole business admission.
            cx.propagate(); return;
        }
        self.submit(true, window, cx);
    }
    fn command_ready(&self) -> bool {
        self.admission.selected && !self.admission.unknown && self.admission.attempt.is_none() && !self.allocation.pending()
    }
    fn submit(&mut self, queue: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.readonly_surface || !self.active || !self.input.focus_handle(cx).is_focused(window) { return; }
        if self.input.update(cx, |s, cx| s.marked_text_range(window, cx).is_some()) { return; }
        let draft = self.draft(cx);
        if crate::p4_commands::native_command(&draft.text) {
            if queue {
                self.notice = "原生命令请使用发送执行；草稿保留，未入队。".into(); cx.notify(); return;
            }
            if !self.command_ready() || draft.text.encode_utf16().count() > 12000 {
                self.notice = "请等待所属选择及实际发送收口；命令草稿保留。".into(); cx.notify(); return;
            }
            // Core commands bypass attachment/reference bytes and SDK preparation.
            let params = json!({"target":self.target.wire(self.selection), "message":draft.text,"kind":"send","mode":self.mode.wire()});
            if self.explicit_send(params, cx) { self.notice = "等待原生命令回执；原稿及附件保留。".into(); }
            cx.notify(); return;
        }
        if !self.image_reference_guard.permits(&draft.attachment_ids) {
            self.notice = "引用后的图像集合或顺序已变化；请恢复原顺序或清空正文后重新引用。草稿保留，未发送或入队。".into(); cx.notify(); return;
        }
        if draft.text.trim().is_empty() && draft.attachment_ids.is_empty() && draft.reference_ids.is_empty() { return; }
        if self.attachments.read(cx).busy() || self.references.read(cx).busy() || self.preview.read(cx).is_open() || !self.queue_edit_unknown.is_empty()
            || self.queue_pending.values().any(|p| p.method == AgentMethod::QueueEdit) {
            self.notice = "请等待附件选择、读取、删除确认或队列取回完成；草稿已保留。".into(); cx.notify(); return;
        }
        if self.draft_revision == u64::MAX || draft.text.encode_utf16().count() > 12000 {
            self.notice = "消息长度或草稿修订超出范围；草稿已保留。".into(); cx.notify(); return;
        }
        if self.allocation.pending() || !self.admission.ready() {
            self.notice = "请等待选择、信任、策略或当前发送回执；草稿已保留。".into(); cx.notify(); return;
        }
        let mut params = json!({"target":self.target.wire(self.selection), "message":draft.text,
            "kind":if queue { "queue" } else { "send" }, "mode":self.mode.wire()});
        if !draft.attachment_ids.is_empty() { params["attachmentIds"] = json!(draft.attachment_ids); }
        if !draft.reference_ids.is_empty() { params["referenceIds"] = json!(draft.reference_ids); }
        if self.explicit_send(params, cx) { self.notice = "等待实际发送回执…".into(); }
        cx.notify();
    }
    fn approve(&mut self, cx: &mut Context<Self>) {
        if self.readonly_surface || !self.admission.selected || self.pending.values().any(|p| p.method == AgentMethod::TrustSet) { return; }
        self.request(AgentMethod::TrustSet, json!({"cwd":self.target.cwd,"trusted":true}), cx);
        self.notice = "正在保存明确的项目信任决定；保存后仍须手动发送。".into(); cx.notify();
    }
    fn abort(&mut self, cx: &mut Context<Self>) {
        if self.readonly_surface || !self.admission.selected || self.pending.values().any(|p| p.method == AgentMethod::ConversationAbort) { return; }
        self.request(AgentMethod::ConversationAbort, json!({"target":self.target.wire(self.selection)}), cx);
        self.notice = "已请求停止，等待所属实际收口；远端请求状态沿后端回执。".into(); cx.notify();
    }
    /// Display-only successful external plan setter receipt. Preserve all draft,
    /// attachment, pending and reading state; metadata reads never call this.
    pub fn apply_workbench_mode(&mut self, scope: &crate::business_wire::BusinessScope, mode: ConversationMode, cx: &mut Context<Self>) {
        if !self.active || !scope.active || self.epoch != scope.epoch || self.selection != scope.selection
            || scope.target.as_ref() != Some(&self.target) { return; }
        if self.mode != mode { self.mode = mode; cx.notify(); }
    }
    pub fn target(&self) -> &ConversationTarget { &self.target }
    /// Positive parent receipt: this ticket was rejected BEFORE transport invocation.
    pub fn rejected(&mut self, ticket: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self.generated.update(cx, |panel, cx| panel.rejected(ticket, cx)) {
            self.generated_captures.remove(&ticket); cx.notify(); return;
        }
        if self.persistence.flight.as_ref().is_some_and(|f| f.ticket == ticket) {
            if self.persistence.flight.take().is_some_and(|f| f.method == AgentMethod::DraftsBind) { self.persistence.needs_bind = false; }
            self.persistence.failed = true;
            self.notice = "草稿保存准入失败；原输入保留。".into(); cx.notify(); return;
        }
        if self.reference_pending.remove(&ticket).is_some() {
            self.references.update(cx, |panel, cx| panel.rejected(ticket, cx));
            self.sync_queue_edit(cx); cx.notify(); return;
        }
        if self.preview_pending.remove(&ticket).is_some() {
            self.preview.update(cx, |panel, cx| panel.rejected(ticket, cx)); cx.notify(); return;
        }
        if self.attachment_pending.remove(&ticket).is_some() {
            self.attachments.update(cx, |panel, cx| panel.rejected(ticket, cx));
            self.sync_queue_edit(cx); cx.notify(); return;
        }
        if self.queue_pending.remove(&ticket).is_some() {
            self.queue_edits.remove(&ticket);
            self.queue.update(cx, |panel, cx| panel.rejected(ticket, cx));
            self.sync_queue_edit(cx); cx.notify(); return;
        }
        if let Some(&(method, epoch)) = self.interaction_pending.get(&ticket) {
            self.receive(&Response { connection_epoch: epoch, ticket, id: ticket, method,
                result: Err("transport admission rejected".into()) }, window, cx);
            return;
        }
        let Some(pending) = self.pending.remove(&ticket) else { return; };
        // Even a hidden selection can release a positively uninvoked send slot.
        if let Some(receipt) = &pending.send {
            let draft = self.draft(cx);
            self.admission.finish(receipt, pending.epoch, &SendOutcome::NotSent, &draft);
        }
        self.sync_queue_edit(cx);
        if pending.retired || pending.epoch != self.epoch || pending.selection != self.selection { return; }
        self.notice = "请求未获派发准入；草稿保留，请确认连接后手动重试。".into(); cx.notify();
    }
    /// Only the actual connection-owner Closed receipt releases unknown slots.
    pub fn owner_closed(&mut self, epoch: u64, cx: &mut Context<Self>) {
        self.persistence.owner_closed(epoch);
        self.generated_captures.retain(|_, p| p.epoch != epoch);
        self.generated.update(cx, |panel, cx| panel.owner_closed(epoch, cx));
        self.pending.retain(|_, p| p.epoch != epoch);
        self.interaction_pending.retain(|_, (_, owner)| *owner != epoch);
        self.interactions.update(cx, |panel, cx| panel.owner_closed(epoch, cx));
        self.attachment_pending.retain(|_, p| p.epoch != epoch);
        self.queue_pending.retain(|_, p| p.epoch != epoch);
        self.queue_edits.retain(|_, p| p.epoch != epoch);
        self.queue_edit_unknown.retain(|_, p| p.epoch != epoch);
        self.reference_pending.retain(|_, p| p.epoch != epoch);
        self.preview_pending.retain(|_, p| p.epoch != epoch);
        self.references.update(cx, |panel, cx| panel.owner_closed(epoch, cx));
        self.preview.update(cx, |panel, cx| panel.owner_closed(epoch, cx));
        self.attachments.update(cx, |panel, cx| panel.owner_closed(epoch, cx));
        self.queue.update(cx, |panel, cx| panel.owner_closed(epoch, cx));
        self.admission.owner_closed(epoch);
        self.sync_queue_edit(cx);
        if self.epoch == epoch {
            self.admission.selected = false;
            self.sync_interaction_scope(cx);
            self.notice = "所属连接已关闭；草稿保留。".into();
        }
        cx.notify();
    }
    pub fn receive(&mut self, response: &Response, window: &mut Window, cx: &mut Context<Self>) {
        if self.generated.update(cx, |panel, cx| panel.receive(response, cx)) { return; }
        if self.receive_draft(response, window, cx) { return; }
        if let Some(p) = self.reference_pending.get(&response.ticket) {
            if p.method != response.method || p.epoch != response.connection_epoch { return; }
            self.reference_pending.remove(&response.ticket);
            self.references.update(cx, |panel, cx| panel.receive(response, cx));
            self.sync_queue_edit(cx); cx.notify(); return;
        }
        if let Some(p) = self.preview_pending.get(&response.ticket) {
            if p.method != response.method || p.epoch != response.connection_epoch { return; }
            self.preview_pending.remove(&response.ticket);
            if self.preview_id.as_ref().is_some_and(|id| !self.attachments.read(cx).ids().contains(id)) {
                self.preview.update(cx, |panel, cx| panel.close(window, cx)); self.preview_id = None;
            }
            self.preview.update(cx, |panel, cx| panel.receive(response, cx)); cx.notify(); return;
        }
        if let Some(p) = self.attachment_pending.get(&response.ticket) {
            if p.method != response.method || p.epoch != response.connection_epoch { return; }
            self.attachment_pending.remove(&response.ticket);
            self.attachments.update(cx, |panel, cx| panel.receive(response, cx));
            self.sync_queue_edit(cx); cx.notify(); return;
        }
        if let Some(p) = self.queue_pending.get(&response.ticket) {
            if p.method != response.method || p.epoch != response.connection_epoch { return; }
            let p = self.queue_pending.remove(&response.ticket).unwrap();
            if p.method == AgentMethod::QueueEdit {
                let emits_ready = response.result.as_ref().is_ok_and(|v| v["phase"] == "edited" && v["publishable"] == true)
                    && self.active && p.epoch == self.epoch && p.selection == self.selection;
                if !emits_ready { self.queue_edits.remove(&response.ticket); }
            }
            self.queue.update(cx, |panel, cx| panel.receive(response, cx));
            if p.method == AgentMethod::QueueEdit {
                let known = response.result.as_ref().is_ok_and(|v| {
                    v["target"] == p.params["target"] && v["runId"] == p.params["queue"]["runId"]
                        && (v["phase"] == "rejected" || (v["phase"] == "edited"
                            && self.queue.read(cx).retained_edit(response.ticket).is_some()))
                });
                let retained = self.queue.read(cx).retained_edit(response.ticket).is_some_and(|ready|
                    ready.target.wire(p.selection) == p.params["target"]
                        && Some(ready.run_id.as_str()) == p.params["queue"]["runId"].as_str());
                if retained {
                    // Positive retention retires the root unknown even when the
                    // hidden/stale response emits no Ready display event.
                    if let Some(root) = p.recovery_of { self.queue_edit_unknown.remove(&root); }
                } else if !known && p.recovery_of.is_none() {
                    self.queue_edit_unknown.insert(response.ticket, p.clone());
                }
                if self.queue.read(cx).retained_edit(response.ticket).is_none() { self.queue_edits.remove(&response.ticket); }
            }
            self.sync_queue_edit(cx);
            if self.active && p.epoch == self.epoch && p.selection == self.selection {
                self.request(AgentMethod::State, Value::Null, cx);
            }
            cx.notify(); return;
        }
        if let Some(&(method, epoch)) = self.interaction_pending.get(&response.ticket) {
            if method != response.method || epoch != response.connection_epoch { return; }
            self.interaction_pending.remove(&response.ticket);
            self.interactions.update(cx, |panel, cx| panel.receive(response, cx));
            cx.notify(); return;
        }
        let Some(pending) = self.pending.get(&response.ticket) else { return; };
        if pending.method != response.method || pending.epoch != response.connection_epoch { return; }
        let pending = self.pending.remove(&response.ticket).unwrap();
        // Acceptance is an invocation fact, independent of the current display
        // intention. Old owner epochs still have no authority over this entity.
        if let Some(receipt) = &pending.send {
            if self.epoch != receipt.epoch { return; }
            self.receive_send(receipt, &pending, response, window, cx);
            return;
        }
        if pending.retired || !self.active || response.method != pending.method
            || response.connection_epoch != pending.epoch || self.epoch != pending.epoch || self.selection != pending.selection { return; }
        match (&response.result, pending.method) {
            (Ok(value), AgentMethod::ConversationSelect) => {
                // Exact target receipt fences A→B→A and explicit null new targets.
                if value["phase"].as_str() != Some("accepted") || value["target"] != self.target.wire(self.selection) {
                    self.notice = "选择回执缺少匹配目标；发送保持关闭。".into();
                } else {
                    self.admission.selected = true;
                    if self.persistence.loaded && self.persistence.loaded_target.as_ref() != Some(&self.target.wire(self.selection)) {
                        self.persistence.needs_bind = true;
                        self.persistence.bind_target = Some(self.target.wire(self.selection));
                    }
                    self.persistence_tick(window, cx);
                    self.publish_allocation(cx);
                    self.sync_interaction_scope(cx);
                    for method in [AgentMethod::TrustGet, AgentMethod::PolicyGet, AgentMethod::State,
                        AgentMethod::Permissions, AgentMethod::Questions] {
                        let params = if matches!(method, AgentMethod::TrustGet | AgentMethod::PolicyGet) {
                            json!({"cwd":self.target.cwd})
                        } else { Value::Null };
                        self.request(method, params, cx);
                    }
                    self.notice = "会话已登记；正在读取信任与策略。".into();
                }
            },
            (Ok(value), AgentMethod::TrustGet | AgentMethod::TrustSet) => {
                self.admission.trusted = value["cwd"].as_str() == Some(self.target.cwd.as_str())
                    && value["decision"].as_str() == Some("trusted") && value.get("error").is_none();
                self.notice = if self.admission.trusted { "项目信任已确认；发送由用户手动触发。" }
                    else { "项目信任待明确批准；可查看历史，发送保持关闭。" }.into();
            },
            (Ok(value), AgentMethod::PolicyGet) => {
                self.policy = value.clone();
                self.admission.policy_ready = value["cwd"].as_str() == Some(self.target.cwd.as_str())
                    && ["read", "write", "shell", "network", "external"].iter().all(|key|
                        matches!(value["rules"][*key].as_str(), Some("allow" | "ask" | "deny")));
            },
            (Ok(value), AgentMethod::State) => {
                if let Some(source) = &pending.queue_source {
                    self.queue.update(cx, |panel, cx| { panel.apply_state_from(source, value, cx); });
                }
                self.hydrate(value, cx);
            },
            (Ok(value), AgentMethod::Permissions | AgentMethod::Questions) => {
                if let Some(receipt) = &pending.snapshot {
                    self.interactions.update(cx, |panel, cx| { panel.apply_snapshot(receipt, value, cx); });
                }
            }
            (Ok(_), AgentMethod::ConversationAbort) => {
                self.notice = "停止请求已返回；运行及远端状态以所属后端回执为准。".into();
                self.request(AgentMethod::State, Value::Null, cx);
            },

            (Err(_), _) => self.notice = "所属操作失败或结果未知；未自动重试，原草稿保留。".into(),
            _ => {},
        }
        self.sync_queue_edit(cx); cx.notify();
    }
    pub fn owns_draft_request(&self, request: &ConversationRequest) -> bool {
        self.persistence.flight.as_ref().is_some_and(|f| f.ticket == request.ticket && f.method == request.method
            && f.epoch == self.epoch && request.params["key"] == f.key.wire() && request.params["target"] == f.target)
    }
    pub fn set_local_draft_id(&mut self, id: &str) {
        if self.target.session_path.is_none() && pion_native_dev::draft_persistence::uuid_v4(id) && self.persistence.key.is_none() {
            self.persistence.key = Some(DraftKey { cwd: self.target.cwd.clone(), session_path: None, session_id: None, local_draft_id: Some(id.into()) });
        }
    }
    fn persistence_content(&self, cx: &Context<Self>) -> PersistedContent {
        let d = self.draft(cx); PersistedContent { revision: d.revision, text: d.text, attachments: d.attachment_ids, references: d.reference_ids }
    }
    /// Driven by the parent poll and explicit shutdown flush, never render. One
    /// actual request owns the lane; edits during it become the next captured save.
    pub fn persistence_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.close_freeze.frozen() || self.persistence.flight.is_some() || self.epoch == 0
            || self.session_effect_reservation.is_some() || self.admission.attempt.is_some() { return; }
        let binding = self.persistence.needs_bind && self.persistence.clear.is_none();
        if binding {
            if !self.active || !self.admission.selected { return; }
        } else {
            if self.persistence.failed { return; }
            if self.input.update(cx, |s, cx| s.marked_text_range(window, cx).is_some()) { return; }
            if self.attachments.read(cx).busy() || self.references.read(cx).busy() { return; }
        }
        if self.persistence.key.is_none() {
            if self.target.session_path.is_none() { return; }
            self.persistence.key = Some(DraftKey { cwd: self.target.cwd.clone(), session_path: self.target.session_path.clone(), session_id: self.target.session_id.clone(), local_draft_id: None });
        }
        let key = self.persistence.key.clone().unwrap();
        let captured = self.persistence_content(cx);
        let clearing = self.persistence.clear.clone();
        let (method, key, mut params) = if let Some((key, revision)) = clearing {
            (AgentMethod::DraftsClear, key.clone(), json!({"key":key.wire(),"expectedRevision":revision}))
        } else if binding {
            (AgentMethod::DraftsBind, key.clone(), json!({"key":key.wire()}))
        } else if !self.persistence.loaded {
            if !self.active || !self.admission.selected { return; }
            (AgentMethod::DraftsLoad, key.clone(), json!({"key":key.wire()}))
        } else if self.persistence.dirty(&captured) {
            (AgentMethod::DraftsSave, key.clone(), json!({"key":key.wire(),"expectedRevision":self.persistence.revision,
                "text":captured.text,"attachmentIds":captured.attachments,"referenceIds":captured.references}))
        } else { return; };
        let target = if method == AgentMethod::DraftsSave {
            let Some(target) = self.persistence.loaded_target.clone() else { return; }; target
        } else { self.target.wire(self.selection) };
        params["target"] = target.clone();
        let Some(ticket) = self.tickets.get().checked_add(1).filter(|n| *n <= 9_007_199_254_740_991) else { return; };
        if method == AgentMethod::DraftsLoad {
            let (Some(ai), Some(ri)) = (self.attachments.read(cx).intent(), self.references.read(cx).intent()) else { return; };
            self.persistence_restore = Some((ticket, ai, ri));
        }
        self.tickets.set(ticket);
        self.persistence.flight = Some(DraftFlight { ticket, epoch: self.epoch, selection: self.selection, method, key, target,
            expected_revision: params["expectedRevision"].as_u64().unwrap_or(0), captured });
        cx.emit(ConversationRequest { ticket, method, params, explicit_send: false });
    }
    pub fn draft_persistence_failed(&self) -> bool { self.persistence.failed }
    pub fn drafts_drained_app(&self, cx: &gpui::App) -> bool {
        let content = PersistedContent { revision: self.draft_revision, text: self.input.read(cx).value().to_string(),
            attachments: self.attachments.read(cx).ids(), references: self.references.read(cx).ids() };
        if self.close_freeze.frozen() {
            return self.close_freeze.matches(self.persistence.close_snapshot(content, self.epoch, self.selection));
        }
        self.persistence.drained_or_untouched(&content)
    }
    pub fn drafts_drained(&self, cx: &Context<Self>) -> bool { self.drafts_drained_app(cx) }
    fn close_mutation_pending(&self, cx: &gpui::App) -> bool {
        self.admission.attempt.is_some() || self.admission.unknown || self.session_effect_reservation.is_some()
            || self.pending.values().any(|p| matches!(p.method, AgentMethod::ConversationSend | AgentMethod::QueueSend))
            || !self.attachment_pending.is_empty() || !self.reference_pending.is_empty() || !self.queue_pending.is_empty()
            || !self.queue_edit_unknown.is_empty() || self.attachments.read(cx).busy() || self.references.read(cx).busy()
            || self.generated.read(cx).busy()
    }
    pub fn can_freeze_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // A marked range may exist without a Change event. Leave real IME input
        // enabled until commit/cancel, then save that actual final tail first.
        !self.input.update(cx, |s, cx| s.marked_text_range(window, cx).is_some())
            && !self.close_mutation_pending(cx)
            && self.persistence.close_snapshot(self.persistence_content(cx), self.epoch, self.selection).is_some()
    }
    pub fn freeze_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let composing = self.input.update(cx, |s, cx| s.marked_text_range(window, cx).is_some());
        let pending = self.close_mutation_pending(cx);
        let snapshot = self.persistence.close_snapshot(self.persistence_content(cx), self.epoch, self.selection);
        if !self.close_freeze.try_freeze(snapshot, composing, pending) { return false; }
        self.set_readonly_surface(true, cx); true
    }
    fn receive_draft(&mut self, response: &Response, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(f) = self.persistence.flight.as_ref() else { return false; };
        if f.ticket != response.ticket { return false; }
        if f.epoch != response.connection_epoch || f.method != response.method { return true; }
        let f = self.persistence.flight.take().unwrap();
        let restore = if f.method == AgentMethod::DraftsLoad { self.persistence_restore.take().filter(|(t, _, _)| *t == f.ticket) } else { None };
        let value = response.result.as_ref().ok().filter(|v| v["key"] == f.key.wire() && v["target"] == f.target
            && v["revision"].as_u64().is_some_and(|n| n <= 9_007_199_254_740_991) && v["present"].is_boolean()
            && (matches!(f.method, AgentMethod::DraftsLoad | AgentMethod::DraftsBind) || (v["revision"].as_u64() == f.expected_revision.checked_add(1)
                && v["present"] == (f.method == AgentMethod::DraftsSave))));
        let Some(v) = value else {
            if matches!(f.method, AgentMethod::DraftsSave | AgentMethod::DraftsClear) { self.persistence.uncertain = Some(f); }
            else if f.method == AgentMethod::DraftsBind { self.persistence.needs_bind = false; }
            self.persistence.failed = true;
            // An already accepted fresh selection may reconcile a retired write
            // through metadata; a failed bind itself waits for explicit retry.
            self.persistence_tick(window, cx);
            self.notice = "草稿读写失败；保留原输入与已保存源，等待明确处理。".into(); cx.notify(); return true;
        };
        let revision = v["revision"].as_u64().unwrap();
        if f.method == AgentMethod::DraftsBind {
            // Host bind reconciles an uncertain publication against its private
            // attempted snapshot. No text/chip/selection/IME mutation occurs here.
            // Hiding after a positive bind preserves this source's fact. Only
            // another actual selection of this Entity supersedes its bind intent.
            let current = self.epoch == f.epoch && self.persistence.bind_target.as_ref() == Some(&f.target);
            if !current { self.persistence.needs_bind = true; cx.notify(); return true; }
            if !self.persistence.can_bind(revision, v["present"] == true) {
                self.persistence.needs_bind = false; self.persistence.failed = true;
                self.notice = "已保存草稿发生变化；原输入保留，等待明确处理。".into(); cx.notify(); return true;
            }
            if let Some(old) = self.persistence.uncertain.take() {
                if revision == old.expected_revision.saturating_add(1) {
                    if old.method == AgentMethod::DraftsSave { self.persistence.saved = Some(old.captured); }
                    else { self.persistence.clear = None; }
                }
            }
            self.persistence.revision = revision; self.persistence.loaded_target = Some(f.target);
            self.persistence.needs_bind = false; self.persistence.failed = false;
        } else if f.method == AgentMethod::DraftsLoad {
            self.persistence.revision = revision;
            self.persistence.loaded_target = Some(f.target.clone());
            self.persistence.loaded = true;
            self.persistence.saved = f.captured.empty().then(|| f.captured.clone());
            let current = self.persistence_content(cx);
            let can_restore = v["target"] == f.target && self.epoch == f.epoch && self.selection == f.selection
                && self.active && self.admission.selected && current == f.captured && current.empty()
                && !self.input.update(cx, |s, cx| s.marked_text_range(window, cx).is_some());
            if v["present"] == true && can_restore {
                let text = v["text"].as_str().filter(|s| !s.contains('\0') && s.encode_utf16().count() <= 12_000);
                let restore = restore.filter(|(_, ai, ri)| self.attachments.read(cx).intent().as_ref() == Some(ai)
                    && self.references.read(cx).intent().as_ref() == Some(ri));
                if let (Some(text), Some((_, ai, ri))) = (text, restore) {
                    // Both panels validate the original empty scope receipt. The
                    // Node load has already re-admitted all private snapshots.
                    if self.references.read(cx).can_restore(&v["references"], &ri)
                        && self.attachments.read(cx).can_restore(&v["attachments"], &ai) {
                        // No await/event dispatch between preflight and these synchronous
                        // Entity updates; both captured scopes remain unchanged.
                        self.references.update(cx, |p, cx| { assert!(p.restore(&v["references"], &ri, cx)); });
                        self.attachments.update(cx, |p, cx| { assert!(p.restore(&v["attachments"], &ai, cx)); });
                        self.input.update(cx, |s, cx| s.set_value(text.to_owned(), window, cx));
                        self.draft_revision = self.draft_revision.saturating_add(1);
                        self.attachments.update(cx, |p, cx| p.set_draft_revision(self.draft_revision, cx));
                        self.sync_reference_trigger(window, cx);
                        self.persistence.saved = Some(self.persistence_content(cx));
                    } else { self.persistence.failed = true; }
                } else { self.persistence.failed = true; }
            } else if v["present"] == true {
                // A retired load must retain its journal source and current input.
                self.persistence.failed = true;
            }
            if self.persistence.failed { self.notice = "草稿恢复未完成；保留原输入与已保存源，请明确处理。".into(); }
        } else if f.method == AgentMethod::DraftsSave {
            self.persistence.revision = revision;
            self.persistence.saved = Some(f.captured);
        } else {
            self.persistence.revision = revision;
            self.persistence.clear = None;
            // Keep edits made while Send was pending. Clearing the saved source
            // is CAS-only; the subsequent save captures the actual newer draft.
            self.persistence.saved = Some(PersistedContent { revision: self.draft_revision, text: String::new(), attachments: vec![], references: vec![] });
            if self.target.session_path.is_some() && f.key.session_path.is_none() {
                self.persistence.key = None; self.persistence.loaded = false; self.persistence.saved = None;
                self.persistence.loaded_target = None; self.persistence.bind_target = None; self.persistence.needs_bind = false;
            } else {
                // acceptedSend retired write authority. Rebind metadata before
                // saving the next in-memory draft; never reload its text/chips.
                self.persistence.loaded_target = None;
                self.persistence.bind_target = Some(self.target.wire(self.selection));
                self.persistence.needs_bind = true;
            }
        }
        self.persistence_tick(window, cx); self.sync_queue_edit(cx); cx.notify(); true
    }
    fn publish_allocation(&mut self, cx: &mut Context<Self>) {
        if let Some(target) = self.allocation.publish(self.active) {
            cx.emit(ConversationUpdate::AllocatedTarget(target));
        }
    }
    fn receive_send(&mut self, receipt: &SendReceipt, pending: &Pending, response: &Response,
        window: &mut Window, cx: &mut Context<Self>) {
        if self.admission.attempt.as_ref() != Some(receipt) { return; }
        // Command display always wins over apparent send acceptance.
        let command = response.result.as_ref().ok().and_then(|v| v.get("command"));
        let outcome = response.result.as_ref().map(|v| crate::p4_commands::send_outcome(receipt, v)).unwrap_or(SendOutcome::Unknown);
        let draft = self.draft(cx);
        let clear = self.admission.finish(receipt, response.connection_epoch, &outcome, &draft);
        if matches!(outcome, SendOutcome::Accepted(_)) {
            if let Some(key) = self.persistence.key.clone() {
                self.persistence.clear = Some((key, self.persistence.revision));
            }
            // Node released the original snapshots after SDK acceptance. This
            // consumes only captured chips; newer attachments stay untouched.
            self.attachments.update(cx, |panel, cx| panel.commit_sent(&receipt.draft.attachment_ids, cx));
            self.references.update(cx, |panel, cx| panel.commit_sent(&receipt.draft.reference_ids, cx));
            if self.preview_id.as_ref().is_some_and(|id| receipt.draft.attachment_ids.contains(id)) {
                self.preview.update(cx, |panel, cx| panel.close(window, cx)); self.preview_id = None;
            }
        }
        if clear {
            self.image_reference_guard.clear(); self.image_reference_capture = None;
            self.input.update(cx, |s, cx| s.set_value("", window, cx));
            self.draft_revision = self.draft_revision.saturating_add(1);
            self.attachments.update(cx, |panel, cx| panel.set_draft_revision(self.draft_revision, cx));
            self.sync_reference_trigger(window, cx);
        }
        if self.allocation.bind(&mut self.target, receipt, self.epoch, &outcome) {
            self.attachments.update(cx, |panel, cx| {
                panel.adopt_same_entity(self.target.clone(), self.epoch, self.selection, cx);
            });
            self.references.update(cx, |panel, cx| {
                panel.adopt_same_entity(self.target.clone(), self.epoch, self.selection, cx);
            });
            // Allocation invalidates even a newer accepted null Select. Publish
            // immediately when active; hidden facts wait for this entity's activation.
            self.admission.selected = false;
            self.admission.trusted = false; self.admission.policy_ready = false;
            self.sync_interaction_scope(cx);
            self.publish_allocation(cx);
        }
        let display_current = receipt.displays(self.active, pending.retired, self.epoch, self.selection);
        if display_current {
            self.publish_allocation(cx);
            self.sync_interaction_scope(cx);
            if let Some(command) = command {
                self.command_notice = Some(crate::p4_commands::command_notice(command)
                    .unwrap_or_else(|| "命令回执格式待确认；草稿及附件保留。".into()));
            }
            self.notice = match &outcome {
                SendOutcome::Accepted(_) => "已接纳；等待真实消息与运行回执。",
                SendOutcome::NotSent => "后端确认尚未派发；草稿保留，请处理前置条件后手动发送。",
                SendOutcome::Unknown => "发送结果未知；草稿及本次尝试已保留，自动重发关闭。",
            }.into();
            if matches!(outcome, SendOutcome::Accepted(_)) {
                if let Ok(value) = &response.result { self.hydrate(&value["info"], cx); }
                self.request(AgentMethod::State, Value::Null, cx);
            }
        }
        self.sync_queue_edit(cx); cx.notify();
    }
    fn hydrate(&mut self, info: &Value, cx: &mut Context<Self>) {
        if !self.active || !self.admission.selected || !self.target.matches_snapshot(info) { return; }
        // HistoryPane alone owns backend/branch projection and the message viewport.
        cx.emit(ConversationUpdate::Snapshot(info.clone()));
    }
    /// Parent forwards only its current connection owner's domain events. Agent
    /// events go directly to HistoryPane; pending pushes invalidate query receipts.
    pub fn domain(&mut self, channel: &str, value: &Value, _window: &mut Window, cx: &mut Context<Self>) {
        // Hidden cards still consume their owner's complete pending pushes.
        match channel {
            "pion:agent-state" => self.hydrate(value, cx),
            "pion:agent-event" if value["type"] == "queue_update" => {
                if let Some(source) = self.queue.read(cx).capture_source() {
                    // QueuePanel independently checks _pionLive cwd/path/backend
                    // and queue revision against this captured local source.
                    self.queue.update(cx, |panel, cx| { panel.apply_event_from(&source, value, cx); });
                }
            },
            "pion:tool-permission-requests" if value.is_array() =>
                self.interactions.update(cx, |panel, cx| panel.update_permissions(value, cx)),
            "pion:extension-ui-requests" if value.is_array() =>
                self.interactions.update(cx, |panel, cx| panel.update_questions(value, cx)),
            // Global authentication requests remain outside this entity. The
            // resolver rechecks cwd/path and excludes provider-auth/secret items.
            _ => {},
        }
        cx.notify();
    }
}
impl Render for ConversationPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.palette.colors();
        let focused = self.input.focus_handle(cx).is_focused(window);
        let active = self.active && !self.readonly_surface;
        let command = crate::p4_commands::native_command(&self.input.read(cx).value());
        div().w_full().flex().flex_col().gap_2().text_color(rgb(c.text))
            .when(self.readonly_surface, |view| view.invisible())
            .capture_key_down(cx.listener(|this, _, _, cx| {
                if this.readonly_surface { cx.stop_propagation(); }
            }))
            .capture_any_mouse_down(cx.listener(|this, _, _, cx| {
                if this.readonly_surface { cx.stop_propagation(); }
            }))
            .child(self.interactions.clone())
            .child(self.queue.clone())
            .when(active && self.admission.selected && !self.admission.trusted, |view| view.child(
                div().flex().flex_col().gap_2().text_size(px(11.)).text_color(rgb(c.muted))
                    .child(format!("信任目标目录：{}", self.target.cwd))
                    .child("项目信任与工具确认属于策略层；命令沿系统用户权限执行，目录外访问仍由各项策略约束。")))
            .child(div().flex().items_center().gap_2()
                .child(theme::button("conversation-build", if self.mode == ConversationMode::Build { "构建 ✓" } else { "构建" }, self.palette)
                    .on_click(cx.listener(|this, _, _, cx| { if this.active && !this.readonly_surface { this.mode = ConversationMode::Build; cx.notify(); } })))
                .child(theme::button("conversation-plan", if self.mode == ConversationMode::Plan { "计划 ✓" } else { "计划" }, self.palette)
                    .on_click(cx.listener(|this, _, _, cx| { if this.active && !this.readonly_surface { this.mode = ConversationMode::Plan; cx.notify(); } })))
                .when(active && self.admission.selected && !self.admission.trusted, |view| view.child(
                    theme::button("conversation-trust", "批准上述目录的项目信任", self.palette)
                        .on_click(cx.listener(|this, _, _, cx| this.approve(cx)))))
                .child(theme::button("conversation-stop", "停止", self.palette)
                    .on_click(cx.listener(|this, _, _, cx| this.abort(cx)))))
            .child(self.attachments.clone())
            .child(self.references.clone())
            .child(self.generated.clone())
            .child(div().key_context(COMPOSER_CONTEXT)
                .on_action(cx.listener(Self::queue_draft))
                .child(InputBase::new("conversation-input").w_full().min_h(px(72.)).max_h(px(220.))
                .p_4().rounded(px(CARD_RADIUS)).border_1().border_color(rgb(c.border))
                .bg(rgb(c.surface)).text_color(rgb(c.text)).focused(focused)
                .accessibility_label("消息，Enter 发送，Shift+Enter 换行，Tab 入队")
                .child(Textarea::new(&self.input))))
            .child(div().flex().justify_between().items_center().gap_2()
                .child(div().text_size(px(11.)).text_color(rgb(c.muted)).child("Enter 发送 · Shift+Enter 换行 · Tab 入队"))
                .child(theme::button("conversation-send", "发送 ↑", self.palette)
                    .disabled(!active || if command { !self.command_ready() } else {
                        !self.admission.ready() || self.allocation.pending() || self.attachments.read(cx).busy()
                            || self.references.read(cx).busy() || self.preview.read(cx).is_open()
                            || !self.queue_edit_unknown.is_empty() || self.queue_pending.values().any(|p| p.method == AgentMethod::QueueEdit)
                    })
                    .on_click(cx.listener(|this, _, window, cx| {
                        // Clicking the explicit send action restores the editor's
                        // focus before applying the same IME and admission gates.
                        if this.readonly_surface { return; }
                        window.focus(&this.input.focus_handle(cx), cx); this.submit(false, window, cx);
                    }))))
            .child(div().text_size(px(11.)).text_color(rgb(c.muted)).child(self.notice.clone()))
            .when(self.persistence.loaded && self.persistence.failed, |view| view.child(
                theme::button("conversation-draft-bind", "核对草稿保存来源", self.palette)
                    .disabled(!active || !self.admission.selected || self.persistence.flight.is_some() || self.persistence.clear.is_some())
                    .on_click(cx.listener(|this, _, window, cx| {
                        // Explicit metadata retry, never replay an unconfirmed write.
                        if this.readonly_surface { return; }
                        this.persistence.needs_bind = true;
                        this.persistence.bind_target = Some(this.target.wire(this.selection));
                        this.persistence_tick(window, cx); cx.notify();
                    }))))
            .when_some(self.command_notice.clone(), |view, notice| view.child(
                div().id("conversation-command-notice").max_h(px(180.)).overflow_y_scroll().text_size(px(12.)).child(notice)))
    }
}

#[cfg(test)]
mod queue_edit_tests {
    use super::*;
    #[test]
    fn readonly_surface_allows_metadata_but_rejects_business_intentions() {
        for method in [AgentMethod::ConversationSelect, AgentMethod::State, AgentMethod::TrustGet, AgentMethod::PolicyGet,
            AgentMethod::Permissions, AgentMethod::Questions] {
            assert!(readonly_request_admitted(true, method));
        }
        for method in [AgentMethod::ConversationSend, AgentMethod::ConversationAbort,
            AgentMethod::TrustSet, AgentMethod::QueueSend, AgentMethod::GeneratedReference] {
            assert!(!readonly_request_admitted(true, method));
            assert!(readonly_request_admitted(false, method));
        }
    }
    #[test]
    fn readonly_setter_preserves_owner_and_transport_and_uses_cached_input() {
        let source = include_str!("conversation_pane.rs");
        let setter = source.split("    pub fn set_readonly_surface(").nth(1).unwrap()
            .split("    pub fn set_active(").next().unwrap();
        assert!(setter.contains("input.set_readonly(readonly, cx)"));
        assert!(setter.contains("self.sync_interaction_scope(cx)"));
        for mutation in ["set_active(", "self.active =", "self.epoch =", "self.selection =",
            "self.pending.", "self.admission.", "self.persistence.", "self.draft_revision =", "cx.new("] {
            assert!(!setter.contains(mutation), "UI setter changed owner/fact: {mutation}");
        }
        assert!(source.contains("AttachmentPanel::new(tickets.clone(), None, window, cx)"));
    }
    #[test]
    fn unknown_recovery_keeps_original_queue_and_owner_but_allows_fresh_selection() {
        let params = json!({"target":ConversationTarget::new_session("/work".into()).wire(1),
            "queue":{"backendId":"b", "revision":3, "runId":"r"}});
        let original = PanelPending { method: AgentMethod::QueueEdit, epoch: 4, selection: 1, params: params.clone(), recovery_of: None };
        let mut fresh = params.clone(); fresh["target"]["selectionRevision"] = json!(9);
        assert!(original.matches_recovery(4, &fresh));
        assert!(!original.matches_recovery(5, &fresh));
        for (key, value) in [("backendId", json!("other")), ("revision", json!(4)), ("runId", json!("other"))] {
            let mut changed = fresh.clone(); changed["queue"][key] = value;
            assert!(!original.matches_recovery(4, &changed));
        }
        fresh["target"]["cwd"] = json!("/elsewhere");
        assert!(!original.matches_recovery(4, &fresh));
    }
    #[test]
    fn reference_trigger_requires_committed_utf16_tail_cursor() {
        let text = "😀 ＠src";
        assert_eq!(composer_trigger(text, Some(7..7), false).unwrap().range, 3..7);
        assert!(composer_trigger(text, Some(6..6), false).is_none());
        assert!(composer_trigger(text, Some(3..7), false).is_none());
        assert!(composer_trigger(text, Some(7..7), true).is_none());
        assert!(composer_trigger(text, None, false).is_none());
    }
    #[test]
    fn queue_tab_requires_active_editor_focus_nonempty_draft_and_no_ime() {
        assert!(queue_tab_admitted(true, true, false, "hello", false));
        assert!(queue_tab_admitted(true, true, false, " \n", true));
        assert!(!queue_tab_admitted(true, true, false, " \n", false));
        assert!(!queue_tab_admitted(false, true, false, "hello", true));
        assert!(!queue_tab_admitted(true, false, false, "hello", true));
        assert!(!queue_tab_admitted(true, true, true, "hello", true));
    }
    #[test]
    fn real_keymap_prioritizes_scoped_queue_action_and_preserves_navigation_bindings() {
        use gpui::{KeyContext, Keymap, Keystroke};
        // Framework-shaped fallback actions, using the real GPUI key resolver.
        gpui::actions!(tab_regression, [Navigate, NavigateBack, Indent]);
        let map = Keymap::new(vec![
            KeyBinding::new("tab", Navigate, Some("Root")),
            KeyBinding::new("shift-tab", NavigateBack, Some("Root")),
            KeyBinding::new("tab", Indent, Some("Input")),
            KeyBinding::new("tab", QueueDraft, Some(QUEUE_CONTEXT)),
        ]);
        let contexts = |names: &[&str]| names.iter().map(|s| KeyContext::parse(s).unwrap()).collect::<Vec<_>>();
        let composer = contexts(&["Root", COMPOSER_CONTEXT, "Input"]);
        let tab = [Keystroke::parse("tab").unwrap()];
        let (bindings, pending) = map.bindings_for_input(&tab, &composer);
        assert!(!pending);
        assert!(bindings[0].action().as_any().is::<QueueDraft>());
        assert!(bindings[1].action().as_any().is::<Indent>());
        assert!(bindings.last().unwrap().action().as_any().is::<Navigate>());
        for stack in [contexts(&["Root"]), contexts(&["Root", "Input"]), contexts(&["Root", COMPOSER_CONTEXT])] {
            assert!(map.bindings_for_input(&tab, &stack).0.iter().all(|b| !b.action().as_any().is::<QueueDraft>()));
        }
        for key in ["shift-tab", "ctrl-tab", "alt-tab", "cmd-tab"] {
            let bindings = map.bindings_for_input(&[Keystroke::parse(key).unwrap()], &composer).0;
            assert!(bindings.iter().all(|b| !b.action().as_any().is::<QueueDraft>()));
            if key == "shift-tab" { assert!(bindings[0].action().as_any().is::<NavigateBack>()); }
        }
    }
    fn fingerprint(revision: u64, selection: u64, available: bool) -> QueueEditFingerprint {
        QueueEditFingerprint { draft: DraftReceipt { revision, text: String::new(), attachment_ids: vec![], reference_ids: vec![] },
            attachments: None, references: None, target: ConversationTarget::new_session("/work".into()), epoch: 1, selection, available }
    }
    #[test]
    fn click_clock_fences_empty_edit_empty_and_scope_aba_without_notify_churn() {
        let mut clock = QueueEditClock::default(); clock.sync(fingerprint(0, 1, true));
        let click = clock.token; clock.sync(fingerprint(0, 1, true)); assert_eq!(clock.token, click);
        clock.sync(fingerprint(1, 1, false)); clock.sync(fingerprint(2, 1, true));
        assert!(clock.token > click); let click = clock.token;
        clock.sync(fingerprint(2, 2, true)); clock.sync(fingerprint(2, 1, true)); assert!(clock.token > click);
        let click = clock.token;
        let mut with_reference = fingerprint(2, 1, true);
        with_reference.draft.reference_ids.push("new-reference".into());
        clock.sync(with_reference); clock.sync(fingerprint(2, 1, true)); assert!(clock.token > click);
        let click = clock.token; clock.sync(fingerprint(2, 1, false)); clock.sync(fingerprint(2, 1, true));
        assert!(clock.token > click);
        clock.token = u64::MAX; clock.sync(fingerprint(3, 1, true)); assert_eq!(clock.token, u64::MAX);
    }
}
