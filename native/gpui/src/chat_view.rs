//! Local chat previews and opt-in backend transcript projection. Native layout
//! measures message glass and status lights; the composer owns the inline status surface.

use std::{cell::{Cell, RefCell}, collections::HashMap, rc::Rc, time::Instant};
#[cfg(test)]
use std::time::Duration;

use gpui::{
    App, Bounds, ClickEvent, Div, ElementId, Entity, MouseDownEvent, Pixels,
    ScrollEvent, ScrollHandle, SharedString, Window, canvas, div, prelude::*, px, rgb,
};
use gpui_base::{Button, Scrollbar, ScrollbarHandle};
use crate::{composer_view::{CompletionDetail, ComposerShape}, system::file_picker::PickerPhase};

mod glass_frame;
mod child;
pub(crate) use child::ChildTranscript;
mod history_rows;
mod reading;
mod sample;
mod snapshot;
mod viewport;
mod scroll_input;
use scroll_input::{HistoryScrollInput, retire_history_wheel, scroll_region, scroll_region_with_reading};
mod publication;
mod activity;
mod transcript;
mod status_surface;
mod keyword;
#[cfg(all(test, target_os = "linux"))]
mod history_wheel_tests;
pub use glass_frame::{ChatFrameState, ChatGlassFrame};
pub(crate) use glass_frame::{OverlayGlass, measure_local_glass, overlay_glass_layer};
use glass_frame::edges;
use history_rows::{BackendHistoryRows, BackendScroll, HistoryGeometry, HistoryImageAtlas,
    HistoryRailLayout, MergePlacement, TurnCardStates};
pub(crate) use reading::{HistoryEdge, HistoryEdgeInput, HistoryPlacement, HistoryReadingGesture,
    HistoryReadingMeasurement, HistoryReadingPlacementResult, ReadingRelay, ReadingRestore, ReadingRestoreAnchor};
use reading::{BottomInput, EdgeLatch, EdgeStroke, HistoryJumpMotion, PendingBottomInput, ReadingPlacement,
    TailLift, extension_distance, history_edge_at, history_edge_near, history_scroll_max};
use sample::{Sample, SampleTranscriptContent, diagnostic_transcript_heading};
pub(crate) use snapshot::{BackendHistory, BackendNote, BackendRow, Transcript};
use snapshot::{MergeRowIndex, MergeRowKey, TranscriptRows, activity_identity, split_backend_activity};
#[cfg(test)]
use glass_frame::clipped_surface;

mod native_markdown_blocks;
mod reply_images;
mod native_markdown_reveal;
mod native_chat_selection;
pub(crate) mod history_rail;
pub(crate) mod history_image_strip;
pub(crate) mod turn_file_card;
pub(crate) mod tool_group_view;
pub(crate) mod reasoning_summary_view;
use native_chat_selection::TranscriptSelection;
use native_markdown_reveal::PaintReceipts;

#[derive(Clone)]
struct MarkdownLinkAction {
    scope: Rc<MarkdownLinkScope>,
    activate: Rc<dyn Fn(MarkdownActivation, &mut Window, &mut App)>,
}

#[derive(Clone)]
enum MarkdownActivation {
    Open(MarkdownUrl),
    CopyCode(SharedString),
}

#[derive(Clone)]
struct MarkdownUrl(Rc<str>);

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct MarkdownLinkScope {
    pub epoch: u64,
    pub selection: crate::backend_chat::Selection,
    pub history_revision: Option<String>,
    pub branch_leaf: Option<String>,
}

/// The transcript's existing Markdown event channel. Only the render path can
/// mint an intent, bound to the current document and assistant row.
#[derive(Clone)]
pub(crate) struct MarkdownLinkIntent {
    scope: Rc<MarkdownLinkScope>,
    rows: TranscriptRows,
    index: usize,
    activation: MarkdownActivation,
    document: u64,
}
impl MarkdownLinkIntent {
    pub(crate) fn scope(&self) -> &MarkdownLinkScope { &self.scope }
    pub(crate) fn source(&self) -> &BackendRow { &self.rows[self.index] }
    pub(crate) fn url(&self) -> Option<&str> {
        match &self.activation { MarkdownActivation::Open(url) => Some(url.0.as_ref()), _ => None }
    }
    pub(crate) fn code(&self) -> Option<&str> {
        match &self.activation { MarkdownActivation::CopyCode(code) => Some(code.as_ref()), _ => None }
    }
}

pub const CHAT_TAB: &str = "对话";

