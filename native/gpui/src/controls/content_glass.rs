//! Layout-bound layers over the existing finite glass material.
use std::{cell::RefCell, rc::{Rc, Weak}};

use gpui::{AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId,
    IntoElement, LayoutId, Pixels, RenderOnce, Styled, Window, WindowId, canvas};
use pion_raytrace_lab::glass_surface::{ChatGlassSurface, GlassSurface};

use crate::chat_view::measure_local_glass;

pub(crate) const MAX_LAYERS: usize = gpui_wgpu::UnderlayFrame::MAX_GLASS_LAYERS;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SurfaceLevel { Base, Raised, BodyRaised, TranscriptRaised, BodyTranscriptRaised }

impl SurfaceLevel {
    pub(crate) fn depth(self) -> Option<f32> {
        match self { Self::Base => None, Self::Raised | Self::BodyRaised | Self::TranscriptRaised | Self::BodyTranscriptRaised => Some(0.36) }
    }
}

#[derive(Default)]
pub(crate) struct Snapshot {
    pub(crate) surfaces: Vec<(ChatGlassSurface, SurfaceLevel)>,
    scratch: Vec<(ChatGlassSurface, SurfaceLevel)>,
    generation: u64,
    accepting: bool,
}
pub(crate) type Frame = Rc<RefCell<Snapshot>>;

fn priority((face, level): &(ChatGlassSurface, SurfaceLevel)) -> (bool, f32) {
    let s = face.surface;
    let [l, t, r, b] = face.clip;
    let area = (r.min(s.x + s.width) - l.max(s.x)).max(0.)
        * (b.min(s.y + s.height) - t.max(s.y)).max(0.);
    (*level == SurfaceLevel::Base, area)
}

impl Snapshot {
    /// Also used by the window owner when hiding/failing/closing skips a draw.
    pub(crate) fn retire(&mut self) {
        self.generation = self.generation.checked_add(1).expect("glass frame generation exhausted");
        self.accepting = false;
        self.surfaces.clear();
        self.scratch.clear();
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
}

impl Lease {
    fn new(frame: &Frame, window: &Window) -> Self {
        let mut snapshot = frame.borrow_mut();
        snapshot.retire();
        Self { window: window.window_handle().window_id(), window_address: window,
            frame: Rc::downgrade(frame), generation: snapshot.generation, transcript: false, under_topbar: false }
    }

    fn deferred(mut self) -> Self {
        // Layout may itself run inside virtualized prepaint. Only an active
        // prepaint scope, never a saved lease, proves in-flow topbar ancestry.
        self.under_topbar = false;
        self
    }

    fn belongs_to(&self, window: &Window) -> bool {
        self.window == window.window_handle().window_id() && std::ptr::eq(self.window_address, window)
    }

    fn register(&self, bounds: Bounds<Pixels>, level: SurfaceLevel, radius: f32, window: &Window) {
        if !self.belongs_to(window) { return; }
        let Some(frame) = self.frame.upgrade() else { return; };
        let mut snapshot = frame.borrow_mut();
        if snapshot.generation != self.generation || !snapshot.accepting { return; }
        let Some(face) = measure_local_glass(bounds, window, |_, _| 0.) else { return; };
        let face = ChatGlassSurface { surface: GlassSurface {
            corner_radius: radius.max(0.).min(face.surface.width.min(face.surface.height) * 0.5), ..face.surface
        }, ..face };
        let level = match level {
            SurfaceLevel::Raised if self.transcript && self.under_topbar => SurfaceLevel::BodyTranscriptRaised,
            SurfaceLevel::Raised if self.transcript => SurfaceLevel::TranscriptRaised,
            SurfaceLevel::Raised if self.under_topbar => SurfaceLevel::BodyRaised,
            _ => level,
        };
        snapshot.push(face, level);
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

#[derive(gpui::IntoElement)]
struct Surface { level: SurfaceLevel, radius: f32 }

impl RenderOnce for Surface {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        // GPUI Deferred lays out its child under the collector, then takes it
        // out of the tree and prepaints it later (including gpui-base Popup).
        let lease = current(window).map(Lease::deferred);
        canvas(move |bounds, window, _| {
            if let Some(lease) = current(window).or(lease) {
                lease.register(bounds, self.level, self.radius, window);
            }
        }, |_, _, _, _| {}).absolute().inset_0().size_full()
    }
}

pub(crate) fn surface(level: SurfaceLevel, radius: f32) -> impl IntoElement + use<> {
    Surface { level, radius }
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
            let Snapshot { surfaces, scratch, .. } = &mut *snapshot;
            std::mem::swap(surfaces, scratch);
        }
    }
}

#[cfg(test)]
mod tests;
