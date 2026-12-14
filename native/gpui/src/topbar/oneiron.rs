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
    pub memory_open: bool,
    pub memory_slide: ScalarTransition,
    pub memory_shown: f32,
    pub callback: Option<Navigate>,
    hover: [ScalarTransition; 4],
    displayed: [f32; 4],
    selection_fades: [model::SelectionFade; 4 + PROFILE_TABS.len()],
    indicator_motion: Rc<RefCell<IndicatorMotion>>,
}

#[derive(Default)]
struct IndicatorMotion {
    target: Option<usize>,
    x: ScalarTransition,
    width: ScalarTransition,
    gain: f32,
}

impl IndicatorMotion {
    fn sample(&mut self, slot: usize, bounds: Bounds<Pixels>, now: f64, snap: bool, gain: f32) -> (Bounds<Pixels>, bool) {
        let (x, width) = (bounds.left().as_f32(), bounds.size.width.as_f32());
        if self.target.is_none() || snap {
            self.x = ScalarTransition::new(x);
            self.width = ScalarTransition::new(width);
        } else {
            // Retarget from this instant's displayed position, including a rapid reversal.
            self.x.retarget(now, x, 0.24);
            self.width.retarget(now, width, 0.24);
        }
        self.target = Some(slot);
        self.gain = self.gain.max(gain);
        (Bounds::new(point(px(self.x.sample(now)), bounds.top()),
            gpui::size(px(self.width.sample(now)), bounds.size.height)),
            self.x.active(now) || self.width.active(now))
    }
}

