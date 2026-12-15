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

mod auth_input;
mod auth_layout;
mod command_drawer;
mod picker_motion;
#[cfg(all(test, target_os = "linux"))]
pub(crate) use picker_motion::headless_tests::ModelLayouts;
mod permission;
mod queue_drawer;
mod thinking_slider;
use auth_input::AuthEditor;
use thinking_slider::ThinkingSlider;
pub(super) use command_drawer::{CommandDrawer, MODEL_KEYS, PickerSurface, RESUME_KEYS};
pub(super) use queue_drawer::{QueueButtons, QueueDrawer, status as queue_status};

const MODEL_CURSOR: &str = "backend-model-cursor";
const AUTH_SUBMIT_ID: &str = "backend-auth-submit-text";

const CUSTOM: &str = "自定义回答…";
const CARD_RADIUS: f32 = 12.;

type HoverKey = (Key, Activation, &'static str, usize);

#[derive(Default)]
struct Hover {
    observed: Rc<Cell<bool>>,
    hovered: bool,
    displayed: f32,
    fade: ScalarTransition,
}

impl Hover {
    fn sample(&mut self, hovered: bool, now: f64, immediate: bool) -> bool {
        if immediate {
            self.hovered = hovered;
            self.displayed = if hovered { 1. } else { 0. };
            self.fade = ScalarTransition::new(self.displayed);
            return false;
        }
        if hovered != self.hovered {
            self.fade = ScalarTransition::new(self.displayed);
            self.fade.retarget(now, if hovered { 1. } else { 0. }, if hovered { 0.160 } else { 0.085 });
            self.hovered = hovered;
        }
        self.displayed = self.fade.sample(now);
        self.fade.active(now)
    }
}

struct ButtonFrame<'a> {
    previous: BTreeMap<HoverKey, Hover>,
    current: &'a mut BTreeMap<HoverKey, Hover>,
    palette: NativePalette,
    now: f64,
    immediate: bool,
    active: bool,
    surface: Surface,
    command_generation: Option<u64>,
    animating: bool,
    panel: gpui::WeakEntity<InteractionPanel>,
}

