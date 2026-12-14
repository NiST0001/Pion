//! SliderIndicator owns the focus, accessibility node and value geometry. The
//! drawer tracks a local pointer gesture without entering workspace drag/drop.
use super::*;
use super::command_drawer::{picker_ink, picker_muted};
use crate::controls::content_glass::{SurfaceLevel, surface};
use gpui::{AccessibleAction, Axis, FocusHandle, FontWeight, HitboxBehavior, MouseMoveEvent, MouseUpEvent, Orientation, Point, Rgba, Role, TouchDragEvent, TouchPhase, WeakFocusHandle, canvas, relative};
use gpui::accesskit::ActionData;
use gpui_base::slider::{SliderIndicator, SliderState, SliderValue};

#[derive(Clone, Copy, PartialEq)]
enum Pointer { Mouse, Touch(Point<Pixels>) }

#[derive(Clone)]
struct Gesture { pointer: Pointer, focus: Option<WeakFocusHandle>, preview: Option<usize> }

impl Gesture {
    fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        match &self.focus {
            Some(focus) => focus.upgrade().is_some_and(|focus| focus.is_focused(window)),
            None => window.focused(cx).is_none(),
        }
    }
}

#[derive(Default)]
struct LocalGesture(Cell<Option<Gesture>>);

impl LocalGesture {
    fn get(&self) -> Option<Gesture> {
        let gesture = self.0.take();
        let snapshot = gesture.clone();
        self.0.set(gesture);
        snapshot
    }
}

#[derive(Clone, Copy)]
pub(super) struct Origin {
    state: gpui::EntityId,
    generation: u64,
    projection: u64,
}

pub(super) struct SliderPaint {
    pub(super) element: AnyElement,
}

pub(super) struct ThinkingSlider {
    scale: ThinkingScale,
    generation: u64,
    projection: u64,
    invalidated: bool,
    enabled: bool,
    state: Entity<SliderState>,
    focus: FocusHandle,
    gesture: Rc<LocalGesture>,
    visible: Rc<Cell<bool>>,
    hover: Hover,
    glide: Option<pion_ui::animation::ScalarTransition>,
    focused: bool,
    // Only bridges input to the next host publication. BackendModels owns the
    // desired value and all pending writes once the original action is adopted.
    handoff: Option<(usize, Rc<Cell<bool>>)>,
    close_gesture: bool,
}

impl Drop for ThinkingSlider {
    fn drop(&mut self) {
        // The last painted listeners can still receive input before repaint.
        self.visible.set(false);
        self.gesture.0.take();
    }
}

impl ThinkingSlider {
    fn new_state(scale: &ThinkingScale, cx: &mut Context<InteractionPanel>) -> Entity<SliderState> {
        cx.new(|_| SliderState::new().min(0.).max((scale.levels.len() - 1) as f32)
            .step(1.).default_value(scale.desired.or(scale.current).unwrap_or(0) as f32))
    }

    pub(super) fn new(scale: ThinkingScale, generation: u64, enabled: bool, cx: &mut Context<InteractionPanel>) -> Self {
        let state = Self::new_state(&scale, cx);
        Self { scale, enabled, generation, projection: 0, invalidated: false, state, focus: cx.focus_handle().tab_stop(enabled),
            gesture: Rc::default(), visible: Rc::default(), hover: Hover::default(), glide: None, focused: false,
            handoff: None, close_gesture: false }
    }

    // Retire the painted incarnation immediately, while keeping the focus and
    // value storage owned by this opening. No focus request survives a repaint.
    pub(super) fn invalidate(&mut self) {
        self.visible.set(false);
        self.cancel_input();
        self.invalidated = true;
    }

    fn clear_hover(&mut self) -> bool {
        let hovered = self.hover.observed.get() || self.hover.hovered || self.hover.displayed > 0.;
        if hovered { self.hover = Hover::default(); }
        hovered
    }

    fn cancel_input(&mut self) -> bool {
        let cancelled = self.gesture.0.take().is_some();
        self.close_gesture |= cancelled;
        self.clear_hover() || cancelled
    }

    fn same_stops(&self, scale: &ThinkingScale) -> bool {
        self.scale.token == scale.token && self.scale.snapshot == scale.snapshot && self.scale.levels == scale.levels
    }

