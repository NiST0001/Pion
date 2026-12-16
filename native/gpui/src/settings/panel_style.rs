//! Shared settings styling; the window host supplies the optical layer to the library panes.
use std::time::{Duration, Instant};
use crate::{scroll::SmoothScrollHandle, theme::NativePalette};
use gpui::{AnyElement, App, Div, ElementId, FontWeight, Global, Hsla, Pixels, Window, div, prelude::*, px, rgb};
use gpui_base::{animation::ease_out_cubic, input::{Input, InputState}, motion::Interpolate};

#[path = "panel_style/picker.rs"]
mod picker;
#[path = "panel_style/projected.rs"]
mod projected;
pub use projected::{Projected, project_bounds, project_label, projected_icon};
pub use picker::{PanelPicker, PickerChoice, PickerView};

pub fn slider_track(palette: NativePalette, fraction: Option<f32>, fill: gpui::Rgba) -> Div {
    let colors = palette.slider_colors();
    div().rounded_full().bg(rgb(colors.track))
        .when(palette.is_light() || palette == NativePalette::Contrast, |d| d.border_1().border_color(rgb(colors.readout)))
        .when_some(fraction.filter(|&n| n > 0.), |d, n| d.child(
            div().h_full().w(gpui::relative(n.min(1.))).rounded_full().bg(fill)))
}

/// The viewport stays full width. Only the reading column is constrained.
pub fn settings_page(palette: NativePalette) -> Div {
    div().w_full().min_w_0().max_w(px(1040.)).self_center().flex().flex_col()
        .gap(px(18.)).px(px(24.)).pt(px(26.)).pb(px(40.))
        .text_size(px(18.)).text_color(rgb(palette.colors().text))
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
        .child(heading(title, "", palette, 30.).id(format!("settings-heading-{title}")).aria_description(detail.to_owned()))
}

/// Raised optical card; callers append their existing controls with `.child(...)`.
pub fn settings_card(title: &str, detail: &str, palette: NativePalette, cx: &App) -> Div {
    settings_surface(palette, cx).child(heading(title, detail, palette, 22.))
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
            .child(div().text_size(px(19.)).line_height(px(27.)).font_weight(FontWeight::MEDIUM)
                .text_color(rgb(palette.colors().text)).child(label.to_owned()))
            .when(!detail.is_empty(), |d| d.child(settings_hint(detail, palette))))
}

pub fn actions() -> Div {
    div().flex().flex_wrap().items_center().gap_2()
}

pub fn action(
    id: impl Into<ElementId>, label: impl Into<gpui::SharedString>, enabled: bool,
    generation: u64, palette: NativePalette, window: &mut Window, cx: &mut App,
) -> Projected<gpui_base::Button> {
    let id = id.into();
    let button = action_button(id.clone(), label, enabled, palette);
    card_feedback(button, id, generation, enabled, 20., palette, window, cx)
}

fn action_button(id: ElementId, label: impl Into<gpui::SharedString>, enabled: bool, palette: NativePalette) -> gpui_base::Button {
    super::controls::button(id, label, palette).disabled(!enabled)
        .h(px(40.)).px_4().rounded_full().text_size(px(18.))
        .when(enabled, |b| b.cursor_pointer())
}

/// Keep the label and the single measured face on the same hover clock, including inside a popup.
pub fn action_on(layer: Option<&ButtonLayer>, id: impl Into<ElementId>, label: impl Into<gpui::SharedString>,
    enabled: bool, generation: u64, palette: NativePalette, window: &mut Window, cx: &mut App,
) -> Projected<gpui_base::Button> {
    let id = id.into();
    let button = action_button(id.clone(), label, enabled, palette);
    let (button, lift) = feedback(button, id, generation, enabled, palette, window, cx);
    let button = button.text_color(hover_ink(palette, palette.colors().text, lift));
    Projected(if palette == NativePalette::Contrast { button }
        else if let Some(layer) = layer { button.relative().child(layer(20., lift)) }
        else { floating(button, 20., lift, cx) })
}

pub fn hover_ink(palette: NativePalette, base: u32, lift: f32) -> gpui::Rgba {
    let target = if base == palette.selection_ink() { palette.colors().warm } else { palette.selection_ink() };
    rgb(base).blend(rgb(target).opacity(lift))
}

pub fn settings_hint(text: &str, palette: NativePalette) -> Div {
    div().text_size(px(18.)).line_height(px(26.)).text_color(rgb(palette.colors().muted)).child(text.to_owned())
}

pub type ButtonLayer = std::rc::Rc<dyn Fn(f32, f32) -> AnyElement>;

pub struct PickerGlass {
    pub plate: AnyElement,
    pub option: ButtonLayer,
}

