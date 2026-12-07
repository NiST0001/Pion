//! Local chat previews and opt-in backend transcript projection. Native layout
//! measures message glass and status lights; the composer owns the inline status surface.

use std::{cell::{Cell, RefCell}, collections::{BTreeSet, HashMap}, rc::Rc, time::{Duration, Instant}};

use gpui::{
    AnyElement, App, Bounds, ClickEvent, Div, Element, ElementId, Entity, GlobalElementId,
    InspectorElementId, LayoutId, MouseDownEvent, Pixels, RenderOnce, ScrollEvent, ScrollHandle, SharedString, Window, canvas, div, prelude::*, px, rgb,
};
use gpui_base::{Button, Scrollbar, ScrollbarHandle};
use crate::{composer_view::{CompletionDetail, ComposerShape}, system::file_picker::PickerPhase};

mod glass_frame;
#[cfg(all(test, target_os = "linux"))]
mod history_scroll_bench;
#[cfg(all(test, target_os = "linux"))]
mod history_geometry_tests;
#[cfg(all(test, target_os = "linux"))]
mod history_wheel_tests;
pub use glass_frame::{ChatFrameState, ChatGlassFrame};
pub(crate) use glass_frame::{OverlayGlass, measure_local_glass, overlay_glass_layer};
use glass_frame::edges;
#[cfg(test)]
use glass_frame::clipped_surface;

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
use crate::backend_interactions::{CommandDrawer, PickerSurface};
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
    pub yolo: Option<bool>,
    pub can_yolo: bool,
    pub revision: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SessionControl { Build, Plan, Model, Thinking, Yolo }

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SessionControlRequest {
    pub route: String,
    pub control: SessionControl,
    pub mode: Option<pion_native_dev::conversation_state::ConversationMode>,
    pub yolo: Option<bool>,
    pub revision: u64,
}

impl SessionControls {
    fn allows(&self, control: SessionControl) -> bool {
        match control {
            SessionControl::Build | SessionControl::Plan => self.can_mode,
            SessionControl::Model => self.can_model,
            SessionControl::Thinking => self.can_think,
            SessionControl::Yolo => self.can_yolo,
        }
    }

