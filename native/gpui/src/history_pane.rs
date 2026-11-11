//! P3 same-process, read-only history surface. The parent owns transport admission.
//! Constructing or showing this entity never emits a read. Keep one entity per target.
use std::{cell::{Cell, RefCell}, collections::{BTreeMap, BTreeSet, VecDeque}, rc::Rc, sync::Arc};
use gpui::{canvas, div, point, prelude::*, px, rgb, Context, Entity, EventEmitter,
    FocusHandle, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Pixels, ScrollHandle, Subscription, TouchDragEvent, TouchPhase, Window};
use gpui_base::{Button, Scrollbar, ScrollbarMode, TextView, TextViewState};
use crate::native_markdown_reveal::{CharacterReveal, MeasuredText};
use gpui_base::text::{MarkdownExtensions, TextViewMotion};
use crate::native_markdown_blocks::{OwnedBlocks, OwnedMarkdown};
use crate::history_projection::{HistoryResourceIntent, ResourceReceipt, VisibleRowReveal,
    ToolCallReceipt, tool_receipts, match_tool_groups};
use serde_json::{json, Value};
use crate::{agent_wire::{ReadMethod, Response}, chat_state::{EntryId, Role},
    history_browser::{HistoryAction, HistoryBrowser, HistoryRequest, HistoryTarget},
    history_navigator::{HistoryNavigator, HistoryNavigationEvent},
    theme::{self, NativePalette, CARD_RADIUS}};

// Per pane, retain 160 recent row entities for ordinary history windows. A
// combined history/live display may retain its bounded current set (<=2048);
// spare off-page slots are evicted first. Markdown byte budgets remain those
// of ChatState and the wire projection; no second viewport/entity tree exists.
const ROW_CACHE_LIMIT: usize = 160;
const MARKER_GROUP_LIMIT: usize = 12;
const MARKER_LABEL_LIMIT: usize = 40;
const READING_RESTORE_ERROR: &str = "阅读位置暂不可达 · 原记录保留，可手动阅读或回底";
// Display projection only: preserve the original snippet, body and entry ID.
// Keep a bounded scalar buffer; never slice UTF-8 at a byte offset.
fn marker_summary(snippet: &str) -> String {
    let mut chars = Vec::new();
    let mut space = false;
    for ch in snippet.chars() {
        if ch.is_whitespace() || ch.is_control() {
            space = !chars.is_empty();
            continue;
        }
        if space { chars.push(' '); space = false; }
        chars.push(ch);
        if chars.len() > MARKER_LABEL_LIMIT { break; }
    }
    if chars.is_empty() { return "空用户正文".to_owned(); }
    if chars.len() > MARKER_LABEL_LIMIT {
        chars.truncate(MARKER_LABEL_LIMIT - 1);
        // Avoid a blank immediately before the truncation marker.
        if chars.last() == Some(&' ') { chars.pop(); }
        chars.push('…');
    }
    chars.into_iter().collect()
}
fn marker_range(total: usize, group: usize) -> std::ops::Range<usize> {
    let start = group.min(total.saturating_sub(1) / MARKER_GROUP_LIMIT) * MARKER_GROUP_LIMIT;
    start..start.saturating_add(MARKER_GROUP_LIMIT).min(total)
}
fn retain_row_keys(recency: &mut VecDeque<u64>, current: &BTreeSet<u64>) -> BTreeSet<u64> {
    debug_assert!(current.len() <= 2048);
    recency.retain(|key| !current.contains(key));
    recency.extend(current.iter().copied());
    while recency.len() > ROW_CACHE_LIMIT.max(current.len()) { recency.pop_front(); }
    recency.iter().copied().collect()
}
fn navigation_ready(active: bool, transport_ready: bool, pending: bool) -> bool {
    active && transport_ready && !pending
}
fn reveal_activity(origin: &mut std::time::Instant, paused: &mut Option<std::time::Instant>,
    active: bool, at: std::time::Instant) {
    if active {
        if let Some(since) = paused.take() { *origin += at.duration_since(since); }
    } else if paused.is_none() { *paused = Some(at); }
}

pub enum HistoryPaneEvent {
    Read(HistoryRequest),
    Reading { ticket: u64, method: ReadMethod, params: Value },
    /// Explicit click only. Root routes through the resource panel or the typed
    /// asynchronous OS helper, rechecking this receipt immediately before dispatch.
    Resource(HistoryResourceIntent),
}
#[derive(Clone, Debug, PartialEq)]
struct ReadingPosition { entry_id: Option<String>, offset: f32, follow: bool }
impl ReadingPosition {
    fn parse(value: &Value) -> Option<Self> {
        let object = value.as_object()?;
        if object.len() != 3 || !["entryId", "offset", "follow"].iter().all(|key| object.contains_key(*key)) { return None; }
        let follow = value["follow"].as_bool()?;
        let offset = value["offset"].as_f64()?;
        if !offset.is_finite() || offset.abs() > 10_000_000. || (offset == 0. && offset.is_sign_negative()) { return None; }
        let entry_id = if value["entryId"].is_null() && follow { None } else {
            let id = value["entryId"].as_str()?;
            if id.is_empty() || id.chars().any(char::is_control) || id.encode_utf16().count() > 512 { return None; }
            Some(id.to_owned())
        };
        Some(Self { entry_id, offset: offset as f32, follow })
    }
    fn wire(&self) -> Value {
        // Node's lossless-number grammar requires integer pixel tokens without
        // a `.0` suffix. Negative zero is normalized only for locally measured UI.
        let offset = if self.offset.fract() == 0. { json!(self.offset as i64) } else { json!(self.offset) };
        json!({"entryId":self.entry_id,"offset":offset,"follow":self.follow})
    }
}
struct ReadingPending {
    ticket: u64, method: ReadMethod, epoch: u64, selection: u64,
    target: Value, gesture: u64, retired: bool, sent: Option<ReadingPosition>,
}
struct CapturedReading { target: Value, epoch: u64, selection: u64, position: ReadingPosition }
#[derive(Default)]
struct ReadingState {
    enabled: bool, initialized: bool, blocked: bool, gesture: u64,
    pending: Option<ReadingPending>, captured: Option<CapturedReading>, saved: Option<ReadingPosition>,
    restore: Option<ReadingPosition>, restoring: bool, capture_after_position: bool,
}
struct Row {
    text: Entity<TextViewState>, id: EntryId, role: Role, body: String, revision: u64,
    reveal: VisibleRowReveal, characters: Rc<RefCell<CharacterReveal>>, blocks: Entity<OwnedBlocks>,
    live: bool, visible: bool, _observer: Subscription,
}

struct ToolItem {
    call: ToolCallReceipt, title: VisibleRowReveal,
    title_chars: Rc<RefCell<CharacterReveal>>, detail_chars: Rc<RefCell<CharacterReveal>>,
}
struct ToolGroup {
    key: u64, items: Vec<ToolItem>, open: bool, ever_opened: bool,
    gate: u64, gate_start: u64, gate_painted: Rc<Cell<u64>>, visible: Rc<Cell<bool>>,
}
impl ToolGroup {
    fn advance(&mut self, now: u64, start: u64) -> (bool, bool) {
        if !self.open || !self.visible.get() { return (false, false); }
        if self.gate_painted.get() != self.gate || now < self.gate_start.saturating_add(200) {
            return (true, true);
        }
        let mut running = false;
        let mut tail = start;
        for item in &mut self.items {
            let mut title = item.title_chars.borrow_mut();
            if title.has_visible_geometry() {
                if item.title.pending_admission() { tail = item.title.admit(now, tail); }
                running |= !item.title.retire_finished(now);
                running |= title.advance(now, item.title.start().unwrap_or(now));
                if title.visible_pending() { return (running, true); }
            } else if item.title.start().is_some() { item.title.retire_finished(now); }
            drop(title);
            let mut detail = item.detail_chars.borrow_mut();
            running |= detail.advance(now, item.title.start().unwrap_or(now));
            if detail.visible_pending() { return (running, true); }
        }
        (running, false)
    }
    fn finish(&mut self) { for item in &mut self.items {
        item.title.finish(); item.title_chars.borrow_mut().finish(); item.detail_chars.borrow_mut().finish();
    } }
}
#[derive(Clone, Debug, PartialEq)]
struct Anchor { entry_id: String, relative_y: Pixels }
#[derive(Clone, Debug)]
enum Position { Top, Bottom, Entry(String), Restore(Anchor), Reading(Anchor) }
struct ReadIntent { ticket: u64, gesture: u64, position: Position, automatic: bool }
#[derive(Default)]
struct StagedReply { reply: Option<Response>, scheduled: bool }
impl StagedReply {
    fn store(&mut self, reply: Response) { if self.reply.is_none() { self.reply = Some(reply); } }
    fn take(&mut self) -> Option<Response> { self.reply.take() }
    fn schedule(&mut self) -> bool {
        if self.scheduled || self.reply.is_none() { return false; }
        self.scheduled = true; true
    }
    fn frame(&mut self) -> Option<Response> { self.scheduled = false; self.reply.take() }
}

fn retire_page_intent(browser: Option<&mut HistoryBrowser>, intent: &mut Option<ReadIntent>) {
    if let Some(intent) = intent.take() {
        // Logical retirement preserves the actual request slot until its reply.
        if let Some(browser) = browser { browser.reject(intent.ticket); }
    }
}
fn user_entry_id(id: &EntryId, role: Role) -> Option<&str> {
    match (id, role) { (EntryId::Sdk(id), Role::User) => Some(id), _ => None }
}
fn covering_anchor(measured: &[Anchor], starts_at_first_row: bool) -> Option<Anchor> {
    measured.iter().filter(|anchor| anchor.relative_y <= px(1.)).last().cloned()
        .or_else(|| if starts_at_first_row { measured.first().cloned() } else { None })
}

fn anchored_offset(offset: Pixels, current: Pixels, desired: Pixels, max: Pixels) -> Pixels {
    (offset - (current - desired)).max(-max).min(px(0.))
}
// Transfer only the unconsumed measured displacement to a real overlapping SDK
// row. No estimated full-history height or saved raw scroll coordinate exists.
fn reading_seam(entry_id: String, measured: Pixels, remaining: Pixels) -> Option<Anchor> {
    (remaining > px(1.) && f32::from(remaining).is_finite()).then(||
        Anchor { entry_id, relative_y: measured - remaining })
}
fn reflow_position(follow: bool, latest: bool, anchor: Option<&Anchor>) -> Option<Position> {
    if follow && latest { Some(Position::Bottom) } else { anchor.cloned().map(Position::Restore) }
}
fn reading_status(reading: &ReadingState) -> &'static str {
    if !reading.enabled { "阅读位置仅本进程内保存" }
    else if reading.blocked { "阅读位置存储失败 · 原记录保留" }
    else if !reading.initialized { "阅读位置读取中" }
    else if reading.restoring || reading.restore.is_some() { "阅读位置恢复中 · 原记录保留" }
    else { "阅读位置按会话保存" }
}

