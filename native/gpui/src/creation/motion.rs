//! Short, frame-driven transitions for the live editor. Only the destination owns input.
use super::*;
use gpui::{Bounds, Pixels, point, size};
use gpui_base::motion::{Interpolate, Presence, Transition, transition};
use std::time::Duration;

// The Linux headless platform always reports a hidden, inactive window.
#[cfg(test)]
pub(super) struct TestForeground;
#[cfg(test)]
impl gpui::Global for TestForeground {}

pub(super) fn timing(ms: u64, palette: NativePalette, window: &Window, cx: &App) -> Transition {
    let foreground = window.is_visible() && window.is_window_active();
    #[cfg(test)]
    let foreground = foreground || cx.has_global::<TestForeground>();
    let live = foreground && palette != NativePalette::Contrast && !cx.reduce_motion() && !cx.has_active_drag();
    Transition::new(if live { Duration::from_millis(ms) } else { Duration::ZERO })
}

pub(super) fn tone(mut button: style::Projected<Button>, selected: bool, [idle, active]: [u32; 2], p: NativePalette,
    window: &mut Window, cx: &mut App) -> style::Projected<Button> {
    let key = button.interactivity().element_id.clone().unwrap();
    let gain = transition((key, "active"), if selected { 1_f32 } else { 0. }, timing(160, p, window, cx), window, cx);
    button.selected(selected).text_color(rgb(idle).blend(rgb(active).opacity(gain)))
}

#[derive(Clone, Copy, PartialEq)]
struct Page { order: usize, offset: f32 }

impl Interpolate for Page {
    fn interpolate(&self, next: &Self, t: f32) -> Self {
        // A reversal or third destination continues from the current displacement.
        let start = if self.order == next.order || self.offset != 0. { self.offset }
            else if next.order > self.order { 1. } else { -1. };
        Self { order: next.order, offset: start * (1. - t) }
    }
}

pub(super) fn switch(key: &'static str, order: usize, policy: Transition, window: &mut Window, cx: &mut App) -> f32 {
    transition(key, Page { order, offset: 0. }, policy, window, cx).offset
}

pub(super) fn page(key: &'static str, order: usize, body: Div, p: NativePalette, window: &mut Window, cx: &mut App) -> Div {
    let offset = switch(key, order, timing(185, p, window, cx), window, cx);
    body.when(offset != 0., |d| d.relative().top(px(8. * offset)).opacity(1. - 0.4 * offset.abs()))
}

pub(super) fn drawer(key: &'static str, body: Option<(usize, Div)>, p: NativePalette,
    window: &mut Window, cx: &mut App) -> Option<Div> {
    let open = body.is_some();
    let amount = transition((key, "fold"), if open { 1_f32 } else { 0. },
        timing(if open { 165 } else { 115 }, p, window, cx), window, cx);
    if !open && amount == 0. { return None; }
    let height = window.use_keyed_state((ElementId::from(key), "height"), cx, |_, _| Rc::new(Cell::new(px(0.))));
    let height = height.read(cx).clone();
    let body = body.map(|(order, d)| page(key, order, d, p, window, cx)
        .when(amount < 1., |d| d.relative().top(px(-6. * (1. - amount)))));
    Some(crate::controls::appearance::reveal(height, amount, body).flex_none())
}

// Offset the actual anchor rather than painting a displaced copy. Glass,
// outside clicks and keyboard focus all follow the same surface.
pub(super) fn popup(mut body: gpui::Stateful<Div>, mut origin: gpui::Point<Pixels>, p: NativePalette,
    window: &mut Window, cx: &mut App) -> gpui::AnyElement {
    let key = body.interactivity().element_id.clone().unwrap();
    let progress = Presence::new(key, true).transition(timing(170, p, window, cx)).sample(window, cx).progress;
    origin.y += px(10. * (1. - progress));
    gpui::deferred(gpui::anchored().position(origin).snap_to_window()
        .child(body.opacity(0.6 + 0.4 * progress))).into_any_element()
}

#[test]
fn switching_direction_reuses_the_current_pose_and_settles() {
    let page = |order| Page { order, offset: 0. };
    let (edit, captions, export) = (page(0), page(1), page(7));
    let start = edit.interpolate(&captions, 0.);
    assert_eq!(start.offset, 1.);
    assert_eq!(captions.interpolate(&edit, 0.).offset, -1.);
    let midway = edit.interpolate(&captions, 0.6);
    assert_eq!(midway.interpolate(&edit, 0.).offset, midway.offset);
    assert_eq!(midway.interpolate(&export, 0.).offset, midway.offset);
    assert_eq!(midway.interpolate(&export, 1.).offset, 0.);
    assert_eq!(edit.interpolate(&edit, 0.).offset, 0.);
}

/// Measure the active button in prepaint; the stroke follows its local position,
/// not the containing page's scroll or motion. Wrapping to another line snaps.
#[derive(Default)]
pub(super) struct Marker(Rc<Cell<Option<Bounds<Pixels>>>>);

impl Marker {
    pub(super) fn anchor(&self) -> impl IntoElement + use<> {
        let target = self.0.clone();
        gpui::canvas(move |bounds, _, _| target.set(Some(bounds)), |_, _, _, _| ())
            .absolute().inset_0().size_full()
    }

    pub(super) fn stroke(self, p: NativePalette) -> impl IntoElement {
        gpui::canvas(move |group, window, cx| {
            let button = self.0.get()?;
            let y = button.bottom() - group.top() - px(4.);
            let width = (button.size.width * 0.42).min(px(36.));
            let target = Bounds::new(point(button.center().x - group.left() - width * 0.5, y), size(width, px(2.)));
            let key = ElementId::from(("video-tool-marker", y.as_f32().round() as usize));
            let mut mark = transition(key, target, timing(205, p, window, cx), window, cx);
            mark.origin += group.origin;
            Some(mark)
        }, move |_, mark, window, _| {
            if let Some(mark) = mark {
                window.paint_quad(gpui::fill(mark, rgb(p.selection_ink())).corner_radii(px(1.)));
            }
        }).absolute().inset_0().size_full()
    }
}
