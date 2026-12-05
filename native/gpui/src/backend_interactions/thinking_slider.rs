//! SliderIndicator owns the focus, accessibility node and value geometry. The
//! drawer tracks a local pointer gesture without entering workspace drag/drop.
use super::*;
use super::command_drawer::{picker_ink, picker_mark, picker_muted};
use crate::controls::content_glass::{SurfaceLevel, surface};
use gpui::{AccessibleAction, Axis, FocusHandle, FontWeight, HitboxBehavior, MouseMoveEvent, MouseUpEvent, Orientation, Point, Rgba, Role, TouchDragEvent, TouchPhase, WeakFocusHandle, canvas, relative};
use gpui::accesskit::ActionData;
use gpui_base::slider::{SliderEvent, SliderIndicator, SliderState, SliderValue};
use std::cell::RefCell;

#[derive(Clone, Copy, PartialEq)]
enum Pointer { Mouse, Touch(Point<Pixels>) }

struct Gesture { pointer: Pointer, focus: Option<WeakFocusHandle> }

impl Gesture {
    fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        match &self.focus {
            Some(focus) => focus.upgrade().is_some_and(|focus| focus.is_focused(window)),
            None => window.focused(cx).is_none(),
        }
    }
}

type LocalGesture = Rc<RefCell<Option<Gesture>>>;

pub(super) struct SliderPaint {
    pub(super) element: AnyElement,
    pub(super) confirmed_level: Option<String>,
}

pub(super) struct ThinkingSlider {
    scale: ThinkingScale,
    generation: u64,
    enabled: bool,
    state: Entity<SliderState>,
    focus: FocusHandle,
    gesture: LocalGesture,
    visible: Rc<Cell<bool>>,
    hover: Hover,
    preview: Option<usize>,
    _events: gpui::Subscription,
}

impl Drop for ThinkingSlider {
    fn drop(&mut self) {
        // The last painted listeners can still receive input before repaint.
        self.visible.set(false);
        self.gesture.borrow_mut().take();
    }
}

impl ThinkingSlider {
    pub(super) fn matches(&self, scale: &ThinkingScale, generation: u64, enabled: bool) -> bool {
        self.scale == *scale && self.generation == generation && self.enabled == enabled
    }

    pub(super) fn new(scale: ThinkingScale, generation: u64, enabled: bool, window: &mut Window, cx: &mut Context<InteractionPanel>) -> Self {
        let state = cx.new(|_| SliderState::new().min(0.).max((scale.levels.len() - 1) as f32)
            .step(1.).default_value(scale.current.unwrap_or(0) as f32));
        let events = cx.subscribe_in(&state, window, |panel, state, event: &SliderEvent, window, cx| {
            let Some(slider) = panel.thinking_slider.as_mut().filter(|slider| slider.state == *state) else { return; };
            match event {
                SliderEvent::Change(value) => {
                    if slider.gesture.borrow().is_none() { return; }
                    let next = slider.position(*value);
                    if slider.preview != next { slider.preview = next; cx.notify(); }
                }
                SliderEvent::Release(value) => {
                    let gesture = slider.gesture.borrow_mut().take();
                    let request = gesture.filter(|g| g.owns_focus(window, cx))
                        .and_then(|_| slider.position(*value)).and_then(|next| slider.request(next));
                    slider.preview = None;
                    slider.reset(window, cx);
                    if let Some(request) = request { panel.emit_thinking_slider(request, window, cx); }
                }
            }
        });
        Self { scale, enabled, generation, state, focus: cx.focus_handle().tab_stop(enabled),
            gesture: Rc::default(), visible: Rc::default(), hover: Hover::default(), preview: None,
            _events: events }
    }

    fn position(&self, value: SliderValue) -> Option<usize> {
        let SliderValue::Single(value) = value else { return None; };
        position(f64::from(value), self.scale.levels.len())
    }
    fn baseline(&self) -> f32 { self.scale.current.unwrap_or(0) as f32 }

    fn reset(&self, window: &mut Window, cx: &mut Context<InteractionPanel>) {
        let baseline = self.baseline();
        self.state.update(cx, |state, cx| state.set_value(baseline, window, cx));
        cx.notify();
    }

