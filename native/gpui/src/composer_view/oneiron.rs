//! The Oneiron composer's measured graphite glass face and accessibility contour.
use std::{cell::Cell, rc::Rc};
use gpui::{canvas, div, fill, point, px, rgb, size, AnyElement, App, AvailableSpace, Bounds, Div,
    Element, ElementId, FocusHandle, GlobalElementId, InspectorElementId, LayoutId, PathBuilder,
    Pixels, Style, Window, prelude::*};
use gpui_base::input::InputEditorStyle;
use pion_ui::animation::ScalarTransition;
use super::ComposerBounds;

pub(super) const EDITOR_HEIGHT: f32 = 58.;
pub(super) const WIDTH_RATIO: f32 = 0.92;
const CORNER: f32 = 20.;

#[derive(Default)]
pub(super) struct CornerFocus {
    curve: ScalarTransition,
    focused: bool,
    pub(super) displayed: f32,
    pub(super) layout_hidden: bool,
}

impl CornerFocus {
    pub(super) fn retire(&mut self) {
        self.curve = ScalarTransition::default();
        self.focused = false;
        self.displayed = 0.;
    }

    // `None` retires the visual owner. An ordinary blur has a fade-out.
    pub(super) fn advance(&mut self, now: f64, focus: Option<bool>, reduced: bool) -> bool {
        let Some(focused) = focus.filter(|_| !self.layout_hidden) else {
            self.retire();
            return false;
        };
        let target = if focused { 1. } else { 0. };
        if reduced {
            self.curve = ScalarTransition::new(target);
        } else if self.focused != focused {
            self.curve = ScalarTransition::new(self.displayed);
            self.curve.retarget(now, target, if focused { 0.160 } else { 0.220 });
        }
        self.focused = focused;
        self.displayed = self.curve.sample(now);
        self.curve.active(now)
    }
}

#[cfg(test)]
#[test]
fn corner_focus_reverses_from_displayed_gain_and_retires_without_a_tail() {
    let mut light = CornerFocus::default();
    assert!(light.advance(0., Some(true), false));
    assert!(light.advance(0.08, Some(true), false));
    let rising = light.displayed;
    assert!((rising - 0.5).abs() < 1e-6);
    assert!(light.advance(0.10, Some(false), false));
    assert_eq!(light.displayed, rising);
    assert!(light.advance(0.21, Some(false), false));
    let falling = light.displayed;
    assert!((falling - 0.25).abs() < 1e-6);
    assert!(light.advance(0.24, Some(true), false));
    assert_eq!(light.displayed, falling);
    assert!(!light.advance(0.401, Some(true), false));
    assert_eq!(light.displayed, 1.);
    assert!(light.advance(0.50, Some(false), false));
    assert!(!light.advance(0.721, Some(false), false));
    assert_eq!(light.displayed, 0.);
    assert!(light.advance(0.75, Some(true), false));
    assert!(light.advance(0.83, Some(true), false));
    assert!(light.displayed > 0.);
    assert!(!light.advance(0.84, None, false));
    assert_eq!(light.displayed, 0.);
    assert!(!light.advance(0.85, Some(true), true));
    assert_eq!(light.displayed, 1.);
    assert!(!light.advance(0.86, Some(false), true));
    assert_eq!(light.displayed, 0.);
}

fn cut_length(width: Pixels, height: Pixels) -> Pixels {
    px(CORNER).min(width * 0.25).min(height * 0.4)
}

pub(super) fn editor_style(enabled: bool, forced: bool) -> InputEditorStyle {
    let foreground = rgb(if forced { 0xffffff } else if enabled { 0xd6d3d0 } else { 0xe8f4f5 }).into();
    InputEditorStyle {
        foreground,
        muted_foreground: rgb(if forced { 0xffffff } else if enabled { 0x858381 } else { 0xa9babc }).into(),
        selection: rgb(if forced { 0x005fcc } else if enabled { 0x654530 } else { 0x496d80 }).into(),
        caret: foreground,
        ..Default::default()
    }
}

fn face(bounds: Bounds<Pixels>, stroke: bool) -> Option<gpui::Path<Pixels>> {
    let inset = if stroke { px(0.5) } else { px(0.) };
    let l = bounds.left() + inset;
    let r = bounds.right() - inset;
    let t = bounds.top() + inset;
    let b = bounds.bottom() - inset;
    let cut = cut_length(bounds.size.width, bounds.size.height) - inset * (2. - std::f32::consts::SQRT_2);
    let mut path = if stroke { PathBuilder::stroke(px(1.)) } else { PathBuilder::fill() };
    path.move_to(point(l + cut, t));
    for p in [point(r - cut, t), point(r, t + cut), point(r, b - cut), point(r - cut, b),
        point(l + cut, b), point(l, b - cut), point(l, t + cut)] { path.line_to(p); }
    path.close();
    path.build().ok()
}