    // Current and desired can advance during a drag. Only a changed
    // candidate snapshot retires geometry/listeners from the previous paint.
    pub(super) fn publish(&mut self, scale: &ThinkingScale) -> bool {
        if !self.same_stops(scale) {
            self.invalidate();
            self.handoff = None;
            return true;
        }
        let adopted = self.handoff.as_ref().is_some_and(|(_, emitted)| emitted.get());
        if adopted { self.handoff = None; }
        let changed = self.scale != *scale;
        if changed { self.scale = scale.clone(); }
        changed || adopted
    }

    pub(super) fn reproject(&mut self, scale: &ThinkingScale, enabled: bool, cx: &mut Context<InteractionPanel>) {
        if !self.invalidated && self.same_stops(scale) && self.enabled == enabled { return; }
        if !self.same_stops(scale) { self.glide = None; }
        self.invalidate();
        self.visible = Rc::default();
        self.gesture = Rc::default();
        self.projection = self.projection.saturating_add(1);
        self.enabled = enabled && self.projection != u64::MAX;
        self.focus = self.focus.clone().tab_stop(self.enabled);
        if self.scale.levels.len() != scale.levels.len() {
            self.state = Self::new_state(scale, cx);
            self.close_gesture = false;
        }
        self.scale = scale.clone();
        self.invalidated = false;
    }

    fn sync_state(&mut self, window: &mut Window, cx: &mut Context<InteractionPanel>) {
        let value = self.display_position().unwrap_or(0) as f32;
        let release = std::mem::take(&mut self.close_gesture);
        if release || self.state.read(cx).value().end() != value {
            self.state.update(cx, |state, cx| {
                if release { state.handle_release(cx); }
                if state.value().end() != value { state.set_value(value, window, cx); }
            });
        }
    }

    fn origin(&self) -> Origin {
        Origin { state: self.state.entity_id(), generation: self.generation, projection: self.projection }
    }

    fn is_origin(&self, origin: Origin) -> bool {
        !self.invalidated && self.state.entity_id() == origin.state && self.generation == origin.generation
            && self.projection == origin.projection
    }

    pub(super) fn accepts_origin(&self, origin: Origin) -> bool {
        self.is_origin(origin) && self.enabled && self.visible.get()
    }

    fn position(&self, value: SliderValue) -> Option<usize> {
        let SliderValue::Single(value) = value else { return None; };
        position(f64::from(value), self.scale.levels.len())
    }
    fn preview(&self) -> Option<usize> { self.gesture.get().and_then(|gesture| gesture.preview) }

    fn selected(&self) -> Option<usize> {
        self.handoff.as_ref().map(|(position, _)| *position).or(self.scale.desired).or(self.scale.current)
    }

    fn display_position(&self) -> Option<usize> { self.preview().or(self.selected()) }

    pub(super) fn stage_choice(&mut self, position: usize) -> Option<(WorkspaceAction, Rc<Cell<bool>>)> {
        if self.selected() == Some(position) { return None; }
        let (index, _) = self.scale.levels.get(position)?;
        let emitted = Rc::new(Cell::new(false));
        self.handoff = Some((position, emitted.clone()));
        Some((WorkspaceAction::Model(self.scale.token, ModelAction::Choose(*index)), emitted))
    }

    pub(super) fn discard_choice(&mut self, choice: &Rc<Cell<bool>>) -> bool {
        if self.handoff.as_ref().is_some_and(|(_, current)| Rc::ptr_eq(current, choice)) {
            self.handoff = None;
            true
        } else { false }
    }

    fn readout(&self) -> Option<String> {
        self.display_position().and_then(|index| self.scale.levels.get(index)).map(|(_, name)| name.clone())
    }

