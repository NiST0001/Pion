//! Local history navigation UI. Only native button activation publishes an intent.
use std::{cell::{Cell, RefCell}, collections::HashMap, hash::{DefaultHasher, Hash, Hasher}, rc::Rc, sync::Arc, time::Instant};

use gpui::{App, FocusHandle, IntoElement, RenderOnce, SharedString, Window, canvas, div, prelude::*, px, rgb};
use gpui_base::Button;
use pion_native_dev::history_index::HistoryIndex;
use pion_raytrace_lab::{glass_surface::ChatGlassSurface, ui_material::{UiLight, UiLightShape}};
use pion_ui::{animation::ScalarTransition, scroll::SmoothScroll};

use super::HistoryReadingGesture;
use crate::{chat_view::{ChatGlassFrame, OverlayGlass, overlay_glass_layer}, controls::primary_activation};

const PITCH: f32 = 26.;
const LIMIT: usize = 40;
const GAP: f32 = 6.;
const PREVIEW_HEIGHT: f32 = 112.;
const PREVIEW_WIDTH: f32 = 280.;
// Shared by the transcript layout and its absolute navigation sibling. Keep
// this column reserved while the index loads or the rail is temporarily inert.
pub(crate) const GUTTER_WIDTH: f32 = 60.;
const TRACK_WIDTH: f32 = 48.;
const SLOT_PAD_X: f32 = 1.;
const PREVIEW_LEFT: f32 = GAP + TRACK_WIDTH + GAP;
const MARK_HEIGHT: f32 = 6.;
const MARK_WIDTH: f32 = 18.;
const CURRENT_EXTRA: f32 = 6.;
const HOVER_EXTRA: f32 = 20.;

fn hover_profile(distance: usize) -> f32 {
    [1., 0.44, 0.22, 0.10, 0.04].get(distance).copied().unwrap_or(0.)
}

fn neighbor_profile(active: Option<usize>, index: usize) -> f32 {
    // Only the current mark grows wider. Its light falls off on both sides.
    match active.map(|i| i.abs_diff(index)) {
        Some(1) => 0.18,
        Some(2) => 0.08,
        Some(3) => 0.03,
        _ => 0.,
    }
}

const MAX_SLOT_GAP: f32 = 4.;
// Match controls/corner_lights.rs (linear RGB). Use one existing capsule per mark.
const ORANGE: [f32; 3] = [1., 0.23, 0.025];
const CURRENT_POWER: f32 = 1.65;
const HOVER_POWER: f32 = 0.55;

struct TrackLayout {
    height: f32,
    limit: usize,
    gap: f32,
    top: f32,
}

impl TrackLayout {
    #[cfg(test)]
    fn fit(width: f32, height: f32, count: usize) -> Option<Self> {
        Self::fit_preferences(width, height, count, &Default::default())
    }

    fn fit_preferences(width: f32, height: f32, count: usize, prefs: &pion_native_dev::p7_display::Preferences) -> Option<Self> {
        let available = height - 2. * GAP;
        let wanted_gap = prefs.history_nav_gap.map(|gap| gap.clamp(1., 16.) as f32);
        let maximum = prefs.history_nav_max_visible.map_or(LIMIT, |n| n.clamp(8, 120) as usize);
        let limit = (((available + wanted_gap.unwrap_or(0.)) / (PITCH + wanted_gap.unwrap_or(0.))) as usize).min(maximum).min(count);
        if limit < 2 || width < TRACK_WIDTH { return None; }
        let slots = limit as f32 * PITCH;
        let gaps = (limit - 1) as f32;
        // Spare height makes the rail longer without changing the hit slots
        // or sacrificing visible landmarks in a compact pane.
        let gap = ((available - slots) / gaps).clamp(0., wanted_gap.unwrap_or(MAX_SLOT_GAP));
        let top = ((height - slots - gaps * gap) * 0.5).max(GAP);
        Some(Self { height, limit, gap, top })
    }
}

