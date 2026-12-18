//! Layout-bound layers over the existing finite glass material.
use std::{cell::RefCell, rc::{Rc, Weak}};

use gpui::{AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId,
    IntoElement, LayoutId, Pixels, RenderOnce, Styled, Window, WindowId, canvas};
use pion_raytrace_lab::glass_surface::{ChatGlassSurface, GlassPose, GlassSurface};

use crate::{chat_view::measure_local_glass, p4_models::panel_style::{PanelGlass, PanelLight, PickerGlass}};

/// Library panels (including the standalone graphics settings) mount the
/// window's usual optical surfaces, even when business services are absent.
pub(crate) fn install(cx: &mut App) {
    if cx.try_global::<PanelGlass>().is_some() { return; }
    cx.set_global(PanelLight(light));
    cx.set_global(PanelGlass {
        regular: |radius, lift| floating(radius, lift, false).into_any_element(),
        selection: |radius, lift| selection_card(radius, lift, false).into_any_element(),
        menu: |window, cx, radius| crate::glass_window::RootView::deferred_layer(
            window, cx, radius, Some(GlassPose::default().context_menu())).map(IntoElement::into_any_element),
        menu_item: |radius, lift| menu_item(radius, lift).into_any_element(),
        picker: |window, cx, radius| {
            let plate = crate::glass_window::RootView::deferred_layer(
                window, cx, radius, Some(GlassPose::default().picker()))?;
            Some(picker_glass(window, plate.into_any_element()))
        },
    });
}

pub(crate) const MAX_LAYERS: usize = gpui_wgpu::UnderlayFrame::MAX_GLASS_LAYERS;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SurfaceLevel { Base, Raised, SidebarOverlay, RequestRaised, PopupRaised, BodyRaised, TranscriptRaised, BodyTranscriptRaised }

impl SurfaceLevel {
    pub(crate) fn depth(self) -> Option<f32> {
        match self {
            Self::Base => None,
            Self::SidebarOverlay => Some(0.54),
            Self::RequestRaised => Some(0.59),
            Self::PopupRaised => Some(0.65),
            _ => Some(0.36),
        }
    }

    pub(crate) fn button(self, radius: f32, lift: f32) -> impl IntoElement + use<> {
        Surface { level: self, radius, lift, composer: false, material: Some(GlassPose::selection_card) }
    }
}

#[derive(Default)]
pub(crate) struct Snapshot {
    pub(crate) surfaces: Vec<(ChatGlassSurface, SurfaceLevel)>,
    scratch: Vec<(ChatGlassSurface, SurfaceLevel)>,
    pub(crate) poses: Vec<(ChatGlassSurface, GlassPose)>,
    pending_poses: Vec<(ChatGlassSurface, GlassPose)>,
    pub(crate) lights: Vec<pion_raytrace_lab::ui_material::UiLight>,
    pub(crate) lighting: bool,
    generation: u64,
    accepting: bool,
}
pub(crate) type Frame = Rc<RefCell<Snapshot>>;

fn priority((face, level): &(ChatGlassSurface, SurfaceLevel)) -> (bool, f32) {
    let area = visible_bounds(*face).map_or(0., |bounds| {
        f32::from(bounds.size.width) * f32::from(bounds.size.height)
    });
    (*level == SurfaceLevel::Base, area)
}

impl Snapshot {
    /// Also used by the window owner when hiding/failing/closing skips a draw.
    pub(crate) fn retire(&mut self) {
        self.generation = self.generation.checked_add(1).expect("glass frame generation exhausted");
        self.accepting = false;
        self.surfaces.clear();
        self.scratch.clear();
        self.poses.clear();
        self.pending_poses.clear();
        self.lights.clear();
    }

