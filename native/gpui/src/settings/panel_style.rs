//! Shared settings styling; the window host supplies the optical layer to the library panes.
use std::time::{Duration, Instant};
use crate::theme::NativePalette;
use gpui::{AnyElement, App, Div, ElementId, FontWeight, Global, Hsla, Pixels, Window, div, prelude::*, px, rgb};
use gpui_base::{animation::ease_out_cubic, input::{Input, InputState}, motion::Interpolate};

#[path = "panel_style/picker.rs"]
mod picker;
pub use picker::{PanelPicker, PickerChoice, PickerView};

/// The viewport stays full width. Only the reading column is constrained.
pub fn settings_page(palette: NativePalette) -> Div {
    div().w_full().min_w_0().max_w(px(1040.)).self_center().flex().flex_col()
        .gap(px(18.)).px(px(24.)).pt(px(26.)).pb(px(40.))
        .text_size(px(15.)).text_color(rgb(palette.colors().text))
}

fn heading(title: &str, detail: &str, palette: NativePalette, size: f32) -> Div {
    div().min_w_0().flex().flex_col().gap(px(4.))
        .child(div().text_size(px(size)).line_height(px(size + 8.))
            .font_weight(FontWeight::SEMIBOLD).text_color(rgb(palette.colors().text)).child(title.to_owned()))
        .when(!detail.is_empty(), |d| d.child(settings_hint(detail, palette)))
}

/// Trailing actions share the title row and wrap in narrow panes.
pub fn settings_header(title: &str, detail: &str, palette: NativePalette) -> Div {
    div().w_full().flex().flex_wrap().items_center().justify_between().gap_2().pb_1()
        .child(heading(title, detail, palette, 27.))
}

/// Raised optical card; callers append their existing controls with `.child(...)`.
pub fn settings_card(title: &str, detail: &str, palette: NativePalette, cx: &App) -> Div {
    settings_surface(palette, cx).child(heading(title, detail, palette, 19.))
}

pub fn settings_surface(palette: NativePalette, cx: &App) -> Div {
    let c = palette.colors();
    raised(div().w_full().min_w_0().flex().flex_col().gap(px(12.)).p(px(20.)), palette, c.raised, 16., cx)
        .when(palette == NativePalette::Contrast, |d| d.border_1().border_color(rgb(c.border)))
}

/// Wrapping label/detail row. Append the trailing control without fixed widths.
pub fn settings_row(label: &str, detail: &str, palette: NativePalette) -> Div {
    div().w_full().min_w_0().flex().flex_wrap().items_center().justify_between().gap_3().py(px(5.))
        .child(div().flex().flex_col().gap(px(3.)).flex_grow(1.).min_w_0()
            .child(div().text_size(px(16.)).line_height(px(22.)).font_weight(FontWeight::MEDIUM)
                .text_color(rgb(palette.colors().text)).child(label.to_owned()))
            .when(!detail.is_empty(), |d| d.child(settings_hint(detail, palette))))
}

pub fn settings_hint(text: &str, palette: NativePalette) -> Div {
    div().text_size(px(14.)).line_height(px(21.)).text_color(rgb(palette.colors().muted)).child(text.to_owned())
}

pub struct PanelGlass(pub fn(f32) -> AnyElement);
impl Global for PanelGlass {}

/// Mount inside the existing scroller. The leading space is part of the
/// measured content and moves with it; the viewport and wheel owner stay put.
pub fn scroll_body(topbar_inset: Pixels, body: Div) -> Div {
    div().w_full().flex().flex_col().flex_shrink_0().pt(topbar_inset).child(body.flex_shrink_0())
}

pub fn raised<E: Styled + ParentElement>(base: E, palette: NativePalette, solid: u32, radius: f32, cx: &App) -> E {
    raised_with(base, palette, solid, radius, cx.try_global::<PanelGlass>().map(|factory| factory.0))
}

fn raised_with<E: Styled + ParentElement>(base: E, palette: NativePalette, solid: u32, radius: f32, glass: Option<fn(f32) -> AnyElement>) -> E {
    let base = base.relative().rounded(px(radius));
    if palette == NativePalette::Contrast {
        base.bg(rgb(solid))
    } else {
        base.children(glass.map(|surface| surface(radius)))
    }
}

pub fn input(state: &gpui::Entity<InputState>, palette: NativePalette, cx: &App) -> Div {
    input_with(state, palette, cx.try_global::<PanelGlass>().map(|factory| factory.0))
}

pub fn input_with(state: &gpui::Entity<InputState>, palette: NativePalette, glass: Option<fn(f32) -> AnyElement>) -> Div {
    let c = palette.colors();
    raised_with(div().w_full().px_2().py_1().flex_shrink_0(), palette, c.surface, 8., glass)
        .when(palette == NativePalette::Contrast, |d| d.border_1().border_color(rgb(c.border)))
        .child(Input::new(state))
}

