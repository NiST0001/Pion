//! Shared presentation and project identities for the media editors.
use super::*;
use gpui::FontWeight;
use std::sync::atomic::{AtomicU64, Ordering};

pub(super) fn uid() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    format!("v-{:x}-{:x}", chrono::Utc::now().timestamp_micros(), NEXT.fetch_add(1, Ordering::Relaxed))
}
pub(super) fn id(v: &Value) -> &str { label(&v["id"]) }
pub(super) fn kind(v: &Value) -> &str { label(&v["kind"]) }
pub(super) fn find<'a>(list: &'a Value, key: &str) -> Option<&'a Value> {
    rows(list).iter().find(|item| id(item) == key)
}

impl CreationPanel {
    // Display state stays outside property drafts and is retired with the section.
    pub(super) fn section(&self, key: &'static str, title: &str, initial: bool, body: Div,
        window: &mut Window, cx: &mut Context<Self>) -> Div {
        self.section_on(None, key, title, initial, body, window, cx)
    }

    pub(super) fn section_on(&self, layer: Option<&Surface>, key: &'static str, title: &str, initial: bool,
        body: Div, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (header, open) = self.section_header(layer, key, title, initial, window, cx);
        header.children(motion::drawer(key, open.then_some((0, body.pt_2())), self.palette, window, cx))
    }

    pub(super) fn section_header(&self, layer: Option<&Surface>, key: &'static str, title: &str, initial: bool,
        window: &mut Window, cx: &mut Context<Self>) -> (Div, bool) {
        let state = window.use_keyed_state((ElementId::from(key), "expanded"), cx, |_, _| initial);
        let open = *state.read(cx);
        let header = style::action_on(layer, (ElementId::from(key), "toggle"), title.to_owned(),
            self.enabled, self.wire.scope().epoch, self.palette, window, cx)
            .w_full().min_w_0().h(px(34.)).px_3().justify_between().text_size(type_px(16.))
            .aria_expanded(open).child(if open { "▾" } else { "›" })
            .on_click(cx.listener(move |this, event, window, cx| {
                if !this.enabled || !crate::controls::primary_activation(event) || this.settings_composing(window, cx) { return; }
                state.update(cx, |expanded, cx| { *expanded = !*expanded; cx.notify(); });
                cx.stop_propagation();
            }));
        (div().min_w_0().w_full().flex_none().flex().flex_col().child(header), open)
    }
}

pub(super) fn heading(title: &str) -> Div {
    div().min_w_0().text_size(type_px(19.)).line_height(px(26.)).font_weight(FontWeight::SEMIBOLD)
        .child(title.to_owned())
}

pub(super) fn caption(text: &str, p: NativePalette) -> Div {
    style::settings_hint(text, p).min_w_0().text_size(type_px(14.)).line_height(px(20.))
}

pub(super) use style::ButtonLayer as Surface;

pub(super) fn floating(id: &'static str, p: NativePalette, window: &Window, cx: &App) -> (gpui::Stateful<Div>, Option<Surface>) {
    let forced = p == NativePalette::Contrast;
    let glass = cx.try_global::<style::PanelGlass>().filter(|_| !forced).and_then(|g| (g.picker)(window, cx, 20.));
    floating_shell(id, p, glass)
}

pub(super) fn floating_shell(id: &'static str, p: NativePalette, glass: Option<style::PickerGlass>) -> (gpui::Stateful<Div>, Option<Surface>) {
    let forced = p == NativePalette::Contrast;
    let option = glass.as_ref().map(|g| g.option.clone());
    let body = div().id(id).relative().occlude().flex().flex_col().gap(px(12.)).p(px(16.))
        .rounded(px(20.)).text_color(rgb(p.colors().text))
        .when(glass.is_none(), |d| d.bg(rgb(p.colors().panel)))
        .when(forced, |d| d.border_1().border_color(rgb(p.colors().border)))
        .children(glass.map(|g| g.plate)).on_scroll(|_, _, cx| cx.stop_propagation());
    (body, option)
}

pub(super) fn media_well() -> Div {
    div().relative().w_full().min_w_0().flex().flex_col().items_center().justify_center()
        .overflow_hidden().rounded(px(9.)).bg(rgb(0))
}

// A small pixel pictogram in the empty media area. Actual frames keep the full black matte.
pub(super) fn media_mark(film: bool, p: NativePalette) -> impl IntoElement {
    pixel_mark(film, p, 3)
}

pub(super) fn pixel_mark(film: bool, p: NativePalette, unit: i32) -> impl IntoElement {
    let ink = p.colors();
    gpui::canvas(|_, _, _| (), move |rect, _, window, _| {
        let rect = style::projected_icon(rect);
        let step = rect.size.width / 23.;
        let mut block = |x: i32, y: i32, w: i32, h: i32, color| {
            let origin = rect.origin + gpui::point(step * x as f32, step * y as f32);
            window.paint_quad(gpui::fill(gpui::bounds(origin, gpui::size(step * w as f32, step * h as f32)), rgb(color)));
        };
        if film {
            for x in [0, 5, 10, 15, 20] {
                block(x, 0, 3, 2, ink.muted);
                block(x, 13, 3, 2, ink.muted);
            }
            for i in 0..5 { block(9 + i, 3 + i, 1, 9 - 2 * i, ink.accent); }
        } else {
            block(15, 0, 3, 5, ink.accent);
            block(14, 1, 5, 3, ink.accent);
            for i in 0..6 { block(16 - i, 9 + i, 2 + 2 * i, 1, ink.border); }
            for i in 0..8 { block(7 - i, 7 + i, 2 + 2 * i, 1, ink.muted); }
        }
    }).w(px((23 * unit) as f32)).h(px((15 * unit) as f32)).flex_none()
}