    fn value(&self, control: SessionControl) -> &str {
        match control {
            SessionControl::Build => "构建",
            SessionControl::Plan => "计划",
            SessionControl::Model => &self.model,
            SessionControl::Thinking => &self.thinking,
            SessionControl::Yolo => "YOLO",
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
    detail_requested: bool,
    slash_detail: bool,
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

// Keep the publisher's row buffer when freezing the display snapshot.
type TranscriptRows = Rc<Vec<BackendRow>>;

#[test]
fn transcript_publication_reuses_row_buffer_without_losing_order_or_turn_timing() {
    use pion_native_dev::chat_state::{ThinkingSummary, ThinkingSummarySource};
    let summary = reasoning_summary_view::Summary::new(Rc::new(reasoning_summary_view::Scope {
        epoch: 1, selection: 2, source: None, leaf: None,
    }), &ThinkingSummary { source: ThinkingSummarySource::OpenAiResponses, text: "Public".into(), partial: false });
    assert!(summary.is_some());
    let row = BackendRow { render_key: Some(1), latest_page: true, sdk_id: Some("user".into()),
        user: true, text: "prompt".into(), message_time: None, turn_time: None, turn_files: None,
        user_images: None, tool_group: None, reasoning_summary: None };
    let activity = |key, time| BackendRow { render_key: Some(key), sdk_id: None, user: false,
        text: String::new(), reasoning_summary: summary.clone(), turn_time: time, ..row.clone() };
    let rows = vec![activity(2, None), row.clone(), activity(3, Some("timing".into())),
        BackendRow { render_key: Some(4), text: "reply".into(), ..activity(4, None) }];
    let buffer = rows.as_ptr();
    let mut chat = ChatView::default();
    chat.set_route(false, "a");
    assert!(chat.set_backend_chat(false, "a", rows, BackendHistory::Ready, String::new(), false));
    let backend = chat.backend.as_ref().unwrap();
    assert_eq!(backend.rows.as_ptr(), buffer);
    assert_eq!(backend.rows[0].turn_time.as_deref(), Some("timing"));
    assert_eq!(backend.rows.iter().map(|row| row.render_key).collect::<Vec<_>>(), [Some(1), Some(4)]);
    assert_eq!(backend.activities.iter().map(|row| row.render_key).collect::<Vec<_>>(), [Some(2), Some(3), Some(4)]);
    assert!(backend.rows.iter().all(|row| row.reasoning_summary.is_none()));
    assert!(chat.backend_entities.borrow().is_empty());
    let (mounted, stage) = chat.backend_publication("a").unwrap();
    assert_eq!(stage, &BackendHistory::Ready);
    assert!(chat.set_backend_status("a", "正在打开原会话…", true));
    assert!(!chat.set_backend_status("a", "正在打开原会话…", true));
    assert!(mounted.ptr_eq(&chat.backend_publication("a").unwrap().0));
    chat.set_route(false, "b");
    assert!(chat.backend_publication("a").is_none());
    assert!(!chat.set_backend_status("a", "迟到状态", false));
    chat.set_route(false, "a");
    assert!(!mounted.ptr_eq(&chat.backend_publication("a").unwrap().0));
}

fn activity_identity(row: &BackendRow) -> (Option<(u64, Option<u64>)>, Option<(u64, &reasoning_summary_view::Scope)>) {
    (row.tool_group.as_ref().map(|group| (group.key, group.user_key())),
        row.render_key.zip(row.reasoning_summary.as_ref().map(|summary| summary.scope())))
}

fn split_backend_activity(rows: &mut Vec<BackendRow>, notes: &HashMap<u64, BackendNote>) -> Vec<BackendRow> {
    let mut activities = Vec::new();
    let mut kept = 0;
    for read in 0..rows.len() {
        let row = &mut rows[read];
        if row.tool_group.is_some() || row.reasoning_summary.is_some() {
            activities.push(BackendRow { user: false, text: String::new(), latest_page: row.latest_page,
                render_key: row.render_key, sdk_id: None, message_time: None, turn_time: None,
                turn_files: None, user_images: None, tool_group: row.tool_group.take(),
                reasoning_summary: row.reasoning_summary.take() });
            if !row.user && row.text.is_empty() && row.user_images.is_none()
                && row.render_key.and_then(|key| notes.get(&key)).is_none()
            {
                // Timing and #99 were assigned on the full timeline. Move
                // their placement only, never their owner or receipt.
                if kept > 0 {
                    let (time, files) = (row.turn_time.take(), row.turn_files.take());
                    let tail = &mut rows[kept - 1];
                    if time.is_some() { tail.turn_time = time; }
                    if files.is_some() { tail.turn_files = files; }
                    continue;
                }
                if row.turn_time.is_none() && row.turn_files.is_none() { continue; }
            }
        }
        // The retained prefix stays in display order; swap only after a hole.
        if kept != read { rows.swap(kept, read); }
        kept += 1;
    }
    rows.truncate(kept);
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

// Match the tracked Div's range rounding for extents not yet admitted by it.
fn history_scroll_max(content_height: Pixels, viewport_height: Pixels) -> Pixels {
    px(((f32::from(content_height - viewport_height) * 100.).round() / 100.).max(0.))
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
    Prepared(HistoryPlacement, HistoryReadingPlacementResult),
    Finished(HistoryReadingPlacementResult),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BackendNote { Compaction, AssistantError(&'static str) }

#[derive(Default)]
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

/// Occupied heights are hints until measured at the current width/DPI. Nearby
/// rows can warm layout without prepaint, hitboxes or glass; distant rows keep
/// spacer geometry. Keep the tracked ScrollHandle and its host-clock controller.
#[derive(Default)]
struct HistoryMeasurements {
    rows: TranscriptRows,
    heights: Vec<Pixels>,
    exact: Vec<bool>,
    // Starts of unmeasured runs. Point checks stay O(1), and even a very
    // long measured turn can certify a span without walking its rows.
    gaps: BTreeSet<usize>,
    tops: Vec<Pixels>,
    cached_extent: Option<Pixels>,
    has_height: bool,
    width: Pixels,
    scale: f32,
    forced: bool,
    oneiron: bool,
    preload: Option<HistoryPreload>,
}
impl HistoryMeasurements {
    fn sync(&mut self, rows: &TranscriptRows, index: &MergeRowIndex) -> bool {
        if Rc::ptr_eq(&self.rows, rows) { return false; }
        self.preload = None;
        if self.rows.is_empty() {
            // A cold branch has no height receipts to reconcile. Seed the
            // existing estimates directly, without inspecting screen-off rows.
            self.heights.resize(rows.len(), px(96.));
            self.exact.resize(rows.len(), false);
            if !rows.is_empty() { self.gaps.insert(0); }
        } else {
            let old = MergeRowIndex::new(&self.rows);
            let (heights, exact) = rows.iter().map(|row| row.merge_key().and_then(|key| {
                let i = old.unique(key)?;
                // A live delta invalidates exactness, not the occupied height of
                // the same row. Resetting a long reply to the cold estimate made
                // the parent clamp the offset on every publication.
                index.unique(key).is_some().then_some((self.heights[i], self.exact[i] && self.rows[i] == *row))
            }).unwrap_or((px(96.), false))).unzip();
            self.heights = heights;
            self.exact = exact;
            self.gaps = self.exact.iter().enumerate().filter_map(|(i, exact)|
                (!exact && (i == 0 || self.exact[i - 1])).then_some(i)).collect();
        }
        self.rows = rows.clone();
        self.cached_extent = None;
        true
    }
    fn set_measured(&mut self, index: usize, height: Pixels) {
        if f32::from(self.heights[index]).to_bits() != f32::from(height).to_bits() {
            self.heights[index] = height;
            self.cached_extent = None;
        }
        if !self.exact[index] {
            self.gaps.remove(&index);
            if self.exact.get(index + 1) == Some(&false) { self.gaps.insert(index + 1); }
            self.exact[index] = true;
        }
    }
    fn adopt_preload(&mut self, heights: &mut [(usize, Pixels)]) {
        // Keep old hints for a pane resize only discovered in prepaint.
        for (i, height) in heights {
            debug_assert!(!self.exact[*i]);
            let hint = self.heights[*i];
            self.set_measured(*i, *height);
            *height = hint;
        }
    }
    fn rollback_preload(&mut self, hints: Vec<(usize, Pixels)>) {
        for (i, hint) in hints {
            self.set_measured(i, hint);
            self.exact[i] = false;
            if i == 0 || self.exact[i - 1] { self.gaps.insert(i); }
            self.gaps.remove(&(i + 1));
        }
    }
    fn invalidate_exact(&mut self) {
        self.preload = None;
        self.exact.fill(false);
        self.gaps.clear();
        if !self.exact.is_empty() { self.gaps.insert(0); }
    }
    fn extent(&mut self) -> Pixels {
        if let Some(extent) = self.cached_extent { return extent; }
        // Keep the original addition order for both the tops and the occupied
        // extent; deriving one from the other can change scroll rounding.
        let mut top = px(18.);
        self.tops.clear();
        self.tops.extend(self.heights.iter().map(|height| { let y = top; top += *height + px(18.); y }));
        let extent = px(32.) + self.heights.iter().copied().sum::<Pixels>()
            + px(18.) * self.heights.len().saturating_sub(1) as f32;
        self.has_height = self.heights.iter().any(|&height| height > px(0.));
        self.cached_extent = Some(extent);
        extent
    }
    fn tops(&mut self) -> &[Pixels] {
        self.extent();
        &self.tops
    }
    fn index_at(&mut self, top: Pixels) -> usize {
        let tops = self.tops();
        tops.partition_point(|y| *y <= top).saturating_sub(1).min(tops.len().saturating_sub(1))
    }
    fn next_gap(&self, span: std::ops::RangeInclusive<usize>) -> Option<usize> {
        if span.is_empty() { return None; }
        if !self.exact[*span.start()] { return Some(*span.start()); }
        self.gaps.range(span).next().copied()
    }
    /// One viewport on either side, prepared nearest-first in small batches.
    /// The real visible range remains the only prepaint/reveal admission gate.
    fn preload_candidates(&mut self, top: Pixels, height: Pixels, visible: std::ops::Range<usize>,
        above: bool,
    ) -> Vec<usize> {
        if self.heights.is_empty() || height <= px(0.) { return Vec::new(); }
        let margin = height.clamp(px(240.), px(1200.));
        let first = self.index_at((top - margin).max(px(0.)));
        let end = self.tops().partition_point(|y| *y < top + height + margin);
        let mut before = (first..visible.start.min(end)).rev().filter(|&i| above && !self.exact[i]);
        let mut after = (visible.end.max(first)..end).filter(|&i| !self.exact[i]);
        let mut candidates = Vec::with_capacity(4);
        for _ in 0..2 {
            if let Some(i) = before.next() { candidates.push(i); }
            if let Some(i) = after.next() { candidates.push(i); }
        }
        candidates
    }
}

/// Borrow the settled frame geometry through all placement trials and receipt
/// queries. The only trial-dependent value is GPUI's snapped offset delta.
struct HistoryLayouts<'a> {
    measurements: &'a HistoryMeasurements,
    origin: gpui::Point<Pixels>,
    width: Pixels,
    snapped_offset: gpui::Point<Pixels>,
}
impl<'a> HistoryLayouts<'a> {
    fn at(&self, window: &Window) -> HistoryRowsAt<'a> {
        HistoryRowsAt { measurements: self.measurements, origin: self.origin, width: self.width,
            delta: window.pixel_snap_point(window.element_offset()) - self.snapped_offset }
    }
    fn bounds(&self, index: usize, window: &Window) -> Bounds<Pixels> {
        self.at(window).bounds(index)
    }
    fn is_exact(&self, index: usize) -> bool { self.measurements.exact[index] }
    fn exact_span(&self, start: usize, end: usize) -> bool {
        self.measurements.next_gap(start..=end).is_none()
    }
}

#[derive(Clone, Copy)]
struct HistoryRowsAt<'a> {
    measurements: &'a HistoryMeasurements,
    origin: gpui::Point<Pixels>,
    width: Pixels,
    delta: gpui::Point<Pixels>,
}
impl<'a> HistoryRowsAt<'a> {
    fn project_top(&self, local: Pixels) -> Pixels {
        // Preserve both f32 additions, including their order and snapping.
        (self.origin.y + local) + self.delta.y
    }
    fn top(&self, index: usize) -> Pixels { self.project_top(self.measurements.tops[index]) }
    fn bounds(&self, index: usize) -> Bounds<Pixels> {
        Bounds::new(gpui::point((self.origin.x + px(0.)) + self.delta.x, self.top(index)),
            gpui::size(self.width, self.measurements.heights[index]))
    }
    fn end_at(&self, y: Pixels) -> usize {
        self.measurements.tops.partition_point(|&top| self.project_top(top) <= y)
    }
    fn pose(&self) -> HistoryRowPose {
        HistoryRowPose { origin: self.origin, width: self.width, delta: self.delta }
    }
    fn visible_range(&self, clip: Bounds<Pixels>) -> std::ops::Range<usize> {
        self.visible_range_between(clip.top(), clip.bottom())
    }
    fn visible_range_between(&self, top: Pixels, bottom: Pixels) -> std::ops::Range<usize> {
        let tops = &self.measurements.tops;
        let end = tops.partition_point(|&top| self.project_top(top) < bottom);
        // Search on successor tops rather than on bottoms: after f32
        // translation, variable-height bottoms need not be monotone. A
        // successor bounds the previous local bottom, up to one rounding;
        // allow that and the three projection/bottom additions in f64. The
        // clip test below still uses the exact f32 rectangle (including ties).
        let origin = f32::from(self.origin.y) as f64;
        let delta = f32::from(self.delta.y) as f64;
        let offset = origin + delta;
        let magnitude = origin.abs() + delta.abs() + f32::from(tops.last().copied().unwrap_or_default()) as f64;
        let rounding = 4. * f64::from(f32::EPSILON) * magnitude.max(1.);
        let clip_top = f32::from(top) as f64;
        let start = tops[..end].partition_point(|&top| offset + f32::from(top) as f64 + rounding <= clip_top)
            .saturating_sub(1);
        start..end
    }
    fn visible_exact(self, reference: Pixels, clip: Bounds<Pixels>) -> impl Iterator<Item = (usize, Pixels)> + 'a {
        self.visible_range(clip).filter_map(move |i| {
            if !self.measurements.exact[i] { return None; }
            let row = self.bounds(i);
            history_row_intersects(row, clip).then(|| (i, row.top() - reference))
        })
    }
}

#[derive(Clone, Copy)]
struct HistoryRowPose {
    origin: gpui::Point<Pixels>,
    width: Pixels,
    delta: gpui::Point<Pixels>,
}

struct HistoryRailLayout {
    pose: HistoryRowPose,
    clip: Bounds<Pixels>,
    viewport: Bounds<Pixels>,
    offset: gpui::Point<Pixels>,
    max_y: Pixels,
    gesture: HistoryReadingGesture,
    rail_valid: bool,
    turn: HistoryTurnSample,
}

#[derive(Debug, PartialEq, Eq)]
enum HistoryTurnSample {
    Pending,
    Measured { sdk_id: Option<String>, user_key: Option<u64> },
    Retired,
}

impl HistoryTurnSample {
    fn rail_entry(&self) -> history_rail::ActiveEntry {
        match self {
            Self::Pending => history_rail::ActiveEntry::Pending,
            Self::Measured { sdk_id, .. } => history_rail::ActiveEntry::Measured(sdk_id.clone()),
            Self::Retired => history_rail::ActiveEntry::Retired,
        }
    }

    fn tool_user(&self, pending: Option<u64>) -> Option<u64> {
        match self {
            Self::Pending => pending,
            Self::Measured { user_key, .. } => *user_key,
            Self::Retired => None,
        }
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
    users: Vec<usize>,
    turn_breaks: Vec<usize>,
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
            if row.user { index.users.push(i); }
            if row.user || (row.tool_group.is_none() && !row.latest_page && row.sdk_id.is_none()) {
                index.turn_breaks.push(i);
            }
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

    fn unique_render_user(&self, rows: &[BackendRow], key: u64) -> Option<usize> {
        self.unique(MergeRowKey::Message(key)).filter(|&i| rows[i].user)
    }

    fn unique_sdk_user(&self, rows: &[BackendRow], id: &str) -> Option<usize> {
        if id.is_empty() { return None; }
        self.unique_sdk(id).filter(|&i| rows[i].user)
    }

    fn users_before(&self, end: usize) -> &[usize] {
        &self.users[..self.users.partition_point(|&i| i < end)]
    }

    fn next_turn_break(&self, start: usize) -> Option<usize> {
        self.turn_breaks.get(self.turn_breaks.partition_point(|&i| i < start)).copied()
    }
}

type VisibleMergeRows = Vec<(MergeRowKey, Pixels)>;

#[cfg_attr(test, derive(Debug, PartialEq))]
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

/// Bounded measurements and their source frame, owned by the route's cache.
/// The optional placement belongs to one layout, never to the scroll intent.
struct HistoryPreload {
    heights: Vec<(usize, Pixels)>,
    merge: Option<MergePlacement>,
    generation: u64,
    gesture: HistoryReadingGesture,
    selection: Option<u64>,
    following: bool,
    viewport: Bounds<Pixels>,
    clip: Bounds<Pixels>,
    offset: gpui::Point<Pixels>,
    max_y: Pixels,
    window_size: gpui::Size<Pixels>,
    clearance: Pixels,
    top_inset: Pixels,
    copy_code: bool,
}

impl HistoryPreload {
    fn owns_position(&self, state: &HistoryViewport) -> bool {
        self.gesture == state.gesture && self.selection == state.selection && self.following == state.following
    }

    fn rollback_y(&self, state: &HistoryViewport, physical: gpui::Point<Pixels>, admitted_max: Pixels,
        restored_max: Pixels,
    ) -> Option<Pixels> {
        // Undo only the tracked Div's exact clamp attributable to this batch.
        if !self.owns_position(state) || self.following || physical.x != self.offset.x || physical.y != -admitted_max
            || self.offset.y >= physical.y { return None; }
        let y = self.offset.y.max(-restored_max);
        (y < physical.y).then_some(y)
    }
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
    merge_rows: VisibleMergeRows,
}

impl HistoryGeometry {
    fn matches_scroll(&self, handle: &ScrollHandle) -> bool {
        self.viewport == handle.bounds() && self.offset == handle.offset() && self.max_y == handle.max_offset().y
    }
}

#[derive(Clone, Copy)]
enum BottomInput {
    // End explicitly seeks the tail; a stroke at a measured edge can also
    // keep its intent across output that grows before the next layout.
    Seek,
    Confirm(Pixels),
}

#[derive(Clone, Copy)]
struct PendingBottomInput {
    gesture: HistoryReadingGesture,
    selection: Option<u64>,
    input: BottomInput,
}

#[derive(Default)]
struct HistoryViewport {
    #[cfg(test)]
    synthetic_layout: bool,
    generation: u64,
    measured: Option<HistoryGeometry>,
    reading_painted: bool,
    bottom_clip: Option<Bounds<Pixels>>,
    placement: Option<HistoryPlacement>,
    merge_placement: Option<MergePlacement>,
    reading_placement: Option<(u64, ReadingPlacement)>,
    gesture: HistoryReadingGesture,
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
    edge_extent: Option<(Bounds<Pixels>, Pixels)>,
    edge_latch: EdgeLatch,
    direction: Option<HistoryEdge>,
    direction_generation: u64,
    // Layout owns the current tail; a wheel target belongs only to its stroke.
    following: bool,
    wheel_to_bottom: bool,
    latest_page: bool,
    latest_layout: bool,
    measuring_tail_max: Option<Pixels>,
    pending_bottom_input: Option<PendingBottomInput>,
}

impl HistoryViewport {
    fn current_turn_layout(&self, handle: &ScrollHandle) -> Option<&HistoryRailLayout> {
        self.rail_layout.as_ref().filter(|layout| layout.gesture == self.gesture
            && layout.viewport == handle.bounds() && layout.offset == handle.offset() && layout.max_y == handle.max_offset().y)
    }

    fn displayed_user(&self) -> Option<u64> {
        self.activity_turn.filter(|&(scope, _)| scope == self.gesture.scope).map(|(_, key)| key)
    }

    fn candidate_user(&self, handle: &ScrollHandle) -> Option<u64> {
        if !self.accepts_physical_scroll() { return None; }
        let pending = self.displayed_user();
        self.current_turn_layout(handle).map_or(pending, |layout| layout.turn.tool_user(pending))
    }

    fn invalidate(&mut self) -> u64 {
        self.generation = self.generation.wrapping_add(1);
        self.measured = None;
        self.reading_painted = false;
        self.rail_layout = None;
        self.bottom_clip = None;
        self.latest_layout = false;
        self.measuring_tail_max = None;
        self.generation
    }

    fn finish_reading_paint(&mut self, generation: u64) {
        if self.generation != generation || !self.input_enabled { return; }
        self.reading_painted = self.measured.as_ref().is_some_and(|m| m.reading.is_some());
        if let Some((_, receipt @ ReadingPlacement::Prepared(..))) = &mut self.reading_placement
            && let ReadingPlacement::Prepared(_, result) = std::mem::replace(receipt,
                ReadingPlacement::Finished(HistoryReadingPlacementResult::Retired))
        {
            *receipt = ReadingPlacement::Finished(result);
        }
    }

    fn retire_placements(&mut self) {
        self.invalidate();
        self.placement = None;
        self.merge_placement = None;
        self.reading_placement = None;
    }

    fn enter_follow(&mut self) {
        self.following = true;
        self.wheel_to_bottom = false;
        self.merge_placement = None;
        self.pending_bottom_input = None;
    }

    fn follow_from_input(&mut self, toward_bottom: bool, y: Pixels, max: Pixels) -> bool {
        // This viewport's measurement supersedes the range still admitted by the parent.
        let max = self.measuring_tail_max.unwrap_or(max);
        toward_bottom && history_edge_at(y, max, HistoryEdge::Bottom) && self.request_bottom_follow(false, y)
    }

    fn request_bottom_follow(&mut self, end: bool, y: Pixels) -> bool {
        if !self.latest_page || !self.accepts_physical_scroll() || self.edge_pending { return false; }
        if self.latest_layout {
            self.enter_follow();
            return true;
        }
        let measured_edge = self.measuring_tail_max.is_some_and(|max| history_edge_at(y, max, HistoryEdge::Bottom));
        self.pending_bottom_input = Some(PendingBottomInput { gesture: self.gesture, selection: self.selection,
            input: if end || measured_edge { BottomInput::Seek } else { BottomInput::Confirm(y) } });
        false
    }

    fn current_bottom_input(&self) -> Option<BottomInput> {
        let pending = self.pending_bottom_input?;
        (self.latest_page && pending.gesture == self.gesture && pending.selection == self.selection
            && !self.edge_pending && self.placement.is_none() && self.reading_placement.is_none()).then_some(pending.input)
    }

    fn settle_bottom_input(&mut self, y: Pixels, max: Pixels) -> bool {
        if !self.latest_layout { return false; }
        let input = self.current_bottom_input();
        self.pending_bottom_input = None;
        match input {
            Some(BottomInput::Seek) => {},
            Some(BottomInput::Confirm(sample)) if history_edge_at(sample, max, HistoryEdge::Bottom)
                && history_edge_at(y, max, HistoryEdge::Bottom) => {},
            _ => return false,
        }
        self.enter_follow();
        true
    }

    fn accepts_physical_scroll(&self) -> bool { self.input_enabled || self.measuring_visible }

    fn wheel_owns_scroll(&self) -> bool {
        self.accepts_physical_scroll() && !self.following && self.placement.is_none()
            && self.merge_placement.is_none() && self.reading_placement.is_none()
    }

    fn retire(&mut self) {
        self.retire_placements();
        self.input_enabled = false;
        self.measuring_visible = false;
        self.rail_visible = false;
        self.touch_pan = false;
        self.retire_edge();
        self.following = false;
        self.wheel_to_bottom = false;
        self.latest_page = false;
        self.pending_bottom_input = None;
        self.gesture = HistoryReadingGesture { scope: self.gesture.scope.wrapping_add(1), generation: 0 };
    }

    fn record_input(&mut self, scope: u64) -> bool {
        if !self.accepts_physical_scroll() || self.gesture.scope != scope { return false; }
        self.gesture.generation = self.gesture.generation.wrapping_add(1);
        self.following = false;
        self.wheel_to_bottom = false;
        self.pending_bottom_input = None;
        self.reading_placement = None;
        self.placement = None;
        self.merge_placement = None;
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
            for row in activities.iter() {
                if let (Some(key), Some(summary)) = (row.render_key, &row.reasoning_summary) {
                    body = body.child(reasoning_summary_view::render(key, summary, reasoning_summary_view::Controls {
                        owner: owner.clone(), states: summaries.clone(), generation, enabled, immediate, forced,
                    }));
                }
                if let Some(group) = row.tool_group.as_ref().filter(|group| group.belongs_to_turn(user_key)) {
                    body = body.child(tool_group_view::render(group, tool_group_view::Controls {
                        owner: owner.clone(), states: states.clone(), generation, enabled, immediate, forced,
                    }, |image| { images.entry(image.id).or_insert_with(|| image.clone()); }));
                }
            }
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
    transcript_selection: Option<TranscriptSelection>,
    status_anchor: Option<f64>,
    status_immediate: bool,
    quiet_status: bool,
    hover: Hover,
    session_controls: Option<SessionControls>,
    session_generation: u64,
    session_feedback: session_status_controls::Feedback,
}

impl ChatView {
    pub(super) fn set_quiet_status(&mut self, quiet: bool) {
        if self.quiet_status == quiet { return; }
        self.quiet_status = quiet;
        self.suspend_status();
    }

    pub fn set_route(&mut self, bot_mode: bool, route: &str) -> bool {
        let changed = !self.on_route(bot_mode, route);
        if changed {
            self.set_activity_turn(None);
            self.activity_body = None;
            self.set_slash_detail(false);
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
        Some(SessionControlRequest { route: self.route.clone(), control, mode: controls.mode, yolo: controls.yolo, revision: controls.revision })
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

    pub(super) fn backend_drawer_open(&self) -> bool {
        self.backend_drawer_requested(true)
    }

    pub(super) fn backend_drawer_requested(&self, fully_open: bool) -> bool {
        self.backend.is_some() && !self.bot_mode && self.views.get(&(false, self.route.clone()))
            .is_some_and(|view| view.detail_requested && !view.slash_detail
                && (!fully_open || view.disclosure.amount == 1.))
    }

    pub(super) fn command_scroll(&mut self) -> ScrollHandle {
        self.view().command_scroll.clone()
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
        view.detail_requested = true;
        view.slash_detail = false;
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

    /// Witness for the actual mounted document. A route reset replaces its row
    /// buffer even if the destination later has the very same route and label.
    pub(super) fn backend_publication(&self, route: &str) -> Option<(std::rc::Weak<Vec<BackendRow>>, &BackendHistory)> {
        if !self.on_route(false, route) { return None; }
        let backend = self.backend.as_ref()?;
        Some((Rc::downgrade(&backend.rows), &backend.history))
    }

    /// The caller verified the same mounted history and row-projection inputs.
    /// A new label or busy flag leaves measurements, notes and activities intact.
    pub(super) fn set_backend_status(&mut self, route: &str, label: &str, busy: bool) -> bool {
        if !self.on_route(false, route) { return false; }
        let Some(backend) = self.backend.as_mut() else { return false; };
        if backend.status_label.as_str() == label && backend.busy == busy { return false; }
        backend.status_label = SharedString::new(label);
        backend.busy = busy;
        true
    }

    pub(super) fn set_history_reading_rows(&mut self, route: &str, reading: Option<crate::reading_session::ReadingRows>) -> bool {
        if !self.on_route(false, route) { return false; }
        let Some(backend) = self.backend.as_mut() else { return false; };
        if backend.reading == reading { return false; }
        // Equal rows may be reused. The new root still needs its own paint.
        let mut state = self.history_viewport.borrow_mut();
        state.invalidate();
        if !backend.reading.as_ref().zip(reading.as_ref()).is_some_and(|(old, next)| old.same_branch(next)) {
            state.reading_placement = None;
        } else if let Some((_, receipt @ ReadingPlacement::Prepared(..))) = &mut state.reading_placement
            && let ReadingPlacement::Prepared(target, _) = std::mem::replace(receipt,
                ReadingPlacement::Finished(HistoryReadingPlacementResult::Retired))
        {
            *receipt = ReadingPlacement::Pending(target);
        }
        backend.reading = reading;
        true
    }

    #[cfg(test)]
    pub(crate) fn set_backend_chat(&mut self, bot_mode: bool, route: &str, rows: Vec<BackendRow>,
        history: BackendHistory, status_label: String, busy: bool,
    ) -> bool {
        self.publish_backend_chat(bot_mode, route, rows, history, status_label, busy, None)
    }

    /// Publish rows after `set_route`. Parent admits responses by selection
    /// incarnation. Cached rows keep their viewport during refresh or failure.
    pub(crate) fn publish_backend_chat(
        &mut self, bot_mode: bool, route: &str, mut rows: Vec<BackendRow>,
        history: BackendHistory, status_label: String, busy: bool, reading: Option<crate::reading_session::ReadingRows>,
    ) -> bool {
        if bot_mode || !self.on_route(false, route) { return false; }
        let (history, notes) = match history {
            BackendHistory::WithNotes(history, notes) => (*history, notes),
            history => (history, HashMap::new()),
        };
        let mut activities = split_backend_activity(&mut rows, &notes);
        let (rows, merge_index) = if let Some(previous) = self.backend.as_ref().filter(|p| p.rows.as_slice() == rows.as_slice()) {
            (previous.rows.clone(), previous.merge_index.clone())
        } else {
            let merge_index = Rc::new(MergeRowIndex::new(&rows));
            // Bound spare row storage retained by the route's measurements.
            if rows.capacity() - rows.len() > 256 { rows.shrink_to_fit(); }
            (Rc::new(rows), merge_index)
        };
        let shown = self.history_viewport.borrow().displayed_user();
        if shown.is_some_and(|key| merge_index.unique_render_user(&rows, key).is_none()) {
            self.set_activity_turn(None);
        }
        let old_activities = self.backend.as_ref().map_or(&[][..], |b| b.activities.as_ref());
        tool_group_view::reconcile(old_activities, &mut activities, &mut self.tool_serial, &self.tool_groups);
        reasoning_summary_view::reconcile(&activities, &self.reasoning_summaries);
        if !old_activities.iter().map(activity_identity).eq(activities.iter().map(activity_identity)) {
            self.activity_generation = self.activity_generation.wrapping_add(1);
        }
        let activities = if old_activities == activities.as_slice() {
            self.backend.as_ref().map_or_else(|| Rc::from([]), |b| b.activities.clone())
        } else { activities.into() };
        let projection = BackendChat { rows, merge_index, activities, notes: Rc::new(notes), history, reading, status_label: status_label.into(), busy };
        let document_changed = self.backend.as_ref().is_none_or(|previous| {
            !Rc::ptr_eq(&previous.rows, &projection.rows) || previous.notes != projection.notes || previous.history != projection.history
        });
        let previous_reading = self.backend.as_ref().and_then(|previous| previous.reading.as_ref());
        let same_reading_branch = match (previous_reading, projection.reading.as_ref()) {
            (Some(old), Some(next)) => old.same_branch(next),
            (None, None) => true,
            _ => false,
        };
        let same_context = same_reading_branch && previous_reading.is_some_and(|old| old.preview)
            && projection.reading.as_ref().is_some_and(|next| next.preview || next.version.is_some());
        if !document_changed {
            let reading_changed = self.set_history_reading_rows(route, projection.reading.clone());
            if self.backend.as_ref().is_some_and(|previous| {
                Rc::ptr_eq(&previous.activities, &projection.activities)
                    && previous.status_label == projection.status_label && previous.busy == projection.busy
            }) { return reading_changed; }
        }
        if document_changed {
            // Capture before replacing measured rows. A burst can publish more
            // than once before the next layout, so carry the original measurement.
            let mut state = self.history_viewport.borrow_mut();
            // A persisted image strip can change geometry on either page
            // class. Explicit page/jump placement still takes precedence.
            let same_latest = self.backend.as_ref().is_some_and(BackendChat::has_latest_tail)
                && projection.has_latest_tail();
            let merge = self.backend.as_ref().and_then(|previous| {
                if previous.history != BackendHistory::Ready || projection.history != BackendHistory::Ready
                    || previous.rows.first()?.latest_page != projection.rows.first()?.latest_page
                    || state.following || state.placement.is_some()
                    || matches!(&state.reading_placement, Some((_, ReadingPlacement::Pending(_))))
                { return None; }
                let handle = &self.backend_scroll.get(&(bot_mode, route.to_owned()))?.handle;
                let mut merge = if let Some(pending) = state.merge_placement.take() {
                    if pending.gesture != state.gesture { return None; }
                    pending
                } else {
                    let measured = state.measured.as_ref()?;
                    let reading = measured.reading.as_ref()?;
                    if !state.input_enabled || reading.gesture != state.gesture || !measured.matches_scroll(handle) {
                        return None;
                    }
                    MergePlacement { gesture: reading.gesture, rows: measured.merge_rows.clone() }
                };
                merge.rows.retain(|(key, _)| projection.merge_index.unique(*key).is_some());
                (!merge.rows.is_empty()).then_some(merge)
            });
            // Live tail updates can arrive after the explicit click and before
            // the next layout. Keep its intent only across latest→latest.
            let bottom = same_latest && state.placement == Some(HistoryPlacement::FollowBottom);
            // A same-source context upgrade keeps the original restore token
            // and pixel intent, including a trial that had not yet painted.
            // Input, selection and host retirement already clear this slot.
            let restore = state.reading_placement.take().and_then(|(token, placement)| {
                match placement {
                    ReadingPlacement::Pending(HistoryPlacement::Restore(restore))
                    | ReadingPlacement::Prepared(HistoryPlacement::Restore(restore), _)
                        if restore.live.get() && (same_context || (same_reading_branch && same_latest && restore.anchor.is_none())) =>
                    {
                        Some((token, ReadingPlacement::Pending(HistoryPlacement::Restore(restore))))
                    }
                    _ => None,
                }
            });
            state.retire_placements();
            state.reading_placement = restore;
            if !same_latest {
                // The new page earns input ownership in its own prepaint.
                state.latest_page = false;
                state.pending_bottom_input = None;
                state.following = false;
                state.wheel_to_bottom = false;
                if let Some(scroll) = self.backend_scroll.get(&(bot_mode, route.to_owned())) { scroll.smooth.cancel(); }
            }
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
        if placement != HistoryPlacement::FollowBottom {
            self.turn_cards.borrow_mut().clear();
            self.turn_card_anchor = None;
        }
        if let Some(scroll) = self.backend_scroll.get(&(self.bot_mode, self.route.clone())) { scroll.smooth.cancel(); }
        let mut viewport = self.history_viewport.borrow_mut();
        viewport.invalidate();
        viewport.following = false;
        viewport.wheel_to_bottom = false;
        viewport.pending_bottom_input = None;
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
        if self.history_viewport.borrow().selection != selection { self.set_activity_turn(None); }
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
        if pending {
            state.pending_bottom_input = None;
            state.edge_input = None;
            state.edge_armed = false;
        }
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
        if self.history_rail.as_ref().map(|p| (p.selection, p.ticket)) != rail.as_ref().map(|p| (p.selection, p.ticket)) {
            if let Some(layout) = self.history_viewport.borrow_mut().rail_layout.as_mut() { layout.rail_valid = false; }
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

    pub(crate) fn history_active_entry(&self, route: &str, _latest: bool) -> history_rail::ActiveEntry {
        use history_rail::ActiveEntry;
        let state = self.history_viewport.borrow();
        if self.route != route || !state.rail_visible
            || self.backend.as_ref().is_none_or(|backend| backend.rows.is_empty()) {
            return ActiveEntry::Retired;
        }
        let Some(scroll) = self.backend_scroll.get(&(self.bot_mode, self.route.clone())) else { return ActiveEntry::Retired; };
        state.current_turn_layout(&scroll.handle).filter(|layout| layout.rail_valid)
            .map_or(ActiveEntry::Pending, |layout| layout.turn.rail_entry())
    }

    /// Observe input independently of layout to retire an in-flight restore.
    pub(crate) fn history_reading_gesture(&self, route: &str) -> Option<HistoryReadingGesture> {
        (self.route == route && self.backend.is_some()).then(|| self.history_viewport.borrow().gesture)
    }

    /// Measured on a visible, unblocked Ready frame with at least one visible
    /// row. The anchor is the nearest user row whose top is at or above the
    /// uncovered viewport top, including an offscreen row. Its signed offset is in logical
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
        (measured.matches_scroll(handle) && reading.gesture == state.gesture)
            .then(|| reading.clone())
    }

    pub(crate) fn history_save_measurement(&self, route: &str, version: crate::reading_session::ReadingRowsVersion)
        -> Option<HistoryReadingMeasurement>
    {
        let reading = self.backend.as_ref()?.reading.as_ref()?;
        if reading.version != Some(version) || !self.history_viewport.borrow().reading_painted { return None; }
        self.history_reading_measurement(route)
    }

    /// The return control only needs this frame's uncovered clip and gesture.
    /// It stays usable while manual reading awaits a fresh SDK row measurement.
    pub(crate) fn history_bottom_clip(&self, route: &str, has_newer: bool) -> Option<(Bounds<Pixels>, HistoryReadingGesture)> {
        if !self.on_route(false, route) { return None; }
        let state = self.history_viewport.borrow();
        if !state.accepts_physical_scroll() || (!has_newer && state.following) || state.placement == Some(HistoryPlacement::FollowBottom) {
            return None;
        }
        Some((state.bottom_clip?, state.gesture))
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
        if let Some(scroll) = self.backend_scroll.get(&(self.bot_mode, self.route.clone())) { scroll.smooth.cancel(); }
        let mut state = self.history_viewport.borrow_mut();
        state.invalidate();
        state.retire_edge();
        state.following = false;
        state.wheel_to_bottom = false;
        state.pending_bottom_input = None;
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
            Some((current, ReadingPlacement::Pending(_) | ReadingPlacement::Prepared(..))) if *current == token => Pending,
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
        self.set_activity_turn(None);
        self.history_rail_state.borrow_mut().retire();
        self.turn_cards.borrow_mut().clear();
        self.turn_card_anchor = None;
        if let Some(scroll) = self.backend_scroll.get(&(self.bot_mode, self.route.clone())) { scroll.smooth.cancel(); }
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
        if self.bot_mode { StatusSpace::new(header, spare) } else { StatusSpace::session(header, spare) }
    }

    pub(super) fn drawer_has_room(space: StatusSpace) -> bool { space.detail > CAP_CLEARANCE }

    pub(super) fn picker_has_room(space: StatusSpace) -> bool { space.picker_detail > CAP_CLEARANCE }

    pub(super) fn status_action_fits(space: StatusSpace, action: StatusAction) -> bool {
        match action {
            StatusAction::Replay | StatusAction::Session(SessionControl::Build | SessionControl::Plan | SessionControl::Yolo, _) => true,
            StatusAction::Session(SessionControl::Model | SessionControl::Thinking, _) => Self::picker_has_room(space),
            StatusAction::Detail | StatusAction::Record(_) | StatusAction::Records => Self::drawer_has_room(space),
        }
    }

    pub(super) fn slash_detail_fits(space: StatusSpace) -> bool {
        Self::status_action_fits(space, StatusAction::Detail)
            && space.detail >= CompletionDetail::ROW_HEIGHT + CAP_CLEARANCE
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
        !v.slash_detail && v.disclosure.open && v.disclosure.amount == 1. && v.selected_record.is_none()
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

    fn candidate_activity_turn(&self) -> Option<u64> {
        let backend = self.backend.as_ref()?;
        let scroll = self.backend_scroll.get(&(self.bot_mode, self.route.clone()))?;
        self.history_viewport.borrow().candidate_user(&scroll.handle)
            .filter(|&key| backend.merge_index.unique_render_user(&backend.rows, key).is_some())
    }

    pub(super) fn tool_turn_current(&self, user_key: Option<u64>, generation: u64) -> bool {
        generation == self.activity_generation && user_key.is_some()
            && self.history_viewport.borrow().displayed_user() == user_key
            && self.candidate_activity_turn() == user_key
    }

    fn set_activity_turn(&mut self, user_key: Option<u64>) -> bool {
        let mut viewport = self.history_viewport.borrow_mut();
        let next = user_key.map(|key| (viewport.gesture.scope, key));
        if viewport.activity_turn == next { return false; }
        let previous = std::mem::replace(&mut viewport.activity_turn, next).map(|(_, key)| key);
        drop(viewport);
        if let (Some(backend), Some(previous)) = (&self.backend, previous) {
            for group in backend.activities.iter().filter_map(|row| row.tool_group.as_deref())
                .filter(|group| group.user_key() == Some(previous))
            { group.retire_turn(&self.tool_groups); }
        }
        self.activity_generation = self.activity_generation.wrapping_add(1);
        true
    }

    fn apply_activity_turn_sample(&mut self, generation: u64) -> bool {
        if self.history_viewport.borrow().generation != generation { return false; }
        self.set_activity_turn(self.candidate_activity_turn())
    }

    /// Consume the existing paint receipt, outside paint. A turn-only update
    /// dirties the drawer body, leaving the transcript publication untouched.
    pub(super) fn advance_activity_turn(&mut self, generation: u64, cx: &mut App) {
        let prior_generation = self.activity_generation;
        if self.apply_activity_turn_sample(generation) && let Some(body) = &self.activity_body {
            let next = self.history_viewport.borrow().displayed_user();
            body.update(cx, |body, cx| {
                // A publication or disclosure change already queued its own
                // render. Do not give its old button snapshot a new generation.
                if body.generation != prior_generation { return; }
                body.user_key = next;
                body.generation = self.activity_generation;
                if body.activities.is_some() { cx.notify(); }
            });
        }
    }

    pub(super) fn set_slash_detail(&mut self, open: bool) -> bool {
        let immediate = self.status_immediate;
        let view = self.view();
        if view.slash_detail == open { return false; }
        view.slash_detail = open;
        let target = open || view.detail_requested;
        if view.disclosure.open != target {
            view.disclosure.set_open(target, immediate);
            self.status_anchor = None;
        }
        self.activity_generation = self.activity_generation.wrapping_add(1);
        true
    }

    pub fn toggle_detail(&mut self) {
        self.activity_generation = self.activity_generation.wrapping_add(1);
        let immediate = self.status_immediate;
        let view = self.view();
        let fresh = !view.disclosure.open && view.disclosure.amount == 0.;
        view.detail_requested = !view.disclosure.open;
        view.slash_detail = false;
        view.disclosure.set_open(view.detail_requested, immediate);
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
                    let animate = motion && !immediate && now.is_finite();
                    scroll.smooth.set_animation_enabled(animate);
                    let mut state = self.history_viewport.borrow_mut();
                    let (changed, mut ticking) = scroll.smooth.advance_host(animate && state.wheel_owns_scroll());
                    if changed {
                        let handle = &scroll.handle;
                        state.measure_edge_input(handle);
                        let toward_bottom = state.wheel_to_bottom;
                        if state.follow_from_input(toward_bottom, handle.offset().y, handle.max_offset().y) {
                            scroll.smooth.cancel();
                            ticking = false;
                        }
                    }
                    if !ticking { state.wheel_to_bottom = false; }
                    (changed, ticking)
                });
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
        let quiet = self.quiet_status;
        let hover = self.hover.clone();
        let view = self.view();
        let receipt_changed = if bot {
            let changed = view.status.picker != picker;
            view.status.sync_picker(picker);
            changed
        } else { false }; // Session picker events arrive once, tagged with their issuing route.
        let wave_visible = !quiet && view.wave_active(bot);
        let replay_visible = quiet && bot && view.status.replay.is_some();
        let RouteView { status, disclosure, .. } = view;
        let hover_changed = (mode_changed || receipt_changed || !wave_visible) && hover.retire();
        // A picker change supersedes replay before the frame can spend time.
        // The first ordinary frame after any pause only reanchors the clock.
        let previous = if receipt_changed { None } else { previous };
        let next_anchor = (motion && !immediate && now.is_finite() && (wave_visible || replay_visible || disclosure.moving()))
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
        // Quiet Oneiron stages retain explicit local replay without advancing
        // decorative wave or hover clocks. Disclosure keeps its host timing.
        let replay_changed = replay_visible && dt > 0. && status.advance_replay(dt, count);
        self.status_anchor = next_anchor.filter(|_| wave_visible || (replay_visible && status.replay.is_some()) || disclosure.moving());
        (receipt_changed || hover_changed || settle_wave || fold_changed || replay_changed || (wave_visible && dt > 0.), self.status_anchor.is_some())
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

    #[cfg(test)]
    pub(crate) fn present_history_layout_for_test(&mut self) {
        // Admit synthetic layout/paint only; platform visibility still controls
        // reading receipts, user input and actual preload ownership.
        self.history_viewport.borrow_mut().synthetic_layout = true;
    }

    #[cfg(test)]
    pub(crate) fn transcript(&mut self, frame: &ChatGlassFrame, forced: bool, blocked: bool,
        link_owner: gpui::WeakEntity<crate::composer_view::MainView>,
    ) -> Div {
        self.transcript_with_clearance(frame, forced, blocked, link_owner, None, None)
    }

    #[cfg(test)]
    pub(super) fn sample_history_scroll(&mut self) -> ScrollHandle { self.view().transcript.clone() }

    /// The floating parent writes its bottom clearance before requesting the
    /// transcript's layout. Inline callers use zero or `None`. The editor
    /// adapter belongs to this pane's mounted Composer, even in inline layout.
    pub(crate) fn transcript_with_clearance(&mut self, frame: &ChatGlassFrame, forced: bool, blocked: bool,
        link_owner: gpui::WeakEntity<crate::composer_view::MainView>, clearance: Option<Rc<Cell<Pixels>>>,
        editor_wheel: Option<SmoothScrollHandle>,
    ) -> Div {
        self.transcript_impl(frame, forced, blocked, link_owner, clearance, editor_wheel, None, px(0.))
    }

    /// Reads this pane's same-frame Composer clip top in window logical pixels,
    /// after parent prepaint has measured both siblings. `None` from the reader
    /// withholds the new turn sample. Top inset scrolls; clearance owns the tail.
    pub(super) fn transcript_with_composer_top(&mut self, frame: &ChatGlassFrame, forced: bool, blocked: bool,
        link_owner: gpui::WeakEntity<crate::composer_view::MainView>, clearance: Option<Rc<Cell<Pixels>>>,
        editor_wheel: Option<SmoothScrollHandle>, composer_top: Rc<dyn Fn() -> Option<Pixels>>, top_inset: Pixels,
    ) -> Div {
        self.transcript_impl(frame, forced, blocked, link_owner, clearance, editor_wheel, Some(composer_top), top_inset)
    }

    fn transcript_impl(&mut self, frame: &ChatGlassFrame, forced: bool, blocked: bool,
        link_owner: gpui::WeakEntity<crate::composer_view::MainView>, clearance: Option<Rc<Cell<Pixels>>>,
        editor_wheel: Option<SmoothScrollHandle>, composer_top: Option<Rc<dyn Fn() -> Option<Pixels>>>, top_inset: Pixels,
    ) -> Div {
        let oneiron = self.quiet_status && !self.bot_mode;
        if blocked { self.set_activity_turn(None); }
        if let Some(backend) = &self.backend {
            let mut transcript = div().w_full().min_w_0().flex_1().min_h(px(0.)).flex().flex_col().overflow_hidden();
            let notice = backend.notice().map(|(notice, hint)| {
                let spacing = px(if oneiron { 28. } else { 8. });
                div().flex_none().px(px(12.)).pt(spacing + top_inset).pb(spacing)
                    .flex().flex_col().gap(px(10.))
                    .text_size(px(if oneiron { 24. } else { 14. }))
                    .line_height(px(if oneiron { 34. } else { 22. }))
                    .text_color(ink(forced, if oneiron { 0xf2e8dc } else { MUTED })).child(notice)
                    .when(oneiron, |d| d.child(div().text_size(px(16.)).line_height(px(26.))
                        .text_color(ink(forced, MUTED)).child(hint)))
            });
            let (generation, scope) = {
                let mut viewport = self.history_viewport.borrow_mut();
                if blocked {
                    viewport.placement = None;
                    viewport.merge_placement = None;
                    viewport.reading_placement = None;
                    viewport.input_enabled = false;
                    viewport.measuring_visible = false;
                    viewport.rail_visible = false;
                    viewport.touch_pan = false;
                    viewport.wheel_to_bottom = false;
                    viewport.latest_page = false;
                    viewport.pending_bottom_input = None;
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
                context_preview: backend.reading.as_ref().is_some_and(|reading| reading.preview),
                markdown_motion: self.markdown_motion,
                markdown_now: self.markdown_now,
                markdown_ticking: self.markdown_ticking,
                markdown_receipts: self.markdown_receipts.clone(),
                links: self.markdown_links.clone(),
                row_actions: !self.bot_mode,
                oneiron,
                clearance,
                top_inset,
                composer_top,
                selection: selection.clone(),
                link_owner: link_owner.clone(),
            };
            if blocked || forced || self.status_immediate { scroll.smooth.set_animation_enabled(false); }
            let input = HistoryScrollInput { handle: scroll.handle.clone(), smooth: scroll.smooth.clone(),
                owner: link_owner, viewport: self.history_viewport.clone(), editor_wheel,
                scope, focus: self.history_focus.clone(), focus_color: ink(forced, ACCENT), selection, top_inset };
            // The navigation gutter is reserved independently of index arrival.
            let messages = history_rail::transcript_column(messages);
            let messages = if top_inset > px(0.) && backend.rows.is_empty() {
                // Keep the top inset in the scroller even without a notice.
                // A real notice spans the full width, outside the rail gutter.
                div().w_full().flex_shrink_0().flex().flex_col()
                    .when(notice.is_none(), |d| d.pt(top_inset)).children(notice).child(messages)
            } else {
                transcript = transcript.children(notice);
                messages
            };
            return transcript.child(crate::controls::content_glass::transcript(
                scroll_region_with_reading("backend-chat-history", &scroll.handle, blocked, messages, Some(input))
                    .flex_1().min_h(px(0.))));
        }
        if !self.bot_mode && (self.route.is_empty() || local_draft_id(false, &self.route).is_some()) {
            let empty = div().w_full().min_h_0().when(oneiron, |d| d.px(px(16.)))
                .pt(top_inset + px(if oneiron { 26. } else { 0. }))
                .when(oneiron, |d| d.child(diagnostic_transcript_heading(forced)));
            return if top_inset > px(0.) {
                scroll_region("chat-history", &self.view().transcript, blocked, empty.flex_none()).flex_1().min_h_0()
            } else { empty.flex_1() };
        }
        let bot = self.bot_mode;
        let sample = Sample::for_route(bot, &self.route);
        let view = self.view();
        let mut messages = div().w_full().flex_shrink_0().flex().flex_col().gap(px(if oneiron { 26. } else { 18. }))
            .pt(top_inset + px(if oneiron { 26. } else { 18. })).pr(px(12.))
            .when(oneiron, |d| d.pl(px(16.)));
        // Bot retains its local sample inside either shell. The diagnostics
        // notice belongs only to the ordinary non-backend transcript.
        messages = if bot {
            messages.child(div().text_size(px(14.)).text_color(ink(forced, MUTED)).child("本地对话示例"))
        } else { messages.child(diagnostic_transcript_heading(forced)) };
        for (index, (user, text)) in [(true, sample.prompt), (false, sample.reply),
            (true, sample.follow_up), (false, sample.closing)].into_iter().enumerate() {
            if !text.is_empty() {
                messages = messages.child(message(index, user, text, frame, forced, oneiron));
            }
        }
        let messages = SampleTranscriptContent { messages, clearance };
        scroll_region("chat-history", &view.transcript, blocked, history_rail::transcript_column(messages)).flex_1().min_h(px(0.))
    }

    pub(super) fn reserves_history_navigation(&self) -> bool { self.backend.is_some() && !self.bot_mode }

    /// Mount as a pane sibling of the transcript and Composer, not inside the
    /// reading viewport. Its fixed gutter is upstream of the Composer lane.
    pub(super) fn history_navigation(&self, frame: &ChatGlassFrame, forced: bool, blocked: bool,
        owner: gpui::WeakEntity<crate::composer_view::MainView>,
    ) -> Option<history_rail::Rail> {
        let viewport = self.history_viewport.clone();
        let state = viewport.borrow();
        let ready = !blocked && self.backend.as_ref().is_some_and(|b| b.history == BackendHistory::Ready);
        let Some(projection) = self.history_rail.as_ref().filter(|p|
            ready && p.index.landmarks.len() >= 2 && state.selection == Some(p.selection)) else {
            *self.history_rail_state.borrow_mut() = history_rail::State::default();
            return None;
        };
        let generation = state.generation;
        drop(state);
        let route = self.route.clone();
        Some(history_rail::Rail { projection: projection.clone(), state: self.history_rail_state.clone(), forced,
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
        })
    }

    fn history_scroll_handoff(&self) -> impl Fn() + use<> {
        let viewport = self.history_viewport.clone();
        let smooth = self.backend_scroll.get(&(self.bot_mode, self.route.clone())).map(|s| s.smooth.clone());
        let scope = viewport.borrow().gesture.scope;
        move || {
            if let Some(smooth) = &smooth { retire_history_wheel(&viewport, smooth, scope); }
        }
    }

    fn backend_activity_body(&mut self, shown: bool, enabled: bool, forced: bool, cx: &mut App) -> Entity<BackendActivityBody> {
        let backend = self.backend.as_ref().filter(|_| shown);
        let snapshot = BackendActivityBody {
            activities: backend.map(|backend| backend.activities.clone()),
            status_label: backend.map(|backend| backend.status_label.clone()),
            owner: self.activity_owner.clone(),
            states: self.tool_groups.clone(),
            summaries: self.reasoning_summaries.clone(),
            atlas: self.activity_image_atlas.clone(),
            user_key: self.history_viewport.borrow().displayed_user(),
            generation: self.activity_generation, enabled, forced,
        };
        if let Some(entity) = &self.activity_body {
            entity.update(cx, |body, _| *body = snapshot);
            entity.clone()
        } else {
            self.activity_body.insert(cx.new(|_| snapshot)).clone()
        }
    }

    pub fn render(
        &mut self,
        frame: &ChatGlassFrame,
        forced: bool,
        blocked: bool,
        space: StatusSpace,
        header_effects: bool,
        drawer_effects: bool,
        window: &Window, cx: &mut App,
        pointer: impl Fn(StatusPointer, &mut Window, &mut App) + 'static,
        press: impl Fn(StatusAction, &MouseDownEvent, &mut Window, &mut App) + 'static,
        activate: impl Fn(StatusAction, &ClickEvent, &mut Window, &mut App) + 'static,
        completion: Option<CompletionDetail>,
    ) -> Div {
        let quiet = self.quiet_status;
        let backend = self.backend.as_ref().map(|backend| {
            (backend.status_label(), backend.busy, backend.activities.len())
        });
        let queue_slot = self.queue_slot.clone().filter(|_| backend.is_some() && !self.bot_mode);
        let completing = completion.is_some();
        let command = !completing && self.command_drawer_present(cx);
        let queue_present = queue_slot.as_ref().is_some_and(|slot| crate::backend_interactions::QueueDrawer::present(slot, cx));
        let queue_summary = queue_slot.as_ref().and_then(|slot| crate::backend_interactions::QueueDrawer::summary(slot, cx));
        let has_activity = backend.as_ref().is_none_or(|(_, _, len)| *len != 0);
        let can_disclose = Self::status_action_fits(space, StatusAction::Detail);
        let activity_visible = !completing && !command && backend.is_some() && can_disclose && self.view().disclosure.amount > 0.;
        let activity_enabled = activity_visible && !blocked && drawer_effects && self.view().disclosure.open && self.view().disclosure.amount == 1.;
        let activity_body = self.backend_activity_body(activity_visible, activity_enabled, forced, cx);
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
            let without_picker;
            let controls = if Self::picker_has_room(space) { controls } else {
                without_picker = SessionControls { can_model: false, can_think: false, ..controls.clone() };
                &without_picker
            };
            session_status_controls::row(controls, self.session_generation, &self.session_feedback,
                !blocked && header_effects && owner.is_some() && gpui_base::active_focus_trap(window, cx).is_none(),
                forced, immediate, &button, move |action, over, window, cx| {
                    if let Some(owner) = &owner {
                        let _ = owner.update(cx, |this, cx| this.status_control_hover(action, over, window, cx));
                    }
                })
        });
        let command_owner = self.activity_owner.clone();
        let (wheel_listener, wheel_witness) = crate::controls::wheel_boundary(self.history_scroll_handoff());
        // The header stays in the hit area from the first frame of opening,
        // before the clipped drawer's mutation buttons can take input.
        let view = self.view();
        let expanded = view.disclosure.open && can_disclose;
        let amount = if can_disclose { view.disclosure.amount } else { 0. };
        let selected = backend.is_none() && !bot && view.selected_record.is_some() && amount > 0.;
        let interactive = !blocked && expanded && amount == 1.;
        let header_height = space.header;
        let shape = ComposerShape::new(header_height);
        let detail_height = space.detail * amount;
        let state = &view.status;
        let wave_active = !quiet && backend.is_none() && view.wave_active(bot);
        let lamps = frame.status_lamps(forced, blocked || !header_effects, !wave_active);
        let pointer = (header_effects && !forced && !blocked && wave_active)
            .then(|| -> status_hover::PointerListener { Rc::new(pointer) });
        let backend_status = backend.is_some();
        let (track, count, detail_label, description) = if let Some(completion) = &completion {
            (div().flex_1().min_w_0().px(px(6.)).truncate().text_size(px(15.))
                .text_color(ink(forced, 0xf1e9df)).child(completion.label),
                String::new(), format!("收起{}", completion.label), "")
        } else if let Some((label, busy, _)) = backend {
            let count = String::new();
            let mut detail = if !can_disclose { "放大窗口可查看详情" } else if expanded { "收起详情" } else { "展开详情" }.to_owned();
            if !label.is_empty() { detail.push_str(&format!("，{label}")); }
            if let Some(queue) = &queue_summary { detail.push_str(&format!("，{queue}")); }
            (div().flex_1().min_w_0().truncate().text_size(px(if quiet { 19. } else { 15. }))
                .when(busy, |d| d.font_weight(gpui::FontWeight::SEMIBOLD))
                .text_color(ink(forced, if busy { ACCENT } else { FOREGROUND })), count, detail, "")
        } else if bot {
            let (source, receipt, description) = status_copy(state, sample);
            let receipt_labels = [source];
            let labels = if receipt { &receipt_labels[..] } else { BOT_STAGES };
            let active = if receipt { 0 } else { state.stage };
            let count = if receipt { "回执".to_owned() } else { format!("{}/{}", active + 1, labels.len()) };
            let mut label = format!("{source}，{count} {}，{}详情", labels[active], if expanded { "收起" } else { "展开" });
            if state.replay.is_some() && !immediate { label.push_str("，回放中"); }
            if expanded && space.detail < 36. { label.push_str(&format!("：{description}")); }
            let track = if quiet {
                div().flex_1().min_w_0().flex().items_center().justify_center().gap(px(18.))
                    .overflow_hidden().text_size(px(19.))
                    .children(labels.iter().enumerate().map(|(index, label)| div().min_w_0().truncate()
                        .text_color(ink(forced, if index == active { FOREGROUND } else { MUTED }))
                        .when(index == active, |d| d.font_weight(gpui::FontWeight::SEMIBOLD)).child(*label)))
            } else {
                stage_track(labels, active, state.wave_frame(BOT_STAGES.len()), forced, header_height, lamps, hover, pointer)
            };
            (track, count, label, description)
        } else {
            let headline = "";
            let count = format!("工具记录 {}", view.activity.records().len());
            let label = if can_disclose {
                format!("{headline}，{}{count}", if expanded { "收起" } else { "展开" })
            } else { format!("{headline}，{count}，放大窗口可查看记录") };
            let track = if wave_active {
                stage_track(&[headline], 0, state.wave.frame(0, 1), forced, header_height, lamps, hover, pointer)
            } else {
                div().flex_1().min_w_0().px(px(6.)).truncate().text_size(px(if quiet { 19. } else { 15. }))
                    .text_color(ink(forced, FOREGROUND)).child(headline)
            };
            (track, count, label, "")
        };
        let replay_label = if immediate { "本地步进" } else { "本地回放" };
        let toggle = button("chat-status-toggle".into(), StatusAction::Detail, !blocked && can_disclose)
            .track_focus(view.toggle_focus.get_or_insert_with(|| cx.focus_handle()))
            .h_full().rounded(px(6.)).flex().items_center()
            .aria_expanded(expanded).accessibility_label(detail_label);
        let chevron = div().w(px(13.)).h(px(13.)).flex().items_center().justify_center()
            .child(canvas(|_, _, _| (), move |bounds, _, window, _| paint_icon(ControlIcon::ChevronDown,
                bounds, std::f32::consts::PI * amount, [1.; 2], window)).size(px(13.)));
        let count = (!backend_status && !completing && !selected && (command || has_activity)).then(|| div().w(px(if bot { 27. } else if quiet { 110. } else { 80. }))
            .max_w(gpui::relative(if bot { 0.23 } else { 0.34 }))
            .truncate().text_center().text_color(ink(forced, MUTED)).child(count));
        let controls = div().h_full().flex_1().min_w_0().flex().items_center().gap(px(2.)).overflow_hidden();
        let controls = if backend_status {
            // Let the metadata clip inside its own lane before it can crowd
            // the real pointer/keyboard target at the end of the header.
            controls.child(div().h_full().flex_1().min_w_0().flex().items_center().gap(px(2.)).overflow_hidden()
                .children(session_row).child(track).children(count)
                .children(queue_summary.as_ref().map(|label| div().text_size(px(if quiet { 16. } else { 12. })).text_color(ink(forced, MUTED))
                    .max_w(gpui::relative(0.40)).truncate().child(label.clone()))))
                .child(toggle.w(px(32.)).max_w(gpui::relative(1.)).min_w_0().px(px(0.)).flex_shrink_0().justify_center()
                    .focus_visible(|s| s.border_1().border_color(rgb(0xffffff)))
                    .child(chevron.flex_none().max_w(gpui::relative(1.))))
        } else {
            controls.children(session_row).child(toggle.flex_1().min_w_0().gap(px(3.)).overflow_hidden().child(track)
                .children(count).child(chevron.max_w(gpui::relative(0.37))))
        };
        let spacer = || if quiet { div().w(px(16.)).flex_none() } else { cap_spacer(&shape) };
        let strip = status_strip(header_height).when(quiet, |d| d.text_size(px(17.)).line_height(px(22.)))
            .child(spacer()).child(controls
            .when(selected && !completing, |d| d.child(session_activity_view::back(interactive, forced, &button)
                .track_focus(view.focus.back_handle(cx)).self_center().w(px(78.)).max_w(gpui::relative(0.34)).h_full()))
            .when(bot && state.replay_allowed(), |d| d.child(button("chat-status-replay".into(), StatusAction::Replay, !blocked)
                .w(px(if quiet { 86. } else { 56. })).max_w(gpui::relative(0.38)).min_w(px(0.)).flex_shrink_0().h_full().rounded(px(6.))
                .text_color(ink(forced, FOREGROUND)).accessibility_label(replay_label)
                .child(div().w_full().truncate().text_center().child(replay_label)))))
            .child(spacer());
        let header = div().w_full().h(px(header_height)).flex_none().flex().items_center().child(strip);
        // The parent owns the only glass and forced-colors outline. Keep the
        // header whole if transient editor growth consumes the detail's space.
        let mut status = div().relative().w_full().h(px(header_height + detail_height)).min_h(px(header_height))
            .flex_shrink_1().flex().flex_col().child(wheel_listener).child(header);
        if detail_height > 0. {
            let picker = command && queue_slot.as_ref().is_some_and(|panel| PickerSurface::present(panel, cx));
            let body = if completing {
                // Preserve the activity/record state and scroll handles while
                // the edit-owned completion list temporarily takes this lane.
                div().child(div().absolute().w(px(0.)).h(px(0.)).child(activity_body))
            } else if let Some(panel) = queue_slot.as_ref().filter(|_| command) {
                // Give command options the whole scroll lane; keep the activity
                // offset intact for when the command surface closes.
                div().w_full().min_w_0().flex_none()
                    .when(interactive && drawer_effects, |body| body.capture_any_mouse_down(move |event, window, cx| {
                        if event.button != gpui::MouseButton::Left { return; }
                        // Preserve editor focus; check preedit before mouse-down can end it.
                        let admitted = command_owner.as_ref().is_some_and(|owner| owner.update(cx, |view, cx| {
                            view.command_drawer_press(window, cx)
                        }).unwrap_or(false));
                        window.prevent_default();
                        if !admitted { cx.stop_propagation(); }
                    }))
                    .child(CommandDrawer { panel: panel.clone(), interactive: interactive && drawer_effects })
                    .child(div().absolute().w(px(0.)).h(px(0.)).child(activity_body))
            } else if backend_status {
                div().w_full().flex().flex_col()
                    .children(queue_slot.filter(|_| queue_present).map(|panel| {
                        div().id("composer-status-queue-slot").w_full().flex_none()
                            .child(crate::backend_interactions::QueueDrawer { panel, interactive: interactive && drawer_effects })
                    }))
                    .child(activity_body)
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
            let scroll_body = if let Some(completion) = completion {
                completion.panel.child(body.absolute().w(px(0.)).h(px(0.))).into_any_element()
            } else if picker {
                PickerSurface::viewport(scroll_id, scroll, body, interactive && drawer_effects).into_any_element()
            } else {
                scroll_region(scroll_id, scroll, !interactive || command && !drawer_effects, body)
                    .flex_1().min_w_0().min_h(px(0.)).into_any_element()
            };
            let detail = div().absolute().left_0().right_0().bottom(px(CAP_CLEARANCE))
                .h(px((space.detail - CAP_CLEARANCE).max(0.))).flex().opacity(amount)
                .when(picker, |detail| detail.occlude())
                .child(spacer()).child(scroll_body).child(spacer());
            status = status.child(div().relative().w_full().min_h(px(0.)).flex_1().overflow_hidden().child(detail));
        } else if backend_status {
            status = status.child(div().absolute().w(px(0.)).h(px(0.)).child(activity_body));
        }
        status.child(wheel_witness)
    }
}

impl BackendChat {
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

#[derive(IntoElement)]
struct SampleTranscriptContent {
    messages: Div,
    clearance: Option<Rc<Cell<Pixels>>>,
}

impl RenderOnce for SampleTranscriptContent {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // Keep the existing sample padding even when the composer is inline.
        self.messages.pb(px(24.) + transcript_clearance(self.clearance.as_deref()))
    }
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
            let handoff = input.clone();
            viewport = viewport.child(canvas(move |_, window, cx| {
                measured.measure_host(window, cx);
            }, move |_, _, window, _| {
                window.on_mouse_event(move |_: &MouseDownEvent, phase, _, _| {
                    if phase == gpui::DispatchPhase::Capture { pointer.cancel(); }
                });
                if handoff.editor_wheel.is_some() {
                    window.on_mouse_event(move |_: &ScrollEvent, phase, window, _| {
                        if phase == gpui::DispatchPhase::Capture {
                            handoff.retire_wheel_for_editor(window);
                        }
                    });
                }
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
                        let page_step = (keyboard.handle.bounds().size.height - keyboard.top_inset).max(px(0.)) * 0.9;
                        let (edge, distance) = match key {
                            "up" => (HistoryEdge::Top, px(40.)), "down" => (HistoryEdge::Bottom, px(40.)),
                            "pageup" => (HistoryEdge::Top, page_step),
                            "pagedown" => (HistoryEdge::Bottom, page_step),
                            "home" => (HistoryEdge::Top, keyboard.handle.max_offset().y),
                            "end" => (HistoryEdge::Bottom, keyboard.handle.max_offset().y),
                            _ => return,
                        };
                        if keyboard.owner.update(cx, |view, cx| view.backend_draft_has_preedit(window, cx)).unwrap_or(true) { return; }
                        let mut state = keyboard.viewport.borrow_mut();
                        if !state.record_input(keyboard.scope) { return; }
                        state.directed_input(&keyboard.handle, edge, EdgeStroke::Key { repeat: event.is_held });
                        keyboard.scroll_by(if edge == HistoryEdge::Top { distance } else { -distance });
                        if key == "end" {
                            state.request_bottom_follow(true, keyboard.handle.offset().y);
                        } else {
                            keyboard.maybe_follow(&mut state, edge == HistoryEdge::Bottom);
                        }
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
                // Reserve the packet for the editor before creating any history
                // input receipt. Otherwise Bubble offers nested scrollers first.
                if input.editor_owns_scroll(window) { return; }
                let preedit = input.owner.update(cx, |view, cx| view.backend_draft_has_preedit(window, cx)).unwrap_or(true);
                let mut state = input.viewport.borrow_mut();
                if !window.is_window_active() || !state.accepts_physical_scroll() || state.gesture.scope != input.scope { return; }
                let touch = event.source == gpui::ScrollSource::Touch;
                if touch {
                    match event.touch_phase {
                        gpui::TouchPhase::Started => { state.touch_pan = true; state.edge_latch = EdgeLatch::default(); }
                        gpui::TouchPhase::Cancelled => {
                            input.smooth.cancel();
                            state.wheel_to_bottom = false;
                            state.pending_bottom_input = None;
                            state.touch_pan = false;
                            state.retire_edge();
                            return;
                        }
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
                let toward_bottom = edge == HistoryEdge::Bottom;
                if !preedit && !cx.reduce_motion() && input.smooth.host_wheel(event, window) {
                    state.wheel_to_bottom = toward_bottom;
                } else {
                    input.scroll_by(delta.y);
                }
                input.maybe_follow(&mut state, toward_bottom);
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
    editor_wheel: Option<SmoothScrollHandle>,
    scope: u64,
    focus: Option<gpui::FocusHandle>,
    focus_color: gpui::Rgba,
    selection: Option<TranscriptSelection>,
    top_inset: Pixels,
}

impl HistoryScrollInput {
    fn editor_owns_scroll(&self, window: &Window) -> bool {
        self.editor_wheel.as_ref().is_some_and(|editor| editor.editor_owns_scroll(window))
    }

    fn retire_wheel_for_editor(&self, window: &Window) {
        // Capture runs before Textarea's own offer, including when it consumes
        // the packet. Use the current clipped hitbox of this pane's editor.
        if self.editor_owns_scroll(window) {
            retire_history_wheel(&self.viewport, &self.smooth, self.scope);
        }
    }

    fn scroll_by(&self, dy: Pixels) {
        self.smooth.cancel();
        let old = self.handle.offset();
        let max = self.handle.max_offset().y;
        self.handle.set_offset(gpui::point(old.x, (old.y + dy).clamp(-max, px(0.))));
    }

    fn maybe_follow(&self, state: &mut HistoryViewport, toward_bottom: bool) {
        if state.follow_from_input(toward_bottom, self.handle.offset().y, self.handle.max_offset().y) {
            self.smooth.cancel();
        }
    }

    fn record(&self) -> bool {
        let mut state = self.viewport.borrow_mut();
        if !state.record_input(self.scope) { return false; }
        self.smooth.cancel();
        state.retire_edge();
        true
    }
}

fn retire_history_wheel(viewport: &RefCell<HistoryViewport>, smooth: &SmoothScrollHandle, scope: u64) {
    let mut state = viewport.borrow_mut();
    if state.gesture.scope != scope || !state.accepts_physical_scroll() { return; }
    smooth.cancel();
    if state.wheel_to_bottom { state.pending_bottom_input = None; }
    state.wheel_to_bottom = false;
    if state.touch_pan || state.edge_latch.last.is_some_and(|(_, stroke)| matches!(stroke, EdgeStroke::Wheel(_) | EdgeStroke::Touch)) {
        state.retire_edge();
    }
    state.touch_pan = false;
    // Preserve offsets, layout follow and explicit reading placement.
}

impl ScrollbarHandle for HistoryScrollInput {
    fn viewport_bounds(&self) -> Bounds<Pixels> { self.handle.bounds() }
    fn offset(&self) -> gpui::Point<Pixels> { self.handle.offset() }
    fn content_size(&self) -> gpui::Size<Pixels> { ScrollbarHandle::content_size(&self.handle) }
    fn set_offset(&self, offset: gpui::Point<Pixels>) {
        let old = self.handle.offset();
        if self.record() {
            self.handle.set_offset(offset);
            self.maybe_follow(&mut self.viewport.borrow_mut(), offset.y <= old.y);
        }
    }
    fn start_drag(&self) { self.record(); }
}

type BackendRowEntities = Rc<RefCell<HashMap<u64, Entity<BackendRowView>>>>;
type HistoryImageAtlas = Rc<RefCell<HashMap<gpui::ImageId, std::sync::Arc<gpui::RenderImage>>>>;
type TurnCardStates = Rc<RefCell<HashMap<u64, (Rc<turn_file_card::Card>, Rc<RefCell<turn_file_card::State>>)>>>;

struct BackendRowContent {
    rows: TranscriptRows,
    index: usize,
    user_text: SharedString,
    markdown: OwnedBlocks,
    dirty: bool,
}

impl BackendRowContent {
    fn new(rows: TranscriptRows, index: usize) -> Self {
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

    fn update(&mut self, rows: &TranscriptRows, index: usize) -> bool {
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
    body_role: MessageBodyRole,
    frame: ChatGlassFrame,
    forced: bool,
    animate: bool,
    live: bool,
    now: f64,
    receipts: PaintReceipts,
    open_link: Option<MarkdownLinkAction>,
    measure_code_copy: Option<bool>,
    selection: Option<TranscriptSelection>,
    oneiron: bool,
}

impl gpui::Render for BackendRowView {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let row = &self.content.rows[self.content.index];
        if row.user {
            return transcript_user(row, self.content.user_text.clone(), self.content.index, self.selection.as_ref(), &self.frame, self.forced, self.oneiron);
        }
        let body = if let Some(copy_code) = self.measure_code_copy {
            self.content.markdown.measure(self.forced, copy_code)
        } else {
            self.content.markdown.render(self.forced, self.animate, self.live, self.now, &self.receipts,
                self.open_link.as_ref(), self.selection.as_ref(), self.content.index)
        };
        message_body(self.content.index, self.body_role, body, &self.frame, self.forced, self.oneiron)
    }
}

/// Lives immediately inside the tracked Div: its prepaint runs after GPUI has
/// measured and clamped the new extent, but before any row/GlassSurface/hitbox
/// has been prepainted. Apply the difference under GPUI's existing scroll mask.
struct BackendHistoryRows {
    rows: TranscriptRows,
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
    context_preview: bool,
    markdown_motion: bool,
    markdown_now: f64,
    markdown_ticking: bool,
    markdown_receipts: PaintReceipts,
    links: Option<Rc<MarkdownLinkScope>>,
    row_actions: bool,
    oneiron: bool,
    clearance: Option<Rc<Cell<Pixels>>>,
    top_inset: Pixels,
    composer_top: Option<Rc<dyn Fn() -> Option<Pixels>>>,
    selection: Option<TranscriptSelection>,
    link_owner: gpui::WeakEntity<crate::composer_view::MainView>,
}

impl IntoElement for BackendHistoryRows {
    type Element = Self;
    fn into_element(self) -> Self { self }
}

impl BackendHistoryRows {
    fn code_copy_available(&self) -> bool { self.links.is_some() && self.ready && !self.blocked }

    fn render_row(&self, index: usize, measure_only: bool, window: &Window, cx: &mut App) -> AnyElement {
        use gpui::AppContext;
        let row = &self.rows[index];
        let unique_key = row.render_key.filter(|key| self.merge_index.unique(MergeRowKey::Message(*key)).is_some());
        let note = unique_key.and_then(|key| self.notes.get(&key));
        let summary = note == Some(&BackendNote::Compaction);
        let body_role = if summary { MessageBodyRole::ContextSummary } else { MessageBodyRole::Assistant };
        let animate = self.markdown_motion && self.ready && !self.blocked && !self.forced
            && window.is_visible() && window.is_window_active() && !cx.reduce_motion();
        let body = (|| {
            if !row.user && !summary && row.text.is_empty() && (row.turn_time.is_some() || row.turn_files.is_some())
            {
                return div().into_any_element(); // Metadata-only fallback, no message bubble.
            }
            let Some(key) = unique_key else {
                // Rows without an unambiguous private key retain their existing inert projection.
                if row.user {
                    return message(index, true, row.text.clone(), &self.frame, self.forced, self.oneiron).into_any_element();
                }
                let mut markdown = OwnedBlocks::default();
                markdown.update(&row.text);
                let body = if measure_only { markdown.measure(self.forced, false) }
                    else { markdown.render(self.forced, false, false, self.markdown_now, &self.markdown_receipts, None, None, index) };
                return message_body(index, body_role, body, &self.frame, self.forced, self.oneiron).into_any_element();
            };
            // Live rows converge to SDK rows under the same private render key.
            // SDK identity never participates in the cache or Entity key.
            let code_copy = !summary && self.code_copy_available();
            let measure_code_copy = measure_only.then_some(code_copy);
            let selection = self.selection.as_ref().filter(|_| !measure_only && !summary).cloned();
            let open_link: Option<MarkdownLinkAction> = self.links.as_ref().filter(|_| !row.user && !measure_only && code_copy)
                .map(|scope| {
                    let (scope, rows, owner, document) = (scope.clone(), self.rows.clone(), self.link_owner.clone(), self.generation);
                    MarkdownLinkAction { scope: scope.clone(), activate: Rc::new(move |activation, window, cx| {
                        if !window.is_window_active() || !window.is_visible() { return; }
                        let intent = MarkdownLinkIntent { scope: scope.clone(), rows: rows.clone(), index, activation, document };
                        let _ = owner.update(cx, |view, cx| view.emit_markdown_link(intent, cx));
                    }) }
                });
            let mut previous = self.entities.borrow_mut();
            let entity = if let Some(entity) = previous.get(&key).cloned() {
                entity.update(cx, |view, _| {
                    view.content.update(&self.rows, index);
                    view.body_role = body_role;
                    // Frame owners/actions remain fresh even when immutable text
                    // is reused. Geometry and reveal receipts still run each frame.
                    view.frame = self.frame.clone();
                    view.forced = self.forced;
                    view.oneiron = self.oneiron;
                    view.animate = animate;
                    view.live = row.latest_page && row.sdk_id.is_none();
                    view.now = self.markdown_now;
                    view.receipts = self.markdown_receipts.clone();
                    view.open_link = open_link;
                    view.measure_code_copy = measure_code_copy;
                    view.selection = selection;
                });
                entity
            } else {
                let entity = cx.new(|_| BackendRowView {
                    content: BackendRowContent::new(self.rows.clone(), index), body_role, frame: self.frame.clone(), forced: self.forced,
                    animate, live: row.latest_page && row.sdk_id.is_none(), now: self.markdown_now,
                    receipts: self.markdown_receipts.clone(), open_link, measure_code_copy, selection, oneiron: self.oneiron,
                });
                previous.insert(key, entity.clone());
                entity
            };
            entity.into_any_element()
        })();
        let body = if let Some(&BackendNote::AssistantError(detail)) = note {
            let detail = div().min_w_0().text_sm().text_color(ink(self.forced, MUTED)).child(detail);
            if row.text.is_empty() { detail.into_any_element() }
            else { div().min_w_0().flex().flex_col().gap(px(4.)).child(body).child(detail).into_any_element() }
        } else { body };
        let body = backend_row_metadata(body, row, self.forced, self.oneiron);
        let Some(card) = row.turn_files.as_ref().filter(|_| self.row_actions && self.ready) else { return body; };
        let key = card.changes.user_key;
        let state = if measure_only {
            self.turn_cards.borrow().get(&key).map(|(_, state)| state.clone()).unwrap_or_default()
        } else {
            self.turn_cards.borrow_mut().entry(key).or_insert_with(|| (card.clone(), Default::default())).1.clone()
        };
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
    type RequestLayoutState = (Pixels, Option<HistoryPreload>);
    type PrepaintState = Vec<AnyElement>;

    fn id(&self) -> Option<ElementId> { None }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> { None }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>,
        window: &mut Window, cx: &mut App) -> (LayoutId, Self::RequestLayoutState) {
        use gpui::Refineable;
        let clearance = transcript_clearance(self.clearance.as_deref());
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
        let adopted = self.adopt_preload(&mut measurements, clearance, window);
        // The tracked Div admits the same extent used by placement trials.
        let mut body = div().w_full().flex_shrink_0().h(self.occupied_height(measurements.extent(), clearance));
        let style = gpui::Style::default().refined(body.style().clone());
        (window.request_layout(style, [], cx), (clearance, adopted))
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>,
        (clearance, adopted): &mut Self::RequestLayoutState, window: &mut Window, cx: &mut App) -> Vec<AnyElement> {
        let handle = &self.scroll.handle;
        let viewport = handle.bounds();
        let clip = viewport.intersect(&window.content_mask().bounds)
            .intersect(&Bounds::new(gpui::point(px(0.), px(0.)), window.viewport_size()));
        let reading_clip = history_reading_clip(viewport, clip, self.top_inset, *clearance);
        let physical = handle.offset();
        let snapped = window.pixel_snap_point(window.element_offset());
        let mut start = physical;
        if let Some(preload) = adopted.take() {
            let mut measurements = self.scroll.measurements.borrow_mut();
            if let Some(y) = self.preload_offset(&preload, &measurements, bounds, viewport, reading_clip, window) {
                start.y = y;
            } else {
                start.y = self.rollback_preload(preload, &mut measurements, viewport, clip, *clearance, window)
                    .unwrap_or(physical.y);
            }
        }
        // Trial the manual preload's anchor or rollback without publishing a
        // competing offset. The final placement commits once below.
        window.with_element_offset(start - physical, |window| {
            self.prepaint_rows(bounds, snapped, viewport, clip, reading_clip, *clearance, start, window, cx)
        })
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState, elements: &mut Vec<AnyElement>, window: &mut Window, cx: &mut App) {
        // GPUI paints from each row's stored prepaint bounds.
        self.markdown_receipts.clear();
        if let Some(selection) = &self.selection { selection.watch_pointer(window); }
        for row in elements { row.paint(window, cx); }
        let turn_changed = {
            let mut state = self.viewport.borrow_mut();
            if state.generation == self.generation && state.input_enabled
                && let Some(layout) = state.rail_layout.as_mut()
            {
                let top = match &self.composer_top {
                    Some(measured) => measured(),
                    None if self.clearance.is_none() => Some(layout.clip.bottom()), // Inline transcript ends above the Composer.
                    None => None,
                };
                let measurements = self.scroll.measurements.borrow();
                let HistoryRowPose { origin, width, delta } = layout.pose;
                layout.turn = self.reading_turn(HistoryRowsAt { measurements: &measurements, origin, width, delta }, layout.clip, top);
            }
            state.finish_reading_paint(self.generation);
            state.generation == self.generation && state.candidate_user(&self.scroll.handle) != state.displayed_user()
        };
        let viewport = self.viewport.borrow();
        if viewport.generation != self.generation || !viewport.input_enabled { self.markdown_receipts.clear(); }
        let wake_markdown = !self.markdown_ticking && self.markdown_receipts.pending();
        if turn_changed || wake_markdown {
            // Share the existing post-paint frame handoff. Only the drawer
            // receives a notification when the reading turn changes.
            let (viewport, generation, receipts) = (self.viewport.clone(), self.generation, self.markdown_receipts.clone());
            let owner = self.link_owner.clone();
            window.on_next_frame(move |window, cx| {
                if turn_changed {
                    let _ = owner.update(cx, |view, cx| view.advance_activity_turn(generation, cx));
                }
                let viewport = viewport.borrow();
                if wake_markdown && viewport.generation == generation && viewport.input_enabled && receipts.pending()
                    && window.is_visible() && window.is_window_active() && !cx.reduce_motion()
                { window.refresh(); }
            });
        }
    }
}

// GPUI's tracked Div supplies the admitted max. Newly measured shrinkage
// can tighten it now; growth becomes reachable on the next parent layout.
fn follow_offset(max: Pixels, admitted_height: Pixels, measured_height: Pixels) -> Pixels {
    -(max + (measured_height - admitted_height).min(px(0.))).max(px(0.))
}

fn clamp_preload_rollback(y: Pixels, occupied: Pixels, viewport_height: Pixels) -> Pixels {
    y.max(-history_scroll_max(occupied, viewport_height))
}

impl BackendHistoryRows {
    fn leading(&self) -> Pixels {
        // Empty notices provide their own in-flow inset above the rows element.
        if self.rows.is_empty() { px(0.) } else { self.top_inset }
    }

    fn row_origin(&self, mut origin: gpui::Point<Pixels>) -> gpui::Point<Pixels> {
        origin.y += self.leading();
        origin
    }

    fn occupied_height(&self, rows_extent: Pixels, clearance: Pixels) -> Pixels {
        rows_extent + clearance + self.leading()
    }

    fn reading_reference(&self, viewport: Bounds<Pixels>) -> Pixels {
        // The new physical viewport starts above the old reading reference.
        // Keep entry-relative offsets anchored to the top of uncovered content.
        viewport.top() + self.top_inset
    }

    fn has_latest_tail(&self) -> bool {
        self.ready && self.rows.first().is_some_and(|row| row.latest_page)
    }

    fn can_preload(&self, state: &HistoryViewport) -> bool {
        self.ready && !self.blocked && state.generation == self.generation && state.input_enabled
            && state.placement.is_none() && state.merge_placement.is_none() && state.reading_placement.is_none()
            && state.pending_bottom_input.is_none() && !state.edge_pending && state.edge_input.is_none()
    }

    fn adopt_preload(&self, measurements: &mut HistoryMeasurements, clearance: Pixels, window: &Window) -> Option<HistoryPreload> {
        let mut preload = measurements.preload.take()?;
        let state = self.viewport.borrow();
        let handle = &self.scroll.handle;
        // transcript_with_clearance retires the public geometry on each new
        // tree. Accept only that single transition and the unchanged handle.
        if !window.is_visible() || !(self.generation == preload.generation || self.generation == preload.generation.wrapping_add(1))
            || preload.gesture.scope != state.gesture.scope || preload.window_size != window.viewport_size()
            || preload.clearance != clearance || preload.top_inset != self.top_inset || measurements.scale != window.scale_factor()
            || measurements.forced != self.forced || measurements.oneiron != self.oneiron
            || preload.copy_code != self.code_copy_available()
        { return None; }
        if !self.can_preload(&state) || !preload.owns_position(&state)
            || preload.viewport != handle.bounds() || preload.offset != handle.offset() || preload.max_y != handle.max_offset().y
        {
            // At most one batch may be reused when the next settled frame
            // picks its own candidates and anchor. Never apply a stale anchor.
            measurements.preload = Some(preload);
            return None;
        }
        drop(state);
        let old_extent = measurements.extent();
        measurements.adopt_preload(&mut preload.heights);
        let delta = measurements.extent() - old_extent;
        // Don't let GPUI clamp a manual offset to the proposed extent before
        // we have a chance to verify the pane and apply the anchored offset.
        if !preload.following && handle.offset().y < -(preload.max_y + delta.min(px(0.))).max(px(0.)) {
            measurements.rollback_preload(preload.heights);
            return None;
        }
        Some(preload)
    }

    fn preload_offset(&self, preload: &HistoryPreload, measurements: &HistoryMeasurements, bounds: Bounds<Pixels>,
        viewport: Bounds<Pixels>, clip: Bounds<Pixels>, window: &mut Window,
    ) -> Option<Pixels> {
        let width = (bounds.size.width - px(12.)).max(px(0.));
        let state = self.viewport.borrow();
        if !self.can_preload(&state) || !preload.owns_position(&state) || !window.is_visible()
            || viewport != preload.viewport || clip != preload.clip || width != measurements.width { return None; }
        drop(state);
        let handle = &self.scroll.handle;
        let offset = handle.offset();
        if preload.following { return Some(offset.y); } // The normal tail placement owns this frame.
        if offset != preload.offset { return None; }
        let Some(merge) = &preload.merge else { return Some(offset.y); };
        let layouts = HistoryLayouts { measurements, origin: self.row_origin(bounds.origin), width,
            snapped_offset: window.pixel_snap_point(window.element_offset()) };
        self.merge_offset(merge, &layouts, viewport, clip, offset, handle.max_offset().y, window)
    }

    fn rollback_preload(&self, mut preload: HistoryPreload, measurements: &mut HistoryMeasurements,
        viewport: Bounds<Pixels>, clip: Bounds<Pixels>, clearance: Pixels, window: &Window,
    ) -> Option<Pixels> {
        measurements.rollback_preload(std::mem::take(&mut preload.heights));
        let state = self.viewport.borrow();
        if !self.can_preload(&state) || !window.is_visible()
            || clip.size.width <= px(0.) || clip.size.height <= px(0.) { return None; }
        let handle = &self.scroll.handle;
        // The new viewport is known now. Undo only the part of the clamp that
        // the rolled-back heights make reachable, even if admitted max is zero.
        let occupied = self.occupied_height(measurements.extent(), clearance);
        let restored_max = history_scroll_max(window.pixel_snap(occupied), viewport.size.height);
        preload.rollback_y(&state, handle.offset(), handle.max_offset().y, restored_max)
    }

    fn prepaint_rows(&self, bounds: Bounds<Pixels>, snapped_offset: gpui::Point<Pixels>, viewport: Bounds<Pixels>,
        clip: Bounds<Pixels>, reading_clip: Bounds<Pixels>, clearance: Pixels, old_offset: gpui::Point<Pixels>,
        window: &mut Window, cx: &mut App,
    ) -> Vec<AnyElement> {
        let reading_visible = reading_clip.size.height > px(0.);
        let mut measurements = self.scroll.measurements.borrow_mut();
        let layout_visible = window.is_visible();
        #[cfg(test)]
        let layout_visible = layout_visible || self.viewport.borrow().synthetic_layout;
        let can_measure = layout_visible && clip.size.width > px(0.) && clip.size.height > px(0.);
        let (layouts, mut elements, settled, occupied) = self.layout_visible(bounds, snapped_offset, viewport, clip, reading_clip, clearance,
            &mut measurements, can_measure, window, cx);
        let layouts = &layouts;
        let handle = &self.scroll.handle;
        let mut offset = old_offset;
        let mut state = self.viewport.borrow_mut();
        let current = state.generation == self.generation;
        let visible = current && !self.blocked && window.is_visible()
            && clip.size.width > px(0.) && clip.size.height > px(0.);
        let paint_visible = current && !self.blocked && can_measure;
        let max = handle.max_offset().y;
        // The rollback trial may restore a position that the parent will admit
        // only on its next layout. Keep that frame out of the receipt path.
        let restoring_preload_range = old_offset.y < -max && old_offset != handle.offset();
        if visible && restoring_preload_range {
            // A row brought into view by the trial can shrink the rolled-back estimate.
            offset.y = clamp_preload_rollback(old_offset.y, window.pixel_snap(occupied), viewport.size.height);
            if settled { window.refresh(); }
        }
        let settled = settled && !restoring_preload_range;
        if current {
            // A dirty layout withholds receipts, not physical input. A wheel
            // up must still be able to interrupt the tail during a live burst.
            state.input_enabled = visible && settled;
            state.measuring_visible = visible && !settled;
            state.reading_painted = false;
            state.rail_visible = visible && self.ready;
            state.rail_layout = None;
            state.bottom_clip = (state.rail_visible && reading_visible && !self.rows.is_empty()).then_some(reading_clip);
            let latest = self.has_latest_tail();
            state.latest_page = visible && latest;
            state.latest_layout = state.latest_page && settled;
            // This internal edge witness does not publish reading or rail
            // receipts. The tail row must have been measured in this pass.
            state.measuring_tail_max = (state.latest_page && !settled && !restoring_preload_range
                && elements.last().is_some_and(|(i, _)| *i + 1 == self.rows.len()))
                .then(|| history_scroll_max(window.pixel_snap(occupied), viewport.size.height));
            if !state.latest_page { state.pending_bottom_input = None; }
            state.following &= latest;
            if state.settle_bottom_input(old_offset.y, max) { self.scroll.smooth.cancel(); }
            // A verified explicit return can take ownership even if a live
            // update is still measuring. Only anchor-based receipts wait.
            if visible && latest && state.placement == Some(HistoryPlacement::FollowBottom) {
                state.placement = None;
                self.scroll.smooth.cancel();
                state.enter_follow();
            }
            let placement = if visible && settled { state.placement.take() } else { None };
            let merge = if visible && settled && reading_visible { state.merge_placement.take() } else { None };
            if !settled || !reading_visible { state.measured = None; }
            if !visible {
                // A temporarily empty clip has no geometry receipt. Keep the
                // request for the next owned layout; host retirement clears it.
                state.touch_pan = false;
            }
            if visible && settled {
                // Only the first displayed successful window defaults to the
                // tail. Cached/error frames and later updates never force it.
                let first = self.ready && !self.rows.is_empty() && !self.scroll.showed_rows.replace(true);
                let reading = state.reading_placement.take();
                let restoring = matches!(&reading, Some((_, ReadingPlacement::Pending(_))));
                let placement = placement.or_else(|| (reading.is_none() && first && state.gesture.generation == 0).then_some(
                    if latest { HistoryPlacement::FollowBottom } else { HistoryPlacement::Bottom }));
                if placement.is_some() || restoring { state.following = false; }
                state.reading_placement = match reading {
                    Some((token, ReadingPlacement::Pending(target))) if self.ready && reading_visible => {
                        let (y, result) = self.resolve_reading_placement(&target, layouts, viewport, reading_clip, old_offset, max, window);
                        if let Some(y) = y { offset.y = y; }
                        if latest && y == Some(-max) && result == HistoryReadingPlacementResult::Applied
                            && matches!(&target, HistoryPlacement::Restore(restore) if restore.anchor.is_none())
                        { state.enter_follow(); }
                        // A short Context window can exclude geometry needed
                        // by this anchor. Use a successful placement now; let
                        // the full window decide negative placement results.
                        let receipt = if result == HistoryReadingPlacementResult::Pending || (self.context_preview
                            && matches!(result, HistoryReadingPlacementResult::Unattainable | HistoryReadingPlacementResult::Extend(..)))
                        {
                            ReadingPlacement::Pending(target)
                        } else {
                            ReadingPlacement::Prepared(target, result)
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
                            state.enter_follow();
                            old_offset.y
                        }
                        HistoryPlacement::FollowBottom => old_offset.y,
                        HistoryPlacement::Restore(_) => old_offset.y,
                        HistoryPlacement::Jump { entry_id } => {
                            if let Some(index) = self.unique_sdk_user(&entry_id).filter(|&i| layouts.is_exact(i)) {
                                let y = Self::placement_y(layouts.bounds(index, window), self.reading_reference(viewport), old_offset, max, px(0.), window);
                                let visible_target = window.with_element_offset(gpui::point(px(0.), y - old_offset.y), |window|
                                    history_row_relative_y(layouts.bounds(index, window), viewport, reading_clip).is_some());
                                if visible_target { y } else { old_offset.y }
                            } else { old_offset.y }
                        }
                        HistoryPlacement::Preserve { entry_id, relative_y } => {
                            if !entry_id.is_empty() && f32::from(relative_y).is_finite()
                                && let Some(index) = self.merge_index.unique_sdk(&entry_id)
                                && layouts.is_exact(index)
                            {
                                Self::placement_y(layouts.bounds(index, window), self.reading_reference(viewport), old_offset, max, relative_y, window)
                            } else { old_offset.y }
                        }
                    };
                } else if !state.following && !restoring && self.ready && let Some(merge) = merge
                    && merge.gesture == state.gesture
                {
                    if let Some(y) = self.merge_offset(&merge, layouts, viewport, reading_clip, old_offset, max, window) {
                        offset.y = y;
                    }
                }
            }
            if visible && state.following {
                // The parent publishes growth on its next layout. Shrinkage
                // can tighten its range now; never aim at a retired extent.
                offset.y = if settled { -max } else { follow_offset(max, bounds.size.height, occupied) };
            }
        }
        if offset != handle.offset() {
            self.scroll.smooth.cancel();
            handle.set_offset(offset);
        }
        let gesture = state.gesture;
        let following = state.following;
        drop(state);
        let max_y = handle.max_offset().y;

        let preload = window.with_element_offset(offset - old_offset, |window| {
            let mut preload = None;
            let rows_at = layouts.at(window);
            if visible && settled {
                // Paint reads the same-frame Composer for both consumers.
                // Live rows can establish a drawer turn before the SDK rail is ready.
                let rail_clip = history_reading_clip(viewport, clip, self.top_inset, px(0.));
                self.viewport.borrow_mut().rail_layout = Some(HistoryRailLayout {
                    pose: rows_at.pose(), clip: rail_clip, viewport, offset, max_y, gesture,
                    rail_valid: self.ready, turn: HistoryTurnSample::Pending,
                });
            }
            // The reading receipt keeps its own clip and reference.
            if visible && settled && reading_visible {
                let MeasuredRows { top, bottom, anchor, any_visible, merge_rows } =
                    self.measure_rows(rows_at, viewport, reading_clip, self.ready && !following);
                let mut state = self.viewport.borrow_mut();
                if self.can_preload(&state) {
                    // The clip can begin in a gutter. Use a measured row
                    // that will actually prepaint, not index_at(clip.top()).
                    let anchor = merge_rows.iter().copied().find(|(key, _)| self.merge_index.unique(*key)
                        .is_some_and(|i| elements.binary_search_by_key(&i, |(i, _)| *i).is_ok()));
                    preload = Some((HistoryPreload { heights: Vec::new(), merge: None, generation: self.generation,
                        gesture, selection: state.selection, following, viewport, clip: reading_clip, offset, max_y, window_size: window.viewport_size(),
                        clearance, top_inset: self.top_inset, copy_code: self.code_copy_available() },
                        anchor, clip.top() - rows_at.project_top(px(0.)), rows_at.visible_range(clip), layouts.width));
                }
                state.measured = Some(HistoryGeometry {
                    ready: self.ready,
                    viewport, offset, top, bottom, max_y, merge_rows,
                    reading: (self.ready && any_visible).then_some(HistoryReadingMeasurement {
                        anchor, at_bottom: history_edge_at(offset.y, max_y, HistoryEdge::Bottom),
                        following, clip: reading_clip, gesture,
                    }),
                });
                let had_edge = state.edge_input.is_some();
                state.measure_edge_input(handle);
                if !had_edge && state.edge_input.is_some() { window.refresh(); }
            }
            let mut images = HashMap::new();
            let rows_at = layouts.at(window);
            elements.retain_mut(|(i, row)| {
                let bounds = rows_at.bounds(*i);
                if !paint_visible || history_row_relative_y(bounds, viewport, clip).is_none() { return false; }
                if let Some(strip) = &self.rows[*i].user_images {
                    for image in strip.images() { images.insert(image.id, image.clone()); }
                }
                row.prepaint_at(bounds.origin, window, cx);
                true
            });
            for (id, image) in self.image_atlas.replace(images) {
                if !self.image_atlas.borrow().contains_key(&id) { let _ = window.drop_image(image); }
            }
            preload
        });
        let deferred = measurements.preload.take();
        if let Some((mut preload, anchor, top, visible, width)) = preload {
            let first = visible.start;
            let above = preload.following || anchor.is_some();
            for i in measurements.preload_candidates(top, viewport.size.height, visible, above) {
                // An existing disclosure can change height on the host clock.
                // Leave those rows to normal layout, including on re-exposure.
                if self.rows[i].turn_files.as_ref().is_some_and(|card|
                    self.turn_cards.borrow().contains_key(&card.changes.user_key)) { continue; }
                let height = deferred.as_ref().and_then(|batch|
                    batch.heights.iter().find_map(|&(j, height)| (j == i).then_some(height)))
                    .unwrap_or_else(|| self.measure_row(i, width, window, cx));
                preload.heights.push((i, height));
            }
            if let Some(row) = anchor && preload.heights.iter().any(|&(i, _)| i < first) {
                preload.merge = Some(MergePlacement { gesture, rows: vec![row] });
            }
            if !preload.heights.is_empty() { measurements.preload = Some(preload); }
        }
        elements.into_iter().map(|(_, element)| element).collect()
    }

    fn measure_row(&self, i: usize, width: Pixels, window: &mut Window, cx: &mut App) -> Pixels {
        use gpui::{AvailableSpace, size};
        let mut element = self.render_row(i, true, window, cx);
        element.layout_as_root(size(AvailableSpace::Definite(width), AvailableSpace::MinContent), window, cx).height.max(px(0.))
    }

    fn layout_row_window(&self, start: usize, reading_top: Pixels, height: Pixels, clearance: Pixels, width: Pixels,
        measurements: &mut HistoryMeasurements, window: &mut Window, cx: &mut App,
    ) -> Vec<(usize, AnyElement)> {
        use gpui::{AvailableSpace, size};
        let mut elements = Vec::new();
        let mut layout = |i, measurements: &mut HistoryMeasurements| {
            let mut element = self.render_row(i, false, window, cx);
            let measured = element.layout_as_root(size(AvailableSpace::Definite(width), AvailableSpace::MinContent), window, cx);
            let height = measured.height.max(px(0.));
            measurements.set_measured(i, height);
            elements.push((i, element));
            height + px(18.)
        };
        // Pixel coverage, including offsets deep within a long row.
        let start_y = measurements.tops().get(start).copied().unwrap_or(px(18.));
        let mut y = start_y;
        let mut i = start;
        let bottom = reading_top + height;
        while i < self.rows.len() && y < bottom {
            y += layout(i, measurements);
            i += 1;
        }
        // A target near the tail is clamped by the physical scroll range.
        // Fill upward, with 14px of last-row padding plus composer clearance.
        if i == self.rows.len() {
            let mut leading = start;
            let mut covered = y - start_y + clearance - px(4.);
            while leading > 0 && covered < height {
                leading -= 1;
                covered += layout(leading, measurements);
            }
            elements.sort_unstable_by_key(|(i, _)| *i);
        }
        elements
    }

    /// Keep the physical ScrollHandle, trial/snapping and relay geometry as one
    /// owner. A nested ListState introduces a second scroll domain; deferred
    /// root layout instead reuses the existing physical extent and host clock.
    fn layout_visible<'a>(&self, bounds: Bounds<Pixels>, snapped_offset: gpui::Point<Pixels>, viewport: Bounds<Pixels>, clip: Bounds<Pixels>,
        reading_clip: Bounds<Pixels>, clearance: Pixels, measurements: &'a mut HistoryMeasurements, can_measure: bool,
        window: &mut Window, cx: &mut App,
    ) -> (HistoryLayouts<'a>, Vec<(usize, AnyElement)>, bool, Pixels) {
        let width = (bounds.size.width - px(12.)).max(px(0.));
        let delta = window.pixel_snap_point(window.element_offset()) - snapped_offset;
        let origin = self.row_origin(bounds.origin);
        let current_top = clip.top() - (origin.y + delta.y);
        let mut paint_top = current_top;
        let reference = self.reading_reference(viewport);
        // Keep reflow and save anchors near the reading edge even as rows
        // above it continue to participate in the visible paint window.
        let read_shift = (reference - clip.top()).max(px(0.));
        let previous_start = measurements.index_at(current_top + read_shift);
        let previous_measured = measurements.exact.get(previous_start) == Some(&true);
        if measurements.width != width || measurements.scale != window.scale_factor()
            || measurements.forced != self.forced || measurements.oneiron != self.oneiron {
            measurements.width = width;
            measurements.scale = window.scale_factor();
            measurements.forced = self.forced;
            measurements.oneiron = self.oneiron;
            measurements.invalidate_exact();
        }
        let before = measurements.extent();
        let state = self.viewport.borrow();
        let placement = state.placement.as_ref().or_else(|| state.reading_placement.as_ref().and_then(|(_, placement)| {
            if let ReadingPlacement::Pending(target) = placement { Some(target) } else { None }
        }));
        let merge = state.merge_placement.as_ref().filter(|merge| !state.following && merge.gesture == state.gesture);
        let merge_anchor = merge.and_then(|merge| merge.rows.iter().find_map(|(key, y)| self.merge_index.unique(*key).map(|i| (i, *y))));
        let first = self.ready && !self.scroll.showed_rows.get() && state.gesture.generation == 0;
        let seek = state.generation == self.generation && !self.blocked && self.has_latest_tail()
            && matches!(state.current_bottom_input(), Some(BottomInput::Seek));
        let tail = (self.has_latest_tail() && state.following) || seek || first
            || matches!(placement, Some(HistoryPlacement::Bottom | HistoryPlacement::FollowBottom))
            || matches!(placement, Some(HistoryPlacement::Restore(restore)) if restore.anchor.is_none());
        let target = match placement {
            Some(HistoryPlacement::Jump { entry_id }) | Some(HistoryPlacement::Preserve { entry_id, .. }) =>
                self.merge_index.unique_sdk(entry_id),
            Some(HistoryPlacement::Restore(restore)) => restore.anchor.as_ref().and_then(|anchor|
                self.unique_sdk_user(&anchor.user).or_else(|| anchor.relay.as_ref()
                    .and_then(|relay| self.merge_index.unique_sdk(&relay.entry)))),
            _ => None,
        }.or_else(|| merge_anchor.map(|(i, _)| i));
        let occupied = self.occupied_height(before, clearance);
        let tail_top = (occupied - viewport.size.height).max(px(0.)) - self.leading();
        let admitted = (bounds.size.height - occupied).abs() <= px(0.5);
        if let Some(i) = target.filter(|_| !seek) {
            let relative = match placement {
                Some(HistoryPlacement::Preserve { relative_y, .. }) => *relative_y,
                Some(HistoryPlacement::Restore(restore)) => restore.anchor.as_ref().map_or(px(0.), |a|
                    if self.unique_sdk_user(&a.user).is_some() { a.relative_y }
                    else { a.relay.as_ref().map_or(a.relative_y, |relay| relay.relative_y) }),
                _ => merge_anchor.map_or(px(0.), |(_, y)| y),
            };
            let reference = match placement {
                Some(HistoryPlacement::Restore(restore)) if restore.anchor.as_ref().is_some_and(|anchor| anchor.legacy) =>
                    reading_clip.top() - viewport.top() + px((0.38 * f32::from(reading_clip.size.height)).min(260.)),
                _ => reference - viewport.top(),
            };
            paint_top = measurements.tops()[i] - relative - reference;
        } else if matches!(placement, Some(HistoryPlacement::Top)) {
            paint_top = -self.leading();
        } else if tail && !seek {
            paint_top = tail_top;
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
        let compensate = state.generation == self.generation && !self.blocked
            && placement.is_none() && merge.is_none() && !tail && self.scroll.showed_rows.get();
        drop(state);
        let mut seek_waiting = seek;
        if seek && can_measure {
            // Spend at most one inert layout on the target window. Filling its
            // first gap lets earlier rows make progress during recurring tail deltas.
            let span = measurements.index_at(tail_top)..=self.rows.len() - 1;
            if let Some(i) = measurements.next_gap(span.clone()) {
                measurements.set_measured(i, self.measure_row(i, width, window, cx));
            }
            // A same-height delta can finish the window on this frame. Any
            // new extent must wait for the parent, drawing at the physical offset.
            if admitted && measurements.next_gap(span).is_none() && measurements.extent() == before {
                seek_waiting = false;
                paint_top = tail_top;
            }
        }
        // Start at pixel coverage, including deep offsets within a turn. A
        // distant user anchor gets one necessary gap measurement per frame;
        // its entire turn never becomes a hidden root-layout fallback.
        let start = measurements.index_at(paint_top);
        let read_start = measurements.index_at(paint_top + read_shift);
        let anchor_start = restore_user.or(restore_relay)
            .or_else(|| (!tail).then(|| self.merge_index.users_before(read_start + 1).last().copied()).flatten());
        let necessary = anchor_start.map(|anchor|
            anchor.min(read_start).min(restore_relay.unwrap_or(read_start))..=anchor.max(read_start).max(restore_relay.unwrap_or(read_start)));
        let stable_start = measurements.exact.get(read_start) == Some(&true)
            || (read_start == previous_start && previous_measured);
        let compensate = compensate && stable_start;
        // Keep the old top while measuring; the cache can be rebuilt in place.
        let old_top = measurements.tops().get(read_start).copied();
        let mut elements = Vec::new();
        if can_measure {
            elements = self.layout_row_window(start, paint_top, viewport.size.height, clearance, width, measurements, window, cx);
            if seek && !seek_waiting && measurements.extent() != before {
                // Even an exact tail can change on layout (e.g. a disclosure).
                // Keep this frame at the physical offset and let the parent admit it.
                seek_waiting = true;
                let start = measurements.index_at(current_top);
                elements = self.layout_row_window(start, current_top, viewport.size.height, clearance, width, measurements, window, cx);
            }
            // Anchor save can also use one necessary, inert layout.
            if let Some(i) = necessary.clone().and_then(|span| measurements.next_gap(span)) {
                measurements.set_measured(i, self.measure_row(i, width, window, cx));
            }
        }
        let necessary_pending = necessary.is_some_and(|necessary| measurements.next_gap(necessary).is_some());
        let after = measurements.extent();
        let tops = &measurements.tops;
        if compensate && let (Some(old), Some(&new), Some(row)) = (old_top, tops.get(read_start), self.rows.get(read_start))
            && old != new && let Some(key) = row.merge_key()
            && self.merge_index.unique(key) == Some(read_start)
        {
            let mut state = self.viewport.borrow_mut();
            state.merge_placement = Some(MergePlacement { gesture: state.gesture,
                rows: vec![(key, (origin.y + old) + delta.y - reference)] });
        }
        let layouts = HistoryLayouts { measurements, origin, width, snapped_offset };
        let settled = !seek_waiting && after == before && admitted;
        // Optional work never drives the frame clock or participates in settled.
        if (!settled || necessary_pending) && can_measure { window.refresh(); }
        (layouts, elements, settled, self.occupied_height(after, clearance))
    }

    fn measure_rows(&self, rows_at: HistoryRowsAt<'_>, viewport: Bounds<Pixels>, clip: Bounds<Pixels>,
        collect_merge_rows: bool,
    ) -> MeasuredRows {
        let (mut top, mut bottom) = (None, None);
        let mut any_visible = false;
        let mut merge_rows = Vec::new();
        let reference = self.reading_reference(viewport);
        for (i, y) in rows_at.visible_exact(reference, clip) {
            let entry = &self.rows[i];
            any_visible = true;
            if let Some(id) = entry.sdk_id.as_deref().filter(|id| !id.is_empty()) {
                top.get_or_insert((id, y));
                bottom = Some((id, y));
            }
            if collect_merge_rows && f32::from(y).is_finite()
                && let Some(key) = entry.merge_key() && self.merge_index.unique(key).is_some()
            {
                merge_rows.push((key, y));
            }
        }
        let anchor = any_visible.then(|| self.reading_anchor(rows_at, reference)).flatten();
        let owned = |(id, y): (&str, Pixels)| (id.to_owned(), y);
        MeasuredRows { top: top.map(owned), bottom: bottom.map(owned), anchor: anchor.map(owned), any_visible, merge_rows }
    }

    fn reading_turn(&self, rows: HistoryRowsAt<'_>, mut clip: Bounds<Pixels>, composer_top: Option<Pixels>) -> HistoryTurnSample {
        use HistoryTurnSample::*;
        let empty = Measured { sdk_id: None, user_key: None };
        let Some(top) = composer_top.filter(|y| f32::from(*y).is_finite()) else { return Pending; };
        // Take the real strip above the Composer; a row starting exactly at
        // the upper edge is covered, while a fragment strictly above counts.
        let reference = top.min(clip.bottom());
        clip.size.height = (reference - clip.top()).max(px(0.));
        if clip.size.height <= px(0.) { return Retired; }
        let span = rows.visible_range_between(clip.top(), reference);
        if span.is_empty() { return empty; }
        let witness = span.clone().rev().find(|&i| rows.measurements.exact[i]
            && history_row_relative_y(rows.bounds(i), clip, clip).is_some());
        let end = span.end;
        let Some(witness) = witness else {
            return if rows.measurements.next_gap(span.start..=end - 1).is_some() { Pending } else { empty };
        };
        if rows.measurements.next_gap(witness..=end - 1).is_some() { return Pending; }
        // Any earlier row is above this measured visible witness by row order.
        // This also handles a long reply whose opening user is offscreen at tail.
        let Some((&i, older)) = self.merge_index.users_before(end).split_last() else { return empty; };
        if older.last().is_some_and(|&j| rows.top(j) == rows.top(i)) { return empty; }
        let sdk_id = self.rows[i].sdk_id.as_ref().filter(|id| self.unique_sdk_user(id) == Some(i)).cloned();
        let user_key = self.rows[i].render_key.filter(|&key| self.merge_index.unique_render_user(&self.rows, key) == Some(i));
        Measured { sdk_id, user_key }
    }

    fn reading_anchor<'a>(&'a self, rows_at: HistoryRowsAt<'_>, reference: Pixels) -> Option<(&'a str, Pixels)> {
        let end = rows_at.end_at(reference);
        // Include clipped, estimated and unpersisted users. A newer user
        // shadows the old SDK row even if the new one cannot save a receipt.
        let (&i, older) = self.merge_index.users_before(end).split_last()?;
        let y = rows_at.top(i) - reference;
        if older.last().is_some_and(|&j| rows_at.top(j) - reference == y) { return None; }
        let id = self.rows[i].sdk_id.as_deref()?;
        if self.unique_sdk_user(id) != Some(i) || rows_at.measurements.next_gap(i..=end - 1).is_some() { return None; }
        Some((id, y))
    }

    fn unique_sdk_user(&self, entry_id: &str) -> Option<usize> {
        self.merge_index.unique_sdk_user(&self.rows, entry_id)
    }

    fn merge_offset(&self, merge: &MergePlacement, layouts: &HistoryLayouts<'_>, viewport: Bounds<Pixels>,
        clip: Bounds<Pixels>, old: gpui::Point<Pixels>, max: Pixels, window: &mut Window,
    ) -> Option<Pixels> {
        // The first retained visible row with a reachable measured top wins.
        let epsilon = px(0.5 / window.scale_factor());
        let reference = self.reading_reference(viewport);
        let exposed_y = |row: Bounds<Pixels>| history_row_intersects(row, clip).then(|| row.top() - reference);
        merge.rows.iter().find_map(|&(key, relative_y)| {
            let index = self.merge_index.unique(key).filter(|&i| layouts.is_exact(i))?;
            let layout = layouts.bounds(index, window);
            if exposed_y(layout) == Some(relative_y) { return Some(old.y); }
            let y = Self::placement_y(layout, reference, old, max, relative_y, window);
            let actual = window.with_element_offset(gpui::point(px(0.), y - old.y), |window| exposed_y(layouts.bounds(index, window)));
            actual.filter(|&actual| (actual - relative_y).abs() <= epsilon).map(|_| y)
        })
    }

    fn placement_y(layout: Bounds<Pixels>, reference: Pixels, old: gpui::Point<Pixels>, max: Pixels,
        relative_y: Pixels, window: &mut Window,
    ) -> Pixels {
        // Strip GPUI's snapped total offset before solving for raw scroll y.
        let total = window.element_offset().y;
        let top = layout.top() - window.pixel_snap(total) + (total - old.y);
        (reference + relative_y - top).clamp(-max, px(0.))
    }

    fn resolve_reading_placement(&self, placement: &HistoryPlacement, layouts: &HistoryLayouts<'_>,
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
            self.reading_reference(viewport)
        };
        if reference < clip.top() || reference >= clip.bottom() { return (None, Pending); }
        let rows_at = layouts.at(window);
        if !layouts.measurements.has_height { return (None, Pending); }
        let unique = |id: &str| self.merge_index.unique_sdk(id);
        let user = self.unique_sdk_user(&anchor.user);
        if user.is_none() && unique(&anchor.user).is_some() { return fail; }
        let (i, relative_y) = if let Some(relay) = &anchor.relay {
            let Some(i) = unique(&relay.entry) else { return fail; };
            if !layouts.is_exact(i) { return (None, Pending); }
            if relay.viewport != viewport || relay.clip != clip || relay.scale != scale
                || (relay.height - rows_at.bounds(i).size.height).abs() > epsilon { return fail; }
            if let Some(u) = user {
                if !layouts.exact_span(u.min(i), u.max(i)) { return (None, Pending); }
                if (rows_at.top(u) - rows_at.top(i) + relay.relative_y - anchor.relative_y).abs() > epsilon {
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
        if !layouts.is_exact(i) || rows_at.bounds(i).size.height <= px(0.) { return (None, Pending); }
        let target = rows_at.top(i) - relative_y;
        let end = rows_at.end_at(target).max(i + 1);
        if !layouts.exact_span(i, end - 1) { return (None, Pending); }
        let total = window.element_offset().y;
        let top = rows_at.top(i) - window.pixel_snap(total) + (total - old.y);
        let desired = reference + relative_y - top;
        if !f32::from(desired).is_finite() { return fail; }
        // Test the turn at the intended reference, even when it extends beyond
        // this window. A later user (including an unpersisted user) ends it.
        if self.merge_index.next_turn_break(user.map_or(0, |u| u + 1))
            .is_some_and(|j| rows_at.top(j) <= target) { return fail; }
        if desired < -max - epsilon || desired > epsilon {
            let edge = if desired < -max { HistoryEdge::Bottom } else { HistoryEdge::Top };
            // Reverse extension keeps the original user in the overlap;
            // forward extension may hand off any contiguous measured row.
            let range = match edge {
                HistoryEdge::Top => i..i + usize::from(user == Some(i)),
                HistoryEdge::Bottom => i..layouts.measurements.next_gap(i..=self.rows.len() - 1).unwrap_or(self.rows.len()),
            };
            let candidates = range.filter_map(|j| {
                let entry = self.rows[j].sdk_id.as_ref()?;
                let height = rows_at.bounds(j).size.height;
                if unique(entry) != Some(j) || height <= px(0.) { return None; }
                Some(ReadingRelay { entry: entry.clone(), relative_y: rows_at.top(j) - target,
                    height, viewport, clip, scale })
            }).collect();
            return (None, Extend(edge, candidates));
        }
        let y = desired.clamp(-max, px(0.));
        let valid = window.with_element_offset(gpui::point(px(0.), y - old.y), |window| {
            let actual = layouts.bounds(i, window).top() - reference;
            (actual - relative_y).abs() <= epsilon
                && layouts.at(window).visible_exact(reference, clip).next().is_some()
        });
        if valid { (Some(y), Applied) } else { fail }
    }

    fn reading_placement_offset(&self, placement: &HistoryPlacement, layouts: &HistoryLayouts<'_>,
        viewport: Bounds<Pixels>, clip: Bounds<Pixels>, old: gpui::Point<Pixels>, max: Pixels,
        window: &mut Window,
    ) -> Option<Pixels> {
        let epsilon = px(0.5 / window.scale_factor());
        let (y, expected) = match placement {
            HistoryPlacement::Bottom => (-max, None),
            HistoryPlacement::Preserve { entry_id, relative_y } => {
                if !f32::from(*relative_y).is_finite() || *relative_y > px(0.) { return None; }
                let index = self.unique_sdk_user(entry_id)?;
                if !layouts.is_exact(index) { return None; }
                let layout = layouts.bounds(index, window);
                let y = Self::placement_y(layout, self.reading_reference(viewport), old, max, *relative_y, window);
                (y, Some((entry_id, *relative_y)))
            }
            HistoryPlacement::Top | HistoryPlacement::FollowBottom | HistoryPlacement::Jump { .. } | HistoryPlacement::Restore(_) => return None,
        };
        // Trial the in-range candidate under GPUI's actual snapping before
        // changing the handle or prepainting any rows. A clamp alone proves nothing.
        let MeasuredRows { anchor, any_visible, .. } = window.with_element_offset(gpui::point(px(0.), y - old.y), |window| {
            self.measure_rows(layouts.at(window), viewport, clip, false)
        });
        if !any_visible { return None; }
        if let Some((entry_id, requested)) = expected {
            let (actual_id, actual_y) = anchor?;
            if &actual_id != entry_id || (actual_y - requested).abs() > epsilon { return None; }
        }
        Some(y)
    }
}

fn history_reading_clip(viewport: Bounds<Pixels>, mut clip: Bounds<Pixels>, top_inset: Pixels, clearance: Pixels) -> Bounds<Pixels> {
    if top_inset > px(0.) || clearance > px(0.) {
        let bottom = clip.bottom().min(viewport.bottom() - clearance);
        clip.origin.y = clip.top().max(viewport.top() + top_inset);
        clip.size.height = (bottom - clip.top()).max(px(0.));
    }
    clip
}

fn history_row_intersects(row: Bounds<Pixels>, clip: Bounds<Pixels>) -> bool {
    let visible = row.intersect(&clip);
    visible.size.width > px(0.) && visible.size.height > px(0.)
}

fn history_row_relative_y(row: Bounds<Pixels>, viewport: Bounds<Pixels>, clip: Bounds<Pixels>) -> Option<Pixels> {
    history_row_intersects(row, clip).then(|| row.top() - viewport.top())
}

// Metadata is a sibling of the message content, outside its glass and text interaction.
fn backend_row_metadata(body: AnyElement, row: &BackendRow, forced: bool, oneiron: bool) -> AnyElement {
    if row.message_time.is_none() && row.turn_time.is_none() { return body; }
    let label = |text: &String| {
        let line = div().w_full().flex().text_size(px(12.)).line_height(px(17.)).text_color(ink(forced, MUTED));
        let inset = px(if oneiron { 24. } else if forced { 50. } else { 18. });
        let line = if row.user { line.justify_end().pr(inset) } else { line.pl(inset) };
        line.child(SharedString::from(text.clone()))
    };
    let mut block = div().w_full().flex().flex_col().gap(px(3.)).child(body);
    if let Some(time) = &row.message_time { block = block.child(label(time)); }
    if let Some(time) = &row.turn_time { block = block.child(label(time)); }
    block.into_any_element()
}

fn transcript_user(row: &BackendRow, text: SharedString, index: usize, selection: Option<&TranscriptSelection>, frame: &ChatGlassFrame, forced: bool, oneiron: bool) -> Div {
    let text_body = || {
        let text = text.clone();
        if let Some(owner) = selection {
            let leaf = SelectionLeaf::new(owner.clone(), "transcript-user".into(), (index as u64) << 32, forced);
            SelectableLabel::new(text.clone(), gpui::StyledText::new(text), leaf).into_any_element()
        } else { text.into_any_element() }
    };
    let (Some(key), Some(_), Some(images)) = (row.render_key, row.sdk_id.as_ref(), row.user_images.as_ref()) else {
        return message_body(index, MessageBodyRole::User, text_body(), frame, forced, oneiron);
    };
    let body = div().flex().flex_col().min_w(px(0.)).gap(px(7.))
        .when(!row.text.is_empty(), |d| d.child(text_body()))
        .child(history_image_strip::render(key, images, ink(forced, FOREGROUND), forced));
    message_body(index, MessageBodyRole::User, body, frame, forced, oneiron)
}

fn diagnostic_transcript_heading(forced: bool) -> Div {
    div().flex().flex_col().gap(px(8.)).pb(px(8.))
        .text_size(px(24.)).line_height(px(34.)).text_color(ink(forced, 0xf2e8dc))
        .child("诊断预览 · 本地示例")
        .child(div().text_size(px(15.)).line_height(px(25.)).text_color(ink(forced, MUTED))
            .child("查看真实 Pi 会话，请使用 ./dev.sh 启动业务工作区。"))
}

fn bubble_corner(width: f32, height: f32) -> f32 {
    BUBBLE_RADIUS.min(width.min(height) * 0.5)
}

fn message(index: usize, user: bool, text: impl Into<SharedString>, frame: &ChatGlassFrame, forced: bool, oneiron: bool) -> Div {
    let role = if user { MessageBodyRole::User } else { MessageBodyRole::Assistant };
    message_body(index, role, text.into(), frame, forced, oneiron)
}

#[derive(Clone, Copy)]
enum MessageBodyRole { User, Assistant, ContextSummary }

fn message_body(index: usize, role: MessageBodyRole, body: impl IntoElement, frame: &ChatGlassFrame, forced: bool, oneiron: bool) -> Div {
    let user = matches!(role, MessageBodyRole::User);
    let summary = matches!(role, MessageBodyRole::ContextSummary);
    let (id, label) = match role {
        MessageBodyRole::User => ("chat-user-message", "用户"),
        MessageBodyRole::Assistant => ("chat-assistant-message", "助手"),
        MessageBodyRole::ContextSummary => ("chat-context-summary", "上下文摘要"),
    };
    let avatar = (forced && !oneiron && !summary).then(|| div().size(px(40.)).flex_none().rounded_full().border_1()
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
        .text_size(px(if oneiron { 20. } else { 19. })).line_height(px(if oneiron { 34. } else { 31. }))
        .text_color(ink(forced, if oneiron { 0xf2e8dc } else { FOREGROUND }))
        .when(oneiron || summary, |d| d.flex().flex_col())
        .when(forced, |d| d.bg(rgb(0x000000)).border_1().border_color(rgb(0xffffff)))
        .child(frame.surface(bubble_corner))
        .when(summary, |d| d.child(div().text_sm().text_color(ink(forced, MUTED)).child(label)))
        .child(body);
    let row = div().w_full().min_w_0().flex().items_start().gap(px(10.)).overflow_x_hidden();
    if user { row.justify_end().child(bubble).children(avatar) }
    else { row.justify_start().children(avatar).child(bubble) }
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
    fn empty_transcript_keeps_results_and_omits_routine_load_copy() {
        let mut backend = BackendChat::default();
        assert!(backend.notice().is_none());
        backend.history = BackendHistory::Loading;
        assert!(backend.notice().is_none());
        backend.history = BackendHistory::Ready;
        assert_eq!(backend.notice().unwrap().0, SharedString::from("暂无可显示的消息"));
        backend.history = BackendHistory::Error("读取中断".into());
        assert_eq!(backend.notice().unwrap().0, SharedString::from("读取对话失败：读取中断"));
    }

    #[test]
    fn floating_history_clearance_only_removes_covered_rows_from_reading() {
        use gpui::{point, size};
        let viewport = Bounds::new(point(px(60.), px(20.)), size(px(260.), px(300.)));
        let paint_clip = Bounds::new(point(px(60.), px(40.)), size(px(260.), px(260.)));
        let reading_clip = history_reading_clip(viewport, paint_clip, px(91.), px(80.));
        assert_eq!(reading_clip.top(), px(111.));
        assert_eq!(reading_clip.bottom(), px(240.));
        assert_eq!(history_reading_clip(viewport, paint_clip, px(0.), px(0.)), paint_clip);
        assert_eq!(history_reading_clip(viewport, paint_clip, px(91.), px(300.)).size.height, px(0.));

        let exposed = Bounds::new(point(px(60.), px(120.)), size(px(200.), px(40.)));
        let under_header = Bounds::new(point(px(60.), px(50.)), size(px(200.), px(40.)));
        let under_composer = Bounds::new(point(px(60.), px(250.)), size(px(200.), px(40.)));
        assert_eq!(history_row_relative_y(exposed, viewport, reading_clip), Some(px(100.)));
        for covered in [under_header, under_composer] {
            assert_eq!(history_row_relative_y(covered, viewport, reading_clip), None);
            assert!(history_row_relative_y(covered, viewport, paint_clip).is_some());
        }
    }

    #[test]
    fn history_spacers_keep_unique_hints_without_certifying_changed_rows() {
        let rows: TranscriptRows = (1..=3).map(|key| BackendRow {
            render_key: Some(key), ..content_row("body", true)
        }).collect::<Vec<_>>().into();
        let mut cache = HistoryMeasurements::default();
        assert_eq!(cache.extent(), px(32.));
        assert!(cache.sync(&rows, &MergeRowIndex::new(&rows)));
        assert_eq!(cache.heights, vec![px(96.); 3]);
        assert_eq!(cache.next_gap(1..=2), Some(1));
        for (i, height) in [31.25, 418.5, 79.125].into_iter().enumerate() {
            cache.set_measured(i, px(height));
        }
        assert_eq!(cache.tops(), &[px(18.), px(67.25), px(503.75)]);
        assert_eq!(cache.extent(), px(596.875));
        assert_eq!(cache.index_at(px(400.)), 1);
        assert!(!cache.sync(&rows, &MergeRowIndex::new(&rows)));
        cache.invalidate_exact();
        for (i, height) in [31.25, 418.5, 79.125].into_iter().enumerate() {
            cache.set_measured(i, px(height));
        }
        assert!(cache.exact[1]);
        assert_eq!(cache.cached_extent, Some(px(596.875)));
        let changed: TranscriptRows = vec![rows[2].clone(), rows[0].clone(), BackendRow {
            text: "height changed".into(), ..rows[1].clone()
        }].into();
        cache.sync(&changed, &MergeRowIndex::new(&changed));
        assert_eq!(cache.heights, vec![px(79.125), px(31.25), px(418.5)]);
        assert_eq!(cache.exact, vec![true, true, false]);
        assert_eq!(cache.tops(), &[px(18.), px(115.125), px(164.375)]);
        assert_eq!(cache.extent(), px(596.875));
        let duplicate: TranscriptRows = vec![rows[0].clone(), rows[0].clone()].into();
        cache.sync(&duplicate, &MergeRowIndex::new(&duplicate));
        assert_eq!(cache.exact, vec![false, false]);
    }

    #[test]
    fn history_anchor_gap_work_is_bounded_and_dormant_outside_the_necessary_span() {
        let mut cache = HistoryMeasurements::default();
        cache.heights = vec![px(96.); 10_002];
        cache.exact = vec![false; 10_002];
        cache.invalidate_exact();
        let old_top = cache.tops()[9_999];
        assert_eq!(cache.index_at(old_top + px(114.)), 10_000);
        // A deep turn starts at its pixel-visible row, with one extra gap per
        // frame. Equal measured heights still retire work and eventually stop.
        assert_eq!(cache.next_gap(9_998..=10_000), Some(9_998));
        cache.set_measured(9_998, px(96.));
        assert_eq!(cache.next_gap(9_998..=10_000), Some(9_999));
        cache.set_measured(9_999, px(80_000.));
        assert_eq!(cache.index_at(old_top + px(70_000.)), 9_999);
        cache.set_measured(10_000, px(96.));
        assert_eq!(cache.next_gap(9_998..=10_000), None);
        assert!(!cache.exact[0]);
        // Width/DPI invalidation renews precisely the necessary interval.
        cache.invalidate_exact();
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
        assert!(request.find("self.adopt_preload(").unwrap() < request.find(".h(self.occupied_height(").unwrap());
        let prepaint = source.split("fn prepaint_rows(&self").nth(1).unwrap().split("fn layout_visible").next().unwrap();
        assert!(prepaint.contains("if visible && settled"));
        assert!(prepaint.contains("history_row_relative_y(bounds, viewport, clip).is_none() { return false; }"));
        assert!(prepaint.contains("row.prepaint_at(bounds.origin, window, cx)"));
        let layout = source.split("fn layout_visible<'a>(&self").nth(1).unwrap().split("fn measure_rows").next().unwrap();
        let row_window = source.split("fn layout_row_window(&self").nth(1).unwrap().split("fn layout_visible").next().unwrap();
        assert!(row_window.contains("while i < self.rows.len() && y < bottom"));
        assert!(layout.contains("self.layout_row_window("));
        assert!(layout.contains("merge_placement = Some(MergePlacement"));
        assert!(layout.contains("let start = measurements.index_at(paint_top)"));
        assert!(!layout.contains("let start = target.unwrap_or_else"));
        assert!(layout.contains("measurements.next_gap(necessary)"));
        assert!(layout.contains("if (!settled || necessary_pending) && can_measure"));
        assert!(layout.contains("start == previous_start && previous_measured"));
        assert!(!layout.contains("preload_candidates("));
        let preload = prepaint.split("for i in measurements.preload_candidates").nth(1).unwrap()
            .split("fn measure_row").next().unwrap();
        assert!(preload.contains("self.measure_row("));
        assert!(preload.contains("measurements.preload = Some(preload)"));
        assert!(!preload.contains("set_measured("));
        assert!(!preload.contains("window.refresh("));
        assert!(!preload.contains("prepaint_at("));
    }

    #[test]
    fn row_content_reuses_exact_snapshot_but_adopts_replacement_and_reordered_slots() {
        const TEXT: &str = "中🌱 immutable user text beyond inline storage";
        let rows: TranscriptRows = vec![content_row(TEXT, true), content_row("other", true)].into();
        let mut content = BackendRowContent::new(rows.clone(), 0);
        let shared = content.user_text.clone();
        assert!(!content.update(&rows, 0));
        assert_eq!(shared.as_ptr(), content.user_text.as_ptr());
        let equal: TranscriptRows = rows.to_vec().into();
        assert!(content.update(&equal, 0));
        assert_eq!(shared.as_ptr(), content.user_text.as_ptr());
        assert!(content.update(&equal, 1));
        assert_eq!(content.user_text.as_ref(), "other");
        let replaced: TranscriptRows = vec![content_row("", true)].into();
        assert!(content.update(&replaced, 0));
        assert!(content.user_text.is_empty());
        let assistant: TranscriptRows = vec![content_row("**reply**", false)].into();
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
        let rows: TranscriptRows = vec![content_row(&text, true)].into();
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

        let assistant: TranscriptRows = vec![content_row(&text, false)].into();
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
            route: "a".to_owned(), control: SessionControl::Model, mode: None, yolo: None, revision: 7,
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
        assert_eq!(chat.status_space(HEADER_HEIGHT, 300.).detail, 126.);

        chat.set_route(false, "tide");
        chat.use_backend();
        assert_eq!(chat.status_space(HEADER_HEIGHT, 300.).detail, 288.);
    }

    #[test]
    fn slash_budget_requires_one_whole_row_beyond_drawer_clearance() {
        let mut chat = ChatView::default();
        chat.set_route(true, "bot");
        let space = chat.status_space(HEADER_HEIGHT, 8.);
        assert!(ChatView::status_action_fits(space, StatusAction::Detail));
        assert!(!ChatView::slash_detail_fits(space));
        for bot in [true, false] {
            chat.set_route(bot, "session");
            let space = |detail| chat.status_space(HEADER_HEIGHT, detail);
            assert!(!ChatView::slash_detail_fits(space(43.75)));
            assert!(ChatView::slash_detail_fits(space(44.)));
        }
    }

    #[test]
    fn slash_keys_require_the_open_pose_and_dismissal_restores_manual_intent() {
        let mut chat = ChatView::default();
        chat.set_route(false, "a");
        chat.set_slash_detail(true);
        chat.view().disclosure.advance(0.060, false);
        let partial = chat.view().disclosure.amount;
        assert!(partial > 0. && partial < 1.);
        assert!(chat.slash_detail_requested());
        assert!(!chat.slash_detail_interactive());
        chat.set_slash_detail(false);
        assert_eq!(chat.view().disclosure.amount, partial); // Reverse from the displayed pose.
        assert!(!chat.view().disclosure.open);
        assert!(!chat.persistent_detail_requested());

        chat.advance_status(0., true, true, None);
        chat.toggle_detail();
        chat.set_slash_detail(true);
        assert!(chat.slash_detail_interactive()); // Reduced motion opens immediately.
        chat.set_slash_detail(false);
        assert!(!chat.slash_detail_interactive());
        assert!(chat.persistent_detail_requested());
        assert_eq!(chat.view().disclosure.amount, 1.);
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
                chat.set_slash_detail(true);
                assert!(!chat.backend_drawer_requested(false));
                assert!(chat.open_command_drawer("a", cx));
                assert!(!chat.slash_detail_requested());
                assert!(!chat.set_slash_detail(false));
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
            max_y: handle.max_offset().y, reading: None, merge_rows: Vec::new(),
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
                top: None, bottom: None,
                merge_rows: vec![(MergeRowKey::Message(1), px(-12.)), (MergeRowKey::Message(2), px(40.))],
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
    fn rail_position_distinguishes_scroll_gaps_from_missing_or_retired_reading() {
        use history_rail::ActiveEntry;
        let mut chat = ChatView::default();
        chat.set_route(false, "a");
        let row = BackendRow { render_key: Some(1), latest_page: true, sdk_id: Some("sdk-a".into()),
            user: true, text: "a".into(), message_time: None, turn_time: None, turn_files: None, user_images: None,
            tool_group: None, reasoning_summary: None };
        chat.set_backend_chat(false, "a", vec![row], BackendHistory::Ready, String::new(), false);
        let scroll = BackendScroll::default();
        let handle = scroll.handle.clone();
        chat.backend_scroll.insert((false, "a".into()), scroll);
        let layout = |gesture, turn| HistoryRailLayout {
            pose: HistoryRowPose { origin: Default::default(), width: px(80.), delta: Default::default() },
            clip: handle.bounds(), viewport: handle.bounds(), offset: handle.offset(), max_y: handle.max_offset().y,
            gesture, rail_valid: true, turn,
        };
        {
            let mut state = chat.history_viewport.borrow_mut();
            state.rail_visible = true;
            state.input_enabled = true;
            state.rail_layout = Some(layout(state.gesture, HistoryTurnSample::Measured { sdk_id: Some("sdk-a".into()), user_key: Some(1) }));
        }
        assert_eq!(chat.history_active_entry("a", true), ActiveEntry::Measured(Some("sdk-a".into())));
        assert!(chat.history_reading_measurement("a").is_none(), "rail geometry creates no reading receipt");
        chat.history_viewport.borrow_mut().rail_layout.as_mut().unwrap().offset.y -= px(0.125);
        assert_eq!(chat.history_active_entry("a", true), ActiveEntry::Pending);
        chat.history_viewport.borrow_mut().rail_layout.as_mut().unwrap().offset = handle.offset();
        {
            let mut state = chat.history_viewport.borrow_mut();
            let scope = state.gesture.scope;
            assert!(state.record_input(scope));
        }
        assert!(chat.history_reading_measurement("a").is_none());
        assert_eq!(chat.history_active_entry("a", true), ActiveEntry::Pending);
        {
            let mut state = chat.history_viewport.borrow_mut();
            state.invalidate();
            state.input_enabled = false; // A visible layout may still need another frame.
        }
        assert_eq!(chat.history_active_entry("a", true), ActiveEntry::Pending);
        {
            let mut state = chat.history_viewport.borrow_mut();
            state.rail_layout = Some(layout(state.gesture, HistoryTurnSample::Pending));
        }
        assert_eq!(chat.history_active_entry("a", true), ActiveEntry::Pending);
        chat.history_viewport.borrow_mut().rail_layout.as_mut().unwrap().turn = HistoryTurnSample::Measured { sdk_id: None, user_key: None };
        assert_eq!(chat.history_active_entry("a", true), ActiveEntry::Measured(None), "a settled blank area clears the lamp");
        chat.history_viewport.borrow_mut().rail_layout.as_mut().unwrap().offset.y -= px(0.125);
        assert_eq!(chat.history_active_entry("a", true), ActiveEntry::Pending, "old empty geometry cannot clear a new scroll sample");
        chat.history_viewport.borrow_mut().rail_visible = false;
        assert_eq!(chat.history_active_entry("a", true), ActiveEntry::Retired);
        assert_eq!(chat.history_active_entry("other", true), ActiveEntry::Retired);
        chat.history_viewport.borrow_mut().retire();
        assert!(!chat.history_viewport.borrow().rail_visible);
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
            merge_rows: Vec::new(),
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
            merge_rows: Vec::new(),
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
            top: None, bottom: None, merge_rows: Vec::new(), reading: None,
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
        assert!(wheel.contains("!preedit && !cx.reduce_motion() && input.smooth.host_wheel(event, window)"));
        let advance = source.split("pub fn advance_status(").nth(1).unwrap().split("pub fn replay_status").next().unwrap();
        assert!(advance.contains("smooth.advance_host("));
        assert!(advance.contains("state.measure_edge_input(handle)"));
        assert!(advance.contains("state.wheel_owns_scroll()"));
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
                                let mut status = chat.render(&frame, forced, false, StatusSpace { header, detail, picker_detail: detail },
                                    true, true, window, cx, |_, _, _| {}, |_, _, _, _| {}, |_, _, _, _| {}, None);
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

    #[cfg(target_os = "linux")]
    #[test]
    fn assistant_bubble_fits_markdown_and_wraps_at_the_measured_pane() {
        use gpui::{WindowBounds, WindowOptions, bounds, point, size};

        struct Probe(ChatFrameState, bool);
        impl gpui::Render for Probe {
            fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
                let frame = ChatGlassFrame::new(true);
                let receipts = PaintReceipts::default();
                let pane = |width: f32| {
                    let assistant = |index, source: &str| {
                        let mut markdown = OwnedBlocks::default();
                        markdown.update(source);
                        let body = markdown.render(false, false, false, 0., &receipts, None, None, 0);
                        message_body(index, MessageBodyRole::Assistant, body, &frame, false, self.1)
                    };
                    div().id(("bubble-test-pane", width as usize)).w(px(width)).flex_none().overflow_hidden().child(history_rail::transcript_column(
                        div().w_full().pr(px(12.)).flex().flex_col()
                            .child(assistant(0, "**Done.** The draft is ready."))
                            .child(message(1, true, "Thanks!", &frame, false, self.1))
                            .child(assistant(2, &"The draft is ready for another quick review. ".repeat(4)))
                            .child(assistant(3, &"uninterrupted".repeat(10))),
                    ))
                };
                let panes = div().size_full().flex().items_start().child(pane(820.)).child(pane(270.));
                frame.finish(panes, self.0.clone())
            }
        }

        gpui_platform::headless().run(|cx| {
            gpui_base::init(cx);
            // Keep the window width unchanged: the second pane supplies its own smaller constraint.
            let options = || WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds(
                point(px(0.), px(0.)), size(px(1120.), px(1000.)),
            ))), ..Default::default() };
            for oneiron in [true, false] {
                let snapshot = ChatFrameState::default();
                let _window = cx.open_window(options(), |_, cx| cx.new(|_| Probe(snapshot.clone(), oneiron))).unwrap();
                let snapshot = snapshot.borrow();
                let glass: Vec<_> = snapshot.glass.iter().map(|g| &g.surface).collect();
                let [short, user, prose, token, narrow_short, narrow_user, narrow_prose, narrow_token] = glass.as_slice()
                    else { panic!("expected four measured bubbles per pane"); };
                assert_eq!(short.x, history_rail::GUTTER_WIDTH);
                assert_eq!(narrow_short.x, 820. + history_rail::GUTTER_WIDTH);
                assert!(short.width > user.width && short.width < 400.);
                assert!(narrow_short.width <= short.width);
                assert!(narrow_short.width <= 270. - 12. - history_rail::GUTTER_WIDTH);
                assert_eq!(user.x + user.width, 820. - 12.);
                assert_eq!(narrow_user.x + narrow_user.width, 1090. - 12.);
                for (wide, narrow) in [(prose, narrow_prose), (token, narrow_token)] {
                    assert_eq!(wide.x + wide.width, 820. - 12.);
                    assert_eq!(narrow.x + narrow.width, 1090. - 12.);
                    assert!(narrow.height > wide.height);
                }
            }
            cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
        });
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn context_summary_body_uses_markdown_layout_without_assistant_actions() {
        use gpui::{AppContext, WindowBounds, WindowOptions, bounds, point, size};

        struct Probe(ChatFrameState);
        impl gpui::Render for Probe {
            fn render(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
                let row = |key, text| BackendRow { render_key: Some(key), latest_page: true,
                    sdk_id: Some(format!("summary-{key}")), user: false, text, message_time: None, turn_time: None,
                    turn_files: None, user_images: None, tool_group: None, reasoning_summary: None };
                let mut history = history_scroll_bench::fixture(Rc::new(vec![row(1, String::new()),
                    row(2, "**Context from SDK**\n\n```txt\nfirst line\nsecond line\n```".into())]));
                history.notes = Rc::new(HashMap::from([(1, BackendNote::Compaction), (2, BackendNote::Compaction)]));
                history.links = Some(Rc::new(MarkdownLinkScope { epoch: 1, history_revision: None, branch_leaf: None,
                    selection: crate::backend_chat::Selection { route: "fixture".into(), revision: 1,
                        target: pion_native_dev::conversation_state::ConversationTarget {
                            cwd: "/fixture".into(), session_path: None, session_id: None,
                        } } }));
                assert!(history.code_copy_available());
                let empty = history.render_row(0, false, window, cx);
                let marked = history.render_row(1, false, window, cx);
                {
                    let entities = history.entities.borrow();
                    let view = entities[&2].read(cx);
                    assert!(matches!(view.body_role, MessageBodyRole::ContextSummary));
                    assert!(view.open_link.is_none());
                }
                history.frame.finish(div().size_full().flex().flex_col().child(empty).child(marked), self.0.clone())
            }
        }

        gpui_platform::headless().run(|cx| {
            gpui_base::init(cx);
            let snapshot = ChatFrameState::default();
            let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds(
                point(px(0.), px(0.)), size(px(540.), px(420.)),
            ))), ..Default::default() };
            let _window = cx.open_window(options, |_, cx| cx.new(|_| Probe(snapshot.clone()))).unwrap();
            let geometry = snapshot.borrow();
            let [empty, body] = geometry.glass.as_slice() else { panic!("expected two measured summary bubbles"); };
            assert!(body.surface.height > empty.surface.height + 60.);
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
    fn chat_message_roles_remain_available_without_visible_role_labels() {
        let source = include_str!("chat_view.rs").split("fn message_body(").nth(1).unwrap()
            .split("fn status_copy(").next().unwrap();
        assert!(source.contains(".role(gpui::Role::Group).aria_label(label)"));
        assert!(source.contains("MessageBodyRole::Assistant => (\"chat-assistant-message\", \"助手\")"));
        assert!(source.contains("let avatar = (forced && !oneiron && !summary).then("));
        assert!(source.contains(".when(summary, |d| d.child("));
        assert!(!source.contains("\"你\""));
        assert_eq!(source.matches("\"助手\"").count(), 1);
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
