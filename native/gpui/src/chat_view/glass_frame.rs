//! Measure and publish chat glass and status lights from GPUI prepaint.

use std::{cell::{Cell, RefCell}, rc::Rc};

use gpui::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId,
    IntoElement, LayoutId, Pixels, Styled, Window, canvas,
};
use pion_raytrace_lab::{glass_surface::{ChatGlassSurface, GlassSurface}, ui_material::UiLight};

pub type ChatFrameState = Rc<RefCell<ChatFrameSnapshot>>;

#[derive(Default)]
pub struct ChatFrameSnapshot {
    pub glass: Vec<ChatGlassSurface>,
    // Navigation controls reserve slots independently of transcript bubbles.
    pub history_marks: Vec<ChatGlassSurface>,
    pub history_mark_lights: Vec<UiLight>,
    pub status_lights: Vec<UiLight>,
    pub(crate) sender_glow: Option<gpui_wgpu::SenderGlow>,
}

impl ChatFrameSnapshot {
    pub fn clear(&mut self) {
        self.glass.clear();
        self.history_marks.clear();
        self.history_mark_lights.clear();
        self.status_lights.clear();
        self.sender_glow = None;
    }
}

/// One scratch snapshot per render tree. Measure under the actual prepaint
/// content mask and replace the lists together, even when empty.
#[derive(Clone)]
pub struct ChatGlassFrame {
    frame: Option<ChatFrameState>,
}

impl ChatGlassFrame {
    #[cfg(test)]
    pub fn new(collect: bool) -> Self {
        Self { frame: collect.then(ChatFrameState::default) }
    }

    pub fn reusing(collect: bool, scratch: &ChatFrameState) -> Self {
        Self { frame: collect.then(|| scratch.clone()) }
    }

    pub(super) fn status_lamps(&self, forced: bool, blocked: bool, receipt: bool) -> Option<ChatFrameState> {
        if forced || blocked || receipt { None } else { self.frame.clone() }
    }

    pub(crate) fn surface(&self, radius: fn(f32, f32) -> f32) -> impl IntoElement + use<> {
        Self::surface_in(self.frame.clone(), radius, |frame| &mut frame.glass).absolute().inset_0().size_full()
    }

    pub(super) fn history_mark_surface(&self, collect: bool, radius: fn(f32, f32) -> f32,
        light: impl Fn(ChatGlassSurface) -> Option<UiLight> + 'static,
    ) -> gpui::Canvas<()> {
        let frame = self.frame.clone().filter(|_| collect);
        canvas(move |bounds, window, _| {
            let Some(frame) = &frame else { return; };
            if let Some(surface) = measure_local_glass(bounds, window, radius) {
                let mut frame = frame.borrow_mut();
                frame.history_marks.push(surface);
                if window.is_visible() && window.is_window_active() {
                    frame.history_mark_lights.extend(light(surface));
                }
            }
        }, |_, _, _, _| {})
    }

    fn surface_in(frame: Option<ChatFrameState>, radius: fn(f32, f32) -> f32,
        list: fn(&mut ChatFrameSnapshot) -> &mut Vec<ChatGlassSurface>) -> gpui::Canvas<()> {
        canvas(move |bounds, window, _| {
            let Some(frame) = &frame else { return; };
            if let Some(surface) = measure_local_glass(bounds, window, radius) {
                list(&mut frame.borrow_mut()).push(surface);
            }
        }, |_, _, _, _| {})
    }

    pub fn finish(self, child: impl IntoElement, published: ChatFrameState) -> impl IntoElement {
        ChatGlassTree { child: child.into_any_element(), frame: self.frame, published }
    }
}

/// Measure the same finite, clipped slab for a bubble or a workspace divider.
pub(crate) fn measure_local_glass(bounds: Bounds<Pixels>, window: &Window, radius: impl FnOnce(f32, f32) -> f32) -> Option<ChatGlassSurface> {
    let viewport = window.viewport_size();
    clipped_surface(edges(bounds), edges(window.content_mask().bounds),
        [viewport.width.into(), viewport.height.into()], radius)
}

/// Dialogs and command popups publish just their most recent measured face.
pub(crate) type OverlayGlass = Rc<Cell<Option<ChatGlassSurface>>>;

pub(crate) fn overlay_glass_layer(glass: &OverlayGlass, corner: f32) -> impl IntoElement + use<> {
    let glass = glass.clone();
    canvas(move |bounds, window, _| {
        let [x, y, right, bottom] = edges(bounds);
        let viewport = window.viewport_size();
        glass.set(window.is_visible().then(|| clipped_surface([x, y, right, bottom],
            edges(window.content_mask().bounds), [viewport.width.into(), viewport.height.into()],
            |w, h| corner.min(w.min(h) * 0.5))).flatten());
    }, |_, _, _, _| {}).absolute().inset_0().size_full()
}

pub(super) fn edges(bounds: Bounds<Pixels>) -> [f32; 4] {
    [bounds.origin.x.into(), bounds.origin.y.into(),
        (bounds.origin.x + bounds.size.width).into(), (bounds.origin.y + bounds.size.height).into()]
}

pub(super) fn clipped_surface(rect: [f32; 4], mask: [f32; 4], viewport: [f32; 2], radius: impl FnOnce(f32, f32) -> f32) -> Option<ChatGlassSurface> {
    let [left, top, right, bottom] = rect;
    let [viewport_width, viewport_height] = viewport;
    let clip = [mask[0].max(0.), mask[1].max(0.), mask[2].min(viewport_width), mask[3].min(viewport_height)];
    let (width, height) = (right - left, bottom - top);
    if width <= 0. || height <= 0. || clip[0].max(left) >= clip[2].min(right)
        || clip[1].max(top) >= clip[3].min(bottom) {
        return None;
    }
    Some(ChatGlassSurface { surface: GlassSurface { x: left, y: top, width, height,
        viewport_width, viewport_height, corner_radius: radius(width, height) }, clip })
}

struct ChatGlassTree {
    child: AnyElement,
    frame: Option<ChatFrameState>,
    published: ChatFrameState,
}

impl IntoElement for ChatGlassTree {
    type Element = Self;
    fn into_element(self) -> Self { self }
}

impl Element for ChatGlassTree {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> { None }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> { None }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) {
        if let Some(frame) = &self.frame { frame.borrow_mut().clear(); }
        self.child.prepaint(window, cx);
        let mut published = self.published.borrow_mut();
        if let Some(frame) = &self.frame {
            // Publish the whole measured snapshot, keeping the previous
            // buffers as scratch. No measured geometry survives into prepaint.
            std::mem::swap(&mut *published, &mut *frame.borrow_mut());
        } else {
            published.clear();
        }
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), _: &mut (), window: &mut Window, cx: &mut App) {
        self.child.paint(window, cx);
    }
}
