//! Local history navigation UI. Only native button activation publishes an intent.
use std::{cell::RefCell, collections::HashMap, rc::Rc, sync::Arc, time::Instant};

use gpui::{App, FocusHandle, IntoElement, RenderOnce, SharedString, Window, canvas, div, prelude::*, px, rgb, rgba};
use gpui_base::Button;
use pion_native_dev::history_index::HistoryIndex;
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
const GUTTER_WIDTH: f32 = 60.;
const TRACK_WIDTH: f32 = 48.;
const PREVIEW_LEFT: f32 = GAP + TRACK_WIDTH + GAP;

pub(super) fn transcript_column(content: impl IntoElement) -> gpui::Div {
    // The tracked scroll node measures this direct child's true content height.
    // None of the width-only wrappers may shrink that height to the viewport.
    div().w_full().flex_shrink_0().flex().flex_row().items_start()
        .child(div().w(px(GUTTER_WIDTH)).flex_shrink_0())
        .child(div().flex_1().min_w_0().flex().items_start().justify_start()
            .child(div().w_full().max_w(px(840.)).min_w_0().flex_shrink_0().child(content)))
}

pub(crate) struct Jump {
    pub selection: u64,
    pub ticket: u64,
    pub entry_id: String,
    pub gesture: HistoryReadingGesture,
}

#[derive(Clone)]
pub(crate) struct Projection {
    pub selection: u64,
    pub ticket: u64,
    pub index: Arc<HistoryIndex>,
    pub active: Option<String>,
    pub busy: bool,
    pub jump: Rc<RefCell<Option<Jump>>>,
}

impl Projection {
    pub(super) fn same(&self, other: &Self) -> bool {
        (self.selection, self.ticket, &self.active, self.busy) ==
            (other.selection, other.ticket, &other.active, other.busy)
            && Rc::ptr_eq(&self.jump, &other.jump)
    }
}

struct Motion {
    from: Instant,
    value: ScalarTransition,
    target: f32,
}

impl Motion {
    fn new(value: f32, from: Instant) -> Self {
        Self { from, value: ScalarTransition::new(value), target: value }
    }

    fn sample(&mut self, now: Instant, target: f32, duration: f64, immediate: bool) -> (f32, bool) {
        let t = now.duration_since(self.from).as_secs_f64();
        if target != self.target || immediate {
            self.target = target;
            self.value.retarget(t, target, if immediate { 0. } else { duration });
        }
        (self.value.sample(t), self.value.active(t))
    }
}

#[derive(Default)]
pub(super) struct State {
    owner: Option<u64>,
    size: (f32, f32),
    start: Option<usize>,
    count: usize,
    active_entry: Option<String>,
    visible: Vec<String>,
    hovered: Option<String>,
    focus: HashMap<String, FocusHandle>,
    wave: HashMap<String, Motion>,
    indicator: Option<Motion>,
}

#[derive(IntoElement)]
pub(super) struct Rail {
    pub projection: Projection,
    pub state: Rc<RefCell<State>>,
    pub forced: bool,
    pub frame: ChatGlassFrame,
    pub gesture: Rc<dyn Fn(&mut Window, &mut App) -> Option<HistoryReadingGesture>>,
}