    fn push(&mut self, face: ChatGlassSurface, level: SurfaceLevel) {
        let next = (face, level);
        if self.scratch.contains(&next) { return; }
        if self.scratch.len() == MAX_LAYERS {
            // Keep parent plates and larger visible faces without moving a new
            // face ahead of any surviving, earlier face.
            let compare = |a, b| {
                let a = priority(a); let b = priority(b);
                a.0.cmp(&b.0).then(a.1.total_cmp(&b.1))
            };
            let weakest = self.scratch.iter().enumerate().min_by(|(_, a), (_, b)| compare(a, b))
                .map(|(index, _)| index).unwrap();
            if !compare(&next, &self.scratch[weakest]).is_gt() { return; }
            self.scratch.remove(weakest);
        }
        self.scratch.push(next);
    }
}

#[derive(Clone)]
struct Lease {
    window: WindowId,
    // Only compared during this draw. GPUI WindowIds are local to their App.
    window_address: *const Window,
    frame: Weak<RefCell<Snapshot>>,
    generation: u64,
    transcript: bool,
    under_topbar: bool,
    panel: Option<PanelProjection>,
}

impl Lease {
    fn new(frame: &Frame, window: &Window) -> Self {
        let mut snapshot = frame.borrow_mut();
        snapshot.retire();
        Self { window: window.window_handle().window_id(), window_address: window,
            frame: Rc::downgrade(frame), generation: snapshot.generation, transcript: false, under_topbar: false, panel: None }
    }

    fn deferred(mut self) -> Self {
        // Layout may itself run inside virtualized prepaint. Only an active
        // prepaint scope, never a saved lease, proves in-flow topbar ancestry.
        self.under_topbar = false;
        self.panel = None;
        self
    }

    fn belongs_to(&self, window: &Window) -> bool {
        self.window == window.window_handle().window_id() && std::ptr::eq(self.window_address, window)
    }

    fn register(&self, bounds: Bounds<Pixels>, level: SurfaceLevel, radius: f32, window: &Window) {
        self.register_control(bounds, bounds, Surface { level, radius, lift: 0., composer: false, material: None }, window);
    }

    fn control_level(&self, level: SurfaceLevel, composer: bool) -> SurfaceLevel {
        match level {
            SurfaceLevel::Raised if self.transcript && self.under_topbar => SurfaceLevel::BodyTranscriptRaised,
            SurfaceLevel::Raised if self.transcript => SurfaceLevel::TranscriptRaised,
            // ReplayBody also wraps the floating Composer. Model cards sit
            // above its replayed images, not in the body that feeds it.
            SurfaceLevel::Raised if self.under_topbar && !composer => SurfaceLevel::BodyRaised,
            _ => level,
        }
    }

    fn active_frame(&self, window: &Window) -> Option<Frame> {
        if !self.belongs_to(window) { return None; }
        let frame = self.frame.upgrade()?;
        let snapshot = frame.borrow();
        let active = snapshot.generation == self.generation && snapshot.accepting;
        drop(snapshot);
        active.then_some(frame)
    }

    fn register_control(&self, bounds: Bounds<Pixels>, anchor: Bounds<Pixels>, control: Surface, window: &Window) {
        let Surface { level, radius, lift, composer, material } = control;
        let Some(frame) = self.active_frame(window) else { return; };
        let mut snapshot = frame.borrow_mut();
        let Some(face) = measure_local_glass(bounds, window, |_, _| 0.) else { return; };
        let face = ChatGlassSurface { surface: GlassSurface {
            corner_radius: radius.max(0.).min(face.surface.width.min(face.surface.height) * 0.5), ..face.surface
        }, ..face };
        let level = self.control_level(level, composer);
        if lift == 0. && !composer && material.is_none() && self.panel.is_none() { return snapshot.push(face, level); }
        let (mut face, mut pose) = project_from(face, anchor, window.mouse_position(), lift, composer);
        if let Some(panel) = self.panel {
            // Compose a button's own lift before the common panel projection.
            // Resting labels already live inside the panel's paint span.
            face = panel.mount(face);
            pose = panel.pose;
        }
        let pose = material.map_or(pose, |apply| apply(pose));
        if lift > 0. {
            crate::p4_models::panel_style::project_label(bounds, face_bounds(face));
        }
        snapshot.push(face, level);
        snapshot.pending_poses.push((face, pose));
    }
}

thread_local! { static CURRENT: RefCell<Option<Lease>> = const { RefCell::new(None) }; }