    fn request(&self, position: usize) -> Option<WorkspaceAction> {
        if !self.enabled || !self.visible.get() || self.scale.current == Some(position) { return None; }
        let (index, _) = self.scale.levels.get(position)?;
        Some(WorkspaceAction::Model(self.scale.token, ModelAction::Choose(*index)))
    }

    fn readout(&self) -> String {
        match self.preview.or(self.scale.current) {
            Some(index) => format!("{}：{}", if self.preview.is_some() { "预览" } else { "当前" }, self.scale.levels[index].1),
            None => "当前等级未确认".into(),
        }
    }

    fn a11y_listener(&self, action: AccessibleAction, panel: gpui::WeakEntity<InteractionPanel>)
        -> impl Fn(Option<&ActionData>, &mut Window, &mut App) + use<>
    {
        let state_id = self.state.entity_id();
        let generation = self.generation;
        move |data, window, cx| {
            let _ = panel.update(cx, |panel, cx| {
                let Some(slider) = panel.thinking_slider.as_ref().filter(|slider|
                    slider.state.entity_id() == state_id && panel.command_generation == generation
                        && slider.gesture.borrow().is_none() && slider.preview.is_none()) else { return; };
                let value = match action {
                    // AT-SPI CurrentValue writes carry a numeric payload.
                    AccessibleAction::SetValue => match data {
                        Some(ActionData::NumericValue(value)) => *value,
                        _ => return,
                    },
                    AccessibleAction::Increment | AccessibleAction::Decrement => {
                        let state = slider.state.read(cx);
                        let baseline = slider.baseline();
                        let direction = if action == AccessibleAction::Increment { 1. } else { -1. };
                        let next = (baseline + direction * state.step_value()).clamp(state.min_value(), state.max_value());
                        if next == baseline { return; } // A step at the endpoint stays a no-op.
                        f64::from(next)
                    }
                    _ => return,
                };
                // Submit explicit choices without changing the preview state. A
                // numeric 0 can select the first stop while the runtime is unknown.
                if let Some(request) = position(value, slider.scale.levels.len()).and_then(|next| slider.request(next)) {
                    panel.emit_thinking_slider(request, window, cx);
                }
            });
        }
    }

    fn indicator(&self, readout: &str, accent: gpui::Rgba, cx: &mut Context<InteractionPanel>) -> SliderIndicator {
        let state = self.state.read(cx);
        let state_id = self.state.entity_id();
        // SliderIndicator supplies the element ID and updates SliderState's bounds.
        let indicator = SliderIndicator::new(&self.state).role(Role::Slider)
            .aria_label(format!("思考强度 · {readout}"))
            .aria_numeric_value(state.value().end() as f64)
            .aria_min_numeric_value(state.min_value() as f64)
            .aria_max_numeric_value(state.max_value() as f64)
            .aria_numeric_value_step(state.step_value() as f64)
            .aria_orientation(Orientation::Horizontal);
        if !self.enabled {
            // GPUI exposes the node itself here; no synthetic child is needed.
            return indicator.a11y_synthetic_children(|tree| tree.parent_node().set_disabled());
        }
        let mut indicator = indicator.track_focus(&self.focus)
            .focus_visible(move |s| s.border_1().border_color(accent))
            .on_key_down(cx.listener(move |panel, e: &gpui::KeyDownEvent, window, cx| {
                let Some(slider) = panel.thinking_slider.as_ref().filter(|slider| slider.state.entity_id() == state_id
                    && slider.focus.is_focused(window) && slider.gesture.borrow().is_none()) else { return; };
                let stroke = &e.keystroke;
                if window.default_prevented() || e.prefer_character_input || stroke.modifiers.modified()
                    || stroke.modifiers.shift || stroke.modifiers.function { return; }
                let Some(next) = keyboard_position(&stroke.key, slider.scale.current, slider.scale.levels.len()) else { return; };
                if !e.is_held && let Some(request) = slider.request(next) { panel.emit_thinking_slider(request, window, cx); }
                window.prevent_default();
                cx.stop_propagation();
            }));
        for action in [AccessibleAction::Increment, AccessibleAction::Decrement, AccessibleAction::SetValue] {
            indicator = indicator.on_a11y_action(action, self.a11y_listener(action, cx.weak_entity()));
        }
        indicator
    }