pub(super) fn shell(bounds: ComposerBounds, forced: bool, floating: bool, focus: FocusHandle,
    status: Option<AnyElement>, editor: impl IntoElement) -> Div {
    // Status, expanded details and the editor share one optical surface (3000).
    // The renderer owns the glass. GPUI paints only the focus or contrast cue.
    div().relative().w_full().min_w_0().flex_none().max_h_full().flex().flex_col().overflow_hidden()
        .when(floating, |d| d.block_mouse_except_scroll())
        .child(canvas(move |measured, window, _| {
            let admitted = measured.size.width > px(1.) && measured.size.height > px(1.);
            *bounds.borrow_mut() = admitted.then(|| super::ComposerMeasurement {
                bounds: measured,
                clip: measured.intersect(&window.content_mask().bounds)
                    .intersect(&Bounds::new(point(px(0.), px(0.)), window.viewport_size())),
                over_transcript: false,
                corner_radius: cut_length(measured.size.width, measured.size.height).as_f32(),
                corner_gain: 0.,
            });
            admitted
        }, move |measured, admitted, window: &mut Window, _: &mut App| {
            if !admitted { return; }
            if forced {
                if let Some(path) = face(measured, false) { window.paint_path(path, rgb(0x000000)); }
                if let Some(path) = face(measured, true) { window.paint_path(path, rgb(0xffffff)); }
            } else if focus.is_focused(window) && window.last_input_was_keyboard() && window.is_window_active()
                && measured.size.width > px(84.) && measured.size.height > px(16.) {
                // An interior keyboard cue leaves the glass perimeter untouched.
                window.paint_quad(fill(Bounds::new(point(measured.left() + px(78.), measured.bottom() - px(7.)),
                    size(px(14.), px(2.))), rgb(0xd6d3d0)));
            }
        }).absolute().inset_0().size_full())
        .children(status)
        .child(editor)
}

fn history_floats(uncovered: Pixels, topbar_inset: Pixels) -> bool {
    (uncovered - topbar_inset).max(px(0.)) >= px(56.)
}

#[cfg(test)]
#[test]
fn scrollable_topbar_inset_preserves_the_short_pane_float_threshold() {
    for inset in [px(0.), px(91.)] {
        for room in [52., 55., 56., 100.] {
            assert_eq!(history_floats(px(room) + inset, inset), room >= 56.);
        }
    }
}

/// Measure the editor (including its drawer) before laying out the scroller.
/// Prepaint/hit testing and paint still run back to front, once per child.
pub(super) struct FloatingConversation {
    pub transcript: AnyElement,
    pub navigation: Option<AnyElement>,
    pub composer: AnyElement,
    pub clearance: Rc<Cell<Pixels>>,
    pub bounds: ComposerBounds,
    pub topbar_inset: Pixels,
}

impl IntoElement for FloatingConversation {
    type Element = Self;
    fn into_element(self) -> Self { self }
}

impl Element for FloatingConversation {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> { None }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> { None }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>,
        window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        (window.request_layout(Style {
            size: size(gpui::relative(1.).into(), Default::default()),
            min_size: size(px(0.).into(), px(0.).into()),
            flex_grow: 1.,
            ..Style::default()
        }, [], cx), ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>,
        _: &mut (), window: &mut Window, cx: &mut App) {
        let width = AvailableSpace::Definite(bounds.size.width);
        let composer = self.composer.layout_as_root(size(width, AvailableSpace::Definite(bounds.size.height)), window, cx);
        let uncovered = (bounds.size.height - composer.height).max(px(0.));
        let floats = history_floats(uncovered, self.topbar_inset);
        self.clearance.set(if floats { composer.height + px(8.) } else { px(0.) });
        let history_height = if floats { bounds.size.height } else { uncovered };
        self.transcript.prepaint_as_root(bounds.origin, size(width, AvailableSpace::Definite(history_height)), window, cx);
        // The navigation lane measures the whole pane, including when the
        // body falls back to non-overlapping layout in a short pane.
        if let Some(navigation) = &mut self.navigation {
            navigation.prepaint_as_root(bounds.origin, size(width, AvailableSpace::Definite(bounds.size.height)), window, cx);
        }
        self.composer.prepaint_at(point(bounds.left(), bounds.top() + uncovered), window, cx);
        if let Some(face) = self.bounds.borrow_mut().as_mut() { face.over_transcript = floats; }
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (),
        _: &mut (), window: &mut Window, cx: &mut App) {
        let measured = *self.bounds.borrow();
        let mut underlay = |window: &mut Window| {
            self.transcript.paint(window, cx);
            // Marks are outside the shell; only the hover preview can extend
            // into the body, where it shares the same backdrop replay.
            if let Some(navigation) = &mut self.navigation { navigation.paint(window, cx); }
        };
        if let Some(face) = measured.filter(|m| m.over_transcript) {
            gpui_wgpu::paint_transcript_glass(window, face.bounds, underlay);
        } else {
            underlay(window);
        }
        self.composer.paint(window, cx);
    }
}
