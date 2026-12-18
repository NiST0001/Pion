//! Smooth discrete wheel input against retained native viewport offsets.
use std::{cell::{Cell, RefCell}, rc::Rc, time::Instant};

use gpui::{
    App, Bounds, Canvas, DispatchPhase, Div, ElementId, Hitbox, HitboxBehavior, HitboxId,
    InteractiveElement, IntoElement, MouseDownEvent, ParentElement, Pixels, Point, ScrollEvent,
    ScrollHandle, ScrollSource, Size, Stateful, StatefulInteractiveElement, Styled,
    TouchDragEvent, Window, WindowId,
    canvas, div, px,
};
use gpui_base::{ScrollbarHandle, input::EditorScrollbarContext};
use pion_ui::scroll::SmoothScroll;

pub fn precise_scroll(event: &ScrollEvent) -> bool {
    // Wayland reports axis_discrete/value120 as Lines and continuous axes as
    // Pixels. Both can have Pointer source and Moved phase. GPUI touch pans
    // (including inertia) retain Touch source and must never be eased again.
    event.delta.precise() || event.source == ScrollSource::Touch
}

enum Target {
    Div(ScrollHandle),
    Horizontal(ScrollHandle),
    Editor(Option<EditorScrollbarContext>),
}
impl Target {
    fn viewport(&self) -> Option<(Bounds<Pixels>, Point<Pixels>, Point<Pixels>)> {
        match self {
            Self::Div(handle) => Some((handle.bounds(), handle.max_offset(), handle.offset())),
            Self::Horizontal(handle) => Some((handle.bounds(), swap(handle.max_offset()), swap(handle.offset()))),
            Self::Editor(Some(context)) => {
                let bounds = context.viewport_bounds();
                Some((
                    bounds,
                    (context.content_size() - bounds.size).into(),
                    context.offset(),
                ))
            }
            Self::Editor(None) => None,
        }
    }

