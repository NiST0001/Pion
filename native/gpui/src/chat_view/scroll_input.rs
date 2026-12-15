//! Transcript and status scrolling, including physical input and editor handoff.
use super::*;

pub(super) fn scroll_region(id: &'static str, handle: &ScrollHandle, blocked: bool, content: impl IntoElement) -> Div {
    scroll_region_with_reading(id, handle, blocked, content, None)
}

pub(super) fn scroll_region_with_reading(id: &'static str, handle: &ScrollHandle, blocked: bool,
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
            let metadata = input.viewport.clone();
            viewport = viewport.on_mouse_down(gpui::MouseButton::Middle, move |_, window, cx| {
                let mut state = metadata.borrow_mut();
                state.show_metadata = !state.show_metadata;
                window.prevent_default();
                window.refresh();
                cx.stop_propagation();
            });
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
                // A changing extent retires a wheel spring before its first host tick.
                // Apply this packet to the tracked viewport now while rows are remeasuring.
                if window.is_visible() && state.input_enabled && !preedit && !cx.reduce_motion() && input.smooth.host_wheel(event, window) {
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
pub(super) struct HistoryScrollInput {
    pub(super) handle: ScrollHandle,
    pub(super) smooth: SmoothScrollHandle,
    pub(super) owner: gpui::WeakEntity<crate::composer_view::MainView>,
    pub(super) viewport: Rc<RefCell<HistoryViewport>>,
    pub(super) editor_wheel: Option<SmoothScrollHandle>,
    pub(super) scope: u64,
    pub(super) focus: Option<gpui::FocusHandle>,
    pub(super) focus_color: gpui::Rgba,
    pub(super) selection: Option<TranscriptSelection>,
    pub(super) top_inset: Pixels,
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

pub(super) fn retire_history_wheel(viewport: &RefCell<HistoryViewport>, smooth: &SmoothScrollHandle, scope: u64) {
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