pub struct HistoryPane {
    browser: Option<HistoryBrowser>,
    reading: ReadingState,
    navigator: Entity<HistoryNavigator>,
    _navigation: Subscription,
    development: bool,
    touch_y: Option<Pixels>,
    tickets: Rc<Cell<u64>>,
    palette: NativePalette,
    // Stable per pane/palette, never reconstructed in render. TextView owns its
    // latest parse and cloned safe projection; fence highlights use this Arc's
    // pipeline identity together with the exact current code bytes.
    highlighter: Arc<crate::lab_content::Highlighter>,
    active: bool,
    transport_ready: bool,
    epoch: u64,
    selection: u64,
    browser_scope: (u64, u64),
    scroll: ScrollHandle,
    marker_scroll: ScrollHandle,
    focus: FocusHandle,
    rows: BTreeMap<u64, Row>,
    tool_groups: Vec<ToolGroup>,
    tool_serial: u64,
    row_recency: VecDeque<u64>,
    current_row_keys: BTreeSet<u64>,
    anchor: Option<Anchor>, // Actual user-turn marker only.
    layout_anchor: Option<Anchor>, // Any actual SDK entry; local layout/return only.
    marker_group: Option<usize>,
    selected_entry: Option<String>,
    follow: bool,
    gesture: u64,
    layout: u64,
    live_layout_pending: bool,
    reveal_enabled: bool,
    forced_colors: bool,
    reveal_origin: std::time::Instant,
    reveal_paused: Option<std::time::Instant>,
    reveal_frame: bool,
    reveal_epoch: u64,
    resources_enabled: bool,
    resource_view: u64,
    resource_revision: u64,
    intent: Option<ReadIntent>,
    staged: StagedReply,
    position: Option<Position>,
    scrollbar_drag: bool,
    touch_drag: bool,
    local_error: Option<&'static str>,
}
impl EventEmitter<HistoryPaneEvent> for HistoryPane {}
impl HistoryPane {
    pub fn new(target: HistoryTarget, epoch: u64, selection: u64, tickets: Rc<Cell<u64>>,
        cx: &mut Context<Self>) -> Self {
        let mut browser = HistoryBrowser::new(target, epoch, selection).ok();
        if let Some(browser) = browser.as_mut() { browser.set_active(false); }
        let local_error = if browser.is_none() { Some("会话身份无效；读取保持关闭。") } else { None };
        let navigator = cx.new(HistoryNavigator::new);
        let navigation = cx.subscribe(&navigator, |this, _, event, cx| {
            let HistoryNavigationEvent::Jump { entry_id } = event;
            this.jump(entry_id.clone(), cx);
        });
        Self { browser, reading: ReadingState::default(), navigator, _navigation: navigation, development: false, touch_y: None,
            tickets, palette: NativePalette::default(),
            highlighter: crate::lab_content::keyword_highlighter(NativePalette::default().colors().accent),
            active: false, transport_ready: false, epoch, selection,
            browser_scope: (epoch, selection), scroll: ScrollHandle::new(), marker_scroll: ScrollHandle::new(), focus: cx.focus_handle(), rows: BTreeMap::new(), tool_groups: Vec::new(), tool_serial: 0,
            row_recency: VecDeque::new(), current_row_keys: BTreeSet::new(),
            anchor: None, layout_anchor: None, marker_group: None, selected_entry: None,
            follow: false, gesture: 0, layout: 0, live_layout_pending: false,
            // Explicit development-host overrides, alongside GPUI's public
            // reduce_motion setting. Never derive either from theme contrast.
            reveal_enabled: !matches!(std::env::var("PION_NATIVE_REDUCED_MOTION").as_deref(), Ok("1")),
            forced_colors: matches!(std::env::var("PION_NATIVE_FORCED_COLORS").as_deref(), Ok("1")),
            reveal_origin: std::time::Instant::now(), reveal_paused: Some(std::time::Instant::now()), reveal_frame: false, reveal_epoch: 0,
            resources_enabled: false, resource_view: 1, resource_revision: 0, intent: None, staged: StagedReply::default(), position: None,
            scrollbar_drag: false, touch_drag: false, local_error }
    }
    /// Parent supplies actual owner readiness. Revocation retires positioning,
    /// while keeping the current body, scroll handle and actual pending slot.
    pub fn set_transport_ready(&mut self, ready: bool, cx: &mut Context<Self>) {
        if self.transport_ready == ready { return; }
        self.retire_resources();
        if !ready {
            self.capture_anchor(); self.retire_position(); self.cancel_reading_restore();
            if let Some(pending) = self.reading.pending.as_mut() { pending.retired = true; }
        }
        self.transport_ready = ready;
        self.advance_reading_restore(cx);
        self.pump_reading(cx);
        cx.notify();
    }
    /// Interactive owner opt-in only; read-only browsing retains its defaults.
    pub fn set_persistence(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.reading.enabled == enabled { return; }
        if !enabled {
            self.pump_reading(cx); self.cancel_reading_restore();
            if let Some(pending) = self.reading.pending.as_mut() { pending.retired = true; }
            self.reading.captured = None;
        }
        self.reading.enabled = enabled;
        self.pump_reading(cx); cx.notify();
    }
    pub fn reading_pending(&self) -> bool { self.reading.pending.is_some() }
    fn cancel_reading_restore(&mut self) {
        self.reading.restore = None; self.reading.restoring = false;
        if self.local_error == Some(READING_RESTORE_ERROR) { self.local_error = None; }
        self.reading.capture_after_position = false;
        self.reading.gesture = self.reading.gesture.saturating_add(1);
    }
    fn reading_target(&self) -> Option<Value> {
        let target = self.target()?;
        Some(json!({"cwd":target.cwd,"sessionPath":target.session_path,"selectionRevision":self.selection}))
    }
    fn pump_reading(&mut self, cx: &mut Context<Self>) {
        if !self.reading.enabled || self.reading.blocked || !self.transport_ready
            || self.reading.pending.is_some() { return; }
        let (method, sent, target, selection) = if let Some(captured) = self.reading.captured.take() {
            if captured.epoch != self.epoch { return; }
            if captured.selection == self.selection && self.reading.saved.as_ref() == Some(&captured.position) { return; }
            (ReadMethod::ReadingSet, Some(captured.position), captured.target, captured.selection)
        } else if !self.reading.initialized {
            if !self.active { return; }
            let Some(target) = self.reading_target() else { return; };
            (ReadMethod::ReadingGet, None, target, self.selection)
        } else { return; };
        let Some(ticket) = self.tickets.get().checked_add(1).filter(|t| *t <= 9_007_199_254_740_991) else { return; };
        self.tickets.set(ticket);
        let params = match &sent {
            Some(position) => json!({"target":target,"position":position.wire()}),
            None => json!({"target":target}),
        };
        self.reading.pending = Some(ReadingPending { ticket, method, epoch: self.epoch,
            selection, target, gesture: self.reading.gesture, retired: selection != self.selection, sent });
        cx.emit(HistoryPaneEvent::Reading { ticket, method, params });
    }
    /// Receipt routed by the parent from the exact owning agent connection.
    pub fn receive_reading(&mut self, response: Response, cx: &mut Context<Self>) {
        let Some(pending) = self.reading.pending.as_ref() else { return; };
        if pending.ticket != response.ticket || pending.method != response.method
            || pending.epoch != response.connection_epoch { return; }
        let pending = self.reading.pending.take().unwrap();
        if pending.retired || !self.reading.enabled || pending.epoch != self.epoch
            || pending.selection != self.selection || self.reading_target().as_ref() != Some(&pending.target) {
            self.pump_reading(cx); return;
        }
        let valid = response.result.ok().filter(|value| value.as_object().is_some_and(|o|
            o.len() == 2 && o.contains_key("target") && o.contains_key("position"))
            && value["target"] == pending.target);
        let Some(value) = valid else {
            self.reading.blocked = true; self.cancel_reading_restore(); cx.notify(); return;
        };
        let position = if value["position"].is_null() { None } else {
            match ReadingPosition::parse(&value["position"]) {
                Some(position) => Some(position),
                None => { self.reading.blocked = true; self.cancel_reading_restore(); cx.notify(); return; }
            }
        };
        if pending.method == ReadMethod::ReadingGet {
            self.reading.initialized = true; self.reading.saved = position.clone();
            if self.active && pending.gesture == self.reading.gesture { self.reading.restore = position; }
        } else if position == pending.sent {
            self.reading.saved = position;
        } else { self.reading.blocked = true; }
        self.advance_reading_restore(cx);
        self.pump_reading(cx); cx.notify();
    }
    /// Exclusively a positively confirmed pre-admission failure.
    pub fn reading_admission_failed(&mut self, ticket: u64, cx: &mut Context<Self>) {
        if self.reading.pending.as_ref().is_some_and(|p| p.ticket == ticket) {
            self.reading.pending = None; self.reading.blocked = true;
            self.cancel_reading_restore(); cx.notify();
        }
    }
    pub fn reject_reading(&mut self, ticket: u64, cx: &mut Context<Self>) {
        if let Some(pending) = self.reading.pending.as_mut().filter(|p| p.ticket == ticket) {
            pending.retired = true; self.reading.blocked = true;
            self.cancel_reading_restore(); cx.notify();
        }
    }
    fn advance_reading_restore(&mut self, cx: &mut Context<Self>) {
        if !self.active || !self.transport_ready || self.pending() || self.reading.restoring
            || !self.loaded() || self.browser.as_ref().is_none_or(|b| b.needs_index() || b.error().is_some()) { return; }
        let Some(position) = self.reading.restore.take() else { return; };
        if position.follow {
            if self.latest_window() {
                self.position = Some(Position::Bottom); self.reading.restoring = true;
            } else {
                self.navigate(HistoryAction::Latest, Position::Bottom, cx);
                self.reading.restoring = self.intent.is_some();
            }
        } else if let Some(id) = position.entry_id {
            let known = self.browser.as_ref().and_then(|b| b.index()).is_some_and(|index|
                index.landmarks.iter().any(|entry| entry.entry_id == id));
            if !known {
                self.reading.restoring = true; self.local_error = Some(READING_RESTORE_ERROR); return;
            }
            self.navigate(HistoryAction::Jump { entry_id: id.clone() },
                Position::Reading(Anchor { entry_id: id, relative_y: px(position.offset) }), cx);
            self.reading.restoring = self.intent.is_some();
        }
    }
    fn capture_reading(&mut self, cx: &mut Context<Self>) {
        if !self.reading.enabled || !self.reading.initialized || self.reading.blocked
            || self.reading.restoring || self.reading.restore.is_some() || self.position.is_some()
            || !self.active || !self.loaded() || self.pending() || self.scroll.bounds().size.height <= px(0.)
            || self.browser.as_ref().is_none_or(|b| b.needs_index() || b.error().is_some()) { return; }
        let follow = self.follow && self.latest_window() && self.at_bottom();
        let position = match self.anchor.as_ref() {
            Some(anchor) => ReadingPosition { entry_id: Some(anchor.entry_id.clone()),
                offset: f32::from(anchor.relative_y), follow },
            None if follow && self.browser.as_ref().is_some_and(|b| b.entries().is_empty()) =>
                ReadingPosition { entry_id: None, offset: 0., follow: true },
            None => return,
        };
        if !position.offset.is_finite() || position.offset.abs() > 10_000_000. { return; }
        let Some(target) = self.reading_target() else { return; };
        self.reading.capture_after_position = false;
        self.reading.captured = Some(CapturedReading { target, epoch: self.epoch, selection: self.selection, position });
        self.pump_reading(cx);
    }
    /// Parent validates owner/selection before forwarding. Async deliveries use
    /// domain_at with their captured admission scope, including A→B→A.
    pub fn domain(&mut self, channel: &str, value: &Value, cx: &mut Context<Self>) {
        self.domain_at(self.epoch, self.selection, channel, value, cx);
    }
    pub fn domain_at(&mut self, epoch: u64, selection: u64, channel: &str, value: &Value, cx: &mut Context<Self>) {
        if !self.active || !self.transport_ready || epoch != self.epoch || selection != self.selection { return; }
        // Multiple admitted deltas can arrive before a layout. Sample the old
        // row mapping once; later deltas retain that same measured reading
        // anchor and original follow intent until the existing layout callback.
        if !self.live_layout_pending && self.position.is_none() { self.capture_anchor(); }
        let accepted = self.browser.as_mut().is_some_and(|browser| match channel {
            "pion:agent-state" => browser.domain_state(epoch, selection, value).is_ok(),
            "pion:agent-event" => browser.domain_event(epoch, selection, value).is_ok(),
            _ => false,
        });
        if accepted {
            // A callback registered by the pre-delta render has stale item
            // bounds, even when no new render has happened yet.
            if let Some(layout) = self.layout.checked_add(1) { self.layout = layout; }
            else { self.active = false; self.local_error = Some("阅读代际已用尽。"); }
            self.live_layout_pending = true; self.sync_rows(true, cx); cx.notify();
        }
    }
    pub fn set_development(&mut self, development: bool, cx: &mut Context<Self>) {
        self.development = development; cx.notify();
    }
    pub fn set_palette(&mut self, palette: NativePalette, cx: &mut Context<Self>) {
        if self.palette != palette {
            self.highlighter = crate::lab_content::keyword_highlighter(palette.colors().accent);
        }
        self.palette = palette;
        self.navigator.update(cx, |navigator, cx| navigator.set_palette(palette, cx));
        cx.notify();
    }
    pub fn set_active(&mut self, active: bool, epoch: u64, selection: u64, cx: &mut Context<Self>) {
        if self.active == active && self.epoch == epoch && self.selection == selection { return; }
        self.retire_resources();
        // Hidden entities retain their text, measured anchor and actual ScrollHandle.
        if self.active {
            self.capture_anchor();
            // Flush only an earlier gesture's captured snapshot; hiding never
            // manufactures a new position from transient layout.
            self.pump_reading(cx);
        }
        self.cancel_reading_restore();
        if let Some(pending) = self.reading.pending.as_mut() { pending.retired = true; }
        self.retire_position();
        let changed_scope = self.browser_scope != (epoch, selection);
        if changed_scope {
            self.reading.initialized = false; self.reading.blocked = false;
            // Same-connection hide flush keeps its original frozen target even
            // when a new selection activates while the earlier set is pending.
            if epoch != self.epoch { self.reading.captured = None; }
            self.reading.saved = None;
        }
        self.reveal_epoch = self.reveal_epoch.wrapping_add(1);
        self.reveal_frame = false;
        // Same Entity returns retain completed prefixes and in-flight starts.
        // Freeze its display clock while hidden; the epoch above retires old RAFs.
        reveal_activity(&mut self.reveal_origin, &mut self.reveal_paused, active, std::time::Instant::now());
        for row in self.rows.values_mut() { row.visible = false; }
        for group in &self.tool_groups { group.visible.set(false); }
        self.active = active; self.epoch = epoch; self.selection = selection;
        self.scrollbar_drag = false; self.touch_drag = false; self.touch_y = None;
        if let Some(browser) = self.browser.as_mut() {
            if active && changed_scope {
                if browser.activate(epoch, selection).is_err() {
                    self.active = false; self.local_error = Some("会话选择已退休；原正文保留。");
                } else { self.browser_scope = (epoch, selection); }
            }
            browser.set_active(self.active);
        }
        if self.active {
            self.position = if self.follow { Some(Position::Bottom) }
                else { self.layout_anchor.clone().map(Position::Restore) };
        }
        self.pump_reading(cx);
        cx.notify();
    }
    pub fn pending(&self) -> bool { self.browser.as_ref().is_some_and(|browser| browser.pending()) }
    pub fn loaded(&self) -> bool { self.browser.as_ref().is_some_and(|browser| browser.loaded()) }
    pub fn needs_read(&self) -> bool {
        self.browser.as_ref().is_some_and(|browser| !browser.loaded() || browser.needs_index())
    }
    /// An explicit session selection resumes only the missing read, preserving a cached page.
    pub fn resume_read(&mut self, cx: &mut Context<Self>) {
        if !self.loaded() { self.navigate(HistoryAction::Latest, Position::Bottom, cx); }
        else if self.browser.as_ref().is_some_and(|browser| browser.needs_index()) {
            self.request(HistoryAction::Index, cx);
        }
    }
    pub fn target(&self) -> Option<&HistoryTarget> { self.browser.as_ref().map(|browser| browser.target()) }
    /// Explicit user/parent intent; there is no construction or render-time read.
    pub fn load_latest(&mut self, cx: &mut Context<Self>) {
        if self.loaded() { self.cancel_reading_restore(); }
        self.reading.capture_after_position = self.loaded();
        self.navigate(HistoryAction::Latest, Position::Bottom, cx);
    }
    pub fn load_older(&mut self, cx: &mut Context<Self>) {
        self.cancel_reading_restore(); self.reading.capture_after_position = true;
        self.navigate(HistoryAction::Older, Position::Bottom, cx);
    }
    pub fn load_newer(&mut self, cx: &mut Context<Self>) {
        self.cancel_reading_restore(); self.reading.capture_after_position = true;
        self.navigate(HistoryAction::Newer, Position::Top, cx);
    }
    pub fn jump(&mut self, entry_id: String, cx: &mut Context<Self>) {
        self.cancel_reading_restore(); self.reading.capture_after_position = true;
        self.navigate(HistoryAction::Jump { entry_id: entry_id.clone() }, Position::Entry(entry_id), cx);
    }
    fn retire_position(&mut self) {
        if let (Some(gesture), Some(layout)) = (self.gesture.checked_add(1), self.layout.checked_add(1)) {
            self.gesture = gesture; self.layout = layout;
        } else {
            self.active = false; self.local_error = Some("阅读代际已用尽。");
        }
        retire_page_intent(self.browser.as_mut(), &mut self.intent); self.position = None;
        self.live_layout_pending = false;
        // A received, staged reply is an actual completion receipt. Retirement
        // drains it without publishing; an outstanding wire read keeps its slot.
        if let Some(response) = self.staged.take() {
            if let Some(browser) = self.browser.as_mut() { browser.receive(response); }
        }
    }
    fn request(&mut self, action: HistoryAction, cx: &mut Context<Self>) -> Option<u64> {
        if !navigation_ready(self.active, self.transport_ready, self.pending())
            || self.gesture == u64::MAX || self.layout == u64::MAX { return None; }
        let ticket = self.tickets.get().checked_add(1)?;
        self.tickets.set(ticket);
        let request = match self.browser.as_mut()?.begin(action, ticket) {
            Ok(request) => request,
            Err(_) => { cx.notify(); return None; }
        };
        self.local_error = None;
        cx.emit(HistoryPaneEvent::Read(request));
        cx.notify(); Some(ticket)
    }
    fn navigate(&mut self, action: HistoryAction, position: Position, cx: &mut Context<Self>) {
        if !self.active || !self.transport_ready { return; }
        // A new explicit jump retires the old display intent even while its wire
        // request holds the slot. It never admits a second concurrent request.
        // An admission failure leaves the current measured reading position intact.
        self.capture_anchor();
        self.retire_position();
        self.selected_entry = None;
        if let Some(ticket) = self.request(action, cx) {
            self.intent = Some(ReadIntent { ticket, gesture: self.gesture, position, automatic: false });
        }
    }
    pub fn admission_failed(&mut self, ticket: u64, cx: &mut Context<Self>) {
        if self.reading.pending.as_ref().is_some_and(|p| p.ticket == ticket) {
            self.reading_admission_failed(ticket, cx); return;
        }
        if let Some(browser) = self.browser.as_mut() { browser.admission_failed(ticket); }
        self.clear_intent(ticket); cx.notify();
    }
    pub fn reject(&mut self, ticket: u64, cx: &mut Context<Self>) {
        if self.reading.pending.as_ref().is_some_and(|p| p.ticket == ticket) {
            self.reject_reading(ticket, cx); return;
        }
        if let Some(browser) = self.browser.as_mut() { browser.reject(ticket); }
        self.clear_intent(ticket); cx.notify();
    }
    pub fn closed(&mut self, epoch: u64, cx: &mut Context<Self>) {
        if self.reading.pending.as_ref().is_some_and(|p| p.epoch == epoch) { self.reading.pending = None; }
        if epoch == self.epoch {
            self.cancel_reading_restore(); self.reading.captured = None;
            self.reading.initialized = false;
        }
        if let Some(browser) = self.browser.as_mut() { browser.closed(epoch); }
        if epoch == self.epoch {
            self.capture_anchor(); self.retire_position(); self.transport_ready = false;
        }
        cx.notify();
    }
    fn clear_intent(&mut self, ticket: u64) {
        if self.intent.as_ref().is_some_and(|intent| intent.ticket == ticket) { self.intent = None; }
    }
    pub fn receive(&mut self, response: Response, cx: &mut Context<Self>) {
        if matches!(response.method, ReadMethod::ReadingGet | ReadMethod::ReadingSet) {
            self.receive_reading(response, cx); return;
        }
        if self.intent.as_ref().is_some_and(|intent| intent.ticket == response.ticket && intent.automatic)
            && self.browser.as_ref().is_some_and(|browser| browser.owns_response(&response)) {
            // Keep the real pending slot occupied until the next layout frame.
            // This lets wheel/touch inertia settle into measured item bounds
            // before validating overlap and replacing the visible window.
            self.staged.store(response);
            cx.notify(); return;
        }
        self.commit_response(response, cx);
    }
    fn commit_response(&mut self, response: Response, cx: &mut Context<Self>) {
        // A mismatched receipt must leave even the measured positioning intent
        // untouched; it supplies no evidence about this pane's actual request.
        if !self.browser.as_ref().is_some_and(|browser| browser.owns_response(&response)) { return; }
        let ticket = response.ticket;
        let page_reply = response.method == ReadMethod::HistoryPage;
        let automatic = self.intent.as_ref().is_some_and(|intent| intent.ticket == ticket && intent.automatic);
        if automatic {
            // Sample after all in-flight inertia, immediately before publication.
            self.capture_anchor();
            let anchor = self.layout_anchor.clone();
            if let Some(intent) = self.intent.as_mut() {
                if let Some(anchor) = anchor { intent.position = Position::Restore(anchor); }
                else if let Some(browser) = self.browser.as_mut() { browser.reject(ticket); }
            }
        }
        let anchor = self.intent.as_ref().and_then(|intent| match &intent.position {
            Position::Restore(anchor) if automatic => Some(anchor.entry_id.as_str()),
            Position::Reading(anchor) => Some(anchor.entry_id.as_str()),
            _ => None,
        });
        // Stage only data; publication follows the original owned ticket's
        // complete browser acceptance, including branch/selection checks.
        let staged_tools = if page_reply { response.result.as_ref().ok().and_then(|value| tool_receipts(value).ok()) } else { None };
        let accepted = self.browser.as_mut().is_some_and(|browser| browser.receive_preserving(response, anchor));
        if !accepted {
            // A wrong method/epoch is still pending; it retires neither the real
            // request nor its valid positioning intent.
            if self.browser.as_ref().is_some_and(|browser| !browser.pending()) { self.clear_intent(ticket); }
            cx.notify(); return;
        }
        let success = self.browser.as_ref().is_some_and(|browser| browser.error().is_none());
        if success { if let Some(tools) = staged_tools { self.sync_tool_receipts(tools, false, cx); } }
        if page_reply {
            // A frame staged against the old window has old item bounds. Only
            // the next render/layout may position the newly committed entries.
            if let Some(layout) = self.layout.checked_add(1) { self.layout = layout; }
            else { self.active = false; self.local_error = Some("阅读代际已用尽。"); }
            self.sync_rows(false, cx);
        }
        if self.intent.as_ref().is_some_and(|intent| intent.ticket == ticket) {
            let intent = self.intent.take().unwrap();
            if success && self.active && intent.gesture == self.gesture {
                self.follow = false; self.anchor = None; self.layout_anchor = None;
                self.marker_group = None;
                self.selected_entry = match &intent.position { Position::Entry(id) => Some(id.clone()), _ => None };
                self.position = Some(intent.position);
            }
        }
        // Index acceptance never creates a positioning intent. Only a successful
        // page may cause this serial continuation; parent still checks its global slot.
        if success && self.active && self.browser.as_ref().is_some_and(|browser| browser.needs_index()) {
            self.request(HistoryAction::Index, cx);
        }
        self.advance_reading_restore(cx);
        cx.notify();
    }
    /// Explicit interactive composition opt-in; this never starts IO.
    pub fn set_resources_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.resources_enabled != enabled { self.retire_resources(); }
        self.resources_enabled = enabled && self.resource_view < u64::MAX && self.resource_revision < u64::MAX; cx.notify();
    }
    fn retire_resources(&mut self) {
        self.resource_view = self.resource_view.saturating_add(1);
        if self.resource_view == u64::MAX { self.resources_enabled = false; }
    }
    fn resource_receipt(&self, key: u64) -> Option<ResourceReceipt> {
        if !self.resources_enabled || !self.active || !self.transport_ready { return None; }
        let browser = self.browser.as_ref()?;
        let row = self.rows.get(&key)?;
        if !self.current_row_keys.contains(&key) { return None; }
        let EntryId::Sdk(entry_id) = &row.id else { return None; };
        let target = browser.target();
        Some(ResourceReceipt {
            target: json!({"cwd":target.cwd,"sessionPath":target.session_path,
                "sessionId":target.session_id,"selectionRevision":self.selection}),
            entry_id: entry_id.clone(), branch_leaf: browser.cursor()?.leaf_id.clone(),
            source_revision: browser.source_revision()?.to_owned(), connection_epoch: self.epoch, view_epoch: self.resource_view,
            selection: self.selection, row_key: key, row_revision: row.revision,
        })
    }
    /// Recheck immediately before host dispatch AND preview publication. Hidden,
    /// replaced, changed-branch and A→B→A view incarnations retire old clicks.
    pub fn owns_resource(&self, receipt: &ResourceReceipt) -> bool {
        self.resource_receipt(receipt.row_key).as_ref() == Some(receipt)
    }
    pub(crate) fn emit_resource(&mut self, intent: HistoryResourceIntent, cx: &mut Context<Self>) {
        if self.owns_resource(intent.receipt()) { cx.emit(HistoryPaneEvent::Resource(intent)); }
    }
    /// History/live row admission defaults on. This explicit accessibility gate
    /// supplements GPUI's reduced-motion flag; noReveal applies to send actions,
    /// independently of the restored history row fade.
    pub fn set_reveal_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.reveal_enabled = enabled;
        if !enabled { for row in self.rows.values_mut() {
            row.reveal.finish(); row.characters.borrow_mut().finish();
            row.blocks.update(cx, |blocks, _| blocks.finish());
            row.text.update(cx, |state, _| state.set_motion(TextViewMotion::default()));
        } }
        cx.notify();
    }
    /// Explicit host accessibility configuration; independent of palette.
    pub fn set_forced_colors(&mut self, forced_colors: bool, cx: &mut Context<Self>) {
        self.forced_colors = forced_colors;
        if forced_colors { for row in self.rows.values_mut() {
            row.reveal.finish(); row.characters.borrow_mut().finish();
            row.blocks.update(cx, |blocks, _| blocks.finish());
        } }
        cx.notify();
    }
    fn reveal_now(&self) -> u64 {
        self.reveal_paused.unwrap_or_else(std::time::Instant::now)
            .duration_since(self.reveal_origin).as_millis().min(u64::MAX as u128) as u64
    }
    fn animate_rows(&self, cx: &Context<Self>) -> bool {
        self.active && self.reveal_enabled && !self.forced_colors && !cx.reduce_motion()
    }
    /// Runs after the real layout pass. Read all bounds before updating states;
    /// missing/zero/offscreen rows never consume the shared history/live clock.
    /// The next frame is requested only for visible animation or budget spill.
    fn advance_row_reveals(&mut self, cx: &mut Context<Self>) {
        self.reveal_frame = false;
        if !self.animate_rows(cx) { return; }
        let now = self.reveal_now();
        let viewport = self.scroll.bounds();
        if viewport.size.height <= px(0.) || viewport.size.width <= px(0.) { return; }
        let offset = self.scroll.offset().y;
        let mut measured = Vec::new();
        if let Some(browser) = self.browser.as_ref() {
            for (index, entry) in browser.entries().iter().enumerate() {
                let Some(key) = browser.render_key(&entry.id) else { continue; };
                let Some(bounds) = self.scroll.bounds_for_item(index) else { continue; };
                measured.push((key, bounds.top() + offset, bounds.bottom() + offset, bounds.size.height));
            }
        }
        let mut tail = now;
        // Rebuild the clock solely from still-owned, in-window rows. Removed
        // pages and hidden rows leave no global future clock behind.
        for (key, top, bottom, height) in &measured {
            if *height <= px(0.) || *bottom < viewport.top() - viewport.size.height || *top > viewport.bottom() { continue; }
            if let Some(end) = self.rows.get(key).and_then(|row| row.reveal.tail()) { tail = tail.max(end); }
        }
        let mut budget = 32usize;
        let mut changed = false;
        let mut running = false;
        for row in self.rows.values_mut() { row.visible = false; }
        for (key, top, bottom, height) in measured {
            let Some(row) = self.rows.get_mut(&key) else { continue; };
            if height <= px(0.) { continue; }
            if bottom < viewport.top() - viewport.size.height {
                // Earlier than the upper prewarm viewport is static.
                if row.reveal.pending_admission() { row.reveal.finish(); changed = true; }
                continue;
            }
            if top > viewport.bottom() { continue; }
            row.visible = bottom > viewport.top() && top < viewport.bottom();
            if row.reveal.pending_admission() {
                if budget == 0 { running = true; continue; }
                budget -= 1;
                tail = row.reveal.admit(now, tail);
                changed = true;
            }
            if !row.reveal.retire_finished(now) { running = true; }
            // Both paths own their actual StyledText leaves and prepaint receipt.
            if row.role == Role::User {
                let mut characters = row.characters.borrow_mut();
                running |= characters.advance(now, row.reveal.start().unwrap_or(now));
                if row.visible && characters.visible_pending() { break; }
            } else {
                let (active, pending) = row.blocks.update(cx, |blocks, _|
                    blocks.advance(now, row.reveal.start().unwrap_or(now)));
                running |= active;
                if row.visible && pending { break; }
            }
            let id = match &row.id { EntryId::Sdk(id) | EntryId::Live(id) => Some(id.as_str()), _ => None };
            if let Some(group) = self.tool_groups.iter_mut().find(|group|
                group.items.first().is_some_and(|item| Some(item.call.entry_id.as_str()) == id)) {
                if !self.reveal_enabled || self.forced_colors || cx.reduce_motion() { group.finish(); }
                let (active, pending) = group.advance(now, row.reveal.start().unwrap_or(now));
                running |= active;
                if pending { break; }
            }
        }
        if changed || running { cx.notify(); }
    }
    /// Composition passes the exact captured live owner, using SDK call/entry
    /// receipts, after its existing backend/client admission. No IO occurs here.
    pub fn set_live_tool_receipts(&mut self, connection: u64, selection: u64,
        tools: Vec<ToolCallReceipt>, cx: &mut Context<Self>) -> bool {
        if connection != self.epoch || selection != self.selection || tools.len() > 2048 { return false; }
        if tools.iter().any(|call| call.call_id.is_empty() || call.entry_id.is_empty()
            || call.call_id.encode_utf16().count() > 512 || call.entry_id.encode_utf16().count() > 512
            || call.name.encode_utf16().count() > 512 || call.result.as_ref().is_some_and(|text| text.len() > 256 * 1024))
            || tools.iter().try_fold(0usize, |total, call| total.checked_add(call.result.as_ref().map_or(0, String::len)))
                .is_none_or(|bytes| bytes > 1024 * 1024) { return false; }
        self.sync_tool_receipts(tools, true, cx); true
    }
    fn sync_tool_receipts(&mut self, tools: Vec<ToolCallReceipt>, live: bool, cx: &mut Context<Self>) {
        if self.tool_serial.checked_add(tools.len() as u64).is_none() { return; }
        let now = self.reveal_now();
        let mut groups: Vec<Vec<ToolCallReceipt>> = Vec::new();
        for call in tools {
            if groups.last().is_some_and(|group| group[0].entry_id == call.entry_id) {
                groups.last_mut().unwrap().push(call);
            } else { groups.push(vec![call]); }
        }
        let old_ids: Vec<_> = self.tool_groups.iter().map(|group|
            group.items.iter().map(|item| item.call.call_id.clone()).collect()).collect();
        let new_ids: Vec<_> = groups.iter().map(|group| group.iter().map(|call| call.call_id.clone()).collect()).collect();
        let matched = match_tool_groups(&old_ids, &new_ids);
        let mut old: Vec<_> = std::mem::take(&mut self.tool_groups).into_iter().map(Some).collect();
        for (calls, matched) in groups.into_iter().zip(matched) {
            let existing = matched.and_then(|index| old[index].take());
            let mut group = existing.unwrap_or_else(|| {
                self.tool_serial = self.tool_serial.saturating_add(1);
                ToolGroup { key: self.tool_serial, items: Vec::new(), open: false, ever_opened: false,
                    gate: 0, gate_start: now, gate_painted: Rc::new(Cell::new(0)), visible: Rc::new(Cell::new(false)) }
            });
            let mut previous: BTreeMap<_, _> = std::mem::take(&mut group.items).into_iter()
                .map(|item| (item.call.call_id.clone(), item)).collect();
            for mut call in calls {
                let item = if let Some(mut item) = previous.remove(&call.call_id) {
                    if call.result.is_none() {
                        call.result.clone_from(&item.call.result);
                        call.result_entry_id.clone_from(&item.call.result_entry_id);
                        call.is_error = item.call.is_error;
                    }
                    item.detail_chars.borrow_mut().update(call.result.as_deref().unwrap_or(""), live, now);
                    item.title_chars.borrow_mut().update(&call.name, live, now); item.call = call; item
                } else {
                    let title = Rc::new(RefCell::new(CharacterReveal::new(&call.name, live, now)));
                    let detail = Rc::new(RefCell::new(CharacterReveal::new(call.result.as_deref().unwrap_or(""), live, now)));
                    let mut row = VisibleRowReveal::pending(live, now);
                    // Passive historical additions to an already disclosed group
                    // remain static, preserving the original first-open lineage.
                    if group.ever_opened && !live { row.finish(); title.borrow_mut().finish(); detail.borrow_mut().finish(); }
                    ToolItem { call, title: row, title_chars: title, detail_chars: detail }
                };
                group.items.push(item);
            }
            self.tool_groups.push(group);
        }
        // Keep cached groups while their original row entities remain retained.
        for group in old.into_iter().flatten() {
            if group.items.first().is_some_and(|item| self.rows.values().any(|row|
                matches!(&row.id, EntryId::Sdk(id) | EntryId::Live(id) if id == &item.call.entry_id))) {
                self.tool_groups.push(group);
            }
        }
        self.tool_groups.truncate(2048); cx.notify();
    }
    fn toggle_tool_group(&mut self, key: u64, cx: &mut Context<Self>) {
        self.capture_anchor();
        let now = self.reveal_now();
        let Some(group) = self.tool_groups.iter_mut().find(|group| group.key == key) else { return; };
        group.open = !group.open;
        if group.open {
            let Some(gate) = self.tool_serial.checked_add(1) else { group.open = false; return; };
            self.tool_serial = gate; group.gate = gate; group.gate_start = now;
            group.gate_painted.set(0);
            if !group.ever_opened {
                // First explicit expansion freezes history-title eligibility for
                // every member, independent of page/noReveal/live provenance.
                for item in &mut group.items {
                    item.title = VisibleRowReveal::pending(false, now);
                    item.title_chars = Rc::new(RefCell::new(CharacterReveal::new(&item.call.name, false, now)));
                }
                group.ever_opened = true;
            }
        } else { group.visible.set(false); }
        self.live_layout_pending = true; cx.notify();
    }
    fn render_tool_group(&self, entry: &EntryId, animate: bool, now: u64, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let id = match entry { EntryId::Sdk(id) | EntryId::Live(id) => id, _ => return None };
        let group = self.tool_groups.iter().find(|group| group.items.first().is_some_and(|item| &item.call.entry_id == id))?;
        let key = group.key;
        let errors = group.items.iter().filter(|item| item.call.is_error == Some(true)).count();
        let unknown = group.items.iter().filter(|item| item.call.result.is_none()).count();
        let mut view = div().mt_2().relative().w_full().min_w_0().child(theme::button(("tool-group", key),
            format!("{} 工具调用 · {} · 错误 {} · 结果待回执 {}", if group.open { "▾" } else { "▸" }, group.items.len(), errors, unknown), self.palette)
            .on_click(cx.listener(move |this, _, _, cx| { cx.stop_propagation(); this.toggle_tool_group(key, cx); })));
        if group.open {
            let mut details = div().flex().flex_col().gap_2().w_full().min_w_0();
            for (index, item) in group.items.iter().enumerate() {
                let title = MeasuredText::new(("tool-title", index as u64), item.call.name.clone(), item.title_chars.clone(), now, animate);
                let body = MeasuredText::new(("tool-body", index as u64), item.call.result.clone().unwrap_or_default(), item.detail_chars.clone(), now, animate);
                details = details.child(div().id(("tool-item", index as u64)).w_full().min_w_0()
                    .child(div().when(animate, |title| title.opacity(item.title.opacity(now))).child(title))
                    .when(item.call.is_error == Some(true), |card| card.child(div().child("执行报告错误")))
                    .child(body));
            }
            let visible = group.visible.clone(); let painted = group.gate_painted.clone(); let gate = group.gate;
            view = view.child(details).child(canvas(move |bounds, window, _| {
                let clip = window.content_mask().bounds;
                visible.set(bounds.size.width > px(0.) && bounds.size.height > px(0.)
                    && bounds.left() < clip.right() && bounds.right() > clip.left()
                    && bounds.top() < clip.bottom() && bounds.bottom() > clip.top());
            }, move |_, _, _, _| { painted.set(gate); }).absolute().top_0().left_0().size_full());
        }
        Some(view.into_any_element())
    }
    fn sync_rows(&mut self, live: bool, cx: &mut Context<Self>) {
        let now = self.reveal_now();
        let Some(browser) = self.browser.as_ref() else { return; };
        let current: BTreeSet<_> = browser.entries().iter()
            .filter_map(|entry| browser.render_key(&entry.id)).collect();
        let retained = retain_row_keys(&mut self.row_recency, &current);
        self.tool_groups.retain(|group| group.items.first().is_some_and(|item|
            browser.entries().iter().any(|entry| matches!(&entry.id, EntryId::Sdk(id) | EntryId::Live(id) if id == &item.call.entry_id))
            || self.rows.iter().any(|(key, row)| retained.contains(key)
                && matches!(&row.id, EntryId::Sdk(id) | EntryId::Live(id) if id == &item.call.entry_id))));
        // Evict before allocating new entities, keeping peak entity count bounded.
        // Current-page entities survive unchanged, including index-only replies.
        self.rows.retain(|key, _| retained.contains(key));
        self.current_row_keys = current.clone();
        for entry in browser.entries() {
            let Some(key) = browser.render_key(&entry.id) else { continue; };
            if let Some(row) = self.rows.get_mut(&key) {
                row.role = entry.role;
                if row.id != entry.id {
                    self.resource_revision = self.resource_revision.saturating_add(1);
                    if self.resource_revision == u64::MAX { self.resources_enabled = false; }
                    row.revision = self.resource_revision; row.id = entry.id.clone();
                }
                if row.body != entry.text {
                    // Motion belongs only to an admitted live append; authoritative
                    // replacements and history refreshes do not replay the prefix.
                    row.live = live;
                    // All animation belongs to owned leaves; TextView supplies
                    // only its public pure parse/block-extension pipeline.
                    row.text.update(cx, |state, cx| { state.set_motion(TextViewMotion::default()); state.set_text(&entry.text, cx); });
                    self.resource_revision = self.resource_revision.saturating_add(1);
                    if self.resource_revision == u64::MAX { self.resources_enabled = false; }
                    row.revision = self.resource_revision;
                    row.body.clone_from(&entry.text);
                    if entry.role == Role::User { row.characters.borrow_mut().update(&entry.text, live, now); }
                }
            } else {
                let text = cx.new(|cx| TextViewState::markdown(&entry.text, cx).selectable(true));
                let observer = cx.observe(&text, |_, _, cx| cx.notify());
                self.resource_revision = self.resource_revision.saturating_add(1);
                if self.resource_revision == u64::MAX { self.resources_enabled = false; }
                self.rows.insert(key, Row { text, id: entry.id.clone(), role: entry.role, body: entry.text.clone(), revision: self.resource_revision,
                    reveal: VisibleRowReveal::pending(live, now),
                    characters: Rc::new(RefCell::new(CharacterReveal::new(if entry.role == Role::User { &entry.text } else { "" }, live, now))),
                    blocks: cx.new(|_| OwnedBlocks::default()), live, visible: false, _observer: observer });
            }
        }
        debug_assert!(self.rows.len() <= ROW_CACHE_LIMIT.max(current.len()));
    }
    fn user_rows(&self) -> Vec<(usize, String)> {
        self.browser.as_ref().map(|browser| browser.entries().iter().enumerate().filter_map(|(index, entry)| {
            user_entry_id(&entry.id, entry.role).map(|id| (index, id.to_owned()))
        }).collect()).unwrap_or_default()
    }
    fn measured_anchor(&self) -> Option<Anchor> {
        let reference = self.scroll.bounds().top();
        let offset = self.scroll.offset().y;
        // Anchor the actual user turn covering the reference point, including a
        // long assistant reply. Never substitute a nearby assistant/text identity.
        let users = self.user_rows();
        let measured: Vec<_> = users.iter().filter_map(|(index, id)| {
            let bounds = self.scroll.bounds_for_item(*index)?;
            Some(Anchor { entry_id: id.clone(), relative_y: bounds.top() + offset - reference })
        }).collect();
        covering_anchor(&measured, users.first().is_some_and(|(index, _)| *index == 0))
    }
    fn capture_anchor(&mut self) {
        let selected = self.selected_entry.as_ref().and_then(|selected| {
            let index = self.user_rows().into_iter().find(|(_, id)| id == selected)?.0;
            let bounds = self.scroll.bounds_for_item(index)?;
            Some(Anchor { entry_id: selected.clone(),
                relative_y: bounds.top() + self.scroll.offset().y - self.scroll.bounds().top() })
        });
        self.anchor = selected.or_else(|| self.measured_anchor());
        // A page may begin in an assistant continuation or contain no users.
        // Keep its exact measured SDK row separately from user-turn navigation.
        let measured: Vec<_> = self.browser.as_ref().into_iter().flat_map(|browser| browser.entries())
            .enumerate().filter_map(|(index, entry)| {
                let EntryId::Sdk(id) = &entry.id else { return None; };
                let bounds = self.scroll.bounds_for_item(index)?;
                Some(Anchor { entry_id: id.clone(),
                    relative_y: bounds.top() + self.scroll.offset().y - self.scroll.bounds().top() })
            }).collect();
        self.layout_anchor = covering_anchor(&measured, true);
    }
    fn at_bottom(&self) -> bool { (self.scroll.offset().y + self.scroll.max_offset().y).abs() <= px(1.) }
    fn latest_window(&self) -> bool {
        self.browser.as_ref().is_some_and(|browser| browser.loaded() && !browser.can_newer())
    }
    fn user_gesture(&mut self, window: &mut Window, cx: &mut Context<Self>, resume: bool) {
        if !self.active { return; }
        self.cancel_reading_restore();
        // Inertia updates the measured restore anchor of an automatic read.
        // Explicit navigation continues to retire on a new reading gesture.
        let automatic = self.intent.as_ref().is_some_and(|intent| intent.automatic);
        if !automatic { self.retire_position(); }
        else { self.position = None; }
        self.follow = false; self.anchor = None;
        self.layout_anchor = None; self.selected_entry = None;
        let gesture = self.gesture;
        cx.on_next_frame(window, move |this, _, cx| {
            if this.active && this.gesture == gesture {
                this.capture_anchor();
                this.follow = resume && !this.scrollbar_drag && !this.touch_drag
                    && this.latest_window() && this.at_bottom();
                this.capture_reading(cx);
                cx.notify();
            }
        });
    }
    fn scroll_gesture(&mut self, delta: Pixels, window: &mut Window, cx: &mut Context<Self>) {
        if delta == px(0.) { return; }
        self.user_gesture(window, cx, true);
        if self.pending() { return; }
        // Only this positive input path may schedule a page. Layout/scroll
        // notifications and late indexes never enter this path.
        let direction = if delta > px(0.) { 1 } else { -1 };
        let gesture = self.gesture;
        cx.on_next_frame(window, move |this, _, cx| {
            if !this.active || this.gesture != gesture { return; }
            this.capture_anchor();
            let older = direction > 0 && this.scroll.offset().y >= px(-1.)
                && this.browser.as_ref().is_some_and(|b| b.can_older());
            let newer = direction < 0 && this.at_bottom()
                && this.browser.as_ref().is_some_and(|b| b.can_newer());
            if !navigation_ready(this.active, this.transport_ready, this.pending()) || (!older && !newer) { return; }
            let Some(anchor) = this.layout_anchor.clone() else { return; };
            let action = if older { HistoryAction::ScrollOlder } else { HistoryAction::ScrollNewer };
            if let Some(ticket) = this.request(action, cx) {
                this.intent = Some(ReadIntent { ticket, gesture: this.gesture,
                    position: Position::Restore(anchor), automatic: true });
            }
        });
    }
    fn key_scroll(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let offset = self.scroll.offset(); let max = self.scroll.max_offset().y;
        let page = self.scroll.bounds().size.height;
        let y = match key {
            "pageup" => (offset.y + page).min(px(0.)), "pagedown" => (offset.y - page).max(-max),
            "home" => px(0.), "end" => -max,
            "up" => (offset.y + px(32.)).min(px(0.)), "down" => (offset.y - px(32.)).max(-max),
            _ => return,
        };
        let direction = if matches!(key, "pageup" | "home" | "up") { px(1.) } else { px(-1.) };
        self.scroll_gesture(direction, window, cx); self.scroll.set_offset(point(offset.x, y)); cx.notify();
    }
    fn after_layout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let gesture = self.gesture; let epoch = self.epoch; let selection = self.selection;
        let Some(layout) = self.layout.checked_add(1) else { return; };
        self.layout = layout;
        cx.on_next_frame(window, move |this, _, cx| {
            if !this.active || this.gesture != gesture || this.layout != layout
                || this.epoch != epoch || this.selection != selection || this.scroll.bounds().size.height <= px(0.) { return; }
            let position = this.position.clone().or_else(|| {
                if this.reading.restoring { None }
                else { reflow_position(this.follow, this.latest_window(), this.layout_anchor.as_ref()) }
            });
            this.live_layout_pending = false;
            let old_anchor = this.anchor.clone();
            let old_layout_anchor = this.layout_anchor.clone();
            let old_follow = this.follow;
            let old_error = this.local_error;
            let mut completed = false;
            let mut changed = false;
            let mut continuation = None;
            match position.as_ref() {
                Some(Position::Bottom) => {
                    if this.latest_window() {
                        changed = !this.at_bottom();
                        if changed {
                            // Commit this measured frame immediately. GPUI's
                            // scroll_to_bottom queues an uncancellable prepaint
                            // flag which could outlive a subsequent user gesture.
                            let offset = this.scroll.offset();
                            this.scroll.set_offset(point(offset.x, -this.scroll.max_offset().y));
                        }
                        this.follow = true; completed = true;
                    } else if this.position.is_some() {
                        // Explicit older-page navigation lands at that page's end,
                        // without promoting it to branch-end following.
                        changed = !this.at_bottom();
                        if changed {
                            let offset = this.scroll.offset();
                            this.scroll.set_offset(point(offset.x, -this.scroll.max_offset().y));
                        }
                        completed = true;
                    }
                }
                Some(Position::Top) => {
                    let offset = this.scroll.offset(); changed = offset.y != px(0.);
                    if changed { this.scroll.set_offset(point(offset.x, px(0.))); }
                    completed = true;
                }
                Some(Position::Entry(id)) | Some(Position::Restore(Anchor { entry_id: id, .. }))
                    | Some(Position::Reading(Anchor { entry_id: id, .. })) => {
                    let desired = match &position { Some(Position::Restore(anchor) | Position::Reading(anchor)) => anchor.relative_y, _ => px(0.) };
                    let index = this.browser.as_ref().and_then(|browser| browser.entries().iter().position(|entry|
                        matches!(&entry.id, EntryId::Sdk(entry_id) if entry_id == id)
                            && (matches!(&position, Some(Position::Restore(_) | Position::Reading(_))) || entry.role == Role::User)));
                    if let Some(index) = index {
                        if let Some(bounds) = this.scroll.bounds_for_item(index) {
                            let offset = this.scroll.offset();
                            let current = bounds.top() + offset.y - this.scroll.bounds().top();
                            let y = anchored_offset(offset.y, current, desired, this.scroll.max_offset().y);
                            changed = (offset.y - y).abs() > px(0.1);
                            if changed { this.scroll.set_offset(point(offset.x, y)); }
                            let remaining = current + (y - offset.y) - desired;
                            completed = !matches!(&position, Some(Position::Restore(_) | Position::Reading(_)))
                                || remaining.abs() <= px(1.);
                            if !completed && matches!(&position, Some(Position::Reading(_)))
                                && !this.pending() && this.browser.as_ref().is_some_and(|b| !b.can_newer()) {
                                this.local_error = Some(READING_RESTORE_ERROR);
                            }
                            if !completed && matches!(&position, Some(Position::Reading(_)))
                                && this.reading.restoring && !this.pending() && this.at_bottom()
                                && this.browser.as_ref().is_some_and(|b| b.can_newer() && b.error().is_none()) {
                                // Last measured SDK row lies in the physical page's
                                // trailing overlap when displayable there. The next
                                // page must prove its presence before publication.
                                continuation = this.browser.as_ref().and_then(|b| b.entries().iter()
                                    .enumerate().rev().find_map(|(index, entry)| {
                                        let EntryId::Sdk(id) = &entry.id else { return None; };
                                        let bounds = this.scroll.bounds_for_item(index)?;
                                        reading_seam(id.clone(), bounds.top() + y - this.scroll.bounds().top(), remaining)
                                    }));
                            }
                        }
                    }
                }
                None => {}
            }
            if let Some(anchor) = continuation {
                if let Some(ticket) = this.request(HistoryAction::ScrollNewer, cx) {
                    this.position = None;
                    this.intent = Some(ReadIntent { ticket, gesture: this.gesture,
                        position: Position::Reading(anchor), automatic: false });
                }
            }
            if completed {
                this.position = None; this.capture_anchor();
                // Restoration only releases its protection after measured DOM
                // positioning. It never writes the cache by itself.
                this.reading.restoring = false;
                if this.local_error == Some(READING_RESTORE_ERROR) { this.local_error = None; }
                if this.reading.capture_after_position { this.capture_reading(cx); }
            }
            if changed || this.anchor != old_anchor || this.layout_anchor != old_layout_anchor
                || this.follow != old_follow || this.local_error != old_error { cx.notify(); }
        });
    }
}

