//! Oneiron's small, font-independent pixel signature and real navigation shortcuts.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OneironNav { Home, Bot, Tab(TabId), Settings }

type Navigate = Rc<dyn Fn(gpui::Entity<TopbarView>, OneironNav, &mut Window, &mut gpui::App)>;

#[derive(Default)]
pub(super) struct Oneiron {
    pub enabled: bool,
    pub home: bool,
    pub bots: bool,
    pub callback: Option<Navigate>,
    hover: [ScalarTransition; 4],
    displayed: [f32; 4],
    selection_fades: [model::SelectionFade; 4 + PROFILE_TABS.len()],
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
        // Route changes keep the in-flight fade; changing the shell style retires it.
        if enabled != self.oneiron.enabled {
            self.oneiron.selection_fades = Default::default();
            self.oneiron.retire_hover();
            self.tab_hover = Default::default();
            self.tab_hover_displayed = Default::default();
        }
        self.oneiron.enabled = enabled;
        self.oneiron.home = home;
        self.oneiron.bots = bots;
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

    pub(super) fn request_navigation(&self, nav: OneironNav, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(callback) = &self.oneiron.callback {
            callback(cx.entity(), nav, window, cx);
        }
    }

    pub(super) fn oneiron_links(&mut self, trailing: bool, now: f64, window: &Window, cx: &mut Context<Self>) -> gpui::Div {
        let compact = window.viewport_size().width < px(1000.);
        let forced = self.forced;
        let available = self.available(window) && self.oneiron.callback.is_some();
        let enabled = available && !self.input_blocked;
        let immediate = forced || self.reduced_motion;
        let ink = rgb(if forced { 0xffffff } else { 0xe4e0d9 });
        let muted = rgb(if forced { 0xffffff } else { 0xa7a39c });
        let mut links = div().flex().flex_shrink_0().h_full().items_center();
        for (focus_index, (i, nav, title, selected)) in [
            (0, OneironNav::Home, "首页", self.oneiron.home && !self.settings),
            (1, OneironNav::Bot, "Bot", self.selected == TabId::Chat && !self.oneiron.home && self.oneiron.bots && !self.settings),
            (3, OneironNav::Settings, "设置", self.settings),
        ].into_iter().enumerate() {
            if trailing != (nav == OneironNav::Settings) { continue; }
            if !enabled || immediate { self.oneiron.hover[i] = ScalarTransition::default(); }
            let fade = &mut self.oneiron.hover[i];
            if fade.active(now) { window.request_animation_frame(); }
            let strength = fade.sample(now);
            self.oneiron.displayed[i] = strength;
            let mut highlight = ink;
            highlight.a = strength;
            let (selection, indicator) = self.oneiron_indicator(i, selected, 9., now, window);
            let base_ink = muted.blend(highlight);
            let title_ink = if self.oneiron.enabled && !forced { selected_title_ink(base_ink, selection) }
                else if selected { ink } else { base_ink };
            let button = Button::new(("oneiron-nav", i as u64)).relative()
                .flex_shrink_0().h_full().px(px(if compact { 6. } else { 17. }))
                .border_0().rounded(px(0.)).bg(gpui::transparent_black())
                .text_size(px(if compact { 20. } else { 24. }))
                .text_color(title_ink)
                .track_focus(&self.nav_focus[focus_index]).tab_stop(enabled)
                .disabled(!available).accessibility_label(title).aria_selected(selected)
                .focus_visible(|s| s.font_weight(gpui::FontWeight::BOLD))
                .when(enabled, |b| b.cursor_pointer())
                .when(immediate && enabled, |b| b.hover(|s| s.font_weight(gpui::FontWeight::BOLD)))
                .when(!immediate && enabled, |b| b.on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                    let now = this.started.elapsed().as_secs_f64();
                    this.oneiron.hover[i] = ScalarTransition::new(this.oneiron.displayed[i]);
                    this.oneiron.hover[i].retarget(now, if *hovered { 1. } else { 0. }, if *hovered { 0.160 } else { 0.220 });
                    cx.notify();
                })))
                .when(available, |b| b.capture_any_mouse_down(cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    if event.button != MouseButton::Left { return; }
                    window.prevent_default();
                    if this.navigation_blocked(window, cx, true) { cx.stop_propagation(); }
                })))
                .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                    if !crate::controls::primary_activation(event) { return; }
                    let keyboard = !matches!(event, ClickEvent::Mouse(_));
                    if this.available(window) && !this.navigation_blocked(window, cx, keyboard) {
                        cx.stop_propagation();
                        this.request_navigation(nav, window, cx);
                    }
                }))
                .child(title)
                .child(indicator);
            links = links.child(button);
        }
        links
    }
}

