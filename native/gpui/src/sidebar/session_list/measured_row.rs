use gpui::{
    AnyElement, App, AvailableSpace, Bounds, ContentMask, Div, Element, ElementId, GlobalElementId,
    InspectorElementId, LayoutId, Pixels, Role, Style, Window, point, prelude::*, px, relative,
    size,
};
use gpui_base::Button;
use super::super::{SidebarView, tree::Row};

/// The scroll layout keeps the full occupied row. The session marker and title
/// share one measured button, menu, focus and optical span; guides stay inert.
pub(super) struct MeasuredRow {
    pub button: Option<Button>,
    pub presentation: Option<Div>,
    pub button_x: f32,
    pub button_width: Option<f32>,
    pub glass: Option<crate::chat_view::OverlayGlass>,
    pub menu: Option<(gpui::Entity<SidebarView>, Row)>,
    pub occupied: f32,
    pub height: f32,
    pub offset: [f32; 2],
    pub enabled: bool,
}

/// Test the displaced full button against both the inherited clip and the
/// stationary disclosure aperture. The occupied layout slot stays unchanged.
fn has_visible_area(
    bounds: Bounds<Pixels>,
    height: f32,
    offset: [f32; 2],
    clip: Bounds<Pixels>,
    partial: bool,
) -> bool {
    if bounds.size.width <= px(0.) || bounds.size.height <= px(0.) {
        return false;
    }
    let full = Bounds {
        origin: bounds.origin + point(px(offset[0]), px(offset[1])),
        size: size(bounds.size.width, px(height)),
    };
    let visible = full.intersect(&clip);
    let visible = if partial {
        visible.intersect(&bounds)
    } else {
        visible
    };
    visible.size.width > px(0.) && visible.size.height > px(0.)
}