struct ScopeGuard { previous: Option<Lease>, active: Option<Lease> }
impl ScopeGuard {
    fn enter(active: Option<Lease>) -> Self {
        let previous = CURRENT.with(|slot| slot.replace(active.clone()));
        Self { previous, active }
    }
}
impl Drop for ScopeGuard {
    fn drop(&mut self) {
        CURRENT.with(|slot| { slot.replace(self.previous.take()); });
        if std::thread::panicking()
            && let Some(active) = &self.active
            && let Some(frame) = active.frame.upgrade()
            && let Ok(mut snapshot) = frame.try_borrow_mut()
            && active.generation == snapshot.generation
        {
            snapshot.retire();
        }
    }
}

fn current(window: &Window) -> Option<Lease> {
    CURRENT.with(|slot| slot.borrow().as_ref().filter(|lease| lease.belongs_to(window)).cloned())
}

/// Coplanar detail on a Composer control. Its measured clip and the plate
/// share a Raised seat, so the gaps show the original glass without a new pass.
pub(crate) fn star(bounds: Bounds<Pixels>, window: &Window) {
    let Some(frame) = current(window).and_then(|lease| lease.active_frame(window)) else { return; };
    let Some(face) = measure_local_glass(bounds, window, |_, _| 0.) else { return; };
    let mut snapshot = frame.borrow_mut();
    snapshot.push(face, SurfaceLevel::Raised);
    snapshot.pending_poses.push((face, GlassPose::STAR));
}

pub(super) fn light_frame(window: &Window) -> Option<Frame> {
    current(window)?.active_frame(window).filter(|frame| frame.borrow().lighting)
}

/// Measured foreground lights share the window's normal light table and crop.
pub(crate) fn light(window: &Window, start: gpui::Point<Pixels>, end: Option<gpui::Point<Pixels>>,
    diameter: f32, power: f32, color: [f32; 3]) {
    use pion_raytrace_lab::ui_material::{UiLight, UiLightShape};
    if power <= 0. { return; }
    let Some(frame) = light_frame(window) else { return; };
    let mut frame = frame.borrow_mut();
    let viewport = window.viewport_size();
    let mask = window.content_mask().bounds;
    let shape = match end {
        Some(p) => UiLightShape::Segment { end: [p.x.into(), p.y.into()], stroke: diameter },
        None => UiLightShape::Disc { radius: diameter * 0.5 },
    };
    let lamp = UiLight { id: (1 << 40) + frame.lights.len() as u64,
        center: [start.x.into(), start.y.into()], viewport: [viewport.width.into(), viewport.height.into()],
        color, power, shape };
    if let Some(lamp) = lamp.clipped_to([mask.left(), mask.top(), mask.right(), mask.bottom()].map(f32::from)) {
        frame.lights.push(lamp);
    }
}

/// Scope only in-flow prepaint, including nested views. GPUI's deferred
/// prepaint runs outside this call and retains its original foreground role.
pub(crate) fn under_topbar(window: &mut Window, prepaint: impl FnOnce(&mut Window)) {
    let scoped = current(window).map(|mut lease| { lease.under_topbar = true; lease });
    let _scope = ScopeGuard::enter(scoped);
    prepaint(window);
}

/// For actual prepaint measurements (e.g. inline text ranges).
pub(crate) fn register(bounds: Bounds<Pixels>, level: SurfaceLevel, radius: f32, window: &Window) {
    if let Some(lease) = current(window) { lease.register(bounds, level, radius, window); }
}

#[derive(Clone, Copy, gpui::IntoElement)]
struct Surface { level: SurfaceLevel, radius: f32, lift: f32, composer: bool, material: Option<fn(GlassPose) -> GlassPose> }

impl RenderOnce for Surface {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        self.layer(current(window), std::convert::identity)
    }
}