fn mark_light(mark: ChatGlassSurface, id: u64, power: f32) -> Option<UiLight> {
    let face = mark.surface;
    let stroke = 1.8_f32.min(face.height * 0.5);
    let inset = face.corner_radius.max(stroke);
    if power <= 0. || stroke <= 0. || face.width <= 2. * inset { return None; }
    let y = face.y + face.height * 0.5;
    UiLight {
        id, center: [face.x + inset, y], viewport: [face.viewport_width, face.viewport_height],
        color: ORANGE, power, shape: UiLightShape::Segment { end: [face.x + face.width - inset, y], stroke },
    }.clipped_to(mark.clip)
}

fn mark_face(frame: &ChatGlassFrame, pose: MarkPose, active: bool, forced: bool, selection: u64, entry: &str) -> impl IntoElement + use<> {
    let id = if pose.power > 0. {
        let mut hash = DefaultHasher::new();
        (selection, entry).hash(&mut hash);
        // Separate ephemeral rail lamps from the authored light IDs.
        hash.finish() | (1 << 63)
    } else { 0 };
    // The same prepaint bounds own the glass and its lamp. Only forced colors
    // paint a GPUI face; the normal face leaves the renderer's lamp unobscured.
    frame.history_mark_surface(!forced, |w, h| w.min(h) * 0.5, move |mark| mark_light(mark, id, pose.power))
        .flex_none().w(px(pose.width)).h(px(MARK_HEIGHT)).rounded(px(MARK_HEIGHT * 0.5))
        .when(forced, |face| face.bg(rgb(if active { 0x000000 } else { 0xffffff }))
            .border_1().border_color(rgb(if active { 0xffffff } else { 0x000000 })))
}

pub(crate) fn navigation_slot() -> gpui::Div {
    div().w(px(GUTTER_WIDTH)).flex_none()
}

pub(super) fn transcript_column(content: impl IntoElement) -> gpui::Div {
    // The tracked scroll node measures this direct child's true content height.
    // None of the width-only wrappers may shrink that height to the viewport.
    div().w_full().flex_shrink_0().flex().flex_row().items_start()
        .child(navigation_slot())
        .child(div().flex_1().min_w_0().flex().items_start()
            .child(div().w_full().min_w_0().flex_shrink_0().child(content)))
}

pub(crate) struct Jump {
    pub selection: u64,
    pub ticket: u64,
    pub entry_id: String,
    pub gesture: HistoryReadingGesture,
}

/// Display-only samples. A layout gap carries no new reading authority.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum ActiveEntry {
    Pending,
    SourcePending,
    Measured(Option<String>),
    #[default]
    Retired,
}

#[derive(Clone)]
pub(crate) struct Projection {
    pub selection: u64,
    pub ticket: u64,
    pub display_ticket: u64,
    pub index: Arc<HistoryIndex>,
    pub active: ActiveEntry,
    pub busy: bool,
    pub jump: Rc<RefCell<Option<Jump>>>,
}

impl Projection {
    pub(super) fn same(&self, other: &Self) -> bool {
        (self.selection, self.ticket, self.display_ticket, &self.active, self.busy) ==
            (other.selection, other.ticket, other.display_ticket, &other.active, other.busy)
            && Arc::ptr_eq(&self.index, &other.index) && Rc::ptr_eq(&self.jump, &other.jump)
    }
}

struct Motion {
    from: Instant,
    curve: ScalarTransition,
    displayed: f32,
    target: f32,
}

impl Motion {
    fn new(value: f32, from: Instant) -> Self {
        Self { from, curve: ScalarTransition::new(value), displayed: value, target: value }
    }

    fn sample(&mut self, now: Instant, target: f32, duration: f64, immediate: bool) -> (f32, bool) {
        if immediate {
            *self = Self::new(target, now);
            return (target, false);
        }
        if target != self.target {
            // Reversals start from the last emitted frame, even across a stalled frame.
            *self = Self::new(self.displayed, now);
            self.target = target;
            self.curve.retarget(0., target, duration);
        }
        let t = now.saturating_duration_since(self.from).as_secs_f64();
        self.displayed = self.curve.sample(t);
        (self.displayed, self.curve.active(t))
    }
}

