use gpui::{
    AnyElement, App, AvailableSpace, Bounds, ContentMask, Div, Pixels, Role, Window,
    point, prelude::*, px, size,
};
use gpui_base::Button;
use super::selected_glass;
use super::super::{SidebarView, tree::Row};

#[derive(Clone)]
pub(super) enum RowGlass {
    Selected(crate::chat_view::OverlayGlass),
    Card(crate::glass_window::SessionCards),
}

/// The scroll layout keeps the full occupied row. The session marker and title
/// share one measured button, menu, focus and optical span; guides stay inert.
pub(super) struct MeasuredRow {
    pub button: Button,
    pub presentation: Option<Div>,
    pub button_x: f32,
    pub button_width: Option<f32>,
    pub glass: Option<crate::chat_view::OverlayGlass>,
    pub action: Option<RowAction>,
    pub height: f32,
    pub offset: [f32; 2],
    pub enabled: bool,
}

pub(super) struct RowAction {
    pub owner: gpui::Entity<SidebarView>,
    pub row: Row,
    pub menu: bool,
}

/// Test the displaced full button against both the inherited clip and the
/// stationary disclosure aperture. The occupied layout slot stays unchanged.
pub(super) fn has_visible_area(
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
        let row = rect(0., 80., 416., 70.);
        let (left, width) = super::super::session_span(416., 77.);
        let action = action_bounds(row, 60., [7., -10.], left, Some(width));
        assert_eq!(action, rect(82., 70., 331., 60.));
        assert!(action.contains(&point(px(85.), px(90.))));
        assert!(action.contains(&point(px(120.), px(90.)))); // Title.
        assert!(action.contains(&point(px(412.), px(90.))));
        assert!(!action.contains(&point(px(81.), px(90.)))); // Guides.
        assert!(!action.contains(&point(px(414.), px(90.)))); // Right inset.
        assert_eq!(action_bounds(row, 60., [7., -10.], 0., None), rect(7., 70., 416., 60.));
        assert!(action.contains(&point(px(120.), px(129.999))));
        for y in [130.001, 135., 139.999] {
            assert!(!action.contains(&point(px(120.), px(y))));
        }
        let next = action_bounds(rect(0., 150., 416., 70.), 60., [7., -10.], left, Some(width));
        assert_eq!(next.top() - action.bottom(), px(10.));
        let aperture = rect(0., 80., 416., 12.);
        assert_eq!(action.intersect(&aperture), rect(82., 80., 331., 12.));
    }

    #[test]
    fn only_visible_gap_skips_the_button_but_any_visible_face_keeps_it() {
        let row = rect(0., 0., 416., 70.);
        for clip in [rect(0., 60., 416., 10.), rect(0., 65., 416., 5.), rect(0., 70., 416., 1.)] {
            assert!(!has_visible_area(row, 60., [0., 0.], clip, false));
        }
        assert!(has_visible_area(row, 60., [0., 0.], rect(0., 59.999, 416., 10.), false));
        // A partial slot's aperture remains stationary, including its trailing gap.
        assert!(!has_visible_area(rect(0., 0., 416., 65.), 60., [0., 65.], rect(0., 0., 416., 100.), true));
        assert!(has_visible_area(rect(0., 0., 416., 35.), 60., [0., 0.], rect(0., 0., 416., 100.), true));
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

pub(super) struct PaintedRow {
    visible: Bounds<Pixels>,
    presentation: Option<AnyElement>,
    button: AnyElement,
    aperture: Option<ContentMask<Pixels>>,
}

impl MeasuredRow {
    pub(super) fn prepaint(
        self,
        bounds: Bounds<Pixels>,
        partial: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> PaintedRow {
        let aperture = partial.then_some(ContentMask { bounds });
        let origin = bounds.origin + point(px(self.offset[0]), px(self.offset[1]));
        let button_bounds = action_bounds(bounds, self.height, self.offset, self.button_x, self.button_width);
        if let Some(glass) = &self.glass {
            let mut clip = window.content_mask().bounds;
            if let Some(aperture) = &aperture { clip = clip.intersect(&aperture.bounds); }
            glass.set(selected_glass::measure(button_bounds, clip, window));
        }
        // The root Button snaps its position and explicit dimensions. Use that
        // same rectangle for admission and the keyboard/menu hit area.
        let mut visible = window.pixel_snap_bounds(button_bounds).intersect(&window.content_mask().bounds);
        if let Some(aperture) = &aperture {
            visible = visible.intersect(&aperture.bounds);
        }
        let enabled = self.enabled && visible.size.width > px(0.) && visible.size.height > px(0.);
        let button = self.button.disabled(!enabled)
            .when(enabled, |b| b.cursor_pointer())
            .when(!enabled, |b| b.role(None::<Role>));
        let mut child = button.when(enabled, |button| {
            let Some(RowAction { owner, row, menu }) = self.action else { return button; };
            let mark = (owner.read(cx).row_drag.is_some() || owner.read(cx).sorting.enabled)
                && owner.update(cx, |view, _| view.measure_drag_row(&row, visible, window));
            let button = button.when(mark, |b| b.underline());
            let keyboard_anchor = point(visible.left() + px(12.), visible.bottom());
            let mouse_row = row.clone();
            let click_row = row.clone();
            button.capture_any_mouse_down(window.listener_for(&owner, move |view, event: &gpui::MouseDownEvent, window, cx| {
                if !visible.contains(&event.position) { return; }
                if menu && event.button == gpui::MouseButton::Right {
                    view.row_press = None;
                    view.open_row_menu(&mouse_row, event.position, window, cx);
                    window.prevent_default();
                    cx.stop_propagation();
                } else {
                    view.guard_row_press(&mouse_row, event, window, cx);
                }
            })).on_click(window.listener_for(&owner, move |view, event, window, cx| {
                view.activate_measured_row(&click_row, visible, event, window, cx);
            })).when(menu, |button| button.on_key_down(move |event, window, cx| {
                let stroke = &event.keystroke;
                if !event.is_held && !event.prefer_character_input && !stroke.modifiers.modified()
                    && !stroke.modifiers.function
                    && ((stroke.modifiers.shift && stroke.key == "f10")
                        || (!stroke.modifiers.shift && matches!(stroke.key.as_str(), "menu" | "contextmenu")))
                    && owner.update(cx, |view, cx| {
                        view.row_press = None;
                        view.open_row_menu(&row, keyboard_anchor, window, cx)
                    })
                {
                    window.prevent_default();
                    cx.stop_propagation();
                }
            }))
        }).w(button_bounds.size.width).map(crate::p4_models::panel_style::Projected).into_any_element();
        let mut presentation = self.presentation.map(IntoElement::into_any_element);
        window.with_content_mask(aperture.clone(), |window| {
            if let Some(presentation) = presentation.as_mut() {
                presentation.prepaint_as_root(origin, size(
                    AvailableSpace::Definite(bounds.size.width),
                    AvailableSpace::Definite(px(self.height)),
                ), window, cx);
            }
            let space = size(AvailableSpace::Definite(button_bounds.size.width),
                AvailableSpace::Definite(px(self.height)));
            child.prepaint_as_root(button_bounds.origin, space, window, cx);
        });
        PaintedRow { visible, presentation, button: child, aperture }
    }
}

impl PaintedRow {
    // Glass and markers use the full prepainted row. Keep sharp label ink out
    // of the floating controls, including when only the lower edge is visible.
    pub(super) fn behind_footer(&mut self, cover: Bounds<Pixels>) {
        let row = self.visible;
        if row.intersect(&cover).is_empty() { return; }
        let mut bounds = row;
        let above = (cover.top() - row.top()).max(px(0.));
        let below = (row.bottom() - cover.bottom()).max(px(0.));
        if below > above { bounds.origin.y = cover.bottom(); }
        bounds.size.height = above.max(below);
        self.aperture = Some(ContentMask { bounds });
    }

    pub(super) fn paint(&mut self, window: &mut Window, cx: &mut App) {
        window.with_content_mask(self.aperture.clone(), |window| {
            if let Some(presentation) = self.presentation.as_mut() { presentation.paint(window, cx); }
            self.button.paint(window, cx);
        });
    }
}