    fn a11y_listener(&self, action: AccessibleAction, panel: gpui::WeakEntity<InteractionPanel>)
        -> impl Fn(Option<&ActionData>, &mut Window, &mut App) + use<>
    {
        let origin = self.origin();
        move |data, window, cx| {
            let _ = panel.update(cx, |panel, cx| {
                let Some(slider) = panel.thinking_slider.as_ref().filter(|slider|
                    slider.accepts_origin(origin) && slider.gesture.get().is_none()) else { return; };
                let value = match action {
                    // AT-SPI CurrentValue writes carry a numeric payload.
                    AccessibleAction::SetValue => match data {
                        Some(ActionData::NumericValue(value)) => *value,
                        _ => return,
                    },
                    AccessibleAction::Increment | AccessibleAction::Decrement => {
                        let state = slider.state.read(cx);
                        let baseline = slider.selected().unwrap_or(0) as f32;
                        let direction = if action == AccessibleAction::Increment { 1. } else { -1. };
                        let next = (baseline + direction * state.step_value()).clamp(state.min_value(), state.max_value());
                        if next == baseline { return; } // A step at the endpoint stays a no-op.
                        f64::from(next)
                    }
                    _ => return,
                };
                // Submit explicit choices without changing the preview state. A
                // numeric 0 can select the first stop while the runtime is unknown.
                if let Some(next) = position(value, slider.scale.levels.len()) {
                    panel.emit_thinking_slider(origin, next, window, cx);
                }
            });
        }
    }

    fn indicator(&self, accent: gpui::Rgba, cx: &mut Context<InteractionPanel>) -> SliderIndicator {
        let state = self.state.read(cx);
        let origin = self.origin();
        // SliderIndicator supplies the element ID and updates SliderState's bounds.
        let indicator = SliderIndicator::new(&self.state).role(Role::Slider)
            .aria_label(self.readout().map_or_else(|| "思考强度".to_owned(), |value| format!("思考强度 · {value}")))
            .when_some(self.display_position(), |indicator, pos| indicator.aria_numeric_value(pos as f64))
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
                let Some(slider) = panel.thinking_slider.as_ref().filter(|slider| slider.accepts_origin(origin)
                    && slider.focus.is_focused(window) && slider.gesture.get().is_none()) else { return; };
                let stroke = &e.keystroke;
                if window.default_prevented() || e.prefer_character_input || stroke.modifiers.modified()
                    || stroke.modifiers.shift || stroke.modifiers.function { return; }
                let Some(next) = keyboard_position(&stroke.key, slider.selected(), slider.scale.levels.len()) else { return; };
                if !e.is_held { panel.emit_thinking_slider(origin, next, window, cx); }
                window.prevent_default();
                cx.stop_propagation();
            }));
        for action in [AccessibleAction::Increment, AccessibleAction::Decrement, AccessibleAction::SetValue] {
            indicator = indicator.on_a11y_action(action, self.a11y_listener(action, cx.weak_entity()));
        }
        indicator
    }

    pub(super) fn render(&mut self, palette: NativePalette, now: f64, window: &mut Window, cx: &mut Context<InteractionPanel>) -> SliderPaint {
        // A clipped parent may skip the aperture altogether on this frame.
        self.visible.set(false);
        let focused = self.focus.is_focused(window);
        if self.focused && !focused { self.clear_hover(); }
        if self.gesture.get().is_some_and(|g| !g.owns_focus(window, cx)) { self.cancel_input(); }
        self.focused = focused;
        self.sync_state(window, cx);
        let contrast = palette == NativePalette::Contrast;
        let enabled = self.enabled;
        let hovered = enabled && !window.last_input_was_keyboard() && !window.last_input_was_touch()
            && !cx.has_active_drag() && self.hover.observed.get();
        if self.hover.sample(hovered, now, contrast || cx.reduce_motion()) { window.request_animation_frame(); }
        let colors = palette.slider_colors();
        let thumb = pixel_thumb(palette, self.hover.displayed)
            .alpha(if enabled || contrast { 1. } else { 0.55 });
        let pos = self.display_position();
        let input = PointerInput { panel: cx.weak_entity(), state: self.state.clone(), origin: self.origin(), gesture: self.gesture.clone(),
            visible: self.visible.clone() };
        let ruler = Ruler::new(&self.scale);
        let target = pos.map(|i| ruler.fraction(i));
        let (fraction, moving) = glide(&mut self.glide, target, now, contrast || cx.reduce_motion());
        if moving { window.request_animation_frame(); }
        let trail = target.zip(fraction).map_or(0., |(a,b)| ((a - b).abs() * 4.).min(1.));
        let animate = enabled && !contrast && !cx.reduce_motion() && window.is_visible() && window.is_window_active();
        let glow = Glow::new(&self.scale, fraction, self.hover.displayed.max(trail), animate.then_some(now));
        let bar = ruler.rail(self.indicator(rgb(colors.readout), cx), palette, thumb, fraction, glow);
        let state_id = self.state.entity_id();
        let origin = input.origin;
        let track = div().id("thinking-slider-slot").relative().w(relative(ruler.width()))
            .when(enabled, |d| d.cursor_pointer().on_hover(cx.listener(move |panel, over: &bool, _, cx| {
                if let Some(slider) = panel.thinking_slider.as_ref().filter(|slider| slider.accepts_origin(origin))
                    && slider.hover.observed.replace(*over) != *over { cx.notify(); }
            })))
            .child(bar)
            // Paint the pointer layer last so its bubble listener runs before
            // the Indicator's default mouse focus, keeping the editor's IME.
            .children(enabled.then(|| input.clone().canvas()));
        let track = Aperture { track: track.into_any_element(), input, focus: self.focus.clone() };
        // While masked, keep the path of the actual focus without adding a Tab stop.
        let face = slider_face(div().id(("backend-thinking-slider", state_id)), palette, true)
            .when(!enabled && self.focus.is_focused(window), |face| face.track_focus(&self.focus).tab_stop(false));
        slider_paint(face, &self.scale, palette, pos, track)
    }

    pub(super) fn paint_copy(scale: &ThinkingScale, palette: NativePalette) -> SliderPaint {
        let ruler = Ruler::new(scale);
        let pos = scale.desired.or(scale.current);
        let fraction = pos.map(|i| ruler.fraction(i));
        let bar = ruler.rail(div(), palette, pixel_thumb(palette, 0.), fraction, Glow::new(scale, fraction, 0., None));
        let track = div().w(relative(ruler.width())).child(bar);
        slider_paint(slider_face(div(), palette, true), scale, palette, pos, track)
    }
}