    pub(super) fn render(&mut self, palette: NativePalette, now: f64, window: &mut Window, cx: &mut Context<InteractionPanel>) -> SliderPaint {
        let contrast = palette == NativePalette::Contrast;
        let enabled = self.enabled;
        let hovered = enabled && !window.last_input_was_keyboard() && !window.last_input_was_touch()
            && !cx.has_active_drag() && self.hover.observed.get();
        if self.hover.sample(hovered, now, contrast || cx.reduce_motion()) { window.request_animation_frame(); }
        let marker = picker_mark(palette);
        let thumb = if enabled {
            marker.blend(picker_ink(palette).alpha(self.hover.displayed * 0.65))
        } else { picker_muted(palette) };
        let pos = self.preview.or(self.scale.current);
        let input = PointerInput { panel: cx.weak_entity(), state: self.state.clone(), gesture: self.gesture.clone(),
            visible: self.visible.clone(), baseline: self.baseline() };
        let ruler = Ruler::new(&self.scale);
        let bar = ruler.rail(self.indicator(&self.readout(), marker, cx), palette, thumb, pos, self.hover.displayed);
        let state_id = self.state.entity_id();
        let hover = self.hover.observed.clone();
        let track = div().id("thinking-slider-slot").relative().w(relative(ruler.width()))
            .when(enabled, |d| d.cursor_pointer().on_hover(cx.listener(move |_, over: &bool, _, cx| {
                if hover.replace(*over) != *over { cx.notify(); }
            })))
            .child(bar)
            // Paint the pointer layer last so its bubble listener runs before
            // the Indicator's default mouse focus, keeping the editor's IME.
            .children(enabled.then(|| input.clone().canvas()));
        let track = Aperture { track: track.into_any_element(), input, hover: self.hover.observed.clone(),
            lit: self.hover.displayed > 0. || self.hover.hovered };
        let face = slider_face(div().id(("backend-thinking-slider", state_id)), palette, true);
        slider_paint(face, &self.scale, palette, self.preview, track)
    }

    pub(super) fn paint_copy(scale: &ThinkingScale, palette: NativePalette) -> SliderPaint {
        let ruler = Ruler::new(scale);
        let bar = ruler.rail(div(), palette, picker_mark(palette), scale.current, 0.);
        let track = div().w(relative(ruler.width())).child(bar);
        slider_paint(slider_face(div(), palette, true), scale, palette, None, track)
    }
}

// Rail endpoints and the centres of the first and last label cells coincide.
// Keep the SliderIndicator measured over that rail; the labels are paint only.
struct Ruler(usize);

impl Ruler {
    fn new(scale: &ThinkingScale) -> Self { Self(scale.levels.len()) }

    fn width(&self) -> f32 {
        if self.0 <= 1 { 1. } else { 1. - 1. / self.0 as f32 }
    }

    fn fraction(&self, position: usize) -> f32 {
        if self.0 <= 1 { 0.5 } else { position as f32 / (self.0 - 1) as f32 }
    }

    fn rail<E: Styled + ParentElement + FluentBuilder>(&self, element: E, palette: NativePalette, thumb: Rgba,
        pos: Option<usize>, hover: f32,
    ) -> E {
        let ink = picker_ink(palette);
        let muted = picker_muted(palette);
        let contrast = palette == NativePalette::Contrast;
        let tick = if contrast { ink } else { muted.blend(ink.alpha(0.20 + hover * 0.52)) };
        let track = if contrast { ink } else { muted.alpha(0.42) };
        element.relative().w_full().h(px(26.)).rounded(px(6.))
            .when(self.0 > 1, |rail| rail.child(div().absolute().left_0().w_full().top(relative(0.5)).mt(px(-1.5))
                .h(px(3.)).rounded_full().bg(track)
                .children(pos.filter(|&i| i > 0).map(|i| div().w(relative(self.fraction(i)))
                    .h_full().rounded_full().bg(thumb)))))
            .children((0..self.0).map(|i| div().absolute().left(relative(self.fraction(i))).ml(px(-1.))
                .top(relative(0.5)).mt(px(-3.)).w(px(2.)).h(px(6.)).rounded_full().bg(tick)))
            .when_some(pos, |rail, i| rail.child(div().absolute().left(relative(self.fraction(i))).ml(px(-5.5))
                .top(relative(0.5)).mt(px(-5.5)).size(px(11.)).rounded_full().bg(thumb)))
    }
}