impl ButtonFrame<'_> {
    // Share the host-clock transition with the model controls, which keep their
    // own foreground feedback and glass geometry.
    fn button(&mut self, key: &Key, activation: Activation, id: &'static str, slot: usize,
        label: impl Into<SharedString>, disabled: bool) -> Button {
        let c = self.palette.colors();
        let high_contrast = self.palette == NativePalette::Contrast;
        let label = label.into();
        let queue = matches!(self.surface, Surface::Queue(_));
        let model_card = id == "backend-model-option";
        let model_action = id == "backend-model-action";
        let model_glass = (model_card || model_action) && !high_contrast;
        let ink = if model_glass {
            if model_card { command_drawer::picker_ink(self.palette) } else { command_drawer::picker_muted(self.palette) }
        } else { rgb(c.text) };
        let focus = if model_glass { command_drawer::picker_mark(self.palette) } else { rgb(c.accent) };
        let base = if high_contrast { rgb(c.panel) } else { gpui::rgba(0) };
        // Permission and question actions share the measured request panel.
        let card_control = matches!(id, "interaction-toggle" | "deny" | "allow-once" | "choose-option"
            | "return-options" | "confirm-yes" | "confirm-no" | "submit-answer" | "cancel-answer");
        let radius = if matches!(self.surface, Surface::Command(_)) { 16. } else { 8. };
        // The outer model row keeps its layout ID. Only the Button's input
        // state is renewed, so an old press cannot release into a new token.
        let input_id = self.command_generation.filter(|_| model_card || model_action)
            .map_or_else(|| ElementId::from(id), |generation| ElementId::from((id, generation)));
        let accessible_label = if model_card { command_drawer::model_accessibility_label(&label) } else { label.clone() };
        let mut button = Button::new(input_id).accessibility_label(accessible_label)
            .h(px(32.)).px_3().rounded(px(radius)).border_0()
            .when(high_contrast, |button| button.border_1().border_color(rgb(c.border)))
            .bg(base).text_color(ink)
            .text_size(px(12.)).focus_visible(move |style| style.border_1().border_color(focus).underline())
            // Pending model rows keep their base ink and geometry. Only their
            // interaction and hover feedback are retired.
            .styles(|styles| styles.disabled(|style| style.opacity(if high_contrast || model_glass { 1. } else { 0.45 })))
            .disabled(disabled);
        button = if id == "backend-resume-choice" {
            let (name, path) = label.split_once('\n').unwrap_or((&*label, ""));
            button.w_full().min_w_0().h(px(40.)).child(div().min_w_0().w_full().flex().flex_col().items_start()
                .child(div().w_full().truncate().child(name.to_owned()))
                .child(div().w_full().truncate().text_color(rgb(c.muted)).child(path.to_owned())))
        } else if card_control {
            let title = id == "interaction-toggle";
            let emphasized = matches!(id, "allow-once" | "submit-answer" | "confirm-yes")
                || id == "choose-option" && label.starts_with('●');
            button.w_full().min_w_0().h_auto().min_h(px(40.)).py(px(6.)).justify_start().whitespace_normal()
                .text_size(px(if title { 21. } else { 18. })).line_height(px(if title { 29. } else { 26. }))
                .when(!high_contrast && emphasized, |b| b.text_color(rgb(c.accent)))
                .child(div().w_full().min_w_0().whitespace_normal().child(label))
        } else if model_card {
            command_drawer::model_card_layout(button)
        } else if model_action {
            command_drawer::model_action_layout(button).child(label)
        } else {
            button.child(label)
        };
        let surface = |button: Button, lift: f32| {
            if high_contrast || model_card || (lift == 0. && (id == "interaction-toggle" || model_action)) { return button; }
            if card_control {
                button.relative().child(SurfaceLevel::RequestRaised.button(radius, lift))
            } else {
                // Queue actions sit above the Composer, outside its replayed body.
                button.relative().child(crate::controls::content_glass::floating(radius, lift, queue))
            }
        };
        if disabled || !self.active { return surface(button, 0.); }
        button = button.cursor_pointer();
        if self.immediate || high_contrast {
            return surface(button, 0.).hover(|style| style.underline());
        }
        let key = (key.clone(), activation, id, slot);
        let mut state = self.previous.remove(&key).unwrap_or_default();
        self.animating |= state.sample(state.observed.get(), self.now, false);
        let button = surface(button, state.displayed);
        let observed = state.observed.clone();
        let panel = self.panel.clone();
        self.current.insert(key, state);
        button.on_hover(move |hovered, _, cx| {
            if observed.replace(*hovered) != *hovered {
                let _ = panel.update(cx, |_, cx| cx.notify());
            }
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum QueueOperation { Remove, Send, Edit }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ResumeAction { Choose(usize), Cancel }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WorkspaceAction { CloneSession(u64, crate::p4_sessions::CloneChoice), Resume(u64, ResumeAction), RetrySessions, RetryHistory, EarlierHistory, LaterHistory, RefreshGates, RetryDraft, ApproveTrust, DesktopDecision(u64, bool, &'static str), OpenModels, Model(u64, ModelAction), OpenAuth, CloseAuth, Auth(u64, AuthAction), SubmitAuthText, QueueMove(u64, u64), QueueRow(QueueOperation, u64), RecoverQueueEdit(u64) }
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
        self.is_auth() || self.is_queue() || self.is_command_drawer() || matches!(self, Self::ApproveTrust | Self::RefreshGates | Self::RetryDraft | Self::RetrySessions | Self::OpenModels)
    }
}

fn workspace_activation_key(stroke: &Keystroke) -> Option<KeyboardButton> {
    if stroke.modifiers.modified() || stroke.modifiers.shift || stroke.modifiers.function { return None; }
    match stroke.key.as_str() {
        "enter" => Some(KeyboardButton::Enter),
        "space" => Some(KeyboardButton::Space),
        _ => None,
    }
}

fn workspace_key_down(event: &gpui::KeyDownEvent) -> Option<KeyboardButton> {
    if event.is_held || event.prefer_character_input { return None; }
    workspace_activation_key(&event.keystroke)
}

#[cfg(test)]
mod keyboard_tests {
    use super::*;

    #[test]
    fn workspace_activation_requires_a_fresh_plain_non_ime_press() {
        let mut event = gpui::KeyDownEvent {
            keystroke: Keystroke::parse("enter").unwrap(), is_held: false, prefer_character_input: false,
        };
        assert_eq!(workspace_key_down(&event), Some(KeyboardButton::Enter));
        event.is_held = true;
        assert_eq!(workspace_key_down(&event), None);
        event.is_held = false;
        event.prefer_character_input = true;
        assert_eq!(workspace_key_down(&event), None);
        event.prefer_character_input = false;
        event.keystroke = Keystroke::parse("shift-enter").unwrap();
        assert_eq!(workspace_key_down(&event), None);
        event.keystroke = Keystroke::parse("space").unwrap();
        assert_eq!(workspace_key_down(&event), Some(KeyboardButton::Space));
    }

    #[test]
    fn recovery_actions_stay_inside_status_drawer() {
        for action in [WorkspaceAction::RetryHistory, WorkspaceAction::EarlierHistory, WorkspaceAction::LaterHistory] {
            assert!(action.is_status_recovery() && action.is_command_drawer());
            assert!(!action.is_external());
        }
    }

    #[test]
    fn auth_submit_uses_auth_revision_and_fresh_keyboard_press_rules() {
        let controls = WorkspaceControls {
            revision: 1, auth_revision: 2, history_pending: false,
            model_label: None, model_actions_enabled: false, model_choices_enabled: false,
            resume_label: None, auth_label: None, auth_text: None,
            queue_detail: None, actions: Vec::new(),
        };
        let submit = WorkspaceAction::SubmitAuthText;
        assert!(submit.is_auth() && submit.checks_keyboard_press());
        assert_eq!(controls.revision_for(submit), 2);
    }

    #[test]
    fn model_rows_keep_their_identity_and_refresh_has_its_own_gate() {
        let opening = ModelSearch { opening: 3, kind: ModelSearchKind::Model };
        let id = |opening, action| model_row_key("backend-model-option", Some(opening), action);
        assert_eq!(id(opening, ModelAction::Choose(2)), id(opening, ModelAction::Current(2)));
        assert_ne!(id(opening, ModelAction::Choose(2)), id(opening, ModelAction::Choose(3)));
        assert_ne!(id(opening, ModelAction::Choose(2)), id(ModelSearch { opening: 4, ..opening }, ModelAction::Choose(2)));

        let refresh = WorkspaceAction::Model(9, ModelAction::Refresh);
        let choose = WorkspaceAction::Model(9, ModelAction::Choose(2));
        let current = WorkspaceAction::Model(9, ModelAction::Current(0));
        let mut controls = WorkspaceControls {
            revision: 1, auth_revision: 0, history_pending: false,
            model_label: Some("选择会话模型".into()), model_actions_enabled: true, model_choices_enabled: true,
            resume_label: None, auth_label: None, auth_text: None, queue_detail: None,
            actions: vec![(refresh, "刷新".into()), (choose, "候选".into()), (current, "当前模型".into())],
        };
        assert!(controls.action_enabled(refresh) && controls.action_enabled(choose));
        assert!(controls.action_enabled(current));
        controls.model_actions_enabled = false;
        assert!(!controls.action_enabled(refresh) && controls.action_enabled(choose));
        controls.model_actions_enabled = true;
        controls.model_choices_enabled = false;
        assert!(controls.action_enabled(refresh) && !controls.action_enabled(choose));
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct QueueDetail {
    pub status: Option<SharedString>,
    pub notice: Option<&'static str>,
    pub rows: Vec<(SharedString, Option<QueueButtons>)>,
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

fn model_row_key(id: &str, opening: Option<ModelSearch>, action: ModelAction) -> String {
    // Display indices are append-only for this opening, even when a snapshot
    // removes or reselects a row. The request token is for dispatch only.
    let opening = opening.map_or(0, |search| search.opening);
    match action {
        ModelAction::Choose(index) | ModelAction::Current(index) => format!("{id}-{opening}-{index}"),
        _ => format!("{id}-{opening}"),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct WorkspaceRequest { pub revision: u64, pub action: WorkspaceAction }

#[derive(Clone, PartialEq, Eq)]
struct PickerTarget {
    request: WorkspaceRequest,
    label: SharedString,
}

impl PickerTarget {
    fn available(&self, controls: &WorkspaceControls, query: &str) -> bool {
        let action = self.request.action;
        let WorkspaceAction::Model(token, _) = action else { return false; };
        controls.revision == self.request.revision && controls.action_enabled(action)
            && controls.actions.iter().any(|(projected, _)| *projected == WorkspaceAction::Model(token, ModelAction::Close))
            && (!action.is_model_row() || command_drawer::matches_query(&self.label, query))
            && controls.actions.iter().any(|(projected, label)| *projected == action && *label == self.label)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum PickerPress { Mouse(gpui::Point<Pixels>), Key(KeyboardButton) }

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

#[test]
fn inline_reference_progress_keeps_cancel_and_failure_remains_visible() {
    let mut controls = InlineReferenceControls { generation: 1, status: None,
        actions: vec![(InlineReferenceAction::Cancel, "取消".into())] };
    assert!(controls.present());
    assert!(controls.status.is_none());
    controls.actions.clear();
    assert!(!controls.present());
    controls.status = Some("引用操作未提交 · 草稿已保留".into());
    assert!(controls.present());
}

// Match the status drawer's scroll aperture: keep the
// layout slot, but omit clipped buttons from paint, hit testing and Tab order.
struct DrawerButton {
    child: AnyElement,
    visible: Rc<Cell<bool>>,
    panel: gpui::WeakEntity<InteractionPanel>,
    hover_key: HoverKey,
    action: WorkspaceAction,
    command_generation: Option<u64>,
    needs_retire: bool,
}

impl IntoElement for DrawerButton {
    type Element = Self;
    fn into_element(self) -> Self { self }
}

impl Element for DrawerButton {
    type RequestLayoutState = ();
    type PrepaintState = bool;

    fn id(&self) -> Option<ElementId> { None }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> { None }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) -> bool {
        let visible = !window.content_mask().bounds.intersect(&bounds).is_empty();
        let was_visible = self.visible.replace(visible);
        let needs_retire = std::mem::take(&mut self.needs_retire);
        if visible {
            self.child.prepaint(window, cx);
        } else if was_visible || needs_retire {
            let panel = self.panel.clone();
            let key = self.hover_key.clone();
            let action = self.action;
            let command_generation = self.command_generation;
            cx.defer(move |cx| {
                let _ = panel.update(cx, |view, cx| {
                    if command_generation.is_some_and(|generation| generation != view.gesture_generation(action)) { return; }
                    if view.picker_press.as_ref().is_some_and(|(target, _)| target.request.action == action
                        && target.request.revision == key.1.incarnation) {
                        view.picker_press = None;
                    }
                    if view.workspace_key_press.is_some_and(|(activation, pressed, _)| activation == key.1 && pressed == action) {
                        view.workspace_key_press = None;
                    }
                    let hover = if command_generation.is_some() { &mut view.command_hover } else { &mut view.queue_hover };
                    if hover.get(&key).is_some_and(|hover| hover.hovered || hover.observed.get() || hover.displayed > 0.) {
                        hover.remove(&key);
                        cx.notify();
                    }
                });
            });
        }
        visible
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), visible: &mut bool, window: &mut Window, cx: &mut App) {
        if *visible { self.child.paint(window, cx); }
    }
}

fn explicit_click(event: &ClickEvent) -> bool {
    matches!(event, ClickEvent::Mouse(click) if click.down.button == MouseButton::Left && click.up.button == MouseButton::Left)
        || matches!(event, ClickEvent::Touch(_))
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
#[cfg(test)]
#[test]
fn pending_navigation_accepts_an_owner_snapshot_after_selection_but_fences_late_reads() {
    let mut model = Model { scope: Some(Scope { cwd: "/primary".into(), path: None, epoch: 4, selection: 1 }), ..Model::default() };
    let first = model.snapshot(InteractionKind::Permissions).unwrap();
    model.scope.as_mut().unwrap().selection += 1;
    model.scope_generation += 1;
    let background = json!([{"id":"request","cwd":"/other","sessionPath":"/sdk/background.jsonl"}]);
    assert!(model.apply_snapshot(&first, &background));
    assert_eq!(model.navigation.groups().next().unwrap().scope.cwd, "/other");
    assert!(!model.apply_snapshot(&first, &json!([])));
    let next = model.snapshot(InteractionKind::Permissions).unwrap();
    assert!(!model.apply_snapshot(&next, &json!({})));
    assert_eq!(model.navigation.groups().count(), 1);
    model.scope.as_mut().unwrap().epoch += 1;
    assert!(!model.apply_snapshot(&next, &json!([])));
}

#[test]
fn requests_advance_one_at_a_time_in_session_arrival_order() {
    use InteractionKind::{Permissions, Questions};
    let mut model = Model { active: true, scope: Some(Scope {
        cwd: "/work".into(), path: Some("/a".into()), epoch: 1, selection: 1,
    }), ..Default::default() };
    let update = |model: &mut Model, kind, values: Value| {
        let receipt = model.snapshot(kind).unwrap();
        assert!(model.apply_snapshot(&receipt, &values));
    };
    let first = json!({"id":"z", "cwd":"/work", "sessionPath":"/a", "createdAt":1});
    let second = json!({"id":"a", "cwd":"/work", "sessionPath":"/a", "createdAt":1});
    let other = json!({"id":"b", "cwd":"/work", "sessionPath":"/b"});
    let question = json!({"id":"q", "cwd":"/work", "sessionPath":"/a", "method":"confirm"});
    let front = |model: &Model| model.front().map(|(key, waiting)| (key.id.clone(), waiting));
    update(&mut model, Permissions, json!([other, first, second]));
    update(&mut model, Questions, json!([question]));
    assert_eq!(front(&model), Some(("z".into(), 2)));
    let key = model.front().unwrap().0.clone();
    let incarnation = model.cards[&key].incarnation;
    let click = Activation { scope_generation: 0, incarnation, input_generation: 0 };
    assert!(model.current(&key, click));
    assert!(!model.current(&Key { id: "a".into(), ..key.clone() }, click));
    model.cards.get_mut(&key).unwrap().expanded = false;
    update(&mut model, Permissions, json!([second, first, other]));
    model.scope.as_mut().unwrap().path = Some("/b".into());
    assert_eq!(front(&model), Some(("b".into(), 0)));
    model.scope.as_mut().unwrap().path = Some("/a".into());
    assert_eq!(front(&model), Some(("z".into(), 2)));
    assert!(!model.cards[&key].expanded);
    model.cards.get_mut(&key).unwrap().expanded = true;
    for (ticket, settlement) in [(1, Settlement::NotDispatched), (2, Settlement::Accepted)] {
        model.pending.insert(ticket, Pending { key: key.clone(), incarnation });
        assert!(model.locked(&key) && model.current(&key, click));
        model.finish(ticket, settlement);
    }
    assert!(!model.current(&key, click));
    assert_eq!(front(&model), Some(("a".into(), 1)));
    update(&mut model, Permissions, json!([other])); // Cancelled at the source.
    assert_eq!(front(&model), Some(("q".into(), 0)));
    update(&mut model, Questions, json!([]));
    assert_eq!(front(&model), None);
    assert_eq!(model.navigation.groups().count(), 1);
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
    picker_presentation: picker_motion::Presentation,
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
    pub(crate) fn set_model_search(&mut self, route: &str, search: Option<ModelSearch>, cx: &mut Context<Self>) {
        if self.model_search(route) != search || (search.is_none() && self.model_search.is_some()) {
            let switch = self.model_search(route).zip(search).is_some_and(|(old, new)| old.kind != new.kind);
            self.picker_presentation.change_page(search.filter(|_| switch).map(|page| page.kind));
            self.retire_command_drawer();
            self.model_search = search.map(|search| (SharedString::from(route.to_owned()), search));
            if !switch { self.model_query.clear(); }
            cx.notify();
        }
    }

    /// Publish together with the controls for this exact workspace selection.
    pub(crate) fn set_thinking_scale(&mut self, scale: Option<ThinkingScale>, cx: &mut Context<Self>) {
        let changed = self.thinking_scale != scale;
        let slider_changed = if let Some(scale) = &scale {
            self.thinking_slider.as_mut().is_some_and(|slider| slider.publish(scale, self.started.elapsed().as_secs_f64()))
        } else {
            self.thinking_slider.take().is_some()
        };
        if changed {
            self.picker_presentation.invalidate_copy();
            self.thinking_scale = scale;
        }
        if changed || slider_changed { cx.notify(); }
    }

    fn emit_thinking_slider(&mut self, origin: thinking_slider::Origin, position: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(controls) = &self.controls else { return; };
        let revision = controls.revision;
        let activation = Activation { scope_generation: self.model.scope_generation,
            incarnation: revision, input_generation: self.input_generation };
        if !self.accepts_input(activation, window) || cx.has_active_drag() || window.has_active_prompt()
            || gpui_base::active_focus_trap(window, cx).is_some() || self.question_composing(window, cx) { return; }
        let Some(slider) = self.thinking_slider.as_mut().filter(|slider| slider.accepts_origin(origin)) else { return; };
        let Some((action, choice)) = slider.stage_choice(position) else { return; };
        let request = WorkspaceRequest { revision, action };
        cx.notify();
        let panel = cx.weak_entity();
        // Recheck retired input at delivery, never handle or reset a gesture here.
        window.defer(cx, move |window, cx| {
            let _ = panel.update(cx, |panel, cx| {
                let eligible = panel.accepts_input(activation, window) && panel.model.scope_generation == activation.scope_generation
                    && panel.controls.as_ref().is_some_and(|controls| controls.revision == request.revision
                        && panel.thinking_scale.as_ref().is_some_and(|scale| controls.thinking_choices_enabled(scale)))
                    && !cx.has_active_drag() && !window.has_active_prompt()
                    && gpui_base::active_focus_trap(window, cx).is_none() && !panel.question_composing(window, cx);
                let Some(slider) = &mut panel.thinking_slider else { return; };
                if eligible && slider.accepts_origin(origin) {
                    // Root still owns drawer visibility and the Composer IME check.
                    cx.emit(request);
                    // Let this action reach the subscriber before a later host
                    // publication takes over its displayed choice.
                    cx.defer(move |_| choice.set(true));
                } else if slider.discard_choice(&choice) {
                    cx.notify();
                }
            });
        });
    }

    pub(super) fn model_search(&self, route: &str) -> Option<ModelSearch> {
        self.model_search.as_ref().filter(|(owner, _)| owner.as_str() == route).map(|(_, search)| *search)
    }

    pub(super) fn model_query(&self, search: ModelSearch) -> &str {
        if search.kind == ModelSearchKind::Model && self.model_search.as_ref().is_some_and(|(_, active)| *active == search) {
            &self.model_query
        } else { "" }
    }

    pub(super) fn set_model_query(&mut self, search: ModelSearch, query: &str, cx: &mut Context<Self>) {
        if self.model_search.as_ref().is_some_and(|(_, active)| *active == search) {
            let query = query.trim().to_lowercase();
            if query != self.model_query {
                self.picker_presentation.reset_results();
                self.model_query = query;
                self.retain_picker_press();
                cx.notify();
            }
        }
    }

    pub(super) fn bind_picker_scroll(&mut self, scroll: gpui::ScrollHandle) {
        self.picker_presentation.attach_scroll(scroll);
    }

    pub(super) fn advance_picker(&mut self, route: Option<&str>, visible: bool, interactive: bool, now: f64, immediate: bool) -> (bool, bool) {
        let page = route.filter(|_| visible).and_then(|route| self.model_search(route)).map(|search| search.kind);
        self.picker_presentation.advance(page, interactive, now, immediate || self.forced_colors)
    }

    pub(super) fn suspend_picker(&mut self) {
        self.picker_presentation.suspend();
        self.pause_picker_input();
    }

    pub(super) fn pause_picker_input(&mut self) {
        self.picker_presentation.retire_scroll();
        self.retire_command_projection();
        if let Some(slider) = &mut self.thinking_slider { slider.invalidate(); }
    }

    fn retire_command_drawer(&mut self) {
        self.picker_presentation.retire_scroll();
        self.retire_command_projection();
        self.model_row_focus.clear();
        self.thinking_slider = None;
    }

    fn retire_command_projection(&mut self) {
        self.command_generation = self.command_generation.saturating_add(1);
        self.picker_press = None;
        self.command_hover.clear();
        self.retire_other_command_projection();
    }

    fn retire_other_command_projection(&mut self) {
        self.other_command_generation = self.other_command_generation.saturating_add(1);
        self.resume_pointer_press = None;
        if self.workspace_key_press.is_some_and(|(_, action, _)| action.is_command_drawer()) {
            self.workspace_key_press = None;
        }
    }

    fn gesture_generation(&self, action: WorkspaceAction) -> u64 {
        if matches!(action, WorkspaceAction::Model(..)) { self.command_generation }
        else { self.other_command_generation }
    }

    fn picker_target_current(&self, target: &PickerTarget) -> bool {
        self.controls.as_ref().is_some_and(|controls| target.available(controls, &self.model_query))
    }

    fn retain_picker_press(&mut self) {
        if self.picker_press.as_ref().is_some_and(|(target, _)| !self.picker_target_current(target)) {
            self.picker_press = None;
        }
    }

    /// Explicit fold notification: the displayed opening supplies the exact
    /// selection and token, before the Composer retires its input surface.
    pub(super) fn emit_picker_close(&self, route: &str, cx: &mut Context<Self>) {
        if self.model_search(route).is_none() { return; }
        let Some(controls) = &self.controls else { return; };
        if let Some((action, _)) = controls.command_actions().find(|(action, _)| matches!(action, WorkspaceAction::Model(_, ModelAction::Close))) {
            cx.emit(WorkspaceRequest { revision: controls.revision, action: *action });
        }
    }

    pub(crate) fn clone_drawer_generation(&self) -> u64 { self.clone_drawer_generation }

    pub(crate) fn set_clone_label(&mut self, label: Option<SharedString>, cx: &mut Context<Self>) {
        if self.clone_label != label { self.clone_label = label; cx.notify(); }
    }

    fn retire_clone_drawer(&mut self) {
        self.clone_drawer_generation = self.clone_drawer_generation.saturating_add(1);
    }

    fn retire_input(&mut self, cx: &mut Context<Self>) {
        self.retire_clone_drawer();
        self.clear_auth_text(cx);
        self.set_auth_device_code(None, cx);
        // Retire old button identities without disturbing drafts or snapshot receipts.
        self.input_generation = self.input_generation.saturating_add(1);
        if let Some(queue) = self.controls.as_mut().and_then(|controls| controls.queue_detail.as_mut()) {
            for (_, slots) in &mut queue.rows {
                if let Some(slots) = slots { *slots = QueueButtons::default(); }
            }
        }
        self.workspace_key_press = None;
        self.hover.clear();
        self.queue_hover.clear();
        self.pause_picker_input();
        cx.notify();
    }
    pub fn input_generation(&self) -> u64 { self.input_generation }

    fn window_input_active(&self, window: &Window) -> bool {
        // The headless platform has no active/visible OS window. Only the
        // explicitly configured fixture substitutes those two platform bits.
        #[cfg(test)]
        if self.headless_input { return true; }
        window.is_visible() && window.is_window_active()
    }

    fn accepts_input(&self, activation: Activation, window: &Window) -> bool {
        self.input_generation != u64::MAX && activation.input_generation == self.input_generation
            && self.window_input_active(window)
    }
    fn accepts_workspace(&self, activation: Activation, request: WorkspaceRequest, window: &Window) -> bool {
        self.accepts_input(activation, window)
            && (!request.action.is_queue()
                || (self.model.active && self.model.scope_generation == activation.scope_generation))
            && (!(request.action == WorkspaceAction::OpenModels || request.action.is_command_drawer())
                || self.model.scope_generation == activation.scope_generation)
            && self.controls.as_ref().is_some_and(|current|
            current.revision_for(request.action) == request.revision && current.action_enabled(request.action)
            && if request.action == WorkspaceAction::SubmitAuthText {
                current.auth_revision != u64::MAX && self.auth_input_generation != u64::MAX
                    && self.auth_input_generation == activation.scope_generation
                    && self.auth_editor.as_ref().is_some_and(|editor| current.auth_text.as_ref() == Some(&editor.challenge))
            } else if let WorkspaceAction::QueueRow(op, token) = request.action {
                current.queue_detail.as_ref().is_some_and(|q|
                    q.rows.iter().any(|(_, slots)| slots.is_some_and(|s| s.token(op) == Some(token))))
            } else {
                current.actions.iter().any(|(action, _)| *action == request.action)
            })
    }
    pub(super) fn question_composing(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.model.cards.values().filter_map(|card| card.input.as_ref())
            .any(|input| input.focus_handle(cx).is_focused(window)
                && input.update(cx, |s, cx| s.marked_text_range(window, cx).is_some()))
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

    pub fn set_controls(&mut self, controls: Option<WorkspaceControls>, cx: &mut Context<Self>) {
        if self.controls != controls {
            self.picker_presentation.invalidate_copy();
            if self.auth_editor.as_ref().is_some_and(|editor|
                controls.as_ref().filter(|controls| controls.auth_revision != u64::MAX)
                    .and_then(|controls| controls.auth_text.as_ref()) != Some(&editor.challenge)) {
                self.clear_auth_text(cx);
            }
            if self.controls.as_ref().map(|controls| controls.auth_revision) != controls.as_ref().map(|controls| controls.auth_revision) {
                self.auth_pointer_press = None;
                self.auth_submit = None;
            }
            self.workspace_key_press = None;
            let same_selection = self.controls.as_ref().map(|controls| controls.revision)
                == controls.as_ref().map(|controls| controls.revision);
            if let (Some(scale), Some(slider)) = (&self.thinking_scale, &mut self.thinking_slider) {
                let admits = |controls: &WorkspaceControls| controls.thinking_choices_enabled(scale);
                if !controls.as_ref().is_some_and(admits) {
                    slider.invalidate();
                }
            }
            let same_picker = same_selection && self.controls.as_ref().is_some_and(WorkspaceControls::picker_open)
                && controls.as_ref().is_some_and(WorkspaceControls::picker_open);
            let other_actions = |action: &WorkspaceAction| !matches!(action, WorkspaceAction::Model(..));
            if same_picker {
                if !self.controls.iter().flat_map(WorkspaceControls::command_actions).filter(|(action, _)| other_actions(action))
                    .eq(controls.iter().flat_map(WorkspaceControls::command_actions).filter(|(action, _)| other_actions(action))) {
                    self.retire_other_command_projection();
                }
            } else if !same_selection || !self.controls.iter().flat_map(WorkspaceControls::command_actions)
                .eq(controls.iter().flat_map(WorkspaceControls::command_actions)) {
                self.retire_command_drawer();
            }
            self.controls = controls;
            self.retain_picker_press();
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
impl Render for InteractionPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_surface(None, window, cx)
    }
}

#[derive(Clone, Copy)]
enum Surface {
    External,
    Queue(bool),
    Command(bool),
}

impl InteractionPanel {
    /// The next request starts at the top; arrivals behind it keep its scroll position.
    pub(super) fn external_scroll_id(&self, window: &Window) -> Option<ElementId> {
        let arrival = match self.model.front() {
            Some((key, _)) => self.model.cards[key].arrival,
            None if self.has_external_controls(window) => 0,
            None => return None,
        };
        Some(("backend-interactions-scroll", arrival).into())
    }

    fn has_external_controls(&self, window: &Window) -> bool {
        let input_active = self.input_generation != u64::MAX && window.is_visible() && window.is_window_active();
        input_active && self.inline_references.as_ref().is_some_and(InlineReferenceControls::present)
            || self.controls.as_ref().is_some_and(|controls| {
                controls.auth_label.is_some()
                    || controls.recovery_notice().is_some()
                    || input_active && controls.auth_revision != u64::MAX && self.auth_input_generation != u64::MAX && controls.auth_text.is_some()
                    || controls.actions.iter().any(|(action, _)| action.is_external())
            })
    }

    fn render_surface(&mut self, queue: Option<bool>, window: &mut Window, cx: &mut Context<Self>) -> gpui::Div {
        self.render_for(queue.map_or(Surface::External, Surface::Queue), window, cx)
    }

    fn render_for(&mut self, surface: Surface, window: &mut Window, cx: &mut Context<Self>) -> gpui::Div {
        let external = matches!(surface, Surface::External);
        let queue_only = matches!(surface, Surface::Queue(_));
        let command_only = matches!(surface, Surface::Command(_));
        let interactive = !matches!(surface, Surface::Queue(false) | Surface::Command(false));
        let command_generation = command_only.then_some(self.command_generation);
        let other_command_generation = command_only.then_some(self.other_command_generation);
        let request = if external { self.model.front().map(|(key, waiting)| (key.clone(), waiting)) } else { None };
        if external && request.is_none() && !self.has_external_controls(window) {
            self.hover.clear();
            return div();
        }
        let palette = if self.forced_colors { NativePalette::Contrast } else { self.palette };
        let c = palette.colors();
        let scope_generation = self.model.scope_generation;
        let input_generation = self.input_generation;
        let input_active = input_generation != u64::MAX && self.window_input_active(window);
        if external && input_active && self.auth_input_generation != u64::MAX && self.auth_editor.is_none()
            && let Some(challenge) = self.controls.as_ref().filter(|controls| controls.auth_revision != u64::MAX)
                .and_then(|controls| controls.auth_text.clone()) {
            self.auth_editor = Some(AuthEditor::new(challenge, window, cx));
        }
        let scale = self.thinking_scale.as_ref().filter(|scale| !scale.levels.is_empty()
            && self.controls.as_ref().is_some_and(|controls| controls.owns_thinking_scale(scale)));
        let thinking = scale.is_some() || self.model_search.as_ref()
            .is_some_and(|(_, search)| search.kind == ModelSearchKind::Thinking);
        let now = self.started.elapsed().as_secs_f64();
        let slider = if command_only {
            if let Some(scale) = scale {
                let enabled = interactive && input_active && self.command_generation != u64::MAX
                    && self.controls.as_ref().is_some_and(|controls| controls.thinking_choices_enabled(scale));
                let slider = self.thinking_slider.get_or_insert_with(|| ThinkingSlider::new(scale.clone(), self.command_generation, enabled, cx));
                slider.reproject(scale, enabled, cx);
                Some(slider.render(palette, now, self.picker_presentation.slider_space, window, cx))
            } else {
                self.thinking_slider = None;
                None
            }
        } else { None };
        let picker_open = command_only && self.controls.as_ref().is_some_and(WorkspaceControls::picker_open);
        let cards = picker_open.then(|| {
            let page = if thinking { ModelSearchKind::Thinking } else { ModelSearchKind::Model };
            self.picker_presentation.capture(page, self.controls.as_ref().unwrap(), &self.model_query, scale)
        });
        let model_search = self.model_search.as_ref().map(|(_, search)| *search);
        let cursor = self.picker_presentation.cursor;
        let auth_input_generation = self.auth_input_generation;
        let has_tickets = self.tickets.is_some();
        let hover = match surface {
            Surface::External => &mut self.hover,
            Surface::Queue(_) => &mut self.queue_hover,
            Surface::Command(_) => &mut self.command_hover,
        };
        let mut buttons = ButtonFrame {
            previous: std::mem::take(hover), current: hover,
            palette, now, immediate: cx.reduce_motion(),
            active: input_active && interactive, surface, command_generation, animating: false, panel: cx.weak_entity(),
        };
        let mut panel = div().w_full().flex().flex_col().gap_2();
        if let Some(controls) = &self.controls {
            let key = Key { epoch: 0, kind: InteractionKind::Permissions, id: "workspace".into() };
            let mut actions = div().id("backend-workspace-controls").flex().flex_wrap().gap_2();
            let mut has_actions = false;
            let mut commands = command_drawer::Body::default();
            let mut queue_actions = div().id("backend-queue-controls").flex().flex_wrap().gap_2();
            let mut has_queue = false;
            let queue_key = key.clone();
            let mut auth_layout = auth_layout::Layout::default();
            let auth_submit = (external && input_active && self.auth_editor.is_some()).then(||
                (WorkspaceAction::SubmitAuthText, SharedString::from("提交本次认证回复")));
            let build_button = move |buttons: &mut ButtonFrame<'_>, action: &WorkspaceAction, label: &SharedString,
                revision: u64, disabled: bool, focus: Option<&FocusHandle>, window: &mut Window, cx: &mut Context<Self>| {
                let auth = action.is_auth();
                let submit_text = *action == WorkspaceAction::SubmitAuthText;
                let check_ime = auth || action.is_queue() || action.is_command_drawer();
                let request = WorkspaceRequest { revision, action: *action };
                let picker_target = matches!(action, WorkspaceAction::Model(..))
                    .then(|| PickerTarget { request, label: label.clone() });
                let command_generation = if picker_target.is_some() { command_generation } else { other_command_generation };
                let disabled = disabled || command_generation == Some(u64::MAX);
                let activation = Activation { scope_generation: if submit_text { auth_input_generation } else if auth { 0 } else { scope_generation },
                    incarnation: request.revision, input_generation };
                let id = match action {
                    WorkspaceAction::RetrySessions => "backend-retry-sessions", WorkspaceAction::RetryHistory => "backend-retry-history",
                    WorkspaceAction::EarlierHistory => "backend-earlier-history", WorkspaceAction::LaterHistory => "backend-later-history",
                    WorkspaceAction::RefreshGates => "backend-gates",
                    WorkspaceAction::RetryDraft => "backend-draft-retry",
                    WorkspaceAction::CloneSession(..) => "backend-slash-clone-action",
                    WorkspaceAction::ApproveTrust => "backend-trust",
                    WorkspaceAction::DesktopDecision(_, yes, _) => if *yes { "desktop-accept" } else { "desktop-cancel" },

                    WorkspaceAction::OpenModels => "backend-open-models",
                    WorkspaceAction::Model(_, ModelAction::Choose(_) | ModelAction::Current(_)) => "backend-model-option",
                    WorkspaceAction::Model(..) => "backend-model-action",
                    WorkspaceAction::Resume(_, ResumeAction::Choose(_)) => "backend-resume-choice",
                    WorkspaceAction::Resume(_, ResumeAction::Cancel) => "backend-resume-cancel",
                    WorkspaceAction::OpenAuth => "backend-open-auth",
                    WorkspaceAction::CloseAuth => "backend-close-auth",
                    WorkspaceAction::Auth(..) => "backend-auth-action",
                    WorkspaceAction::SubmitAuthText => AUTH_SUBMIT_ID,
                    WorkspaceAction::QueueMove(..) => unreachable!("drop only"),

                    WorkspaceAction::QueueRow(op, _) => op.id(),
                    WorkspaceAction::RecoverQueueEdit(_) => "backend-queue-edit-recover",
                };
                let row_token = action.queue_row_token();
                let button_key = Key { id: match *action {
                    WorkspaceAction::Resume(token, action) => format!("{id}-{token}-{action:?}"),
                    WorkspaceAction::CloneSession(token, action) => format!("{id}-{token}-{action:?}"),
                    WorkspaceAction::Model(_, action) => model_row_key(id, model_search, action),
                    WorkspaceAction::Auth(token, action) => format!("{id}-{token}-{action:?}"),
                    WorkspaceAction::RecoverQueueEdit(token) | WorkspaceAction::DesktopDecision(token, ..) => format!("{id}-{token}"),
                    _ => row_token.map_or_else(|| id.to_owned(), |token| format!("{id}-{token}")),
                }, ..key.clone() };
                let hover_button_key = picker_target.as_ref().map(|target| Key {
                    id: format!("{}-{:?}-{}", button_key.id, target.request.action, target.label), ..key.clone()
                });
                let current_model = matches!(action, WorkspaceAction::Model(_, ModelAction::Current(_)));
                let checked_key = action.checks_keyboard_press();
                let visible = Rc::new(Cell::new(external));
                let press_visible = visible.clone();
                let click_visible = visible.clone();
                let key_target = picker_target.clone();
                let pointer_target = picker_target.clone();
                let button = if auth {
                    auth_layout::button(*action, &button_key.id, label, revision, !disabled, palette, window, cx)
                } else {
                    buttons.button(hover_button_key.as_ref().unwrap_or(&button_key), activation, id, 0, label.clone(), disabled)
                };
                let button = button.when_some(focus, |button, focus| button.track_focus(focus))
                    .when(id == "backend-model-option", |button| {
                        let hint = command_drawer::model_accessibility_label(label);
                        button.child(command_drawer::model_card_content(label, palette, current_model))
                            .tooltip(move |_, cx| cx.new(|_| crate::controls::StatusHint(hint.clone(), palette == NativePalette::Contrast)).into())
                    })
                    .when(current_model, |button| button.aria_selected(true)
                        .when(palette == NativePalette::Contrast, |button| button.bg(rgb(c.raised)))
                        .styles(|styles| styles.disabled(|style| style.opacity(1.))))
                    .when(checked_key, |button| button
                        // GPUI Button still owns the focused down/up conversion. This
                        // witness rejects repeats and character-input (IME) keydowns.
                        .capture_key_down(cx.listener(move |this, event: &gpui::KeyDownEvent, window, cx| {
                            this.workspace_key_press = None;
                            if matches!(this.picker_press, Some((_, PickerPress::Key(_)))) { this.picker_press = None; }
                            if let Some(key) = workspace_key_down(event)
                                && !disabled && press_visible.get() && !window.default_prevented() && (auth || this.model.scope_generation == activation.scope_generation)
                                && command_generation.is_none_or(|generation| generation == this.gesture_generation(request.action))
                                && key_target.as_ref().is_none_or(|target| this.picker_target_current(target))
                                && this.accepts_workspace(activation, request, window)
                                && gpui_base::active_focus_trap(window, cx).is_none()
                                && (!check_ime || !this.question_composing(window, cx))
                                && (!submit_text || this.auth_submit_ready(activation, request, window, cx)) {
                                if let Some(target) = &key_target { this.picker_press = Some((target.clone(), PickerPress::Key(key))); }
                                else { this.workspace_key_press = Some((activation, request.action, key)); }
                            }
                        }))
                        .capture_key_up(cx.listener(move |this, event: &gpui::KeyUpEvent, _, _| {
                            if workspace_activation_key(&event.keystroke).is_none() {
                                this.workspace_key_press = None;
                                if matches!(this.picker_press, Some((_, PickerPress::Key(_)))) { this.picker_press = None; }
                            }
                        })));
                let button = button.when(submit_text, |button| button
                    // Capture before the button can take focus and end the editor's IME session.
                    .capture_any_mouse_down(cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                        this.auth_pointer_press = (event.button == MouseButton::Left && !window.default_prevented()
                            && this.auth_submit_ready(activation, request, window, cx)).then_some(activation);
                    })));
                let pointer_visible = click_visible.clone();
                let button = button.when_some(pointer_target, |button, target| button
                    .capture_any_mouse_down(cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                        // The host captures the Composer IME gate before this listener.
                        this.picker_press = (event.button == MouseButton::Left && !disabled && pointer_visible.get()
                            && command_generation == Some(this.command_generation) && this.accepts_workspace(activation, request, window)
                            && this.picker_target_current(&target) && gpui_base::active_focus_trap(window, cx).is_none()
                            && !this.question_composing(window, cx))
                            .then(|| (target.clone(), PickerPress::Mouse(event.position)));
                    })));
                let resume = action.is_resume();
                let resume_visible = click_visible.clone();
                let button = button.when(resume, |button| button
                    .capture_any_mouse_down(cx.listener(move |this, event: &gpui::MouseDownEvent, window, _| {
                        // The drawer shell handles preedit before this capture.
                        this.resume_pointer_press = (event.button == MouseButton::Left && !disabled
                            && resume_visible.get() && command_generation == Some(this.other_command_generation)
                            && this.accepts_workspace(activation, request, window))
                            .then_some((activation, request.action, event.position));
                    })));
                let button = button.on_click(cx.listener(move |this, event, window, cx| {
                    let picker_key = if let Some(target) = &picker_target {
                        let press = match event {
                            ClickEvent::Mouse(click) => Some(PickerPress::Mouse(click.down.position)),
                            ClickEvent::Keyboard(click) => Some(PickerPress::Key(click.button)),
                            ClickEvent::Touch(_) => None, // GPUI's recognized tap is already complete.
                        };
                        let captured = this.picker_press.take();
                        if press.is_some_and(|press| captured.as_ref().is_none_or(|(old, input)| old != target || *input != press))
                            || !this.picker_target_current(target) { return; }
                        true
                    } else { false };
                    if resume {
                        let press = this.resume_pointer_press.take();
                        if let ClickEvent::Mouse(click) = event
                            && press != Some((activation, request.action, click.down.position)) { return; }
                    }
                    let press = this.workspace_key_press.take();
                    let pointer = this.auth_pointer_press.take();
                    let clicked = explicit_click(event) || match event {
                        ClickEvent::Keyboard(click) if checked_key => {
                            (picker_key || press == Some((activation, request.action, click.button)))
                                && (auth || this.model.scope_generation == activation.scope_generation)
                                && gpui_base::active_focus_trap(window, cx).is_none()
                        }
                        ClickEvent::Keyboard(_) => request.action.is_history(),
                        _ => false,
                    };
                    // Root rechecks workspace visibility, chooser and composer IME
                    // before forwarding the same intent as a pointer activation.
                    if !disabled && clicked && click_visible.get() && this.accepts_workspace(activation, request, window)
                        && command_generation.is_none_or(|generation| generation == this.gesture_generation(request.action)
                            && gpui_base::active_focus_trap(window, cx).is_none())
                        && (!check_ime || !this.question_composing(window, cx)) {
                        if submit_text {
                            if (matches!(event, ClickEvent::Keyboard(_))
                                || matches!(event, ClickEvent::Mouse(_)) && pointer == Some(activation))
                                && this.auth_submit_ready(activation, request, window, cx) {
                                this.emit_auth_submit(activation, request, cx);
                            }
                        } else {
                            if matches!(request.action, WorkspaceAction::CloseAuth | WorkspaceAction::Auth(_, AuthAction::Cancel)) {
                                this.clear_auth_text(cx);
                            }
                            cx.emit(request);
                        }
                    }
                }));
                let button_id = if submit_text {
                    format!("{}-{}-{input_generation}-{auth_input_generation}", button_key.id, request.revision)
                } else if auth {
                    format!("{}-{}-{input_generation}", button_key.id, request.revision)
                } else if matches!(action, WorkspaceAction::Model(..)) {
                    format!("{}-{}-{scope_generation}-{input_generation}", button_key.id, request.revision)
                } else if let Some(generation) = command_generation {
                    format!("{}-{}-{scope_generation}-{input_generation}-{generation}", button_key.id, request.revision)
                } else {
                    format!("{}-{}", button_key.id, request.revision)
                };
                let hover_key = (hover_button_key.unwrap_or(button_key), activation, id, 0);
                let child = div().id(button_id).when(id == "backend-model-option", |row| {
                    row.relative().min_w_0().size_full().when(palette != NativePalette::Contrast, |row| {
                        let lift = buttons.current.get(&hover_key).map_or(0., |hover| hover.displayed);
                        row.child(command_drawer::model_glass(lift))
                    })
                }).child(button).when(id == "backend-model-option" && buttons.active, |row| {
                    let selected = cursor.is_some() && action.model_row_index() == cursor;
                    let key = (hover_key.0.clone(), activation, MODEL_CURSOR, 0);
                    let previous = buttons.previous.remove(&key);
                    if !selected && previous.is_none() { return row; }
                    let mut light = previous.unwrap_or_default();
                    let moving = light.sample(selected, buttons.now, buttons.immediate || palette == NativePalette::Contrast);
                    if !selected && !moving { return row; }
                    buttons.animating |= moving;
                    let gain = light.displayed;
                    buttons.current.insert(key, light);
                    row.child(command_drawer::keyboard_ring(palette, selected, gain))
                });
                let needs_retire = buttons.current.get(&hover_key)
                    .is_some_and(|hover| hover.hovered || hover.observed.get() || hover.displayed > 0.);
                DrawerButton {
                    child: Projected(child).into_any_element(), visible, panel: cx.weak_entity(), hover_key,
                    action: *action, command_generation, needs_retire,
                }
            };
            let blocked = !interactive || command_only && (!input_active || command_generation == Some(u64::MAX));
            for (action, label) in controls.actions.iter().filter(|(action, _)| match surface {
                Surface::External => action.is_external(),
                Surface::Queue(_) => action.is_queue(),
                Surface::Command(_) => action.is_command_drawer() && !action.is_model_row()
                    && !matches!(action, WorkspaceAction::Model(_, ModelAction::Close)),
            }).chain(auth_submit.iter()) {
                let mut button = build_button(&mut buttons, action, label, controls.revision_for(*action),
                    blocked || !controls.action_enabled(*action), None, window, cx);
                if !external {
                    button.needs_retire |= self.workspace_key_press.is_some_and(|(a, pressed, _)| a == button.hover_key.1 && pressed == *action)
                        || self.picker_press.as_ref().is_some_and(|(target, _)| target.request.action == *action);
                    if command_only {
                        commands.push(*action, button.into_any_element());
                    } else {
                        has_queue = true;
                        queue_actions = queue_actions.child(button);
                    }
                } else if action.is_auth() {
                    auth_layout.push(*action, label, button.child);
                } else {
                    has_actions = true;
                    actions = actions.child(button.child);
                }
            }
            if command_only {
                if buttons.animating { window.request_animation_frame(); }
                let choices = cards.map(|cards| {
                    let revision = controls.revision;
                    let immediate = buttons.immediate;
                    let active = buttons.active;
                    let panel = buttons.panel.clone();
                    // The eager header and lazy band share the existing hover map.
                    // Offscreen models never sample or retain a hover transition.
                    let mut previous = std::mem::take(&mut buttons.previous);
                    previous.retain(|(_, _, id, _), _| matches!(*id, "backend-model-option" | MODEL_CURSOR));
                    command_drawer::model_band(cards, move |rows, grid, window, cx| {
                        panel.update(cx, |panel, cx| {
                            if command_generation != Some(panel.command_generation) { return Vec::new(); }
                            let Some(controls) = &panel.controls else { return Vec::new(); };
                            if panel.picker_press.as_ref().is_some_and(|(target, _)| target.request.action.is_model_row()
                                && (!active || !rows.iter().any(|(action, label)| *action == target.request.action && *label == target.label))) {
                                panel.picker_press = None;
                            }
                            panel.picker_presentation.measure_grid(grid);
                            let focuses = &mut panel.model_row_focus;
                            let mut focus = std::mem::take(focuses);
                            let mut buttons = ButtonFrame { previous: std::mem::take(&mut previous), current: &mut panel.command_hover,
                                palette, now, immediate, active, surface, command_generation,
                                animating: false, panel: cx.weak_entity() };
                            let children = rows.iter().map(|(action, label)| {
                                let index = action.model_row_index().unwrap();
                                let handle = focus.remove(&index).unwrap_or_else(|| cx.focus_handle());
                                let disabled = blocked || !controls.action_enabled(*action);
                                let button = build_button(&mut buttons, action, label, revision, disabled, Some(&handle), window, cx);
                                focuses.insert(index, handle);
                                button.into_any_element()
                            }).collect();
                            if buttons.animating { window.request_animation_frame(); }
                            // Keep the focused handle alive when scrolled out, as
                            // before, without registering a clipped input target.
                            focuses.extend(focus.into_iter().filter(|(_, handle)| handle.is_focused(window)));
                            children
                        }).unwrap_or_default()
                    }).into_any_element()
                });
                return commands.render(controls, self.clone_label.as_ref(), palette, interactive, choices, slider, &self.picker_presentation);
            }
            if queue_only {
                let revision = controls.revision;
                let activation = Activation { scope_generation, input_generation, incarnation: revision };
                let body = queue_drawer::body(controls, has_queue.then_some(queue_actions), palette, interactive && input_active, cx,
                    |i, op, token, label, cx| {
                        let Some(token) = token else {
                            let button = buttons.button(&queue_key, activation, op.id(), i, label, true);
                            return Projected(div().id((op.id(), i)).child(button).into_any_element()).into_any_element();
                        };
                        let action = WorkspaceAction::QueueRow(op, token);
                        let mut button = build_button(&mut buttons, &action, &label, revision, blocked, None, window, cx);
                        button.needs_retire |= self.workspace_key_press.is_some_and(|(a, pressed, _)|
                            a == button.hover_key.1 && pressed == action);
                        button.into_any_element()
                    });
                if buttons.animating { window.request_animation_frame(); }
                return body;
            }
            if let Some(label) = controls.recovery_notice() {
                panel = panel.child(div().text_size(px(12.)).text_color(rgb(c.text)).child(label.clone()));
            }
            let code = self.auth_device_code.as_ref().filter(|_| input_active && controls.auth_label.is_some());
            panel = panel.children(auth_layout.render(controls.auth_label.as_ref(), code, self.auth_editor.as_ref(), palette, cx));
            if has_actions { panel = panel.child(actions); }
        }
        if !external { return panel; }
        if let Some(controls) = self.inline_references.as_ref().filter(|r| input_active && r.present()) {
            let generation = controls.generation;
            let key = Key { epoch: 0, kind: InteractionKind::Permissions, id: "inline-reference".into() };
            let activation = Activation { scope_generation, incarnation: generation, input_generation };
            let mut references = div().id("backend-inline-references").w_full().flex().flex_col().gap_1();
            if let Some(status) = &controls.status {
                references = references.child(div().text_size(px(12.)).text_color(rgb(c.text)).child(status.clone()));
            }
            for (slot, (action, label)) in controls.actions.iter().enumerate() {
                let action = *action;
                let id = match action {
                    InlineReferenceAction::List => "reference-list",
                    InlineReferenceAction::Choose(..) => "reference-candidate",
                    InlineReferenceAction::Cancel => "reference-cancel",
                };
                let button = buttons.button(&key, activation, id, slot, label.clone(), false)
                    .focusable(false).tab_stop(false)
                    // Keep the open editor's caret and IME owner. The panel is pointer-only.
                    .on_click(cx.listener(move |this, event, window, cx| {
                        if explicit_click(event) && this.accepts_input(activation, window)
                            && this.model.scope_generation == scope_generation
                            && this.inline_references.as_ref().is_some_and(|current| current.generation == generation
                                && current.actions.iter().any(|(available, _)| *available == action))
                        {
                            cx.emit(InlineReferenceRequest { generation, action });
                        }
                    }));
                references = references.child(div().id(format!("{id}-{generation}-{slot}")).min_w_0().overflow_hidden().child(Projected(button)));
            }
            panel = panel.child(references);
        }
        for (key, waiting) in request.into_iter() {
            let busy = self.model.busy(&key);
            let unknown = self.model.unknown.contains(&key);
            let locked = busy || unknown || !input_active;
            let card = self.model.cards.get_mut(&key).unwrap();
            let activation = Activation { scope_generation, incarnation: card.incarnation, input_generation };
            let v = &card.request;
            let editable = key.kind == InteractionKind::Questions && (card.custom || matches!(field(v, "method"), "input" | "editor"));
            if editable && card.input.is_none() {
                let prefill = field(v, "prefill").to_string();
                let placeholder = if card.custom { "输入自定义回答…" } else { field(v, "placeholder") }.to_string();
                card.input = Some(cx.new(|cx| TextareaState::new(window, cx).default_value(prefill).placeholder(placeholder).auto_grow(2, 6).submit_on_enter(false)));
            }
            let (mut title, body) = match key.kind {
                InteractionKind::Permissions => permission::copy(v),
                InteractionKind::Questions => (field(v, "title").to_owned(), field(v, "message").to_owned()),
            };
            if waiting > 0 { title.push_str(&format!(" · 另有 {waiting} 项")); }
            let toggle = key.clone();
            let escape = key.clone();
            let mut view = div().id(format!("interaction-card-{}-{:?}-{}-{}-{scope_generation}-{input_generation}", key.epoch, key.kind, key.id, card.incarnation)).w_full().flex().flex_col().min_w_0().gap(px(6.)).p(px(16.)).text_size(px(18.)).line_height(px(26.))
                .relative().rounded(px(CARD_RADIUS)).text_color(rgb(c.text))
                .when(palette == NativePalette::Contrast, |d| d.bg(rgb(c.panel)).border_1().border_color(rgb(c.border)))
                .on_key_down(cx.listener(move |this, event: &gpui::KeyDownEvent, window, cx| {
                    if event.keystroke.key == "escape" && this.accepts_input(activation, window)
                        && this.model.current(&escape, activation) && this.model.cards[&escape].expanded {
                        let card = this.model.cards.get_mut(&escape).unwrap();
                        if let Some(input) = card.input.as_ref().filter(|input| input.focus_handle(cx).is_focused(window)) {
                            if input.update(cx, |s, cx| s.marked_text_range(window, cx).is_some()) { return; }
                            window.blur(cx);
                        }
                        card.expanded = false;
                        cx.stop_propagation(); cx.notify();
                    }
                }))
                .child(buttons.button(&key, activation, "interaction-toggle", 0, format!("{}  {}", if card.expanded { "▾" } else { "▸" }, title), !input_active).map(Projected)
                    .on_click(cx.listener(move |this, event, window, cx| {
                        if !crate::controls::primary_activation(event) || !this.accepts_input(activation, window)
                            || !this.model.current(&toggle, activation) { return; }
                        let card = this.model.cards.get_mut(&toggle).unwrap();
                        if card.expanded && card.input.as_ref().is_some_and(|input| input.focus_handle(cx).is_focused(window)) {
                            window.blur(cx);
                        }
                        card.expanded = !card.expanded;
                        cx.notify();
                    })));
            if unknown { view = view.child(div().text_color(rgb(c.warm)).child("提交结果未确认；此请求已禁止重复提交。")); }
            if let Some(error) = card.error.filter(|_| !unknown) { view = view.child(div().text_color(rgb(c.warm)).child(error)); }
            if !card.expanded { panel = panel.child(view); continue; }
            if !body.trim().is_empty() {
                view = view.child(div().w_full().min_w_0().px_3().py_1().whitespace_normal().child(body));
            }
            if let Some(deadline) = v.get("timeoutAt").and_then(Value::as_i64) {
                let time = chrono::DateTime::from_timestamp_millis(deadline)
                    .map(|time| time.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M:%S").to_string())
                    .unwrap_or_else(|| deadline.to_string());
                view = view.child(div().px_3().text_size(px(15.)).line_height(px(22.)).text_color(rgb(c.muted))
                    .child(format!("截止 {time}")));
            }
            let mut actions = crate::p4_models::panel_style::actions().w_full();
            let slot = |button: Projected<Button>| div().min_w_0().flex_basis(px(112.)).flex_grow(1.).child(button);
            if key.kind == InteractionKind::Permissions {
                let risks = permission::risks(v);
                if !risks.is_empty() {
                    view = view.child(div().px_3().text_color(rgb(c.warm)).child(risks));
                }
                for (label, resolution) in [("拒绝", "deny"), ("允许一次", "allow-once")] {
                    let k = key.clone();
                    let button = buttons.button(&key, activation, resolution, 0, label, locked || !has_tickets).map(Projected)
                        .on_click(cx.listener(move |this, event, window, cx| {
                            if explicit_click(event) { this.dispatch(&k, activation, json!(resolution), window, cx); }
                        }));
                    actions = actions.child(slot(button));
                }
                view = view.child(actions);
            } else {
                if field(v, "method") == "select" && !card.custom {
                    if let Some(options) = v["options"].as_array() { for (index, option) in options.iter().filter_map(Value::as_str).enumerate() {
                        let k = key.clone(); let choice = option.to_string();
                        let label = format!("{} {}", if card.choice.as_deref() == Some(option) { "●" } else { "○" }, option);
                        view = view.child(div().id(format!("interaction-option-{index}")).child(buttons.button(&key, activation, "choose-option", index, label, locked).map(Projected)
                            .on_click(cx.listener(move |this, event, window, cx| {
                                if !crate::controls::primary_activation(event) || !this.accepts_input(activation, window)
                                    || !this.model.current(&k, activation) || this.model.locked(&k) { return; }
                                if let Some(card) = this.model.cards.get_mut(&k).filter(|card| card.expanded && !card.custom) {
                                    if choice == CUSTOM && custom_allowed(&card.request) { card.custom = true; } else { card.choice = Some(choice.clone()); }
                                }
                                cx.notify();
                            }))));
                    } }
                }
                if editable { if let Some(input) = &card.input {
                    let contrast = palette == NativePalette::Contrast;
                    view = view.child(InputBase::new("interaction-answer").relative().w_full().p_2().rounded(px(8.)).border_0()
                        .when(contrast, |field| field.bg(rgb(c.surface)).border_1().border_color(rgb(c.border)))
                        .when(!contrast, |field| field.child(layer_surface(SurfaceLevel::RequestRaised, 8.)))
                        .focused(input.focus_handle(cx).is_focused(window))
                        .styles(|styles| styles.focused(|style| style.border_1().border_color(rgb(c.accent))
                            .when(contrast, |style| style.border_2())))
                        .child(Textarea::new(input)));
                } }
                if card.custom {
                    let k = key.clone();
                    view = view.child(buttons.button(&key, activation, "return-options", 0, "返回选项（保留草稿）", locked).map(Projected)
                        .on_click(cx.listener(move |this, event, window, cx| {
                            if !crate::controls::primary_activation(event) || !this.accepts_input(activation, window)
                                || !this.model.current(&k, activation) || this.model.locked(&k) { return; }
                            if let Some(card) = this.model.cards.get_mut(&k).filter(|card| card.expanded && card.custom) {
                                if card.input.as_ref().is_some_and(|input| input.focus_handle(cx).is_focused(window)) { window.blur(cx); }
                                card.custom = false;
                            }
                            cx.notify();
                        })));
                }
                if field(v, "method") == "confirm" {
                    for (label, confirmed) in [("确认", true), ("否", false)] { let k = key.clone();
                        let button = buttons.button(&key, activation, if confirmed { "confirm-yes" } else { "confirm-no" }, 0, label, locked || !has_tickets).map(Projected)
                            .on_click(cx.listener(move |this, event, w, cx| {
                                if explicit_click(event) { this.dispatch(&k, activation, json!({"confirmed":confirmed}), w, cx); }
                            }));
                        actions = actions.child(slot(button));
                    }
                } else { let k = key.clone();
                    let button = buttons.button(&key, activation, "submit-answer", 0, "发送答案", locked || !has_tickets).map(Projected)
                        .on_click(cx.listener(move |this, event, w, cx| {
                            if explicit_click(event) { this.submit(&k, activation, w, cx); }
                        }));
                    actions = actions.child(slot(button));
                }
                let k = key.clone();
                let cancel = buttons.button(&key, activation, "cancel-answer", 0, "取消提问", locked || !has_tickets).map(Projected)
                    .on_click(cx.listener(move |this, event, w, cx| {
                        if explicit_click(event) { this.dispatch(&k, activation, json!({"cancelled":true}), w, cx); }
                    }));
                view = view.child(actions.child(slot(cancel)));
                view = view.child(div().px_3().text_size(px(15.)).line_height(px(22.)).text_color(rgb(c.muted)).child("答案将进入模型上下文及会话历史。请勿提供密码或密钥；回答后仍沿工具权限检查。"));
            }
            panel = panel.child(view);
        }
        if buttons.animating { window.request_animation_frame(); }
        panel
    }
}
