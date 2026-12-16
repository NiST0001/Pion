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

pub(super) fn heading(title: &str) -> Div {
    div().min_w_0().text_size(px(19.)).line_height(px(26.)).font_weight(FontWeight::SEMIBOLD)
        .child(title.to_owned())
}

pub(super) fn caption(text: &str, p: NativePalette) -> Div {
    style::settings_hint(text, p).min_w_0().text_size(px(14.)).line_height(px(20.))
}

pub(super) type Surface = Rc<dyn Fn(f32, f32) -> gpui::AnyElement>;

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
    let ink = p.colors();
    gpui::canvas(|_, _, _| (), move |rect, _, window, _| {
        let mut block = |x: i32, y: i32, w: i32, h: i32, color| {
            let origin = rect.origin + gpui::point(px((x * 3) as f32), px((y * 3) as f32));
            window.paint_quad(gpui::fill(gpui::bounds(origin, gpui::size(px((w * 3) as f32), px((h * 3) as f32))), rgb(color)));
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
    }).w(px(69.)).h(px(45.)).flex_none()
}

pub(super) fn primary(button: style::Projected<Button>, p: NativePalette) -> style::Projected<Button> {
    button.px_5().h(px(40.)).text_size(px(18.)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(p.selection_ink()))
}

pub(super) fn active(button: style::Projected<Button>, selected: bool, p: NativePalette,
    window: &mut Window, cx: &mut App) -> style::Projected<Button> {
    motion::tone(button, selected, [p.colors().text, p.selection_ink()], p, window, cx)
        .when(selected, |b| b.font_weight(FontWeight::SEMIBOLD)
            .when(p == NativePalette::Contrast, |b| b.underline()))
}

impl CreationPanel {
    pub(super) fn floating_action(&self, id: impl Into<ElementId>, title: &'static str, enabled: bool, option: &Option<Surface>,
        window: &mut Window, cx: &mut App) -> style::Projected<Button> {
        let key = id.into();
        let button = Button::new(key.clone()).disabled(!enabled).relative().rounded_full().h(px(38.)).px_4()
            .when(enabled, |b| b.cursor_pointer()).accessibility_label(title).focus_visible(|s| s.underline());
        let (button, lift) = style::feedback(button, key, self.wire.scope().epoch, enabled, self.palette, window, cx);
        let ink = if enabled { self.palette.colors().text } else { self.palette.colors().muted };
        style::Projected(button.children(option.as_ref().map(|layer| layer(19., lift))))
            .text_color(rgb(ink)).text_size(px(17.)).child(title)
    }

    pub(super) fn menu_item(&self, key: String, title: String, window: &mut Window, cx: &mut Context<Self>) -> style::Projected<Button> {
        let key = ElementId::from(key);
        let button = style::selection_card(Button::new(key.clone()), false, self.palette)
            .h(px(36.)).w_full().flex_none().px_3().py_0().flex_row().items_center().gap_2().rounded(px(12.)).cursor_pointer().text_size(px(16.))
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