impl Surface {
    fn layer<F: FnOnce(Bounds<Pixels>) -> Bounds<Pixels> + 'static>(self, lease: Option<Lease>, anchor: F) -> impl IntoElement + use<F> {
        // GPUI Deferred lays out its child under the collector, then takes it
        // out of the tree and prepaints it later (including gpui-base Popup).
        let lease = lease.map(Lease::deferred);
        canvas(move |bounds, window, _| {
            if let Some(lease) = current(window).or(lease) {
                lease.register_control(bounds, anchor(bounds), self, window);
            }
        }, move |bounds, _, window, _| {
            if self.lift > 0. { paint_lift(bounds, self.radius, self.lift, window); }
        }).absolute().inset_0().size_full()
    }
}

pub(crate) fn surface(level: SurfaceLevel, radius: f32) -> impl IntoElement + use<> {
    Surface { level, radius, lift: 0., composer: false, material: None }
}

/// The button keeps its layout and hit box; its label follows the projected face.
pub(crate) fn floating(radius: f32, lift: f32, composer: bool) -> impl IntoElement + use<> {
    Surface { level: SurfaceLevel::Raised, radius, lift, composer, material: None }
}

pub(crate) fn sidebar_overlay<F: FnOnce(Bounds<Pixels>) -> Bounds<Pixels> + 'static>(
    window: &Window, radius: f32, lift: f32, anchor: F,
) -> impl IntoElement + use<F> {
    Surface { level: SurfaceLevel::SidebarOverlay, radius, lift, composer: false, material: Some(GlassPose::sidebar_overlay) }.layer(current(window), anchor)
}

fn picker_glass(window: &Window, plate: AnyElement) -> PickerGlass {
    // UniformList creates its rows during deferred prepaint, after the
    // collector's layout scope. Carry the same lease as the plate.
    PickerGlass { plate, option: picker_option(window) }
}

pub(crate) fn picker_option(window: &Window) -> Rc<dyn Fn(f32, f32) -> AnyElement> {
    let lease = current(window);
    Rc::new(move |radius, lift| {
        Surface { level: SurfaceLevel::PopupRaised, radius, lift, composer: false, material: Some(GlassPose::picker) }
            .layer(lease.clone(), std::convert::identity).into_any_element()
    })
}

pub(crate) fn menu_item(radius: f32, lift: f32) -> impl IntoElement + use<> {
    Surface { level: SurfaceLevel::PopupRaised, radius, lift, composer: false, material: Some(GlassPose::context_menu) }
}

pub(crate) fn selection_card(radius: f32, lift: f32, composer: bool) -> impl IntoElement + use<> {
    Surface { level: SurfaceLevel::Raised, radius, lift, composer, material: Some(GlassPose::selection_card) }
}

fn face_bounds(face: ChatGlassSurface) -> Bounds<Pixels> {
    let s = face.surface;
    gpui::bounds(gpui::point(gpui::px(s.x), gpui::px(s.y)), gpui::size(gpui::px(s.width), gpui::px(s.height)))
}

pub(crate) fn visible_bounds(face: ChatGlassSurface) -> Option<Bounds<Pixels>> {
    let [l, t, r, b] = face.clip.map(gpui::px);
    let clip = Bounds::new(gpui::point(l, t), gpui::size(r - l, b - t));
    let bounds = face_bounds(face).intersect(&clip);
    (!bounds.is_empty()).then_some(bounds)
}

pub(crate) fn project(face: ChatGlassSurface, pointer: gpui::Point<Pixels>, lift: f32, model: bool) -> (ChatGlassSurface, GlassPose) {
    project_from(face, face_bounds(face), pointer, lift, model)
}

#[derive(Clone, Copy)]
pub(crate) struct PanelProjection {
    source: Bounds<Pixels>,
    target: Bounds<Pixels>,
    pub pose: GlassPose,
}

impl PanelProjection {
    pub fn new(face: ChatGlassSurface, window: &Window, lift: f32) -> (ChatGlassSurface, Self) {
        let (target, pose) = project(face, window.mouse_position(), lift, false);
        (target, Self { source: face_bounds(face), target: face_bounds(target), pose })
    }