pub struct PanelGlass {
    pub picker: fn(&Window, &App, f32) -> Option<PickerGlass>,
    pub regular: fn(f32, f32) -> AnyElement,
    pub selection: fn(f32, f32) -> AnyElement,
    pub menu: fn(&Window, &App, f32) -> Option<AnyElement>,
    pub menu_item: fn(f32, f32) -> AnyElement,
}

/// Context menus keep the plate fixed and lift only the hovered command.
pub fn context_menu(id: &'static str, focus: &gpui::FocusHandle, palette: NativePalette,
    window: &Window, cx: &App) -> gpui::Stateful<Div> {
    let forced = palette == NativePalette::Contrast;
    let face = cx.try_global::<PanelGlass>().filter(|_| !forced).and_then(|g| (g.menu)(window, cx, 16.));
    div().id(id).relative().p_2().flex().flex_col().gap_1().occlude().track_focus(focus).rounded(px(16.))
        .when(forced, |d| d.bg(rgb(0)).border_1().border_color(rgb(0xffffff)))
        .children(face).on_scroll(|_, _, cx| cx.stop_propagation())
}

pub fn menu_feedback(button: gpui_base::Button, id: ElementId, generation: u64, enabled: bool,
    palette: NativePalette, window: &mut Window, cx: &mut App) -> Projected<gpui_base::Button> {
    let (button, lift) = feedback(button, id, generation, enabled, palette, window, cx);
    let layer = cx.try_global::<PanelGlass>().filter(|_| palette != NativePalette::Contrast && lift > 0.);
    Projected(button.relative().text_color(hover_ink(palette, palette.colors().text, lift))
        .children(layer.map(|g| (g.menu_item)(12., lift))))
}

pub struct PanelLight(pub fn(&Window, gpui::Point<Pixels>, Option<gpui::Point<Pixels>>, f32, f32, [f32; 3]));
impl Global for PanelLight {}
impl Global for PanelGlass {}

pub fn scroll_viewport(id: &'static str, scroll: &SmoothScrollHandle, palette: NativePalette, cx: &App) -> gpui::Stateful<Div> {
    scroll.set_animation_enabled(palette != NativePalette::Contrast && !cx.reduce_motion());
    scroll.vertical_viewport(id, false)
}

/// Mount inside the existing scroller. The leading space is part of the
/// measured content and moves with it; the viewport and wheel owner stay put.
pub fn scroll_body(topbar_inset: Pixels, body: Div) -> Div {
    div().w_full().flex().flex_col().flex_shrink_0().pt(topbar_inset).child(body.flex_shrink_0())
}

pub fn raised<E: Styled + ParentElement>(base: E, palette: NativePalette, solid: u32, radius: f32, cx: &App) -> E {
    raised_with(base, palette, solid, radius, cx.try_global::<PanelGlass>().map(|factory| factory.regular))
}

fn raised_with<E: Styled + ParentElement>(base: E, palette: NativePalette, solid: u32, radius: f32, glass: Option<fn(f32, f32) -> AnyElement>) -> E {
    let base = base.relative().rounded(px(radius));
    if palette == NativePalette::Contrast {
        base.bg(rgb(solid))
    } else {
        base.children(glass.map(|surface| surface(radius, 0.)))
    }
}

pub struct CodeFont(pub gpui::SharedString);
impl Global for CodeFont {}
impl CodeFont {
    pub fn family(cx: &App) -> gpui::SharedString {
        cx.try_global::<Self>().map_or_else(|| "monospace".into(), |font| font.0.clone())
    }
}

#[derive(IntoElement)]
pub struct CodeText(pub Div);
impl gpui::RenderOnce for CodeText {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        self.0.font_family(CodeFont::family(cx))
    }
}

pub fn input(state: &gpui::Entity<InputState>, palette: NativePalette, cx: &App) -> Div {
    input_with(state, palette, cx.try_global::<PanelGlass>().map(|factory| factory.regular))
}

pub fn input_with(state: &gpui::Entity<InputState>, palette: NativePalette, glass: Option<fn(f32, f32) -> AnyElement>) -> Div {
    let c = palette.colors();
    raised_with(div().w_full().px_2().py_1().flex_shrink_0(), palette, c.surface, 8., glass)
        .when(palette == NativePalette::Contrast, |d| d.border_1().border_color(rgb(c.border)))
        .text_size(px(18.)).text_color(rgb(c.text)).child(Input::new(state))
}

/// Reserved for persistent selection and explicit drop targets.
pub fn hover_tint(gain: f32) -> Hsla {
    let mut tint: Hsla = rgb(0xe9e2d9).into();
    tint.a = gain;
    tint
}