struct MarkMotion {
    hover: Motion,
    current: Motion,
    neighbor: Motion,
}

impl MarkMotion {
    fn new(now: Instant, active: bool) -> Self {
        Self { hover: Motion::new(0., now), neighbor: Motion::new(0., now), current: Motion::new(f32::from(u8::from(active)), now) }
    }

    fn sample(&mut self, now: Instant, target: f32, active: bool, immediate: bool, snap_current: bool) -> (MarkPose, bool) {
        let duration = if target > self.hover.target { 0.12 } else { 0.085 };
        let (hover, hover_moving) = self.hover.sample(now, target, duration, immediate);
        let (current, current_moving) = self.current.sample(now, f32::from(u8::from(active)), 0.14, immediate || snap_current);
        (MarkPose::new(current, hover), hover_moving || current_moving)
    }
}

struct MarkPose {
    width: f32,
    power: f32,
}

impl MarkPose {
    fn new(current: f32, hover: f32) -> Self {
        Self { width: MARK_WIDTH + CURRENT_EXTRA * current + HOVER_EXTRA * hover,
            power: CURRENT_POWER * current + HOVER_POWER * hover }
    }

    fn without_light(mut self) -> Self {
        self.power = 0.;
        self
    }
}

// Pixel offset owns both the clipped marks and their input geometry. Only the
// intersecting slots are materialized, including at most one partial slot.
#[derive(Clone, Copy, PartialEq)]
struct TrackMetrics {
    size: (f32, f32),
    scale: f32,
    stride: f32,
    max_start: usize,
    display_ticket: u64,
}

#[derive(Default)]
struct TrackScroll {
    spring: SmoothScroll,
    last_time: Option<Instant>,
    geometry: Option<TrackMetrics>,
    source: String,
}

impl TrackScroll {
    fn cancel(&mut self) {
        self.spring.cancel();
        self.last_time = None;
    }

    fn sync(&mut self, geometry: TrackMetrics, source: &str, start: usize, now: Instant, immediate: bool) {
        let stride = f64::from(geometry.stride);
        if self.geometry != Some(geometry) || self.source != source {
            self.geometry = Some(geometry);
            self.source = source.into();
            self.spring.set_bounds(0., geometry.max_start as f64 * stride);
            self.spring.jump_to(start as f64 * stride);
            self.last_time = None;
        } else if start != (self.spring.position() / stride).floor() as usize {
            // The reading position moved outside this window. First mount or
            // replacement snaps above; a same-source reveal can glide into view.
            let target = start as f64 * stride;
            if target != self.spring.target() {
                self.spring.cancel();
                self.spring.scroll_by(target - self.spring.position(), immediate);
                self.last_time = self.spring.is_animating().then_some(now);
            }
        }
    }

    fn wheel(&mut self, delta: f32, precise: bool, now: Instant) -> bool {
        let changed = self.spring.scroll_by(-f64::from(delta), precise);
        self.last_time = self.spring.is_animating().then_some(self.last_time.unwrap_or(now));
        changed
    }

    fn advance(&mut self, now: Instant, immediate: bool) {
        if let Some(last) = self.last_time {
            self.spring.advance(now.saturating_duration_since(last).as_secs_f64(), !immediate);
            self.last_time = self.spring.is_animating().then_some(now);
        }
    }

    fn visible(&self, stride: f32, extent: f32, count: usize) -> (usize, usize, f32) {
        let offset = self.spring.position();
        let stride = f64::from(stride);
        let start = (offset / stride).floor() as usize;
        let partial = offset - start as f64 * stride;
        let slots = ((partial + f64::from(extent)) / stride).ceil() as usize;
        (start, (start + slots).min(count), partial as f32)
    }
}

fn group_separator(index: usize, count: usize) -> bool {
    (index + 1) % 5 == 0 && index + 1 < count
}

#[derive(Clone)]
struct Preview {
    ordinal: u64,
    count: usize,
    snippet: String,
    top: f32,
    width: f32,
    height: f32,
    forced: bool,
}

