//! Session-owned interaction cards and workspace action controls.
//! Parent owns layout, live G1 admission (including read-only/hidden states), and
//! navigation indicators. All effects are emitted as intents; this entity has no transport.
use std::{cell::Cell, collections::{BTreeMap, BTreeSet}, rc::Rc, time::Instant};
use gpui::{div, prelude::*, px, rgb, AnyElement, App, Bounds, ClickEvent, Context, Element, ElementId, Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable, GlobalElementId, InspectorElementId, KeyboardButton, Keystroke, LayoutId, MouseButton, Pixels, SharedString, Window};
use gpui_base::{Button, input::{InputBase, Textarea, TextareaState}};
use pion_native_dev::{agent_wire::{validate_request, AgentMethod, AgentMode, Response}, theme::NativePalette};
use pion_ui::animation::ScalarTransition;
use crate::controls::content_glass::{surface as layer_surface, SurfaceLevel};
use crate::p4_models::panel_style::Projected;
use serde_json::{json, Value};

use crate::{backend_auth::{AuthAction, TextChallenge}, backend_models::{ModelAction, ModelSearch, ModelSearchKind, ThinkingScale}};

use crate::sidebar::pending_navigation::{PendingKind, PendingNavigation};

mod activation;
mod auth_input;
mod auth_layout;
mod button_frame;
mod command_drawer;
mod permission;
mod picker;
mod picker_motion;
mod queue_drawer;
mod surface;
#[cfg(test)]
mod tests;
mod thinking_slider;
mod workspace_buttons;

use activation::{PickerPress, PickerTarget, explicit_click, workspace_activation_key, workspace_key_down};
use auth_input::AuthEditor;
use button_frame::{ButtonFrame, Hover, HoverKey};
use picker::model_row_key;
use thinking_slider::ThinkingSlider;

pub(super) use command_drawer::{CommandDrawer, MODEL_KEYS, RESUME_KEYS};
pub(crate) use picker_motion::{DrawerPage, Presentation as DrawerPresentation};
#[cfg(all(test, target_os = "linux"))]
pub(crate) use picker_motion::headless_tests::ModelLayouts;
pub(super) use queue_drawer::{QueueButtons, QueueDrawer, status as queue_status};

const MODEL_CURSOR: &str = "backend-model-cursor";
const AUTH_SUBMIT_ID: &str = "backend-auth-submit-text";

const CUSTOM: &str = "自定义回答…";
const CARD_RADIUS: f32 = 12.;

