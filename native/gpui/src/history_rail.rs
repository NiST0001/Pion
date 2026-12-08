//! Local history navigation UI. Only native button activation publishes an intent.
use std::{cell::RefCell, collections::HashMap, hash::{DefaultHasher, Hash, Hasher}, rc::Rc, sync::Arc, time::Instant};

use gpui::{App, FocusHandle, IntoElement, RenderOnce, SharedString, Window, canvas, div, prelude::*, px, rgb};
use gpui_base::Button;
use pion_native_dev::history_index::HistoryIndex;
use pion_raytrace_lab::{glass_surface::ChatGlassSurface, ui_material::{UiLight, UiLightShape}};
use pion_ui::animation::ScalarTransition;

use super::HistoryReadingGesture;
use crate::{chat_view::ChatGlassFrame, controls::primary_activation};

const PITCH: f32 = 26.;
const LIMIT: usize = 40;
const GAP: f32 = 6.;
const PREVIEW_HEIGHT: f32 = 112.;
const PREVIEW_WIDTH: f32 = 280.;
// Shared by the transcript layout and its absolute navigation sibling. Keep
// this column reserved while the index loads or the rail is temporarily inert.
pub(super) const GUTTER_WIDTH: f32 = 60.;
const TRACK_WIDTH: f32 = 48.;
const SLOT_PAD_X: f32 = 6.;
const PREVIEW_LEFT: f32 = GAP + TRACK_WIDTH + GAP;
const MARK_HEIGHT: f32 = 6.;
const MARK_WIDTH: f32 = 18.;
const CURRENT_EXTRA: f32 = 6.;
const HOVER_EXTRA: f32 = 10.;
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
    fn fit(width: f32, height: f32, count: usize) -> Option<Self> {
        let available = height - 2. * GAP;
        let limit = ((available / PITCH) as usize).min(LIMIT).min(count);
        if limit < 2 || width < TRACK_WIDTH { return None; }
        let slots = limit as f32 * PITCH;
        let gaps = (limit - 1) as f32;
        // Spare height makes the rail longer without changing the hit slots
        // or sacrificing visible landmarks in a compact pane.
        let gap = ((available - slots) / gaps).clamp(0., MAX_SLOT_GAP);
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
}

impl MarkMotion {
    fn new(now: Instant, active: bool) -> Self {
        Self { hover: Motion::new(0., now), current: Motion::new(f32::from(u8::from(active)), now) }
    }