/// An interaction-only tint: zero gain leaves the underlying glass fully visible.
pub fn hover_tint(gain: f32) -> Hsla {
    let mut tint: Hsla = rgb(0xe9e2d9).into();
    tint.a = gain;
    tint
}

pub fn highlight(palette: NativePalette, gain: f32) -> Hsla {
    if palette == NativePalette::Contrast { rgb(palette.colors().raised).into() }
    else { hover_tint(gain) }
}

const SELECTED_GAIN: f32 = 0.24;
const HOVER_GAIN: f32 = 0.16;

#[derive(Default)]
struct PanelPointer {
    over: bool,
    fade: Option<Fade>,
}

struct Fade {
    incarnation: u64,
    from: f32,
    target: f32,
    displayed: f32,
    start: Instant,
}

impl PanelPointer {
    fn sample(&mut self, now: Option<Instant>, incarnation: u64, selected: bool) -> (f32, bool) {
        let base = if selected { SELECTED_GAIN } else { 0. };
        let Some(now) = now else {
            self.fade = None;
            return (base, false);
        };
        if self.fade.as_ref().is_some_and(|fade| fade.incarnation != incarnation) {
            self.fade = None;
        }
        let target = if self.over && !selected { HOVER_GAIN } else { base };
        let fade = self.fade.get_or_insert(Fade {
            incarnation, from: base, target: base, displayed: base, start: now,
        });
        if fade.target != target {
            // A pointer event can land between frames. Start at the last emitted
            // brightness rather than advancing the outgoing curve to event time.
            fade.from = fade.displayed;
            fade.target = target;
            fade.start = now;
        }
        let duration = Duration::from_millis(if target > 0. { 160 } else { 220 });
        let elapsed = now.saturating_duration_since(fade.start);
        let moving = fade.from != target && elapsed < duration;
        fade.displayed = if moving {
            fade.from.interpolate(&target, ease_out_cubic(elapsed.as_secs_f32() / duration.as_secs_f32()))
        } else { target };
        (fade.displayed, moving)
    }
}

fn static_feedback(palette: NativePalette, selected: bool, live: bool) -> (Hsla, Option<Hsla>) {
    let fill = if selected { highlight(palette, SELECTED_GAIN) } else { hover_tint(0.) };
    (fill, (live && !selected).then(|| highlight(palette, HOVER_GAIN)))
}