/// Paint after the workspace's Popup closing barrier, alongside the existing
/// menu/dialog overlays. The pane's current prepaint owns position and clip;
/// the card's glyphs stay after the source closing barrier and remain sharp.
pub(super) fn preview_overlay(state: Rc<RefCell<State>>) -> impl IntoElement {
    canvas(move |_, window, cx| {
        let state = state.borrow();
        state.preview_glass.set(None);
        let preview = state.preview.as_ref()?;
        let pane = state.pane_bounds?;
        let clip = pane.intersect(&window.content_mask().bounds);
        if clip.size.width <= px(0.) || clip.size.height <= px(0.) { return None; }
        let mut card = div().relative().w(px(preview.width)).max_h(px(preview.height)).overflow_hidden()
            .rounded(px(6.))
            .when(preview.forced, |card| card.bg(rgb(0x000000)).border_1().border_color(rgb(0xffffff)))
            .when(!preview.forced, |card| card.child(overlay_glass_layer(&state.preview_glass, 6.)))
            .text_color(rgb(0xffffff)).p_3().text_size(px(16.)).line_height(px(24.))
            .child(div().child(format!("第 {} / {} 条", preview.ordinal, preview.count)))
            .child(div().child(preview.snippet.clone())).into_any_element();
        let origin = pane.origin + gpui::point(px(PREVIEW_LEFT), px(preview.top));
        window.with_content_mask(Some(gpui::ContentMask { bounds: clip }), |window| {
            use gpui::AvailableSpace::Definite;
            card.prepaint_as_root(origin, gpui::size(Definite(px(preview.width)), gpui::AvailableSpace::MinContent), window, cx);
        });
        Some((card, clip))
    }, |_, card, window, cx| {
        if let Some((mut card, clip)) = card {
            window.with_content_mask(Some(gpui::ContentMask { bounds: clip }), |window| card.paint(window, cx));
        }
    }).absolute().inset_0().size_full()
}

#[derive(Default)]
pub(super) struct State {
    preferences: pion_native_dev::p7_display::Preferences,
    owner: Option<u64>,
    size: (f32, f32),
    start: Option<usize>,
    count: usize,
    active_entry: Option<String>,
    active_ticket: Option<u64>,
    active_slot: Option<usize>,
    visible: Vec<String>,
    hovered: Option<String>,
    focus: HashMap<String, FocusHandle>,
    motion: HashMap<String, MarkMotion>,
    moving: bool,
    scroll: TrackScroll,
    pane_bounds: Option<gpui::Bounds<gpui::Pixels>>,
    preview: Option<Preview>,
    preview_glass: OverlayGlass,
    preview_allowed: Rc<Cell<bool>>,
}

impl State {
    pub(super) fn preview_allowed(&self) -> Rc<Cell<bool>> { self.preview_allowed.clone() }
    pub(super) fn preview_visible(&self) -> bool { self.preview.is_some() }
    pub(super) fn bind_preview_glass(&mut self, glass: OverlayGlass) { self.preview_glass = glass; }

    fn sample_active(&mut self, ticket: u64, sample: &ActiveEntry, index: &HistoryIndex) -> Option<usize> {
        let entry = match sample {
            ActiveEntry::Pending | ActiveEntry::SourcePending if self.active_ticket == Some(ticket) => self.active_entry.as_deref(),
            ActiveEntry::Measured(entry) => entry.as_deref(),
            _ => None,
        };
        // Fractional scroll frames usually share the same reading witness.
        // Verify the cached slot by identity before scanning a long index.
        let slot = entry.and_then(|id| self.active_slot
            .filter(|&i| index.landmarks.get(i).is_some_and(|m| m.entry_id == id))
            .or_else(|| index.landmarks.iter().position(|m| m.entry_id == id)));
        self.active_slot = slot;
        if let Some(i) = slot {
            self.active_entry.get_or_insert_with(String::new).clone_from(&index.landmarks[i].entry_id);
        } else { self.active_entry = None; }
        self.active_ticket = slot.map(|_| ticket);
        slot
    }

