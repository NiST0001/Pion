use gpui::{
    AnyElement, App, AvailableSpace, Bounds, ContentMask, Element, ElementId, GlobalElementId,
    InspectorElementId, LayoutId, Pixels, Role, Style, Window, point, prelude::*, px, relative,
    size,
};
use gpui_base::Button;
use super::super::{SidebarView, tree::Row};

/// The scroll layout sees only the occupied height. The button is laid out at
/// full height and width, then prepainted/painted under the measured aperture.
pub(super) struct MeasuredRow {
    pub button: Option<Button>,
    pub menu: Option<(gpui::Entity<SidebarView>, Row)>,
    pub occupied: f32,
    pub height: f32,
    pub offset: [f32; 2],
    pub enabled: bool,
}

impl IntoElement for MeasuredRow {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for MeasuredRow {
    type RequestLayoutState = ();
    type PrepaintState = Option<(AnyElement, Option<ContentMask<Pixels>>)>;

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
        let button = self.button.take()?;
        let aperture = (self.occupied < self.height).then_some(ContentMask { bounds });
        if bounds.size.height <= px(0.) || bounds.size.width <= px(0.) {
            return None;
        }
        let origin = bounds.origin + point(px(self.offset[0]), px(self.offset[1]));
        let enabled = window.is_visible()
            && window.is_window_active()
            && self.enabled
            && window.content_mask().bounds.intersects(&bounds);
        let button = button.disabled(!enabled)
            .when(enabled, |b| b.cursor_pointer())
            .when(!enabled, |b| b.role(None::<Role>));
        let mut child = button.when(enabled, |button| {
            let Some((owner, row)) = self.menu.take() else { return button; };
            let visible = bounds.intersect(&window.content_mask().bounds);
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
        }).w(bounds.size.width).into_any_element();
        window.with_content_mask(aperture.clone(), |window| {
            child.prepaint_as_root(
                origin,
                size(
                    AvailableSpace::Definite(bounds.size.width),
                    AvailableSpace::Definite(px(self.height)),
                ),
                window,
                cx,
            );
        });
        Some((child, aperture))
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
        if let Some((child, aperture)) = prepaint {
            window.with_content_mask(aperture.clone(), |window| child.paint(window, cx));
        }
    }
}
