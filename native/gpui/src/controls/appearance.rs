//! One fold per editor. Measure the full, wrapping content, then clip only its viewport.
use crate::{p4_models::panel_style, theme::NativePalette, workbench_controls::button};
use gpui::{App, Context, Div, ElementId, FontWeight, Pixels, Window, div, prelude::*, px, rgb};
use gpui_base::{Button, ElementExt};
use pion_ui::animation::Disclosure;
use std::{cell::Cell, rc::Rc, time::Instant};

pub(crate) struct Section {
    fold: Disclosure,
    last: Option<Instant>,
    height: Rc<Cell<Pixels>>,
}

impl Section {
    pub(crate) fn new(open: bool) -> Self {
        Self { fold: Disclosure::new(open), last: None, height: Rc::default() }
    }

    pub(crate) fn open(&self) -> bool {
        self.fold.open
    }
    pub(crate) fn visible(&self) -> bool {
        self.open() || self.fold.amount > 0.
    }

    pub(crate) fn reveal(&mut self) {
        self.fold.set_open(true, true);
        self.last = None;
    }

    pub(crate) fn toggle(&mut self, cx: &App) {
        self.fold.toggle(false);
        self.last = Some(cx.background_executor().now());
    }

    pub(crate) fn render<T: 'static>(
        &mut self,
        id: &'static str,
        title: &'static str,
        detail: String,
        enabled: bool,
        palette: NativePalette,
        body: Option<Div>,
        toggle: impl Fn(&mut T, &mut Window, &mut Context<T>) + 'static,
        window: &mut Window,
        cx: &mut Context<T>,
    ) -> Div {
        let now = cx.background_executor().now();
        let dt = self.last.take().map_or(0., |last| now.duration_since(last).as_secs_f64());
        self.fold.advance(dt, !enabled || cx.reduce_motion() || palette == NativePalette::Contrast);
        if self.fold.moving() {
            self.last = Some(now);
            window.request_animation_frame();
        }
        let header = heading(id.into(), title, detail, self.open(), 0, enabled, palette, window, cx)
            .on_click(cx.listener(move |this, _, window, cx| toggle(this, window, cx)));
        let group = div().flex_none().w_full().min_w_0().flex().flex_col().child(header);
        let Some(body) = body.filter(|_| self.visible()) else {
            return group;
        };
        let height = self.height.clone();
        let amount = self.fold.amount;
        group.child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .when(amount < 1., |d| d.h(height.get() * amount).overflow_hidden().opacity(amount))
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex_none()
                        .pt(px(10.))
                        .on_prepaint(move |bounds, _, _| height.set(bounds.size.height))
                        .child(body),
                ),
        )
    }
}

pub(crate) fn heading(
    id: ElementId,
    title: &'static str,
    detail: String,
    open: bool,
    generation: u64,
    enabled: bool,
    p: NativePalette,
    window: &mut Window,
    cx: &mut App,
) -> panel_style::Projected<Button> {
    let title = button(id.clone(), title, p)
        .disabled(!enabled)
        .aria_expanded(open)
        .w_full()
        .min_w_0()
        .h(px(64.))
        .rounded(px(16.))
        .px_4()
        .gap_3()
        .text_size(px(21.))
        .font_weight(FontWeight::SEMIBOLD)
        .when(open, |b| b.text_color(rgb(p.selection_ink())))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_left()
                .text_size(px(17.))
                .font_weight(FontWeight::NORMAL)
                .text_color(rgb(p.colors().muted))
                .child(detail),
        )
        .child(if open { "▾" } else { "›" });
    panel_style::card_feedback(title, id, generation, enabled, 16., p, window, cx)
}
