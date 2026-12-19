//! Retained transcript rows and their GPUI element lifecycle.

use std::{cell::{Cell, RefCell}, collections::HashMap, rc::Rc};

use gpui::{AnyElement, App, Bounds, Div, Element, ElementId, Entity, GlobalElementId,
    InspectorElementId, LayoutId, Pixels, ScrollHandle, SharedString, Window, div, prelude::*, px};

use super::{BackendNote, BackendRow, ChatGlassFrame, FOREGROUND, HistoryReadingGesture,
    HistoryPlacement, HistoryReadingMeasurement, HistoryViewport, MUTED, MarkdownLinkAction, MarkdownLinkIntent,
    MarkdownLinkScope, MergeRowIndex, MergeRowKey, MessageBodyRole, SmoothScrollHandle, TranscriptRows,
    history_image_strip, history_rail, ink, message, message_body, transcript_clearance, turn_file_card};
use super::native_chat_selection::{SelectableLabel, SelectionLeaf, TranscriptSelection};
use super::native_markdown_blocks::{OwnedBlocks, RevealProgress};
use super::native_markdown_reveal::PaintReceipts;

#[path = "measurements.rs"]
mod measurements;
use measurements::{HistoryMeasurements, HistoryPreload, HistoryRowsAt, history_reading_clip};

#[derive(Clone)]
pub(super) struct BackendScroll {
    pub(super) handle: ScrollHandle,
    pub(super) smooth: SmoothScrollHandle,
    pub(super) showed_rows: Rc<Cell<bool>>,
    pub(super) entities: BackendRowEntities,
    measurements: Rc<RefCell<HistoryMeasurements>>,
}
impl Default for BackendScroll {
    fn default() -> Self {
        let handle = ScrollHandle::new();
        Self { smooth: SmoothScrollHandle::new(handle.clone()),
            handle, showed_rows: Rc::new(Cell::new(false)), entities: Default::default(),
            measurements: Default::default() }
    }
}

impl BackendScroll {
    pub(super) fn park_position(&self, state: &HistoryViewport) {
        self.smooth.set_animation_enabled(false);
        // The handle's old offset alone is ambiguous after the pane or
        // Composer changes size. Keep only intent, never an input receipt.
        if state.following {
            self.measurements.borrow_mut().resume = Some(HistoryPlacement::FollowBottom);
        } else if let Some(measured) = state.measured.as_ref()
            && measured.ready && measured.gesture == state.gesture && measured.matches_scroll(&self.handle)
            && let Some((id, y)) = &measured.top
        {
            self.measurements.borrow_mut().resume = Some(HistoryPlacement::Preserve {
                entry_id: id.clone(), relative_y: *y,
            });
        }
    }
}

#[derive(Clone, Copy)]
struct HistoryRowPose {
    origin: gpui::Point<Pixels>,
    width: Pixels,
    delta: gpui::Point<Pixels>,
}

pub(super) struct HistoryRailLayout {
    pose: HistoryRowPose,
    clip: Bounds<Pixels>,
    pub(super) viewport: Bounds<Pixels>,
    pub(super) offset: gpui::Point<Pixels>,
    pub(super) max_y: Pixels,
    pub(super) gesture: HistoryReadingGesture,
    pub(super) rail_valid: bool,
    pub(super) turn: HistoryTurnSample,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum HistoryTurnSample {
    Pending,
    Measured { sdk_id: Option<String>, user_key: Option<u64> },
    Retired,
}

impl HistoryTurnSample {
    pub(super) fn rail_entry(&self) -> history_rail::ActiveEntry {
        match self {
            Self::Pending => history_rail::ActiveEntry::Pending,
            Self::Measured { sdk_id, .. } => history_rail::ActiveEntry::Measured(sdk_id.clone()),
            Self::Retired => history_rail::ActiveEntry::Retired,
        }
    }