/// Feedback only. Callers supply control identity, visual incarnation and
/// admission; click, focus, drag and business source checks stay with them.
pub fn panel_feedback<E: Styled + StatefulInteractiveElement>(
    element: E, id: ElementId, incarnation: u64, enabled: bool, selected: bool,
    palette: NativePalette, window: &mut Window, cx: &mut App,
) -> E {
    let live = enabled && window.is_window_active() && window.is_visible() && !cx.has_active_drag();
    let animated = live && palette != NativePalette::Contrast && !cx.reduce_motion();
    let now = animated.then(|| cx.background_executor().now());
    let pointer = window.use_keyed_state((id, "panel-feedback"), cx, |_, _| PanelPointer::default());
    let (gain, moving) = pointer.update(cx, |state, _| state.sample(now, incarnation, selected));
    if moving { window.request_animation_frame(); }
    let (fill, hover) = if animated { (hover_tint(gain), None) } else { static_feedback(palette, selected, live) };
    let element = element.bg(fill);
    let element = if let Some(hover) = hover { element.hover(move |style| style.bg(hover)) } else { element };
    element
        // Keep GPUI's edge-triggered hit observation in sync even on static
        // frames. Only a live animated render consumes it or requests a redraw.
        .on_hover(move |over, _, cx| pointer.update(cx, |state, cx| {
            if state.over != *over {
                state.over = *over;
                if animated { cx.notify(); }
            }
        }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn scroll_body_leads_at_rest_and_can_pass_under_the_bar() {
        use gpui::{AnyWindowHandle, Context, Render, ScrollHandle, WindowBounds, WindowOptions, bounds, canvas, point, size};
        use std::{cell::Cell, rc::Rc};

        struct Layout {
            inset: Pixels,
            scroll: ScrollHandle,
            header_y: Rc<Cell<Pixels>>,
        }
        impl Render for Layout {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                let measured = self.header_y.clone();
                let body = div().flex().flex_col().p(px(12.))
                    .child(canvas(move |b, _, _| measured.set(b.top()), |_, _, _, _| {}).h(px(20.)).flex_shrink_0())
                    .child(div().h(px(260.)).flex_shrink_0());
                div().relative().size_full().child(div().absolute().top(px(91.) - self.inset).left_0().w(px(320.))
                    .h(px(89.) + self.inset).flex().flex_col().id("settings-scroll")
                    .overflow_y_scroll().track_scroll(&self.scroll).child(scroll_body(self.inset, body)))
            }
        }
        gpui_platform::headless().run(|cx| {
            let win = cx.open_window(WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds(point(px(0.), px(0.)), size(px(400.), px(240.))))),
                ..Default::default()
            }, |_, cx| cx.new(|_| Layout { inset: px(91.), scroll: ScrollHandle::default(), header_y: Rc::new(Cell::new(px(0.))) })).unwrap();
            AnyWindowHandle::from(win).update(cx, |view, window, cx| {
                let view = view.downcast::<Layout>().ok().unwrap();
                let draw = |window: &mut Window, cx: &mut App| { window.refresh(); window.draw(cx).clear(cx); };
                let (scroll, header) = { let layout = view.read(cx); (layout.scroll.clone(), layout.header_y.clone()) };
                draw(window, cx);
                let range = scroll.max_offset().y;
                assert_eq!(scroll.bounds().top(), px(0.));
                assert_eq!(header.get(), px(103.));
                assert!(range > px(91.));
                scroll.set_offset(point(px(0.), px(-91.)));
                draw(window, cx);
                assert_eq!(header.get(), px(12.));
                view.update(cx, |view, cx| { view.inset = px(0.); cx.notify(); });
                draw(window, cx);
                assert_eq!(scroll.bounds().top(), px(91.));
                assert_eq!(scroll.max_offset().y, range);
                assert_eq!(scroll.offset().y, px(-91.));
                scroll.set_offset(point(px(0.), px(0.)));
                draw(window, cx);
                assert_eq!(header.get(), px(103.));
            }).unwrap();
            cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
        });
    }

    #[test]
    fn only_contrast_sets_a_solid_surface() {
        let solid = NativePalette::Contrast.colors().surface;
        let mut forced = raised_with(div(), NativePalette::Contrast, solid, 8., Some(|_| panic!("forced colors must skip glass")));
        let mut ordinary = raised_with(div(), NativePalette::Tidal, NativePalette::Tidal.colors().surface, 8., None);
        assert_eq!(forced.style().background, Some(rgb(solid).into()));
        assert!(ordinary.style().background.is_none());
    }

    #[test]
    fn reversal_resumes_from_the_last_sample_and_stops_at_rest() {
        let frame = Instant::now();
        let at = |ms| Some(frame + Duration::from_millis(ms));
        let mut pointer = PanelPointer { over: true, ..Default::default() };
        assert_eq!(pointer.sample(at(0), 0, false), (0., true));
        let (shown, true) = pointer.sample(at(80), 0, false) else { panic!("rise should still be active"); };
        assert!(shown > 0. && shown < HOVER_GAIN);
        pointer.over = false;
        assert_eq!(pointer.sample(at(100), 0, false), (shown, true));
        let (shown, true) = pointer.sample(at(190), 0, false) else { panic!("fall should still be active"); };
        pointer.over = true;
        assert_eq!(pointer.sample(at(200), 0, false), (shown, true));
        assert_eq!(pointer.sample(at(360), 0, false), (HOVER_GAIN, false));
        pointer.over = false;
        assert_eq!(pointer.sample(at(370), 0, false), (HOVER_GAIN, true));
        assert_eq!(pointer.sample(at(590), 0, false), (0., false));
    }

    #[test]
    fn feedback_retires_on_gate_or_incarnation_and_keeps_selection_precedence() {
        let frame = Instant::now();
        let later = Some(frame + Duration::from_millis(180));
        let mut pointer = PanelPointer { over: true, ..Default::default() };
        pointer.sample(Some(frame), 1, false);
        assert_eq!(pointer.sample(later, 1, false), (HOVER_GAIN, false));
        assert_eq!(pointer.sample(later, 2, false), (0., true));
        assert_eq!(pointer.sample(None, 2, true), (SELECTED_GAIN, false));
        assert_eq!(pointer.sample(later, 2, true), (SELECTED_GAIN, false));
        assert_eq!(pointer.sample(later, 2, false), (SELECTED_GAIN, true));
        assert_eq!(pointer.sample(Some(frame + Duration::from_millis(340)), 2, false), (HOVER_GAIN, false));
        for palette in [NativePalette::Contrast, NativePalette::Tidal] {
            assert_eq!(static_feedback(palette, true, true), (highlight(palette, SELECTED_GAIN), None));
            assert_eq!(static_feedback(palette, false, false), (hover_tint(0.), None));
            assert_eq!(static_feedback(palette, false, true), (hover_tint(0.), Some(highlight(palette, HOVER_GAIN))));
        }
    }

    #[test]
    fn ordinary_feedback_leaves_the_glass_visible_and_contrast_is_solid() {
        assert_eq!(hover_tint(0.).a, 0.);
        assert_eq!(highlight(NativePalette::Tidal, 0.20).a, 0.20);
        assert_eq!(highlight(NativePalette::Contrast, 0.20), Hsla::from(rgb(NativePalette::Contrast.colors().raised)));
    }
}