    fn mount(self, mut face: ChatGlassSurface) -> ChatGlassSurface {
        let map = |b| crate::p4_models::panel_style::project_bounds(b, self.source, self.target);
        let rect = map(face_bounds(face));
        let s = &mut face.surface;
        (s.x, s.y, s.width, s.height) = (rect.left().into(), rect.top().into(), rect.size.width.into(), rect.size.height.into());
        s.corner_radius = s.corner_radius.min(s.width.min(s.height) * 0.5);
        let [l, t, r, b] = face.clip.map(gpui::px);
        let clip = map(Bounds::from_corners(gpui::point(l, t), gpui::point(r, b)).intersect(&self.source));
        face.clip = [clip.left(), clip.top(), clip.right(), clip.bottom()].map(f32::from);
        face
    }

    pub fn prepaint(self, window: &mut Window, child: impl FnOnce(&mut Window)) {
        let scoped = current(window).map(|mut lease| { lease.panel = Some(self); lease });
        let _scope = ScopeGuard::enter(scoped);
        child(window);
    }

    pub fn paint(self, window: &mut Window, child: impl FnOnce(&mut Window)) {
        gpui_wgpu::paint_projected_panel(window, self.source, self.target, child);
    }
}

fn project_from(mut face: ChatGlassSurface, anchor: Bounds<Pixels>, pointer: gpui::Point<Pixels>, lift: f32, model: bool) -> (ChatGlassSurface, GlassPose) {
    let s = &mut face.surface;
    let original = *s;
    let axis = |p: Pixels, origin: Pixels, span: Pixels, extent: f32| {
        let t = (2. * (p - origin) / span - 1.).clamp(-1., 1.) * lift;
        // Orthographic foreshortening of a plane with slope 0.19 * t.
        let delta = (extent.min(160.) * 0.012 * lift - extent * (1. - (0.19 * t).cos())).max(-5.);
        (t, delta)
    };
    let (x, dw) = axis(pointer.x, anchor.left(), anchor.size.width, s.width);
    let (y, dh) = axis(pointer.y, anchor.top(), anchor.size.height, s.height);
    // Use the room around fully visible controls. A real scrolling cut
    // stays fixed and never pulls a partially visible row into the viewport.
    let project_axis = |origin: f32, span: f32, shift: f32, delta: f32, lo: f32, hi: f32| {
        let start = origin + shift - delta * 0.5;
        if origin < lo || origin + span > hi { return (start, span + delta); }
        let length = (span + delta).min(hi - lo);
        (start.max(lo).min((hi - length).max(lo)), length)
    };
    let [l, t, r, b] = face.clip;
    (s.x, s.width) = project_axis(original.x, original.width, 3. * x, dw, l, r);
    (s.y, s.height) = project_axis(original.y, original.height, 2. * y - 4. * lift, dh, t, b);
    s.corner_radius = s.corner_radius.min(s.width.min(s.height) * 0.5);
    (face, GlassPose::new([x, -y], lift, model))
}

pub(crate) fn paint_lift(bounds: Bounds<Pixels>, radius: f32, lift: f32, window: &mut Window) {
    // GPUI drop shadows also fill their interior. Clip to the exposed strip
    // below the rising face so the foreground and glass remain unobscured.
    let mut strip = bounds;
    strip.origin.y = bounds.bottom() - gpui::px(1.5 * lift);
    strip.size.height = gpui::px(10.);
    window.with_content_mask(Some(gpui::ContentMask { bounds: strip }), |window| {
        window.paint_drop_shadows(bounds, gpui::px(radius).into(), &[gpui::BoxShadow {
            color: gpui::rgb(0x080808).opacity(0.48 * lift).into(),
            offset: gpui::point(gpui::px(0.), gpui::px(2. * lift)),
            blur_radius: gpui::px(4.), spread_radius: gpui::px(-1.), inset: false,
        }]);
    });
}

pub(crate) fn register_floating(bounds: Bounds<Pixels>, radius: f32, lift: f32, window: &Window) {
    if let Some(lease) = current(window) {
        lease.register_control(bounds, bounds, Surface {
            level: SurfaceLevel::Raised, radius, lift, composer: false, material: Some(GlassPose::selection_card),
        }, window);
    }
}