    fn track_layout(&mut self, count: usize) -> Option<TrackLayout> {
        let layout = TrackLayout::fit_preferences(self.size.0, self.size.1, count, &self.preferences);
        if layout.is_none() {
            self.retire();
            self.focus.clear();
        }
        layout
    }

    pub(super) fn reset(&mut self) {
        self.preview_glass.set(None);
        *self = Self { preferences: self.preferences.clone(), preview_glass: self.preview_glass.clone(), preview_allowed: self.preview_allowed.clone(), ..Self::default() };
    }

    pub(super) fn set_preferences(&mut self, preferences: &pion_native_dev::p7_display::Preferences) -> bool {
        if self.preferences == *preferences { return false; }
        self.preferences = preferences.clone();
        self.scroll.cancel();
        self.retire_effects();
        true
    }

    pub(super) fn retire(&mut self) {
        self.scroll.cancel();
        self.retire_effects();
        self.active_entry = None;
        self.active_ticket = None;
        self.active_slot = None;
    }

    pub(super) fn retire_effects(&mut self) {
        self.preview = None;
        self.preview_glass.set(None);
        self.hovered = None;
        self.motion.clear();
        self.moving = false;
    }
}

#[derive(IntoElement)]
pub(crate) struct Rail {
    pub projection: Projection,
    pub(super) state: Rc<RefCell<State>>,
    pub forced: bool,
    pub frame: ChatGlassFrame,
    pub gesture: Rc<dyn Fn(&mut Window, &mut App) -> Option<HistoryReadingGesture>>,
}

impl RenderOnce for Rail {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        self.render_rail(window, cx, |window, cx| window.is_window_active() && window.is_visible()
            && gpui_base::active_focus_trap(window, cx).is_none())
    }
}

