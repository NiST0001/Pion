//! Keep layout, accessibility and input on the original control. Record its
//! glass from the actual child prepaint, including local scrolling and DPI.
use gpui::{AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId,
    LayoutId, Pixels, Window, prelude::*};
use std::cell::Cell;

type Projection = (Bounds<Pixels>, Bounds<Pixels>);
thread_local! { static FACE: Cell<Option<Projection>> = const { Cell::new(None) }; }

pub fn project_label(source: Bounds<Pixels>, target: Bounds<Pixels>) {
    FACE.set(Some((source, target)));
}

/// Canvas icons bypass glyph batching. Use the same logical transform before
/// emitting their paths, quads and lights, keeping the original hit box.
pub fn projected_icon(bounds: Bounds<Pixels>) -> Bounds<Pixels> {
    FACE.get().map_or(bounds, |(source, target)| project_bounds(bounds, source, target))
}

pub fn project_bounds(mut bounds: Bounds<Pixels>, source: Bounds<Pixels>, target: Bounds<Pixels>) -> Bounds<Pixels> {
    let sx = target.size.width / source.size.width;
    let sy = target.size.height / source.size.height;
    bounds.origin.x = target.left() + (bounds.left() - source.left()) * sx;
    bounds.origin.y = target.top() + (bounds.top() - source.top()) * sy;
    bounds.size.width *= sx;
    bounds.size.height *= sy;
    bounds
}

#[test]
fn icons_use_both_axes_of_the_owner_and_restore_the_outer_scope() {
    use gpui::{bounds, point, px, size};
    let rect = |x, y, w, h| bounds(point(px(x), px(y)), size(px(w), px(h)));
    let icon = rect(14., 22., 8., 8.);
    let parent = FACE.take();
    project_label(rect(10., 20., 100., 40.), rect(12., 16., 125., 30.));
    assert_eq!(projected_icon(icon), rect(17., 17.5, 10., 6.));
    FACE.set(parent);
    assert_eq!(projected_icon(icon), icon);
}

pub struct Projected<E>(pub E);

impl<E: Styled> Styled for Projected<E> {
    fn style(&mut self) -> &mut gpui::StyleRefinement { self.0.style() }
}
impl<E: ParentElement> ParentElement for Projected<E> {
    fn extend(&mut self, children: impl IntoIterator<Item = AnyElement>) { self.0.extend(children); }
}
impl<E: InteractiveElement> InteractiveElement for Projected<E> {
    fn interactivity(&mut self) -> &mut gpui::Interactivity { self.0.interactivity() }
}
impl<E: StatefulInteractiveElement> StatefulInteractiveElement for Projected<E> {}

impl Projected<gpui_base::Button> {
    pub fn selected(self, selected: bool) -> Self {
        Self(self.0.selected(selected))
    }
    pub fn accessibility_label(self, label: impl Into<gpui::SharedString>) -> Self {
        Self(self.0.accessibility_label(label))
    }
    pub fn on_click(self, handler: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        Self(self.0.on_click(handler))
    }
}

impl<E: IntoElement> IntoElement for Projected<E> {
    type Element = LabelScope;
    fn into_element(self) -> LabelScope { LabelScope(self.0.into_any_element(), false) }
}

impl<E: IntoElement> Projected<E> {
    /// Include colour sprites and their local clips in the same measured projection.
    pub fn with_images(self) -> impl IntoElement {
        LabelScope(self.0.into_any_element(), true)
    }
}

pub struct LabelScope(AnyElement, bool);
impl IntoElement for LabelScope {
    type Element = Self;
    fn into_element(self) -> Self { self }
}
impl Element for LabelScope {
    type RequestLayoutState = ();
    type PrepaintState = Option<Projection>;
    fn id(&self) -> Option<ElementId> { None }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> { None }
    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>,
        window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        (self.0.request_layout(window, cx), ())
    }
    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>,
        _: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) -> Option<Projection> {
        let parent = FACE.take();
        self.0.prepaint(window, cx);
        FACE.replace(parent)
    }
    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>,
        _: Bounds<Pixels>, _: &mut (), projected: &mut Option<Projection>, window: &mut Window, cx: &mut App) {
        let parent = FACE.replace(*projected);
        if let Some((source, target)) = *projected {
            let draw = |window: &mut Window| self.0.paint(window, cx);
            if self.1 {
                gpui_wgpu::paint_projected_panel(window, source, target, draw);
            } else {
                gpui_wgpu::paint_projected_text(window, source, target, draw);
            }
        } else {
            self.0.paint(window, cx);
        }
        FACE.set(parent);
    }
}