impl Render for HistoryPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let animate_rows = self.animate_rows(cx);
        if self.active && (!self.reveal_enabled || self.forced_colors || cx.reduce_motion()) {
            for group in &mut self.tool_groups { group.finish(); }
            for row in self.rows.values_mut() {
                row.reveal.finish(); row.characters.borrow_mut().finish();
                row.blocks.update(cx, |blocks, _| blocks.finish());
            }
        }
        let reveal_now = self.reveal_now();
        if animate_rows && !self.reveal_frame {
            self.reveal_frame = true;
            let epoch = self.reveal_epoch;
            let pane = cx.weak_entity();
            window.on_next_frame(move |_, cx| {
                let _ = pane.update(cx, |pane, cx| {
                    if pane.reveal_epoch == epoch { pane.advance_row_reveals(cx); }
                });
            });
        }
        let palette = self.palette;
        let c = palette.colors();
        if self.staged.schedule() {
            // Keep the received reply drainable by a newer navigation intent.
            cx.on_next_frame(window, |this, _, cx| {
                if let Some(response) = this.staged.frame() { this.commit_response(response, cx); }
            });
        }
        if self.active { self.after_layout(window, cx); }
        let busy = self.browser.as_ref().is_some_and(|browser| browser.pending());
        let can_navigate = navigation_ready(self.active, self.transport_ready, busy);
        let older = self.browser.as_ref().is_some_and(|browser| browser.can_older());
        let newer = self.browser.as_ref().is_some_and(|browser| browser.can_newer());
        let index = self.browser.as_ref().and_then(|browser| browser.index());
        let active_entry = self.anchor.as_ref().map(|anchor| anchor.entry_id.as_str());
        self.navigator.update(cx, |navigator, cx| navigator.update_index(index, active_entry, can_navigate, cx));
        let mut viewport = div().id("history-viewport").size_full().min_h_0().p_4()
            .flex().flex_col().gap_3().overflow_y_scroll().track_scroll(&self.scroll)
            // on_scroll receives physical wheel input; positioning uses set_offset
            // and never invokes this listener. Touch/scrollbar are captured below.
            .on_scroll(cx.listener(|this, event: &gpui::ScrollEvent, window, cx| {
                this.scroll_gesture(event.delta.pixel_delta(px(16.)).y, window, cx);
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                this.focus.focus(window, cx); this.user_gesture(window, cx, false);
            }))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                if matches!(event.keystroke.key.as_str(), "pageup" | "pagedown" | "home" | "end" | "up" | "down") {
                    this.key_scroll(&event.keystroke.key, window, cx); cx.stop_propagation();
                }
            }));
        if let Some(browser) = self.browser.as_ref() {
            for entry in browser.entries() {
                let Some(key) = browser.render_key(&entry.id) else { continue; };
                let Some(row) = self.rows.get(&key) else { continue; };
                let body = if entry.role == Role::User {
                    MeasuredText::new(("history-user", key), entry.text.clone(), row.characters.clone(),
                        reveal_now, animate_rows).into_any_element()
                } else {
                    row.blocks.update(cx, |blocks, _| blocks.prepare(reveal_now, row.live, animate_rows));
                    let owned = MarkdownExtensions::default().parser_revision(2).plugin(OwnedMarkdown {
                        state: row.blocks.clone(), pane: cx.entity().downgrade(),
                        receipt: self.resource_receipt(key), palette: self.palette,
                        highlighter: self.highlighter.clone() });
                    TextView::new(&row.text).markdown_extensions(owned).into_any_element()
                };
                let mut card = div().id(("history-entry", key)).w_full().flex_shrink_0().p_4()
                    .when(animate_rows, |card| card.opacity(row.reveal.opacity(reveal_now)))
                    .rounded(px(CARD_RADIUS)).border_1().border_color(rgb(c.border)).bg(rgb(c.surface))
                    .child(div().mb_2().text_size(px(11.)).text_color(rgb(c.muted))
                        .child(match entry.role { Role::User => "用户", Role::Assistant => "助手",
                            Role::Thinking => "思考", Role::Tool => "工具", Role::System => "系统" }))
                    .child(body).when(entry.text.is_empty(), |view| view.child(div().text_size(px(11.))
                        .text_color(rgb(c.muted)).child(if entry.final_body { "空终态正文" } else { "空正文 · 完成状态未知" })));
                if let Some(tools) = self.render_tool_group(&entry.id, animate_rows, reveal_now, cx) {
                    card = card.child(tools);
                }
                if entry.role == Role::User {
                    if let Some(timestamp) = browser.message_time(&entry.id).and_then(|time| time.timestamp) {
                        card = card.child(div().mt_2().text_size(px(11.)).text_color(rgb(c.muted))
                            .child(crate::conversation_time::absolute(timestamp)));
                    }
                }
                if let Some(timing) = browser.turn_time(&entry.id) {
                    card = card.child(div().mt_2().text_size(px(11.)).text_color(rgb(c.muted)).child(timing.label()));
                }
                // Same row/key/viewport and existing measured reflow anchoring.
                viewport = viewport.child(card);
            }
        }
        // Only real, validated SDK user landmarks are selectable. Neither snippet
        // text nor visual ordinal is used as the navigation coordinate.
        // A fixed control strip keeps a late index from resizing the message
        // viewport. This is navigation layout, never a fabricated history height.
        let mut marker_controls = div().h(px(32.)).min_h(px(32.)).flex_shrink_0()
            .flex().items_center().gap_2().overflow_hidden();
        let mut marker_viewport = div().id("history-markers").h(px(48.)).min_h(px(48.))
            .flex_shrink_0().w_full().min_w_0().pb_3().flex().items_center().gap_2()
            .overflow_hidden().overflow_x_scroll().track_scroll(&self.marker_scroll);
        if let Some(index) = self.browser.as_ref().and_then(|browser| browser.index()) {
            if index.landmarks.is_empty() {
                marker_viewport = marker_viewport.child(div().text_size(px(11.)).text_color(rgb(c.muted))
                    .whitespace_nowrap().child("所选分支暂无用户标记"));
            }
            // Retain the complete validated index, but allocate controls only for
            // one bounded group. Initial selection follows the real page offset.
            let initial = self.browser.as_ref().and_then(|browser| browser.cursor())
                .map(|cursor| index.landmarks.partition_point(|item| item.entry_index < cursor.start)
                    .min(index.landmarks.len().saturating_sub(1)) / MARKER_GROUP_LIMIT)
                .unwrap_or(0);
            let range = marker_range(index.landmarks.len(), *self.marker_group.get_or_insert(initial));
            let group = range.start / MARKER_GROUP_LIMIT;
            let count = index.landmarks.len();
            marker_controls = marker_controls
                .child(div().min_w_0().flex_1().truncate()
                    .text_size(px(11.)).text_color(rgb(c.muted)).child(if count == 0 {
                    "共 0 项 · 0–0".to_owned()
                } else { format!("共 {count} 项 · {}–{}", range.start + 1, range.end) }))
                .child(theme::button("history-marker-previous", "上一组", self.palette).flex_shrink_0()
                    .disabled(!can_navigate || range.start == 0)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if navigation_ready(this.active, this.transport_ready, this.pending()) {
                            this.marker_group = Some(group.saturating_sub(1));
                            this.marker_scroll.set_offset(point(px(0.), px(0.))); cx.notify();
                        }
                    })))
                .child(theme::button("history-marker-next", "下一组", self.palette).flex_shrink_0()
                    .disabled(!can_navigate || range.end == count)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if navigation_ready(this.active, this.transport_ready, this.pending()) {
                            this.marker_group = Some(group + 1);
                            this.marker_scroll.set_offset(point(px(0.), px(0.))); cx.notify();
                        }
                    })));
            for landmark in &index.landmarks[range] {
                let id = landmark.entry_id.clone();
                let selected = self.anchor.as_ref().is_some_and(|anchor| anchor.entry_id == id);
                let label = format!("{} · {}", landmark.ordinal, marker_summary(&landmark.snippet));
                marker_viewport = marker_viewport.child(Button::new(("history-marker", landmark.ordinal))
                    .accessibility_label(label.clone()).w(px(240.)).h(px(28.))
                    .min_w(px(240.)).max_w(px(240.)).min_h(px(28.)).max_h(px(28.))
                    .flex_shrink_0().overflow_hidden().px_2().rounded(px(8.))
                    .border_1().border_color(rgb(if selected { c.accent } else { c.border }))
                    .bg(rgb(c.panel)).text_color(rgb(c.text)).text_size(px(11.)).cursor_pointer()
                    .hover(move |style| style.bg(rgb(c.surface)))
                    .focus_visible(move |style| style.border_color(rgb(c.accent)))
                    .styles(|styles| styles.disabled(|style| style.opacity(if palette == NativePalette::Contrast { 1. } else { 0.45 })))
                    .disabled(!can_navigate).child(div().w_full().min_w_0().truncate().child(label))
                    .on_click(cx.listener(move |this, _, _, cx| this.jump(id.clone(), cx))));
            }
        } else {
            marker_viewport = marker_viewport.child(div().text_size(px(11.)).text_color(rgb(c.muted))
                .whitespace_nowrap().child("用户索引尚未加载"));
        }
        // Both rows are reserved even before the index arrives; only markers scroll.
        let markers = div().id("history-index").px_4().h(px(80.)).min_h(px(80.)).max_h(px(80.))
            .flex_shrink_0().min_w_0().flex().flex_col().overflow_hidden()
            .child(marker_controls)
            .child(div().relative().h(px(48.)).flex_shrink_0().min_w_0().overflow_hidden()
                .child(marker_viewport)
                .child(Scrollbar::horizontal(&self.marker_scroll).id("history-marker-scrollbar").mode(ScrollbarMode::Always)));
        let status = if let Some(error) = self.local_error { error.to_owned() }
            else if !self.transport_ready { "读取连接未就绪 · 已载入正文可继续阅读".to_owned() }
            else if let Some(browser) = self.browser.as_ref() {
                if browser.error().is_some() { "历史读取失败 · 保留原正文与阅读位置".to_owned() }
                else if busy { "读取中 · 原正文保留".to_owned() }
                else if !browser.loaded() { "历史尚未加载".to_owned() }
                else if browser.cursor().is_some_and(|cursor| cursor.total == 0) { "空历史 · 已核验所选分支".to_owned() }
                else if browser.entries().is_empty() { "本页内容暂未支持显示 · 历史存在".to_owned() }
                else { format!("{} · 本页跳过 {} 项 · {}",
                    if self.reading.enabled { "会话正文" } else { "只读历史" },
                    browser.skipped(), reading_status(&self.reading)) }
            } else { "历史读取关闭".to_owned() };
        div().id("history-pane").track_focus(&self.focus).size_full().min_h_0().flex().flex_col()
            .bg(rgb(c.background)).text_color(rgb(c.text))
            .on_action(cx.listener(|_, _: &gpui_base::input::Copy, window, cx| {
                if !crate::selection::copy_selected(window, cx) { cx.propagate(); }
            }))
            .when(self.development, |view| view.child(div().px_4().py_2().flex_shrink_0().flex().flex_wrap().gap_2()
                .child(theme::button("history-older", "上一页", self.palette).disabled(!can_navigate || !older)
                    .on_click(cx.listener(|this, _, _, cx| this.load_older(cx))))
                .child(theme::button("history-newer", "下一页", self.palette).disabled(!can_navigate || !newer)
                    .on_click(cx.listener(|this, _, _, cx| this.load_newer(cx))))
                .child(theme::button("history-latest", "刷新最新", self.palette).disabled(!can_navigate)
                    .on_click(cx.listener(|this, _, _, cx| this.load_latest(cx))))
                .child(theme::button("history-refresh-index", "刷新索引", self.palette)
                    .disabled(!can_navigate || !self.loaded())
                    .on_click(cx.listener(|this, _, _, cx| { this.request(HistoryAction::Index, cx); })))))
            .child(div().px_4().pb_2().flex().items_center().gap_2()
                .child(div().min_w_0().flex_1().text_size(px(11.)).text_color(rgb(c.muted)).child(status))
                .when(!self.development && self.browser.as_ref().is_some_and(|browser| browser.error().is_some()), |view| view.child(
                    theme::button("history-retry", "重新读取", self.palette).disabled(!can_navigate)
                        .on_click(cx.listener(|this, _, _, cx| {
                            if this.browser.as_ref().is_some_and(|browser| browser.loaded() && browser.needs_index()) {
                                this.request(HistoryAction::Index, cx);
                            } else { this.load_latest(cx); }
                        })))))
            .when(self.development, |view| view.child(markers))
            .when(!self.development, |view| view.child(self.navigator.clone()))
            .child(div().relative().flex_1().min_h_0().child(viewport)
                .child(Scrollbar::vertical(&self.scroll).id("history-scrollbar").mode(ScrollbarMode::Always))
                .child(canvas(|_, _, _| (), {
                    let weak = cx.weak_entity();
                    move |bounds, _, window, _| {
                        let down = weak.clone();
                        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                            if phase.capture() && event.button == MouseButton::Left && bounds.contains(&event.position)
                                && event.position.x >= bounds.right() - Scrollbar::width() {
                                let _ = down.update(cx, |this, cx| {
                                    this.scrollbar_drag = true; this.user_gesture(window, cx, false);
                                });
                            }
                        });
                        let motion = weak.clone();
                        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                            if phase.capture() && event.dragging() {
                                let _ = motion.update(cx, |this, cx| {
                                    if this.scrollbar_drag { this.user_gesture(window, cx, false); }
                                });
                            }
                        });
                        let up = weak.clone();
                        window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                            if phase.capture() && event.button == MouseButton::Left {
                                let _ = up.update(cx, |this, cx| {
                                    if this.scrollbar_drag {
                                        this.scrollbar_drag = false; this.user_gesture(window, cx, true);
                                    }
                                });
                            }
                        });
                        window.on_mouse_event(move |event: &TouchDragEvent, phase, window, cx| {
                            if phase.capture() && bounds.contains(&event.start_position) {
                                let _ = weak.update(cx, |this, cx| {
                                    this.touch_drag = !matches!(event.phase, TouchPhase::Ended | TouchPhase::Cancelled);
                                    let previous = this.touch_y.replace(event.position.y);
                                    if this.touch_drag {
                                        if let Some(previous) = previous {
                                            this.scroll_gesture(event.position.y - previous, window, cx);
                                        }
                                    } else { this.touch_y = None; }
                                });
                            }
                        });
                    }
                }).absolute().top_0().left_0().size_full()))
            .when(!self.follow || newer, |view| view.child(div().flex_shrink_0().px_4().py_2().flex().justify_end()
                .child(theme::button("history-bottom", "回到底部", self.palette).disabled(!can_navigate)
                    .on_click(cx.listener(|this, _, _, cx| this.load_latest(cx))))))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn disclosure_gate_requires_original_actual_paint_and_screen_visibility() {
        use super::*;
        let mut group = ToolGroup { key: 1, items: Vec::new(), open: true, ever_opened: true,
            gate: 7, gate_start: 0, gate_painted: Rc::new(Cell::new(0)), visible: Rc::new(Cell::new(false)) };
        assert_eq!(group.advance(500, 0), (false, false));
        group.visible.set(true);
        assert_eq!(group.advance(500, 0), (true, true));
        group.gate_painted.set(6); // Retired expansion's paint cannot release it.
        assert_eq!(group.advance(500, 0), (true, true));
        group.gate_painted.set(7);
        assert_eq!(group.advance(199, 0), (true, true));
        assert_eq!(group.advance(200, 0), (false, false));
        group.open = false;
        assert_eq!(group.advance(500, 0), (false, false));
    }
    use super::*;
    #[test]
    fn hidden_pane_clock_stops_and_return_preserves_completed_prefix() {
        let start = std::time::Instant::now();
        let mut origin = start;
        let mut paused = None;
        let mut completed = VisibleRowReveal::pending(false, 0);
        completed.admit(0, 0);
        assert!(completed.retire_finished(280));
        let mut pending = VisibleRowReveal::pending(false, 0);
        pending.admit(0, 0);
        reveal_activity(&mut origin, &mut paused, false, start + std::time::Duration::from_millis(100));
        reveal_activity(&mut origin, &mut paused, false, start + std::time::Duration::from_millis(500));
        reveal_activity(&mut origin, &mut paused, true, start + std::time::Duration::from_millis(1100));
        let now = (start + std::time::Duration::from_millis(1100)).duration_since(origin).as_millis() as u64;
        assert_eq!(now, 100);
        assert!(!completed.pending_admission());
        assert_eq!(completed.opacity(now), 1.);
        assert_eq!(pending.start(), Some(0));
        assert_eq!(pending.opacity(now), 100. / 280.);
    }
    #[test]
    fn staged_reply_remains_drainable_until_its_commit_frame() {
        let response = |ticket| Response { connection_epoch: 1, ticket, id: ticket,
            method: ReadMethod::HistoryPage, result: Ok(serde_json::Value::Null) };
        let mut stage = StagedReply::default();
        stage.store(response(1)); assert!(stage.schedule()); assert!(!stage.schedule());
        assert_eq!(stage.take().unwrap().ticket, 1); // New navigation drains the old completion.
        stage.store(response(2)); assert!(!stage.schedule()); // Reuse the already scheduled frame.
        assert_eq!(stage.frame().unwrap().ticket, 2);
        assert!(stage.frame().is_none());
        stage.store(response(3)); assert!(stage.schedule());
    }
    #[test]
    fn row_cache_keeps_current_window_and_recent_off_page_rows() {
        let mut recency = VecDeque::new();
        let first: BTreeSet<_> = (0..80).collect();
        assert_eq!(retain_row_keys(&mut recency, &first), first);
        let second: BTreeSet<_> = (80..160).collect();
        assert_eq!(retain_row_keys(&mut recency, &second).len(), ROW_CACHE_LIMIT);
        // Revisiting touches existing keys; no duplicate slots/entity replacement.
        let retained = retain_row_keys(&mut recency, &first);
        assert_eq!(retain_row_keys(&mut recency, &first), retained);
        assert_eq!(recency.len(), ROW_CACHE_LIMIT);
        let third: BTreeSet<_> = (160..240).collect();
        let retained = retain_row_keys(&mut recency, &third);
        assert_eq!(retained.len(), ROW_CACHE_LIMIT);
        assert!(first.is_subset(&retained));
        assert!(third.is_subset(&retained));
        assert!(second.is_disjoint(&retained));
        // Many distinct pages keep the entity-key budget fixed.
        for page in 3..100 {
            let current: BTreeSet<_> = (page * 80..(page + 1) * 80).collect();
            let retained = retain_row_keys(&mut recency, &current);
            assert_eq!(retained.len(), ROW_CACHE_LIMIT);
            assert!(current.is_subset(&retained));
        }
    }
    #[test]
    fn live_rows_keep_their_current_keys_without_unbounded_off_page_cache() {
        let mut recency = (0..160).collect();
        let current: BTreeSet<_> = (160..2208).collect();
        assert_eq!(retain_row_keys(&mut recency,&current),current);
        let page: BTreeSet<_> = (3000..3080).collect();
        let retained = retain_row_keys(&mut recency,&page);
        assert_eq!(retained.len(),ROW_CACHE_LIMIT); assert!(page.is_subset(&retained));
    }
    #[test]
    fn reading_metadata_requires_real_identity_or_confirmed_follow_and_finite_pixels() {
        assert!(ReadingPosition::parse(&json!({"entryId":"real-user","offset":-123.5,"follow":false})).is_some());
        assert!(ReadingPosition::parse(&json!({"entryId":null,"offset":0,"follow":true})).is_some());
        for value in [json!({"entryId":null,"offset":0,"follow":false}),
            json!({"entryId":"","offset":0,"follow":false}),
            json!({"entryId":"real-user","offset":10_000_001,"follow":false}),
            json!({"other":null,"offset":0,"follow":true}),
            json!({"entryId":"real-user","offset":0,"follow":false,"body":"secret"})] {
            assert!(ReadingPosition::parse(&value).is_none());
        }
        let metadata = ReadingPosition { entry_id:Some("real-user".into()),offset:-5.25,follow:false };
        assert_eq!(ReadingPosition::parse(&metadata.wire()),Some(metadata));
        let whole = ReadingPosition { entry_id:Some("real-user".into()),offset:-400.,follow:false }.wire();
        assert_eq!(whole["offset"].as_i64(),Some(-400));
    }
    #[test]
    fn navigation_requires_actual_ready_owner_and_idle_slot() {
        for active in [false, true] {
            for ready in [false, true] {
                for pending in [false, true] {
                    assert_eq!(navigation_ready(active, ready, pending), active && ready && !pending);
                }
            }
        }
        // Readiness loss blocks another read without claiming pending has ended.
        assert!(!navigation_ready(true, false, true));
        assert!(!navigation_ready(true, false, false));
        assert!(navigation_ready(true, true, false));
    }
    #[test]
    fn marker_summary_collapses_multiline_markdown_and_controls() {
        let source = " \n# 标题\r\n\t正文\0\u{0085}下一行\u{2028}结束  ";
        assert_eq!(marker_summary(source), "# 标题 正文 下一行 结束");
        assert!(source.contains('\n')); // The display projection leaves its input intact.
    }
    #[test]
    fn marker_summary_truncates_long_unicode_on_scalar_boundaries() {
        let source = "界🦀".repeat(30);
        let label = marker_summary(&source);
        assert_eq!(label, format!("{}界…", "界🦀".repeat(19)));
        assert_eq!(label.chars().count(), MARKER_LABEL_LIMIT);
        assert_eq!(marker_summary(&"界".repeat(MARKER_LABEL_LIMIT)), "界".repeat(MARKER_LABEL_LIMIT));
    }
    #[test]
    fn marker_summary_handles_empty_and_whitespace_only_inputs() {
        for source in ["", " \n\r\t\0\u{2028}"] {
            assert_eq!(marker_summary(source), "空用户正文");
        }
    }
    #[test]
    fn marker_groups_are_bounded_and_cover_every_real_index_slot() {
        for total in [0usize, 1, 12, 13, 25, 1001] {
            let mut reached = Vec::new();
            for group in 0..total.saturating_add(MARKER_GROUP_LIMIT - 1) / MARKER_GROUP_LIMIT {
                let range = marker_range(total, group);
                assert!(range.len() <= MARKER_GROUP_LIMIT);
                reached.extend(range);
            }
            assert_eq!(reached, (0..total).collect::<Vec<_>>());
            assert!(marker_range(total, usize::MAX).end <= total);
        }
    }
    #[test]
    fn assistant_layout_anchor_stays_separate_from_user_marker() {
        let assistant = EntryId::Sdk("assistant-continuation".into());
        assert_eq!(user_entry_id(&assistant, Role::Assistant), None);
        let measured = vec![Anchor { entry_id: "assistant-continuation".into(), relative_y: px(-237.) },
            Anchor { entry_id: "next-user".into(), relative_y: px(80.) }];
        assert_eq!(covering_anchor(&measured, true), Some(measured[0].clone()));
        // Before the first user in a cross-turn page, its marker stays unknown.
        assert_eq!(covering_anchor(&measured[1..], false), None);
        assert_eq!(covering_anchor(&measured[..1], true), Some(measured[0].clone()));
        assert_eq!(user_entry_id(&EntryId::Sdk("next-user".into()), Role::User), Some("next-user"));
    }
    #[test]
    fn gesture_retires_only_page_publication_and_keeps_index_acceptable() {
        use serde_json::json;
        let mut browser = HistoryBrowser::new(HistoryTarget { cwd: "/work".into(),
            session_path: "/sdk/a.jsonl".into(), session_id: "a".into() }, 1, 1).unwrap();
        let page_reply = |request: &HistoryRequest, start: u64, end: u64| Response {
            connection_epoch: 1, ticket: request.ticket, id: request.ticket, method: request.method,
            result: Ok(json!({"target":request.params["target"],"sourceRevision":"source-a",
                "page":{"entries":(start..end).map(|n| json!({"type":"message","id":format!("entry-{n}"),
                    "message":{"role":"assistant","content":"body","stopReason":"stop"}})).collect::<Vec<_>>(),
                    "toolResults":[],"start":start,"end":end,"total":81,"leafId":"leaf","mode":"build"}})) };
        let latest = browser.begin(HistoryAction::Latest, 1).unwrap();
        assert!(browser.receive(page_reply(&latest, 80, 81)));
        let index = browser.begin(HistoryAction::Index, 2).unwrap();
        retire_page_intent(Some(&mut browser), &mut None);
        assert!(browser.pending());
        assert!(browser.receive(Response { connection_epoch: 1, ticket: 2, id: 2, method: index.method,
            result: Ok(json!({"target":index.params["target"],"sourceRevision":"source-a",
                "index":{"sessionPath":"/sdk/a.jsonl","totalEntries":81,"leafId":"leaf","landmarks":[]}})) }));
        let older = browser.begin(HistoryAction::Older, 3).unwrap();
        let mut intent = Some(ReadIntent { ticket: older.ticket, gesture: 1, position: Position::Bottom, automatic: false });
        retire_page_intent(Some(&mut browser), &mut intent);
        assert!(intent.is_none()); assert!(browser.pending());
        assert!(!browser.receive(page_reply(&older, 0, 80)));
        assert!(!browser.pending());
        assert_eq!(browser.entries()[0].id, EntryId::Sdk("entry-80".into()));
    }
    #[test]
    fn live_and_delayed_layout_keep_original_follow_or_measured_reading_intent() {
        let anchor = Anchor { entry_id: "sdk-reading-row".into(), relative_y: px(-37.5) };
        // Repeated live/Markdown/viewport layouts use the same controller input;
        // a large distance from the new bottom never revokes an existing follow.
        for _ in 0..5 {
            assert!(matches!(reflow_position(true, true, Some(&anchor)), Some(Position::Bottom)));
            assert!(matches!(reflow_position(false, true, Some(&anchor)),
                Some(Position::Restore(value)) if value == anchor));
            assert!(matches!(reflow_position(true, false, Some(&anchor)),
                Some(Position::Restore(value)) if value == anchor));
            assert!(reflow_position(false, true, None).is_none());
        }
    }
    #[test]
    fn long_turn_restore_transfers_only_unconsumed_displacement_across_real_seams() {
        // Four actual 80-slot windows, advanced by their 40-slot overlap.
        // The original SDK user lies outside the final display window.
        let mut anchor = Anchor { entry_id: "sdk-0".into(), relative_y: px(-3300.) };
        let mut restored = false;
        for start in [0usize, 40, 80, 120] {
            let index: usize = anchor.entry_id.strip_prefix("sdk-").unwrap().parse().unwrap();
            assert!((start..start + 80).contains(&index));
            let current = px(((index - start) * 20) as f32);
            let y = anchored_offset(px(0.), current, anchor.relative_y, px(1200.));
            let remaining = current + y - anchor.relative_y;
            if remaining.abs() <= px(1.) {
                assert_eq!(start, 120);
                assert_eq!(px((start * 20) as f32) - y, px(3300.));
                restored = true; break;
            }
            anchor = reading_seam(format!("sdk-{}", start + 79), px(1580.) + y, remaining).unwrap();
        }
        assert!(restored);
        assert!(reading_seam("sdk-row".into(), px(380.), px(0.)).is_none());
        assert!(reading_seam("sdk-row".into(), px(380.), px(-20.)).is_none());
        assert!(reading_seam("sdk-row".into(), px(380.), px(f32::INFINITY)).is_none());
    }
    #[test]
    fn persistence_status_tracks_the_enabled_owner_and_preserves_failure_evidence() {
        let mut reading = ReadingState::default();
        assert_eq!(reading_status(&reading), "阅读位置仅本进程内保存");
        reading.enabled = true;
        assert_eq!(reading_status(&reading), "阅读位置读取中");
        reading.initialized = true;
        assert_eq!(reading_status(&reading), "阅读位置按会话保存");
        reading.restoring = true;
        assert!(reading_status(&reading).contains("原记录保留"));
        reading.blocked = true;
        assert_eq!(reading_status(&reading), "阅读位置存储失败 · 原记录保留");
    }
    #[test]
    fn measured_anchor_uses_real_displacement_and_range() {
        assert_eq!(anchored_offset(px(-400.), px(95.), px(-25.), px(1000.)), px(-520.));
        assert_eq!(anchored_offset(px(-520.), px(-105.), px(-25.), px(1000.)), px(-440.));
        assert_eq!(anchored_offset(px(-10.), px(-100.), px(-25.), px(1000.)), px(0.));
        assert_eq!(anchored_offset(px(-900.), px(50.), px(-25.), px(920.)), px(-920.));
    }
}