impl Rail {
    fn render_rail(self, window: &mut Window, cx: &mut App, window_allows_input: fn(&Window, &App) -> bool) -> gpui::Div {
        let Self { projection, state, forced, frame, gesture } = self;
        let mut model = state.borrow_mut();
        if model.owner != Some(projection.selection) {
            model.reset();
            model.owner = Some(projection.selection);
        }
        model.preview = None;
        model.preview_glass.set(None);
        let (width, _) = model.size;
        // Measure the pane sibling independently of the reading clip and
        // Composer fold. The absolute rail adds no scroll extent.
        let measure = state.clone();
        let root = div().absolute().inset_0()
            .overflow_hidden()
            .child(canvas(move |bounds, window, _| {
                let size = (f32::from(bounds.size.width), f32::from(bounds.size.height));
                let mut model = measure.borrow_mut();
                model.pane_bounds = Some(bounds.intersect(&window.content_mask().bounds));
                if model.size != size {
                    model.size = size;
                    model.scroll.cancel();
                    window.on_next_frame(|window, _| window.refresh());
                }
            }, |_, _, _, _| {}).absolute().inset_0());
        let marks = &projection.index.landmarks;
        let Some(TrackLayout { height, limit, gap, top }) = model.track_layout(marks.len()) else { return root; };
        let overlay = div().absolute().inset_0().overflow_hidden();
        let max_start = marks.len() - limit;
        let previous_active = model.active_entry.clone();
        let active = model.sample_active(projection.display_ticket, &projection.active, &projection.index);
        let mut start = model.start.unwrap_or(max_start).min(max_start);
        if let Some(slot) = active && (model.start.is_none() || previous_active != model.active_entry)
            && (model.start.is_none() || !(start..start + limit).contains(&slot)) {
            start = slot.saturating_sub(limit / 2).min(max_start);
        }
        else if model.start.is_some() && marks.len() > model.count && start >= model.count.saturating_sub(limit) {
            start = max_start;
        }
        let source_pending = projection.active == ActiveEntry::SourcePending;
        let effect_visible = window_allows_input(window, cx);
        let interactive = effect_visible && !projection.busy && !source_pending;
        let immediate = forced || cx.reduce_motion();
        let now = Instant::now();
        let stride = PITCH + gap;
        let extent = limit as f32 * stride - gap;
        let geometry = TrackMetrics { size: model.size, scale: window.scale_factor(), stride, max_start,
            display_ticket: projection.display_ticket };
        model.scroll.sync(geometry, &projection.index.source_revision, start, now, immediate || !interactive);
        if !interactive { model.scroll.cancel(); }
        model.scroll.advance(now, immediate);
        let (start, end, partial) = model.scroll.visible(stride, extent, marks.len());
        model.start = Some(start);
        model.count = marks.len();
        let shown = &marks[start..end];
        let ids: Vec<_> = shown.iter().map(|m| m.entry_id.clone()).collect();
        // Within one visible entry window the position highlight crossfades
        // between the measured marks. Across windows it snaps to real entries.
        let snap_current = model.visible != ids
            || previous_active.as_ref().is_none_or(|id| !ids.contains(id))
            || active.is_none_or(|slot| !(start..end).contains(&slot));
        if model.visible != ids {
            model.hovered = model.hovered.take().filter(|id| ids.contains(id));
            model.motion.retain(|id, _| ids.contains(id));
            model.focus.retain(|id, _| ids.contains(id));
            model.visible = ids;
        }
        if !effect_visible { model.retire_effects(); }
        if !interactive { model.hovered = None; }
        let preview = if interactive {
            shown.iter().position(|m| Some(&m.entry_id) == model.hovered.as_ref()).or_else(|| {
                shown.iter().position(|mark| model.focus.get(&mark.entry_id).is_some_and(|f| f.is_focused(window)))
            })
        } else { None };
        // Sample once for the whole rail on GPUI's frame path.
        let mut moving = model.scroll.spring.is_animating();
        let scroll = state.clone();
        let mut track = div().id("history-preview-rail").absolute().left(px(GAP)).top(px(top))
            .w(px(TRACK_WIDTH)).h(px(extent)).overflow_hidden().occlude()
            .on_scroll(move |event, window, cx| {
                // The track owns wheel hits even while showing a retained index.
                cx.stop_propagation();
                let mut rail = scroll.borrow_mut();
                if !interactive || !window_allows_input(window, cx) {
                    rail.scroll.cancel();
                    return;
                }
                let dy = f32::from(event.delta.pixel_delta(window.line_height()).y);
                if !dy.is_finite() || dy == 0. { return; }
                let precise = crate::controls::precise_scroll(event);
                // A wheel detent keeps the old whole-slot step; high-resolution
                // devices own their exact pixel delta and platform inertia.
                let distance = if precise { dy } else {
                    dy.signum() * (dy.abs() / 36.).round().clamp(1., limit as f32) * stride
                };
                if rail.scroll.wheel(distance, precise || immediate, Instant::now()) {
                    rail.start = Some((rail.scroll.spring.position() / f64::from(stride)).floor() as usize);
                    rail.hovered = None;
                    window.refresh();
                }
            });
        let mut items = div().absolute().top(px(-partial)).left_0().w_full()
            .flex().flex_col().gap(px(gap));
        for (slot, mark) in shown.iter().enumerate() {
            let focus = model.focus.entry(mark.entry_id.clone()).or_insert_with(|| cx.focus_handle().tab_stop(true)).clone();
            let nearby = neighbor_profile(active, start + slot);
            let active = Some(start + slot) == active;
            let pose = if effect_visible {
                let target = preview.map_or(0., |i| hover_profile(i.abs_diff(slot)));
                let motion = model.motion.entry(mark.entry_id.clone()).or_insert_with(|| MarkMotion::new(now, active));
                let (mut pose, animated) = motion.sample(now, target, active, immediate, snap_current);
                let (neighbor, fading) = motion.neighbor.sample(now, nearby, 0.14, immediate || snap_current);
                pose.power += CURRENT_POWER * neighbor;
                moving |= animated || fading;
                if forced { pose.without_light() } else { pose }
            } else {
                MarkPose::new(f32::from(u8::from(active)), 0.).without_light()
            };
            let hover = state.clone();
            let hover_id = mark.entry_id.clone();
            let entry_id = mark.entry_id.clone();
            let sink = projection.jump.clone();
            let guard = gesture.clone();
            let (selection, ticket) = (projection.selection, projection.ticket);
            let label = format!("跳到第 {} 条历史消息{}：{}", mark.ordinal, if active { "（当前）" } else { "" }, mark.snippet);
            items = items.child(div().id(SharedString::from(format!("history-hover-{selection}-{}", mark.entry_id)))
                .relative().flex_none().h(px(PITCH))
                .when(group_separator(start + slot, marks.len()), |row| row.child(
                    // Pure foreground ink: no hitbox, semantics, glass or lamp.
                    div().absolute().left(px(8.)).top(px(PITCH + gap * 0.5 - 0.5))
                        .w(px(32.)).h(px(1.))
                        .bg(rgb(if forced { 0xffffff } else { 0x77736e }))
                ))
                .on_hover(move |over, window, cx| {
                    let mut state = hover.borrow_mut();
                    if state.owner != Some(selection) || !state.visible.contains(&hover_id) { return; }
                    if *over && interactive && window_allows_input(window, cx) && state.hovered.as_ref() != Some(&hover_id) {
                        state.hovered = Some(hover_id.clone());
                        window.refresh();
                    } else if !*over && state.hovered.as_ref() == Some(&hover_id) {
                        state.hovered = None;
                        window.refresh();
                    }
                })
                .child(Button::new(SharedString::from(format!("history-marker-{selection}-{}", mark.entry_id)))
                    .track_focus(&focus).tab_stop(!projection.busy && !source_pending).disabled(projection.busy || source_pending)
                    .accessibility_label(label).justify_start().w_full().h(px(PITCH)).min_h(px(0.)).px(px(SLOT_PAD_X)).py(px(0.))
                    .border_0().bg(gpui::transparent_black())
                    .focus_visible(move |d| d.border_1().border_color(rgb(0xffffff))
                        .bg(if forced { rgb(0x000000) } else { gpui::rgba(0) }))
                    .child(mark_face(&frame, pose, active, forced, selection, &mark.entry_id))
                    .capture_any_mouse_down(|event, window, _| {
                        // Keep the editor's caret/IME on pointer press; Tab still focuses the button.
                        if event.button == gpui::MouseButton::Left { window.prevent_default(); }
                    })
                    .on_click(move |event, window, cx| {
                        if !primary_activation(event) || !window_allows_input(window, cx)
                            || matches!(event, gpui::ClickEvent::Keyboard(_) if !focus.is_focused(window)) { return; }
                        if let Some(gesture) = guard(window, cx) {
                            // A new activation supersedes an intent waiting for the full body.
                            *sink.borrow_mut() = Some(Jump { selection, ticket, entry_id: entry_id.clone(), gesture });
                            cx.stop_propagation();
                            window.refresh();
                        }
                    })));
        }
        if let Some(slot) = preview.filter(|_| model.preview_allowed.get() && width > PREVIEW_LEFT + GAP) {
            let mark = &shown[slot];
            let y = (top + slot as f32 * stride - partial + (PITCH - PREVIEW_HEIGHT) * 0.5)
                .clamp(0., (height - PREVIEW_HEIGHT).max(0.));
            // Root paints this separately, after the Popup closing barrier.
            // Keeping it out of the transcript also keeps its own glyphs sharp.
            model.preview = Some(Preview { ordinal: mark.ordinal, count: marks.len(), snippet: mark.snippet.clone(),
                top: y, width: PREVIEW_WIDTH.min(width - PREVIEW_LEFT - GAP),
                height: PREVIEW_HEIGHT.min(height), forced });
        }
        model.moving = moving;
        if moving {
            let state = Rc::downgrade(&state);
            window.on_next_frame(move |window, cx| {
                let Some(state) = state.upgrade() else { return; };
                let mut state = state.borrow_mut();
                if !window_allows_input(window, cx) {
                    state.scroll.cancel();
                    state.retire_effects();
                } else if state.moving { window.refresh(); }
            });
        }
        track = track.child(items);
        drop(model);
        root.child(overlay.child(track)).child(gpui::deferred(preview_overlay(state)))
    }
}

#[cfg(test)]
mod preview_tests;

#[cfg(test)]
mod tests;