#[derive(Clone, Copy)]
enum Surface {
    External,
    Queue(bool),
    Command(bool),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum QueueOperation { Remove, Send, Edit }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ResumeAction { Choose(usize), Cancel }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WorkspaceAction { CloneSession(u64, crate::p4_sessions::CloneChoice), Resume(u64, ResumeAction), RetrySessions, RetryHistory, EarlierHistory, LaterHistory, RefreshGates, RetryDraft, RetryDraftStart, ApproveTrust, DesktopDecision(u64, bool, &'static str), OpenModels, Model(u64, ModelAction), OpenAuth, CloseAuth, Auth(u64, AuthAction), SubmitAuthText, QueueMove(u64, u64), QueueRow(QueueOperation, u64), RecoverQueueEdit(u64) }
impl WorkspaceAction {
    pub fn is_history(self) -> bool {
        matches!(self, Self::RetryHistory | Self::EarlierHistory | Self::LaterHistory)
    }

    pub fn is_auth(self) -> bool {
        matches!(self, Self::OpenAuth | Self::CloseAuth | Self::Auth(..) | Self::SubmitAuthText)
    }

    pub fn is_desktop_decision(self) -> bool {
        matches!(self, Self::DesktopDecision(..))
    }

    pub fn is_resume(self) -> bool { matches!(self, Self::Resume(..)) }

    fn is_status_recovery(self) -> bool { self.is_history() }

    fn is_command_drawer(self) -> bool {
        self.is_status_recovery() || self.is_resume() || self.is_desktop_decision()
            || matches!(self, Self::Model(..) | Self::CloneSession(..))
    }

    fn model_row_index(self) -> Option<usize> {
        match self {
            Self::Model(_, ModelAction::Choose(index) | ModelAction::Current(index)) => Some(index),
            _ => None,
        }
    }

    fn is_model_row(self) -> bool { self.model_row_index().is_some() }

    fn is_external(self) -> bool {
        !self.is_command_drawer() && !self.is_queue()
            && !matches!(self, Self::SubmitAuthText)
    }

    pub fn is_queue(self) -> bool {
        self.queue_row_token().is_some() || matches!(self, Self::QueueMove(..) | Self::RecoverQueueEdit(..))
    }

    pub fn queue_row_token(self) -> Option<u64> {
        match self {
            Self::QueueRow(_, token) => Some(token),
            _ => None,
        }
    }

    fn checks_keyboard_press(self) -> bool {
        self.is_auth() || self.is_queue() || self.is_command_drawer() || matches!(self, Self::ApproveTrust | Self::RefreshGates | Self::RetryDraft | Self::RetryDraftStart | Self::RetrySessions | Self::OpenModels)
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct QueueRow {
    pub line: SharedString,
    pub buttons: Option<QueueButtons>,
    pub images: Vec<Option<std::sync::Arc<gpui::RenderImage>>>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct QueueDetail {
    pub status: Option<SharedString>,
    pub notice: Option<&'static str>,
    pub rows: Vec<QueueRow>,
}

impl QueueDetail {
    fn contains(&self, op: QueueOperation, token: u64) -> bool {
        self.rows.iter().any(|row| row.buttons.is_some_and(|s| s.token(op) == Some(token)))
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WorkspaceControls {
    pub revision: u64,
    pub auth_revision: u64,
    pub history_pending: bool,
    pub model_label: Option<SharedString>,
    /// The read lane can accept an explicit Refresh.
    pub model_actions_enabled: bool,
    /// Actual write admission plus a verified runtime choice projection.
    pub model_choices_enabled: bool,
    pub resume_label: Option<SharedString>,
    pub auth_label: Option<SharedString>,
    pub auth_text: Option<TextChallenge>,
    pub queue_detail: Option<QueueDetail>,
    pub actions: Vec<(WorkspaceAction, SharedString)>,
}
impl WorkspaceControls {
    fn command_actions(&self) -> impl Iterator<Item = &(WorkspaceAction, SharedString)> {
        self.actions.iter().filter(|(action, _)| action.is_command_drawer())
    }

    fn picker_open(&self) -> bool {
        self.command_actions().any(|(action, _)| matches!(action, WorkspaceAction::Model(_, ModelAction::Close)))
    }

    fn owns_thinking_scale(&self, scale: &ThinkingScale) -> bool {
        self.actions.iter().any(|(action, _)| *action == WorkspaceAction::Model(scale.token, ModelAction::Close))
    }

    fn thinking_choices_enabled(&self, scale: &ThinkingScale) -> bool {
        // The workspace gate describes real input blockers, independent of a
        // running model write. Use the scale's complete stop list, not its rows.
        self.model_choices_enabled && !scale.levels.is_empty() && self.owns_thinking_scale(scale)
    }

    fn recovery_notice(&self) -> Option<&SharedString> {
        // The lifetime marker distinguishes a picker with no actionable rows
        // from the standalone send-recovery notice.
        self.model_label.as_ref().filter(|_| !self.picker_open())
    }

    fn revision_for(&self, action: WorkspaceAction) -> u64 {
        if action.is_auth() { self.auth_revision } else { self.revision }
    }

    fn action_enabled(&self, action: WorkspaceAction) -> bool {
        match action {
            WorkspaceAction::OpenModels => true,
            WorkspaceAction::Model(_, ModelAction::Refresh) => self.model_actions_enabled,
            WorkspaceAction::Model(_, ModelAction::Choose(_) | ModelAction::Current(_)) => self.model_choices_enabled,
            _ => !(self.history_pending && action.is_history()),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct WorkspaceRequest { pub revision: u64, pub action: WorkspaceAction }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InlineReferenceAction { List, Choose(u64, usize), Cancel }

#[derive(Clone, Copy)]
pub struct InlineReferenceRequest {
    pub generation: u64,
    pub action: InlineReferenceAction,
}

#[derive(PartialEq, Eq)]
pub struct InlineReferenceControls {
    pub generation: u64,
    pub status: Option<SharedString>,
    pub actions: Vec<(InlineReferenceAction, SharedString)>,
}

impl InlineReferenceControls {
    fn present(&self) -> bool { !self.actions.is_empty() || self.status.is_some() }
}

// Deliberately lacks Debug so question answers are not printed with the intent.
pub struct InteractionRequest {
    pub ticket: u64,
    pub connection_epoch: u64,
    pub selection: u64,
    pub method: AgentMethod,
    pub params: Value,
    activation: Activation,
}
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
pub struct InteractionSnapshotReceipt { epoch: u64, kind: InteractionKind, revision: u64 }
struct Card {
    request: Value, arrival: u64, incarnation: u64, expanded: bool, custom: bool, choice: Option<String>,
    input: Option<Entity<TextareaState>>, error: Option<&'static str>,
}
#[derive(Clone, Copy, Eq, PartialEq, Ord, PartialOrd)]
struct Activation { scope_generation: u64, incarnation: u64, input_generation: u64 }
struct Pending { key: Key, incarnation: u64 }
enum Settlement { Accepted, NotDispatched, Unknown }
#[derive(Default)]
struct Model {
    scope: Option<Scope>, active: bool, scope_generation: u64, revisions: [u64; 2],
    cards: BTreeMap<Key, Card>, last_arrival: u64, pending: BTreeMap<u64, Pending>,
    closed: BTreeSet<u64>,
    navigation: PendingNavigation,
    // Keep only identity, even if a snapshot removes or replaces the card.
    unknown: BTreeSet<Key>,
}
fn field<'a>(value: &'a Value, key: &str) -> &'a str { value[key].as_str().unwrap_or("") }
fn valid_identity(value: &Value) -> bool {
    value["id"].as_str().is_some_and(|s| !s.is_empty())
        && ["cwd", "sessionPath"].into_iter().all(|key|
            value[key].as_str().is_some_and(|s| !s.is_empty() && !s.contains('\0')))
}
fn supported_question(v: &Value) -> bool {
    (v.get("secret").is_none() || v["secret"] == false)
        && (v.get("source").is_none() || v["source"] == "extension")
        && (v.get("scope").is_none() || v["scope"] == "workspace")
        && matches!(v["method"].as_str(), Some("select" | "confirm" | "input" | "editor"))
}


fn custom_allowed(v: &Value) -> bool {
    v["question"] == true && v["method"] == "select" && supported_question(v)
        && v["options"].as_array().is_some_and(|a| a.iter().any(|v| v.as_str() == Some(CUSTOM)))
}
impl Model {
    /// Only the oldest request in the visible session owns the shared panel.
    fn front(&self) -> Option<(&Key, usize)> {
        let scope = self.scope.as_ref().filter(|s| self.active && !self.closed.contains(&s.epoch))?;
        let path = scope.path.as_deref()?;
        let mut count = 0;
        let (key, _) = self.cards.iter()
            .filter(|(key, card)| key.epoch == scope.epoch && field(&card.request, "cwd") == scope.cwd
                && field(&card.request, "sessionPath") == path)
            .inspect(|_| count += 1)
            .min_by_key(|(_, card)| card.arrival)?;
        Some((key, count - 1))
    }
    fn current(&self, key: &Key, activation: Activation) -> bool {
        self.scope_generation == activation.scope_generation && self.front().is_some_and(|(front, _)| front == key)
            && self.cards[key].incarnation == activation.incarnation
    }
    fn busy(&self, key: &Key) -> bool { self.pending.values().any(|p| &p.key == key) }
    fn locked(&self, key: &Key) -> bool { self.busy(key) || self.unknown.contains(key) }
    fn snapshot(&mut self, kind: InteractionKind) -> Option<InteractionSnapshotReceipt> {
        let epoch = self.scope.as_ref()?.epoch;
        if self.closed.contains(&epoch) { return None; }
        let index = kind.index();
        self.revisions[index] = self.revisions[index].checked_add(1)?;
        Some(InteractionSnapshotReceipt { epoch, kind, revision: self.revisions[index] })
    }
    fn apply_snapshot(&mut self, receipt: &InteractionSnapshotReceipt, value: &Value) -> bool {
        // Source arrays are owner-wide. Switching the visible card scope does
        // not retire the captured source receipt; a newer push/query does.
        if self.scope.as_ref().is_none_or(|scope| scope.epoch != receipt.epoch)
            || self.closed.contains(&receipt.epoch) || !value.is_array()
            || self.revisions[receipt.kind.index()] != receipt.revision { return false; }
        let Some(next) = receipt.revision.checked_add(1) else { return false; };
        self.revisions[receipt.kind.index()] = next;
        self.ingest(receipt.kind, value)
    }
    fn ingest(&mut self, kind: InteractionKind, value: &Value) -> bool {
        let Some(scope) = &self.scope else { return false; };
        if self.closed.contains(&scope.epoch) { return false; }
        let Some(values) = value.as_array() else { return false; };
        self.navigation.replace(match kind {
            InteractionKind::Permissions => PendingKind::Permission,
            InteractionKind::Questions => PendingKind::Question,
        }, values);
        let epoch = scope.epoch;
        let incarnation = self.revisions[kind.index()];
        // The owner sends requests in creation order, including timestamp ties.
        // Count ambiguous IDs separately so UUID sorting never reorders a batch.
        let mut counts = BTreeMap::new();
        for v in values { *counts.entry(field(v, "id")).or_insert(0usize) += 1; }
        let mut present = BTreeSet::new();
        for v in values {
            let id = field(v, "id");
            if counts[id] != 1 { continue; }
            if !valid_identity(v) || (kind == InteractionKind::Questions && !supported_question(v)) { continue; }
            let key = Key { epoch, kind, id: id.to_string() };
            present.insert(key.clone());
            // Equal pushes retain the original deadline and the draft. Changed
            // details replace the card and retire its old click handlers.
            let arrival = if let Some(card) = self.cards.get(&key) {
                if &card.request == v { continue; }
                card.arrival
            } else {
                self.last_arrival += 1;
                self.last_arrival
            };
            self.cards.insert(key, Card { request: v.clone(), arrival, incarnation, expanded: true,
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
        // The current deny/allow-once and question replies all acknowledge with
        // JSON null. Only the pipe's pre-dispatch gates prove no handler ran.
        let settlement = match &response.result {
            Ok(Value::Null) => Settlement::Accepted,
            Err(code) if matches!(code.as_str(), "operation-busy" | "operation-stopping" | "operation-read-only") => Settlement::NotDispatched,
            _ => Settlement::Unknown,
        };
        self.finish(response.ticket, settlement);
        true
    }
    fn finish(&mut self, ticket: u64, settlement: Settlement) {
        let Some(p) = self.pending.remove(&ticket) else { return; };
        // The response invalidates in-flight queries for its domain even if the
        // original session is now hidden; their arrays can contain that old ID.
        if self.scope.as_ref().is_some_and(|scope| scope.epoch == p.key.epoch) {
            if let Some(next) = self.revisions[p.key.kind.index()].checked_add(1) {
                self.revisions[p.key.kind.index()] = next;
            } else { self.closed.insert(p.key.epoch); }
        }
        match settlement {
            Settlement::Accepted => {
                if self.cards.get(&p.key).is_some_and(|card| card.incarnation == p.incarnation) {
                    self.cards.remove(&p.key);
                }
            }
            Settlement::NotDispatched => {
                if let Some(card) = self.cards.get_mut(&p.key).filter(|card| card.incarnation == p.incarnation) {
                    card.error = Some("请求未发出，可重试。");
                }
            }
            Settlement::Unknown => { self.unknown.insert(p.key); }
        }
    }
}

pub struct InteractionPanel {
    model: Model,
    palette: NativePalette,
    forced_colors: bool,
    tickets: Option<Rc<Cell<u64>>>,
    hover: BTreeMap<HoverKey, Hover>,
    queue_hover: BTreeMap<HoverKey, Hover>,
    command_hover: BTreeMap<HoverKey, Hover>,
    command_generation: u64,
    other_command_generation: u64,
    picker_press: Option<(PickerTarget, PickerPress)>,
    started: Instant,
    input_generation: u64,
    controls: Option<WorkspaceControls>,
    inline_references: Option<InlineReferenceControls>,
    workspace_key_press: Option<(Activation, WorkspaceAction, KeyboardButton)>,
    resume_pointer_press: Option<(Activation, WorkspaceAction, gpui::Point<Pixels>)>,
    auth_editor: Option<AuthEditor>,
    auth_device_code: Option<SharedString>,
    auth_input_generation: u64,
    auth_pointer_press: Option<Activation>,
    auth_submit: Option<Activation>,
    clone_drawer_generation: u64,
    clone_label: Option<SharedString>,
    model_search: Option<(SharedString, ModelSearch)>,
    model_query: String,
    model_row_focus: BTreeMap<usize, FocusHandle>,
    pub(crate) picker_presentation: DrawerPresentation,
    thinking_scale: Option<ThinkingScale>,
    thinking_slider: Option<ThinkingSlider>,
    #[cfg(test)]
    headless_input: bool,
}
impl EventEmitter<InteractionRequest> for InteractionPanel {}
impl EventEmitter<WorkspaceRequest> for InteractionPanel {}
impl EventEmitter<InlineReferenceRequest> for InteractionPanel {}
impl InteractionPanel {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe_window_activation(window, |this: &mut Self, window, cx| {
            if !window.is_window_active() { this.retire_input(cx); }
            else { cx.notify(); }
        }).detach();
        cx.observe_window_visibility(window, |this: &mut Self, _, window, cx| {
            if !window.is_visible() { this.retire_input(cx); }
            else { cx.notify(); }
        }).detach();
        Self { model: Model::default(), palette: NativePalette::default(), forced_colors: false, tickets: None,
            hover: BTreeMap::new(), queue_hover: BTreeMap::new(), command_hover: BTreeMap::new(), command_generation: 0,
            other_command_generation: 0, picker_press: None,
            started: Instant::now(), input_generation: 0, controls: None, inline_references: None, workspace_key_press: None,
            resume_pointer_press: None,
            auth_editor: None, auth_device_code: None, auth_input_generation: 0, auth_pointer_press: None, auth_submit: None,
            clone_drawer_generation: 0, clone_label: None, model_search: None, model_query: String::new(),
            model_row_focus: BTreeMap::new(), picker_presentation: Default::default(), thinking_scale: None, thinking_slider: None,
            #[cfg(test)]
            headless_input: false,
        }
    }

    pub(crate) fn clone_drawer_generation(&self) -> u64 { self.clone_drawer_generation }

    pub(crate) fn set_clone_label(&mut self, label: Option<SharedString>, cx: &mut Context<Self>) {
        if self.clone_label != label { self.clone_label = label; cx.notify(); }
    }

    fn retire_clone_drawer(&mut self) {
        self.clone_drawer_generation = self.clone_drawer_generation.saturating_add(1);
    }

    pub fn set_inline_references(&mut self, controls: Option<InlineReferenceControls>, cx: &mut Context<Self>) {
        if self.inline_references != controls {
            self.inline_references = controls;
            cx.notify();
        }
    }

    pub fn set_auth_device_code(&mut self, code: Option<&str>, cx: &mut Context<Self>) {
        if self.auth_device_code.as_deref() != code {
            self.auth_device_code = code.map(|code| SharedString::from(code.to_owned()));
            cx.notify();
        }
    }

    /// Close gate for outstanding resolutions, including those in hidden sessions.
    /// An unknown settled result blocks repeat on its key while releasing this gate.
    /// Required for dispatch; deliberately no private allocator fallback. Replacement
    /// is ignored while actual RPCs remain pending; allocator stores last-issued ticket.
    pub fn set_tickets(&mut self, tickets: Rc<Cell<u64>>) {
        if self.model.pending.is_empty() { self.tickets = Some(tickets); }
    }
    pub fn set_forced_colors(&mut self, forced: bool, cx: &mut Context<Self>) {
        if self.forced_colors == forced { return; }
        self.forced_colors = forced;
        self.hover.clear();
        self.queue_hover.clear();
        self.command_hover.clear();
        cx.notify();
    }
    /// `active` requires the live interactive connection and current selected,
    /// visible conversation. Retire admission immediately on hide/switch/retire.
    pub fn set_scope(&mut self, cwd: String, session_path: Option<String>, epoch: u64, selection: u64, active: bool, cx: &mut Context<Self>) {
        let scope = Scope { cwd, path: session_path, epoch, selection };
        if self.model.scope.as_ref() == Some(&scope) && self.model.active == active { return; }
        self.model.scope = Some(scope);
        self.model.active = active;
        if let Some(controls) = &mut self.controls {
            controls.queue_detail = None;
            controls.actions.retain(|(action, _)| !action.is_queue());
        }
        self.workspace_key_press = None;
        self.hover.clear();
        self.queue_hover.clear();
        self.retire_command_drawer();
        self.suspend_picker();
        if let Some(next) = self.model.scope_generation.checked_add(1) { self.model.scope_generation = next; }
        else { self.model.closed.insert(epoch); }
        cx.notify();
    }
    pub(crate) fn pending_navigation(&self) -> &PendingNavigation { &self.model.navigation }
    pub fn snapshot_receipt(&mut self, kind: InteractionKind) -> Option<InteractionSnapshotReceipt> { self.model.snapshot(kind) }
    pub fn apply_snapshot(&mut self, receipt: &InteractionSnapshotReceipt, value: &Value, cx: &mut Context<Self>) -> bool {
        let applied = self.model.apply_snapshot(receipt, value); if applied { cx.notify(); } applied
    }
    fn push(&mut self, kind: InteractionKind, epoch: u64, value: &Value, cx: &mut Context<Self>) {
        if !value.is_array() || self.model.scope.as_ref().is_none_or(|scope| scope.epoch != epoch) { return; }
        let index = kind.index();
        if let Some(next) = self.model.revisions[index].checked_add(1) { self.model.revisions[index] = next; }
        else { self.model.closed.insert(epoch); }
        self.model.ingest(kind, value); cx.notify();
    }
    /// Forward complete pending arrays in G1 delivery order, with the event's epoch.
    pub fn update_permissions(&mut self, epoch: u64, value: &Value, cx: &mut Context<Self>) {
        self.push(InteractionKind::Permissions, epoch, value, cx);
    }
    pub fn update_questions(&mut self, epoch: u64, value: &Value, cx: &mut Context<Self>) {
        self.push(InteractionKind::Questions, epoch, value, cx);
    }
    pub fn receive(&mut self, response: &Response, cx: &mut Context<Self>) { if self.model.receive(response) { cx.notify(); } }
    /// Use only for a confirmed local rejection before dispatch, never for an
    /// unknown write or timeout. Actual G1 settlements go through `receive`.
    pub fn rejected(&mut self, ticket: u64, cx: &mut Context<Self>) {
        self.model.finish(ticket, Settlement::NotDispatched);
        cx.notify();
    }
    /// Recheck after the intent reaches the parent, before issuing the wire call.
    pub fn admits(&self, request: &InteractionRequest) -> bool {
        let Some(p) = self.model.pending.get(&request.ticket) else { return false; };
        p.key.epoch == request.connection_epoch && p.key.kind.method() == request.method
            && p.incarnation == request.activation.incarnation
            && self.input_generation != u64::MAX && self.input_generation == request.activation.input_generation
            && self.model.scope.as_ref().is_some_and(|scope| scope.selection == request.selection)
            && self.model.current(&p.key, request.activation) && self.model.cards[&p.key].expanded
            && !self.model.unknown.contains(&p.key)
    }
    /// Call only on the parent's positive connection-owner-closed receipt, never timeout.
    pub fn owner_closed(&mut self, epoch: u64, cx: &mut Context<Self>) {
        self.model.closed.insert(epoch);
        if self.model.scope.as_ref().is_some_and(|scope| scope.epoch == epoch) { self.model.navigation.retire(); }
        self.model.pending.retain(|_, p| p.key.epoch != epoch);
        self.model.cards.retain(|k, _| k.epoch != epoch);
        self.model.unknown.retain(|k| k.epoch != epoch);
        cx.notify();
    }
    fn dispatch(&mut self, key: &Key, activation: Activation, answer: Value, window: &mut Window, cx: &mut Context<Self>) {
        if !self.accepts_input(activation, window) || !self.model.current(key, activation) || self.model.locked(key) { return; }
        let card = &self.model.cards[key];
        if !card.expanded { return; }
        if let Some(input) = &card.input {
            let editable = card.custom || matches!(field(&card.request, "method"), "input" | "editor");
            if editable && input.update(cx, |s, cx| s.marked_text_range(window, cx).is_some()) { return; }
        }
        let params = match key.kind {
            InteractionKind::Permissions => {
                let Some(resolution) = answer.as_str() else { return; };
                if !matches!(resolution, "deny" | "allow-once") { return; }
                json!({"requestId":key.id,"resolution":resolution})
            },
            InteractionKind::Questions => json!({"requestId":key.id,"response":answer}),
        };
        if validate_request(AgentMode::Interactive, key.kind.method(), &params).is_err() {
            self.model.cards.get_mut(key).unwrap().error = Some("答案超出提交限制，请修改后重试。");
            cx.notify();
            return;
        }
        let Some(tickets) = &self.tickets else { return; };
        let Some(ticket) = tickets.get().checked_add(1).filter(|t| *t <= crate::agent_wire::SAFE_INTEGER) else { return; };
        if self.model.pending.contains_key(&ticket) { return; }
        let selection = self.model.scope.as_ref().unwrap().selection;
        tickets.set(ticket);
        self.model.pending.insert(ticket, Pending { key: key.clone(), incarnation: activation.incarnation });
        self.model.cards.get_mut(key).unwrap().error = None;
        cx.emit(InteractionRequest { ticket, connection_epoch: key.epoch, selection, method: key.kind.method(), params, activation });
        cx.notify();
    }
    fn submit(&mut self, key: &Key, activation: Activation, window: &mut Window, cx: &mut Context<Self>) {
        if !self.accepts_input(activation, window) || !self.model.current(key, activation) || self.model.locked(key) { return; }
        let card = &self.model.cards[key];
        if !card.expanded { return; }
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
        self.dispatch(key, activation, answer, window, cx);
    }
}