    pub(super) fn tool_user(&self, pending: Option<u64>) -> Option<u64> {
        match self {
            Self::Pending => pending,
            Self::Measured { user_key, .. } => *user_key,
            Self::Retired => None,
        }
    }
}

pub(super) type HistoryAnchor = (String, Pixels);
pub(super) type VisibleMergeRows = Vec<(MergeRowKey, Pixels)>;

pub(super) struct MergePlacement {
    pub(super) gesture: HistoryReadingGesture,
    pub(super) rows: VisibleMergeRows,
}

pub(super) struct HistoryGeometry {
    // Ready physical windows may contain zero transcript rows. This geometry
    // can establish layout availability without manufacturing a reading anchor.
    pub(super) ready: bool,
    pub(super) gesture: HistoryReadingGesture,
    pub(super) viewport: Bounds<Pixels>,
    pub(super) offset: gpui::Point<Pixels>,
    pub(super) top: Option<HistoryAnchor>,
    pub(super) bottom: Option<HistoryAnchor>,
    pub(super) max_y: Pixels,
    pub(super) reading: Option<HistoryReadingMeasurement>,
    pub(super) merge_rows: VisibleMergeRows,
}

impl HistoryGeometry {
    pub(super) fn matches_scroll(&self, handle: &ScrollHandle) -> bool {
        self.viewport == handle.bounds() && self.offset == handle.offset() && self.max_y == handle.max_offset().y
    }
}

pub(super) type BackendRowEntities = Rc<RefCell<HashMap<u64, Entity<BackendRowView>>>>;
pub(super) type HistoryImageAtlas = Rc<RefCell<HashMap<gpui::ImageId, std::sync::Arc<gpui::RenderImage>>>>;
pub(super) type TurnCardStates = Rc<RefCell<HashMap<u64, (Rc<turn_file_card::Card>, Rc<RefCell<turn_file_card::State>>)>>>;

struct BackendRowContent {
    rows: TranscriptRows,
    index: usize,
    user_text: SharedString,
    markdown: OwnedBlocks,
    dirty: bool,
}

pub(super) fn plain_user(row: &BackendRow) -> bool {
    row.user && !row.text.contains(['#', '*', '_', '~', '`', '[', '>', '$', '\\', '|'])
        && !row.text.lines().any(|line| {
            if line.starts_with("    ") || line.starts_with('\t') { return true; }
            let line = line.trim_start();
            let marker = line.trim_start_matches(|c: char| c.is_ascii_digit());
            ["- ", "+ ", "---", "==="].iter().any(|&m| line.starts_with(m))
                || (marker.len() < line.len() && (marker.starts_with(". ") || marker.starts_with(") ")))
        })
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
        if plain_user(row) {
            if self.user_text.as_ref() != row.text.as_str() { self.user_text = row.text.clone().into(); }
            self.markdown = OwnedBlocks::default();
        } else {
            self.user_text = SharedString::default();
            self.markdown.update_body(&row.text, row.tool_group.as_ref());
        }
    }

    fn matches_text(&self, row: &BackendRow) -> bool {
        let old = &self.rows[self.index];
        !self.dirty && old.same_body(row)
    }

    fn progress(&self, row: &BackendRow, now: f64) -> RevealProgress {
        // A text delta can replace an offscreen tail without updating its entity.
        if self.matches_text(row) { self.markdown.progress(now) } else { RevealProgress::default() }
    }

    fn update(&mut self, rows: &TranscriptRows, index: usize) -> bool {
        // The accepted page is immutable. An unchanged allocation and slot prove
        // exact content equality without inspecting text, including during reveal.
        if self.index == index && !self.dirty && (Rc::ptr_eq(&self.rows, rows)
            || (index + 1 < rows.len() && Rc::ptr_eq(&self.rows.base, &rows.base))) {
            self.rows = rows.clone();
            return false;
        }
        self.rows = rows.clone();
        self.index = index;
        self.refresh();
        true
    }
}

pub(super) struct BackendRowView {
    content: BackendRowContent,
    frame: ChatGlassFrame,
    forced: bool,
    animate: bool,
    live: bool,
    now: f64,
    receipts: PaintReceipts,
    open_link: Option<MarkdownLinkAction>,
    measure_only: bool,
    code_toolbar: bool,
    image_root: SharedString,
    selection: Option<TranscriptSelection>,
    oneiron: bool,
}