pub(super) fn primary(button: style::Projected<Button>, p: NativePalette) -> style::Projected<Button> {
    button.px_5().h(px(40.)).text_size(type_px(18.)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(p.selection_ink()))
}

pub(super) fn accent(mut button: style::Projected<Button>, p: NativePalette, window: &mut Window, cx: &mut App) -> style::Projected<Button> {
    let id = button.interactivity().element_id.clone().unwrap();
    button.text_color(style::hover_ink(p, p.selection_ink(), style::displayed_lift(id, window, cx)))
}

pub(super) fn active(button: style::Projected<Button>, selected: bool, p: NativePalette,
    window: &mut Window, cx: &mut App) -> style::Projected<Button> {
    motion::tone(button, selected, [p.colors().text, p.selection_ink()], p, window, cx)
        .when(selected, |b| b.font_weight(FontWeight::SEMIBOLD)
            .when(p == NativePalette::Contrast, |b| b.underline()))
}

pub(super) enum DividerInput {
    Grab { at: gpui::Pixels, double: bool },
    Step(f32),
}

impl CreationPanel {
    pub(super) fn studio_divider(&self, id: ElementId, axis: crate::workspace_dock::Axis, title: &'static str,
        change: impl Fn(&mut Self, DividerInput) + Copy + 'static, window: &mut Window, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        use crate::workspace_dock::Axis;
        use gpui::{CursorStyle, KeyDownEvent, MouseButton, MouseDownEvent, Role};
        let cursor = if axis == Axis::X { CursorStyle::ResizeLeftRight } else { CursorStyle::ResizeUpDown };
        let focus = window.use_keyed_state((id.clone(), "focus"), cx, |_, cx| cx.focus_handle().tab_stop(true)).read(cx).clone();
        let p = self.palette;
        let enabled = self.ready();
        div().id(id).flex_none().role(Role::Splitter).aria_label(title)
            .map(|d| match axis {
                Axis::X => d.aria_orientation(gpui::Orientation::Vertical).w(px(axis.strip_width())).h_full(),
                Axis::Y => d.aria_orientation(gpui::Orientation::Horizontal).w_full().h(px(axis.strip_width())),
            })
            .when(p == NativePalette::Contrast, |d| d.border_1().border_color(rgb(p.colors().text)))
            .when(enabled, |d| d.track_focus(&focus).cursor(cursor)
                .focus_visible(move |s| s.border_1().border_color(rgb(p.colors().accent)))
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                    window.prevent_default(); // Keep the timeline or text editor's keyboard focus.
                    let at = if axis == Axis::X { e.position.x } else { e.position.y };
                    change(this, DividerInput::Grab { at, double: e.click_count == 2 });
                    cx.notify();
                    cx.stop_propagation();
                }))
                .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                    if event.prefer_character_input || event.keystroke.modifiers.modified() { return; }
                    let delta = match (axis, event.keystroke.key.as_str()) {
                        (Axis::X, "left") | (Axis::Y, "up") => -16.,
                        (Axis::X, "right") | (Axis::Y, "down") => 16.,
                        _ => return,
                    };
                    change(this, DividerInput::Step(delta));
                    window.prevent_default();
                    cx.stop_propagation();
                    cx.notify();
                })))
    }

    pub(super) fn floating_action(&self, id: impl Into<ElementId>, title: impl Into<gpui::SharedString>, enabled: bool, option: &Option<Surface>,
        window: &mut Window, cx: &mut App) -> style::Projected<Button> {
        let key = id.into();
        let title = title.into();
        let button = Button::new(key.clone()).disabled(!enabled).relative().rounded_full().h(px(38.)).px_4()
            .when(enabled, |b| b.cursor_pointer()).accessibility_label(title.clone()).focus_visible(|s| s.underline());
        let (button, lift) = style::feedback(button, key, self.wire.scope().epoch, enabled, self.palette, window, cx);
        let ink = if enabled { self.palette.colors().text } else { self.palette.colors().muted };
        style::Projected(button.children(option.as_ref().map(|layer| layer(19., lift))))
            .text_color(style::hover_ink(self.palette, ink, lift)).text_size(type_px(17.)).child(title)
    }

    pub(super) fn menu_item(&self, key: String, title: String, window: &mut Window, cx: &mut Context<Self>) -> style::Projected<Button> {
        let key = ElementId::from(key);
        let button = style::selection_card(Button::new(key.clone()), false, self.palette)
            .h(px(36.)).w_full().flex_none().px_3().py_0().flex_row().items_center().gap_2().rounded(px(12.)).cursor_pointer().text_size(type_px(16.))
            .accessibility_label(title.clone()).focus_visible(|s| s.underline())
            .child(div().flex_1().min_w_0().text_left().truncate().child(title));
        style::menu_feedback(button, key, self.wire.scope().epoch, true, self.palette, window, cx)
    }

    pub(super) fn studio_picker(&self, id: &'static str, title: &str, choices: Rc<[style::PickerChoice<String>]>,
        window: &mut Window, cx: &mut Context<Self>, choose: impl Fn(&mut Self, String) + 'static) -> gpui::AnyElement {
        let focus = window.use_keyed_state(format!("{id}-focus"), cx, |_, cx| cx.focus_handle().tab_stop(true)).read(cx).clone();
        self.picker.render(style::PickerView {
            kind: id, id, title: title.to_owned(), choices, enabled: self.ready(), focus: &focus,
            palette: self.palette, group: |_| None,
        }, |this: &mut Self| this.ready().then_some(&mut this.picker), |_| {}, move |this, value, cx| {
            this.picker.retire();
            choose(this, value);
            cx.notify();
        }, window, cx)
    }
}