// Rail endpoints and the centres of the first and last label cells coincide.
// Keep the SliderIndicator measured over that rail; the labels are paint only.
struct Ruler(usize);

fn glide(pose: &mut Option<pion_ui::animation::ScalarTransition>, target: Option<f32>, now: f64, immediate: bool) -> (Option<f32>, bool) {
    let Some(target) = target else { *pose = None; return (None, false); };
    if immediate { *pose = None; return (Some(target), false); }
    let motion = pose.get_or_insert_with(|| pion_ui::animation::ScalarTransition::new(target));
    motion.retarget(now, target, 0.175);
    (Some(motion.sample(now)), motion.active(now))
}

#[test]
fn glide_reverses_from_visible_thumb_and_reduces_to_a_static_stop() {
    let mut pose = None;
    assert_eq!(glide(&mut pose, Some(0.), 0., false), (Some(0.), false));
    assert_eq!(glide(&mut pose, Some(1.), 1., false), (Some(0.), true));
    let between = glide(&mut pose, Some(1.), 1.08, false);
    assert!((0.1..0.9).contains(&between.0.unwrap()));
    assert_eq!(glide(&mut pose, Some(0.), 1.08, false), between);
    assert_eq!(glide(&mut pose, Some(0.), 1.3, false), (Some(0.), false));
    assert_eq!(glide(&mut pose, Some(1.), 1.31, true), (Some(1.), false));
}

impl Ruler {
    fn new(scale: &ThinkingScale) -> Self { Self(scale.levels.len()) }

    fn width(&self) -> f32 {
        if self.0 <= 1 { 1. } else { 1. - 1. / self.0 as f32 }
    }

    fn fraction(&self, position: usize) -> f32 {
        if self.0 <= 1 { 0.5 } else { position as f32 / (self.0 - 1) as f32 }
    }

