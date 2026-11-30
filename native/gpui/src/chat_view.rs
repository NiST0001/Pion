//! Local chat previews and opt-in backend transcript projection. Native layout
//! measures message glass and status lights; the composer owns the inline status surface.

use std::{cell::{Cell, RefCell}, collections::HashMap, rc::Rc, time::{Duration, Instant}};

use gpui::{
    AnyElement, App, Bounds, ClickEvent, Div, Element, ElementId, Entity, GlobalElementId,
    InspectorElementId, LayoutId, MouseDownEvent, Pixels, ScrollHandle, SharedString, Window, canvas, div, prelude::*, px, rgb,
};
use gpui_base::{Button, Scrollbar, ScrollbarHandle};
use crate::{composer_view::ComposerShape, system::file_picker::PickerPhase};
use pion_raytrace_lab::{glass_surface::{ChatGlassSurface, GlassSurface}, ui_material::UiLight};

#[path = "native_markdown_blocks.rs"]
mod native_markdown_blocks;
#[path = "native_markdown_reveal.rs"]
mod native_markdown_reveal;
#[path = "native_chat_selection.rs"]
mod native_chat_selection;
#[path = "history_rail.rs"]
pub(crate) mod history_rail;
#[path = "history_image_strip.rs"]
pub(crate) mod history_image_strip;
#[path = "turn_file_card.rs"]
pub(crate) mod turn_file_card;
#[path = "tool_group_view.rs"]
pub(crate) mod tool_group_view;
#[path = "reasoning_summary_view.rs"]
pub(crate) mod reasoning_summary_view;
use native_chat_selection::{SelectableLabel, SelectionLeaf, TranscriptSelection};
use native_markdown_blocks::OwnedBlocks;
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
impl MarkdownUrl {
    fn parse(value: &str) -> Option<Self> {
        pion_native_dev::history_projection::external_url(value).then(|| Self(Rc::from(value)))
    }
}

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
    rows: Rc<[BackendRow]>,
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

pub type ChatFrameState = Rc<RefCell<ChatFrameSnapshot>>;

#[derive(Default)]
pub struct ChatFrameSnapshot {
    pub glass: Vec<ChatGlassSurface>,
    pub status_lights: Vec<UiLight>,
}