/// Mark the measured transcript subtree without adding a layout box or
/// changing its paint order. Collector producers must run their actual
/// prepaint each frame; GPUI cached view replay does not register surfaces.
pub(crate) fn transcript(child: impl IntoElement) -> impl IntoElement {
    Transcript { child: child.into_any_element() }
}

struct Transcript { child: AnyElement }

impl Transcript {
    fn lease(window: &Window) -> Option<Lease> {
        current(window).map(|mut lease| { lease.transcript = true; lease })
    }
}

impl IntoElement for Transcript { type Element = Self; fn into_element(self) -> Self { self } }
impl Element for Transcript {
    type RequestLayoutState = Option<Lease>;
    type PrepaintState = ();
    fn id(&self) -> Option<ElementId> { None }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> { None }
    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, Self::RequestLayoutState) {
        let lease = Self::lease(window);
        let _scope = ScopeGuard::enter(lease.clone());
        (self.child.request_layout(window, cx), lease)
    }
    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, lease: &mut Self::RequestLayoutState, window: &mut Window, cx: &mut App) {
        // Carry the original scoped lease if GPUI deferred this subtree.
        let scoped = Self::lease(window).or_else(|| lease.as_ref()
            .filter(|lease| lease.belongs_to(window)).cloned().map(Lease::deferred));
        let _scope = ScopeGuard::enter(scoped);
        self.child.prepaint(window, cx);
    }
    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut Self::RequestLayoutState, _: &mut (), window: &mut Window, cx: &mut App) {
        self.child.paint(window, cx);
    }
}

pub(crate) fn collect(child: impl IntoElement, frame: Frame, enabled: bool) -> impl IntoElement {
    LayerTree { child: child.into_any_element(), frame, enabled }
}

struct LayerTree { child: AnyElement, frame: Frame, enabled: bool }

impl IntoElement for LayerTree { type Element = Self; fn into_element(self) -> Self { self } }
impl Element for LayerTree {
    type RequestLayoutState = Lease;
    type PrepaintState = ();
    fn id(&self) -> Option<ElementId> { None }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> { None }
    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, Lease) {
        let lease = Lease::new(&self.frame, window);
        let _scope = ScopeGuard::enter(self.enabled.then(|| lease.clone()));
        (self.child.request_layout(window, cx), lease)
    }
    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, lease: &mut Lease, window: &mut Window, cx: &mut App) {
        // The host supplies visibility and forced-color eligibility, and
        // retires directly on transitions that can skip drawing altogether.
        let enabled = self.enabled && lease.belongs_to(window);
        {
            let mut snapshot = self.frame.borrow_mut();
            if snapshot.generation == lease.generation { snapshot.accepting = enabled; }
        }
        let _scope = ScopeGuard::enter(enabled.then(|| lease.clone()));
        self.child.prepaint(window, cx);
    }
    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, lease: &mut Lease, _: &mut (), window: &mut Window, cx: &mut App) {
        // All GPUI deferred prepaint rounds precede root paint. Close the
        // draft here and publish only if root paint reaches the end.
        let complete = {
            let mut snapshot = self.frame.borrow_mut();
            snapshot.generation == lease.generation && lease.belongs_to(window)
                && std::mem::take(&mut snapshot.accepting)
        };
        self.child.paint(window, cx);
        let mut snapshot = self.frame.borrow_mut();
        if complete && snapshot.generation == lease.generation {
            let Snapshot { surfaces, scratch, poses, pending_poses, .. } = &mut *snapshot;
            std::mem::swap(surfaces, scratch);
            std::mem::swap(poses, pending_poses);
            // on_hover only fires when crossing the hitbox. Continue tracking
            // the pointer inside a settled face without an idle frame loop.
            if poses.iter().any(|(_, pose)| pose.lifted()) {
                let last = window.mouse_position();
                window.on_mouse_event(move |event: &gpui::MouseMoveEvent, phase, window, _| {
                    if phase == gpui::DispatchPhase::Capture && event.position != last { window.refresh(); }
                });
            }
        }
    }
}

#[cfg(test)]
mod tests;