    fn rail<E: Styled + ParentElement + FluentBuilder>(&self, element: E, palette: NativePalette, thumb: Rgba,
        fraction: Option<f32>, glow: Glow,
    ) -> E {
        let colors = palette.slider_colors();
        let contrast = palette == NativePalette::Contrast;
        let track = rgb(colors.track);
        let tick = if contrast { thumb } else { track.blend(thumb.alpha(0.35)) };
        // Square stops and a stepped thumb share the original measured rail.
        // The illuminated thumb follows the same glide as the physical light.
        element.relative().w_full().h(px(36.))
            .when(self.0 > 1, |rail| rail.child(div().absolute().left_0().w_full()
                .top(relative(0.5)).mt(px(-2.)).h(px(4.)).bg(track)
                .when_some(fraction, |track, x| track.child(div().h_full().w(relative(x))
                    .bg(if contrast { thumb } else { track_fill(palette) })))))
            .children((0..self.0).map(|i| div().absolute().left(relative(self.fraction(i))).ml(px(-2.))
                .top(relative(0.5)).mt(px(-4.)).w(px(4.)).h(px(8.))
                .bg(if fraction.is_some_and(|p| (self.fraction(i) - p).abs() < 0.001) { thumb } else { tick })))
            .when_some(fraction, |rail, x| rail
                .when(!contrast, |rail| rail.child(canvas(move |bounds, window, _| {
                    let mut p = bounds.center();
                    p.x = bounds.left() + bounds.size.width * x;
                    glow.measure(p, window)
                }, |_, sparks, window, _| {
                    if !sparks.is_empty() { window.request_animation_frame(); }
                    for spark in sparks { spark.paint(window); }
                }).absolute().inset_0().size_full()))
                .child(div().absolute().left(relative(x)).top(relative(0.5))
                    .w(px(14.)).h(px(16.)).ml(px(-7.)).mt(px(-8.))
                    .child(div().absolute().left(px(2.)).top_0().w(px(10.)).h_full().bg(thumb))
                    .child(div().absolute().left_0().top(px(2.)).w_full().h(px(12.)).bg(thumb))
                    .child(div().absolute().left(px(5.)).top(px(4.)).w(px(4.)).h(px(8.))
                        .bg(if contrast { rgb(colors.core) } else { rgb(0xfff5da) }))))
    }
}

#[derive(Clone, Copy)]
struct Glow {
    strength: f32,
    hover: f32,
    seconds: Option<f64>,
}

impl Glow {
    fn new(scale: &ThinkingScale, fraction: Option<f32>, hover: f32, seconds: Option<f64>) -> Self {
        // Use the actual ruler order, even for models with a subset of levels.
        let off = scale.levels.first().is_some_and(|(_, level)| level == "off");
        let floor = if off { 0. } else { 0.2 };
        let strength = if scale.levels.len() == 1 && off { 0. }
            else { floor + (1. - floor) * fraction.unwrap_or_default() };
        Self { strength, hover, seconds }
    }

    fn count(self) -> usize { (self.strength * 20.).round() as usize }

    fn power(self) -> f32 { 0.65 + 0.85 * self.strength + 0.45 * self.hover }

    fn measure(self, center: Point<Pixels>, window: &Window) -> Vec<crate::controls::ember::Pixel> {
        crate::controls::content_glass::light(window, center, None, 12., self.power(), [1., 0.22, 0.025]);
        let Some(seconds) = self.seconds else { return Vec::new(); };
        (0..self.count()).map(|i| {
            let (offset, side, heat) = spark(i, seconds);
            let tint = rgb(crate::theme::SIGNAL_ORANGE).blend(rgb(0xffefb3).alpha(heat * 0.85));
            let ink = tint.opacity(heat * 0.78);
            crate::controls::ember::Pixel::measure(window, center + offset, side, ink, self.power() * heat)
        }).collect()
    }
}

// Staggered arcs fan out from the thumb. Hot, broad flecks taper to small
// embers as they rise, with both endpoints dark before the next cycle.
fn spark(i: usize, seconds: f64) -> (Point<Pixels>, f32, f32) {
    let seed = i as f32 * 2.39996;
    let age = (seconds / (1.05 + 0.12 * (i % 5) as f64) + i as f64 * 0.618034).fract() as f32;
    let side = if i % 2 == 0 { -1. } else { 1. };
    let bloom = (age * std::f32::consts::PI).sin().max(0.);
    let spread = 14. + 9. * seed.cos();
    let x = side * (8. + spread * age + 4. * bloom + 2. * (seed + 6. * age).sin());
    let y = 8. - 23. * age - (3. + 5. * seed.sin()) * bloom;
    let size = if i % 3 == 0 { 5. } else { 3. };
    let heat = bloom * (0.85 + 0.15 * (seed + age * 12.).cos());
    (gpui::point(px(x), px(y)), size, heat)
}