pub(super) fn local_draft_id(bot: bool, route: &str) -> Option<u64> {
    if bot { return None; }
    let id = route.strip_prefix("local-draft:")?;
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) { return None; }
    id.parse().ok()
}
pub const HEADER_HEIGHT: f32 = 52.;
pub const COMPACT_HEADER_HEIGHT: f32 = 38.;
pub(crate) const MESSAGE_TEXT_SIZE: f32 = 20.;
const BUBBLE_RADIUS: f32 = 14.;
const CAP_CLEARANCE: f32 = 6.;
const CAP_SIDE_RATIO: f32 = 0.67;
const FOREGROUND: u32 = 0xe8f4f5;
const MUTED: u32 = 0xb4c7cc;
const ACCENT: u32 = 0x9ed9db;

mod chat_wave;
use chat_wave::{StageCenters, WaveFrame, WaveMotion};
mod status_disclosure;
use status_disclosure::Disclosure;
use crate::backend_interactions::{CommandDrawer, DrawerPage, DrawerPresentation, QueueDrawer};
pub(crate) use status_disclosure::StatusSpace;
use crate::controls::{ControlIcon, SmoothScrollHandle, paint_icon};
mod status_hover;
pub(super) use status_hover::Pointer as StatusPointer;
use status_hover::Hover;

mod session_activity;
mod session_activity_view;
use session_activity::{ActivityLog, RecordKey};

const BOT_STAGES: &[&str] = &["感知", "决策", "行动"];

