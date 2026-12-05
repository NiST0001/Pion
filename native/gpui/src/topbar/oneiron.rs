//! Oneiron's small, font-independent pixel signature and real navigation shortcuts.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OneironNav { Home, Bot, Sessions, Settings }

type Navigate = Rc<dyn Fn(OneironNav, &mut Window, &mut gpui::App)>;

#[derive(Default)]
pub(super) struct Oneiron {
    pub enabled: bool,
    pub home: bool,
    pub bots: bool,
    pub callback: Option<Navigate>,
    hover: [ScalarTransition; 4],
    displayed: [f32; 4],
}

impl Oneiron {
    pub(super) fn retire_hover(&mut self) {
        self.hover = Default::default();
        self.displayed = Default::default();
    }
}

impl TopbarView {
    pub(crate) fn set_oneiron_navigation(&mut self, callback: Navigate, cx: &mut Context<Self>) {
        self.oneiron.callback = Some(callback);
        cx.notify();
    }

    pub(crate) fn set_oneiron(&mut self, enabled: bool, home: bool, bots: bool, cx: &mut Context<Self>) {
        let previous = (self.oneiron.enabled, self.oneiron.home, self.oneiron.bots);
        if previous == (enabled, home, bots) { return; }
        self.cancel_gesture();
        self.oneiron.enabled = enabled;
        self.oneiron.home = home;
        self.oneiron.bots = bots;
        self.oneiron.retire_hover();
        self.tab_hover = Default::default();
        self.tab_hover_displayed = Default::default();
        self.layout_changed = true;
        self.shared.borrow_mut().lights.clear();
        cx.notify();
    }

    pub(super) fn oneiron_wordmark(&self, window: &Window) -> gpui::Div {
        let ink = rgb(if self.forced { 0xffffff } else { 0xe4e0d9 });
        let accent = rgb(if self.forced { 0xffffff } else { 0xef7e3f });
        div().absolute().left(px(if window.viewport_size().width < px(700.) { 12. } else { 24. }))
            .top(px(0.)).h_full().flex().items_center()
            .child(wordmark(window.viewport_size().width < px(1000.), ink, accent))
    }

    pub(super) fn activate_oneiron_chat(&self, tab: TabId, window: &mut Window, cx: &mut Context<Self>) {
        if self.oneiron.enabled && tab == TabId::Chat {
            if let Some(callback) = self.oneiron.callback.clone() {
                callback(OneironNav::Sessions, window, cx);
            }
        }
    }