fn slider_face<E: Styled + ParentElement + FluentBuilder>(element: E, palette: NativePalette, raised: bool) -> E {
    element.relative().w_full().min_w_0().px(px(12.)).py(px(8.)).flex().flex_col().text_color(picker_ink(palette))
        .when(raised && palette != NativePalette::Contrast, |face| face.child(surface(SurfaceLevel::Raised, 10.)))
}

fn slider_paint<E: ParentElement + IntoElement>(face: E, scale: &ThinkingScale, palette: NativePalette,
    preview: Option<usize>, track: impl IntoElement,
) -> SliderPaint {
    let current = scale.current.map(|i| scale.levels[i].1.clone());
    let muted = picker_muted(palette);
    let mark = picker_mark(palette);
    let ink = picker_ink(palette);
    let value = |label, name: String, color| div().min_w_0().flex_1().flex().items_center().gap(px(6.))
        .child(div().flex_none().text_size(px(11.)).line_height(px(16.)).text_color(muted).child(label))
        .child(div().min_w_0().truncate().text_size(px(15.)).line_height(px(20.)).font_weight(FontWeight::SEMIBOLD)
            .text_color(color).child(name));
    let pos = preview.or(scale.current);
    let element = face.child(div().min_w_0().flex().items_center().gap(px(4.))
        .child(value("当前", current.clone().unwrap_or_else(|| "未确认".into()), ink))
        .children(preview.filter(|i| Some(*i) != scale.current)
            .map(|i| value("预览", scale.levels[i].1.clone(), mark).justify_end())))
        .child(div().w_full().flex().justify_center().child(track))
        .child(div().w_full().flex().text_size(px(11.)).line_height(px(16.)).text_color(muted)
            .children(scale.levels.iter().enumerate().map(|(i, (_, name))| div().flex_1().min_w_0().text_center().truncate()
                .when(pos == Some(i), |d| d.font_weight(FontWeight::SEMIBOLD).text_color(mark)
                    .when(palette == NativePalette::Contrast, |d| d.underline()))
                .child(name.clone()))))
        .into_any_element();
    SliderPaint { element, confirmed_level: current }
}

#[derive(Clone)]
struct PointerInput {
    panel: gpui::WeakEntity<InteractionPanel>,
    state: Entity<SliderState>,
    gesture: LocalGesture,
    visible: Rc<Cell<bool>>,
    baseline: f32,
}

impl PointerInput {
    fn available(&self, window: &Window, cx: &App) -> bool {
        self.visible.get() && !cx.has_active_drag() && !window.has_active_prompt()
            && gpui_base::active_focus_trap(window, cx).is_none()
            && self.panel.upgrade().is_some_and(|panel| panel.read(cx).window_input_active(window))
    }

    fn start(&self, pointer: Pointer, window: &Window, cx: &App) -> bool {
        if !self.available(window, cx) || self.gesture.borrow().is_some()
            || self.state.read(cx).bounds().size.width <= px(0.) { return false; }
        // Keep the editor's focus and IME session. For a mouse start the shell
        // already checked preedit in capture and prevented default focusing.
        *self.gesture.borrow_mut() = Some(Gesture { pointer, focus: window.focused(cx).map(|f| f.downgrade()) });
        true
    }

    fn owns(&self, pointer: Pointer) -> bool {
        self.gesture.borrow().as_ref().is_some_and(|gesture| gesture.pointer == pointer)
    }

    fn still_current(&self, window: &Window, cx: &App) -> bool {
        self.available(window, cx) && self.gesture.borrow().as_ref().is_some_and(|gesture| gesture.owns_focus(window, cx))
    }

    fn sample(&self, point: Point<Pixels>, window: &mut Window, cx: &mut App) {
        self.state.update(cx, |state, cx| {
            if state.bounds().size.width > px(0.) { state.update_value_by_position(Axis::Horizontal, point, false, window, cx); }
        });
    }

    fn release(&self, window: &mut Window, cx: &mut App, commit: bool) {
        if !commit { self.gesture.borrow_mut().take(); }
        self.state.update(cx, |state, cx| {
            if !commit { state.set_value(self.baseline, window, cx); }
            state.handle_release(cx);
        });
    }