impl Oneiron {
    pub(super) fn retire_indicator(&mut self) {
        *self.indicator_motion.borrow_mut() = IndicatorMotion::default();
    }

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
            *self.oneiron.indicator_motion.borrow_mut() = IndicatorMotion::default();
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
            (1, OneironNav::Bot, "智能体", !self.oneiron.home && !self.settings &&
                ((self.selected == TabId::Chat && self.oneiron.bots) || (self.selected == TabId::Memory && !self.oneiron.memory_open))),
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
                    if nav == OneironNav::Bot && event.button == MouseButton::Right {
                        window.prevent_default();
                        cx.stop_propagation();
                        if !this.navigation_blocked(window, cx, true) {
                            this.rollback(window, cx);
                            let now = this.started.elapsed().as_secs_f64();
                            let memory = &mut this.oneiron;
                            memory.memory_open = !memory.memory_open;
                            memory.memory_slide = ScalarTransition::new(memory.memory_shown);
                            memory.memory_slide.retarget(now, if memory.memory_open { 1. } else { 0. }, 0.22);
                            if memory.memory_open {
                                this.tab_scroll.set_offset(point(px(0.), px(0.)));
                            } else if this.focus[index(PROFILE_TABS, TabId::Memory)].is_focused(window) {
                                window.focus(&this.nav_focus[1], cx);
                            }
                            cx.notify();
                        }
                        return;
                    }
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
                .when(nav == OneironNav::Bot, |b| b.accessibility_label(if self.oneiron.memory_open {
                    "智能体，右键收起记忆"
                } else { "智能体，右键展开记忆" }))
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
        let emit = lit && self.ui_lights;
        let motion = self.oneiron.indicator_motion.clone();
        if !emit { *motion.borrow_mut() = IndicatorMotion::default(); }
        let snap = self.reduced_motion;
        let state = self.shared.clone();
        let fallback = selected && !lit;
        let forced = self.forced;
        let indicator = canvas(move |bounds, window, _| {
            let mut state = state.borrow_mut();
            if selected && emit {
                let mut motion = motion.borrow_mut();
                let (Some(glass), Some(clip)) = (state.glass, state.glass_clip) else {
                    *motion = IndicatorMotion::default();
                    return;
                };
                // Destination eligibility follows its own visible tab; travel
                // across Home / scroller / Settings follows the outer bar clip.
                let destination = bounds.intersect(&window.content_mask().bounds);
                if destination.size.width <= destination.size.height || destination.is_empty() {
                    *motion = IndicatorMotion::default();
                    return;
                }
                let (bounds, moving) = motion.sample(slot, destination, now, snap, gain);
                if moving { window.request_animation_frame(); }
                state.animating |= moving;
                state.lights.extend(indicator_light(slot, bounds, clip,
                    [glass.viewport_width, glass.viewport_height], glass.y + glass.height, motion.gain));
            }
        }, move |bounds, _, window, _| {
            if fallback { window.paint_quad(gpui::fill(bounds, rgb(if forced { 0xffffff } else { 0xef7e3f }))); }
        }).absolute().left(px(inset)).right(px(inset)).bottom(px(0.)).h(px(3.));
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
fn indicator_slide_reverses_from_current_position_and_reduced_motion_snaps() {
    let bounds = |x, width| Bounds::new(point(px(x), px(89.)), gpui::size(px(width), px(2.)));
    let mut motion = IndicatorMotion::default();
    assert_eq!(motion.sample(0, bounds(20., 48.), 0., false, 1.).0.left(), px(20.));
    motion.sample(4, bounds(140., 72.), 0.1, false, 0.);
    let midpoint = motion.sample(4, bounds(140., 72.), 0.22, false, 0.).0;
    assert!(midpoint.left() > px(20.) && midpoint.left() < px(140.));
    let reversed = motion.sample(0, bounds(20., 48.), 0.22, false, 0.).0;
    assert_eq!(midpoint, reversed);
    assert_eq!(motion.gain, 1.);
    assert_eq!(motion.sample(0, bounds(20., 48.), 0.46, false, 1.).0, bounds(20., 48.));
    let (snap, active) = motion.sample(4, bounds(140., 72.), 0.47, true, 1.);
    assert_eq!(snap, bounds(140., 72.));
    assert!(!active);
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

fn indicator_light(slot: usize, bounds: Bounds<Pixels>, clip: Bounds<Pixels>, viewport: [f32; 2], bottom: f32, gain: f32) -> Option<UiLight> {
    let radius = bounds.size.height * 0.5;
    let y = bottom - radius.as_f32();
    let (l, r) = (bounds.left() + radius, bounds.right() - radius);
    if !(r > l && radius > px(0.)) { return None; }
    UiLight::graded_segment(9040 + slot as u64, [l.as_f32(), y], [r.as_f32(), y], viewport,
        [1., 0.23, 0.025], bounds.size.height.as_f32(), [6.60 * gain; 2])?
        .clipped_to([clip.left().as_f32(), clip.top().as_f32(), clip.right().as_f32(), clip.bottom().as_f32()])
        .map(UiLight::upward)
}

#[cfg(test)]
#[test]
fn indicator_crosses_real_nav_regions_without_losing_its_source() {
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        let shared = TopbarState::default();
        let win = cx.open_window(gpui::WindowOptions {
            window_bounds: Some(gpui::WindowBounds::Windowed(Bounds::new(
                point(px(0.), px(0.)), gpui::size(px(680.), px(480.))))),
            ..Default::default()
        }, |window, cx| {
            let dock = DockHandle::default();
            dock.use_profile();
            cx.new(|cx| {
                let mut view = TopbarView::new(window, cx, shared.clone(), false, dock,
                    Box::new(|_, _, _| {}), Box::new(|_, _, _| panic!("unexpected close")));
                view.headless_presented = true;
                view.set_oneiron(true, true, false, cx);
                view.set_oneiron_navigation(Rc::new(|_, _, _, _| {}), cx);
                view
            })
        }).unwrap();
        gpui::AnyWindowHandle::from(win).update(cx, |root, window, cx| {
            let tabs = root.downcast::<TopbarView>().ok().unwrap();
            let lights_enabled = std::cell::Cell::new(true);
            let scroll = std::cell::Cell::new(None);
            let resize = std::cell::Cell::new(None);
            let mut draw = |time: f64, home: bool, settings: bool| {
                let resized = resize.take();
                if let Some(size) = resized {
                    window.resize(size);
                    window.bounds_changed(cx);
                }
                tabs.update(cx, |tabs, cx| {
                    tabs.set_ui_lights_enabled(lights_enabled.get(), cx);
                    if let Some(x) = scroll.take() { tabs.tab_scroll.set_offset(point(px(x), px(0.))); }
                    tabs.started = Instant::now() - Duration::from_secs_f64(time);
                    tabs.set_oneiron(true, home, false, cx);
                    tabs.advance(window, false, false, settings, cx);
                    cx.notify();
                });
                window.refresh();
                window.draw(cx).clear(cx);
                let lamps = shared.borrow().lights.clone();
                if resized.is_some() {
                    let layout = tabs.read(cx).measured.borrow().unwrap();
                    let target = layout.slots[0]; // Current Chat, inside the scroller.
                    assert_eq!(lamps.len(), 1);
                    let lamp = lamps[0];
                    let pion_raytrace_lab::ui_material::UiLightShape::UpwardSegment { end, .. } = lamp.shape else { panic!("single underline"); };
                    assert!((lamp.center[0] - target.left().as_f32() - 17.5).abs() < 0.1);
                    assert!((end[0] - target.right().as_f32() + 17.5).abs() < 0.1);
                    assert_eq!(lamp.viewport, [window.viewport_size().width.as_f32(), window.viewport_size().height.as_f32()]);
                    let mut motion = tabs.read(cx).oneiron.indicator_motion.borrow_mut();
                    assert!(!motion.x.active(time) && !motion.width.active(time));
                }
                lamps
            };
            draw(0., true, false);
            let home = draw(0.5, true, false);
            assert_eq!(home.len(), 1);
            let first = draw(1., false, false);
            assert_eq!(first.len(), 1, "target scroll clip retired the traveling Home-to-Chat light");
            assert_eq!(first[0].center, home[0].center);
            let middle = draw(1.12, false, false);
            assert_eq!(middle.len(), 1);
            let chat = draw(1.3, false, false);
            assert_eq!(chat.len(), 1);
            assert!(home[0].center[0] < middle[0].center[0] && middle[0].center[0] < chat[0].center[0]);
            let start = draw(2., false, true);
            assert_eq!(start.len(), 1, "Settings must retain the same traveling source");
            assert_eq!(start[0].center, chat[0].center);
            assert_eq!(draw(2.12, false, true).len(), 1);
            assert_eq!(draw(2.3, false, true).len(), 1);
            draw(3., false, false);
            assert_eq!(draw(3.3, false, false).len(), 1);
            draw(3.31, true, false);
            draw(3.32, false, false); // Resize during a real page slide.
            for (i, (width, height)) in [(1180., 720.), (980., 680.), (680., 480.), (1100., 800.)].into_iter().enumerate() {
                resize.set(Some(gpui::size(px(width), px(height))));
                draw(3.33 + i as f64 * 0.01, false, false);
            }
            resize.set(Some(gpui::size(px(680.), px(480.))));
            draw(3.38, false, false);
            scroll.set(Some(-1000.));
            assert!(draw(3.4, false, false).is_empty(), "a fully scrolled-out destination must retire the light");
            lights_enabled.set(false);
            scroll.set(Some(0.));
            assert!(draw(3.5, false, false).is_empty(), "lights-off keeps text feedback without lamp work");
            assert!(tabs.read(cx).oneiron.indicator_motion.borrow().target.is_none());
            for light in home.into_iter().chain(first).chain(middle).chain(chat).chain(start) {
                assert_eq!(light.center[1] + 1.5, TOPBAR_HEIGHT);
                eprintln!("TOPBAR_NAV center={:?} shape={:?}", light.center, light.shape);
            }
        }).unwrap();
        cx.to_async().spawn(async |cx| cx.update(|cx| cx.quit())).detach();
    });
}

#[cfg(test)]
#[test]
fn indicator_uses_the_measured_stroke_and_clips_the_finite_source() {
    let bounds = Bounds::new(point(px(20.), px(67.)), gpui::size(px(48.), px(3.)));
    let clip = Bounds::new(point(px(30.), px(0.)), gpui::size(px(100.), px(91.)));
    let lamp = indicator_light(4, bounds, clip, [200., 160.], 91., 1.).unwrap();
    assert_eq!(lamp.center, [21.5, 89.5]);
    assert_eq!(lamp.power, 6.60);
    assert!(matches!(lamp.shape, pion_raytrace_lab::ui_material::UiLightShape::UpwardSegment {
        end: [66.5, 89.5], stroke: 3., clip: Some([30., 0., 130., 91.]), ..
    }));
    assert!(indicator_light(4, bounds, clip, [200., 160.], 91., 0.).is_none());
    let outside = Bounds::new(point(px(80.), px(0.)), gpui::size(px(100.), px(91.)));
    assert!(indicator_light(4, bounds, outside, [200., 160.], 91., 1.).is_none());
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