impl TopbarView {
    pub(super) fn oneiron_indicator(&mut self, slot: usize, selected: bool, inset: f32, now: f64, window: &Window) -> (f32, impl IntoElement + use<>) {
        let lit = self.oneiron.enabled && self.available(window) && !self.forced;
        let (selection, animating) = self.oneiron.selection_fades[slot].advance(now, selected, !lit || self.reduced_motion);
        if animating { window.request_animation_frame(); }
        let gain = if lit { selection } else { 0. };
        let state = self.shared.clone();
        let fallback = selected && !lit;
        let forced = self.forced;
        let indicator = canvas(move |bounds, window, _| {
            let mut state = state.borrow_mut();
            if let Some(glass) = state.glass {
                let clip = window.content_mask().bounds.intersect(&Bounds::new(
                    point(px(glass.x), px(glass.y)), gpui::size(px(glass.width), px(glass.height))));
                state.lights.extend(indicator_light(slot, bounds, clip,
                    [glass.viewport_width, glass.viewport_height], gain));
            }
        }, move |bounds, _, window, _| {
            if fallback { window.paint_quad(gpui::fill(bounds, rgb(if forced { 0xffffff } else { 0xef7e3f }))); }
        }).absolute().left(px(inset)).right(px(inset)).bottom(px(22.)).h(px(2.));
        (selection, indicator)
    }
}

pub(super) fn selected_title_ink(base: gpui::Rgba, selection: f32) -> gpui::Rgba {
    let mut near_white = rgb(0xfffaf4);
    near_white.a = selection;
    base.blend(near_white)
}

#[cfg(test)]
#[test]
fn selection_brightens_tab_and_link_ink_without_changing_opacity() {
    let bright = rgb(0xfffaf4);
    for base in [rgb(0xaaa59e), rgb(0xa7a39c), rgb(0xe4e0d9)] {
        let off = selected_title_ink(base, 0.);
        let mid = selected_title_ink(base, 0.5);
        let on = selected_title_ink(base, 1.);
        assert_eq!(off, base);
        assert_eq!(on, bright);
        for (off, mid, on) in [(off.r, mid.r, on.r), (off.g, mid.g, on.g), (off.b, mid.b, on.b)] {
            assert!(off < mid && mid < on);
        }
        assert_eq!(mid.a, base.a);
    }
}

fn indicator_light(slot: usize, bounds: Bounds<Pixels>, clip: Bounds<Pixels>, viewport: [f32; 2], gain: f32) -> Option<UiLight> {
    let radius = bounds.size.height * 0.5;
    let y = (bounds.top() + radius).as_f32();
    let (l, r) = (bounds.left() + radius, bounds.right() - radius);
    if !(r > l && radius > px(0.)) { return None; }
    UiLight::graded_segment(9040 + slot as u64, [l.as_f32(), y], [r.as_f32(), y], viewport,
        [1., 0.23, 0.025], bounds.size.height.as_f32(), [1.65 * gain; 2])?
        .clipped_to([clip.left().as_f32(), clip.top().as_f32(), clip.right().as_f32(), clip.bottom().as_f32()])
}

#[cfg(test)]
#[test]
fn indicator_uses_the_measured_stroke_and_clips_the_finite_source() {
    let bounds = Bounds::new(point(px(20.), px(67.)), gpui::size(px(48.), px(2.)));
    let clip = Bounds::new(point(px(30.), px(0.)), gpui::size(px(100.), px(91.)));
    let lamp = indicator_light(4, bounds, clip, [200., 160.], 1.).unwrap();
    assert_eq!(lamp.center, [21., 68.]);
    assert_eq!(lamp.power, 1.65);
    assert!(matches!(lamp.shape, pion_raytrace_lab::ui_material::UiLightShape::ClippedSegment {
        end: [67., 68.], stroke: 2., clip: [30., 0., 130., 91.], ..
    }));
    assert!(indicator_light(4, bounds, clip, [200., 160.], 0.).is_none());
    let outside = Bounds::new(point(px(80.), px(0.)), gpui::size(px(100.), px(91.)));
    assert!(indicator_light(4, bounds, outside, [200., 160.], 1.).is_none());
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