fn action_bounds(
    row: Bounds<Pixels>, height: f32, offset: [f32; 2], x: f32, width: Option<f32>,
) -> Bounds<Pixels> {
    Bounds {
        origin: row.origin + point(px(offset[0] + x), px(offset[1])),
        size: size(width.map(px).unwrap_or(row.size.width), px(height)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
        Bounds { origin: point(px(x), px(y)), size: size(px(w), px(h)) }
    }

    #[test]
    fn session_actions_include_marker_and_title_while_guides_and_right_inset_stay_inert() {
        let row = rect(0., 80., 416., 46.);
        let (left, width) = super::super::session_span(416., 77.);
        let action = action_bounds(row, 46., [7., -10.], left, Some(width));
        assert_eq!(action, rect(82., 70., 331., 46.));
        assert!(action.contains(&point(px(85.), px(90.))));
        assert!(action.contains(&point(px(120.), px(90.)))); // Title.
        assert!(action.contains(&point(px(412.), px(90.))));
        assert!(!action.contains(&point(px(81.), px(90.)))); // Guides.
        assert!(!action.contains(&point(px(414.), px(90.)))); // Right inset.
        assert_eq!(action_bounds(row, 46., [7., -10.], 0., None), rect(7., 70., 416., 46.));
        let aperture = rect(0., 80., 416., 12.);
        assert_eq!(action.intersect(&aperture), rect(82., 80., 331., 12.));
    }

    #[test]
    fn displaced_buttons_respect_scroll_clip_and_stationary_aperture() {
        let clip = rect(0., 0., 100., 100.);
        let visible = |bounds: Bounds<Pixels>, offset| {
            has_visible_area(bounds, 46., offset, clip, bounds.size.height < px(46.))
        };
        assert!(!visible(rect(0., 110., 100., 46.), [0., 0.]));
        // A full row can fly into the viewport from either axis.
        assert!(visible(rect(0., 110., 100., 46.), [0., -30.]));
        assert!(visible(rect(110., 0., 100., 46.), [-30., 0.]));
        assert!(!visible(rect(0., 0., 100., 46.), [100., 0.]));
        assert!(!visible(rect(0., 0., 100., 46.), [0., 100.]));
        assert!(!visible(rect(-100., 0., 100., 46.), [0., 0.]));
        assert!(!visible(rect(0., -46., 100., 46.), [0., 0.]));
        assert!(visible(rect(-99., 0., 100., 46.), [0., 0.]));
        assert!(visible(rect(0., -45., 100., 46.), [0., 0.]));
        assert!(!visible(rect(0., 0., 100., 0.), [0., 0.]));
        assert!(!visible(rect(0., 0., 0., 46.), [0., 0.]));
        assert!(visible(rect(0., 20., 100., 12.), [0., 11.]));
        assert!(!visible(rect(0., 20., 100., 12.), [0., 12.]));
        // Moving ink into the scroll clip still leaves an offscreen aperture closed.
        assert!(!visible(rect(0., 110., 100., 12.), [0., -30.]));
    }
}

impl IntoElement for MeasuredRow {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for MeasuredRow {
    type RequestLayoutState = ();
    type PrepaintState = Option<(Vec<AnyElement>, Option<ContentMask<Pixels>>)>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let style = Style {
            size: size(relative(1.).into(), px(self.occupied).into()),
            flex_shrink: 0.,
            ..Style::default()
        };
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        if !has_visible_area(
            bounds, self.height, self.offset, window.content_mask().bounds,
            self.occupied < self.height,
        ) {
            return None;
        }
        let button = self.button.take()?;
        let aperture = (self.occupied < self.height).then_some(ContentMask { bounds });
        let origin = bounds.origin + point(px(self.offset[0]), px(self.offset[1]));
        let button_bounds = action_bounds(bounds, self.height, self.offset, self.button_x, self.button_width);
        if let Some(glass) = &self.glass {
            let mut clip = window.content_mask().bounds;
            if let Some(aperture) = &aperture { clip = clip.intersect(&aperture.bounds); }
            glass.set(super::selected_glass::measure(button_bounds, clip, window));
        }
        let enabled = window.is_visible()
            && window.is_window_active()
            && self.enabled
            && window.content_mask().bounds.intersects(&button_bounds);
        let button = button.disabled(!enabled)
            .when(enabled, |b| b.cursor_pointer())
            .when(!enabled, |b| b.role(None::<Role>));
        let mut child = button.when(enabled, |button| {
            let Some((owner, row)) = self.menu.take() else { return button; };
            let visible = button_bounds.intersect(&window.content_mask().bounds);
            let keyboard_anchor = point(visible.left() + px(12.), visible.bottom());
            let mouse_owner = owner.clone();
            let mouse_row = row.clone();
            button.capture_any_mouse_down(move |event, window, cx| {
                mouse_owner.update(cx, |view, cx| {
                    if event.button == gpui::MouseButton::Right && visible.contains(&event.position) {
                        view.open_row_menu(&mouse_row, event.position, window, cx);
                        window.prevent_default();
                        cx.stop_propagation();
                    } else {
                        view.guard_project_press(event, window, cx);
                    }
                });
            }).on_key_down(move |event, window, cx| {
                let stroke = &event.keystroke;
                if !event.is_held && !event.prefer_character_input && !stroke.modifiers.modified()
                    && !stroke.modifiers.function
                    && ((stroke.modifiers.shift && stroke.key == "f10")
                        || (!stroke.modifiers.shift && matches!(stroke.key.as_str(), "menu" | "contextmenu")))
                    && owner.update(cx, |view, cx| view.open_row_menu(&row, keyboard_anchor, window, cx))
                {
                    window.prevent_default();
                    cx.stop_propagation();
                }
            })
        }).w(button_bounds.size.width).into_any_element();
        let mut children = Vec::with_capacity(2);
        window.with_content_mask(aperture.clone(), |window| {
            if let Some(presentation) = self.presentation.take() {
                let mut presentation = presentation.into_any_element();
                presentation.prepaint_as_root(origin, size(
                    AvailableSpace::Definite(bounds.size.width),
                    AvailableSpace::Definite(px(self.height)),
                ), window, cx);
                children.push(presentation);
            }
            child.prepaint_as_root(
                button_bounds.origin,
                size(
                    AvailableSpace::Definite(button_bounds.size.width),
                    AvailableSpace::Definite(px(self.height)),
                ),
                window,
                cx,
            );
        });
        children.push(child);
        Some((children, aperture))
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some((children, aperture)) = prepaint {
            window.with_content_mask(aperture.clone(), |window| {
                for child in children { child.paint(window, cx); }
            });
        }
    }
}