impl RenderOnce for Rail {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self { projection, state, forced, frame, gesture } = self;
        let mut model = state.borrow_mut();
        if model.owner != Some(projection.selection) {
            *model = State { owner: Some(projection.selection), ..State::default() };
        }
        let (width, height) = model.size;
        // Absolute sibling of the transcript scroller. Measurement is local to
        // the overlay and never contributes to the transcript's scroll extent.
        let measure = state.clone();
        let mut overlay = div().absolute().left(px(0.)).top(px(0.)).bottom(px(0.))
            .w_full().overflow_hidden()
            .child(canvas(move |bounds, window, _| {
                let size = (f32::from(bounds.size.width), f32::from(bounds.size.height));
                let mut model = measure.borrow_mut();
                if model.size != size {
                    model.size = size;
                    window.on_next_frame(|window, _| window.refresh());
                }
            }, |_, _, _, _| {}).absolute().inset_0());
        let marks = &projection.index.landmarks;
        let limit = (((height - GAP * 2.) / PITCH).floor() as usize).min(LIMIT).min(marks.len());
        if limit < 2 || width < TRACK_WIDTH {
            model.hovered = None;
            model.wave.clear();
            model.indicator = None;
            model.focus.clear();
            return overlay;
        }
        let max_start = marks.len() - limit;
        let active = projection.active.as_ref().and_then(|id| marks.iter().position(|m| &m.entry_id == id));
        let mut start = model.start.unwrap_or(max_start).min(max_start);
        if let Some(slot) = active && (model.start.is_none() || model.active_entry != projection.active)
            && (model.start.is_none() || !(start..start + limit).contains(&slot)) {
            start = slot.saturating_sub(limit / 2).min(max_start);
        }
        else if model.start.is_some() && marks.len() > model.count && start >= model.count.saturating_sub(limit) {
            start = max_start;
        }
        model.start = Some(start);
        model.count = marks.len();
        model.active_entry.clone_from(&projection.active);
        let shown = &marks[start..start + limit];
        let ids: Vec<_> = shown.iter().map(|m| m.entry_id.clone()).collect();
        if model.visible != ids {
            model.hovered = None;
            model.indicator = None;
            model.focus.retain(|id, _| ids.contains(id));
            model.wave.retain(|id, _| ids.contains(id));
            model.visible = ids;
        }
        let interactive = window.is_window_active() && window.is_visible();
        if !interactive { model.hovered = None; model.wave.clear(); model.indicator = None; }
        let preview = if interactive {
            shown.iter().position(|m| Some(&m.entry_id) == model.hovered.as_ref()).or_else(|| {
                shown.iter().position(|mark| model.focus.get(&mark.entry_id).is_some_and(|f| f.is_focused(window)))
            })
        } else { None };
        let immediate = forced || cx.reduce_motion() || !interactive;
        let now = Instant::now();
        let mut moving = false;
        let top = ((height - limit as f32 * PITCH) * 0.5).max(GAP);
        let scroll = state.clone();
        let mut track = div().id("history-preview-rail").absolute().left(px(GAP)).top(px(top))
            .w(px(TRACK_WIDTH)).rounded(px(TRACK_WIDTH * 0.5)).flex().flex_col().occlude()
            .when(forced, |track| track.bg(rgb(0x000000)).border_1().border_color(rgb(0xffffff)))
            .when(!forced, |track| track.child(frame.surface(|w, h| w.min(h) * 0.5)))
            .on_scroll(move |event, window, cx| {
                let dy = f32::from(event.delta.pixel_delta(window.line_height()).y);
                if !window.is_window_active() || !dy.is_finite() || dy == 0. { return; }
                cx.stop_propagation();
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
            let distance = preview.map(|i| i.abs_diff(slot)).unwrap_or(5) as f32;
            let target = if distance < 5. { (-0.78 * distance).exp() * (1. - distance / 5.).sqrt() } else { 0. };
            let wave = model.wave.entry(mark.entry_id.clone()).or_insert_with(|| Motion::new(0., now));
            let duration = if target > wave.target { 0.12 } else { 0.18 };
            let (gain, animated) = wave.sample(now, target, duration, immediate);
            moving |= animated;
            let hover = state.clone();
            let hover_id = mark.entry_id.clone();
            let entry_id = mark.entry_id.clone();
            let sink = projection.jump.clone();
            let guard = gesture.clone();
            let (selection, ticket) = (projection.selection, projection.ticket);
            let active = Some(start + slot) == active;
            let label = format!("跳到第 {} 条历史消息{}：{}", mark.ordinal, if active { "（当前）" } else { "" }, mark.snippet);
            let bar = div().h(px(6.)).w(px(12. + gain * 20.)).rounded(px(3.))
                .bg(if forced { rgb(0xffffff) } else { rgba(0xffffff70).blend(rgba(0xffffff00 | ((gain * 120.) as u32))) });
            track = track.child(div().id(SharedString::from(format!("history-hover-{selection}-{}", mark.entry_id)))
                .on_hover(move |over, window, _| {
                    let mut state = hover.borrow_mut();
                    if *over && window.is_window_active() && state.hovered.as_ref() != Some(&hover_id) {
                        state.hovered = Some(hover_id.clone());
                        window.refresh();
                    } else if !*over && state.hovered.as_ref() == Some(&hover_id) {
                        state.hovered = None;
                        window.refresh();
                    }
                })
                .child(Button::new(SharedString::from(format!("history-marker-{selection}-{}", mark.entry_id)))
                    .track_focus(&focus).tab_stop(!projection.busy).disabled(projection.busy)
                    .accessibility_label(label).w_full().h(px(PITCH)).min_h(px(0.)).px(px(6.)).py(px(0.))
                    .border_1().border_color(gpui::transparent_black()).focus_visible(|d| d.border_color(rgb(0xffffff)))
                    .child(bar).on_click(move |event, window, cx| {
                        if !primary_activation(event) || !window.is_window_active() || !window.is_visible()
                            || matches!(event, gpui::ClickEvent::Keyboard(_) if !focus.is_focused(window)) { return; }
                        if let Some(gesture) = guard(window, cx) {
                            sink.borrow_mut().get_or_insert_with(|| Jump { selection, ticket, entry_id: entry_id.clone(), gesture });
                            cx.stop_propagation();
                            window.refresh();
                        }
                    })));
        }
        if let Some(slot) = active.filter(|slot| (start..start + limit).contains(slot)) {
            let goal = (slot - start) as f32 * PITCH;
            let (y, animated) = model.indicator.get_or_insert_with(|| Motion::new(goal, now)).sample(now, goal, 0.14, immediate);
            moving |= animated;
            // A separate visual layer has no hitbox. Slot moves snap when the
            // visible SDK ID window changes, including rail-only wheel browsing.
            track = track.child(div().absolute().right(px(4.)).top(px(y + 10.))
                .h(px(6.)).w(px(8.)).rounded(px(3.)).bg(rgb(if forced { 0xffffff } else { 0x8dd8ff })));
        } else { model.indicator = None; }
        if let Some(slot) = preview.filter(|_| width > PREVIEW_LEFT + GAP) {
            let mark = &shown[slot];
            let y = (top + (slot as f32 + 0.5) * PITCH - PREVIEW_HEIGHT * 0.5).clamp(0., (height - PREVIEW_HEIGHT).max(0.));
            // The hover card borrows body space only while visible. The
            // transparent overlay carries no occlusion or wheel handler.
            overlay = overlay.child(div().absolute().top(px(y)).left(px(PREVIEW_LEFT))
                .w(px(PREVIEW_WIDTH.min(width - PREVIEW_LEFT - GAP)))
                .min_w_0().max_h(px(PREVIEW_HEIGHT.min(height))).overflow_hidden()
                .rounded(px(6.)).border_1().border_color(rgb(if forced { 0xffffff } else { 0x596c79 }))
                .bg(rgb(if forced { 0x000000 } else { 0x23303a })).text_color(rgb(0xffffff)).p_3().text_size(px(16.)).line_height(px(24.))
                .child(div().child(format!("第 {} / {} 条", mark.ordinal, marks.len())))
                .child(div().child(mark.snippet.clone())));
        }
        if moving { window.on_next_frame(|window, _| window.refresh()); }
        overlay.child(track)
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
    fn doubled_track_keeps_a_compact_independent_preview_gutter() {
        assert_eq!(PITCH, 26.);
        assert_eq!(TRACK_WIDTH, 48.);
        assert!((48. ..=64.).contains(&GUTTER_WIDTH));
        assert_eq!(GAP + TRACK_WIDTH + GAP, GUTTER_WIDTH);
        assert_eq!(PREVIEW_LEFT, GUTTER_WIDTH);
        assert!(PREVIEW_WIDTH > GUTTER_WIDTH);
    }
}