impl gpui::Render for BackendRowView {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let row = &self.content.rows[self.content.index];
        // render_row supplies fresh frame actions. Park only the parsed content.
        let selection = self.selection.take();
        let open_link = self.open_link.take();
        if row.user && (row.text.is_empty() || !self.content.user_text.is_empty()) {
            return transcript_user(row, self.content.user_text.clone(), self.content.index, selection.as_ref(), &self.frame, self.forced, self.oneiron);
        }
        let body = if self.measure_only {
            self.content.markdown.measure(self.forced, self.code_toolbar)
        } else {
            self.content.markdown.render(self.forced, !row.user && self.animate, self.live, self.now, &self.receipts,
                self.code_toolbar, open_link.as_ref(), selection.as_ref(), self.content.index)
        };
        if row.user {
            return user_bubble(row, body, self.content.index, &self.frame, self.forced, self.oneiron);
        }
        let body = self.content.markdown.images.append(body, &self.image_root, self.measure_only);
        message_body(self.content.index, MessageBodyRole::Assistant, body, &self.frame, self.forced, self.oneiron)
    }
}

/// Lives immediately inside the tracked Div: its prepaint runs after GPUI has
/// measured and clamped the new extent, but before any row/GlassSurface/hitbox
/// has been prepainted. Apply the difference under GPUI's existing scroll mask.
pub(super) struct BackendHistoryRows {
    pub(super) show_metadata: bool,
    pub(super) rows: TranscriptRows,
    pub(super) merge_index: Rc<MergeRowIndex>,
    pub(super) notes: Rc<HashMap<u64, BackendNote>>,
    pub(super) entities: BackendRowEntities,
    pub(super) image_atlas: HistoryImageAtlas,
    pub(super) turn_cards: TurnCardStates,
    pub(super) frame: ChatGlassFrame,
    pub(super) forced: bool,
    pub(super) scroll: BackendScroll,
    pub(super) viewport: Rc<RefCell<HistoryViewport>>,
    pub(super) generation: u64,
    pub(super) blocked: bool,
    pub(super) ready: bool,
    pub(super) context_preview: bool,
    pub(super) markdown_motion: bool,
    pub(super) markdown_now: f64,
    pub(super) markdown_ticking: bool,
    pub(super) markdown_receipts: PaintReceipts,
    pub(super) links: Option<Rc<MarkdownLinkScope>>,
    pub(super) image_root: SharedString,
    pub(super) row_actions: bool,
    pub(super) oneiron: bool,
    pub(super) clearance: Option<Rc<Cell<Pixels>>>,
    pub(super) top_inset: Pixels,
    pub(super) composer_top: Option<Rc<dyn Fn() -> Option<Pixels>>>,
    pub(super) selection: Option<TranscriptSelection>,
    pub(super) link_owner: gpui::WeakEntity<crate::composer_view::MainView>,
}

impl IntoElement for BackendHistoryRows {
    type Element = Self;
    fn into_element(self) -> Self { self }
}

impl BackendHistoryRows {
    fn code_copy_available(&self) -> bool { self.links.is_some() && self.ready && !self.blocked }

    fn animate_reply(&self, window: &Window, cx: &App) -> bool {
        self.markdown_motion && self.ready && !self.blocked && !self.forced
            && window.is_visible() && window.is_window_active() && !cx.reduce_motion()
    }