mod session_status_controls;
#[cfg(all(test, target_os = "linux"))]
pub(crate) use session_status_controls::PickerButtonBounds;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionControls {
    pub project: String,
    pub bot_name: Option<String>,
    pub can_project: bool,
    pub mode: Option<pion_native_dev::conversation_state::ConversationMode>,
    pub model: String,
    pub thinking: String,
    pub can_mode: bool,
    pub can_model: bool,
    pub can_think: bool,
    pub yolo: Option<bool>,
    pub can_yolo: bool,
    pub subagents: Option<bool>,
    pub can_subagents: bool,
    pub(crate) switch_preview: Option<crate::backend_chat::SwitchPreview>,
    pub context: crate::run_metrics::Occupancy,
    pub phase: crate::backend_chat::RunPhase,
    pub last_reply_at: Option<Instant>,
    pub palette: crate::theme::NativePalette,
    pub revision: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SessionControl { Build, Plan, Model, Thinking, Yolo, Subagents, Project }

impl SessionControl {
    const ALL: [Self; 7] = [Self::Build, Self::Plan, Self::Model, Self::Thinking, Self::Yolo, Self::Subagents, Self::Project];
    pub(super) fn index(self) -> usize { self as usize }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SessionControlRequest {
    pub route: String,
    pub control: SessionControl,
    pub mode: Option<pion_native_dev::conversation_state::ConversationMode>,
    pub yolo: Option<bool>,
    pub subagents: Option<bool>,
    pub revision: u64,
}

impl SessionControls {
    fn allows(&self, control: SessionControl) -> bool {
        match control {
            SessionControl::Project => self.can_project,
            SessionControl::Build | SessionControl::Plan => self.can_mode,
            SessionControl::Model => self.can_model,
            SessionControl::Thinking => self.can_think,
            SessionControl::Yolo => self.can_yolo,
            SessionControl::Subagents => self.can_subagents,
        }
    }

    fn value(&self, control: SessionControl) -> &str {
        match control {
            SessionControl::Project => &self.project,
            SessionControl::Build => "构建",
            SessionControl::Plan => "计划",
            SessionControl::Model => &self.model,
            SessionControl::Thinking => &self.thinking,
            SessionControl::Yolo => "YOLO",
            SessionControl::Subagents => "子代理",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StatusAction { Detail, Queue, Replay, Record(RecordKey), Records, Session(SessionControl, u64) }

pub type PickerStatus = (u64, PickerPhase);
const STAGE_SECONDS: f64 = 1.55;

#[derive(Default)]
struct Status {
    picker: Option<PickerStatus>,
    stage: usize,
    replay: Option<f64>,
    preview_after_picker: bool,
    wave: WaveMotion,
}

impl Status {
    fn sync_picker(&mut self, picker: Option<PickerStatus>) {
        if self.picker != picker {
            self.picker = picker;
            self.replay = None;
            self.stage = 0;
            self.preview_after_picker = false;
        }
    }

    fn picker_projection(&self) -> Option<PickerPhase> {
        if self.preview_after_picker { None } else { self.picker.map(|(_, phase)| phase) }
    }

    fn replay_allowed(&self) -> bool {
        !matches!(self.picker_projection(), Some(PickerPhase::Waiting | PickerPhase::Unconfirmed))
    }

    fn wave_frame(&self, count: usize) -> WaveFrame {
        if self.picker_projection().is_some() {
            // A static receipt has its own single marker. Keep the ordinary
            // wave's phase and vertical entry envelope intact behind it.
            WaveMotion::default().frame(0, 1).marker_only()
        } else {
            self.wave.frame(self.stage, count)
        }
    }

    fn replay(&mut self, count: usize, immediate: bool) {
        if !self.replay_allowed() { return; }
        self.preview_after_picker = self.picker.is_some();
        self.replay = if immediate {
            self.stage = (self.stage + 1) % count;
            None
        } else {
            self.stage = 0;
            Some(0.)
        };
        self.wave.aim(self.stage, count, immediate);
    }

    // Only an armed local replay advances the preview stage.
    fn advance_replay(&mut self, dt: f64, count: usize) -> bool {
        let Some(elapsed) = &mut self.replay else { return false; };
        *elapsed += dt;
        let stage = ((*elapsed / STAGE_SECONDS) as usize).min(count - 1);
        let changed = self.stage != stage;
        if changed { self.stage = stage; }
        if *elapsed >= STAGE_SECONDS * count as f64 { self.replay = None; }
        changed
    }
}

/// Visible frames use their actual interval down to 8 Hz. A longer stall
/// contributes at most 125 ms so the crest still travels on subsequent frames.
/// Hiding or suspending the route retires the anchor entirely.
fn status_delta(previous: Option<f64>, now: f64) -> f64 {
    previous.map_or(0., |last| (now - last).clamp(0., 0.125))
}

/// The chevron follows pending commands. Explicit page choices share the same disclosure.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum DetailPage { #[default] Auto, Activity, Queue }

#[derive(Default)]
struct RouteView {
    parked: Option<ParkedTranscript>,
    disclosure: Disclosure,
    detail_requested: bool,
    detail_page: DetailPage,
    slash_detail: bool,
    transcript: ScrollHandle,
    detail: ScrollHandle,
    activity_scroll: Option<SmoothScrollHandle>,
    queue_scroll: SmoothScrollHandle,
    command_scroll: SmoothScrollHandle,
    record_scroll: ScrollHandle,
    focus: session_activity_view::ActivityFocus,
    toggle_focus: Option<gpui::FocusHandle>,
    selected_record: Option<RecordKey>,
    activity: ActivityLog,
    status: Status,
}

impl RouteView {
    fn wave_active(&self, bot: bool) -> bool {
        if bot { self.status.picker_projection().is_none() } else {
            self.activity.running_sample()
        }
    }
}

// Route-local display only. Input, paint receipts and requests belong to the active selection.
struct ParkedTranscript {
    document: BackendChat,
    cards: TurnCardStates,
    tools: tool_group_view::States,
    summaries: reasoning_summary_view::States,
}

#[derive(Clone, Default)]
struct BackendChat {
    rows: TranscriptRows,
    merge_index: Rc<MergeRowIndex>,
    activities: Rc<[BackendRow]>,
    notes: Rc<HashMap<u64, BackendNote>>,
    history: BackendHistory,
    reading: Option<crate::reading_session::ReadingRows>,
    status_label: SharedString,
    busy: bool,
}

impl BackendChat {
    fn has_latest_tail(&self) -> bool {
        self.history == BackendHistory::Ready && self.rows.first().is_some_and(|row| row.latest_page)
    }

    fn notice(&self) -> Option<(SharedString, &'static str)> {
        if !self.rows.is_empty() { return None; }
        match &self.history {
            BackendHistory::Ready => Some(("暂无可显示的消息".into(), "从下方输入开始，或在侧栏选择已有会话。")),
            BackendHistory::Error(detail) => {
                let title = if detail.is_empty() { "读取对话失败".into() } else { format!("读取对话失败：{detail}").into() };
                Some((title, "可在下方状态详情中重试读取，已有草稿会保留。"))
            }
            BackendHistory::Unloaded | BackendHistory::Loading | BackendHistory::WithNotes(..) => None,
        }
    }

    fn status_label(&self) -> SharedString { self.status_label.clone() }
}

#[derive(Default)]
struct HistoryViewport {
    show_metadata: bool,
    #[cfg(test)]
    synthetic_layout: bool,
    generation: u64,
    measured: Option<HistoryGeometry>,
    reading_painted: bool,
    bottom_clip: Option<Bounds<Pixels>>,
    placement: Option<HistoryPlacement>,
    jump_motion: Option<HistoryJumpMotion>,
    merge_placement: Option<MergePlacement>,
    reading_placement: Option<(u64, ReadingPlacement)>,
    gesture: HistoryReadingGesture,
    // Input, wheel ticks and an advancing live tail can move the reading window.
    // Layout corrections alone never evict rows.
    scroll_pending: bool,
    input_enabled: bool,
    measuring_visible: bool,
    rail_visible: bool,
    rail_layout: Option<HistoryRailLayout>,
    // Route retirement also rotates this scope. Gesture changes only withhold new evidence.
    activity_turn: Option<(u64, u64)>, // (viewport scope, private user render key)
    touch_pan: bool,
    selection: Option<u64>,
    edge_pending: bool,
    edge_input: Option<HistoryEdgeInput>,
    edge_armed: bool,
    edge_prefetched: bool,
    edge_pages: u8,
    edge_extent: Option<Bounds<Pixels>>,
    edge_latch: EdgeLatch,
    direction: Option<HistoryEdge>,
    direction_generation: u64,
    // Layout owns the current tail; a wheel target belongs only to its stroke.
    following: bool,
    tail_lift: Option<TailLift>,
    wheel_to_bottom: bool,
    latest_page: bool,
    latest_layout: bool,
    measuring_tail_max: Option<Pixels>,
    pending_bottom_input: Option<PendingBottomInput>,
}

// The status shell retains its scroll handle and geometry when only the
// admitted turn changes. This child owns the activity paint invalidation.
struct BackendActivityBody {
    activities: Option<Rc<[BackendRow]>>,
    status_label: Option<SharedString>,
    owner: Option<gpui::WeakEntity<crate::composer_view::MainView>>,
    states: tool_group_view::States,
    summaries: reasoning_summary_view::States,
    atlas: HistoryImageAtlas,
    user_key: Option<u64>,
    generation: u64,
    enabled: bool,
    forced: bool,
}

impl gpui::Render for BackendActivityBody {
    fn render(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let mut body = div();
        let mut images = HashMap::new();
        let Self { activities, status_label, owner, states, summaries, atlas, user_key, generation, enabled, forced } = self;
        let (user_key, generation, enabled, forced) = (*user_key, *generation, *enabled, *forced);
        if let (Some(activities), Some(owner)) = (activities, owner) {
            body = body.relative().w_full().min_w_0().flex_shrink_0().flex().flex_col().gap_2().py_1();
            let immediate = forced || cx.reduce_motion() || !window.is_window_active();
            if let Some(label) = status_label.as_ref().filter(|label| !label.is_empty()) {
                body = body.child(div().min_w_0().flex().flex_col().gap_1().text_size(px(13.))
                    .text_color(ink(forced, FOREGROUND)).children(label.lines().map(|line| div().child(line.to_owned()))));
            }
            let controls = reasoning_summary_view::Controls {
                owner: owner.clone(), states: summaries.clone(), generation, enabled, immediate, forced,
            };
            let gap = window.rem_size().as_f32() * 0.5; // gap_2
            let mut headers = Vec::new();
            for (index, row) in activities.iter().enumerate() {
                if let (Some(key), Some(summary)) = (row.render_key, &row.reasoning_summary) {
                    if controls.is_open(key) {
                        body = controls.flush(body, activities, &mut headers, gap)
                            .child(reasoning_summary_view::render(key, summary, controls.clone()));
                    } else {
                        headers.push((index, key));
                    }
                }
                if let Some(group) = row.tool_group.as_ref().filter(|group| group.belongs_to_turn(user_key)) {
                    body = controls.flush(body, activities, &mut headers, gap);
                    body = body.child(tool_group_view::render(group, tool_group_view::Controls {
                        owner: owner.clone(), states: states.clone(), generation, enabled, immediate, forced,
                    }, |image| { images.entry(image.id).or_insert_with(|| image.clone()); }));
                }
            }
            body = controls.flush(body, activities, &mut headers, gap);
        }
        let (atlas, states, summaries) = (atlas.clone(), states.clone(), summaries.clone());
        body.child(canvas(move |_, window, _| {
            for (id, image) in atlas.replace(images) {
                if !atlas.borrow().contains_key(&id) { let _ = window.drop_image(image); }
            }
            for state in states.borrow_mut().values_mut() { state.layout_applied(); }
            for (_, fold) in summaries.borrow().values() { fold.borrow_mut().layout_applied(); }
        }, |_, _, _, _| {}).absolute().w(px(0.)).h(px(0.)))
    }
}

#[derive(Default)]
pub struct ChatView {
    bot_mode: bool,
    route: String,
    views: HashMap<(bool, String), RouteView>,
    backend: Option<BackendChat>,
    history_image_atlas: HistoryImageAtlas,
    turn_cards: TurnCardStates,
    turn_card_anchor: Option<f64>,
    tool_groups: tool_group_view::States,
    tool_serial: u64,
    tool_anchor: Option<f64>,
    reasoning_summaries: reasoning_summary_view::States,
    queue_slot: Option<gpui::Entity<crate::backend_interactions::InteractionPanel>>,
    activity_generation: u64,
    activity_image_atlas: HistoryImageAtlas,
    activity_owner: Option<gpui::WeakEntity<crate::composer_view::MainView>>,
    activity_body: Option<Entity<BackendActivityBody>>,
    markdown_receipts: PaintReceipts,
    markdown_links: Option<Rc<MarkdownLinkScope>>,
    markdown_anchor: Option<f64>,
    markdown_now: f64,
    markdown_motion: bool,
    markdown_ticking: bool,
    backend_scroll: HashMap<(bool, String), BackendScroll>,
    history_viewport: Rc<RefCell<HistoryViewport>>,
    history_focus: Option<gpui::FocusHandle>,
    history_rail: Option<history_rail::Projection>,
    history_rail_state: Rc<RefCell<history_rail::State>>,
    history_preview_glass: OverlayGlass,
    transcript_selection: Option<TranscriptSelection>,
    keyword: Option<keyword::Search>,
    status_anchor: Option<f64>,
    status_immediate: bool,
    quiet_status: bool,
    ui_lights_disabled: bool,
    hover: Hover,
    session_controls: Option<SessionControls>,
    session_generation: [u64; SessionControl::ALL.len()],
    session_feedback: session_status_controls::Feedback,
}

impl ChatView {
    pub(super) fn ui_lights_enabled(&self) -> bool { !self.ui_lights_disabled }

    pub(super) fn set_ui_lights_enabled(&mut self, enabled: bool) {
        if enabled == self.ui_lights_enabled() {
            return;
        }
        self.ui_lights_disabled = !enabled;
        self.hover.retire();
        self.status_anchor = None;
    }

    pub(super) fn run_indicator(&self) -> Option<bool> {
        if !self.quiet_status || self.bot_mode || self.session_controls.is_none() { return None; }
        self.backend.as_ref().map(|backend| backend.busy)
    }

    pub(super) fn run_activity(&self, style: crate::composer_view::RunStyle) -> Option<&SessionControls> {
        let busy = self.run_indicator()?;
        self.session_controls.as_ref().filter(|c| busy || (style == crate::composer_view::RunStyle::Text
            && c.context.compacting_since.is_some()))
    }

    pub(super) fn set_quiet_status(&mut self, quiet: bool) {
        if self.quiet_status == quiet { return; }
        self.quiet_status = quiet;
        self.suspend_status();
    }

    pub fn set_route(&mut self, bot_mode: bool, route: &str) -> bool {
        let changed = !self.on_route(bot_mode, route);
        if changed {
            self.set_keyword(None);
            self.activity_body = None;
            self.set_slash_detail(false);
            self.retire_history_placement();
            self.suspend_status();
            self.markdown_links = None;
            let using_backend = self.backend.is_some();
            if let Some(mut document) = self.backend.take() {
                document.reading = None;
                document.status_label = SharedString::default();
                document.busy = false;
                let parked = ParkedTranscript {
                    document,
                    cards: std::mem::take(&mut self.turn_cards),
                    tools: std::mem::take(&mut self.tool_groups),
                    summaries: std::mem::take(&mut self.reasoning_summaries),
                };
                self.view().parked = Some(parked);
            }
            self.bot_mode = bot_mode;
            self.route = route.to_owned();
            self.session_controls = None;
            if let Some(parked) = self.view().parked.take() {
                self.backend = Some(parked.document);
                self.turn_cards = parked.cards;
                self.tool_groups = parked.tools;
                self.reasoning_summaries = parked.summaries;
            } else if using_backend {
                self.use_backend();
            }
            self.activity_generation = self.activity_generation.wrapping_add(1);
        }
        changed
    }

    pub(super) fn on_route(&self, bot: bool, route: &str) -> bool { self.bot_mode == bot && self.route == route }

    pub(super) fn showing_bot(&self) -> bool { self.bot_mode }

    pub(super) fn set_session_controls(&mut self, route: &str, controls: SessionControls) -> bool {
        if !self.on_route(false, route) || self.session_controls.as_ref() == Some(&controls) { return false; }
        if self.session_controls.as_ref().is_none_or(|old| old.revision != controls.revision) {
            self.session_feedback.clear();
        }
        for control in SessionControl::ALL {
            let same = self.session_controls.as_ref().is_some_and(|old| {
                old.revision == controls.revision && old.allows(control) == controls.allows(control)
                    && match control {
                        SessionControl::Project => old.project == controls.project && old.bot_name == controls.bot_name,
                        SessionControl::Build | SessionControl::Plan => old.mode == controls.mode,
                        SessionControl::Yolo => old.yolo == controls.yolo,
                        SessionControl::Subagents => old.subagents == controls.subagents,
                        // These buttons open the same page regardless of the displayed value.
                        SessionControl::Model | SessionControl::Thinking => true,
                    }
            });
            if !same {
                let index = control.index();
                self.session_generation[index] = self.session_generation[index].wrapping_add(1);
                self.session_feedback.retire(control);
            }
        }
        self.session_controls = Some(controls);
        true
    }

    pub(super) fn retire_session_picker_buttons(&mut self) {
        for control in [SessionControl::Model, SessionControl::Thinking] {
            let index = control.index();
            self.session_generation[index] = self.session_generation[index].wrapping_add(1);
            self.session_feedback.retire(control);
        }
    }

    fn session_control_current(&self, control: SessionControl, generation: u64) -> Option<&SessionControls> {
        self.session_controls.as_ref().filter(|controls| {
            !self.bot_mode && self.session_generation[control.index()] == generation && controls.allows(control)
        })
    }

    pub(super) fn session_request(&self, control: SessionControl, generation: u64) -> Option<SessionControlRequest> {
        let controls = self.session_control_current(control, generation)?;
        // Generation binds this button's meaning and eligibility, including A→B→A.
        Some(SessionControlRequest { route: self.route.clone(), control, mode: controls.mode, yolo: controls.yolo, subagents: controls.subagents, revision: controls.revision })
    }

    pub(super) fn session_hover(&mut self, action: StatusAction, hovered: bool, now: f64) -> bool {
        let StatusAction::Session(control, generation) = action else { return false; };
        if self.session_control_current(control, generation).is_none() { return false; }
        self.session_feedback.aim(control, hovered, now, self.status_immediate);
        true
    }

    pub(super) fn advance_session_feedback(&mut self, now: f64, hover: bool, immediate: bool) -> (bool, bool) {
        self.session_feedback.advance(now, immediate, hover, self.session_controls.as_ref())
    }

    pub(super) fn set_queue_slot(&mut self, slot: gpui::Entity<crate::backend_interactions::InteractionPanel>) {
        self.queue_slot = Some(slot);
    }

    pub(super) fn slash_detail_requested(&self) -> bool {
        self.views.get(&(self.bot_mode, self.route.clone())).is_some_and(|view| view.slash_detail)
    }

    pub(super) fn slash_detail_interactive(&self) -> bool {
        self.views.get(&(self.bot_mode, self.route.clone())).is_some_and(|view|
            view.slash_detail && view.disclosure.open && view.disclosure.amount == 1.)
    }

    pub(super) fn persistent_detail_requested(&self) -> bool {
        self.views.get(&(self.bot_mode, self.route.clone())).is_some_and(|view| view.detail_requested)
    }

    fn detail_page(&self) -> DetailPage {
        self.views.get(&(self.bot_mode, self.route.clone())).map_or(DetailPage::Auto, |v| v.detail_page)
    }

    pub(super) fn queue_selected(&self) -> bool { self.persistent_detail_requested() && self.detail_page() == DetailPage::Queue }

    pub(super) fn command_page_requested(&self) -> bool {
        self.backend_drawer_requested(false) && self.detail_page() == DetailPage::Auto
    }

    pub(super) fn backend_drawer_open(&self) -> bool {
        self.backend_drawer_requested(true)
    }

    pub(super) fn backend_drawer_requested(&self, fully_open: bool) -> bool {
        self.backend.is_some() && !self.bot_mode && self.views.get(&(false, self.route.clone()))
            .is_some_and(|view| view.detail_requested && !view.slash_detail
                && (!fully_open || view.disclosure.amount == 1.))
    }

    pub(super) fn command_drawer_present(&self, cx: &App) -> bool {
        !self.bot_mode && self.backend.is_some() && self.queue_slot.as_ref()
            .is_some_and(|panel| CommandDrawer::present(panel, cx))
            && self.detail_page() == DetailPage::Auto
    }

    pub(super) fn open_command_drawer(&mut self, route: &str, cx: &mut App) -> bool {
        let Some(panel) = self.queue_slot.clone() else { return false; };
        if route.is_empty() || !self.on_route(false, route) || self.backend.is_none() { return false; }
        self.retire_drawer_actions(cx);
        self.activity_generation = self.activity_generation.wrapping_add(1);
        let immediate = self.status_immediate;
        let resume_picker = self.persistent_detail_requested() && panel.read(cx).model_search(route).is_some();
        let view = self.view();
        if !resume_picker { view.command_scroll = SmoothScrollHandle::default(); }
        panel.update(cx, |panel, _| panel.bind_picker_scroll(view.command_scroll.clone()));
        view.detail_page = DetailPage::Auto;
        view.detail_requested = true;
        view.slash_detail = false;
        view.disclosure.set_open(true, immediate);
        self.suspend_status();
        true
    }

    pub(super) fn retire_drawer_actions(&self, cx: &mut App) {
        if let Some(slot) = &self.queue_slot {
            QueueDrawer::retire(slot, cx);
            CommandDrawer::retire(slot, cx);
        }
    }

    fn retire_markdown_motion(&mut self) {
        self.markdown_anchor = None;
        self.markdown_motion = false;
        self.markdown_ticking = false;
        self.markdown_receipts.clear();
    }

    fn route_view(&mut self, bot: bool, route: String) -> &mut RouteView {
        self.views.entry((bot, route)).or_insert_with_key(|(bot, route)| RouteView {
            activity: if *bot { ActivityLog::default() } else { ActivityLog::for_route(route) },
            ..RouteView::default()
        })
    }

    fn view(&mut self) -> &mut RouteView { self.route_view(self.bot_mode, self.route.clone()) }

    pub(crate) fn set_markdown_link_scope(&mut self, scope: Option<MarkdownLinkScope>) -> bool {
        if self.markdown_links.as_deref() == scope.as_ref() { return false; }
        self.markdown_links = scope.map(Rc::new);
        true
    }

    pub(crate) fn markdown_click_current(&self, intent: &MarkdownLinkIntent) -> bool {
        let viewport = self.history_viewport.borrow();
        viewport.generation == intent.document && viewport.input_enabled
            && self.on_route(false, &intent.scope.selection.route)
            && self.markdown_links.as_ref().is_some_and(|scope| Rc::ptr_eq(scope, &intent.scope))
            && self.backend.as_ref().is_some_and(|backend| backend.history == BackendHistory::Ready
                && Rc::ptr_eq(&backend.rows, &intent.rows))
    }
}

fn status_strip(header_height: f32) -> Div {
    div().w_full().h(px(header_height - 2. * CAP_CLEARANCE)).flex_none().flex().items_center()
        .text_size(px(12.)).line_height(px(16.)).overflow_hidden()
}

fn cap_spacer(shape: &ComposerShape) -> Div {
    // Resolve against the measured shell width: r = min(width / 2, shape.radius).
    // At y = 6, the inner radius r - 1 of the 1px outline reaches horizontally
    // sqrt((r - 1)^2 - (r - 6)^2) = sqrt(10r - 35) from the corner center.
    // On 6 <= r <= 77, (0.33r + 1)^2 - (10r - 35) is convex and negative
    // at both endpoints: the gutter clears the arc with 1px of snapping room.
    // At r < 6, the strip meets the straight side with its 1px outline.
    // Keep the same gutter for the header and drawer at every reveal pose.
    div().flex_none().w(gpui::relative(CAP_SIDE_RATIO * 0.5)).max_w(px(CAP_SIDE_RATIO * shape.radius))
}

fn ink(forced: bool, color: u32) -> gpui::Rgba {
    rgb(if forced { 0xffffff } else { color })
}

fn transcript_clearance(clearance: Option<&Cell<Pixels>>) -> Pixels {
    clearance.map(Cell::get).filter(|height| f32::from(*height).is_finite() && *height > px(0.)).unwrap_or(px(0.))
}

fn bubble_corner(width: f32, height: f32) -> f32 {
    BUBBLE_RADIUS.min(width.min(height) * 0.5)
}

fn message(index: usize, user: bool, text: impl Into<SharedString>, frame: &ChatGlassFrame, forced: bool, oneiron: bool) -> Div {
    let role = if user { MessageBodyRole::User } else { MessageBodyRole::Assistant };
    message_body(index, role, text.into(), frame, forced, oneiron)
}

#[derive(Clone, Copy)]
enum MessageBodyRole { User, Assistant }

fn message_body(index: usize, role: MessageBodyRole, body: impl IntoElement, frame: &ChatGlassFrame, forced: bool, oneiron: bool) -> Div {
    let user = matches!(role, MessageBodyRole::User);
    let (id, label) = match role {
        MessageBodyRole::User => ("chat-user-message", "用户"),
        MessageBodyRole::Assistant => ("chat-assistant-message", "助手"),
    };
    let avatar = (forced && !oneiron).then(|| div().size(px(40.)).flex_none().rounded_full().border_1()
        .border_color(rgb(0xffffff)).bg(rgb(0x000000))
        .flex().items_center().justify_center().text_size(px(15.))
        .text_color(rgb(0xffffff)).child(if user { "用户" } else { "AI" }));
    // Use the measured content width as the flex basis for the bubble. The
    // full-width row shrinks it to the space available in this pane.
    let bubble = div().id((id, index)).role(gpui::Role::Group).aria_label(label)
        .relative().min_w_0().flex_initial().rounded(px(BUBBLE_RADIUS))
        // Leave the glyph outline and fractional-DPI ink inside the glass
        // content lane, including the first/last wrapped CJK line.
        .px(px(if oneiron { 24. } else { 18. })).py(px(if oneiron { 18. } else { 13. }))
        .text_size(px(if oneiron { MESSAGE_TEXT_SIZE } else { 19. })).line_height(px(if oneiron { 34. } else { 31. }))
        .text_color(ink(forced, if oneiron { 0xf2e8dc } else { FOREGROUND }))
        .when(oneiron, |d| d.flex().flex_col())
        .when(forced, |d| d.bg(rgb(0x000000)).border_1().border_color(rgb(0xffffff)))
        .child(frame.surface_for(bubble_corner, (!forced).then_some(role)))
        .child(body);
    let row = div().w_full().min_w_0().flex().items_start().gap(px(10.)).overflow_x_hidden();
    if user { row.justify_end().child(bubble).children(avatar) }
    else { row.justify_start().children(avatar).child(bubble) }
}

fn status_copy(state: &Status, sample: Sample) -> (&'static str, bool, &'static str) {
    if let Some(phase) = state.picker_projection() {
        let (source, detail) = match phase {
            PickerPhase::Waiting => ("正在选择附件", "请在 Oneiron 文件选择器中选择文件。"),
            PickerPhase::Unconfirmed => ("附件结果待确认", "文件选择结果尚未确认。"),
            PickerPhase::Selected => ("已选择附件", "附件仅保留在本地，发送已停用。"),
            PickerPhase::Cancelled => ("已取消选择", "本次文件选择已取消。"),
        };
        return (source, true, detail);
    }
    (sample.title, false, sample.stages[state.stage])
}

fn stage_track(labels: &[impl Clone + Into<gpui::SharedString>], active: usize, wave: chat_wave::WaveFrame, forced: bool, header_height: f32,
    lamps: Option<ChatFrameState>, hover: Hover, pointer: Option<status_hover::PointerListener>) -> Div {
    let centers = StageCenters::default();
    let height = header_height - 2. * CAP_CLEARANCE;
    let (label_h, size) = if header_height == COMPACT_HEADER_HEIGHT { (19., 12.) } else { (23., 15.) };
    let mut row = div().relative().flex_1().min_w(px(0.)).h(px(height)).flex().overflow_hidden()
        .text_size(px(size)).line_height(px(label_h - 4.));
    for (i, label) in labels.iter().enumerate() {
        // Equal-width stages, a fixed marker slot next to the copy, and no
        // active-phase font metric change that could shift the measured anchor.
        row = row.child(div().flex_1().min_w(px(0.)).h(px(label_h)).flex().justify_center()
            .items_center().gap(px(4.)).overflow_hidden()
            .child(centers.measure(i))
            .child(div().min_w(px(0.)).px(px(2.)).py(px(2.)).truncate()
                .text_color(ink(forced, if i == active { 0xffe8bd } else if i < active { FOREGROUND } else { MUTED }))
                .child(label.clone().into())));
    }
    row.child(centers.wave(active, labels.len(), wave, forced, height, label_h * 0.5, lamps, hover, pointer))
}

#[cfg(all(test, target_os = "linux"))]
mod status_fold_tests;

#[cfg(test)]
mod tests;