impl ChatFrameSnapshot {
    pub fn clear(&mut self) {
        self.glass.clear();
        self.status_lights.clear();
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
const BUBBLE_RADIUS: f32 = 14.;
const CAP_CLEARANCE: f32 = 6.;
const CAP_SIDE_RATIO: f32 = 0.67;
const FOREGROUND: u32 = 0xe8f4f5;
const MUTED: u32 = 0xb4c7cc;
const ACCENT: u32 = 0x9ed9db;

#[path = "chat_wave.rs"]
mod chat_wave;
use chat_wave::{StageCenters, WaveFrame, WaveMotion};
#[path = "status_disclosure.rs"]
mod status_disclosure;
use status_disclosure::Disclosure;
use crate::backend_interactions::CommandDrawer;
pub(crate) use status_disclosure::StatusSpace;
use crate::controls::{ControlIcon, SmoothScrollHandle, paint_icon};
#[path = "status_hover.rs"]
mod status_hover;
pub(super) use status_hover::Pointer as StatusPointer;
use status_hover::Hover;

#[path = "session_activity.rs"]
mod session_activity;
#[path = "session_activity_view.rs"]
mod session_activity_view;
use session_activity::{ActivityLog, RecordKey};

const BOT_STAGES: &[&str] = &["感知", "决策", "行动"];

#[path = "session_status_controls.rs"]
mod session_status_controls;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionControls {
    pub project: String,
    pub mode: Option<pion_native_dev::conversation_state::ConversationMode>,
    pub model: String,
    pub thinking: String,
    pub can_mode: bool,
    pub can_model: bool,
    pub can_think: bool,
    pub revision: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SessionControl { Build, Plan, Model, Thinking }

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SessionControlRequest {
    pub route: String,
    pub control: SessionControl,
    pub mode: Option<pion_native_dev::conversation_state::ConversationMode>,
    pub revision: u64,
}

impl SessionControls {
    fn allows(&self, control: SessionControl) -> bool {
        match control {
            SessionControl::Build | SessionControl::Plan => self.can_mode,
            SessionControl::Model => self.can_model,
            SessionControl::Thinking => self.can_think,
        }
    }

    fn value(&self, control: SessionControl) -> &str {
        match control {
            SessionControl::Build => "构建",
            SessionControl::Plan => "计划",
            SessionControl::Model => &self.model,
            SessionControl::Thinking => &self.thinking,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StatusAction { Detail, Replay, Record(RecordKey), Records, Session(SessionControl, u64) }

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

#[derive(Default)]
struct RouteView {
    disclosure: Disclosure,
    transcript: ScrollHandle,
    detail: ScrollHandle,
    command_scroll: ScrollHandle,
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

/// Availability of the parent-owned history window, independent of runtime activity.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) enum BackendHistory {
    #[default]
    Unloaded,
    Loading,
    Ready,
    Error(String),
    /// Display notes travel atomically with their scoped history publication.
    WithNotes(Box<BackendHistory>, HashMap<u64, BackendNote>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BackendRow {
    /// Route-local display identity, independent of SDK navigation/persistence.
    pub render_key: Option<u64>,
    /// All rows in the projection share the physical window's latest-page flag.
    pub latest_page: bool,
    /// Real SDK entry identity. Live rows without an SDK ID still render.
    pub sdk_id: Option<String>,
    pub user: bool,
    pub text: String,
    pub message_time: Option<String>,
    pub turn_time: Option<String>,
    pub turn_files: Option<Rc<turn_file_card::Card>>,
    pub user_images: Option<history_image_strip::Strip>,
    pub tool_group: Option<Rc<tool_group_view::Group>>,
    pub reasoning_summary: Option<reasoning_summary_view::Summary>,
}

#[test]
fn activity_only_rows_do_not_enter_transcript_or_lose_turn_timing() {
    use pion_native_dev::chat_state::{ThinkingSummary, ThinkingSummarySource};
    let summary = reasoning_summary_view::Summary::new(Rc::new(reasoning_summary_view::Scope {
        epoch: 1, selection: 2, source: None, leaf: None,
    }), &ThinkingSummary { source: ThinkingSummarySource::OpenAiResponses, text: "Public".into(), partial: false });
    assert!(summary.is_some());
    let row = BackendRow { render_key: Some(1), latest_page: true, sdk_id: Some("user".into()),
        user: true, text: "prompt".into(), message_time: None, turn_time: None, turn_files: None,
        user_images: None, tool_group: None, reasoning_summary: None };
    let mut rows = vec![row.clone(), BackendRow { render_key: Some(2), sdk_id: Some("assistant".into()),
        user: false, text: String::new(), reasoning_summary: summary, turn_time: Some("timing".into()), ..row }];
    let activity = split_backend_activity(&mut rows, &HashMap::new());
    assert_eq!(activity.len(), 1);
    assert_eq!(activity[0].render_key, Some(2));
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].turn_time.as_deref(), Some("timing"));
}

fn activity_identity(row: &BackendRow) -> (Option<u64>, Option<(u64, &reasoning_summary_view::Scope)>) {
    (row.tool_group.as_ref().map(|group| group.key),
        row.render_key.zip(row.reasoning_summary.as_ref().map(|summary| summary.scope())))
}

fn split_backend_activity(rows: &mut Vec<BackendRow>, notes: &HashMap<u64, BackendNote>) -> Vec<BackendRow> {
    let mut activities = Vec::new();
    let mut transcript: Vec<BackendRow> = Vec::with_capacity(rows.len());
    let mut turn_tail: Option<usize> = None;
    for mut row in rows.drain(..) {
        let tool_group = row.tool_group.take();
        let reasoning_summary = row.reasoning_summary.take();
        if tool_group.is_some() || reasoning_summary.is_some() {
            activities.push(BackendRow { user: false, text: String::new(), latest_page: row.latest_page,
                render_key: row.render_key, sdk_id: None, message_time: None, turn_time: None,
                turn_files: None, user_images: None, tool_group, reasoning_summary });
            if !row.user && row.text.is_empty() && row.user_images.is_none()
                && row.render_key.and_then(|key| notes.get(&key)).is_none()
            {
                // Timing and #99 were assigned on the full timeline. Move
                // their placement only, never their owner or receipt.
                if let Some(tail) = turn_tail {
                    if row.turn_time.is_some() { transcript[tail].turn_time = row.turn_time.take(); }
                    if row.turn_files.is_some() { transcript[tail].turn_files = row.turn_files.take(); }
                    continue;
                }
                if row.turn_time.is_none() && row.turn_files.is_none() { continue; }
            }
        }
        turn_tail = Some(transcript.len());
        transcript.push(row);
    }
    *rows = transcript;
    activities
}

impl BackendRow {
    fn merge_key(&self) -> Option<MergeRowKey> {
        self.render_key.map(MergeRowKey::Message)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HistoryEdge { Top, Bottom }

#[derive(Debug, PartialEq)]
pub(crate) enum HistoryPlacement {
    Top,
    Bottom,
    FollowBottom,
    Preserve { entry_id: String, relative_y: Pixels },
    Jump { entry_id: String },
    Restore(ReadingRestore),
}

#[derive(Debug, PartialEq)]
pub(crate) struct ReadingRestore {
    pub(crate) anchor: Option<ReadingRestoreAnchor>, // None: latest bottom
    pub(crate) live: Rc<Cell<bool>>,
}

#[derive(Debug, PartialEq)]
pub(crate) struct ReadingRestoreAnchor {
    pub(crate) user: String,
    pub(crate) relative_y: Pixels,
    pub(crate) legacy: bool,
    pub(crate) relay: Option<ReadingRelay>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ReadingRelay {
    pub(crate) entry: String,
    // This row's top relative to the *desired* reference, not the current scroll.
    relative_y: Pixels,
    height: Pixels,
    viewport: Bounds<Pixels>,
    clip: Bounds<Pixels>,
    scale: f32,
}

/// A one-shot receipt armed by physical input and completed by measured layout.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct HistoryEdgeInput {
    pub selection: u64,
    pub edge: HistoryEdge,
    // Empty/tool-only physical windows still carry measured viewport input.
    // No SDK row is invented when there is no stable transcript anchor.
    pub anchor: Option<(String, Pixels)>,
    scope: u64,
    direction_generation: u64,
    viewport: Bounds<Pixels>,
    offset: gpui::Point<Pixels>,
    max_y: Pixels,
}

#[derive(Clone, Copy)]
enum EdgeStroke { Wheel(Instant), Touch, Key { repeat: bool } }

#[derive(Default)]
struct EdgeLatch {
    last: Option<(HistoryEdge, EdgeStroke)>,
}

impl EdgeLatch {
    fn enter(&mut self, edge: HistoryEdge, stroke: EdgeStroke) -> bool {
        let previous = self.last;
        let accepted = match (stroke, previous) {
            (EdgeStroke::Key { repeat }, _) => !repeat,
            (EdgeStroke::Touch, Some((same, EdgeStroke::Touch))) => same != edge,
            (EdgeStroke::Wheel(now), Some((same, EdgeStroke::Wheel(last)))) =>
                same != edge || now.saturating_duration_since(last) >= Duration::from_millis(220),
            _ => true,
        };
        // Rejected wheel packets must not postpone the next physical stroke
        // forever during continuous scrolling. Host ticks never enter here.
        if accepted { self.last = Some((edge, stroke)); }
        accepted
    }
}

fn history_edge_near(offset_y: Pixels, max_y: Pixels, edge: HistoryEdge) -> bool {
    f32::from(offset_y).is_finite() && f32::from(max_y).is_finite() && max_y >= px(0.)
        && match edge { HistoryEdge::Top => offset_y.abs() <= px(96.),
            HistoryEdge::Bottom => (offset_y + max_y).abs() <= px(96.) }
}

fn history_edge_at(offset_y: Pixels, max_y: Pixels, edge: HistoryEdge) -> bool {
    f32::from(offset_y).is_finite() && f32::from(max_y).is_finite() && max_y >= px(0.)
        && match edge { HistoryEdge::Top => offset_y.abs() <= px(0.5),
            HistoryEdge::Bottom => (offset_y + max_y).abs() <= px(0.5) }
}

/// Compare generations only within the same scope. A route change (including
/// A→B→A) or host retirement starts a new scope, not a new gesture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct HistoryReadingGesture {
    pub scope: u64,
    pub generation: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct HistoryReadingMeasurement {
    pub anchor: Option<(String, Pixels)>,
    /// Bottom of the displayed window. The parent checks that it is latest.
    pub at_bottom: bool,
    pub following: bool,
    pub clip: Bounds<Pixels>,
    pub gesture: HistoryReadingGesture,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum HistoryReadingPlacementResult {
    Pending,
    Applied,
    Extend(HistoryEdge, Vec<ReadingRelay>),
    Unattainable,
    Retired,
}

enum ReadingPlacement {
    Pending(HistoryPlacement),
    Prepared(HistoryReadingPlacementResult),
    Finished(HistoryReadingPlacementResult),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BackendNote { Compaction, AssistantError(&'static str) }

#[derive(Default, PartialEq, Eq)]
struct BackendChat {
    rows: Rc<[BackendRow]>,
    merge_index: Rc<MergeRowIndex>,
    activities: Rc<[BackendRow]>,
    notes: Rc<HashMap<u64, BackendNote>>,
    history: BackendHistory,
    status_label: SharedString,
    busy: bool,
}

#[derive(Clone)]
struct BackendScroll {
    handle: ScrollHandle,
    smooth: SmoothScrollHandle,
    showed_rows: Rc<Cell<bool>>,
    measurements: Rc<RefCell<HistoryMeasurements>>,
}
impl Default for BackendScroll {
    fn default() -> Self {
        let handle = ScrollHandle::new();
        Self { smooth: SmoothScrollHandle::new(handle.clone()),
            handle, showed_rows: Rc::new(Cell::new(false)), measurements: Default::default() }
    }
}

/// Occupied heights are hints until measured at the current width/DPI. Hidden
/// rows own no GPUI layout, hitboxes or glass; their only representation is this
/// spacer geometry. Keep the tracked ScrollHandle and its host-clock controller.
#[derive(Default)]
struct HistoryMeasurements {
    rows: Rc<[BackendRow]>,
    heights: Vec<Pixels>,
    exact: Vec<bool>,
    width: Pixels,
    scale: f32,
    forced: bool,
}
impl HistoryMeasurements {
    fn sync(&mut self, rows: &Rc<[BackendRow]>, index: &MergeRowIndex) -> bool {
        if Rc::ptr_eq(&self.rows, rows) { return false; }
        let old = MergeRowIndex::new(&self.rows);
        let heights = rows.iter().map(|row| row.merge_key().and_then(|key| {
            let i = old.unique(key)?;
            (index.unique(key).is_some() && self.rows[i] == *row).then_some((self.heights[i], self.exact[i]))
        }).unwrap_or((px(96.), false))).collect::<Vec<_>>();
        self.heights = heights.iter().map(|(height, _)| *height).collect();
        self.exact = heights.iter().map(|(_, exact)| *exact).collect();
        self.rows = rows.clone();
        true
    }
    fn extent(&self) -> Pixels {
        px(32.) + self.heights.iter().copied().sum::<Pixels>()
            + px(18.) * self.heights.len().saturating_sub(1) as f32
    }
    fn tops(&self) -> Vec<Pixels> {
        let mut top = px(18.);
        self.heights.iter().map(|height| { let y = top; top += *height + px(18.); y }).collect()
    }
    fn index_at(&self, top: Pixels) -> usize {
        let tops = self.tops();
        tops.partition_point(|y| *y <= top).saturating_sub(1).min(self.heights.len().saturating_sub(1))
    }
    fn next_gap(&self, mut span: std::ops::RangeInclusive<usize>) -> Option<usize> {
        span.find(|&i| !self.exact[i])
    }
}

struct HistoryLayouts {
    rows: Vec<Bounds<Pixels>>,
    offset: gpui::Point<Pixels>,
    exact: Vec<bool>,
}
impl HistoryLayouts {
    fn bounds(&self, index: usize, window: &Window) -> Bounds<Pixels> {
        let mut bounds = self.rows[index];
        bounds.origin += window.pixel_snap_point(window.element_offset()) - window.pixel_snap_point(self.offset);
        bounds
    }
    fn iter<'a>(&'a self, window: &'a Window) -> impl Iterator<Item = Bounds<Pixels>> + 'a {
        (0..self.rows.len()).map(move |i| self.bounds(i, window))
    }
}

type HistoryAnchor = (String, Pixels);
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum MergeRowKey { Message(u64) }

/// Derived from the exact ordered transcript snapshot, including rows that
/// never receive an Entity. An ambiguous key stays ambiguous after any repeat.
#[derive(Default, PartialEq, Eq)]
struct MergeRowIndex {
    render: HashMap<MergeRowKey, Option<usize>>,
    sdk: HashMap<String, Option<usize>>,
    last_user: Option<usize>,
}

impl MergeRowIndex {
    fn new(rows: &[BackendRow]) -> Self {
        let mut index = Self::default();
        for (i, row) in rows.iter().enumerate() {
            if let Some(key) = row.merge_key() {
                index.render.entry(key).and_modify(|slot| *slot = None).or_insert(Some(i));
            }
            if let Some(id) = &row.sdk_id {
                index.sdk.entry(id.clone()).and_modify(|slot| *slot = None).or_insert(Some(i));
            }
            if row.user { index.last_user = Some(i); }
        }
        index
    }

    fn unique(&self, key: MergeRowKey) -> Option<usize> {
        self.render.get(&key).copied().flatten()
    }

    // Exact lookup for relay bookkeeping; user/navigation callers apply their own ID gates.
    fn unique_sdk(&self, id: &str) -> Option<usize> {
        self.sdk.get(id).copied().flatten()
    }

    fn unique_sdk_user(&self, rows: &[BackendRow], id: &str) -> Option<usize> {
        if id.is_empty() { return None; }
        self.unique_sdk(id).filter(|&i| rows[i].user)
    }

    fn last_sdk_user<'a>(&self, rows: &'a [BackendRow]) -> Option<&'a String> {
        let id = rows[self.last_user?].sdk_id.as_ref()?;
        self.unique_sdk_user(rows, id).map(|_| id)
    }
}

type VisibleMergeRows = Vec<(MergeRowKey, Pixels)>;

struct MeasuredRows {
    top: Option<HistoryAnchor>,
    bottom: Option<HistoryAnchor>,
    anchor: Option<HistoryAnchor>,
    any_visible: bool,
    merge_rows: VisibleMergeRows,
}

struct MergePlacement {
    gesture: HistoryReadingGesture,
    rows: VisibleMergeRows,
}

struct HistoryGeometry {
    // Ready physical windows may contain zero transcript rows. This receipt
    // permits physical edge input without manufacturing a reading anchor.
    ready: bool,
    viewport: Bounds<Pixels>,
    offset: gpui::Point<Pixels>,
    top: Option<HistoryAnchor>,
    bottom: Option<HistoryAnchor>,
    max_y: Pixels,
    reading: Option<HistoryReadingMeasurement>,
    last_user: Option<String>,
    merge_rows: VisibleMergeRows,
}

#[derive(Default)]
struct HistoryViewport {
    generation: u64,
    measured: Option<HistoryGeometry>,
    placement: Option<HistoryPlacement>,
    merge_placement: Option<MergePlacement>,
    reading_placement: Option<(u64, ReadingPlacement)>,
    gesture: HistoryReadingGesture,
    input_enabled: bool,
    touch_pan: bool,
    selection: Option<u64>,
    edge_pending: bool,
    edge_input: Option<HistoryEdgeInput>,
    edge_armed: bool,
    edge_extent: Option<(Bounds<Pixels>, Pixels)>,
    edge_latch: EdgeLatch,
    direction: Option<HistoryEdge>,
    direction_generation: u64,
    jumped_to: Option<String>,
    following: bool,
    latest_layout: bool,
}

impl HistoryViewport {
    fn invalidate(&mut self) -> u64 {
        self.generation = self.generation.wrapping_add(1);
        self.measured = None;
        self.generation
    }

    fn retire_placements(&mut self) {
        self.invalidate();
        self.placement = None;
        self.merge_placement = None;
        self.reading_placement = None;
    }

    fn retire(&mut self) {
        self.retire_placements();
        self.input_enabled = false;
        self.touch_pan = false;
        self.retire_edge();
        self.jumped_to = None;
        self.following = false;
        self.latest_layout = false;
        self.gesture = HistoryReadingGesture { scope: self.gesture.scope.wrapping_add(1), generation: 0 };
    }

    fn record_input(&mut self, scope: u64) -> bool {
        if !self.input_enabled || self.gesture.scope != scope { return false; }
        self.gesture.generation = self.gesture.generation.wrapping_add(1);
        self.following = false;
        self.reading_placement = None;
        self.placement = None;
        self.merge_placement = None;
        self.jumped_to = None;
        true
    }

    fn retire_edge(&mut self) {
        self.direction_generation = self.direction_generation.wrapping_add(1);
        self.direction = None;
        self.edge_input = None;
        self.edge_armed = false;
        self.edge_latch = EdgeLatch::default();
    }

    fn edge_snapshot(&self, handle: &ScrollHandle, edge: HistoryEdge) -> Option<HistoryEdgeInput> {
        let selection = self.selection?;
        let measured = self.measured.as_ref()?;
        if !self.input_enabled || !measured.ready || measured.viewport != handle.bounds()
            || measured.offset != handle.offset() || measured.max_y != handle.max_offset().y
            || !history_edge_near(measured.offset.y, measured.max_y, edge) { return None; }
        let anchor = match edge { HistoryEdge::Top => &measured.top, HistoryEdge::Bottom => &measured.bottom };
        Some(HistoryEdgeInput { selection, edge, anchor: anchor.clone(), scope: self.gesture.scope,
            direction_generation: self.direction_generation, viewport: measured.viewport,
            offset: measured.offset, max_y: measured.max_y })
    }

    fn directed_input(&mut self, handle: &ScrollHandle, edge: HistoryEdge, stroke: EdgeStroke) {
        if self.direction != Some(edge) {
            self.direction_generation = self.direction_generation.wrapping_add(1);
            self.direction = Some(edge);
            self.edge_input = None;
            self.edge_armed = false;
            self.edge_latch = EdgeLatch::default();
        }
        if self.edge_latch.enter(edge, stroke) && !self.edge_pending && self.edge_input.is_none() {
            self.edge_armed = true;
            self.edge_extent = Some((handle.bounds(), handle.max_offset().y));
        }
        self.measure_edge_input(handle);
    }

    fn measure_edge_input(&mut self, handle: &ScrollHandle) {
        if self.edge_pending { self.edge_input = None; self.edge_armed = false; return; }
        if !self.edge_armed { return; }
        if self.edge_extent != Some((handle.bounds(), handle.max_offset().y)) {
            self.retire_edge();
            return;
        }
        if let Some(edge) = self.direction {
            // A wheel/key write or a smooth host-clock tick can reach the edge
            // after its handler. Only the armed physical stroke permits this.
            self.edge_input = self.edge_snapshot(handle, edge);
        }
    }

    fn take_edge_input(&mut self) -> Option<HistoryEdgeInput> {
        let input = self.edge_input.take()?;
        self.edge_armed = false;
        Some(input)
    }
}

#[derive(Default)]
pub struct ChatView {
    bot_mode: bool,
    route: String,
    views: HashMap<(bool, String), RouteView>,
    backend: Option<BackendChat>,
    backend_entities: BackendRowEntities,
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
    transcript_selection: Option<TranscriptSelection>,
    status_anchor: Option<f64>,
    status_immediate: bool,
    hover: Hover,
    session_controls: Option<SessionControls>,
    session_generation: u64,
    session_feedback: session_status_controls::Feedback,
}

impl ChatView {
    pub fn set_route(&mut self, bot_mode: bool, route: &str) -> bool {
        let changed = !self.on_route(bot_mode, route);
        if changed {
            self.bot_mode = bot_mode;
            self.route = route.to_owned();
            self.session_controls = None;
            // Bot routes only admit local sample rows and status. Retain the
            // ordinary route's scroll slots, but retire the visible SDK payload.
            if bot_mode { self.backend = None; }
            else if let Some(backend) = &mut self.backend { *backend = BackendChat::default(); }
            self.backend_entities = BackendRowEntities::default();
            self.tool_groups.borrow_mut().clear();
            self.reasoning_summaries.borrow_mut().clear();
            self.activity_generation = self.activity_generation.wrapping_add(1);
            self.retire_history_placement();
            self.suspend_status();
        }
        changed
    }

    pub(super) fn on_route(&self, bot: bool, route: &str) -> bool { self.bot_mode == bot && self.route == route }

    pub(super) fn showing_bot(&self) -> bool { self.bot_mode }

    pub(super) fn set_session_controls(&mut self, route: &str, controls: SessionControls) -> bool {
        if !self.on_route(false, route) || self.session_controls.as_ref() == Some(&controls) { return false; }
        self.session_generation = self.session_generation.wrapping_add(1);
        self.session_controls = Some(controls);
        self.session_feedback.clear();
        true
    }

    fn session_control_current(&self, control: SessionControl, generation: u64) -> Option<&SessionControls> {
        self.session_controls.as_ref().filter(|controls| {
            !self.bot_mode && self.session_generation == generation && controls.allows(control)
        })
    }

    pub(super) fn session_request(&self, control: SessionControl, generation: u64) -> Option<SessionControlRequest> {
        let controls = self.session_control_current(control, generation)?;
        // Generation identifies the exact rendered snapshot, including A→B→A.
        Some(SessionControlRequest { route: self.route.clone(), control, mode: controls.mode, revision: controls.revision })
    }

    pub(super) fn session_hover(&mut self, action: StatusAction, hovered: bool, now: f64) -> bool {
        let StatusAction::Session(control, generation) = action else { return false; };
        if self.session_control_current(control, generation).is_none() { return false; }
        self.session_feedback.aim(control, hovered, now, self.status_immediate);
        true
    }

    pub(super) fn advance_session_hover(&mut self, now: f64, admitted: bool, immediate: bool) -> (bool, bool) {
        if admitted { self.session_feedback.advance(now, immediate) } else { (self.session_feedback.clear(), false) }
    }

    pub(super) fn set_queue_slot(&mut self, slot: gpui::Entity<crate::backend_interactions::InteractionPanel>) {
        self.queue_slot = Some(slot);
    }

    pub(super) fn backend_drawer_open(&self) -> bool {
        self.backend.is_some() && !self.bot_mode && self.views.get(&(false, self.route.clone()))
            .is_some_and(|view| view.disclosure.open && view.disclosure.amount == 1.)
    }

    pub(super) fn command_drawer_present(&self, cx: &App) -> bool {
        !self.bot_mode && self.backend.is_some() && self.queue_slot.as_ref()
            .is_some_and(|panel| CommandDrawer::present(panel, cx))
    }

    pub(super) fn open_command_drawer(&mut self, route: &str, cx: &mut App) -> bool {
        if route.is_empty() || !self.on_route(false, route) || self.backend.is_none() || self.queue_slot.is_none() {
            return false;
        }
        self.retire_drawer_actions(cx);
        self.activity_generation = self.activity_generation.wrapping_add(1);
        let immediate = self.status_immediate;
        let view = self.view();
        view.command_scroll = ScrollHandle::new();
        view.disclosure.set_open(true, immediate);
        self.suspend_status();
        true
    }

    pub(super) fn retire_drawer_actions(&self, cx: &mut App) {
        if let Some(slot) = &self.queue_slot {
            crate::backend_interactions::QueueDrawer::retire(slot, cx);
            CommandDrawer::retire(slot, cx);
        }
    }

    pub(super) fn use_backend(&mut self) {
        if !self.bot_mode { self.backend.get_or_insert_with(BackendChat::default); }
    }

    pub(crate) fn retire_history_images(&mut self, window: &mut Window) {
        let mut images = self.history_image_atlas.take();
        images.extend(self.activity_image_atlas.take());
        if images.is_empty() { return; }
        // Hidden panes skip row layout; cached row entities still own the old page.
        self.backend_entities.borrow_mut().clear();
        for (_, image) in images { let _ = window.drop_image(image); }
    }

    /// Opt in after `set_route`, publishing rows in display order. Parent admits
    /// responses by selection incarnation, including A→B→A. Keep passing cached
    /// rows during refresh or failure to preserve content and reading position.
    pub(crate) fn set_backend_chat(
        &mut self, bot_mode: bool, route: &str, mut rows: Vec<BackendRow>,
        history: BackendHistory, status_label: String, busy: bool,
    ) -> bool {
        if bot_mode || !self.on_route(false, route) { return false; }
        let (history, notes) = match history {
            BackendHistory::WithNotes(history, notes) => (*history, notes),
            history => (history, HashMap::new()),
        };
        let mut activities = split_backend_activity(&mut rows, &notes);
        let old_activities = self.backend.as_ref().map_or(&[][..], |b| b.activities.as_ref());
        tool_group_view::reconcile(old_activities, &mut activities, &mut self.tool_serial, &self.tool_groups);
        reasoning_summary_view::reconcile(&activities, &self.reasoning_summaries);
        if !old_activities.iter().map(activity_identity).eq(activities.iter().map(activity_identity)) {
            self.activity_generation = self.activity_generation.wrapping_add(1);
        }
        let activities = if old_activities == activities.as_slice() {
            self.backend.as_ref().map_or_else(|| Rc::from([]), |b| b.activities.clone())
        } else { activities.into() };
        let (rows, merge_index) = if let Some(previous) = self.backend.as_ref().filter(|p| p.rows.as_ref() == rows.as_slice()) {
            (previous.rows.clone(), previous.merge_index.clone())
        } else {
            let merge_index = Rc::new(MergeRowIndex::new(&rows));
            (rows.into(), merge_index)
        };
        let projection = BackendChat { rows, merge_index, activities, notes: Rc::new(notes), history, status_label: status_label.into(), busy };
        if self.backend.as_ref() == Some(&projection) { return false; }
        if self.backend.as_ref().is_none_or(|previous| {
            previous.rows != projection.rows || previous.notes != projection.notes || previous.history != projection.history
        }) {
            // Capture before replacing measured rows. A burst can publish more
            // than once before the next layout, so carry the original measurement.
            let mut state = self.history_viewport.borrow_mut();
            // A persisted image strip can change geometry on either page
            // class. Explicit page/jump placement still takes precedence.
            let merge = self.backend.as_ref().and_then(|previous| {
                if previous.history != BackendHistory::Ready || projection.history != BackendHistory::Ready
                    || previous.rows.first()?.latest_page != projection.rows.first()?.latest_page
                    || !state.input_enabled || state.placement.is_some()
                    || matches!(&state.reading_placement, Some((_, ReadingPlacement::Pending(_))))
                { return None; }
                let handle = &self.backend_scroll.get(&(bot_mode, route.to_owned()))?.handle;
                let mut merge = if let Some(pending) = state.merge_placement.take() {
                    if pending.gesture != state.gesture { return None; }
                    pending
                } else {
                    let measured = state.measured.as_ref()?;
                    let reading = measured.reading.as_ref()?;
                    if reading.following || reading.gesture != state.gesture
                        || measured.viewport != handle.bounds() || measured.offset != handle.offset()
                        || measured.max_y != handle.max_offset().y
                    { return None; }
                    MergePlacement { gesture: reading.gesture, rows: measured.merge_rows.clone() }
                };
                merge.rows.retain(|(key, _)| projection.merge_index.unique(*key).is_some());
                (!merge.rows.is_empty()).then_some(merge)
            });
            // Live tail updates can arrive after the explicit click and before
            // the next layout. Keep that placement only across latest→latest.
            let bottom = self.backend.as_ref().is_some_and(|old| old.rows.first().is_some_and(|row| row.latest_page))
                && projection.rows.first().is_some_and(|row| row.latest_page)
                && state.placement == Some(HistoryPlacement::FollowBottom);
            state.retire_placements();
            if bottom { state.placement = Some(HistoryPlacement::FollowBottom); }
            state.merge_placement = merge;
        }
        self.turn_cards.borrow_mut().retain(|key, (model, _)| projection.rows.iter()
            .filter_map(|row| row.turn_files.as_ref()).any(|card| card.changes.user_key == *key && card.as_ref() == model.as_ref()));
        if projection.rows.is_empty() { self.backend_entities.borrow_mut().clear(); }
        if self.backend.is_none() { self.suspend_status(); }
        self.backend = Some(projection);
        true
    }

    /// Queue only after publishing the accepted Ready window, then request a
    /// render. Only FollowBottom on a verified latest page enables following.
    pub(crate) fn queue_history_placement(&mut self, route: &str, placement: HistoryPlacement) {
        if self.route != route || !self.backend.as_ref().is_some_and(|backend| {
            backend.history == BackendHistory::Ready && !backend.rows.is_empty()
        }) { return; }
        self.turn_cards.borrow_mut().clear();
        self.turn_card_anchor = None;
        if let Some(scroll) = self.backend_scroll.get(&(self.bot_mode, self.route.clone())) { scroll.smooth.cancel(); }
        let mut viewport = self.history_viewport.borrow_mut();
        viewport.invalidate();
        viewport.jumped_to = None;
        if placement == HistoryPlacement::FollowBottom { viewport.retire_edge(); }
        else { viewport.edge_input = None; viewport.edge_armed = false; }
        viewport.placement = Some(placement);
        viewport.merge_placement = None;
        viewport.reading_placement = None;
    }

    /// History gestures stay scoped to the real selection even when the UI route is reused.
    pub(crate) fn set_history_input(&mut self, selection: Option<u64>, pending: bool, cx: &mut App) {
        if self.history_focus.is_none() && selection.is_some() {
            self.history_focus = Some(cx.focus_handle().tab_stop(true));
        }
        let mut state = self.history_viewport.borrow_mut();
        if state.selection != selection || (pending && !state.edge_pending) {
            self.turn_cards.borrow_mut().clear();
            self.turn_card_anchor = None;
        }
        if state.selection != selection {
            for scroll in self.backend_scroll.values() { scroll.smooth.cancel(); }
            self.reasoning_summaries.borrow_mut().clear();
            self.transcript_selection = None;
            state.retire();
            state.selection = selection;
        }
        state.edge_pending = pending;
        if pending { state.edge_input = None; state.edge_armed = false; }
    }

    pub(crate) fn set_history_rail(&mut self, rail: Option<history_rail::Projection>) -> bool {
        match (&self.history_rail, &rail) {
            (None, None) => return false,
            (Some(old), Some(new)) if old.same(new) => return false,
            (Some(old), next) if next.as_ref().is_none_or(|new| new.selection != old.selection) => {
                *self.history_rail_state.borrow_mut() = history_rail::State::default();
            }
            _ => {}
        }
        self.history_rail = rail;
        true
    }

    pub(crate) fn take_history_edge(&self) -> Option<HistoryEdgeInput> {
        let mut state = self.history_viewport.borrow_mut();
        let mut input = state.take_edge_input()?;
        let scroll = &self.backend_scroll.get(&(self.bot_mode, self.route.clone()))?.handle;
        // Keep a measured SDK row's current position if a host-clock scroll
        // advanced after the frame that armed the receipt.
        if let Some((_, relative_y)) = &mut input.anchor {
            *relative_y += scroll.offset().y - input.offset.y;
        }
        input.offset = scroll.offset();
        Some(input)
    }

    pub(crate) fn history_edge_current(&self, route: &str, input: &HistoryEdgeInput) -> bool {
        if self.route != route { return false; }
        let Some(scroll) = self.backend_scroll.get(&(self.bot_mode, self.route.clone())) else { return false; };
        let state = self.history_viewport.borrow();
        state.input_enabled && state.selection == Some(input.selection)
            && state.gesture.scope == input.scope && state.direction == Some(input.edge)
            && state.direction_generation == input.direction_generation
            && scroll.handle.bounds() == input.viewport && scroll.handle.max_offset().y == input.max_y
    }

    pub(crate) fn history_active_entry(&self, route: &str, latest: bool) -> Option<String> {
        let reading = self.history_reading_measurement(route)?;
        let state = self.history_viewport.borrow();
        let pinned = state.jumped_to.as_ref().filter(|id| self.backend.as_ref().is_some_and(|backend|
            backend.rows.iter().any(|row| row.user && row.sdk_id.as_ref() == Some(*id))));
        pinned.cloned().or_else(|| {
            if reading.at_bottom && latest { state.measured.as_ref()?.last_user.clone() }
            else { reading.anchor.map(|(id, _)| id) }
        })
    }

    /// Observe input independently of layout to retire an in-flight restore.
    pub(crate) fn history_reading_gesture(&self, route: &str) -> Option<HistoryReadingGesture> {
        (self.route == route && self.backend.is_some()).then(|| self.history_viewport.borrow().gesture)
    }

    /// Measured on a visible, unblocked Ready frame with at least one visible
    /// row. The anchor is the nearest user row whose top is at or above the
    /// viewport top, including an offscreen row. Its signed offset is in logical
    /// pixels. Missing or ambiguous SDK identity leaves the anchor unset.
    /// Autosave only a usable sample carrying newer input in the same scope.
    /// After consuming it or starting a separate explicit jump, advance the
    /// parent's baseline so later layout-only samples do not trigger saves.
    pub(crate) fn history_reading_measurement(&self, route: &str) -> Option<HistoryReadingMeasurement> {
        if self.route != route { return None; }
        let handle = &self.backend_scroll.get(&(self.bot_mode, self.route.clone()))?.handle;
        let state = self.history_viewport.borrow();
        let measured = state.measured.as_ref()?;
        let reading = measured.reading.as_ref()?;
        (measured.viewport == handle.bounds() && measured.offset == handle.offset()
            && measured.max_y == handle.max_offset().y && reading.gesture == state.gesture)
            .then(|| reading.clone())
    }

    /// After publishing the accepted Ready page, queue a one-shot persisted
    /// restore and request render. Use a fresh parent token and the gesture
    /// captured before starting restore. Preserve verifies a unique SDK *user*
    /// anchor; Bottom requires the parent's latest page. Top is explicit-only.
    pub(crate) fn queue_history_reading_placement(
        &mut self, route: &str, token: u64, expected: HistoryReadingGesture, placement: HistoryPlacement,
    ) -> bool {
        if self.history_reading_gesture(route) != Some(expected) || placement == HistoryPlacement::Top
            || matches!(&placement, HistoryPlacement::Jump { .. })
            || !self.backend.as_ref().is_some_and(|backend| backend.history == BackendHistory::Ready && !backend.rows.is_empty())
        { return false; }
        let mut state = self.history_viewport.borrow_mut();
        state.invalidate();
        state.retire_edge();
        state.placement = None;
        state.merge_placement = None;
        state.reading_placement = Some((token, ReadingPlacement::Pending(placement)));
        true
    }

    /// Poll after layout. A completed receipt is consumed once; wrong tokens
    /// leave newer requests intact. Unattainable includes off-window targets
    /// and leaves the handle at its normal layout-clamped position. Keep the
    /// stored source on Unattainable or Retired. Parent still guards its
    /// selection, page and restore intent.
    pub(crate) fn take_history_reading_placement(
        &mut self, route: &str, token: u64,
    ) -> HistoryReadingPlacementResult {
        use HistoryReadingPlacementResult::*;
        if self.route != route { return Retired; }
        let mut state = self.history_viewport.borrow_mut();
        match state.reading_placement.as_ref() {
            Some((current, ReadingPlacement::Pending(_) | ReadingPlacement::Prepared(_))) if *current == token => Pending,
            Some((current, ReadingPlacement::Finished(result))) if *current == token => {
                let result = result.clone();
                state.reading_placement = None;
                result
            }
            _ => Retired,
        }
    }

    /// The first/last visible SDK row and its signed top minus viewport top,
    /// in logical pixels. Read before replacing the current projection.
    pub(crate) fn history_anchor(&self, route: &str, edge: HistoryEdge) -> Option<(String, Pixels)> {
        if self.route != route { return None; }
        let scroll = &self.backend_scroll.get(&(self.bot_mode, self.route.clone()))?.handle;
        let state = self.history_viewport.borrow();
        let measured = state.measured.as_ref()?;
        if measured.viewport != scroll.bounds() || measured.offset != scroll.offset() { return None; }
        match edge {
            HistoryEdge::Top => measured.top.clone(),
            HistoryEdge::Bottom => measured.bottom.clone(),
        }
    }

    pub(crate) fn history_viewport(&self, route: &str) -> Option<(Bounds<Pixels>, gpui::Point<Pixels>)> {
        if self.route != route { return None; }
        let scroll = &self.backend_scroll.get(&(self.bot_mode, self.route.clone()))?.handle;
        let bounds = scroll.bounds();
        (bounds.size.width > px(0.) && bounds.size.height > px(0.)).then(|| (bounds, scroll.offset()))
    }

    /// Call when the host omits the transcript or invalidates its geometry
    /// without rendering it. Reading offsets stay owned by the route handles.
    pub(crate) fn retire_history_placement(&mut self) {
        self.turn_cards.borrow_mut().clear();
        self.turn_card_anchor = None;
        self.history_viewport.borrow_mut().retire();
        self.transcript_selection = None;
        self.retire_markdown_motion();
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

    pub(super) fn observe_session_picker(&mut self, route: &str, (id, phase): PickerStatus) -> bool {
        if self.backend.is_some() { return false; }
        // Deliver to the initiating route even when it is hidden, without taking focus.
        let view = self.route_view(false, route.to_owned());
        let before = view.activity.records().len();
        let changed = view.activity.observe_picker(id, phase);
        if view.activity.records().len() > before && view.detail.offset().y < px(0.)
            && let Some(index) = view.activity.picker_display_index(id) {
            session_activity_view::preserve_after_insert(&view.detail, index);
        }
        let visible = changed && !self.bot_mode && self.route == route;
        if visible { self.suspend_status(); }
        visible
    }

    pub(super) fn status_space(&self, header: f32, spare: f32) -> StatusSpace {
        // Geometry owns disclosure admission, including queue-only and empty routes.
        if self.bot_mode { StatusSpace::new(header, spare) } else { StatusSpace::session(header, spare) }
    }

    pub(super) fn drawer_has_room(space: StatusSpace) -> bool { space.detail > CAP_CLEARANCE }

    pub(super) fn status_action_fits(space: StatusSpace, action: StatusAction) -> bool {
        matches!(action, StatusAction::Replay | StatusAction::Session(..)) || Self::drawer_has_room(space)
    }

    pub(super) fn show_record(&mut self, key: Option<RecordKey>) -> bool {
        if self.backend.is_some() || self.bot_mode { return false; }
        let v = self.view();
        if !v.disclosure.open || v.disclosure.amount < 1. || v.selected_record.is_some() == key.is_some()
            || key.is_some_and(|id| v.activity.get(id).is_none()) { return false; }
        v.selected_record = key;
        if key.is_some() { v.record_scroll = ScrollHandle::new(); }
        true
    }

    pub(super) fn activate_record(&mut self, key: Option<RecordKey>, event: &ClickEvent,
        window: &mut Window, cx: &mut App) -> bool {
        if self.backend.is_some() { return false; }
        let previous = self.view().selected_record;
        if !self.show_record(key) { return false; }
        self.view().focus.navigate(previous, key, event, window, cx);
        true
    }

    pub(super) fn step_record(&mut self, key: &str, window: &mut Window, cx: &mut App) -> bool {
        if self.backend.is_some() || self.bot_mode { return false; }
        let v = self.view();
        v.disclosure.open && v.disclosure.amount == 1. && v.selected_record.is_none()
            && v.focus.step(key, v.toggle_focus.as_ref().is_some_and(|h| h.is_focused(window)), &v.activity, window, cx)
    }

    pub(super) fn retire_drawer_focus(&mut self, header: bool, window: &mut Window, cx: &mut App) {
        self.retire_drawer_actions(cx);
        let view = self.view();
        view.focus.retire(window, cx);
        if header && view.toggle_focus.as_ref().is_some_and(|f| f.is_focused(window)) {
            window.blur(cx);
        }
    }

    pub(super) fn set_activity_owner(&mut self, owner: gpui::WeakEntity<crate::composer_view::MainView>) {
        self.activity_owner = Some(owner);
    }

    pub(super) fn activity_drawer_current(&mut self, generation: u64) -> bool {
        self.activity_generation == generation && self.backend.is_some()
            && self.view().disclosure.open && self.view().disclosure.amount == 1.
    }

    pub fn toggle_detail(&mut self) {
        self.activity_generation = self.activity_generation.wrapping_add(1);
        let immediate = self.status_immediate;
        let view = self.view();
        let fresh = !view.disclosure.open && view.disclosure.amount == 0.;
        view.disclosure.toggle(immediate);
        if fresh { view.selected_record = None; }
        // The first frame presents the current height; hidden time and time
        // before the click never become a jump in the new transition.
        self.suspend_status();
    }

    pub(super) fn suspend_activity(&mut self) {
        self.tool_anchor = None;
        if let Some(backend) = &self.backend {
            for group in backend.activities.iter().filter_map(|row| row.tool_group.as_deref()) {
                group.hide_previews(&self.tool_groups);
            }
        }
        for state in self.tool_groups.borrow_mut().values_mut() { state.suspend(); }
        for (_, fold) in self.reasoning_summaries.borrow().values() { fold.borrow_mut().suspend(); }
    }

    pub fn suspend_status(&mut self) {
        for scroll in self.backend_scroll.values() { scroll.smooth.set_animation_enabled(false); }
        self.session_feedback.clear();
        self.status_anchor.take();
        self.suspend_activity();
        self.hover.retire();
        self.retire_markdown_motion();
    }

    pub(super) fn status_pointer(&mut self, event: &StatusPointer, admitted: bool) -> bool {
        if self.backend.is_some() { return false; }
        let bot = self.bot_mode;
        if !admitted || !self.view().wave_active(bot) {
            return self.hover.retire();
        }
        self.hover.pointer(event, self.status_immediate)
    }

    /// Returns (status frame changed, keep the host present clock awake).
    pub fn advance_status(&mut self, now: f64, motion: bool, immediate: bool, picker: Option<PickerStatus>) -> (bool, bool) {
        if self.backend.is_some() {
            let (scroll_changed, scroll_ticking) = self.backend_scroll.get(&(self.bot_mode, self.route.clone()))
                .map_or((false, false), |scroll| {
                    scroll.smooth.set_animation_enabled(motion && !immediate && now.is_finite());
                    let state = self.history_viewport.borrow();
                    scroll.smooth.advance_host(motion && !immediate && now.is_finite() && state.input_enabled
                        && state.placement.is_none() && state.merge_placement.is_none() && state.reading_placement.is_none())
                });
            if scroll_changed {
                let scroll = &self.backend_scroll[&(self.bot_mode, self.route.clone())].handle;
                let mut state = self.history_viewport.borrow_mut();
                state.measure_edge_input(scroll);
                state.following = state.latest_layout && state.direction == Some(HistoryEdge::Bottom)
                    && history_edge_at(scroll.offset().y, scroll.max_offset().y, HistoryEdge::Bottom);
            }
            let mode_changed = self.status_immediate != immediate;
            self.status_immediate = immediate;
            let fold_immediate = immediate || !now.is_finite();
            let dt = if motion && !fold_immediate { status_delta(self.status_anchor, now) } else { 0. };
            let fold = &mut self.view().disclosure;
            let fold_changed = fold.advance(dt, fold_immediate);
            let fold_ticking = motion && !fold_immediate && fold.moving();
            self.status_anchor = fold_ticking.then_some(now);
            let immediate_card = fold_immediate;
            let dt = if motion && !immediate_card { status_delta(self.turn_card_anchor, now) } else { 0. };
            let mut card_changed = false;
            let mut card_moving = false;
            for (_, state) in self.turn_cards.borrow().values() {
                let (changed, moving) = state.borrow_mut().advance(dt, immediate_card);
                card_changed |= changed;
                card_moving |= moving;
            }
            let card_ticking = motion && !immediate_card && card_moving;
            self.turn_card_anchor = card_ticking.then_some(now);
            let tool_immediate = immediate_card || !motion;
            let dt = if tool_immediate { 0. } else { status_delta(self.tool_anchor, now) };
            let mut tool_changed = false;
            let mut tool_moving = false;
            for state in self.tool_groups.borrow_mut().values_mut() {
                let (changed, moving) = state.advance(dt, tool_immediate);
                tool_changed |= changed;
                tool_moving |= moving;
            }
            for (_, fold) in self.reasoning_summaries.borrow().values() {
                let (changed, moving) = fold.borrow_mut().advance(dt, tool_immediate);
                tool_changed |= changed;
                tool_moving |= moving;
            }
            let tool_ticking = !tool_immediate && tool_moving;
            self.tool_anchor = tool_ticking.then_some(now);
            let was_enabled = self.markdown_motion;
            if !motion || immediate || !now.is_finite() {
                self.retire_markdown_motion();
                return (scroll_changed || mode_changed || fold_changed || was_enabled || card_changed || tool_changed, false);
            }
            self.markdown_motion = true;
            let pending = self.markdown_receipts.pending();
            if pending {
                self.markdown_now += status_delta(self.markdown_anchor, now);
                self.markdown_receipts.advance(self.markdown_now);
            }
            self.markdown_anchor = pending.then_some(now);
            self.markdown_ticking = pending;
            return (scroll_changed || mode_changed || fold_changed || !was_enabled || pending || card_changed || tool_changed,
                scroll_ticking || fold_ticking || pending || card_ticking || tool_ticking);
        }
        let mode_changed = self.status_immediate != immediate;
        self.status_immediate = immediate;
        let bot = self.bot_mode;
        let count = if bot { BOT_STAGES.len() } else { 1 };
        let previous = self.status_anchor;
        let hover = self.hover.clone();
        let view = self.view();
        let receipt_changed = if bot {
            let changed = view.status.picker != picker;
            view.status.sync_picker(picker);
            changed
        } else { false }; // Session picker events arrive once, tagged with their issuing route.
        let wave_visible = view.wave_active(bot);
        let RouteView { status, disclosure, .. } = view;
        let hover_changed = (mode_changed || receipt_changed || !wave_visible) && hover.retire();
        // A picker change supersedes replay before the frame can spend time.
        // The first ordinary frame after any pause only reanchors the clock.
        let previous = if receipt_changed { None } else { previous };
        let next_anchor = (motion && !immediate && now.is_finite() && (wave_visible || disclosure.moving()))
            .then(|| previous.map_or(now, |last| last.max(now)));
        let dt = next_anchor.map_or(0., |now| status_delta(previous, now));
        let fold_changed = disclosure.advance(dt, immediate);
        let settle_wave = wave_visible && immediate && status.wave.moving();
        if settle_wave {
            status.wave.aim(status.stage, count, true);
        } else if wave_visible && dt > 0. {
            hover.advance(dt);
            status.wave.advance(dt);
            if bot && status.advance_replay(dt, count) {
                status.wave.aim(status.stage, count, false);
            }
        } else if wave_visible && previous.is_none() && next_anchor.is_some() {
            status.wave.aim(status.stage, count, false);
        }
        // A completed picker receipt can fold on request without waking the
        // stage clock, exciting a lamp or advancing replay behind the receipt.
        self.status_anchor = next_anchor.filter(|_| wave_visible || disclosure.moving());
        (receipt_changed || hover_changed || settle_wave || fold_changed || (wave_visible && dt > 0.), self.status_anchor.is_some())
    }

    pub fn replay_status(&mut self, picker: Option<PickerStatus>) {
        if self.backend.is_some() || !self.bot_mode { return; }
        self.suspend_status();
        let immediate = self.status_immediate;
        let count = BOT_STAGES.len();
        let status = &mut self.view().status;
        status.sync_picker(picker);
        status.replay(count, immediate);
    }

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

    pub(crate) fn transcript(&mut self, frame: &ChatGlassFrame, forced: bool, blocked: bool,
        link_owner: gpui::WeakEntity<crate::composer_view::MainView>,
    ) -> Div {
        if let Some(backend) = &self.backend {
            let mut transcript = div().w_full().flex_1().min_h(px(0.)).flex().flex_col().overflow_hidden();
            if let Some(notice) = backend.notice() {
                transcript = transcript.child(div().flex_none().px(px(12.)).py(px(8.)).text_size(px(14.))
                    .text_color(ink(forced, MUTED)).child(notice));
            }
            let (generation, scope) = {
                let mut viewport = self.history_viewport.borrow_mut();
                if blocked {
                    viewport.placement = None;
                    viewport.merge_placement = None;
                    viewport.reading_placement = None;
                    viewport.input_enabled = false;
                    viewport.touch_pan = false;
                    viewport.retire_edge();
                }
                (viewport.invalidate(), viewport.gesture.scope)
            };
            let selection = if !blocked && backend.history == BackendHistory::Ready && !backend.rows.is_empty() {
                self.history_focus.clone().map(|focus| {
                    let owner = link_owner.clone();
                    let selection = self.transcript_selection.get_or_insert_with(|| TranscriptSelection::new(
                        gpui_base::TextSelectionScopeId::new(), focus, || false,
                        Rc::new(move |window, cx| owner.update(cx, |view, cx| view.backend_draft_has_preedit(window, cx)).unwrap_or(true)),
                    ));
                    let viewport = self.history_viewport.clone();
                    selection.for_frame(move || {
                        let viewport = viewport.borrow();
                        viewport.generation == generation && viewport.input_enabled
                    })
                })
            } else {
                self.transcript_selection = None;
                None
            };
            if backend.rows.is_empty() {
                // Avoid clamping a saved offset against an empty scroll extent.
                if !self.history_image_atlas.borrow().is_empty() {
                    let atlas = self.history_image_atlas.clone();
                    transcript = transcript.child(canvas(move |_, window, _| {
                        for (_, image) in atlas.take() { let _ = window.drop_image(image); }
                    }, |_, _, _, _| {}).absolute().inset_0());
                }
                // Keep the real measured scroll/input region for Ready
                // physical windows whose entries all live in status.
            }
            let rail = self.history_rail.as_ref().filter(|projection| {
                !blocked && backend.history == BackendHistory::Ready && projection.index.landmarks.len() >= 2
                    && self.history_viewport.borrow().selection == Some(projection.selection)
            }).map(|projection| {
                let owner = link_owner.clone();
                let viewport = self.history_viewport.clone();
                let route = self.route.clone();
                history_rail::Rail { projection: projection.clone(), state: self.history_rail_state.clone(), forced,
                    frame: frame.clone(), gesture: Rc::new(move |window, cx| {
                        let state = viewport.borrow();
                        if state.generation != generation || !state.input_enabled || state.edge_pending { return None; }
                        let gesture = state.gesture;
                        drop(state);
                        owner.update(cx, |view, cx| {
                            (view.workspace_focus_available() && view.history_reading_gesture(&route) == Some(gesture)
                                && !view.backend_draft_has_preedit(window, cx)).then_some(gesture)
                        }).ok().flatten()
                    }),
                }
            });
            if rail.is_none() { *self.history_rail_state.borrow_mut() = history_rail::State::default(); }
            let scroll = self.backend_scroll.entry((self.bot_mode, self.route.clone())).or_default();
            let messages = BackendHistoryRows {
                rows: backend.rows.clone(),
                merge_index: backend.merge_index.clone(),
                notes: backend.notes.clone(),
                entities: self.backend_entities.clone(),
                image_atlas: self.history_image_atlas.clone(),
                turn_cards: self.turn_cards.clone(),
                frame: frame.clone(),
                forced,
                scroll: scroll.clone(),
                viewport: self.history_viewport.clone(),
                generation,
                blocked,
                ready: backend.history == BackendHistory::Ready,
                markdown_motion: self.markdown_motion,
                markdown_now: self.markdown_now,
                markdown_ticking: self.markdown_ticking,
                markdown_receipts: self.markdown_receipts.clone(),
                links: self.markdown_links.clone(),
                row_actions: !self.bot_mode,
                selection: selection.clone(),
                link_owner: link_owner.clone(),
            };
            if blocked || forced || self.status_immediate { scroll.smooth.set_animation_enabled(false); }
            let input = HistoryScrollInput { handle: scroll.handle.clone(), smooth: scroll.smooth.clone(),
                owner: link_owner, viewport: self.history_viewport.clone(),
                scope, focus: self.history_focus.clone(), focus_color: ink(forced, ACCENT), selection };
            // The navigation gutter belongs to this pane, independent of index
            // arrival/hover/pending state. Row layout and all reading receipts
            // continue to use their actual bounds inside the narrower column.
            let messages = history_rail::transcript_column(messages);
            return transcript.child(scroll_region_with_reading("backend-chat-history", &scroll.handle, blocked, messages, Some(input))
                .flex_1().min_h(px(0.)).when_some(rail, |d, rail| d.child(rail)));
        }
        if !self.bot_mode && (self.route.is_empty() || local_draft_id(false, &self.route).is_some()) {
            return div().w_full().flex_1().min_h(px(0.));
        }
        let sample = Sample::for_route(self.bot_mode, &self.route);
        let view = self.view();
        let mut messages = div().w_full().flex_shrink_0().flex().flex_col().gap(px(18.))
            .pt(px(18.)).pb(px(14.)).pr(px(12.));
        messages = messages.child(div().text_size(px(14.)).text_color(ink(forced, MUTED))
            .child("本地对话示例"));
        for (user, text) in [(true, sample.prompt), (false, sample.reply),
            (true, sample.follow_up), (false, sample.closing)] {
            if !text.is_empty() {
                messages = messages.child(message(user, text, frame, forced));
            }
        }
        scroll_region("chat-history", &view.transcript, blocked, history_rail::transcript_column(messages)).flex_1().min_h(px(0.))
    }

    fn backend_activity_body(&self, enabled: bool, forced: bool, window: &Window, cx: &App) -> Div {
        let mut body = div().relative().w_full().min_w_0().flex_shrink_0().flex().flex_col().gap_2().py_1();
        let mut images = HashMap::new();
        if let (Some(backend), Some(owner)) = (&self.backend, &self.activity_owner) {
            let generation = self.activity_generation;
            let immediate = forced || cx.reduce_motion() || !window.is_window_active();
            for row in backend.activities.iter() {
                if let (Some(key), Some(summary)) = (row.render_key, &row.reasoning_summary) {
                    body = body.child(reasoning_summary_view::render(key, summary, reasoning_summary_view::Controls {
                        owner: owner.clone(), states: self.reasoning_summaries.clone(), generation, enabled, immediate, forced,
                    }));
                }
                if let Some(group) = &row.tool_group {
                    body = body.child(tool_group_view::render(group, tool_group_view::Controls {
                        owner: owner.clone(), states: self.tool_groups.clone(), generation, enabled, immediate, forced,
                    }, |image| { images.entry(image.id).or_insert_with(|| image.clone()); }));
                }
            }
        }
        self.finish_activity_layout(body, images)
    }

    fn finish_activity_layout(&self, body: Div, images: HashMap<gpui::ImageId, std::sync::Arc<gpui::RenderImage>>) -> Div {
        let atlas = self.activity_image_atlas.clone();
        let groups = self.tool_groups.clone();
        let summaries = self.reasoning_summaries.clone();
        body.child(canvas(move |_, window, _| {
            for (id, image) in atlas.replace(images) {
                if !atlas.borrow().contains_key(&id) { let _ = window.drop_image(image); }
            }
            for state in groups.borrow_mut().values_mut() { state.layout_applied(); }
            for (_, fold) in summaries.borrow().values() { fold.borrow_mut().layout_applied(); }
        }, |_, _, _, _| {}).absolute().w(px(0.)).h(px(0.)))
    }

    pub fn render(
        &mut self,
        frame: &ChatGlassFrame,
        forced: bool,
        blocked: bool,
        space: StatusSpace,
        effects: bool,
        window: &Window, cx: &App,
        pointer: impl Fn(StatusPointer, &mut Window, &mut App) + 'static,
        press: impl Fn(StatusAction, &MouseDownEvent, &mut Window, &mut App) + 'static,
        activate: impl Fn(StatusAction, &ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Div {
        let backend = self.backend.as_ref().map(|backend| {
            (backend.status_label(), backend.busy, backend.activities.len())
        });
        let queue_slot = self.queue_slot.clone().filter(|_| backend.is_some() && !self.bot_mode);
        let command = self.command_drawer_present(cx);
        let queue_summary = queue_slot.as_ref().and_then(|slot| crate::backend_interactions::QueueDrawer::summary(slot, cx));
        let has_activity = backend.as_ref().is_none_or(|(_, _, len)| *len != 0);
        let can_disclose = Self::status_action_fits(space, StatusAction::Detail);
        let activity_body = if !command && backend.is_some() && can_disclose && self.view().disclosure.amount > 0. {
            let interactive = !blocked && effects && self.view().disclosure.open && self.view().disclosure.amount == 1.;
            self.backend_activity_body(interactive, forced, window, cx)
        } else { self.finish_activity_layout(div(), HashMap::new()) };
        let bot = self.bot_mode;
        let immediate = self.status_immediate;
        let sample = Sample::for_route(bot, &self.route);
        let hover = self.hover.clone();
        let press = Rc::new(press);
        let activate = Rc::new(activate);
        let button = |id: ElementId, action, enabled: bool| {
            let press = press.clone();
            let activate = activate.clone();
            // Keep the shared Composer glass exposed and its text focus visible.
            Button::new(id).disabled(!enabled).tab_stop(enabled).border_0()
                .when(enabled, |b| b.cursor_pointer()
                    .capture_any_mouse_down(move |event, window, cx| press(action, event, window, cx)))
                .focus_visible(|s| s.border_0().underline())
                .on_click(move |event, window, cx| activate(action, event, window, cx))
        };
        let session_row = self.session_controls.as_ref().map(|controls| {
            let owner = self.activity_owner.clone();
            session_status_controls::row(controls, self.session_generation, &self.session_feedback,
                !blocked && effects && owner.is_some() && gpui_base::active_focus_trap(window, cx).is_none(),
                forced, immediate, &button, move |action, over, window, cx| {
                    if let Some(owner) = &owner {
                        let _ = owner.update(cx, |this, cx| this.status_control_hover(action, over, window, cx));
                    }
                })
        });
        let command_owner = self.activity_owner.clone();
        let view = self.view();
        let expanded = view.disclosure.open && can_disclose;
        let amount = if can_disclose { view.disclosure.amount } else { 0. };
        let selected = backend.is_none() && !bot && view.selected_record.is_some() && amount > 0.;
        let interactive = !blocked && expanded && amount == 1.;
        let header_height = space.header;
        let shape = ComposerShape::new(header_height);
        let detail_height = space.detail * amount;
        let state = &view.status;
        let wave_active = backend.is_none() && view.wave_active(bot);
        let lamps = frame.status_lamps(forced, blocked || !effects, !wave_active);
        let pointer = (effects && !forced && !blocked && wave_active)
            .then(|| -> status_hover::PointerListener { Rc::new(pointer) });
        let backend_status = backend.is_some();
        let (track, count, detail_label, description) = if let Some((label, busy, len)) = backend {
            let count = if command { "命令选项".to_owned() } else { format!("活动 {len}") };
            let mut detail = format!("{}，{label}", if !can_disclose { "放大窗口可查看详情" } else if expanded { "收起详情" } else { "展开详情" });
            if command || has_activity { detail.push_str(&format!("，{count}")); }
            if let Some(queue) = &queue_summary { detail.push_str(&format!("，{queue}")); }
            (div().flex_1().min_w_0().truncate().text_size(px(15.))
                .when(busy, |d| d.font_weight(gpui::FontWeight::SEMIBOLD))
                .text_color(ink(forced, if busy { ACCENT } else { FOREGROUND })).child(label), count, detail, "")
        } else if bot {
            let (source, receipt, description) = status_copy(state, sample);
            let receipt_labels = [source];
            let labels = if receipt { &receipt_labels[..] } else { BOT_STAGES };
            let active = if receipt { 0 } else { state.stage };
            let count = if receipt { "回执".to_owned() } else { format!("{}/{}", active + 1, labels.len()) };
            let mut label = format!("{source}，{count} {}，{}详情", labels[active], if expanded { "收起" } else { "展开" });
            if state.replay.is_some() && !immediate { label.push_str("，回放中"); }
            if expanded && space.detail < 36. { label.push_str(&format!("：{description}")); }
            (stage_track(labels, active, state.wave_frame(BOT_STAGES.len()), forced, header_height, lamps, hover, pointer),
                count, label, description)
        } else {
            let headline = view.activity.headline();
            let count = format!("工具记录 {}", view.activity.records().len());
            let label = if can_disclose {
                format!("{headline}，{}{count}", if expanded { "收起" } else { "展开" })
            } else { format!("{headline}，{count}，放大窗口可查看记录") };
            let track = if wave_active {
                stage_track(&[headline], 0, state.wave.frame(0, 1), forced, header_height, lamps, hover, pointer)
            } else {
                div().flex_1().min_w_0().px(px(6.)).truncate().text_size(px(15.))
                    .text_color(ink(forced, FOREGROUND)).child(headline)
            };
            (track, count, label, "")
        };
        let replay_label = if immediate { "本地步进" } else { "本地回放" };
        let toggle = button("chat-status-toggle".into(), StatusAction::Detail, !blocked && can_disclose)
            .track_focus(view.toggle_focus.get_or_insert_with(|| cx.focus_handle()))
            .aria_expanded(expanded).h_full().rounded(px(6.)).flex().items_center()
            .accessibility_label(detail_label);
        let chevron = canvas(|_, _, _| (), move |bounds, _, window, _| paint_icon(ControlIcon::ChevronDown,
            bounds, std::f32::consts::PI * amount, [1.; 2], window)).w(px(13.)).h(px(13.));
        let count = (!selected && (command || has_activity)).then(|| div().w(px(if bot { 27. } else { 80. }))
            .max_w(gpui::relative(if bot { 0.23 } else { 0.34 }))
            .truncate().text_center().text_color(ink(forced, MUTED)).child(count));
        let controls = div().h_full().flex_1().min_w_0().flex().items_center().gap(px(2.)).overflow_hidden();
        let controls = if backend_status {
            // Let the metadata clip inside its own lane before it can crowd
            // the real pointer/keyboard target at the end of the header.
            controls.child(div().h_full().flex_1().min_w_0().flex().items_center().gap(px(2.)).overflow_hidden()
                .children(session_row).child(track).children(count)
                .children(queue_summary.as_ref().map(|label| div().text_size(px(12.)).text_color(ink(forced, MUTED))
                    .max_w(gpui::relative(0.40)).truncate().child(label.clone()))))
                .child(toggle.w(px(32.)).max_w(gpui::relative(1.)).min_w_0().px(px(0.)).flex_shrink_0().justify_center()
                    .focus_visible(|s| s.border_1().border_color(rgb(0xffffff)))
                    .child(chevron.flex_none().max_w(gpui::relative(1.))))
        } else {
            controls.children(session_row).child(toggle.flex_1().min_w_0().gap(px(3.)).overflow_hidden().child(track)
                .children(count).child(chevron.max_w(gpui::relative(0.37))))
        };
        let strip = status_strip(header_height).child(cap_spacer(&shape)).child(controls
            .when(selected, |d| d.child(session_activity_view::back(interactive, forced, &button)
                .track_focus(view.focus.back_handle(cx)).self_center().w(px(78.)).max_w(gpui::relative(0.34)).h_full()))
            .when(bot && state.replay_allowed(), |d| d.child(button("chat-status-replay".into(), StatusAction::Replay, !blocked)
                .w(px(56.)).max_w(gpui::relative(0.38)).min_w(px(0.)).flex_shrink_0().h_full().rounded(px(6.))
                .text_color(ink(forced, FOREGROUND)).accessibility_label(replay_label)
                .child(div().w_full().truncate().text_center().child(replay_label)))))
            .child(cap_spacer(&shape));
        let header = div().w_full().h(px(header_height)).flex_none().flex().items_center().child(strip);
        // The parent owns the only glass and forced-colors outline. Keep the
        // header whole if transient editor growth consumes the detail's space.
        let mut status = div().w_full().h(px(header_height + detail_height)).min_h(px(header_height))
            .flex_shrink_1().flex().flex_col().child(header);
        if detail_height > 0. {
            let body = if let Some(panel) = queue_slot.as_ref().filter(|_| command) {
                // Give command options the whole scroll lane; keep the activity
                // offset intact for when the command surface closes.
                div().w_full().min_w_0().flex_none()
                    .when(interactive && effects, |body| body.capture_any_mouse_down(move |event, window, cx| {
                        if event.button != gpui::MouseButton::Left { return; }
                        // Preserve editor focus; check preedit before mouse-down can end it.
                        let admitted = command_owner.as_ref().is_some_and(|owner| owner.update(cx, |view, cx| {
                            view.command_drawer_press(window, cx)
                        }).unwrap_or(false));
                        window.prevent_default();
                        if !admitted { cx.stop_propagation(); }
                    }))
                    .child(CommandDrawer { panel: panel.clone(), interactive: interactive && effects })
                    .child(activity_body.absolute().w(px(0.)).h(px(0.)))
            } else if backend_status {
                div().w_full().flex().flex_col()
                    .children(queue_slot.filter(|_| queue_summary.is_some()).map(|panel| {
                        div().id("composer-status-queue-slot").w_full().flex_none()
                            .child(crate::backend_interactions::QueueDrawer { panel, interactive: interactive && effects })
                    }))
                    .child(activity_body)
                    .when(!has_activity && queue_summary.is_none(), |body| body.child(div().min_w_0()
                        .text_size(px(14.)).line_height(px(20.)).text_color(ink(forced, MUTED)).child("暂无活动记录")))
            } else if bot {
                div().w_full().flex_shrink_0().px(px(4.)).py(px(6.)).text_size(px(16.)).line_height(px(24.))
                    .text_color(ink(forced, FOREGROUND)).child(description)
            } else { session_activity_view::body(&view.activity, view.selected_record, interactive, forced, button,
                &mut view.focus, &view.detail, space.detail - CAP_CLEARANCE, window, cx) };
            let (scroll_id, scroll) = if command {
                ("chat-command-detail", &view.command_scroll)
            } else if backend_status {
                ("chat-activity-detail", &view.detail)
            } else if !bot && view.selected_record.is_some() {
                ("session-record-detail", &view.record_scroll)
            } else { ("chat-detail", &view.detail) };
            // Anchor the full scroll viewport to the editor's top, with clearance
            // inside the status section. Reveal only changes the clip and opacity.
            let detail = div().absolute().left_0().right_0().bottom(px(CAP_CLEARANCE))
                .h(px((space.detail - CAP_CLEARANCE).max(0.))).flex().opacity(amount)
                .child(cap_spacer(&shape))
                .child(scroll_region(scroll_id, scroll, !interactive || command && !effects, body)
                    .flex_1().min_w_0().min_h(px(0.)))
                .child(cap_spacer(&shape));
            status = status.child(div().relative().w_full().min_h(px(0.)).flex_1().overflow_hidden().child(detail));
        } else if backend_status {
            status = status.child(activity_body.absolute().w(px(0.)).h(px(0.)));
        }
        status
    }
}

impl BackendChat {
    fn notice(&self) -> Option<SharedString> {
        match &self.history {
            BackendHistory::Unloaded if self.rows.is_empty() => Some("尚未载入对话".into()),
            BackendHistory::Unloaded => None,
            BackendHistory::Loading if self.rows.is_empty() => Some("正在读取对话…".into()),
            BackendHistory::Loading => None,
            BackendHistory::Ready if self.rows.is_empty() => Some("暂无可显示的消息".into()),
            BackendHistory::Ready => None,
            BackendHistory::Error(_) if !self.rows.is_empty() => None,
            BackendHistory::Error(detail) if detail.is_empty() => Some("读取对话失败".into()),
            BackendHistory::Error(detail) => Some(format!("读取对话失败：{detail}").into()),
            BackendHistory::WithNotes(..) => None, // Unpacked at publication.
        }
    }

    fn status_label(&self) -> SharedString {
        if self.status_label.is_empty() {
            if self.busy { "处理中".into() } else { "状态待同步".into() }
        } else { self.status_label.clone() }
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

fn scroll_region(id: &'static str, handle: &ScrollHandle, blocked: bool, content: impl IntoElement) -> Div {
    scroll_region_with_reading(id, handle, blocked, content, None)
}

fn scroll_region_with_reading(id: &'static str, handle: &ScrollHandle, blocked: bool,
    content: impl IntoElement, reading: Option<HistoryScrollInput>,
) -> Div {
    let mut viewport = div().id(id).w_full().flex_1().min_h(px(0.)).track_scroll(handle)
        // The backend owns the clamped write in the same handler that samples
        // the pre-input offset. GPUI's built-in wheel handler writes an unclamped
        // delta before this bubble callback. Hidden overflow still tracks the
        // real extent and clips via the existing GPUI ScrollHandle.
        .when(!blocked && reading.is_none(), |d| d.overflow_y_scroll())
        .when(blocked || reading.is_some(), |d| d.overflow_hidden())
        .child(content);
    if !blocked {
        if let Some(input) = reading.clone() {
            let measured = input.smooth.clone();
            let pointer = input.smooth.clone();
            viewport = viewport.child(canvas(move |_, window, cx| {
                measured.measure_host(window, cx);
            }, move |_, _, window, _| {
                let pointer = pointer.clone();
                window.on_mouse_event(move |_: &MouseDownEvent, phase, _, _| {
                    if phase == gpui::DispatchPhase::Capture { pointer.cancel(); }
                });
            }).absolute().size(px(0.)));
            if let Some(focus) = input.focus.clone() {
                let keyboard = input.clone();
                let focus_color = input.focus_color;
                viewport = viewport.track_focus(&focus).border_1().border_color(gpui::transparent_black())
                    .focus_visible(move |d| d.border_color(focus_color))
                    .on_key_down(move |event, window, cx| {
                        if !focus.is_focused(window) { return; }
                        keyboard.smooth.cancel();
                        if !window.is_window_active() || event.prefer_character_input
                            || event.keystroke.modifiers.modified() { return; }
                        let key = event.keystroke.key.as_str();
                        let (edge, distance) = match key {
                            "up" => (HistoryEdge::Top, px(40.)), "down" => (HistoryEdge::Bottom, px(40.)),
                            "pageup" => (HistoryEdge::Top, keyboard.handle.bounds().size.height * 0.9),
                            "pagedown" => (HistoryEdge::Bottom, keyboard.handle.bounds().size.height * 0.9),
                            "home" => (HistoryEdge::Top, keyboard.handle.max_offset().y),
                            "end" => (HistoryEdge::Bottom, keyboard.handle.max_offset().y),
                            _ => return,
                        };
                        let mut state = keyboard.viewport.borrow_mut();
                        if !state.record_input(keyboard.scope) { return; }
                        state.directed_input(&keyboard.handle, edge, EdgeStroke::Key { repeat: event.is_held });
                        keyboard.scroll_by(if edge == HistoryEdge::Top { distance } else { -distance });
                        state.following = state.latest_layout && edge == HistoryEdge::Bottom
                            && history_edge_at(keyboard.handle.offset().y, keyboard.handle.max_offset().y, HistoryEdge::Bottom);
                        window.refresh();
                        cx.stop_propagation();
                    });
            }
            if let Some(selection) = input.selection.clone() {
                viewport = viewport.on_action(move |_: &gpui_base::input::Copy, window, cx| {
                    if !selection.copy(window, cx) { cx.propagate(); }
                });
            }
            viewport = viewport.on_scroll(move |event, window, cx| {
                // Bubble/hitbox admission gives nested scroll controls priority.
                let preedit = input.owner.update(cx, |view, cx| view.backend_draft_has_preedit(window, cx)).unwrap_or(true);
                let mut state = input.viewport.borrow_mut();
                if !window.is_window_active() || !state.input_enabled || state.gesture.scope != input.scope { return; }
                let touch = event.source == gpui::ScrollSource::Touch;
                if touch {
                    match event.touch_phase {
                        gpui::TouchPhase::Started => { state.touch_pan = true; state.edge_latch = EdgeLatch::default(); }
                        gpui::TouchPhase::Cancelled => { input.smooth.cancel(); state.touch_pan = false; state.retire_edge(); return; }
                        gpui::TouchPhase::Ended => state.touch_pan = false,
                        _ => {},
                    }
                }
                let delta = event.delta.pixel_delta(window.line_height());
                if !f32::from(delta.y).is_finite() || delta.y == px(0.) || !state.record_input(input.scope) { return; }
                let edge = if delta.y > px(0.) { HistoryEdge::Top } else { HistoryEdge::Bottom };
                // Touch inertia uses Moved packets after the physical Ended.
                // It may continue scrolling locally, with no pagination intent.
                if (!touch || state.touch_pan) && !event.modifiers.modified() {
                    let stroke = if touch { EdgeStroke::Touch } else { EdgeStroke::Wheel(Instant::now()) };
                    state.directed_input(&input.handle, edge, stroke);
                } else if event.modifiers.modified() {
                    state.retire_edge();
                } else {
                    state.edge_armed = false;
                    state.edge_input = None;
                }
                if preedit || cx.reduce_motion() || !input.smooth.host_wheel(event, window) {
                    input.scroll_by(delta.y);
                }
                state.following = state.latest_layout && edge == HistoryEdge::Bottom
                    && history_edge_at(input.handle.offset().y, input.handle.max_offset().y, HistoryEdge::Bottom);
                window.refresh();
                cx.stop_propagation();
            });
        }
    }
    div().relative().w_full().overflow_hidden().flex().flex_col().child(viewport)
        .when(!blocked, |d| {
            let bar = match reading {
                Some(input) => Scrollbar::vertical(&input).id(("backend-history-scrollbar", input.scope)),
                None => Scrollbar::vertical(handle),
            };
            d.child(bar.viewport_from_layout())
        })
}

/// Wheel/keyboard/scrollbar receipts wrap the original layout ScrollHandle.
/// Smooth host writes and placements never manufacture input generations.
#[derive(Clone)]
struct HistoryScrollInput {
    handle: ScrollHandle,
    smooth: SmoothScrollHandle,
    owner: gpui::WeakEntity<crate::composer_view::MainView>,
    viewport: Rc<RefCell<HistoryViewport>>,
    scope: u64,
    focus: Option<gpui::FocusHandle>,
    focus_color: gpui::Rgba,
    selection: Option<TranscriptSelection>,
}

impl HistoryScrollInput {
    fn scroll_by(&self, dy: Pixels) {
        self.smooth.cancel();
        let old = self.handle.offset();
        let max = self.handle.max_offset().y;
        self.handle.set_offset(gpui::point(old.x, (old.y + dy).clamp(-max, px(0.))));
    }

    fn record(&self) -> bool {
        self.smooth.cancel();
        let mut state = self.viewport.borrow_mut();
        if !state.record_input(self.scope) { return false; }
        state.retire_edge();
        true
    }
}

impl ScrollbarHandle for HistoryScrollInput {
    fn viewport_bounds(&self) -> Bounds<Pixels> { self.handle.bounds() }
    fn offset(&self) -> gpui::Point<Pixels> { self.handle.offset() }
    fn content_size(&self) -> gpui::Size<Pixels> { ScrollbarHandle::content_size(&self.handle) }
    fn set_offset(&self, offset: gpui::Point<Pixels>) {
        let old = self.handle.offset();
        if self.record() {
            self.handle.set_offset(offset);
            let mut state = self.viewport.borrow_mut();
            state.following = state.latest_layout && offset.y <= old.y
                && self.handle.offset().y == -self.handle.max_offset().y;
        }
    }
    fn start_drag(&self) { self.record(); }
}

type BackendRowEntities = Rc<RefCell<HashMap<u64, Entity<BackendRowView>>>>;
type HistoryImageAtlas = Rc<RefCell<HashMap<gpui::ImageId, std::sync::Arc<gpui::RenderImage>>>>;
type TurnCardStates = Rc<RefCell<HashMap<u64, (Rc<turn_file_card::Card>, Rc<RefCell<turn_file_card::State>>)>>>;

struct BackendRowContent {
    rows: Rc<[BackendRow]>,
    index: usize,
    user_text: SharedString,
    markdown: OwnedBlocks,
    dirty: bool,
}

impl BackendRowContent {
    fn new(rows: Rc<[BackendRow]>, index: usize) -> Self {
        let mut content = Self { rows, index, user_text: SharedString::default(), markdown: OwnedBlocks::default(), dirty: false };
        content.refresh();
        content
    }

    fn refresh(&mut self) {
        self.dirty = false;
        let row = &self.rows[self.index];
        if row.user {
            if self.user_text.as_ref() != row.text.as_str() { self.user_text = row.text.clone().into(); }
            self.markdown = OwnedBlocks::default();
        } else {
            self.user_text = SharedString::default();
            self.markdown.update(&row.text);
        }
    }

    fn update(&mut self, rows: &Rc<[BackendRow]>, index: usize) -> bool {
        // The accepted page is immutable. An unchanged allocation and slot prove
        // exact content equality without inspecting text, including during reveal.
        if Rc::ptr_eq(&self.rows, rows) && self.index == index && !self.dirty { return false; }
        self.rows = rows.clone();
        self.index = index;
        self.refresh();
        true
    }
}

struct BackendRowView {
    content: BackendRowContent,
    frame: ChatGlassFrame,
    forced: bool,
    animate: bool,
    live: bool,
    now: f64,
    receipts: PaintReceipts,
    open_link: Option<MarkdownLinkAction>,
    selection: Option<TranscriptSelection>,
}

impl gpui::Render for BackendRowView {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let row = &self.content.rows[self.content.index];
        if row.user {
            return transcript_user(row, self.content.user_text.clone(), self.content.index, self.selection.as_ref(), &self.frame, self.forced);
        }
        let render_text = || self.content.markdown.render(self.forced, self.animate, self.live, self.now, &self.receipts,
            self.open_link.as_ref(), self.selection.as_ref(), self.content.index);
        message_body(false, render_text(), &self.frame, self.forced)
    }
}

/// Lives immediately inside the tracked Div: its prepaint runs after GPUI has
/// measured and clamped the new extent, but before any row/GlassSurface/hitbox
/// has been prepainted. Apply the difference under GPUI's existing scroll mask.
struct BackendHistoryRows {
    rows: Rc<[BackendRow]>,
    merge_index: Rc<MergeRowIndex>,
    notes: Rc<HashMap<u64, BackendNote>>,
    entities: BackendRowEntities,
    image_atlas: HistoryImageAtlas,
    turn_cards: TurnCardStates,
    frame: ChatGlassFrame,
    forced: bool,
    scroll: BackendScroll,
    viewport: Rc<RefCell<HistoryViewport>>,
    generation: u64,
    blocked: bool,
    ready: bool,
    markdown_motion: bool,
    markdown_now: f64,
    markdown_ticking: bool,
    markdown_receipts: PaintReceipts,
    links: Option<Rc<MarkdownLinkScope>>,
    row_actions: bool,
    selection: Option<TranscriptSelection>,
    link_owner: gpui::WeakEntity<crate::composer_view::MainView>,
}

impl IntoElement for BackendHistoryRows {
    type Element = Self;
    fn into_element(self) -> Self { self }
}

impl BackendHistoryRows {
    fn render_rows(&self, range: std::ops::Range<usize>, window: &mut Window, cx: &mut App) -> Vec<(usize, AnyElement)> {
        let mut previous = self.entities.borrow_mut();
        let animate = self.markdown_motion && self.ready && !self.blocked && !self.forced
            && window.is_visible() && window.is_window_active() && !cx.reduce_motion();
        let unique_render_key = |row: &BackendRow| {
            row.render_key.filter(|key| self.merge_index.unique(MergeRowKey::Message(*key)).is_some())
        };
        self.rows[range.clone()].iter().enumerate().map(|(local, row)| {
            let index = range.start + local;
            let body = self.render_row(index, row, unique_render_key(row), &mut previous, animate, window, cx);
            (index, body)
        }).collect()
    }

    fn render_row(&self, index: usize, row: &BackendRow, unique_key: Option<u64>,
        previous: &mut HashMap<u64, Entity<BackendRowView>>, animate: bool, _window: &mut Window, cx: &mut App,
    ) -> AnyElement {
        use gpui::AppContext;
        let body = (|| {
            if !row.user && row.text.is_empty() && (row.turn_time.is_some() || row.turn_files.is_some())
                && unique_key.and_then(|key| self.notes.get(&key)) != Some(&BackendNote::Compaction)
            {
                return div().into_any_element(); // Metadata-only fallback, no message bubble.
            }
            let Some(key) = unique_key else {
                // Rows without an unambiguous private key retain their existing inert projection.
                if row.user {
                    return message(true, row.text.clone(), &self.frame, self.forced).into_any_element();
                }
                let mut markdown = OwnedBlocks::default();
                markdown.update(&row.text);
                let body = markdown.render(self.forced, false, false, self.markdown_now, &self.markdown_receipts, None, None, index);
                return message_body(false, body, &self.frame, self.forced).into_any_element();
            };
            if self.notes.get(&key) == Some(&BackendNote::Compaction) {
                return div().w_full().flex().justify_center().py(px(4.)).text_sm()
                    .text_color(ink(self.forced, MUTED)).child("上下文已压缩").into_any_element();
            }
            // Live rows converge to SDK rows under the same private render key.
            // SDK identity never participates in the cache or Entity key.
            let open_link: Option<MarkdownLinkAction> = self.links.as_ref().filter(|_| !row.user && self.ready && !self.blocked)
                .map(|scope| {
                    let (scope, rows, owner, document) = (scope.clone(), self.rows.clone(), self.link_owner.clone(), self.generation);
                    MarkdownLinkAction { scope: scope.clone(), activate: Rc::new(move |activation, window, cx| {
                        if !window.is_window_active() || !window.is_visible() { return; }
                        let intent = MarkdownLinkIntent { scope: scope.clone(), rows: rows.clone(), index, activation, document };
                        let _ = owner.update(cx, |view, cx| view.emit_markdown_link(intent, cx));
                    }) }
                });
            let entity = if let Some(entity) = previous.get(&key).cloned() {
                entity.update(cx, |view, _| {
                    view.content.update(&self.rows, index);
                    // Frame owners/actions remain fresh even when immutable text
                    // is reused. Geometry and reveal receipts still run each frame.
                    view.frame = self.frame.clone();
                    view.forced = self.forced;
                    view.animate = animate;
                    view.live = row.latest_page && row.sdk_id.is_none();
                    view.now = self.markdown_now;
                    view.receipts = self.markdown_receipts.clone();
                    view.open_link = open_link;
                    view.selection = self.selection.clone();
                });
                entity
            } else {
                cx.new(|_| BackendRowView {
                    content: BackendRowContent::new(self.rows.clone(), index), frame: self.frame.clone(), forced: self.forced,
                    animate, live: row.latest_page && row.sdk_id.is_none(), now: self.markdown_now,
                    receipts: self.markdown_receipts.clone(), open_link, selection: self.selection.clone(),
                })
            };
            previous.insert(key, entity.clone());
            entity.into_any_element()
        })();
            let note = unique_key.and_then(|key| self.notes.get(&key));
            let body = if let Some(&BackendNote::AssistantError(detail)) = note {
                let detail = div().min_w_0().text_sm().text_color(ink(self.forced, MUTED)).child(detail);
                if row.text.is_empty() { detail.into_any_element() }
                else { div().min_w_0().flex().flex_col().gap(px(4.)).child(body).child(detail).into_any_element() }
            } else { body };
            let body = backend_row_metadata(body, row, self.forced);
            let Some(card) = row.turn_files.as_ref().filter(|_| self.row_actions && self.ready) else { return body; };
            let key = card.changes.user_key;
            let state = self.turn_cards.borrow_mut().entry(key)
                .or_insert_with(|| (card.clone(), Default::default())).1.clone();
            let viewport = self.viewport.clone();
            let generation = self.generation;
            let states = self.turn_cards.clone();
            let disclosure = state.clone();
            let enabled = !self.blocked && !viewport.borrow().edge_pending;
            let controls = turn_file_card::Controls { owner: self.link_owner.clone(), enabled,
                immediate: !animate, forced: self.forced, current: Rc::new(move || {
                    let viewport = viewport.borrow();
                    viewport.generation == generation && viewport.input_enabled && !viewport.edge_pending
                        && states.borrow().get(&key).is_some_and(|(_, state)| Rc::ptr_eq(state, &disclosure))
                }) };
            div().w_full().flex().flex_col().child(body)
                .child(turn_file_card::render(card, &state, &self.frame, controls)).into_any_element()
    }
}

impl Element for BackendHistoryRows {
    type RequestLayoutState = ();
    type PrepaintState = Vec<AnyElement>;

    fn id(&self) -> Option<ElementId> { None }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> { None }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>,
        window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        use gpui::{AppContext, Refineable};
        let mut measurements = self.scroll.measurements.borrow_mut();
        if measurements.sync(&self.rows, &self.merge_index) {
            self.entities.borrow_mut().retain(|key, entity| {
                let Some(index) = self.merge_index.unique(MergeRowKey::Message(*key)) else { return false; };
                entity.update(cx, |view, _| {
                    // Release prior full snapshots and document actions without
                    // parsing hidden Markdown. Refresh lazily on next exposure.
                    view.content.rows = self.rows.clone();
                    view.content.index = index;
                    view.content.dirty = true;
                    view.open_link = None;
                });
                true
            });
        }
        // A single occupied extent replaces offscreen child layouts. Actual
        // variable-height rows are laid out as roots only inside the viewport.
        let mut body = div().w_full().flex_shrink_0().h(measurements.extent());
        let style = gpui::Style::default().refined(body.style().clone());
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>,
        _: &mut (), window: &mut Window, cx: &mut App) -> Vec<AnyElement> {
        let (layouts, mut elements, settled) = self.layout_visible(bounds, window, cx);
        let layouts = &layouts;
        let handle = &self.scroll.handle;
        let viewport = handle.bounds();
        let clip = viewport.intersect(&window.content_mask().bounds)
            .intersect(&Bounds::new(gpui::point(px(0.), px(0.)), window.viewport_size()));
        let old_offset = handle.offset();
        let mut offset = old_offset;
        let mut state = self.viewport.borrow_mut();
        let current = state.generation == self.generation;
        let visible = current && !self.blocked && window.is_visible()
            && clip.size.width > px(0.) && clip.size.height > px(0.);
        if current {
            state.input_enabled = visible && settled;
            let placement = if visible && settled { state.placement.take() } else { None };
            let merge = if visible && settled { state.merge_placement.take() } else { None };
            if !settled { state.measured = None; }
            if !visible {
                // A temporarily empty clip has no geometry receipt. Keep the
                // request for the next owned layout; host retirement clears it.
                state.touch_pan = false;
            }
            if visible && settled {
                // Only the first displayed successful window defaults to the
                // tail. Cached/error frames and later updates never force it.
                let first = !self.scroll.showed_rows.replace(true);
                let latest = self.ready && self.rows.first().is_some_and(|row| row.latest_page);
                state.latest_layout = latest;
                state.following &= latest;
                let max = handle.max_offset().y;
                let reading = state.reading_placement.take();
                let restoring = matches!(&reading, Some((_, ReadingPlacement::Pending(_))));
                let placement = placement.or_else(|| (reading.is_none() && first && self.ready).then_some(
                    if latest { HistoryPlacement::FollowBottom } else { HistoryPlacement::Bottom }));
                if placement.is_some() || restoring { state.following = false; }
                state.reading_placement = match reading {
                    Some((token, ReadingPlacement::Pending(target))) if self.ready => {
                        let (y, result) = self.resolve_reading_placement(&target, layouts, viewport, clip, old_offset, max, window);
                        if let Some(y) = y { offset.y = y; }
                        state.following = latest && y == Some(-max) && result == HistoryReadingPlacementResult::Applied
                            && matches!(&target, HistoryPlacement::Restore(restore) if restore.anchor.is_none());
                        let receipt = if result == HistoryReadingPlacementResult::Pending {
                            ReadingPlacement::Pending(target)
                        } else {
                            ReadingPlacement::Prepared(result)
                        };
                        Some((token, receipt))
                    }
                    other => other,
                };
                if let Some(placement) = placement {
                    offset.y = match placement {
                        HistoryPlacement::Top => px(0.),
                        HistoryPlacement::Bottom => -max,
                        HistoryPlacement::FollowBottom if latest => {
                            state.following = true;
                            -max
                        }
                        HistoryPlacement::FollowBottom => old_offset.y,
                        HistoryPlacement::Restore(_) => old_offset.y,
                        HistoryPlacement::Jump { entry_id } => {
                            if let Some(index) = self.unique_sdk_user(&entry_id).filter(|&i| layouts.exact[i]) {
                                let y = Self::placement_y(layouts.bounds(index, window), viewport, old_offset, max, px(0.), window);
                                let visible_target = window.with_element_offset(gpui::point(px(0.), y - old_offset.y), |window|
                                    history_row_relative_y(layouts.bounds(index, window), viewport, clip).is_some());
                                if visible_target { state.jumped_to = Some(entry_id); y } else { old_offset.y }
                            } else { old_offset.y }
                        }
                        HistoryPlacement::Preserve { entry_id, relative_y } => {
                            if !entry_id.is_empty() && f32::from(relative_y).is_finite()
                                && let Some(index) = self.merge_index.unique_sdk(&entry_id)
                                && layouts.exact[index]
                            {
                                Self::placement_y(layouts.bounds(index, window), viewport, old_offset, max, relative_y, window)
                            } else { old_offset.y }
                        }
                    };
                } else if state.following && !restoring {
                    offset.y = -max;
                } else if !restoring && self.ready && let Some(merge) = merge
                    && merge.gesture == state.gesture
                {
                    // The first retained visible row with a reachable measured top wins.
                    let epsilon = px(0.5 / window.scale_factor());
                    for (key, relative_y) in merge.rows {
                        let Some(index) = self.merge_index.unique(key).filter(|&i| layouts.exact[i]) else { continue; };
                        let layout = layouts.bounds(index, window);
                        if history_row_relative_y(layout, viewport, clip) == Some(relative_y) {
                            break;
                        }
                        let y = Self::placement_y(layout, viewport, old_offset, max, relative_y, window);
                        let actual = window.with_element_offset(gpui::point(px(0.), y - old_offset.y), |window|
                            history_row_relative_y(layouts.bounds(index, window), viewport, clip));
                        if actual.is_some_and(|actual| (actual - relative_y).abs() <= epsilon) {
                            offset.y = y;
                            break;
                        }
                    }
                }
                if offset != old_offset { handle.set_offset(offset); }
            }
        }
        let gesture = state.gesture;
        let following = state.following;
        drop(state);
        let max_y = handle.max_offset().y;

        window.with_element_offset(offset - old_offset, |window| {
            if visible && settled {
                let MeasuredRows { top, bottom, anchor, any_visible, merge_rows } =
                    self.measure_rows(layouts, viewport, clip, self.ready && !following, window);
                let mut state = self.viewport.borrow_mut();
                state.measured = Some(HistoryGeometry {
                    ready: self.ready,
                    viewport, offset, top, bottom, max_y, merge_rows,
                    last_user: self.merge_index.last_sdk_user(&self.rows).cloned(),
                    reading: (self.ready && any_visible).then_some(HistoryReadingMeasurement {
                        anchor, at_bottom: offset.y == -max_y, following, clip, gesture,
                    }),
                });
                let had_edge = state.edge_input.is_some();
                state.measure_edge_input(handle);
                if !had_edge && state.edge_input.is_some() { window.refresh(); }
            }
            let mut images = HashMap::new();
            elements.retain_mut(|(i, row)| {
                let bounds = layouts.bounds(*i, window);
                if !visible || history_row_relative_y(bounds, viewport, clip).is_none() { return false; }
                if let Some(strip) = &self.rows[*i].user_images {
                    for image in strip.images() { images.insert(image.id, image.clone()); }
                }
                row.prepaint_at(bounds.origin, window, cx);
                true
            });
            for (id, image) in self.image_atlas.replace(images) {
                if !self.image_atlas.borrow().contains_key(&id) { let _ = window.drop_image(image); }
            }
        });
        elements.into_iter().map(|(_, element)| element).collect()
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>,
        _: &mut (), elements: &mut Vec<AnyElement>, window: &mut Window, cx: &mut App) {
        // GPUI paints from each row's stored prepaint bounds.
        self.markdown_receipts.clear();
        if let Some(selection) = &self.selection { selection.watch_pointer(window); }
        for row in elements { row.paint(window, cx); }
        {
            let mut state = self.viewport.borrow_mut();
            if state.generation == self.generation && state.input_enabled
                && let Some((_, receipt @ ReadingPlacement::Prepared(_))) = &mut state.reading_placement
                && let ReadingPlacement::Prepared(result) = std::mem::replace(receipt, ReadingPlacement::Finished(HistoryReadingPlacementResult::Retired))
            {
                *receipt = ReadingPlacement::Finished(result);
            }
        }
        let viewport = self.viewport.borrow();
        if viewport.generation != self.generation || !viewport.input_enabled {
            self.markdown_receipts.clear();
        } else if !self.markdown_ticking && self.markdown_receipts.pending() {
            // Bootstrap the existing host clock after actual paint, including
            // when a scroll first exposes pending Markdown. No timer/worker.
            let (viewport, generation, receipts) = (self.viewport.clone(), self.generation, self.markdown_receipts.clone());
            window.on_next_frame(move |window, cx| {
                let viewport = viewport.borrow();
                if viewport.generation == generation && viewport.input_enabled && receipts.pending()
                    && window.is_visible() && window.is_window_active() && !cx.reduce_motion()
                { window.refresh(); }
            });
        }
    }
}

impl BackendHistoryRows {
    /// Keep the physical ScrollHandle, trial/snapping and relay geometry as one
    /// owner. A nested ListState introduces a second scroll domain; deferred
    /// root layout instead reuses the existing physical extent and host clock.
    fn layout_visible(&self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App)
        -> (HistoryLayouts, Vec<(usize, AnyElement)>, bool)
    {
        use gpui::{AvailableSpace, size};
        let viewport = self.scroll.handle.bounds();
        let clip = viewport.intersect(&window.content_mask().bounds);
        let width = (bounds.size.width - px(12.)).max(px(0.));
        let mut measurements = self.scroll.measurements.borrow_mut();
        // Reflow invalidates heights, while the previously displayed row top
        // remains a real reference for this frame's prefix compensation.
        let previous_start = measurements.index_at(clip.top() - bounds.top());
        let previous_measured = measurements.exact.get(previous_start) == Some(&true);
        if measurements.width != width || measurements.scale != window.scale_factor() || measurements.forced != self.forced {
            measurements.width = width;
            measurements.scale = window.scale_factor();
            measurements.forced = self.forced;
            measurements.exact.fill(false);
        }
        let before = measurements.extent();
        let tops = measurements.tops();
        let mut reading_top = clip.top() - bounds.top();
        let state = self.viewport.borrow();
        let placement = state.placement.as_ref().or_else(|| state.reading_placement.as_ref().and_then(|(_, placement)| {
            if let ReadingPlacement::Pending(target) = placement { Some(target) } else { None }
        }));
        let merge_anchor = state.merge_placement.as_ref().filter(|merge| merge.gesture == state.gesture)
            .and_then(|merge| merge.rows.iter().find_map(|(key, y)| self.merge_index.unique(*key).map(|i| (i, *y))));
        let target = match placement {
            Some(HistoryPlacement::Jump { entry_id }) | Some(HistoryPlacement::Preserve { entry_id, .. }) =>
                self.merge_index.unique_sdk(entry_id),
            Some(HistoryPlacement::Restore(restore)) => restore.anchor.as_ref().and_then(|anchor|
                self.unique_sdk_user(&anchor.user).or_else(|| anchor.relay.as_ref()
                    .and_then(|relay| self.merge_index.unique_sdk(&relay.entry)))),
            _ => None,
        }.or_else(|| merge_anchor.map(|(i, _)| i));
        if let Some(i) = target {
            let relative = match placement {
                Some(HistoryPlacement::Preserve { relative_y, .. }) => *relative_y,
                Some(HistoryPlacement::Restore(restore)) => restore.anchor.as_ref().map_or(px(0.), |a|
                    if self.unique_sdk_user(&a.user).is_some() { a.relative_y }
                    else { a.relay.as_ref().map_or(a.relative_y, |relay| relay.relative_y) }),
                _ => merge_anchor.map_or(px(0.), |(_, y)| y),
            };
            let clearance = match placement {
                Some(HistoryPlacement::Restore(restore)) if restore.anchor.as_ref().is_some_and(|anchor| anchor.legacy) =>
                    clip.top() - viewport.top() + px((0.38 * f32::from(clip.size.height)).min(260.)),
                _ => px(0.),
            };
            reading_top = tops[i] - relative - clearance;
        } else if matches!(placement, Some(HistoryPlacement::Top)) {
            reading_top = px(0.);
        } else if state.following || !self.scroll.showed_rows.get()
            || matches!(placement, Some(HistoryPlacement::Bottom | HistoryPlacement::FollowBottom))
            || matches!(placement, Some(HistoryPlacement::Restore(restore)) if restore.anchor.is_none())
        {
            reading_top = (before - viewport.size.height).max(px(0.));
        }
        let restore_user = match placement {
            Some(HistoryPlacement::Restore(restore)) => restore.anchor.as_ref()
                .and_then(|anchor| self.unique_sdk_user(&anchor.user)),
            _ => None,
        };
        let restore_relay = match placement {
            Some(HistoryPlacement::Restore(restore)) => restore.anchor.as_ref()
                .and_then(|anchor| anchor.relay.as_ref())
                .and_then(|relay| self.merge_index.unique_sdk(&relay.entry)),
            _ => None,
        };
        let compensate = placement.is_none() && merge_anchor.is_none() && !state.following && self.scroll.showed_rows.get();
        drop(state);
        // Start at pixel coverage, including deep offsets within a turn. A
        // distant user anchor gets one necessary gap measurement per frame;
        // its entire turn never becomes a hidden root-layout fallback.
        let start = measurements.index_at(reading_top);
        let anchor_start = restore_user.or(restore_relay)
            .or_else(|| self.rows.get(..=start).and_then(|rows| rows.iter().rposition(|row| row.user)));
        let necessary = anchor_start.map(|anchor|
            anchor.min(start).min(restore_relay.unwrap_or(start))..=anchor.max(start).max(restore_relay.unwrap_or(start)));
        let compensate = compensate && (measurements.exact.get(start) == Some(&true)
            || (start == previous_start && previous_measured));
        let mut elements = Vec::new();
        let mut y = tops.get(start).copied().unwrap_or(px(18.));
        let bottom = reading_top + viewport.size.height;
        let can_measure = window.is_visible() && clip.size.width > px(0.) && clip.size.height > px(0.);
        if can_measure {
            let mut i = start;
            // Pixel coverage, with no fixed row-count ceiling. Offscreen roots
            // never prepaint or register glass, selection leaves or hitboxes.
            while i < self.rows.len() && y < bottom {
                let (_, mut element) = self.render_rows(i..i + 1, window, cx).pop().unwrap();
                let measured = element.layout_as_root(size(AvailableSpace::Definite(width), AvailableSpace::MinContent), window, cx);
                let height = measured.height.max(px(0.));
                measurements.heights[i] = height;
                measurements.exact[i] = true;
                y += height + px(18.);
                elements.push((i, element));
                i += 1;
            }
            // A target near the tail is clamped by the physical scroll range.
            // Fill the exposed space upward using real rows, just as List does.
            if i == self.rows.len() {
                let mut leading = start;
                let mut covered = y - tops.get(start).copied().unwrap_or(px(18.));
                while leading > 0 && covered < viewport.size.height {
                    leading -= 1;
                    let (_, mut element) = self.render_rows(leading..leading + 1, window, cx).pop().unwrap();
                    let measured = element.layout_as_root(size(AvailableSpace::Definite(width), AvailableSpace::MinContent), window, cx);
                    let height = measured.height.max(px(0.));
                    measurements.heights[leading] = height;
                    measurements.exact[leading] = true;
                    covered += height + px(18.);
                    elements.push((leading, element));
                }
                elements.sort_unstable_by_key(|(i, _)| *i);
            }
            // Saving a user-relative offset requires real heights all the way
            // to the reading reference. Initial tail exposure can leave a huge
            // preceding assistant unmeasured. Retire one such gap now, without
            // prepaint, hit testing, selection leaves or optical registration.
            if let Some(necessary) = necessary.clone()
                && let Some(i) = measurements.next_gap(necessary)
            {
                let (_, mut element) = self.render_rows(i..i + 1, window, cx).pop().unwrap();
                let measured = element.layout_as_root(size(AvailableSpace::Definite(width), AvailableSpace::MinContent), window, cx);
                measurements.heights[i] = measured.height.max(px(0.));
                measurements.exact[i] = true;
            }
        }
        let necessary_pending = necessary.is_some_and(|necessary| measurements.next_gap(necessary).is_some());
        let new_tops = measurements.tops();
        if compensate && let (Some(old), Some(new), Some(row)) = (tops.get(start), new_tops.get(start), self.rows.get(start))
            && old != new && let Some(key) = row.merge_key()
            && self.merge_index.unique(key) == Some(start)
        {
            let mut state = self.viewport.borrow_mut();
            state.merge_placement = Some(MergePlacement { gesture: state.gesture,
                rows: vec![(key, bounds.top() + *old - viewport.top())] });
        }
        let tops = new_tops;
        let rows = tops.iter().enumerate().map(|(i, y)| Bounds::new(
            bounds.origin + gpui::point(px(0.), *y), gpui::size(width, measurements.heights[i]),
        )).collect();
        let settled = measurements.extent() == before && (bounds.size.height - before).abs() <= px(0.5);
        // Missing estimates outside the necessary anchor interval stay dormant.
        // Every requested gap frame above retires an actual missing measurement.
        if (!settled || necessary_pending) && can_measure { window.refresh(); }
        (HistoryLayouts { rows, offset: window.element_offset(), exact: measurements.exact.clone() }, elements, settled)
    }

    fn measure_rows(&self, layouts: &HistoryLayouts, viewport: Bounds<Pixels>, clip: Bounds<Pixels>,
        collect_merge_rows: bool, window: &mut Window,
    ) -> MeasuredRows {
        let (mut top, mut bottom, mut user) = (None, None, None);
        let mut tied = false;
        let mut any_visible = false;
        let mut merge_rows = Vec::new();
        for (i, entry) in self.rows.iter().enumerate() {
            let row = layouts.bounds(i, window);
            let id = entry.sdk_id.as_deref().filter(|id| !id.is_empty());
            if let Some(y) = history_row_relative_y(row, viewport, clip).filter(|_| layouts.exact[i]) {
                any_visible = true;
                if let Some(id) = id {
                    top.get_or_insert((id, y));
                    bottom = Some((id, y));
                }
                if collect_merge_rows && f32::from(y).is_finite()
                    && let Some(key) = entry.merge_key() && self.merge_index.unique(key).is_some()
                {
                    merge_rows.push((key, y));
                }
            }
            // Consider every measured user row, even if clipped or missing an
            // ID. A newer unpersisted user row must shadow the older SDK row.
            let y = row.top() - viewport.top();
            if entry.user && y <= px(0.) {
                match user {
                    Some((_, best_y)) if y == best_y => tied = true,
                    Some((_, best_y)) if y < best_y => {},
                    _ => { user = Some((id, y)); tied = false; }
                }
            }
        }
        let anchor = if any_visible && !tied {
            user.and_then(|(id, y)| {
                let id = id?;
                self.unique_sdk_user(id).filter(|&i| {
                    // A reading receipt may only span real measured heights;
                    // estimates keep their spacer role and never become saved offsets.
                    let end = layouts.iter(window).take_while(|row| row.top() <= viewport.top()).count().max(i + 1);
                    layouts.exact[i..end].iter().all(|exact| *exact)
                }).map(|_| (id, y))
            })
        } else { None };
        let owned = |(id, y): (&str, Pixels)| (id.to_owned(), y);
        MeasuredRows { top: top.map(owned), bottom: bottom.map(owned), anchor: anchor.map(owned), any_visible, merge_rows }
    }

    fn unique_sdk_user(&self, entry_id: &str) -> Option<usize> {
        self.merge_index.unique_sdk_user(&self.rows, entry_id)
    }

    fn placement_y(layout: Bounds<Pixels>, viewport: Bounds<Pixels>, old: gpui::Point<Pixels>, max: Pixels,
        relative_y: Pixels, window: &mut Window,
    ) -> Pixels {
        // Strip GPUI's snapped total offset before solving for raw scroll y.
        let total = window.element_offset().y;
        let top = layout.top() - window.pixel_snap(total) + (total - old.y);
        (viewport.top() + relative_y - top).clamp(-max, px(0.))
    }

    fn resolve_reading_placement(&self, placement: &HistoryPlacement, layouts: &HistoryLayouts,
        viewport: Bounds<Pixels>, clip: Bounds<Pixels>, old: gpui::Point<Pixels>, max: Pixels,
        window: &mut Window,
    ) -> (Option<Pixels>, HistoryReadingPlacementResult) {
        use HistoryReadingPlacementResult::*;
        let HistoryPlacement::Restore(restore) = placement else {
            let y = self.reading_placement_offset(placement, layouts, viewport, clip, old, max, window);
            return (y, if y.is_some() { Applied } else { Unattainable });
        };
        if !restore.live.get() { return (None, Retired); }
        let Some(anchor) = &restore.anchor else {
            let y = self.reading_placement_offset(&HistoryPlacement::Bottom, layouts, viewport, clip, old, max, window);
            return (y, if y.is_some() { Applied } else { Pending });
        };
        let fail = (None, Unattainable);
        if !anchor.legacy && anchor.relative_y > px(0.) { return fail; }
        let scale = window.scale_factor();
        let epsilon = px(0.5 / scale);
        let reference = if anchor.legacy {
            // Electron used top clearance + min(38% of the unobscured
            // viewport, 260px). The glass transcript supplies its real clip.
            clip.top() + px((0.38 * f32::from(clip.size.height)).min(260.))
        } else {
            viewport.top()
        };
        if reference < clip.top() || reference >= clip.bottom() { return (None, Pending); }
        let bounds: Vec<_> = layouts.iter(window).collect();
        if bounds.iter().all(|row| row.size.height <= px(0.)) { return (None, Pending); }
        let unique = |id: &str| self.merge_index.unique_sdk(id);
        let user = self.unique_sdk_user(&anchor.user);
        if user.is_none() && unique(&anchor.user).is_some() { return fail; }
        let (i, relative_y) = if let Some(relay) = &anchor.relay {
            let Some(i) = unique(&relay.entry) else { return fail; };
            if !layouts.exact[i] { return (None, Pending); }
            if relay.viewport != viewport || relay.clip != clip || relay.scale != scale
                || (relay.height - bounds[i].size.height).abs() > epsilon { return fail; }
            if let Some(u) = user {
                if !layouts.exact[u.min(i)..=u.max(i)].iter().all(|exact| *exact) { return (None, Pending); }
                if (bounds[u].top() - bounds[i].top() + relay.relative_y - anchor.relative_y).abs() > epsilon {
                    return fail;
                }
                (u, anchor.relative_y)
            } else {
                (i, relay.relative_y)
            }
        } else {
            let Some(i) = user else { return fail; };
            (i, anchor.relative_y)
        };
        if !layouts.exact[i] || bounds[i].size.height <= px(0.) { return (None, Pending); }
        let target = bounds[i].top() - relative_y;
        let end = bounds.partition_point(|row| row.top() <= target).max(i + 1);
        if !layouts.exact[i..end].iter().all(|exact| *exact) { return (None, Pending); }
        let total = window.element_offset().y;
        let top = bounds[i].top() - window.pixel_snap(total) + (total - old.y);
        let desired = reference + relative_y - top;
        if !f32::from(desired).is_finite() { return fail; }
        // Test the turn at the intended reference, even when it extends beyond
        // this window. A later user (including an unpersisted user) ends it.
        if self.rows.iter().enumerate().skip(user.map_or(0, |u| u + 1))
            .any(|(j, row)| (row.user || (row.tool_group.is_none() && !row.latest_page && row.sdk_id.is_none()))
                && bounds[j].top() <= target)
        { return fail; }
        if desired < -max - epsilon || desired > epsilon {
            let edge = if desired < -max { HistoryEdge::Bottom } else { HistoryEdge::Top };
            let candidates = self.rows.iter().enumerate().filter_map(|(j, row)| {
                let entry = row.sdk_id.as_ref()?;
                // Reverse extension keeps the original user in the overlap;
                // only a forward relay may continue without that user row.
                if match edge { HistoryEdge::Top => user != Some(j), HistoryEdge::Bottom => j < i }
                    || unique(entry) != Some(j) || bounds[j].size.height <= px(0.)
                    || !layouts.exact[i.min(j)..=i.max(j)].iter().all(|exact| *exact) { return None; }
                Some(ReadingRelay { entry: entry.clone(), relative_y: bounds[j].top() - target,
                    height: bounds[j].size.height, viewport, clip, scale })
            }).collect();
            return (None, Extend(edge, candidates));
        }
        let y = desired.clamp(-max, px(0.));
        let valid = window.with_element_offset(gpui::point(px(0.), y - old.y), |window| {
            let actual = layouts.bounds(i, window).top() - reference;
            (actual - relative_y).abs() <= epsilon
                && layouts.iter(window).enumerate().any(|(j, row)| layouts.exact[j]
                    && history_row_relative_y(row, viewport, clip).is_some())
        });
        if valid { (Some(y), Applied) } else { fail }
    }

    fn reading_placement_offset(&self, placement: &HistoryPlacement, layouts: &HistoryLayouts,
        viewport: Bounds<Pixels>, clip: Bounds<Pixels>, old: gpui::Point<Pixels>, max: Pixels,
        window: &mut Window,
    ) -> Option<Pixels> {
        let epsilon = px(0.5 / window.scale_factor());
        let (y, expected) = match placement {
            HistoryPlacement::Bottom => (-max, None),
            HistoryPlacement::Preserve { entry_id, relative_y } => {
                if !f32::from(*relative_y).is_finite() || *relative_y > px(0.) { return None; }
                let index = self.unique_sdk_user(entry_id)?;
                if !layouts.exact[index] { return None; }
                let layout = layouts.bounds(index, window);
                let y = Self::placement_y(layout, viewport, old, max, *relative_y, window);
                (y, Some((entry_id, *relative_y)))
            }
            HistoryPlacement::Top | HistoryPlacement::FollowBottom | HistoryPlacement::Jump { .. } | HistoryPlacement::Restore(_) => return None,
        };
        // Trial the in-range candidate under GPUI's actual snapping before
        // changing the handle or prepainting any rows. A clamp alone proves nothing.
        let MeasuredRows { anchor, any_visible, .. } = window.with_element_offset(gpui::point(px(0.), y - old.y), |window| {
            self.measure_rows(layouts, viewport, clip, false, window)
        });
        if !any_visible { return None; }
        if let Some((entry_id, requested)) = expected {
            let (actual_id, actual_y) = anchor?;
            if &actual_id != entry_id || (actual_y - requested).abs() > epsilon { return None; }
        }
        Some(y)
    }
}

fn history_row_relative_y(row: Bounds<Pixels>, viewport: Bounds<Pixels>, clip: Bounds<Pixels>) -> Option<Pixels> {
    let visible = row.intersect(&clip);
    (visible.size.width > px(0.) && visible.size.height > px(0.)).then(|| row.top() - viewport.top())
}

// Metadata is a sibling of the message content, outside its glass and text interaction.
fn backend_row_metadata(body: AnyElement, row: &BackendRow, forced: bool) -> AnyElement {
    if row.message_time.is_none() && row.turn_time.is_none() { return body; }
    let label = |text: &String| {
        let line = div().w_full().flex().text_size(px(12.)).line_height(px(17.)).text_color(ink(forced, MUTED));
        let line = if row.user { line.justify_end().pr(px(50.)) } else { line.pl(px(50.)) };
        line.child(SharedString::from(text.clone()))
    };
    let mut block = div().w_full().flex().flex_col().gap(px(3.)).child(body);
    if let Some(time) = &row.message_time { block = block.child(label(time)); }
    if let Some(time) = &row.turn_time { block = block.child(label(time)); }
    block.into_any_element()
}

fn transcript_user(row: &BackendRow, text: SharedString, index: usize, selection: Option<&TranscriptSelection>, frame: &ChatGlassFrame, forced: bool) -> Div {
    let text_body = || {
        let text = text.clone();
        if let Some(owner) = selection {
            let leaf = SelectionLeaf::new(owner.clone(), "transcript-user".into(), (index as u64) << 32, forced);
            SelectableLabel::new(text.clone(), gpui::StyledText::new(text), leaf).into_any_element()
        } else { text.into_any_element() }
    };
    let (Some(key), Some(_), Some(images)) = (row.render_key, row.sdk_id.as_ref(), row.user_images.as_ref()) else {
        return message_body(true, text_body(), frame, forced);
    };
    let body = div().flex().flex_col().min_w(px(0.)).gap(px(7.))
        .when(!row.text.is_empty(), |d| d.child(text_body()))
        .child(history_image_strip::render(key, images, ink(forced, FOREGROUND), ink(forced, MUTED)));
    message_body(true, body, frame, forced)
}

fn bubble_corner(width: f32, height: f32) -> f32 {
    BUBBLE_RADIUS.min(width.min(height) * 0.5)
}

fn message(user: bool, text: impl Into<SharedString>, frame: &ChatGlassFrame, forced: bool) -> Div {
    message_body(user, text.into(), frame, forced)
}

fn message_body(user: bool, body: impl IntoElement, frame: &ChatGlassFrame, forced: bool) -> Div {
    let avatar = div().size(px(40.)).flex_none().rounded_full().border_1()
        .border_color(ink(forced, if user { MUTED } else { ACCENT }))
        .when(forced, |d| d.bg(rgb(0x000000)))
        .flex().items_center().justify_center().text_size(px(15.))
        .text_color(ink(forced, FOREGROUND)).child(if user { "你" } else { "AI" });
    let bubble = div().relative().min_w(px(0.)).max_w(px(600.)).rounded(px(BUBBLE_RADIUS))
        // Leave the glyph outline and fractional-DPI ink inside the glass
        // content lane, including the first/last wrapped CJK line.
        .px(px(18.)).py(px(13.)).text_size(px(19.)).line_height(px(31.))
        .text_color(ink(forced, FOREGROUND))
        .when(forced, |d| d.bg(rgb(0x000000)).border_1().border_color(rgb(0xffffff)))
        .child(frame.surface(bubble_corner)).child(body);
    let row = div().w_full().flex().items_start().gap(px(10.));
    if user { row.justify_end().child(bubble).child(avatar) }
    else { row.justify_start().child(avatar).child(bubble) }
}

fn status_copy(state: &Status, sample: Sample) -> (&'static str, bool, &'static str) {
    if let Some(phase) = state.picker_projection() {
        let (source, detail) = match phase {
            PickerPhase::Waiting => ("正在选择附件", "等待系统文件选择器返回。"),
            PickerPhase::Unconfirmed => ("附件结果待确认", "系统文件选择器的结果尚未确认。"),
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

#[derive(Clone, Copy)]
struct Sample {
    title: &'static str,
    prompt: &'static str,
    reply: &'static str,
    follow_up: &'static str,
    closing: &'static str,
    stages: [&'static str; 3],
}

impl Sample {
    fn for_route(bot: bool, route: &str) -> Self {
        // Root supplies the complete identity for state ownership. The known
        // demo names below select copy only; they never alias scroll state.
        let name = route.rsplit(['/', ':']).next().unwrap_or_default();
        let (prompt, reply, stages) = match (bot, name) {
            (true, "amber") => ("给这段夜景起个名字。", "「灯火入海」——让远处的微光成为画面的落点。",
                ["例：提取夜景的关键词", "例：围绕远处微光构思", "例：给出一个标题"]),
            (true, "violet") => ("把这一页变得安静一点。", "留下一处主标题，把次要说明收进留白里。",
                ["例：观察文字层级", "例：先保留主标题", "例：列出减法建议"]),
            (true, "mint") => ("给窗边的薄荷写一句便签。", "朝光生长，记得喝水。",
                ["例：识别薄荷和窗边", "例：选取一句短文案", "例：展示便签文字"]),
            (true, _) => ("帮我整理一张散步观察卡。", "从光线、声音和脚步开始。每项只留一条最想记下的细节。",
                ["例：识别散步记录的目标", "例：按光线、声音、脚步归类", "例：整理为一张观察卡"]),
            (false, "glass") => ("玻璃界面的第一版保留什么？", "保留清晰的轮廓和文字，把背景的变化留给透射与反射。",
                ["例：读设计要求", "例：优先保证文字与轮廓", "例：整理设计重点"]),
            (false, "motion" | "sidebar") => ("怎样让切换时更容易辨认当前位置？", "固定选中项的视觉标记，让其余内容在各自的区域内移动。",
                ["例：定位导航目标", "例：保留选中标记", "例：说明切换规则"]),
            (false, _) => ("怎么记下一次散步？", "用三句话就够了：走到了哪里、听见了什么、哪一刻想停下来。",
                ["例：识别问题", "例：提炼三条记录线索", "例：给出简短建议"]),
        };
        let (follow_up, closing) = match (bot, name) {
            (true, "tide" | "") => ("可以留一项空白吗？", "可以。最后一行留空，写下沿路遇到的意外。"),
            (false, "welcome" | "") => ("想留作日记的开头。", "试试用一个具体的画面开场：「转过街角，风里带着雨后的气味。」"),
            _ => ("", ""),
        };
        let title = match (bot, name) {
            (true, "amber") => "本地预览 · 夜景",
            (true, "violet") => "本地预览 · 留白",
            (true, "mint") => "本地预览 · 薄荷",
            (true, _) => "本地预览 · 观察卡",
            (false, "glass") => "本地预览 · 玻璃",
            (false, "motion" | "sidebar") => "本地预览 · 导航",
            (false, _) => "本地预览 · 散步",
        };
        Self { title, prompt, reply, follow_up, closing, stages }
    }
}

/// One scratch snapshot per render tree. Both lists are measured in prepaint
/// under the actual content mask and replaced together, even when empty.
#[derive(Clone)]
pub struct ChatGlassFrame {
    frame: Option<ChatFrameState>,
}

impl ChatGlassFrame {
    #[cfg(test)]
    pub fn new(collect: bool) -> Self {
        Self { frame: collect.then(ChatFrameState::default) }
    }

    pub fn reusing(collect: bool, scratch: &ChatFrameState) -> Self {
        Self { frame: collect.then(|| scratch.clone()) }
    }

    fn status_lamps(&self, forced: bool, blocked: bool, receipt: bool) -> Option<ChatFrameState> {
        if forced || blocked || receipt { None } else { self.frame.clone() }
    }

    pub(crate) fn surface(&self, radius: fn(f32, f32) -> f32) -> impl IntoElement + use<> {
        let frame = self.frame.clone();
        canvas(move |bounds, window, _| {
            let Some(frame) = &frame else { return; };
            if let Some(surface) = measure_local_glass(bounds, window, radius) {
                frame.borrow_mut().glass.push(surface);
            }
        }, |_, _, _, _| {}).absolute().inset_0().size_full()
    }

    pub fn finish(self, child: impl IntoElement, published: ChatFrameState) -> impl IntoElement {
        ChatGlassTree { child: child.into_any_element(), frame: self.frame, published }
    }
}

/// Measure the same finite, clipped slab for a bubble or a workspace divider.
pub(crate) fn measure_local_glass(bounds: Bounds<Pixels>, window: &Window, radius: fn(f32, f32) -> f32) -> Option<ChatGlassSurface> {
    let viewport = window.viewport_size();
    clipped_surface(edges(bounds), edges(window.content_mask().bounds),
        [viewport.width.into(), viewport.height.into()], radius)
}

/// Dialogs and command popups publish just their most recent measured face.
pub(crate) type OverlayGlass = Rc<std::cell::Cell<Option<ChatGlassSurface>>>;

pub(crate) fn overlay_glass_layer(glass: &OverlayGlass, corner: f32) -> impl IntoElement + use<> {
    let glass = glass.clone();
    canvas(move |bounds, window, _| {
        let [x, y, right, bottom] = edges(bounds);
        let viewport = window.viewport_size();
        glass.set(window.is_visible().then(|| clipped_surface([x, y, right, bottom],
            edges(window.content_mask().bounds), [viewport.width.into(), viewport.height.into()],
            |w, h| corner.min(w.min(h) * 0.5))).flatten());
    }, |_, _, _, _| {}).absolute().inset_0().size_full()
}

fn edges(bounds: Bounds<Pixels>) -> [f32; 4] {
    [bounds.origin.x.into(), bounds.origin.y.into(),
        (bounds.origin.x + bounds.size.width).into(), (bounds.origin.y + bounds.size.height).into()]
}

fn clipped_surface(rect: [f32; 4], mask: [f32; 4], viewport: [f32; 2], radius: impl FnOnce(f32, f32) -> f32) -> Option<ChatGlassSurface> {
    let [left, top, right, bottom] = rect;
    let [viewport_width, viewport_height] = viewport;
    let clip = [mask[0].max(0.), mask[1].max(0.), mask[2].min(viewport_width), mask[3].min(viewport_height)];
    let (width, height) = (right - left, bottom - top);
    if width <= 0. || height <= 0. || clip[0].max(left) >= clip[2].min(right)
        || clip[1].max(top) >= clip[3].min(bottom) {
        return None;
    }
    Some(ChatGlassSurface { surface: GlassSurface { x: left, y: top, width, height,
        viewport_width, viewport_height, corner_radius: radius(width, height) }, clip })
}

struct ChatGlassTree {
    child: AnyElement,
    frame: Option<ChatFrameState>,
    published: ChatFrameState,
}

impl IntoElement for ChatGlassTree {
    type Element = Self;
    fn into_element(self) -> Self { self }
}

impl Element for ChatGlassTree {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> { None }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> { None }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) {
        if let Some(frame) = &self.frame { frame.borrow_mut().clear(); }
        self.child.prepaint(window, cx);
        let mut published = self.published.borrow_mut();
        if let Some(frame) = &self.frame {
            // Publish both measured lists together, keeping the previous
            // buffers as scratch. No measured geometry survives into prepaint.
            std::mem::swap(&mut *published, &mut *frame.borrow_mut());
        } else {
            published.clear();
        }
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), _: &mut (), window: &mut Window, cx: &mut App) {
        self.child.paint(window, cx);
    }
}

#[cfg(all(test, target_os = "linux"))]
#[path = "status_fold_tests.rs"]
mod status_fold_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn content_row(text: &str, user: bool) -> BackendRow {
        BackendRow { render_key: Some(1), latest_page: true, sdk_id: None, user, text: text.into(),
            message_time: None, turn_time: None, turn_files: None, user_images: None,
            tool_group: None, reasoning_summary: None }
    }

    #[test]
    fn history_spacers_retain_real_variable_heights_only_for_unchanged_unique_rows() {
        let rows: Rc<[BackendRow]> = (1..=3).map(|key| BackendRow {
            render_key: Some(key), ..content_row("body", true)
        }).collect::<Vec<_>>().into();
        let mut cache = HistoryMeasurements::default();
        assert!(cache.sync(&rows, &MergeRowIndex::new(&rows)));
        cache.heights = vec![px(31.), px(418.), px(79.)];
        cache.exact.fill(true);
        assert_eq!(cache.tops(), vec![px(18.), px(67.), px(503.)]);
        assert_eq!(cache.extent(), px(596.));
        assert_eq!(cache.index_at(px(400.)), 1);
        assert!(!cache.sync(&rows, &MergeRowIndex::new(&rows)));
        let changed: Rc<[BackendRow]> = vec![rows[2].clone(), rows[0].clone(), BackendRow {
            text: "height changed".into(), ..rows[1].clone()
        }].into();
        cache.sync(&changed, &MergeRowIndex::new(&changed));
        assert_eq!(cache.heights, vec![px(79.), px(31.), px(96.)]);
        assert_eq!(cache.exact, vec![true, true, false]);
        let duplicate: Rc<[BackendRow]> = vec![rows[0].clone(), rows[0].clone()].into();
        cache.sync(&duplicate, &MergeRowIndex::new(&duplicate));
        assert_eq!(cache.exact, vec![false, false]);
    }

    #[test]
    fn history_anchor_gap_work_is_bounded_and_dormant_outside_the_necessary_span() {
        let mut cache = HistoryMeasurements::default();
        cache.heights = vec![px(96.); 10_002];
        cache.exact = vec![false; 10_002];
        let tops = cache.tops();
        assert_eq!(cache.index_at(tops[10_000]), 10_000);
        // A deep turn starts at its pixel-visible row, with one extra gap per
        // frame. Equal measured heights still retire work and eventually stop.
        assert_eq!(cache.next_gap(9_998..=10_000), Some(9_998));
        cache.exact[9_998] = true;
        assert_eq!(cache.next_gap(9_998..=10_000), Some(9_999));
        cache.heights[9_999] = px(80_000.);
        cache.exact[9_999] = true;
        assert_eq!(cache.index_at(tops[9_999] + px(70_000.)), 9_999);
        cache.exact[10_000] = true;
        assert_eq!(cache.next_gap(9_998..=10_000), None);
        assert!(!cache.exact[0]);
        // Width/DPI invalidation renews precisely the necessary interval.
        cache.exact.fill(false);
        assert_eq!(cache.next_gap(9_998..=10_000), Some(9_998));
    }

    #[test]
    fn history_virtual_layout_keeps_offscreen_roots_inert_and_reading_receipts_measured() {
        let source = include_str!("chat_view.rs");
        let element = source.split("impl Element for BackendHistoryRows {").nth(1).unwrap()
            .split("impl BackendHistoryRows {").next().unwrap();
        let request = element.split("fn request_layout(").nth(1).unwrap().split("fn prepaint(").next().unwrap();
        assert!(request.contains("window.request_layout(style, [], cx)"));
        assert!(!request.contains("row.request_layout("));
        assert!(element.contains("if visible && settled"));
        assert!(element.contains("history_row_relative_y(bounds, viewport, clip).is_none() { return false; }"));
        assert!(element.contains("row.prepaint_at(bounds.origin, window, cx)"));
        let geometry = source.split("fn measure_rows(&self, layouts: &HistoryLayouts").nth(1).unwrap()
            .split("fn unique_sdk_user").next().unwrap();
        assert!(geometry.contains("layouts.exact[i..end].iter().all"));
        let layout = source.split("fn layout_visible(&self").nth(1).unwrap().split("fn measure_rows").next().unwrap();
        assert!(layout.contains("while i < self.rows.len() && y < bottom"));
        assert!(layout.contains("merge_placement = Some(MergePlacement"));
        assert!(layout.contains("let start = measurements.index_at(reading_top)"));
        assert!(!layout.contains("let start = target.unwrap_or_else"));
        assert!(layout.contains("measurements.next_gap(necessary)"));
        assert!(layout.contains("if (!settled || necessary_pending) && can_measure"));
        assert!(layout.contains("start == previous_start && previous_measured"));
        let restoration = source.split("fn resolve_reading_placement(&self").nth(1).unwrap()
            .split("fn reading_placement_offset").next().unwrap();
        assert!(restoration.contains("layouts.exact[i..end].iter().all"));
        assert!(restoration.contains("layouts.exact[u.min(i)..=u.max(i)].iter().all"));
        assert!(restoration.contains("layouts.exact[i.min(j)..=i.max(j)].iter().all"));
    }

    #[test]
    fn row_content_reuses_exact_snapshot_but_adopts_replacement_and_reordered_slots() {
        const TEXT: &str = "中🌱 immutable user text beyond inline storage";
        let rows: Rc<[BackendRow]> = vec![content_row(TEXT, true), content_row("other", true)].into();
        let mut content = BackendRowContent::new(rows.clone(), 0);
        let shared = content.user_text.clone();
        assert!(!content.update(&rows, 0));
        assert_eq!(shared.as_ptr(), content.user_text.as_ptr());
        let equal: Rc<[BackendRow]> = rows.to_vec().into();
        assert!(content.update(&equal, 0));
        assert_eq!(shared.as_ptr(), content.user_text.as_ptr());
        assert!(content.update(&equal, 1));
        assert_eq!(content.user_text.as_ref(), "other");
        let replaced: Rc<[BackendRow]> = vec![content_row("", true)].into();
        assert!(content.update(&replaced, 0));
        assert!(content.user_text.is_empty());
        let assistant: Rc<[BackendRow]> = vec![content_row("**reply**", false)].into();
        assert!(content.update(&assistant, 0));
        assert!(content.user_text.is_empty());
        assert!(!content.update(&assistant, 0));
        assert!(content.update(&rows, 0));
        assert_eq!(content.user_text.as_ref(), TEXT);
    }

    #[test]
    #[ignore = "explicit CPU-only text reuse benchmark; no window or backend"]
    fn row_content_cpu_work_count_benchmark() {
        use std::{hint::black_box, time::Instant};
        const FRAMES: usize = 1000;
        let text = "中🌱 cached text ".repeat(3072);
        let rows: Rc<[BackendRow]> = vec![content_row(&text, true)].into();
        let mut content = BackendRowContent::new(rows.clone(), 0);
        let start = Instant::now();
        for _ in 0..FRAMES {
            let text: SharedString = black_box(&rows[0].text).clone().into();
            black_box(text);
        }
        let old = start.elapsed();
        let start = Instant::now();
        let mut refreshes = 0;
        for _ in 0..FRAMES {
            refreshes += usize::from(content.update(black_box(&rows), 0));
            black_box(content.user_text.clone());
        }
        let new = start.elapsed();
        assert_eq!(refreshes, 0);
        eprintln!("user content: frames={FRAMES}, legacy_text_copy_bytes={}, cached_text_copy_bytes=0, snapshot_refreshes={refreshes}, legacy_cpu={old:?}, cached_cpu={new:?}", text.len() * FRAMES);

        let assistant: Rc<[BackendRow]> = vec![content_row(&text, false)].into();
        let mut content = BackendRowContent::new(assistant.clone(), 0);
        let start = Instant::now();
        for _ in 0..FRAMES { content.markdown.update(black_box(&assistant[0].text)); }
        let old = start.elapsed();
        let start = Instant::now();
        let mut refreshes = 0;
        for _ in 0..FRAMES { refreshes += usize::from(content.update(black_box(&assistant), 0)); }
        let new = start.elapsed();
        assert_eq!(refreshes, 0);
        eprintln!("assistant content: frames={FRAMES}, legacy_full_text_equalities={FRAMES}, cached_full_text_equalities={refreshes}, legacy_cpu={old:?}, cached_cpu={new:?}");
    }

    #[test]
    fn session_control_requests_use_the_rendered_selection_and_capability() {
        let mut chat = ChatView::default();
        chat.set_route(false, "a");
        let controls = SessionControls { revision: 7, can_model: true, ..SessionControls::default() };
        assert!(!chat.set_session_controls("b", controls.clone()));
        assert!(chat.set_session_controls("a", controls.clone()));
        assert!(!chat.set_session_controls("a", controls.clone()));
        let first = chat.session_generation;
        assert_eq!(chat.session_request(SessionControl::Model, first), Some(SessionControlRequest {
            route: "a".to_owned(), control: SessionControl::Model, mode: None, revision: 7,
        }));
        assert!(chat.session_request(SessionControl::Plan, first).is_none());
        assert!(chat.set_session_controls("a", SessionControls { revision: 8, ..controls.clone() }));
        assert!(chat.session_request(SessionControl::Model, first).is_none());
        let second = chat.session_generation;
        chat.set_route(true, "a");
        assert!(!chat.set_session_controls("a", controls.clone()));
        chat.set_route(false, "a");
        assert!(chat.session_request(SessionControl::Model, second).is_none());
        assert!(chat.set_session_controls("a", controls));
        assert!(chat.session_request(SessionControl::Model, first).is_none());
    }

    #[test]
    fn bot_route_uses_local_status_even_with_a_matching_backend_route_name() {
        let mut chat = ChatView::default();
        chat.set_route(false, "tide");
        chat.use_backend();
        assert!(chat.backend.is_some());

        chat.set_route(true, "tide");
        chat.use_backend();
        assert!(!chat.set_backend_chat(false, "tide", Vec::new(), BackendHistory::Ready, String::new(), false));
        assert!(chat.backend.is_none());
        assert_eq!(chat.status_space(HEADER_HEIGHT, 192.).detail, 84.);

        chat.set_route(false, "tide");
        chat.use_backend();
        assert_eq!(chat.status_space(HEADER_HEIGHT, 192.).detail, 192.);
    }

    #[test]
    fn only_explicit_command_open_reopens_the_current_route_after_a_fold() {
        gpui_platform::headless().run(|cx| {
            let _ = cx.open_window(gpui::WindowOptions::default(), |window, cx| {
                let panel = cx.new(|cx| crate::backend_interactions::InteractionPanel::new(window, cx));
                let mut chat = ChatView::default();
                chat.set_route(false, "a");
                chat.use_backend();
                chat.set_queue_slot(panel.clone());
                chat.status_immediate = true;
                assert!(!chat.open_command_drawer("b", cx));
                assert!(chat.open_command_drawer("a", cx));
                assert!(chat.backend_drawer_open());
                chat.toggle_detail();
                chat.set_backend_chat(false, "a", Vec::new(), BackendHistory::Ready, "updated".into(), false);
                assert!(!chat.backend_drawer_open());
                assert!(chat.open_command_drawer("a", cx));
                assert!(chat.backend_drawer_open());
                chat.set_route(true, "a");
                assert!(!chat.open_command_drawer("a", cx));
                panel
            }).unwrap();
            cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
        });
    }

    #[test]
    fn history_reading_placement_receipt_is_single_use_and_input_retires_pending() {
        use HistoryReadingPlacementResult::*;
        let mut chat = ChatView::default();
        chat.set_route(false, "a");
        chat.set_backend_chat(false, "a", vec![BackendRow {
            sdk_id: Some("sdk-a".into()), user: true, text: "hello".into(),
            render_key: Some(1), latest_page: true, message_time: None, turn_time: None, turn_files: None, user_images: None,
            tool_group: None, reasoning_summary: None,
        }], BackendHistory::Ready, String::new(), false);
        let gesture = chat.history_reading_gesture("a").unwrap();
        assert!(chat.queue_history_reading_placement("a", 1, gesture, HistoryPlacement::Bottom));
        assert_eq!(chat.take_history_reading_placement("a", 2), Retired);
        assert_eq!(chat.take_history_reading_placement("a", 1), Pending);
        {
            let mut state = chat.history_viewport.borrow_mut();
            state.reading_placement = Some((1, ReadingPlacement::Finished(Unattainable)));
        }
        assert_eq!(chat.take_history_reading_placement("a", 1), Unattainable);
        assert_eq!(chat.take_history_reading_placement("a", 1), Retired);

        assert!(chat.queue_history_reading_placement("a", 2, gesture, HistoryPlacement::Bottom));
        {
            let mut state = chat.history_viewport.borrow_mut();
            state.input_enabled = true;
            assert!(!state.record_input(gesture.scope.wrapping_add(1)));
            assert!(state.record_input(gesture.scope));
        }
        assert_eq!(chat.take_history_reading_placement("a", 2), Retired);
        assert!(!chat.queue_history_reading_placement("a", 3, gesture, HistoryPlacement::Bottom));
        chat.set_route(false, "b");
        chat.set_route(false, "a");
        let new_scope = chat.history_reading_gesture("a").unwrap();
        assert_ne!(new_scope.scope, gesture.scope);
        assert_eq!(new_scope.generation, 0);
    }

    #[test]
    fn history_anchor_rejects_stale_offset_and_route_and_error_retires_placement() {
        let mut chat = ChatView::default();
        chat.set_route(false, "a");
        let rows = vec![BackendRow {
            sdk_id: Some("sdk-a".into()), user: true, text: "hello".into(),
            render_key: Some(1), latest_page: true, message_time: None, turn_time: None, turn_files: None, user_images: None,
            tool_group: None, reasoning_summary: None,
        }];
        chat.set_backend_chat(false, "a", rows.clone(), BackendHistory::Ready, String::new(), false);
        let scroll = BackendScroll::default();
        let handle = scroll.handle.clone();
        handle.set_offset(gpui::point(px(0.), px(-79.)));
        chat.backend_scroll.insert((false, "a".into()), scroll);
        chat.history_viewport.borrow_mut().measured = Some(HistoryGeometry {
            ready: true,
            viewport: handle.bounds(), offset: handle.offset(),
            top: Some(("sdk-a".into(), px(-21.5))), bottom: None,
            max_y: handle.max_offset().y, reading: None, last_user: None, merge_rows: Vec::new(),
        });
        assert_eq!(chat.history_anchor("a", HistoryEdge::Top), Some(("sdk-a".into(), px(-21.5))));
        assert_eq!(chat.history_anchor("b", HistoryEdge::Top), None);
        handle.set_offset(gpui::point(px(0.), px(-80.)));
        assert_eq!(chat.history_anchor("a", HistoryEdge::Top), None);

        chat.queue_history_placement("a", HistoryPlacement::Top);
        assert_eq!(chat.history_viewport.borrow().placement, Some(HistoryPlacement::Top));
        chat.set_backend_chat(false, "a", rows, BackendHistory::Error("failed".into()), String::new(), false);
        assert!(chat.history_viewport.borrow().placement.is_none());
        chat.set_route(false, "b");
        chat.set_route(false, "a");
        assert!(chat.history_anchor("a", HistoryEdge::Top).is_none());
        assert_eq!(handle.offset().y, px(-80.));
    }

    #[test]
    fn snapshot_sdk_lookup_counts_all_rows_and_live_tail_shadows_saved_user() {
        let saved = BackendRow { render_key: Some(1), latest_page: true, sdk_id: Some("saved".into()),
            user: true, text: String::new(), message_time: None, turn_time: None, turn_files: None, user_images: None,
            tool_group: None, reasoning_summary: None };
        let rows = [
            BackendRow { sdk_id: Some("dup".into()), render_key: None, ..saved.clone() },
            BackendRow { sdk_id: Some("dup".into()), user: false, ..saved.clone() },
            BackendRow { sdk_id: Some("dup".into()), ..saved.clone() },
            BackendRow { sdk_id: Some("assistant".into()), user: false, ..saved.clone() },
            BackendRow { sdk_id: Some(String::new()), ..saved.clone() },
            saved.clone(),
            BackendRow { sdk_id: None, render_key: Some(2), ..saved },
        ];
        let index = MergeRowIndex::new(&rows);
        assert_eq!(index.unique_sdk_user(&rows, "saved"), Some(5));
        assert_eq!(index.unique_sdk("dup"), None);
        assert_eq!(index.unique_sdk("assistant"), Some(3));
        assert_eq!(index.unique_sdk_user(&rows, "assistant"), None);
        assert_eq!(index.unique_sdk(""), Some(4));
        assert_eq!(index.unique_sdk_user(&rows, ""), None);
        let persisted = &rows[..6];
        assert_eq!(MergeRowIndex::new(persisted).last_sdk_user(persisted).map(String::as_str), Some("saved"));
        assert_eq!(index.last_sdk_user(&rows), None);
        assert_eq!(index.unique(MergeRowKey::Message(1)), None);
        assert_eq!(index.unique(MergeRowKey::Message(2)), Some(6));
    }

    #[test]
    fn latest_merge_retains_measured_live_key_through_disk_attachment_until_input() {
        let mut chat = ChatView::default();
        chat.set_route(false, "a");
        let live = BackendRow { render_key: Some(2), latest_page: true, sdk_id: None,
            user: true, text: "live".into(), message_time: None, turn_time: None, turn_files: None, user_images: None,
            tool_group: None, reasoning_summary: None };
        let removed = BackendRow { render_key: Some(1), ..live.clone() };
        let rows = vec![removed, live.clone()];
        chat.set_backend_chat(false, "a", rows.clone(), BackendHistory::Ready, String::new(), false);
        let snapshot = chat.backend.as_ref().unwrap().rows.clone();
        let index = chat.backend.as_ref().unwrap().merge_index.clone();
        assert!(chat.set_backend_chat(false, "a", rows, BackendHistory::Ready, "busy".into(), true));
        let backend = chat.backend.as_ref().unwrap();
        assert!(Rc::ptr_eq(&snapshot, &backend.rows));
        assert!(Rc::ptr_eq(&index, &backend.merge_index));
        let scroll = BackendScroll::default();
        let handle = scroll.handle.clone();
        chat.backend_scroll.insert((false, "a".into()), scroll);
        let gesture = chat.history_reading_gesture("a").unwrap();
        {
            let mut state = chat.history_viewport.borrow_mut();
            state.input_enabled = true;
            state.measured = Some(HistoryGeometry {
                ready: true,
                viewport: handle.bounds(), offset: handle.offset(), max_y: handle.max_offset().y,
                top: None, bottom: None, last_user: None, merge_rows: vec![(MergeRowKey::Message(1), px(-12.)), (MergeRowKey::Message(2), px(40.))],
                reading: Some(HistoryReadingMeasurement { anchor: None, at_bottom: false, following: false, clip: handle.bounds(), gesture }),
            });
        }
        let disk = BackendRow { sdk_id: Some("sdk-2".into()), text: "persisted".into(), ..live };
        chat.set_backend_chat(false, "a", vec![disk.clone()], BackendHistory::Ready, String::new(), false);
        let backend = chat.backend.as_ref().unwrap();
        assert!(!Rc::ptr_eq(&index, &backend.merge_index));
        assert_eq!(backend.merge_index.unique_sdk_user(&backend.rows, "sdk-2"), Some(0));
        chat.set_backend_chat(false, "a", vec![BackendRow { text: "updated".into(), ..disk }],
            BackendHistory::Ready, String::new(), false);
        let mut state = chat.history_viewport.borrow_mut();
        let pending = state.merge_placement.as_ref().unwrap();
        assert_eq!(pending.rows, vec![(MergeRowKey::Message(2), px(40.))]);
        assert_eq!(pending.gesture, gesture);
        assert!(state.placement.is_none());
        assert!(state.record_input(gesture.scope));
        assert!(state.merge_placement.is_none());
    }

    #[test]
    fn history_edge_input_requires_a_measured_ready_edge_and_consumes_once() {
        let handle = ScrollHandle::new();
        let mut view = HistoryViewport { input_enabled: true, selection: Some(7), ..Default::default() };
        let ready_frame = || HistoryGeometry {
            ready: true,
            viewport: handle.bounds(), offset: handle.offset(), max_y: handle.max_offset().y,
            top: Some(("sdk-top".into(), px(12.))), bottom: Some(("sdk-bottom".into(), px(20.))),
            reading: Some(HistoryReadingMeasurement { anchor: None, at_bottom: true, following: false,
                clip: handle.bounds(), gesture: Default::default() }),
            last_user: None, merge_rows: Vec::new(),
        };
        let now = Instant::now();
        // A short page is at both edges; only a directional event creates work.
        view.measured = Some(ready_frame());
        assert!(view.edge_input.is_none());
        view.directed_input(&handle, HistoryEdge::Top, EdgeStroke::Wheel(now));
        let first = view.take_edge_input().unwrap();
        assert_eq!(first.anchor.as_ref().unwrap().0, "sdk-top");
        assert_eq!(view.edge_snapshot(&handle, HistoryEdge::Top), Some(first.clone()));
        view.directed_input(&handle, HistoryEdge::Top, EdgeStroke::Wheel(now + Duration::from_millis(120)));
        assert!(view.edge_input.is_none());
        view.edge_pending = true;
        view.directed_input(&handle, HistoryEdge::Bottom, EdgeStroke::Touch);
        assert!(view.edge_input.is_none());
        assert_ne!(view.edge_snapshot(&handle, HistoryEdge::Top), Some(first));
        view.edge_pending = false;
        view.directed_input(&handle, HistoryEdge::Bottom, EdgeStroke::Touch);
        assert!(view.edge_input.is_none(), "a pending pan cannot replay at settlement");
        view.retire();
        assert!(view.edge_snapshot(&handle, HistoryEdge::Bottom).is_none());
    }

    #[test]
    fn history_edge_finishes_after_async_scroll_measurement_once() {
        let handle = ScrollHandle::new();
        let mut view = HistoryViewport { input_enabled: true, selection: Some(7), ..Default::default() };
        // The handler precedes the ready frame, as with a smooth wheel tick.
        view.directed_input(&handle, HistoryEdge::Bottom, EdgeStroke::Wheel(Instant::now()));
        assert!(view.edge_armed);
        assert!(view.edge_input.is_none());
        view.measured = Some(HistoryGeometry {
            ready: true,
            viewport: handle.bounds(), offset: handle.offset(), max_y: handle.max_offset().y,
            top: Some(("sdk-top".into(), px(12.))), bottom: Some(("sdk-bottom".into(), px(20.))),
            reading: Some(HistoryReadingMeasurement { anchor: None, at_bottom: true, following: false,
                clip: handle.bounds(), gesture: Default::default() }),
            last_user: None, merge_rows: Vec::new(),
        });
        view.measure_edge_input(&handle);
        assert_eq!(view.take_edge_input().unwrap().anchor.unwrap().0, "sdk-bottom");
        view.measure_edge_input(&handle);
        assert!(view.take_edge_input().is_none(), "layout alone never chains another page");
        view.directed_input(&handle, HistoryEdge::Top, EdgeStroke::Touch);
        view.edge_pending = true;
        view.measure_edge_input(&handle);
        view.edge_pending = false;
        view.measure_edge_input(&handle);
        assert!(view.take_edge_input().is_none(), "pending settlement never replays a stroke");
    }

    #[test]
    fn history_unanchored_window_needs_new_physical_input_for_each_page() {
        let handle = ScrollHandle::new();
        let mut view = HistoryViewport { input_enabled: true, selection: Some(7), ..Default::default() };
        view.measured = Some(HistoryGeometry {
            ready: true,
            viewport: handle.bounds(), offset: handle.offset(), max_y: handle.max_offset().y,
            top: None, bottom: None, last_user: None, merge_rows: Vec::new(), reading: None,
        });
        let now = Instant::now();
        view.directed_input(&handle, HistoryEdge::Top, EdgeStroke::Wheel(now));
        let input = view.take_edge_input().unwrap();
        assert!(input.anchor.is_none());
        view.edge_pending = true;
        view.directed_input(&handle, HistoryEdge::Top, EdgeStroke::Wheel(now + Duration::from_millis(250)));
        assert_eq!(input.direction_generation, view.direction_generation,
            "same-direction pending input preserves the original measured row receipt");
        view.edge_pending = false;
        view.measure_edge_input(&handle);
        assert!(view.take_edge_input().is_none(), "response/layout never scans the next physical window");
        view.directed_input(&handle, HistoryEdge::Top, EdgeStroke::Wheel(now + Duration::from_millis(500)));
        assert!(view.take_edge_input().is_some());
        view.measured.as_mut().unwrap().ready = false;
        view.directed_input(&handle, HistoryEdge::Bottom, EdgeStroke::Wheel(now + Duration::from_millis(750)));
        assert!(view.take_edge_input().is_none(), "unready frames carry no source input receipt");
    }

    #[test]
    fn transcript_wheel_uses_retained_handle_and_host_clock_without_extra_input() {
        let source = include_str!("chat_view.rs");
        let adapter = source.split("impl Default for BackendScroll {").nth(1).unwrap().split("type HistoryAnchor").next().unwrap();
        assert!(adapter.contains("SmoothScrollHandle::new(handle.clone())"));
        let wheel = source.split("viewport = viewport.on_scroll(move |event, window, cx| {").nth(1).unwrap()
            .split("/// Wheel/keyboard/scrollbar receipts").next().unwrap();
        assert!(wheel.contains("state.record_input(input.scope)"));
        assert!(wheel.contains("state.directed_input(&input.handle, edge, stroke)"));
        assert!(wheel.contains("preedit || cx.reduce_motion() || !input.smooth.host_wheel(event, window)"));
        let advance = source.split("pub fn advance_status(").nth(1).unwrap().split("pub fn replay_status").next().unwrap();
        assert!(advance.contains("smooth.advance_host("));
        assert!(advance.contains("state.measure_edge_input(scroll)"));
        assert!(!advance.contains("record_input("));
        assert!(!advance.contains("on_next_frame("));
    }

    #[test]
    fn history_edge_prefetch_distance_keeps_true_bottom_separate() {
        assert!(history_edge_near(px(-90.), px(400.), HistoryEdge::Top));
        assert!(!history_edge_at(px(-90.), px(400.), HistoryEdge::Top));
        assert!(history_edge_near(px(-310.), px(400.), HistoryEdge::Bottom));
        assert!(!history_edge_at(px(-310.), px(400.), HistoryEdge::Bottom));
        assert!(!history_edge_near(px(-200.), px(400.), HistoryEdge::Top));
        assert!(!history_edge_near(px(-200.), px(400.), HistoryEdge::Bottom));
        assert!(!history_edge_near(px(f32::NAN), px(400.), HistoryEdge::Top));
    }

    #[test]
    fn history_direction_latch_needs_fresh_input_after_wheel_burst_or_key_repeat() {
        let now = Instant::now();
        let mut latch = EdgeLatch::default();
        assert!(latch.enter(HistoryEdge::Bottom, EdgeStroke::Wheel(now)));
        assert!(!latch.enter(HistoryEdge::Bottom, EdgeStroke::Wheel(now + Duration::from_millis(120))));
        assert!(latch.enter(HistoryEdge::Bottom, EdgeStroke::Wheel(now + Duration::from_millis(240))));
        assert!(!latch.enter(HistoryEdge::Bottom, EdgeStroke::Wheel(now + Duration::from_millis(360))));
        assert!(latch.enter(HistoryEdge::Bottom, EdgeStroke::Wheel(now + Duration::from_millis(500))));
        assert!(!latch.enter(HistoryEdge::Top, EdgeStroke::Key { repeat: true }));
        assert!(latch.enter(HistoryEdge::Top, EdgeStroke::Key { repeat: false }));
        assert!(!history_edge_at(px(-12.), px(40.), HistoryEdge::Top));
        assert!(!history_edge_at(px(-12.), px(40.), HistoryEdge::Bottom));
        assert!(history_edge_at(px(-39.75), px(40.), HistoryEdge::Bottom));
    }

    #[test]
    fn history_anchor_uses_full_row_top_and_requires_a_visible_intersection() {
        let bounds = |top, bottom| Bounds::from_corners(gpui::point(px(0.), px(top)), gpui::point(px(100.), px(bottom)));
        let viewport = bounds(100., 200.);
        let clip = bounds(112., 180.);
        assert_eq!(history_row_relative_y(bounds(83.5, 113.), viewport, clip), Some(px(-16.5)));
        assert_eq!(history_row_relative_y(bounds(179., 220.), viewport, clip), Some(px(79.)));
        assert_eq!(history_row_relative_y(bounds(83.5, 112.), viewport, clip), None);
        assert_eq!(history_row_relative_y(bounds(180., 220.), viewport, clip), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn inline_status_stays_unpainted_in_both_color_modes() {
        use gpui::Refineable;

        struct Probe;
        impl gpui::Render for Probe {
            fn render(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
                let frame = ChatGlassFrame::new(true);
                let mut chat = ChatView::default();
                chat.set_route(true, "tide");
                for forced in [false, true] {
                    for header in [HEADER_HEIGHT, COMPACT_HEADER_HEIGHT] {
                        for detail in [0., 18., 84., 192.] {
                            for amount in [0., 0.25, 1.] {
                                let disclosure = &mut chat.view().disclosure;
                                disclosure.open = amount > 0.;
                                disclosure.amount = amount;
                                let mut status = chat.render(&frame, forced, false, StatusSpace { header, detail },
                                    true, window, cx, |_, _, _| {}, |_, _, _, _| {}, |_, _, _, _| {});
                                let default = gpui::Style::default();
                                let style = default.clone().refined(status.style().clone());
                                assert!(style.background.is_none());
                                assert!(style.border_color.is_none());
                                assert_eq!(style.border_widths, default.border_widths);
                                assert_eq!(style.margin, default.margin);
                                assert_eq!(style.corner_radii.to_pixels(px(16.)).top_left, px(0.));
                                assert_eq!(style.size.height, px(header + detail * amount).into());
                                assert_eq!(style.min_size.height, px(header).into());
                            }
                        }
                    }
                }
                div()
            }
        }

        gpui_platform::headless().run(|cx| {
            gpui_base::init(cx);
            cx.open_window(gpui::WindowOptions::default(), |_, cx| cx.new(|_| Probe)).unwrap();
            cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
        });
    }

    #[test]
    fn inline_status_gutter_clears_the_shared_cap_including_its_forced_border() {
        for header in [HEADER_HEIGHT, COMPACT_HEADER_HEIGHT] {
            let shape = ComposerShape::new(header);
            for width in [6., 12., 35., 79., 102., 139., 140., 153., 154., 720.] {
                let radius = shape.corner(width, 102. + header);
                let gutter = CAP_SIDE_RATIO * (width * 0.5).min(shape.radius);
                // Allow for a pixel of layout snapping toward the outline.
                let distance = (radius - gutter + 1.).max(0.).hypot((radius - CAP_CLEARANCE).max(0.));
                assert!(distance <= radius - 1., "header {header}, width {width}");
            }
        }
    }

    #[test]
    fn glass_preserves_shape_when_scroll_mask_cuts_through_it() {
        let rect = [20., 27., 120., 75.];
        let glass = clipped_surface(rect, [0., 48., 300., 160.], [280., 200.], bubble_corner).unwrap();
        assert_eq!(glass.clip, [0., 48., 280., 160.]);
        assert_eq!((glass.surface.y, glass.surface.height, glass.surface.corner_radius), (27., 48., BUBBLE_RADIUS));
        assert!(clipped_surface(rect, [0., 75., 300., 160.], [280., 200.], bubble_corner).is_none());
    }

    #[test]
    fn local_replay_runs_each_stage_and_then_releases_stage_ownership() {
        let count = BOT_STAGES.len();
        let mut status = Status::default();
        assert!(!status.advance_replay(STAGE_SECONDS * count as f64, count));
        assert_eq!(status.stage, 0);
        assert!(status.replay.is_none());
        status.replay(count, false);
        assert!(!status.advance_replay(0.1, count));
        for stage in 1..count {
            assert!(status.advance_replay(STAGE_SECONDS, count));
            assert_eq!(status.stage, stage);
        }
        assert!(!status.advance_replay(STAGE_SECONDS, count));
        assert!(status.replay.is_none());
        assert!(!status.advance_replay(0.1, count));
        assert_eq!(status.stage, count - 1);
    }

    #[test]
    fn lamp_admission_requires_visible_unblocked_nonreceipt_status() {
        assert!(ChatGlassFrame::new(false).status_lamps(false, false, false).is_none());
        let frame = ChatGlassFrame::new(true);
        for forced in [false, true] {
            for panel in [false, true] {
                for receipt in [false, true] {
                    assert_eq!(frame.status_lamps(forced, panel, receipt).is_some(), !(forced || panel || receipt));
                }
            }
        }
    }

    #[test]
    fn hover_retires_across_routes_details_and_picker_projection() {
        let mut chat = ChatView::default();
        chat.set_route(true, "tide");
        let lane = Bounds { origin: gpui::point(px(20.), px(60.)), size: gpui::size(px(100.), px(12.)) };
        let enter = StatusPointer::Move(Some((lane, lane.center())));
        assert_eq!(chat.advance_status(0., false, true, None), (false, false));
        assert!(chat.status_pointer(&enter, true));
        assert_eq!(chat.advance_status(1., false, true, None), (false, false));
        assert_eq!(chat.view().status.stage, 0);
        assert!(chat.set_route(false, "motion"));
        assert!(chat.set_route(true, "tide"));
        assert!(!chat.hover.retire());
        assert!(chat.status_pointer(&enter, true));
        chat.toggle_detail();
        assert!(!chat.hover.retire());
        assert!(chat.status_pointer(&enter, true));
        let receipt = Some((1, PickerPhase::Selected));
        assert_eq!(chat.advance_status(2., false, true, receipt), (true, false));
        assert!(!chat.status_pointer(&enter, true));
        chat.replay_status(receipt);
        assert!(!chat.hover.retire());
        assert!(chat.status_pointer(&enter, true));
        assert!(chat.status_pointer(&enter, false));
        assert!(!chat.hover.retire());
    }

    #[test]
    fn ambient_clock_keeps_ticking_after_replay_and_stage_entry_settle() {
        let mut chat = ChatView::default();
        chat.set_route(true, "tide");
        assert_eq!(chat.advance_status(0., true, false, None), (false, true));
        assert_eq!(chat.advance_status(0.016, true, false, None), (true, true));
        chat.replay_status(None);
        for tick in 1..=600 {
            assert!(chat.advance_status(f64::from(tick) / 60., true, false, None).1);
        }
        let status = &chat.view().status;
        assert_eq!(status.stage, BOT_STAGES.len() - 1);
        assert!(status.replay.is_none());
        assert!(!status.wave.moving());
        assert_eq!(chat.advance_status(10.016, true, false, None), (true, true));
        assert_eq!(chat.advance_status(10.016, true, false, None), (false, true));
        assert_eq!(chat.view().status.stage, BOT_STAGES.len() - 1);
    }

    #[test]
    fn ambient_clock_reanchors_after_each_gate() {
        let mut chat = ChatView::default();
        chat.set_route(true, "tide");
        // Inactive and F12 disable motion; hidden or Settings suspend the
        // status outright. Reduced motion and forced colors share immediate mode.
        for (index, gate) in ["inactive", "F12", "hidden", "settings", "reduced", "forced"].into_iter().enumerate() {
            let now = index as f64 * 1000.;
            assert!(chat.advance_status(now, true, false, None).1);
            assert_eq!(chat.advance_status(now + 0.016, true, false, None), (true, true));
            match gate {
                "hidden" | "settings" => chat.suspend_status(),
                "inactive" | "F12" => assert_eq!(chat.advance_status(now + 80., false, false, None), (false, false), "{gate}"),
                _ => assert_eq!(chat.advance_status(now + 80., true, true, None), (false, false), "{gate}"),
            }
            assert_eq!(chat.status_anchor, None, "{gate}");
            assert_eq!(chat.advance_status(now + 91., true, false, None), (false, true), "{gate}");
            assert_eq!(chat.advance_status(now + 91.016, true, false, None), (true, true), "{gate}");
        }
    }

    #[test]
    fn chat_message_roles_drive_flex_position_and_avatar_order() {
        let source = include_str!("chat_view.rs").split("fn message(").nth(1).unwrap()
            .split("fn status_copy(").next().unwrap();
        assert!(source.contains("if user { row.justify_end().child(bubble).child(avatar) }"));
        assert!(source.contains("else { row.justify_start().child(avatar).child(bubble) }"));
    }

    #[test]
    fn status_uses_only_visible_active_time_and_preserves_route_preview() {
        let mut chat = ChatView::default();
        chat.set_route(true, "a");
        chat.replay_status(None);
        assert_eq!(chat.advance_status(1., true, false, None), (false, true));
        chat.advance_status(2., true, false, None);
        let elapsed = chat.view().status.replay;
        assert_eq!(elapsed, Some(0.125));
        assert!((status_delta(Some(2.), 2.1) - 0.1).abs() < 1.0e-9);
        assert_eq!(chat.advance_status(10., false, false, None), (false, false));
        chat.set_route(false, "b");
        assert_eq!(chat.advance_status(100., true, false, None), (false, false));
        chat.replay_status(None);
        assert_eq!(chat.advance_status(100., true, false, None), (false, false));
        assert_eq!(chat.view().status.replay, None);
        chat.set_route(true, "a");
        assert_eq!(chat.advance_status(1000., true, false, None), (false, true));
        assert_eq!(chat.view().status.replay, elapsed);
    }

    #[test]
    fn picker_receipt_is_static_and_preempts_local_playback() {
        let mut chat = ChatView::default();
        chat.set_route(true, "tide");
        chat.replay_status(None);
        for tick in 0..=100 {
            chat.advance_status(f64::from(tick) / 60., true, false, None);
        }
        assert!(chat.view().status.wave.moving());
        for (i, phase) in [PickerPhase::Waiting, PickerPhase::Unconfirmed, PickerPhase::Cancelled, PickerPhase::Selected].into_iter().enumerate() {
            let now = 2. + i as f64;
            let picker = Some((11, phase));
            assert_eq!(chat.advance_status(now, true, false, picker), (true, false));
            assert_eq!(chat.advance_status(now + 0.02, true, false, picker), (false, false));
            let status = &chat.view().status;
            assert!(status.replay.is_none());
            assert_eq!(status.picker_projection(), Some(phase));
            // The hidden entry ease stays frozen behind the static receipt.
            assert!(status.wave.moving());
        }
        let picker = Some((11, PickerPhase::Selected));
        assert_eq!(chat.advance_status(10., false, true, picker), (false, false));
        assert_eq!(chat.advance_status(20., true, false, picker), (false, false));
        chat.replay_status(picker);
        assert_eq!(chat.advance_status(21., true, false, picker), (false, true));
        assert_eq!(chat.view().status.replay, Some(0.));
        assert_eq!(chat.advance_status(21.016, true, false, picker), (true, true));
    }

    #[test]
    fn real_picker_supersedes_demo_and_reduced_motion_steps_without_replay() {
        let mut chat = ChatView::default();
        chat.set_route(true, "tide");
        chat.advance_status(0., false, true, None);
        chat.replay_status(None);
        assert_eq!(chat.view().status.stage, 1);
        assert!(chat.view().status.replay.is_none());
        for phase in [PickerPhase::Waiting, PickerPhase::Unconfirmed, PickerPhase::Selected] {
            let (_, moving) = chat.advance_status(0., false, true, Some((1, phase)));
            assert!(!moving);
            assert_eq!(chat.view().status.picker_projection(), Some(phase));
            assert_eq!(chat.view().status.replay_allowed(), phase == PickerPhase::Selected);
        }
        chat.replay_status(Some((1, PickerPhase::Selected)));
        assert_eq!(chat.view().status.picker_projection(), None);
        chat.advance_status(0., false, true, Some((2, PickerPhase::Selected)));
        assert_eq!(chat.view().status.picker_projection(), Some(PickerPhase::Selected));
    }

    #[test]
    fn disclosure_reverses_from_its_presented_pose_and_pauses_per_route() {
        let mut chat = ChatView::default();
        chat.toggle_detail();
        assert_eq!(chat.advance_status(4., true, false, None), (false, true));
        chat.advance_status(4.075, true, false, None);
        let open = chat.view().disclosure.amount;
        assert!((0.55..0.62).contains(&open));
        chat.toggle_detail();
        assert_eq!(chat.view().disclosure.amount, open);
        chat.advance_status(4.085, true, false, None);
        chat.advance_status(4.11, true, false, None);
        let part = chat.view().disclosure.amount;
        assert!(part > 0. && part < open);
        chat.set_route(true, "elsewhere");
        chat.advance_status(90., true, false, None);
        assert_eq!(chat.view().disclosure.amount, 0.);
        chat.set_route(false, "");
        chat.advance_status(120., true, false, None);
        assert_eq!(chat.view().disclosure.amount, part);
        chat.advance_status(120.125, true, false, None);
        assert_eq!(chat.view().disclosure.amount, 0.);
        chat.toggle_detail();
        chat.advance_status(130., true, false, None);
        chat.advance_status(130.01, true, false, None);
        assert!(chat.view().disclosure.moving());
        assert_eq!(chat.advance_status(200., false, true, None), (true, false));
        assert_eq!(chat.view().disclosure.amount, 1.);
        chat.toggle_detail();
        assert_eq!(chat.view().disclosure.amount, 0.);
    }

    #[test]
    fn receipt_only_borrows_the_present_clock_for_an_explicit_fold() {
        let mut chat = ChatView::default();
        chat.set_route(true, "tide");
        let receipt = Some((4, PickerPhase::Selected));
        assert_eq!(chat.advance_status(0., true, false, receipt), (true, false));
        chat.toggle_detail();
        assert_eq!(chat.advance_status(20., true, false, receipt), (false, true));
        for t in [20.045, 20.09] {
            assert_eq!(chat.advance_status(t, true, false, receipt), (true, true));
        }
        assert_eq!(chat.advance_status(20.14, true, false, receipt), (true, false));
        assert_eq!(chat.advance_status(200., true, false, receipt), (false, false));
        let view = chat.view();
        assert_eq!(view.disclosure.amount, 1.);
        assert_eq!((view.status.stage, view.status.replay, view.status.picker), (0, None, receipt));
    }

    #[test]
    fn session_records_follow_the_issuing_route_and_never_arm_a_replay() {
        let mut chat = ChatView::default();
        let route = "10:/demo/pion/demo/sessions/motion";
        chat.set_route(false, route);
        assert!(chat.observe_session_picker(route, (1, PickerPhase::Waiting)));
        chat.set_route(false, "other");
        assert!(!chat.observe_session_picker(route, (1, PickerPhase::Selected)));
        assert!(chat.view().activity.records().is_empty());
        chat.set_route(false, route);
        chat.replay_status(None);
        assert_eq!(chat.advance_status(0., true, false, None), (false, false));
        assert_eq!(chat.view().activity.records().len(), 3);
        let key = RecordKey::Picker(1);
        assert!(!chat.show_record(Some(key))); // folded
        chat.advance_status(0., false, true, None);
        chat.toggle_detail();
        assert!(!chat.show_record(Some(RecordKey::Picker(99))));
        assert!(chat.show_record(Some(key)));
        assert_eq!(chat.view().activity.get(key).unwrap().state_label(), "已选择");
        chat.set_route(true, route); // Same text, different owner.
        assert!(!chat.show_record(Some(key)));
        chat.set_route(false, route);
        assert_eq!(chat.view().selected_record, Some(key));
        assert!(chat.show_record(None));
        assert_eq!(chat.view().status.replay, None);
    }

    #[test]
    fn each_route_and_mode_retains_its_own_expansion() {
        let mut chat = ChatView::default();
        chat.set_route(true, "a");
        chat.toggle_detail();
        chat.set_route(true, "b");
        assert!(!chat.view().disclosure.open);
        chat.set_route(false, "a");
        assert!(!chat.view().disclosure.open);
        chat.set_route(true, "a");
        assert!(chat.view().disclosure.open);
        assert!(!chat.set_route(true, "a"));
    }
}