    fn render_row(&self, index: usize, measure_only: bool, resident: Option<&mut HistoryMeasurements>,
        window: &Window, cx: &mut App) -> AnyElement {
        use gpui::AppContext;
        let row = &self.rows[index];
        let unique_key = row.render_key.filter(|key| self.merge_index.unique(MergeRowKey::Message(*key)).is_some());
        let note = unique_key.and_then(|key| self.notes.get(&key));
        if let Some(BackendNote::ChildActivity(heading)) = note {
            // Widget tool previews and thinking are plain text, with no action ports.
            return div().min_w_0().flex().flex_col().pl(px(16.)).gap(px(4.))
                .text_size(px(17.)).line_height(px(25.)).text_color(ink(self.forced, FOREGROUND))
                .child(div().truncate().font_weight(gpui::FontWeight::SEMIBOLD).child(heading.clone()))
                .when(!row.text.is_empty(), |d| d.child(div().whitespace_normal().child(row.text.clone())))
                .into_any_element();
        }
        let animate = self.animate_reply(window, cx);
        let body = (|| {
            if !row.user && !row.has_body() && (row.turn_time.is_some() || row.turn_files.is_some()) {
                return div().into_any_element(); // Metadata-only fallback, no message bubble.
            }
            let Some(key) = unique_key else {
                // No link or copy actions on rows without an unambiguous private key.
                let search = self.selection.as_ref().filter(|s| !measure_only && s.marks.is_some());
                if plain_user(row) && search.is_some() {
                    return transcript_user(row, row.text.clone().into(), index, search, &self.frame, self.forced, self.oneiron).into_any_element();
                }
                if plain_user(row) {
                    return message(index, true, row.text.clone(), &self.frame, self.forced, self.oneiron).into_any_element();
                }
                let mut markdown = OwnedBlocks::default();
                markdown.update_body(&row.text, row.tool_group.as_ref());
                let body = if measure_only { markdown.measure(self.forced, false) }
                    else { markdown.render(self.forced, false, false, self.markdown_now, &self.markdown_receipts, false, None, search, index) };
                if row.user { return user_bubble(row, body, index, &self.frame, self.forced, self.oneiron).into_any_element(); }
                let body = markdown.images.append(body, &self.image_root, measure_only);
                return message_body(index, MessageBodyRole::Assistant, body, &self.frame, self.forced, self.oneiron).into_any_element();
            };
            // Live rows converge to SDK rows under the same private render key.
            // SDK identity never participates in the cache or Entity key.
            let code_copy = self.code_copy_available();
            let code_toolbar = self.row_actions && !row.user;
            let selection = self.selection.as_ref().filter(|_| !measure_only).cloned();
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
                    view.measure_only = measure_only;
                    view.code_toolbar = code_toolbar;
                    view.image_root = self.image_root.clone();
                    view.selection = selection;
                });
                entity
            } else {
                let entity = cx.new(|_| BackendRowView {
                    image_root: self.image_root.clone(),
                    content: BackendRowContent::new(self.rows.clone(), index), frame: self.frame.clone(), forced: self.forced,
                    animate, live: row.latest_page && row.sdk_id.is_none(), now: self.markdown_now,
                    receipts: self.markdown_receipts.clone(), open_link, measure_only, code_toolbar, selection, oneiron: self.oneiron,
                });
                // A distant anchor needs its height only. Visible and preloaded
                // rows also keep their parsed text and resume previously painted ink.
                if let Some(resident) = resident {
                    if let Some(progress) = resident.evicted.remove(&index) {
                        entity.read(cx).content.markdown.resume(progress);
                    }
                    previous.insert(key, entity.clone());
                }
                entity
            };
            entity.into_any_element()
        })();
        let body = if let Some(&BackendNote::AssistantError(detail)) = note {
            let (reason, advice) = detail.split_once('。').unwrap_or((detail, ""));
            let detail = div().min_w_0().flex().flex_col().gap(px(4.)).py(px(6.)).whitespace_normal()
                .child(div().text_size(px(17.)).line_height(px(24.)).font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(ink(self.forced, 0xff946c)).child(format!("回复失败 · {reason}")))
                .child(div().text_size(px(15.)).line_height(px(22.)).text_color(ink(self.forced, FOREGROUND)).child(advice));
            if !row.has_body() { detail.into_any_element() }
            else { div().min_w_0().flex().flex_col().gap(px(4.)).child(body).child(detail).into_any_element() }
        } else { body };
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
        let controls = turn_file_card::Controls { card: card.clone(), owner: self.link_owner.clone(), enabled,
            immediate: !animate, forced: self.forced, current: Rc::new(move || {
                let viewport = viewport.borrow();
                viewport.generation == generation && viewport.input_enabled && !viewport.edge_pending
                    && states.borrow().get(&key).is_some_and(|(_, state)| Rc::ptr_eq(state, &disclosure))
            }) };
        div().w_full().flex().flex_col().child(body)
            .child(turn_file_card::render(&state, &self.frame, controls)).into_any_element()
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
                    view.content.dirty = !view.content.matches_text(&self.rows[index]);
                    view.content.rows = self.rows.clone();
                    view.content.index = index;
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