pub fn highlight(palette: NativePalette, gain: f32) -> Hsla {
    if palette == NativePalette::Contrast { rgb(palette.colors().raised).into() }
    else { hover_tint(gain) }
}

const HOVER_GAIN: f32 = 1.;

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
    fn sample(&mut self, now: Option<Instant>, incarnation: u64) -> (f32, bool) {
        let base = 0.;
        let Some(now) = now else {
            self.fade = None;
            return (base, false);
        };
        if self.fade.as_ref().is_some_and(|fade| fade.incarnation != incarnation) {
            self.fade = None;
        }
        let target = if self.over { HOVER_GAIN } else { base };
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
        let duration = Duration::from_millis(if target > 0. { 160 } else { 85 });
        let elapsed = now.saturating_duration_since(fade.start);
        let moving = fade.from != target && elapsed < duration;
        fade.displayed = if moving {
            fade.from.interpolate(&target, ease_out_cubic(elapsed.as_secs_f32() / duration.as_secs_f32()))
        } else { target };
        (fade.displayed, moving)
    }
}

/// The caller retains focus, click and drag ownership. Selection is a
/// persistent cue, independent of the reversible pointer transition.
pub fn panel_feedback<E: Styled + StatefulInteractiveElement + ParentElement>(
    element: E, id: ElementId, incarnation: u64, enabled: bool, selected: bool,
    palette: NativePalette, window: &mut Window, cx: &mut App,
) -> Projected<E> {
    let (element, lift) = feedback(element, id, incarnation, enabled, palette, window, cx);
    let element = if selected { element.underline() } else { element };
    Projected(if lift == 0. { element } else { floating(element, 9., lift, cx) })
}

pub fn floating<E: Styled + ParentElement>(element: E, radius: f32, lift: f32, cx: &App) -> E {
    element.relative().children(cx.try_global::<PanelGlass>().map(|glass| (glass.regular)(radius, lift)))
}

/// The selected color continues through the write, independent of pointer admission.
pub(crate) fn selection_gain(id: ElementId, selected: bool, palette: NativePalette, window: &mut Window, cx: &mut App) -> f32 {
    let now = cx.background_executor().now();
    let immediate = palette == NativePalette::Contrast || cx.reduce_motion() || !window.is_window_active() || !window.is_visible();
    let fade = window.use_keyed_state((id, "selection-gain"), cx, |_, _| {
        let mut fade = pion_ui::animation::SelectionFade::default();
        fade.advance(0., selected, true);
        (now, fade)
    });
    let (value, moving) = fade.update(cx, |(start, fade), _| {
        fade.advance(now.saturating_duration_since(*start).as_secs_f64(), selected, immediate)
    });
    if moving { window.request_animation_frame(); }
    value
}

pub(crate) fn selection_text(id: impl Into<ElementId>, selected: bool, palette: NativePalette, window: &mut Window, cx: &mut App) -> gpui::Rgba {
    let gain = selection_gain(id.into(), selected, palette, window, cx);
    rgb(palette.colors().text).blend(rgb(palette.selection_ink()).opacity(gain))
}

/// Shared geometry and selection semantics for settings grids.
pub fn selection_card(button: gpui_base::Button, selected: bool, palette: NativePalette) -> gpui_base::Button {
    button.aria_toggled(if selected { gpui::Toggled::True } else { gpui::Toggled::False })
        .size_full().min_w_0().rounded(px(15.)).p_3().flex().flex_col().items_start().justify_between()
        .when(palette == NativePalette::Contrast, |b| b.border_1().border_color(rgb(palette.colors().text)))
}

/// Shared persistent strong Frost for grid choices, including read-only entries.
pub fn selection_feedback<E: Styled + StatefulInteractiveElement + ParentElement>(
    element: E, id: ElementId, incarnation: u64, enabled: bool, radius: f32,
    palette: NativePalette, window: &mut Window, cx: &mut App,
) -> Projected<E> {
    let (element, lift) = feedback(element, id, incarnation, enabled, palette, window, cx);
    Projected(if palette == NativePalette::Contrast { element } else {
        element.relative().children(cx.try_global::<PanelGlass>().map(|glass| (glass.selection)(radius, lift)))
    })
}

/// Keep one whole glass face beneath a card, even at rest.
pub fn card_feedback<E: Styled + StatefulInteractiveElement + ParentElement>(
    element: E, id: ElementId, incarnation: u64, enabled: bool, radius: f32,
    palette: NativePalette, window: &mut Window, cx: &mut App,
) -> Projected<E> {
    let (element, lift) = feedback(element, id, incarnation, enabled, palette, window, cx);
    Projected(if palette == NativePalette::Contrast { element } else { floating(element, radius, lift, cx) })
}