    fn canvas(self) -> impl IntoElement {
        canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |_, hitbox, window, _| {
                let input = self.clone();
                let hit = hitbox.clone();
                window.on_mouse_event(move |e: &gpui::MouseDownEvent, phase, window, cx| {
                    if phase.bubble() && e.button == MouseButton::Left && hit.is_hovered(window)
                        && input.start(Pointer::Mouse, window, cx) {
                        input.sample(e.position, window, cx);
                        window.prevent_default();
                        cx.stop_propagation();
                    }
                });
                let input = self.clone();
                window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
                    if phase.bubble() || !input.owns(Pointer::Mouse) { return; }
                    if e.dragging() && input.still_current(window, cx) {
                        input.sample(e.position, window, cx);
                        cx.stop_propagation();
                    } else { input.release(window, cx, false); }
                });
                let input = self.clone();
                window.on_mouse_event(move |e: &MouseUpEvent, phase, window, cx| {
                    if phase.bubble() || e.button != MouseButton::Left || !input.owns(Pointer::Mouse) { return; }
                    let commit = input.still_current(window, cx);
                    if commit { input.sample(e.position, window, cx); }
                    input.release(window, cx, commit);
                    cx.stop_propagation();
                });
                window.on_mouse_event(move |e: &TouchDragEvent, phase, window, cx| {
                    let pointer = Pointer::Touch(e.start_position);
                    if e.phase == TouchPhase::Started {
                        if !phase.bubble() || window.default_prevented() || !hitbox.is_hovered_at(e.start_position, window)
                            || !self.start(pointer, window, cx) { return; }
                        window.prevent_default(); // claim this contact from scrolling
                    } else if phase.bubble() || !self.owns(pointer) { return; }
                    if e.phase == TouchPhase::Cancelled || !self.still_current(window, cx) {
                        self.release(window, cx, false);
                    } else {
                        self.sample(e.position, window, cx);
                        if e.phase == TouchPhase::Ended { self.release(window, cx, true); }
                    }
                    cx.stop_propagation();
                });
            },
        ).absolute().top_0().left_0().size_full()
    }
}

/// Keep the track's layout slot while clipping it out of hit testing, Tab and a11y.
struct Aperture { track: AnyElement, input: PointerInput, hover: Rc<Cell<bool>>, lit: bool }
impl IntoElement for Aperture {
    type Element = Self;
    fn into_element(self) -> Self { self }
}
impl Element for Aperture {
    type RequestLayoutState = ();
    type PrepaintState = bool;
    fn id(&self) -> Option<ElementId> { None }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> { None }
    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        (self.track.request_layout(window, cx), ())
    }
    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) -> bool {
        let visible = !window.content_mask().bounds.intersect(&bounds).is_empty();
        self.input.visible.set(visible);
        if !self.input.available(window, cx) || self.input.gesture.borrow().as_ref().is_some_and(|g| !g.owns_focus(window, cx)) {
            let cancel = self.input.gesture.borrow_mut().take().is_some();
            if self.hover.replace(false) || self.lit || cancel {
                let input = self.input.clone();
                window.defer(cx, move |window, cx| {
                    let _ = input.panel.update(cx, |panel, cx| {
                        if let Some(slider) = panel.thinking_slider.as_mut().filter(|slider| slider.state == input.state) {
                            slider.hover = Hover::default();
                            cx.notify();
                        }
                    });
                    if cancel && input.gesture.borrow().is_none() { input.release(window, cx, false); }
                });
            }
        }
        if visible { self.track.prepaint(window, cx); }
        visible
    }
    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), visible: &mut bool, window: &mut Window, cx: &mut App) {
        if *visible { self.track.paint(window, cx); }
    }
}

fn position(value: f64, count: usize) -> Option<usize> {
    (value.is_finite() && value.fract() == 0. && value >= 0. && value < count as f64).then_some(value as usize)
}

fn keyboard_position(key: &str, current: Option<usize>, count: usize) -> Option<usize> {
    let last = count.checked_sub(1)?;
    Some(match key {
        "left" | "down" => current.map_or(0, |i| i.saturating_sub(1)),
        "right" | "up" => current.map_or(0, |i| (i + 1).min(last)),
        "home" => 0,
        "end" => last,
        _ => return None,
    })
}

#[cfg(test)]
mod tests;