    pub(super) fn oneiron_links(&mut self, trailing: bool, window: &Window, cx: &mut Context<Self>) -> gpui::Div {
        let compact = window.viewport_size().width < px(1000.);
        let forced = self.forced;
        let (visible, active) = self.surface_state(window);
        let available = !self.panel_open && visible && active && self.oneiron.callback.is_some();
        let immediate = forced || self.reduced_motion;
        let ink = rgb(if forced { 0xffffff } else { 0xe4e0d9 });
        let muted = rgb(if forced { 0xffffff } else { 0xa7a39c });
        let accent = rgb(if forced { 0xffffff } else { 0xef7e3f });
        let now = self.started.elapsed().as_secs_f64();
        let mut links = div().flex().flex_shrink_0().h_full().items_center();
        for (focus_index, (i, nav, title, selected)) in [
            (0, OneironNav::Home, "首页", self.oneiron.home && !self.settings),
            (1, OneironNav::Bot, "Bot", self.selected == TabId::Chat && !self.oneiron.home && self.oneiron.bots && !self.settings),
            (3, OneironNav::Settings, "设置", self.settings),
        ].into_iter().enumerate() {
            if trailing != (nav == OneironNav::Settings) { continue; }
            let enabled = available && if self.settings { nav == OneironNav::Settings }
                else { !self.input_blocked };
            if !enabled || immediate { self.oneiron.hover[i] = ScalarTransition::default(); }
            let fade = &mut self.oneiron.hover[i];
            if fade.active(now) { window.request_animation_frame(); }
            let strength = fade.sample(now);
            self.oneiron.displayed[i] = strength;
            let mut highlight = ink;
            highlight.a = strength;
            let callback = self.oneiron.callback.clone();
            let button = Button::new(("oneiron-nav", i as u64)).relative()
                .flex_shrink_0().h_full().px(px(if compact { 6. } else { 17. }))
                .border_0().rounded(px(0.)).bg(gpui::transparent_black())
                .text_size(px(if compact { 20. } else { 24. }))
                .text_color(if selected { ink } else { muted.blend(highlight) })
                .track_focus(&self.nav_focus[focus_index]).tab_stop(enabled)
                .disabled(!enabled).accessibility_label(title).aria_selected(selected)
                .focus_visible(|s| s.font_weight(gpui::FontWeight::BOLD))
                .when(enabled, |b| b.cursor_pointer())
                .when(immediate && enabled, |b| b.hover(|s| s.font_weight(gpui::FontWeight::BOLD)))
                .when(!immediate && enabled, |b| b.on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                    let now = this.started.elapsed().as_secs_f64();
                    this.oneiron.hover[i] = ScalarTransition::new(this.oneiron.displayed[i]);
                    this.oneiron.hover[i].retarget(now, if *hovered { 1. } else { 0. }, if *hovered { 0.160 } else { 0.220 });
                    cx.notify();
                })))
                .when(enabled, |b| b.capture_any_mouse_down(cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    if event.button != MouseButton::Left { return; }
                    window.prevent_default();
                    if !this.settings && crate::glass_window::RootView::topbar_blocked(&cx.entity(), window, cx, true) {
                        cx.stop_propagation();
                    }
                })))
                .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                    if !crate::controls::primary_activation(event) || (nav != OneironNav::Settings && !this.oneiron.enabled) || this.panel_open
                        || !window.is_visible() || !window.is_window_active() { return; }
                    if this.settings {
                        if nav != OneironNav::Settings { return; }
                    } else if crate::glass_window::RootView::topbar_blocked(&cx.entity(), window, cx, true) {
                        return;
                    }
                    if let Some(callback) = &callback { callback(nav, window, cx); }
                }))
                .child(title)
                .when(selected, |b| b.child(div().absolute().left(px(9.)).right(px(9.)).bottom(px(22.))
                    .h(px(2.)).bg(accent)));
            links = links.child(button);
        }
        links
    }
}

fn wordmark(compact: bool, ink: gpui::Rgba, accent: gpui::Rgba) -> impl IntoElement {
    // Seven-row hand-authored bitmap. No bundled font, raster asset or OS lookup.
    const LETTERS: [[u8; 7]; 7] = [
        [14,17,17,17,17,17,14], // O
        [0,0,30,17,17,17,17], // n
        [0,0,14,17,31,16,15], // e
        [4,0,12,4,4,4,14], // i
        [0,0,22,25,16,16,16], // r
        [0,0,14,17,17,17,14], // o
        [0,0,30,17,17,17,17], // n
    ];
    let unit = if compact { 2.0 } else { 2.75 };
    div().id("oneiron-wordmark").role(Role::Image).aria_label("Oneiron").flex_shrink_0().child(
    canvas(|_, _, _| (), move |bounds, _, window, _| {
        let origin = bounds.origin + point(px(0.), px(8.));
        for (letter, rows) in LETTERS.iter().enumerate() {
            for (y, row) in rows.iter().enumerate() {
                for x in 0..5 {
                    if row & (1 << (4 - x)) != 0 {
                        window.paint_quad(gpui::fill(Bounds {
                            origin: origin + point(px((letter * 6 + x) as f32 * unit), px(y as f32 * unit)),
                            size: gpui::size(px(unit), px(unit)),
                        }, ink));
                    }
                }
            }
        }
        for (x, y) in [(1,0), (0,1), (2,1), (1,2)] {
            window.paint_quad(gpui::fill(Bounds {
                origin: origin + point(px((43 + x * 2) as f32 * unit), px((y * 2) as f32 * unit - 5.)),
                size: gpui::size(px(unit * 1.5), px(unit * 1.5)),
            }, accent));
        }
    }).w(px(49. * unit)).h(px(30.)))
}