pub fn glass_feedback<E: Styled + StatefulInteractiveElement + ParentElement>(
    element: E, id: ElementId, incarnation: u64, enabled: bool, selected: bool,
    palette: NativePalette, glass: impl FnOnce(f32) -> AnyElement, window: &mut Window, cx: &mut App,
) -> E {
    let (element, lift) = feedback(element, id, incarnation, enabled, palette, window, cx);
    if palette == NativePalette::Contrast {
        return if selected { element.bg(rgb(palette.colors().raised)) } else { element };
    }
    if selected || lift > 0. { element.relative().child(glass(lift)) } else { element }
}

fn pointer_state(id: ElementId, window: &mut Window, cx: &mut App) -> gpui::Entity<PanelPointer> {
    window.use_keyed_state((id, "panel-feedback"), cx, |_, _| PanelPointer::default())
}

/// A selected or accented label may override its base ink after the face was mounted.
pub fn displayed_lift(id: ElementId, window: &mut Window, cx: &mut App) -> f32 {
    pointer_state(id, window, cx).read(cx).fade.as_ref().map_or(0., |f| f.displayed)
}

pub fn feedback<E: Styled + StatefulInteractiveElement>(
    element: E, id: ElementId, incarnation: u64, enabled: bool,
    palette: NativePalette, window: &mut Window, cx: &mut App,
) -> (E, f32) {
    let live = enabled && window.is_window_active() && window.is_visible() && !cx.has_active_drag();
    let animated = live && palette != NativePalette::Contrast && !cx.reduce_motion();
    let now = animated.then(|| cx.background_executor().now());
    let pointer = pointer_state(id, window, cx);
    let (lift, moving) = pointer.update(cx, |state, _| state.sample(now, incarnation));
    if moving { window.request_animation_frame(); }
    let element = if live && !animated { element.hover(|s| s.underline()) } else { element };
    let element = element.on_hover(move |over, _, cx| pointer.update(cx, |state, cx| {
            if state.over != *over {
                state.over = *over;
                if animated { cx.notify(); }
            }
        }));
    (element, lift)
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
        let mut forced = raised_with(div(), NativePalette::Contrast, solid, 8., Some(|_, _| panic!("forced colors must skip glass")));
        let mut ordinary = raised_with(div(), NativePalette::DivisionDark, NativePalette::DivisionDark.colors().surface, 8., None);
        assert_eq!(forced.style().background, Some(rgb(solid).into()));
        assert!(ordinary.style().background.is_none());
    }

    #[test]
    fn reversal_resumes_from_the_last_sample_and_stops_at_rest() {
        let frame = Instant::now();
        let at = |ms| Some(frame + Duration::from_millis(ms));
        let mut pointer = PanelPointer { over: true, ..Default::default() };
        assert_eq!(pointer.sample(at(0), 0), (0., true));
        let (shown, true) = pointer.sample(at(80), 0) else { panic!("rise should still be active"); };
        assert!(shown > 0. && shown < HOVER_GAIN);
        pointer.over = false;
        assert_eq!(pointer.sample(at(100), 0), (shown, true));
        let (shown, true) = pointer.sample(at(140), 0) else { panic!("fall should still be active"); };
        pointer.over = true;
        assert_eq!(pointer.sample(at(200), 0), (shown, true));
        assert_eq!(pointer.sample(at(360), 0), (HOVER_GAIN, false));
        pointer.over = false;
        assert_eq!(pointer.sample(at(370), 0), (HOVER_GAIN, true));
        assert_eq!(pointer.sample(at(590), 0), (0., false));
    }

    #[test]
    fn feedback_retires_on_gate_or_incarnation() {
        let frame = Instant::now();
        let later = Some(frame + Duration::from_millis(180));
        let mut pointer = PanelPointer { over: true, ..Default::default() };
        pointer.sample(Some(frame), 1);
        assert_eq!(pointer.sample(later, 1), (1., false));
        assert_eq!(pointer.sample(later, 2), (0., true));
        assert_eq!(pointer.sample(None, 2), (0., false));
        assert_eq!(pointer.sample(later, 2), (0., true));
    }

    #[test]
    fn ordinary_feedback_leaves_the_glass_visible_and_contrast_is_solid() {
        assert_eq!(hover_tint(0.).a, 0.);
        assert_eq!(highlight(NativePalette::DivisionDark, 0.20).a, 0.20);
        assert_eq!(highlight(NativePalette::Contrast, 0.20), Hsla::from(rgb(NativePalette::Contrast.colors().raised)));
    }
}