fn pixel_thumb(palette: NativePalette, hover: f32) -> Rgba {
    if palette == NativePalette::Contrast { return rgb(palette.slider_colors().fill); }
    rgb(0xff782e).blend(rgb(0xffd89b).alpha(hover * 0.85))
}

fn track_fill(palette: NativePalette) -> Rgba {
    rgb(if palette.is_light() { 0x81786f } else { 0x716a62 })
}

fn slider_face<E: Styled + ParentElement + FluentBuilder>(element: E, palette: NativePalette, raised: bool) -> E {
    element.relative().w_full().min_w_0().px(px(12.)).py(px(8.)).flex().flex_col().text_color(picker_ink(palette))
        .when(raised && palette != NativePalette::Contrast, |face| face.child(surface(SurfaceLevel::Raised, 10.)))
}

fn slider_paint<E: ParentElement + IntoElement>(face: E, scale: &ThinkingScale, palette: NativePalette,
    pos: Option<usize>, track: impl IntoElement,
) -> SliderPaint {
    let muted = picker_muted(palette);
    let mark = rgb(palette.slider_colors().readout);
    let readout = |label: &'static str, index: Option<usize>, color| {
        index.and_then(|i| scale.levels.get(i)).map(|(_, name)| {
            div().min_w_0().flex().items_center().gap(px(6.))
                .child(div().flex_none().text_size(px(17.)).text_color(muted).child(label))
                .child(div().min_w_0().truncate().text_size(px(21.)).font_weight(FontWeight::SEMIBOLD)
                    .text_color(color).child(name.clone()))
        })
    };
    let element = face.child(div().w_full().min_w_0().h(px(29.)).line_height(px(29.))
        .flex().items_center().justify_between().gap_2().overflow_hidden()
        .children(readout("当前", scale.current, mark)))
        .child(div().w_full().flex().justify_center().child(track))
        .child(div().w_full().flex().text_size(px(17.)).line_height(px(24.)).text_color(muted)
            .children(scale.levels.iter().enumerate().map(|(i, (_, name))| div().flex_1().min_w_0().text_center().truncate()
                .when(pos == Some(i), |d| d.font_weight(FontWeight::SEMIBOLD).text_color(mark)
                    .when(palette == NativePalette::Contrast, |d| d.underline()))
                .child(name.clone()))))
        .into_any_element();
    SliderPaint { element }
}

#[derive(Clone)]
struct PointerInput {
    panel: gpui::WeakEntity<InteractionPanel>,
    state: Entity<SliderState>,
    origin: Origin,
    gesture: Rc<LocalGesture>,
    visible: Rc<Cell<bool>>,
}

impl PointerInput {
    fn available(&self, window: &Window, cx: &App) -> bool {
        self.visible.get() && !cx.has_active_drag() && !window.has_active_prompt()
            && gpui_base::active_focus_trap(window, cx).is_none()
            && self.panel.upgrade().is_some_and(|panel| {
                let panel = panel.read(cx);
                panel.window_input_active(window)
                    && panel.thinking_slider.as_ref().is_some_and(|slider| slider.accepts_origin(self.origin))
            })
    }

    fn start(&self, pointer: Pointer, window: &Window, cx: &App) -> bool {
        if !self.available(window, cx) || self.gesture.get().is_some()
            || self.state.read(cx).bounds().size.width <= px(0.) { return false; }
        // Keep the editor's focus and IME session. For a mouse start the shell
        // already checked preedit in capture and prevented default focusing.
        self.gesture.0.set(Some(Gesture { pointer, focus: window.focused(cx).map(|f| f.downgrade()), preview: None }));
        true
    }

    fn owns(&self, pointer: Pointer) -> bool {
        self.gesture.get().is_some_and(|gesture| gesture.pointer == pointer)
    }

    fn still_current(&self, window: &Window, cx: &App) -> bool {
        self.available(window, cx) && self.gesture.get().is_some_and(|gesture| gesture.owns_focus(window, cx))
    }