    fn write(&self, offset: Point<Pixels>) {
        match self {
            Self::Div(handle) => handle.set_offset(offset),
            Self::Horizontal(handle) => handle.set_offset(swap(offset)),
            // This writes the retained ScrollHandle immediately, as Base's
            // stock scrollbar does. TextareaState::set_scroll_offset defers
            // an override of the next caret/layout pass; don't use it here.
            Self::Editor(Some(context)) => context.set_offset(offset),
            Self::Editor(None) => unreachable!("editor was measured before animating"),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Frame {
    viewport: Size<Pixels>,
    scale: f32,
}
impl Frame {
    fn read(window: &Window) -> Self {
        Self {
            viewport: window.viewport_size(),
            scale: window.scale_factor(),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Geometry {
    bounds: Bounds<Pixels>,
    range: Point<Pixels>,
    frame: Frame,
}

#[derive(Default)]
struct Motion {
    spring: SmoothScroll,
    geometry: Option<Geometry>,
    expected_offset: Point<Pixels>,
    last_time: Option<Instant>,
}
impl Motion {
    fn sync(&mut self, geometry: Geometry, offset: Point<Pixels>) {
        if self.geometry != Some(geometry) || self.expected_offset != offset {
            self.geometry = Some(geometry);
            self.expected_offset = offset;
            self.last_time = None;
            self.spring
                .set_bounds(-f64::from(geometry.range.y.max(px(0.)).as_f32()), 0.);
            self.spring.jump_to(f64::from(offset.y.as_f32()));
        }
    }

    fn rebase(&mut self, geometry: Geometry, offset: Point<Pixels>) {
        if self.geometry == Some(geometry) && self.expected_offset == offset { return; }
        if self.geometry.is_some_and(|old| old.bounds == geometry.bounds && old.frame == geometry.frame)
            && self.last_time.is_some()
        {
            self.geometry = Some(geometry);
            self.expected_offset = offset;
            self.spring.rebase(offset.y.as_f32().into(), -f64::from(geometry.range.y.as_f32()), 0.);
        } else {
            self.sync(geometry, offset);
        }
    }

    fn cancel(&mut self) {
        self.spring
            .jump_to(f64::from(self.expected_offset.y.as_f32()));
        self.last_time = None;
    }

    // True owns this packet even at an edge: the stock scroll listener must
    // not apply the packet to the native handle a second time.
    fn wheel(
        &mut self,
        event: &ScrollEvent,
        line_height: Pixels,
        editor: bool,
        now: Instant,
    ) -> bool {
        let delta = event.delta.pixel_delta(line_height);
        if precise_scroll(event) || (editor && delta.x != px(0.)) {
            // Base applies both components of mixed packets, even when Y
            // dominates. Keep those and horizontal-only packets wholly native.
            self.cancel();
            return false;
        }
        self.push(vertical_delta(delta, editor), now)
    }

    fn push(&mut self, dy: Pixels, now: Instant) -> bool {
        let Some(geometry) = self.geometry else { return false; };
        if geometry.range.y <= px(0.) || !dy.as_f32().is_finite() || dy == px(0.) {
            return false;
        }
        self.spring.scroll_by(f64::from(dy.as_f32()), false);
        if self.spring.is_animating() {
            self.last_time.get_or_insert(now);
        } else {
            self.last_time = None;
        }
        true
    }

    fn wheel_instant(&mut self, event: &ScrollEvent, line_height: Pixels) -> Option<Point<Pixels>> {
        self.cancel();
        let dy = vertical_delta(event.delta.pixel_delta(line_height), false);
        if !self.spring.scroll_by(f64::from(dy.as_f32()), true) {
            return None;
        }
        self.changed_offset()
    }

    fn tick(&mut self, now: Instant) -> Option<Point<Pixels>> {
        let last = self.last_time.take()?;
        self.spring
            .advance(now.saturating_duration_since(last).as_secs_f64(), true);
        self.last_time = self.spring.is_animating().then_some(now);
        self.changed_offset()
    }

    fn changed_offset(&mut self) -> Option<Point<Pixels>> {
        let y = px(self.spring.position() as f32);
        if y == self.expected_offset.y {
            return None;
        }
        self.expected_offset.y = y;
        Some(self.expected_offset)
    }
}

fn vertical_delta(delta: Point<Pixels>, editor: bool) -> Pixels {
    // Match a native Div with only vertical overflow scrolling enabled.
    if !editor && delta.y == px(0.) { delta.x } else { delta.y }
}

/// Isolate a composite overlay without stealing its children's wheel offer.
/// The front witness includes its inherited clip and sits above even occluding
/// children. Register the handler behind those children for Bubble ordering.
pub fn wheel_boundary<F: Fn() + 'static>(handoff: F)
    -> (impl IntoElement + use<F>, impl IntoElement + use<F>) {
    let front = Rc::new(Cell::new(None::<HitboxId>));
    let witness = front.clone();
    let handoff = Rc::new(handoff);
    let listener = canvas(|_, _, _| (), move |_, _, window, _| {
        let Some(hitbox) = witness.get() else { return; };
        let handoff = handoff.clone();
        window.on_mouse_event(move |_: &ScrollEvent, phase, window, cx| {
            if !hitbox.should_handle_scroll(window) || gpui_base::active_focus_trap(window, cx).is_some() { return; }
            match phase {
                DispatchPhase::Capture => handoff(),
                DispatchPhase::Bubble => cx.stop_propagation(),
            }
        });
    }).absolute().inset_0();
    let witness = canvas(move |bounds, window, _| {
        let visible = bounds.intersect(&window.content_mask().bounds);
        front.set((visible.size.width > px(0.) && visible.size.height > px(0.))
            .then(|| window.insert_hitbox(bounds, HitboxBehavior::Normal).id));
    }, |_, _, _, _| {}).absolute().inset_0();
    (listener, witness)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WheelHitbox {
    TargetViewport,
    Canvas,
}

struct State {
    target: Target,
    motion: Motion,
    enabled: bool,
    pending: bool,
    host_focus: Option<Option<gpui::FocusHandle>>,
    editor_hitbox: Option<(WindowId, HitboxId)>,
    both_axes: bool,
}
impl State {
    fn discrete(&mut self, event: &ScrollEvent, line_height: Pixels, now: Instant) -> bool {
        if matches!(self.target, Target::Horizontal(_)) {
            if precise_scroll(event) { self.motion.cancel(); return false; }
            let delta = swap(event.delta.pixel_delta(line_height));
            self.motion.push(vertical_delta(delta, false), now)
        } else {
            self.motion.wheel(event, line_height, matches!(self.target, Target::Editor(_)), now)
        }
    }

    fn sync(&mut self, frame: Frame) {
        if let Some((bounds, range, offset)) = self.target.viewport() {
            self.motion.sync(
                Geometry {
                    bounds,
                    range,
                    frame,
                },
                offset,
            );
        } else {
            self.motion = Motion::default();
        }
    }
}

fn swap(p: Point<Pixels>) -> Point<Pixels> { gpui::point(p.y, p.x) }

/// For non-Div surfaces (terminal rows, canvas and timeline). The owner
/// supplies the displayed coordinate so a seek or drag supersedes motion.
#[derive(Default)]
pub struct WheelAxis {
    spring: SmoothScroll,
    expected: f32,
    last: Option<Instant>,
}

impl WheelAxis {
    pub fn cancel(&mut self) { self.last = None; }

    pub fn wheel(&mut self, position: f32, delta: f32, bounds: (f32, f32), immediate: bool) -> f32 {
        self.spring.set_bounds(bounds.0.into(), bounds.1.into());
        if self.last.is_none() || self.expected != position || immediate {
            self.spring.jump_to(position.into());
        }
        self.spring.scroll_by(delta.into(), immediate);
        if self.spring.is_animating() { self.last.get_or_insert_with(Instant::now); }
        else { self.cancel(); }
        // A discrete packet only changes the target. The terminal may
        // have rounded the last frame to a whole displayed row.
        self.expected = if immediate { self.spring.position() as f32 } else { position };
        self.expected
    }

    pub fn advance(&mut self, position: f32, rows: bool, window: &mut Window) -> Option<f32> {
        let last = self.last.take()?;
        if self.expected != position || !window.is_window_active() || !window.is_visible() { return None; }
        let now = Instant::now();
        self.spring.advance(now.duration_since(last).as_secs_f64(), true);
        if self.spring.is_animating() {
            self.last = Some(now);
            window.request_animation_frame();
        }
        let next = self.spring.position() as f32;
        self.expected = if rows { next.round() } else { next };
        (self.expected != position).then_some(self.expected)
    }
}

/// Keep Base's caret, IME and scrollbar on the same retained offset.
pub fn textarea(window: &mut Window, cx: &mut gpui::Context<gpui_base::input::TextareaState>) -> gpui_base::input::TextareaState {
    use gpui::EntityInputHandler;
    let mut state = gpui_base::input::TextareaState::new(window, cx);
    let editor = cx.weak_entity();
    let scroll = SmoothScrollHandle::editor();
    state.set_scrollbar_renderer(Some(Rc::new(move |context, window, cx| {
        let bar = gpui_base::Scrollbar::new(&context).axis(context.axis());
        let (marked, height) = editor.update(cx, |input, cx|
            (input.marked_text_range(window, cx).is_some(), input.line_height())).unwrap();
        scroll.set_animation_enabled(!marked && !cx.reduce_motion() && cx.try_global::<ForcedScrollColors>().is_none());
        scroll.measure_editor(context, window);
        div().size_full().child(bar).child(scroll.wheel_listener(false, move |_| height)).into_any_element()
    })));
    state
}

pub struct ForcedScrollColors;
impl gpui::Global for ForcedScrollColors {}

/// Retain the spring for the lifetime of the viewport, including anonymous
/// native offsets. Explicit handles still own reveals and scrollbar writes.
pub trait SmoothViewport {
    fn smooth_xy(self, window: &mut Window, cx: &mut App) -> Self;
    fn smooth_y(self, window: &mut Window, cx: &mut App, handle: Option<&ScrollHandle>) -> Self;
    fn smooth_x(self, window: &mut Window, cx: &mut App, handle: Option<&ScrollHandle>) -> Self;
}

impl SmoothViewport for Stateful<Div> {
    fn smooth_xy(self, window: &mut Window, cx: &mut App) -> Self {
        let id = gpui::Element::id(&self).unwrap();
        let wheel = SmoothScrollHandle::retained(id, None, false, window, cx);
        wheel.0.borrow_mut().both_axes = true;
        self.overflow_scroll().track_scroll(&wheel.native()).child(wheel.wheel_listener(false, |_| None))
    }
    fn smooth_y(self, window: &mut Window, cx: &mut App, handle: Option<&ScrollHandle>) -> Self {
        viewport(self.overflow_y_scroll(), window, cx, handle, false)
    }
    fn smooth_x(self, window: &mut Window, cx: &mut App, handle: Option<&ScrollHandle>) -> Self {
        viewport(self.overflow_x_scroll(), window, cx, handle, true)
    }
}

fn viewport(view: Stateful<Div>, window: &mut Window, cx: &mut App, handle: Option<&ScrollHandle>, horizontal: bool) -> Stateful<Div> {
    let id = gpui::Element::id(&view).unwrap();
    let smooth = SmoothScrollHandle::retained(id, handle, horizontal, window, cx);
    view.track_scroll(&smooth.native()).child(smooth.wheel_listener(false, |_| None))
}

#[derive(Clone)]
pub struct SmoothScrollHandle(Rc<RefCell<State>>);

impl Default for SmoothScrollHandle {
    fn default() -> Self { Self::new(ScrollHandle::new()) }
}

impl SmoothScrollHandle {
    pub fn new(native: ScrollHandle) -> Self {
        Self::with_target(Target::Div(native))
    }
    pub fn retained(id: impl Into<ElementId>, handle: Option<&ScrollHandle>, horizontal: bool, window: &mut Window, cx: &mut App) -> Self {
        let state = window.use_keyed_state(id, cx, |_, _| Self::default());
        let smooth = state.read(cx).clone();
        let native = handle.cloned().unwrap_or_else(|| smooth.native());
        let mut s = smooth.0.borrow_mut();
        if !s.both_axes {
            s.target = if horizontal { Target::Horizontal(native) } else { Target::Div(native) };
        }
        drop(s);
        smooth.set_animation_enabled(!cx.reduce_motion() && cx.try_global::<ForcedScrollColors>().is_none());
        smooth
    }
    pub fn editor() -> Self {
        Self::with_target(Target::Editor(None))
    }
    /// The host admits visible, active input and owns the reading receipts
    /// and frame pump. No listener or additional callback is installed here.
    pub fn host_wheel(&self, event: &ScrollEvent, window: &Window) -> bool {
        let mut s = self.0.borrow_mut();
        if !s.enabled { return false; }
        s.sync(Frame::read(window));
        s.motion.wheel(event, window.line_height(), true, Instant::now())
    }
    /// Only the history layout knows when an extent change is anchored.
    pub fn rebase_history(&self, offset: Point<Pixels>, window: &Window) {
        let mut s = self.0.borrow_mut();
        if let Some((bounds, range, _)) = s.target.viewport() {
            s.motion.rebase(Geometry { bounds, range, frame: Frame::read(window) }, offset);
        }
    }
    pub fn measure_host(&self, window: &Window, cx: &App) {
        let mut s = self.0.borrow_mut();
        let focus = window.focused(cx);
        if s.host_focus.as_ref().is_some_and(|old| old != &focus) { s.motion.cancel(); }
        s.host_focus = Some(focus);
        s.sync(Frame::read(window));
    }
    /// Called only by the retained owner's existing host advance. External
    /// placements and changing extents retire the target before any write.
    pub fn advance_host(&self, admitted: bool) -> (bool, bool) {
        let mut s = self.0.borrow_mut();
        if !admitted || !s.enabled {
            s.motion.cancel();
            return (false, false);
        }
        if let Some(geometry) = s.motion.geometry { s.sync(geometry.frame); }
        let changed = if let Some(offset) = s.motion.tick(Instant::now()) {
            s.target.write(offset);
            true
        } else { false };
        (changed, s.motion.last_time.is_some())
    }
    pub fn native(&self) -> ScrollHandle {
        match &self.0.borrow().target {
            Target::Div(handle) | Target::Horizontal(handle) => handle.clone(),
            Target::Editor(_) => unreachable!("only a Div owns a public ScrollHandle"),
        }
    }
    fn with_target(target: Target) -> Self {
        Self(Rc::new(RefCell::new(State {
            target,
            motion: Motion::default(),
            enabled: false,
            pending: false,
            host_focus: None,
            editor_hitbox: None,
            both_axes: false,
        })))
    }
    pub fn measure_editor(&self, context: EditorScrollbarContext, window: &Window) {
        let mut s = self.0.borrow_mut();
        s.target = Target::Editor(Some(context));
        // Base's scrollbar prepaint has already reconciled the caret offset.
        s.sync(Frame::read(window));
    }
    pub fn cancel(&self) {
        self.0.borrow_mut().motion.cancel();
    }
    pub fn set_animation_enabled(&self, enabled: bool) {
        let mut s = self.0.borrow_mut();
        s.enabled = enabled;
        if !enabled {
            s.motion.cancel();
        }
    }

    /// First child of the unpadded Textarea slot, behind the Textarea and
    /// its scrollbar. The slot has the same layout bounds as the editor.
    /// Use a normal hitbox so the editor's container still sees drag/drop.
    /// History checks this hitbox in Capture; the Bubble fallback protects any
    /// other native scrollers behind it when Base declines a packet.
    pub fn editor_wheel_boundary(&self) -> impl IntoElement + use<> {
        let owner = self.clone();
        canvas(
            |bounds, window, _| {
                (bounds.size.width > px(0.) && bounds.size.height > px(0.))
                    .then(|| window.insert_hitbox(bounds, HitboxBehavior::Normal).id)
            },
            move |_, hitbox, window, _| {
                owner.0.borrow_mut().editor_hitbox =
                    hitbox.map(|id| (window.window_handle().window_id(), id));
                if let Some(hitbox) = hitbox {
                    window.on_mouse_event(move |_: &ScrollEvent, phase, window, cx| {
                        if phase == DispatchPhase::Bubble && hitbox.should_handle_scroll(window) {
                            cx.stop_propagation();
                        }
                    });
                }
            },
        )
        .absolute()
        .inset_0()
    }

    pub fn editor_owns_scroll(&self, window: &Window) -> bool {
        // IDs are window-local and stay unique across rendered frames. A
        // parked editor's last ID is absent from the current hit test; mask
        // clipping and frontmost occlusion are applied by GPUI itself.
        self.0.borrow().editor_hitbox.is_some_and(|(id, hitbox)| {
            id == window.window_handle().window_id() && hitbox.should_handle_scroll(window)
        })
    }

    /// Build the native viewport before appending its scrolled content.
    /// Bubble dispatch runs front to back: nested content, then this listener,
    /// then the native Div fallback for packets the smooth adapter declines.
    pub fn vertical_viewport(&self, id: impl Into<ElementId>, blocked: bool) -> Stateful<Div> {
        div().id(id).overflow_y_scroll().track_scroll(&self.native())
            .child(self.wheel_listener(blocked, |_| None))
    }

    /// In a tracked Div, paint as the first child, below nested content but
    /// above the Div's native bubble listener. In the composer, paint just
    /// above the Textarea; deferred popovers still get the first bubble offer.
    /// Always anchor the hitbox to the native viewport, even inside a Div's
    /// translated content. This element contributes nothing to layout.
    pub fn wheel_listener(
        &self,
        blocked: bool,
        line_height: impl Fn(&App) -> Option<Pixels> + 'static,
    ) -> impl IntoElement {
        self.wheel_canvas(WheelHitbox::TargetViewport, blocked, line_height)
            .absolute()
            .size(px(0.))
    }

    /// Replaces native wheel handling for a tracked vertical Div with hidden
    /// overflow. Put this first in the positioned, clipped destination page.
    /// Its own layout and inherited mask define the wheel area; the tracked
    /// Div still supplies the range and offset, including scrollbar writes.
    /// Disabling animation (e.g. forced colors) leaves immediate scroll on.
    /// `blocked` keeps isolation while suppressing offset writes.
    pub fn wheel_listener_in_bounds(
        &self,
        blocked: bool,
        line_height: impl Fn(&App) -> Option<Pixels> + 'static,
    ) -> impl IntoElement {
        self.wheel_canvas(WheelHitbox::Canvas, blocked, line_height)
            .absolute()
            .inset_0()
            .size_full()
    }

    fn wheel_canvas(
        &self,
        area: WheelHitbox,
        blocked: bool,
        line_height: impl Fn(&App) -> Option<Pixels> + 'static,
    ) -> Canvas<Option<Hitbox>> {
        let measure = self.clone();
        let scroll = self.clone();
        canvas(
            move |bounds, window, _| {
                let mut s = measure.0.borrow_mut();
                s.sync(Frame::read(window));
                let geometry = s.motion.geometry?;
                let bounds = match area {
                    WheelHitbox::TargetViewport => geometry.bounds,
                    WheelHitbox::Canvas => {
                        let visible = bounds.intersect(&window.content_mask().bounds);
                        if blocked || visible.is_empty() {
                            s.motion.cancel();
                        }
                        if visible.is_empty() {
                            return None;
                        }
                        visible
                    }
                };
                Some(window.insert_hitbox(bounds, HitboxBehavior::Normal))
            },
            move |_, hitbox, window, _| {
                let Some(hitbox) = hitbox else {
                    return;
                };
                let cancel = scroll.clone();
                window.on_mouse_event(move |_: &MouseDownEvent, phase, _, _| {
                    if phase == DispatchPhase::Capture {
                        cancel.cancel();
                    }
                });
                let cancel = scroll.clone();
                window.on_mouse_event(move |_: &TouchDragEvent, phase, _, _| {
                    if phase == DispatchPhase::Capture {
                        cancel.cancel();
                    }
                });
                let scroll = scroll.clone();
                window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                    if !hitbox.should_handle_scroll(window) {
                        return;
                    }
                    if phase == DispatchPhase::Capture {
                        if blocked || precise_scroll(event) {
                            scroll.cancel();
                        }
                        if blocked {
                            cx.stop_propagation();
                        }
                    } else {
                        let owned = area == WheelHitbox::Canvas;
                        let handled = scroll.scroll_event(
                            event, line_height(cx), owned, owned && cx.reduce_motion(), window,
                        );
                        // The bounded adapter is the only wheel owner in its
                        // clip, including no-overflow and outward edge packets.
                        if handled || owned {
                            cx.stop_propagation();
                        }
                    }
                });
            },
        )
    }

    fn scroll_event(
        &self,
        event: &ScrollEvent,
        line_height: Option<Pixels>,
        owned: bool,
        reduced: bool,
        window: &mut Window,
    ) -> bool {
        let handled = {
            let mut s = self.0.borrow_mut();
            if (!owned && !s.enabled) || !window.is_window_active() || !window.is_visible() {
                s.motion.cancel();
                return false;
            }
            let frame = Frame::read(window);
            // Events during a resize can still hit the last painted viewport.
            if s.motion
                .geometry
                .is_some_and(|geometry| geometry.frame != frame)
            {
                s.motion.cancel();
                return false;
            }
            let line_height = line_height.unwrap_or_else(|| window.line_height());
            if s.both_axes {
                let delta = event.delta.pixel_delta(line_height);
                let horizontal = delta.x.abs() > delta.y.abs();
                if horizontal != matches!(s.target, Target::Horizontal(_)) {
                    s.target = match &s.target {
                        Target::Div(handle) => Target::Horizontal(handle.clone()),
                        Target::Horizontal(handle) => Target::Div(handle.clone()),
                        Target::Editor(_) => unreachable!(),
                    };
                    s.motion = Motion::default();
                }
            }
            s.sync(frame);
            if owned && (!s.enabled || reduced || precise_scroll(event)) {
                if let Some(offset) = s.motion.wheel_instant(event, line_height) {
                    s.target.write(offset);
                    window.refresh();
                }
                return true;
            }
            s.discrete(event, line_height, Instant::now())
        };
        if handled {
            Self::schedule(&self.0, window);
        }
        handled
    }

    fn schedule(owner: &Rc<RefCell<State>>, window: &Window) {
        {
            let mut s = owner.borrow_mut();
            if s.pending || s.motion.last_time.is_none() {
                return;
            }
            s.pending = true;
        }
        let weak = Rc::downgrade(owner);
        // GPUI wakes the platform even on an idle/static wallpaper. Only an
        // actual native offset write needs to dirty the window for a draw.
        window.on_next_frame(move |window, _| {
            let Some(owner) = weak.upgrade() else {
                return;
            };
            let active = {
                let mut s = owner.borrow_mut();
                s.pending = false;
                if !s.enabled || !window.is_visible() || !window.is_window_active() {
                    s.motion.cancel();
                    return;
                }
                s.sync(Frame::read(window));
                if let Some(offset) = s.motion.tick(Instant::now()) {
                    s.target.write(offset);
                    window.refresh();
                }
                s.motion.last_time.is_some()
            };
            if active {
                Self::schedule(&owner, window);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{ScrollDelta, TouchPhase, point, size};
    use std::time::Duration;

    fn geometry() -> Geometry {
        Geometry {
            bounds: Bounds::new(point(px(10.), px(20.)), size(px(100.), px(80.))),
            range: point(px(40.), px(500.)),
            frame: Frame {
                viewport: size(px(600.), px(400.)),
                scale: 1.,
            },
        }
    }
    fn lines(x: f32, y: f32) -> ScrollEvent {
        ScrollEvent {
            delta: ScrollDelta::Lines(point(x, y)),
            ..Default::default()
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn retained_nested_viewports_ease_only_the_inner_axis_and_keep_the_offset_on_redraw() {
        use gpui::{AnyWindowHandle, Context, PlatformInput, Render, WindowOptions, prelude::*};

        struct Probe(ScrollHandle, ScrollHandle, Option<SmoothScrollHandle>);
        impl Render for Probe {
            fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                let wheel = SmoothScrollHandle::retained("inner", Some(&self.1), true, window, cx);
                self.2 = Some(wheel.clone());
                div().id("outer").w(px(140.)).h(px(100.)).smooth_y(window, cx, Some(&self.0))
                    .child(div().w_full().h(px(500.)).flex_none()
                        .child(div().id("inner").w_full().h(px(64.)).overflow_x_scroll().track_scroll(&self.1)
                            .child(wheel.wheel_listener(false, |_| None))
                            .child(div().w(px(600.)).h(px(48.)).flex_none())))
            }
        }

        gpui_platform::headless().run(|cx| {
            let win = cx.open_window(WindowOptions::default(), |_, cx|
                cx.new(|_| Probe(ScrollHandle::new(), ScrollHandle::new(), None))).unwrap();
            let view = win.entity(cx).unwrap();
            AnyWindowHandle::from(win).update(cx, |_, window, cx| {
                window.draw(cx).clear(cx);
                let Probe(outer, inner, wheel) = view.read(cx);
                let (outer, inner) = (outer.clone(), inner.clone());
                assert!(inner.max_offset().x > px(0.) && outer.max_offset().y > px(0.));
                let position = inner.bounds().center();
                // Headless windows stay inactive. Drive the admitted packet and
                // frame directly, then verify the native pixel fallback.
                let now = Instant::now();
                assert!(wheel.as_ref().unwrap().0.borrow_mut().discrete(&lines(0., -2.), px(20.), now));
                assert_eq!(inner.offset().x, px(0.));
                assert_eq!(outer.offset().y, px(0.));
                window.refresh();
                window.draw(cx).clear(cx);
                let mut state = view.read(cx).2.as_ref().unwrap().0.borrow_mut();
                let offset = state.motion.tick(now + Duration::from_millis(16)).unwrap();
                state.target.write(offset);
                drop(state);
                let first = inner.offset().x;
                assert!(first < px(0.) && first > px(-40.));
                window.dispatch_event(PlatformInput::Scroll(ScrollEvent { position,
                    delta: ScrollDelta::Pixels(point(px(0.), px(-15.))), ..Default::default() }), cx);
                assert_eq!(inner.offset().x, first - px(15.));
            }).unwrap();
            cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
        });
    }

    #[test]
    fn discrete_row_bursts_keep_fractional_motion_until_precise_takeover() {
        let mut wheel = WheelAxis::default();
        let bounds = (0., 100.);
        assert_eq!(wheel.wheel(0., 5., bounds, false), 0.);
        wheel.spring.advance(0.032, true);
        let displayed = wheel.spring.position().round() as f32;
        wheel.expected = displayed;
        assert_eq!(wheel.wheel(displayed, 4., bounds, false), displayed);
        assert_eq!(wheel.spring.target(), 9.);
        assert_eq!(wheel.wheel(displayed, 2., bounds, true), displayed + 2.);
        assert!(wheel.last.is_none());
    }

    #[test]
    fn history_extension_translates_an_active_spring_without_losing_velocity() {
        let mut motion = Motion::default();
        let mut geometry = geometry();
        let start = Instant::now();
        motion.sync(geometry, point(px(0.), px(-220.)));
        assert!(motion.wheel(&lines(0., 5.), px(20.), false, start));
        let first = motion.tick(start + Duration::from_millis(16)).unwrap();
        let mut uninterrupted = motion.spring.clone();
        uninterrupted.advance(0.016, true);
        geometry.range.y += px(4500.);
        motion.rebase(geometry, first - point(px(0.), px(4500.)));
        let second = motion.tick(start + Duration::from_millis(32)).unwrap();
        assert!((second.y.as_f32() + 4500. - uninterrupted.position() as f32).abs() < 0.001);
        assert!((motion.spring.target() + 4620.).abs() < 0.001);
        motion.rebase(geometry, second + point(px(0.), px(3600.)));
        assert!((motion.spring.target() + 1020.).abs() < 0.001);
        geometry.bounds.size.width += px(1.);
        motion.rebase(geometry, motion.expected_offset);
        assert!(motion.last_time.is_none());
    }

    #[test]
    fn discrete_burst_writes_multiple_native_offsets_and_settles_without_double_count() {
        let handle = ScrollHandle::new();
        let target = Target::Div(handle.clone());
        let mut motion = Motion::default();
        let start = Instant::now();
        handle.set_offset(point(px(-8.), px(0.)));
        // Test the production adapter with supplied layout (the public handle
        // can read its range, but only Div prepaint can set it).
        for event in [lines(0., -1.), lines(-2., 0.), lines(-7., -1.)] {
            motion.sync(geometry(), handle.offset());
            assert!(motion.wheel(&event, px(20.), false, start));
            assert_eq!(handle.offset().y, px(0.));
        }
        let mut writes = 0;
        for frame in 1..=70 {
            let previous = handle.offset();
            motion.sync(geometry(), previous);
            if let Some(offset) = motion.tick(start + Duration::from_millis(frame * 16)) {
                target.write(offset);
                assert!(handle.offset().y < previous.y && handle.offset().y >= px(-80.));
                assert_eq!(handle.offset().x, px(-8.));
                writes += 1;
            }
        }
        assert!(writes > 3);
        assert_eq!(handle.offset(), point(px(-8.), px(-80.)));
        assert!(motion.last_time.is_none());
    }

    #[test]
    fn host_admission_cancel_preserves_displayed_position_and_uses_no_private_pump() {
        let native = ScrollHandle::new();
        native.set_offset(point(px(0.), px(-25.)));
        let smooth = SmoothScrollHandle::new(native.clone());
        {
            let mut state = smooth.0.borrow_mut();
            state.enabled = true;
            state.motion.sync(geometry(), native.offset());
            assert!(state.motion.wheel(&lines(0., -3.), px(20.), true, Instant::now()));
        }
        assert_eq!(smooth.advance_host(false), (false, false));
        assert_eq!(native.offset().y, px(-25.));
        assert!(!smooth.0.borrow().pending);
        assert!(smooth.0.borrow().motion.last_time.is_none());
        let source = include_str!("scroll.rs");
        let host = source.split("pub fn host_wheel(").nth(1).unwrap().split("pub fn native(").next().unwrap();
        assert!(!host.contains("Self::schedule("));
        assert!(!host.contains("on_next_frame("));
    }

    #[test]
    fn external_offsets_range_bounds_scale_and_window_resize_retire_pending_ticks() {
        let start = Instant::now();
        for change in 0..6 {
            let mut geo = geometry();
            let mut motion = Motion::default();
            motion.sync(geo, point(px(-5.), px(0.)));
            assert!(motion.wheel(&lines(0., -5.), px(20.), true, start));
            let mut offset = motion.tick(start + Duration::from_millis(16)).unwrap();
            match change {
                0 => offset.y = px(-200.), // scrollbar / caret reveal
                1 => offset.x = px(-15.),  // external horizontal scroll
                2 => geo.range.y = px(50.),
                3 => geo.bounds.origin.y += px(1.),
                4 => geo.frame.scale = 2.,
                5 => geo.frame.viewport.height += px(1.),
                _ => unreachable!(),
            }
            motion.sync(geo, offset);
            assert!(motion.tick(start + Duration::from_millis(32)).is_none());
            assert!(motion.last_time.is_none());
            assert_eq!(motion.expected_offset, offset);
        }
    }

    #[test]
    fn instant_vertical_wheel_uses_current_offset_and_range_without_easing() {
        let now = Instant::now();
        let mut geo = geometry();
        let mut motion = Motion::default();
        let x = px(-8.);
        motion.sync(geo, point(x, px(-50.)));
        assert!(motion.wheel(&lines(0., -4.), px(20.), false, now));
        let pixel = ScrollEvent {
            delta: ScrollDelta::Pixels(point(px(-100.), px(-12.))),
            ..Default::default()
        };
        assert_eq!(motion.wheel_instant(&pixel, px(20.)), Some(point(x, px(-62.))));
        assert!(motion.tick(now + Duration::from_millis(16)).is_none());

        // A scrollbar placement or relayout can change both retained values.
        geo.range.y = px(100.);
        motion.sync(geo, point(x, px(-80.)));
        let touch = ScrollEvent { source: ScrollSource::Touch, ..lines(-2., 0.) };
        assert_eq!(motion.wheel_instant(&touch, px(20.)), Some(point(x, px(-100.))));
        assert_eq!(motion.wheel_instant(&touch, px(20.)), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn bounded_listener_claims_only_canvas_intersection_even_without_overflow() {
        use gpui::{AnyWindowHandle, Context, PlatformInput, Render, WindowBounds, WindowOptions, div, prelude::*};

        struct Probe(SmoothScrollHandle);
        impl Render for Probe {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div().id("bounded-wheel-viewport").relative().size_full().overflow_hidden().track_scroll(&self.0.native())
                    .child(div().absolute().left(px(64.)).w(px(100.)).h(px(100.)).overflow_hidden()
                        .child(div().absolute().left(px(-32.)).w(px(80.)).h_full()
                            .child(self.0.wheel_listener_in_bounds(false, |_| Some(px(20.))))))
            }
        }

        gpui_platform::headless().run(|cx| {
            let handle = ScrollHandle::new();
            let smooth = SmoothScrollHandle::new(handle.clone());
            let win = cx.open_window(WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(0.), px(0.)), size(px(320.), px(200.))))),
                ..Default::default()
            }, |_, cx| cx.new(|_| Probe(smooth))).unwrap();
            AnyWindowHandle::from(win).update(cx, |_, window, cx| {
                window.draw(cx).clear(cx);
                assert_eq!(handle.max_offset().y, px(0.));
                // Canvas [32, 112) and drawer clip [64, 164) overlap only here.
                for (x, propagates) in [(48., true), (64., false), (80., false), (112., true), (144., true)] {
                    let event = ScrollEvent { position: point(px(x), px(50.)), ..lines(0., -1.) };
                    assert_eq!(window.dispatch_event(PlatformInput::Scroll(event), cx).propagate, propagates);
                    assert_eq!(handle.offset().y, px(0.));
                }
            }).unwrap();
            cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
        });
    }

    #[test]
    fn editor_horizontal_mixed_pixel_and_touch_packets_passthrough_and_cancel() {
        let start = Instant::now();
        for event in [
            lines(-1., 0.),
            lines(-1., -3.),
            ScrollEvent {
                delta: ScrollDelta::Pixels(point(px(0.), px(-1.))),
                ..Default::default()
            },
            ScrollEvent {
                source: ScrollSource::Touch,
                touch_phase: TouchPhase::Moved,
                ..lines(0., -1.)
            },
        ] {
            let mut motion = Motion::default();
            motion.sync(geometry(), point(px(-8.), px(0.)));
            assert!(motion.wheel(&lines(0., -2.), px(20.), true, start));
            let displayed = motion.tick(start + Duration::from_millis(16)).unwrap();
            assert!(!motion.wheel(&event, px(20.), true, start + Duration::from_millis(18)));
            assert!(motion.tick(start + Duration::from_millis(32)).is_none());
            assert_eq!(motion.expected_offset, displayed);
        }
    }
}