const METADATA_HEIGHT: f32 = 14.;

// Paint in the existing gap after the entire row, including any file card.
fn backend_row_metadata(row: &BackendRow, forced: bool, oneiron: bool) -> Option<AnyElement> {
    let text = match (&row.message_time, &row.turn_time) {
        (Some(sent), Some(done)) => format!("{sent} · {done}"),
        (Some(time), None) | (None, Some(time)) => time.clone(),
        (None, None) => return None,
    };
    let inset = px(if oneiron { 24. } else if forced { 50. } else { 18. });
    let line = div().w_full().flex().text_size(px(12.)).line_height(px(METADATA_HEIGHT)).text_color(ink(forced, MUTED));
    let line = if row.user { line.justify_end().pr(inset) } else { line.pl(inset) };
    Some(line.child(div().min_w_0().truncate().child(text)).into_any_element())
}

fn transcript_user(row: &BackendRow, text: SharedString, index: usize, selection: Option<&TranscriptSelection>, frame: &ChatGlassFrame, forced: bool, oneiron: bool) -> Div {
    let text_body = || {
        let text = text.clone();
        if let Some(owner) = selection {
            let leaf = SelectionLeaf::new(owner.clone(), "transcript-user".into(), (index as u64) << 32, forced);
            SelectableLabel::new(text.clone(), gpui::StyledText::new(text), leaf).into_any_element()
        } else { text.into_any_element() }
    };
    user_bubble(row, text_body(), index, frame, forced, oneiron)
}

fn user_bubble(row: &BackendRow, content: impl IntoElement, index: usize, frame: &ChatGlassFrame, forced: bool, oneiron: bool) -> Div {
    let (Some(key), Some(_), Some(images)) = (row.render_key, row.sdk_id.as_ref(), row.user_images.as_ref()) else {
        return message_body(index, MessageBodyRole::User, content, frame, forced, oneiron);
    };
    let body = div().flex().flex_col().min_w(px(0.)).gap(px(7.))
        .when(!row.text.is_empty(), |d| d.child(content))
        .child(history_image_strip::render(key, images, ink(forced, FOREGROUND), forced));
    message_body(index, MessageBodyRole::User, body, frame, forced, oneiron)
}

#[cfg(test)]
pub(super) fn content_row(text: &str, user: bool) -> BackendRow {
    BackendRow { render_key: Some(1), latest_page: true, sdk_id: None, user, text: text.into(),
        message_time: None, turn_time: None, turn_files: None, user_images: None,
        tool_group: None, reasoning_summary: None }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::{BackendHistory, ChatView};

    #[test]
    fn formatted_user_rows_use_the_same_owned_markdown_and_retain_source() {
        let source = "**能量** $E=mc^2$";
        let content = BackendRowContent::new(vec![content_row(source, true)].into(), 0);
        assert!(content.user_text.is_empty());
        assert_eq!(content.rows[0].text, source);
    }

    #[test]
    fn row_content_reuses_exact_snapshot_but_adopts_replacement_and_reordered_slots() {
        const TEXT: &str = "中🌱 immutable user text beyond inline storage";
        let rows: TranscriptRows = vec![content_row(TEXT, true), content_row("other", true)].into();
        let mut content = BackendRowContent::new(rows.clone(), 0);
        let shared = content.user_text.clone();
        assert!(!content.update(&rows, 0));
        assert_eq!(shared.as_ptr(), content.user_text.as_ptr());
        let equal: TranscriptRows = rows.base.to_vec().into();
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
}