    fn sample(&mut self, now: Instant, target: f32, active: bool, immediate: bool, snap_current: bool) -> (MarkPose, bool) {
        let duration = if target > self.hover.target { 0.12 } else { 0.18 };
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

#[derive(Default)]
pub(super) struct State {
    owner: Option<u64>,
    size: (f32, f32),
    start: Option<usize>,
    count: usize,
    active_entry: Option<String>,
    active_ticket: Option<u64>,
    visible: Vec<String>,
    hovered: Option<String>,
    focus: HashMap<String, FocusHandle>,
    motion: HashMap<String, MarkMotion>,
    moving: bool,
}

impl State {
    fn sample_active(&mut self, ticket: u64, sample: &ActiveEntry, index: &HistoryIndex) -> Option<usize> {
        let entry = match sample {
            ActiveEntry::Pending | ActiveEntry::SourcePending if self.active_ticket == Some(ticket) => self.active_entry.as_deref(),
            ActiveEntry::Measured(entry) => entry.as_deref(),
            _ => None,
        };
        let slot = entry.and_then(|id| index.landmarks.iter().position(|mark| mark.entry_id == id));
        if let Some(i) = slot {
            self.active_entry.get_or_insert_with(String::new).clone_from(&index.landmarks[i].entry_id);
        } else { self.active_entry = None; }
        self.active_ticket = slot.map(|_| ticket);
        slot
    }

    fn track_layout(&mut self, count: usize) -> Option<TrackLayout> {
        let layout = TrackLayout::fit(self.size.0, self.size.1, count);
        if layout.is_none() {
            self.retire();
            self.focus.clear();
        }
        layout
    }

    pub(super) fn retire(&mut self) {
        self.retire_effects();
        self.active_entry = None;
        self.active_ticket = None;
    }

    pub(super) fn retire_effects(&mut self) {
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
            *model = State { owner: Some(projection.selection), ..State::default() };
        }
        let (width, _) = model.size;
        // Measure the pane sibling independently of the reading clip and
        // Composer fold. The absolute rail adds no scroll extent.
        let measure = state.clone();
        let root = div().absolute().inset_0()
            .overflow_hidden()
            .child(canvas(move |bounds, window, _| {
                let size = (f32::from(bounds.size.width), f32::from(bounds.size.height));
                let mut model = measure.borrow_mut();
                if model.size != size {
                    model.size = size;
                    window.on_next_frame(|window, _| window.refresh());
                }
            }, |_, _, _, _| {}).absolute().inset_0());
        let marks = &projection.index.landmarks;
        let Some(TrackLayout { height, limit, gap, top }) = model.track_layout(marks.len()) else { return root; };
        let mut overlay = div().absolute().inset_0().overflow_hidden();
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
        model.start = Some(start);
        model.count = marks.len();
        let shown = &marks[start..start + limit];
        let ids: Vec<_> = shown.iter().map(|m| m.entry_id.clone()).collect();
        // Within one visible entry window the position highlight crossfades
        // between the measured marks. Across windows it snaps to real entries.
        let snap_current = model.visible != ids
            || previous_active.as_ref().is_none_or(|id| !ids.contains(id))
            || active.is_none_or(|slot| !(start..start + limit).contains(&slot));
        if model.visible != ids {
            model.retire_effects();
            model.focus.retain(|id, _| ids.contains(id));
            model.visible = ids;
        }
        let source_pending = projection.active == ActiveEntry::SourcePending;
        let effect_visible = window_allows_input(window, cx);
        let interactive = effect_visible && !projection.busy && !source_pending;
        if !effect_visible || projection.busy && !source_pending { model.retire_effects(); }
        if !interactive { model.hovered = None; }
        let preview = if interactive {
            shown.iter().position(|m| Some(&m.entry_id) == model.hovered.as_ref()).or_else(|| {
                shown.iter().position(|mark| model.focus.get(&mark.entry_id).is_some_and(|f| f.is_focused(window)))
            })
        } else { None };
        let immediate = forced || cx.reduce_motion();
        // Sample once for the whole rail on GPUI's frame path.
        let now = Instant::now();
        let mut moving = false;
        let scroll = state.clone();
        let mut track = div().id("history-preview-rail").absolute().left(px(GAP)).top(px(top))
            .w(px(TRACK_WIDTH)).flex().flex_col().gap(px(gap)).occlude()
            .on_scroll(move |event, window, cx| {
                // The track owns wheel hits even while showing a retained index.
                cx.stop_propagation();
                if !interactive || !window_allows_input(window, cx) { return; }
                let dy = f32::from(event.delta.pixel_delta(window.line_height()).y);
                if !dy.is_finite() || dy == 0. { return; }
                let mut rail = scroll.borrow_mut();
                let current = rail.start.unwrap_or(max_start).min(max_start);
                let steps = ((dy.abs() / 36.).round() as usize).clamp(1, limit);
                let next = if dy > 0. { current.saturating_sub(steps) } else { (current + steps).min(max_start) };
                if current != next {
                    rail.start = Some(next);
                    rail.hovered = None;
                    window.refresh();
                }
            });
        for (slot, mark) in shown.iter().enumerate() {
            let focus = model.focus.entry(mark.entry_id.clone()).or_insert_with(|| cx.focus_handle().tab_stop(true)).clone();
            let active = Some(start + slot) == active;
            let pose = if interactive || source_pending && effect_visible {
                let distance = preview.map(|i| i.abs_diff(slot)).unwrap_or(5) as f32;
                let target = if distance < 5. { (-0.78 * distance).exp() * (1. - distance / 5.).sqrt() } else { 0. };
                let motion = model.motion.entry(mark.entry_id.clone()).or_insert_with(|| MarkMotion::new(now, active));
                let (pose, animated) = motion.sample(now, target, active, immediate, snap_current);
                moving |= animated;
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
            track = track.child(div().id(SharedString::from(format!("history-hover-{selection}-{}", mark.entry_id)))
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
                    .accessibility_label(label).w_full().h(px(PITCH)).min_h(px(0.)).px(px(SLOT_PAD_X)).py(px(0.))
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
        if let Some(slot) = preview.filter(|_| width > PREVIEW_LEFT + GAP) {
            let mark = &shown[slot];
            let y = (top + slot as f32 * (PITCH + gap) + (PITCH - PREVIEW_HEIGHT) * 0.5)
                .clamp(0., (height - PREVIEW_HEIGHT).max(0.));
            // The hover card borrows body space only while visible. The
            // transparent overlay carries no occlusion or wheel handler.
            overlay = overlay.child(div().absolute().top(px(y)).left(px(PREVIEW_LEFT))
                .w(px(PREVIEW_WIDTH.min(width - PREVIEW_LEFT - GAP)))
                .min_w_0().max_h(px(PREVIEW_HEIGHT.min(height))).overflow_hidden()
                .rounded(px(6.)).when(forced, |card| card.bg(rgb(0x000000)).border_1().border_color(rgb(0xffffff)))
                .when(!forced, |card| card.child(crate::controls::content_glass::surface(
                    crate::controls::content_glass::SurfaceLevel::Raised, 6.)))
                .text_color(rgb(0xffffff)).p_3().text_size(px(16.)).line_height(px(24.))
                .child(div().child(format!("第 {} / {} 条", mark.ordinal, marks.len())))
                .child(div().child(mark.snippet.clone())));
        }
        model.moving = moving;
        if moving {
            let state = Rc::downgrade(&state);
            window.on_next_frame(move |window, _| {
                if window.is_visible() && window.is_window_active()
                    && state.upgrade().is_some_and(|state| state.borrow().moving) { window.refresh(); }
            });
        }
        root.child(overlay.child(track))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transcript_width_wrapper_retains_content_height_for_scrolling() {
        let mut column = transcript_column(div());
        assert_eq!(column.style().flex_shrink, Some(0.));
    }

    #[test]
    fn rail_uses_spare_vertical_room_without_expanding_its_hit_slots_or_gutter() {
        assert_eq!(GUTTER_WIDTH, 60.);
        assert_eq!(GAP + TRACK_WIDTH + GAP, GUTTER_WIDTH);
        assert_eq!(PREVIEW_LEFT, GUTTER_WIDTH);
        // The brightest and widest face leaves room for keyboard focus.
        assert_eq!(MarkPose::new(1., 1.).width + 2. * (SLOT_PAD_X + 1.), TRACK_WIDTH);
        let compact = TrackLayout::fit(96., 90., 9).unwrap();
        assert_eq!((compact.height, compact.limit, compact.gap, compact.top), (90., 3, 0., GAP));
        let roomy = TrackLayout::fit(96., 120., 3).unwrap();
        assert_eq!((roomy.limit, roomy.gap), (3, 4.));
        assert_eq!(roomy.top + 3. * PITCH + 2. * roomy.gap, roomy.height - roomy.top);
        assert!(TrackLayout::fit(96., 63., 9).is_none());
    }

    #[test]
    fn pending_reading_preserves_current_light_and_reversal_within_its_index() {
        use pion_native_dev::history_index::Landmark;
        use std::time::Duration;
        let mut index = HistoryIndex {
            landmarks: ["a", "b"].into_iter().enumerate().map(|(i, id)| Landmark {
                entry_id: id.into(), entry_index: i as u64, ordinal: i as u64 + 1, snippet: String::new(), message_timestamp: None,
            }).collect(),
            total: 2, leaf_id: None, source_revision: "fixture".into(),
        };
        let mut state = State::default();
        assert_eq!(state.sample_active(1, &ActiveEntry::Measured(Some("a".into())), &index), Some(0));
        for _ in 0..4 { assert_eq!(state.sample_active(1, &ActiveEntry::Pending, &index), Some(0)); }
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut a = MarkMotion::new(start, true);
        let mut b = MarkMotion::new(start, false);
        assert_eq!(state.sample_active(1, &ActiveEntry::Measured(Some("b".into())), &index), Some(1));
        a.sample(at(0), 0., false, false, false);
        b.sample(at(0), 0., true, false, false);
        a.sample(at(64), 0., false, false, false);
        b.sample(at(64), 0., true, false, false);
        assert_eq!(state.sample_active(1, &ActiveEntry::Pending, &index), Some(1));
        assert_eq!(state.sample_active(1, &ActiveEntry::SourcePending, &index), Some(1));
        let (a_shown, _) = a.sample(at(90), 0., false, false, false);
        let (b_shown, _) = b.sample(at(90), 0., true, false, false);
        assert!(a_shown.power > 0. && b_shown.power > 0.);
        assert!((a_shown.power + b_shown.power - CURRENT_POWER).abs() < 0.001);
        assert_eq!(state.sample_active(1, &ActiveEntry::Measured(Some("a".into())), &index), Some(0));
        let (a_reversed, _) = a.sample(at(95), 0., true, false, false);
        let (b_reversed, _) = b.sample(at(95), 0., false, false, false);
        assert_eq!((a_reversed.width, a_reversed.power), (a_shown.width, a_shown.power));
        assert_eq!((b_reversed.width, b_reversed.power), (b_shown.width, b_shown.power));
        assert!(!a.sample(at(300), 0., true, false, false).1);
        assert!(!b.sample(at(300), 0., false, false, false).1);
        assert_eq!(state.sample_active(2, &ActiveEntry::SourcePending, &index), None, "new index has no display receipt");
        state.sample_active(2, &ActiveEntry::Measured(Some("a".into())), &index);
        Arc::make_mut(&mut index.landmarks)[0].entry_id = "replacement".into();
        assert_eq!(state.sample_active(2, &ActiveEntry::Pending, &index), None, "removed landmarks retire");
        state.sample_active(2, &ActiveEntry::Measured(Some("b".into())), &index);
        assert_eq!(state.sample_active(2, &ActiveEntry::Measured(None), &index), None);
        state.sample_active(2, &ActiveEntry::Measured(Some("b".into())), &index);
        assert_eq!(state.sample_active(2, &ActiveEntry::Retired, &index), None);
        assert_eq!(state.sample_active(2, &ActiveEntry::Pending, &index), None);
        state.sample_active(2, &ActiveEntry::Measured(Some("b".into())), &index);
        state.size = (96., 40.);
        assert!(state.track_layout(2).is_none());
        state.size = (96., 100.);
        assert!(state.track_layout(2).is_some());
        assert_eq!(state.sample_active(2, &ActiveEntry::Pending, &index), None, "hidden controls retire their display receipt");
        state.sample_active(2, &ActiveEntry::Measured(Some("b".into())), &index);
        state.retire();
        assert_eq!(state.sample_active(2, &ActiveEntry::Pending, &index), None, "host retirement also clears the position");
    }

    #[test]
    fn finite_lamp_shares_the_actual_glass_clip() {
        use pion_raytrace_lab::glass_surface::GlassSurface;
        let surface = GlassSurface { x: 18., y: 10., width: 24., height: 6.,
            viewport_width: 96., viewport_height: 100., corner_radius: 3. };
        let clip = [25., 0., 96., 13.];
        let mark = ChatGlassSurface { surface, clip };
        let light = mark_light(mark, 7, CURRENT_POWER).unwrap();
        assert_eq!(light.center, [21., 13.]);
        assert_eq!(light.color, ORANGE);
        assert_eq!(light.shape, UiLightShape::ClippedSegment {
            end: [39., 13.], stroke: 1.8, faded: false, clip,
        });
        assert!(mark_light(mark, 7, 0.).is_none());
        assert!(mark_light(ChatGlassSurface { surface, clip: [0., 0., 96., 12.] }, 7, CURRENT_POWER).is_none());
    }

    #[test]
    fn hover_and_current_resume_from_displayed_power_on_reversal() {
        use std::time::Duration;
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut motion = MarkMotion::new(start, false);
        let (dark, _) = motion.sample(at(0), 1., true, false, false);
        let (shown, moving) = motion.sample(at(64), 1., true, false, false);
        assert!(moving && dark.power == 0. && shown.power > 0. && shown.power < CURRENT_POWER + HOVER_POWER);
        let (reversed, moving) = motion.sample(at(95), 0., false, false, false);
        assert!(moving);
        assert_eq!((reversed.power, reversed.width), (shown.power, shown.width));
        let (dark, moving) = motion.sample(at(280), 0., false, false, false);
        assert!(!moving && dark.power == 0.);
        let (static_pose, moving) = motion.sample(at(281), 0., true, true, false);
        assert!(!moving && static_pose.power == CURRENT_POWER);
        assert_eq!(static_pose.without_light().width, MARK_WIDTH + CURRENT_EXTRA);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn rail_paints_clipped_marks_and_owns_pointer_input_without_stealing_focus() {
        use crate::chat_view::ChatFrameState;
        use gpui::{MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput, ScrollDelta, ScrollEvent, ScrollHandle,
            WindowBounds, WindowOptions, bounds, point, size};
        use pion_native_dev::history_index::Landmark;
        use std::cell::Cell;

        struct Probe {
            frame: ChatFrameState,
            state: Rc<RefCell<State>>,
            jump: Rc<RefCell<Option<Jump>>>,
            gesture: Rc<Cell<Option<HistoryReadingGesture>>>,
            editor_focus: FocusHandle,
            transcript: ScrollHandle,
            pending: bool,
        }
        impl gpui::Render for Probe {
            fn render(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
                let frame = ChatGlassFrame::new(true);
                let index = Arc::new(HistoryIndex {
                    landmarks: (1..=4).map(|i| Landmark {
                        entry_id: i.to_string(), entry_index: i - 1, ordinal: i,
                        snippet: String::new(), message_timestamp: None,
                    }).collect(),
                    total: 4, leaf_id: None, source_revision: "fixture".into(),
                });
                let active = if self.pending { ActiveEntry::SourcePending } else { ActiveEntry::Measured(Some("2".into())) };
                let projection = Projection { selection: 1, ticket: 2, display_ticket: 1, index, active,
                    busy: self.pending, jump: self.jump.clone() };
                let gesture = self.gesture.clone();
                let rail = Rail { projection, state: self.state.clone(), forced: false, frame: frame.clone(),
                    gesture: Rc::new(move |_, _| gesture.get()) };
                // Headless has no active/visible platform window; synthesize only that gate.
                let rail = rail.render_rail(window, cx, |_, _| true);
                // Clip through the second face and exclude the third entirely.
                let pane = div().w(px(96.)).h(px(50.)).overflow_hidden()
                    .child(div().absolute().size_full().id("rail-probe-transcript").track_focus(&self.editor_focus)
                        .overflow_y_scroll().track_scroll(&self.transcript).child(div().h(px(200.)).flex_none()))
                    .child(div().absolute().top_0().left_0().w(px(96.)).h(px(100.)).child(rail));
                frame.finish(div().size_full().child(pane), self.frame.clone())
            }
        }

        gpui_platform::headless().run(|cx| {
            gpui_base::init(cx);
            let snapshot = ChatFrameState::default();
            let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds(
                point(px(0.), px(0.)), size(px(400.), px(300.)),
            ))), ..Default::default() };
            let win = cx.open_window(options, |_, cx| cx.new(|cx| Probe {
                frame: snapshot.clone(), state: Rc::new(RefCell::new(State {
                    owner: Some(1), size: (96., 100.), ..State::default()
                })), jump: Default::default(), gesture: Rc::new(Cell::new(Some(HistoryReadingGesture::default()))),
                editor_focus: cx.focus_handle(), transcript: ScrollHandle::new(), pending: false,
            })).unwrap();
            gpui::AnyWindowHandle::from(win).update(cx, |root, window, cx| {
                let view = root.downcast::<Probe>().ok().unwrap();
                let (editor, jump, gesture, state, transcript) = {
                    let probe = view.read(cx);
                    (probe.editor_focus.clone(), probe.jump.clone(), probe.gesture.clone(), probe.state.clone(), probe.transcript.clone())
                };
                let (first, second) = {
                    let snapshot = snapshot.borrow();
                    assert!(snapshot.glass.is_empty(), "the rail has no shared backing");
                    let [first, second] = snapshot.history_marks.as_slice() else { panic!("expected two visible faces"); };
                    assert_eq!((first.surface.width, second.surface.width), (18., 24.));
                    for mark in [first, second] {
                        assert_eq!((mark.surface.height, mark.surface.corner_radius), (6., 3.));
                        assert_eq!(mark.surface.x + mark.surface.width * 0.5, GAP + TRACK_WIDTH * 0.5);
                        assert_eq!(mark.clip, [0., 0., 96., 50.]);
                    }
                    assert_eq!(second.surface.y - first.surface.y, PITCH + MAX_SLOT_GAP);
                    assert!(second.surface.y < 50. && second.surface.y + second.surface.height > 50.);
                    (point(px(30.), px(first.surface.y + 3.)), point(px(30.), px(second.surface.y - 3.)))
                };
                let click = |position, window: &mut Window, cx: &mut App| {
                    let down = window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent {
                        button: MouseButton::Left, position, click_count: 1, ..Default::default()
                    }), cx);
                    assert!(down.default_prevented);
                    assert!(editor.is_focused(window));
                    window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent {
                        button: MouseButton::Left, position, click_count: 1, ..Default::default()
                    }), cx);
                };
                editor.focus(window, cx);
                let current_jump = || jump.borrow().as_ref().map(|j| (j.selection, j.ticket, j.entry_id.clone(), j.gesture));
                click(first, window, cx);
                assert_eq!(current_jump().unwrap().2, "1");
                let newer = HistoryReadingGesture { scope: 3, generation: 2 };
                gesture.set(Some(newer));
                click(second, window, cx);
                assert_eq!(current_jump(), Some((1, 2, "2".into(), newer)), "last explicit activation replaces the waiting jump");
                gesture.set(None);
                click(first, window, cx);
                assert_eq!(current_jump(), Some((1, 2, "2".into(), newer)), "a rejected activation leaves the slot alone");

                let wheel = |position, window: &mut Window, cx: &mut App| window.dispatch_event(PlatformInput::Scroll(ScrollEvent {
                    position, delta: ScrollDelta::Pixels(point(px(0.), px(-36.))), ..Default::default()
                }), cx).propagate;
                let draw = |window: &mut Window, cx: &mut App| {
                    window.refresh();
                    window.draw(cx).clear(cx);
                };
                view.update(cx, |probe, _| probe.pending = true);
                draw(window, cx);
                assert_eq!(snapshot.borrow().history_marks[1].surface.width, 24., "retained current mark stays visible");
                assert!(!wheel(first, window, cx));
                assert_eq!(state.borrow().start, Some(0));
                assert_eq!(transcript.offset().y, px(0.));
                view.update(cx, |probe, _| probe.pending = false);
                draw(window, cx);
                assert!(!wheel(first, window, cx));
                assert_eq!(state.borrow().start, Some(1));
                assert_eq!(transcript.offset().y, px(0.));
                wheel(point(px(80.), first.y), window, cx);
                assert!(transcript.offset().y < px(0.), "wheel outside the track still reaches the transcript");
            }).unwrap();            cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
        });
    }
}