    fn sample_value(&self, point: Point<Pixels>, window: &mut Window, cx: &mut App) -> Option<SliderValue> {
        self.state.update(cx, |state, cx| {
            if state.bounds().size.width <= px(0.) { return None; }
            state.update_value_by_position(Axis::Horizontal, point, false, window, cx);
            Some(state.value())
        })
    }

    fn sample(&self, point: Point<Pixels>, window: &mut Window, cx: &mut App) {
        let value = self.sample_value(point, window, cx);
        let _ = self.panel.update(cx, |panel, cx| {
            let Some(slider) = panel.thinking_slider.as_ref().filter(|slider| slider.accepts_origin(self.origin)) else { return; };
            if let Some(mut gesture) = self.gesture.get() {
                let next = value.and_then(|value| slider.position(value));
                if gesture.preview != next {
                    gesture.preview = next;
                    self.gesture.0.set(Some(gesture));
                    cx.notify();
                }
            }
        });
    }

    fn release(&self, window: &mut Window, cx: &mut App, point: Option<Point<Pixels>>) {
        // Consume this input packet's gesture, rather than whichever gesture is
        // present when gpui-base's queued SliderEvent::Release is delivered.
        let Some(gesture) = self.gesture.0.take() else { return; };
        let value = point.filter(|_| self.available(window, cx) && gesture.owns_focus(window, cx))
            .and_then(|point| self.sample_value(point, window, cx));
        let _ = self.panel.update(cx, |panel, cx| {
            let Some(slider) = panel.thinking_slider.as_mut().filter(|slider| slider.is_origin(self.origin)) else { return; };
            let next = value.and_then(|value| slider.position(value));
            slider.close_gesture = true;
            if next.is_none() { slider.cancel_input(); }
            if let Some(next) = next { panel.emit_thinking_slider(self.origin, next, window, cx); }
            if let Some(slider) = &mut panel.thinking_slider { slider.sync_state(window, cx); }
            cx.notify();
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
                    } else { input.release(window, cx, None); }
                });
                let input = self.clone();
                window.on_mouse_event(move |e: &MouseUpEvent, phase, window, cx| {
                    if phase.bubble() || e.button != MouseButton::Left || !input.owns(Pointer::Mouse) { return; }
                    input.release(window, cx, Some(e.position));
                    cx.stop_propagation();
                });
                window.on_mouse_event(move |e: &TouchDragEvent, phase, window, cx| {
                    let pointer = Pointer::Touch(e.start_position);
                    if e.phase == TouchPhase::Started {
                        if !phase.bubble() || window.default_prevented() || !hitbox.is_hovered_at(e.start_position, window)
                            || !self.start(pointer, window, cx) { return; }
                        window.prevent_default(); // claim this contact from scrolling
                    } else if phase.bubble() || !self.owns(pointer) { return; }
                    if e.phase == TouchPhase::Ended {
                        self.release(window, cx, Some(e.position));
                    } else if e.phase == TouchPhase::Cancelled || !self.still_current(window, cx) {
                        self.release(window, cx, None);
                    } else {
                        self.sample(e.position, window, cx);
                    }
                    cx.stop_propagation();
                });
            },
        ).absolute().top_0().left_0().size_full()
    }
}

/// Keep the track's layout slot while clipping it out of hit testing, Tab and a11y.
struct Aperture { track: AnyElement, input: PointerInput, focus: FocusHandle }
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
        let clipped = window.content_mask().bounds.intersect(&bounds);
        let visible = !clipped.is_empty();
        self.input.visible.set(visible && clipped == bounds);
        let admitted = self.input.available(window, cx);
        if !admitted || self.input.gesture.get().is_some_and(|g| !g.owns_focus(window, cx)) {
            let _ = self.input.panel.update(cx, |panel, cx| {
                if let Some(slider) = panel.thinking_slider.as_mut().filter(|slider| slider.is_origin(self.input.origin))
                    && slider.cancel_input() {
                    slider.sync_state(window, cx);
                    cx.notify();
                }
            });
        }
        if visible { self.track.prepaint(window, cx); }
        self.focus.clone().tab_stop(admitted);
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
