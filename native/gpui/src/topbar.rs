//! Native workspace tabs and measured glass selection lamp.
use std::{cell::RefCell, rc::Rc, time::{Duration, Instant}};

use gpui::{canvas, div, point, prelude::*, px, rgb, Bounds, ClickEvent, Context, DispatchPhase,
    FocusHandle, KeyDownEvent, MouseButton, MouseDownEvent, MouseExitEvent, MouseMoveEvent,
    MouseUpEvent, PathBuilder, Pixels, Point, Render, Role, ScrollEvent, ScrollHandle, Size, Subscription, Window};
use gpui_base::Button;
use pion_raytrace_lab::{glass_surface::GlassSurface, ui_material::UiLight};
use pion_ui::{animation::ScalarTransition, effects::motion::MotionClock};

#[path = "topbar_model.rs"]
mod model;
mod oneiron;
pub(crate) use oneiron::OneironNav;
pub use model::TabId;
pub(crate) use model::{HOLD, SLOP_SQUARED};
use model::{Gesture, Order, Release, TABS, Target, index};
use crate::dock_host::DockHandle;
use crate::workspace_dock::ALL_TABS as PROFILE_TABS;

type ProfileOrder = [TabId; PROFILE_TABS.len()];

fn profile_step(order: impl AsRef<[TabId]>, tab: TabId, backwards: bool) -> TabId {
    model::step(order.as_ref(), tab, backwards)
}

fn profile_key(order: impl AsRef<[TabId]>, tab: TabId, key: &str, control: bool) -> Option<TabId> {
    let order = order.as_ref();
    match (control, key.as_bytes()) {
        (true, [digit @ b'1'..=b'9']) => order.get(usize::from(digit - b'1')).copied(),
        (false, b"left") => Some(profile_step(order, tab, true)),
        (false, b"right") => Some(profile_step(order, tab, false)),
        (false, b"home") => order.first().copied(),
        (false, b"end") => order.last().copied(),
        _ => None,
    }
}

pub(crate) const TOPBAR_HEIGHT: f32 = 52.0 * 7.0 / 4.0;
// Only the in-app buttons are temporarily hidden; window manager and key paths stay active.
const SHOW_MAXIMIZE_AND_CLOSE: bool = false;

/// Current-window actions shared by the title bar and its keyboard shortcuts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum WindowControl {
    Minimize,
    ToggleMaximize,
}

impl WindowControl {
    pub(super) fn for_key(stroke: &gpui::Keystroke) -> Option<Self> {
        let mods = stroke.modifiers;
        if !mods.control || !mods.shift || mods.alt || mods.platform || mods.function {
            return None;
        }
        match stroke.key.as_str() {
            "f9" => Some(Self::Minimize),
            "f10" => Some(Self::ToggleMaximize),
            _ => None,
        }
    }

    fn available(self, window: &Window) -> bool {
        let controls = window.window_controls();
        match self {
            Self::Minimize => controls.minimize,
            Self::ToggleMaximize => controls.maximize && !window.is_fullscreen(),
        }
    }

    pub(super) fn request(self, window: &Window) {
        if !self.available(window) { return; }
        match self {
            Self::Minimize => window.minimize_window(),
            // GPUI's Wayland backend selects set/unset from the confirmed state.
            Self::ToggleMaximize => window.zoom_window(),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Layout {
    slots: [Bounds<Pixels>; PROFILE_TABS.len()],
    clip: Option<Bounds<Pixels>>,
    bar: Bounds<Pixels>,
    viewport: Size<Pixels>,
    scale: f32,
}

impl Layout {
    fn in_window(self, p: Point<Pixels>) -> bool {
        p.x >= px(0.) && p.y >= px(0.) && p.x < self.viewport.width && p.y < self.viewport.height
    }

    fn hit(self, p: Point<Pixels>) -> Option<usize> {
        if !self.in_window(p) { return None; }
        self.slots.iter().position(|bounds| {
            let bounds = self.clip.map_or(*bounds, |clip| bounds.intersect(&clip));
            p.x >= bounds.origin.x && p.x < bounds.origin.x + bounds.size.width
                && p.y >= bounds.origin.y && p.y < bounds.origin.y + bounds.size.height
        })
    }

    fn target(self, p: Point<Pixels>) -> Target {
        if let Some(slot) = self.hit(p) { return Target::Slot(slot); }
        if self.in_window(p) && p.y >= self.bar.bottom()
            && p.x >= self.bar.origin.x && p.x < self.bar.right() {
            Target::Content
        } else {
            Target::Neither
        }
    }

    fn current(self, window: &Window) -> bool {
        self.viewport == window.viewport_size() && self.scale == window.scale_factor()
    }
}

fn coords(p: Point<Pixels>) -> [f32; 2] { [p.x.into(), p.y.into()] }

fn glass_layout(origin: [f32; 2], size: [f32; 2], viewport: [f32; 2]) -> Option<GlassSurface> {
    (size[0] > 0.0 && size[1] > 0.0).then_some(GlassSurface {
        x: origin[0], y: origin[1], width: size[0], height: size[1],
        viewport_width: viewport[0], viewport_height: viewport[1], corner_radius: 0.0,
    })
}

fn indicator_layout_changed(previous: Option<GlassSurface>, current: Option<GlassSurface>) -> bool {
    previous != current
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Slot { x: f32, top: f32, width: f32 }

impl Slot {
    fn measure(x: f32, y: f32, width: f32) -> Self {
        Self { x: x + width * 0.5, top: y, width }
    }

    fn lamp(self, glass: GlassSurface, clip_x: Option<[f32; 2]>) -> Option<UiLight> {
        let [clip_left, clip_right] = clip_x.unwrap_or([0., glass.viewport_width]);
        let right = (glass.x + glass.width).min(glass.viewport_width).min(clip_right);
        let left = glass.x.max(clip_left).max(0.0);
        let fit = 2.0 * (self.x - left).min(right - self.x);
        let top = self.top.max(glass.y).max(0.0);
        let bottom = (glass.y + glass.height).min(glass.viewport_height);
        // The slot provides the horizontal projection and available top, but
        // the seat is the visible outer bar edge, independent of its border.
        UiLight::topbar_tab(self.x, [top, bottom], [glass.viewport_width, glass.viewport_height],
            (self.width - self.width.min(8.0) * 0.5).min(fit)).map(UiLight::upward)
    }
}

// High-contrast counterpart of the optical lamp. Use GPUI's arc primitive
// at the tangencies of the same measured support lines and authored radius.
fn high_contrast_tab(light: UiLight) -> Option<gpui::Path<Pixels>> {
    let [[left, top], [right, _], [foot_r, bottom], [foot_l, _]] = light.trapezoid_corners()?;
    let radius = light.trapezoid_corner_radius();
    let (run, rise) = (foot_r - right, bottom - top);
    if !(rise > 0. && run >= 0. && radius > 0.) { return None; }
    let length = rise.hypot(run);
    let (u, v) = (run / length, rise / length);
    let k = v / (1. + u);
    let (s, b) = (radius * k, radius / k);
    let arcs = [
        ([left - s*u, top + s*v], [left + s, top]),
        ([right - s, top], [right + s*u, top + s*v]),
        ([foot_r - b*u, bottom - b*v], [foot_r - b, bottom]),
        ([foot_l + b, bottom], [foot_l + b*u, bottom - b*v]),
    ];
    let p = |[x, y]: [f32; 2]| point(px(x), px(y));
    let mut path = PathBuilder::fill();
    path.move_to(p(arcs[0].0));
    for (i, (a, b)) in arcs.into_iter().enumerate() {
        if i > 0 { path.line_to(p(a)); }
        if a != b { path.arc_to(p([radius, radius]), px(0.), false, true, p(b)); }
    }
    path.close();
    path.build().ok()
}

// Animate in logical slot space, then project through this frame's actual layout.
// A resize or sidebar reflow changes only the projection, not the transition.
fn project(slots: &[Slot], position: f32) -> Slot {
    let lo = position.floor() as usize;
    let t = position - lo as f32;
    let a = slots[lo];
    let b = slots[(lo + 1).min(slots.len() - 1)];
    let lerp = |a, b| a + (b - a) * t;
    Slot { x: lerp(a.x, b.x), top: lerp(a.top, b.top), width: lerp(a.width, b.width) }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CommittedOrder([&'static str; TABS.len()]);

impl CommittedOrder {
    pub(crate) fn parse(keys: &[&str]) -> Option<Self> {
        Some(Self(model::parse_order(keys)?.map(TabId::key)))
    }

    pub(crate) fn keys(&self) -> &[&'static str] { &self.0 }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct HeldTitle {
    /// Logical window coordinates: [left, top, right, bottom].
    pub(crate) bounds: [f32; 4],
    pub(crate) strength: f32,
}

impl HeldTitle {
    fn measured(title: Bounds<Pixels>, mask: Bounds<Pixels>, slot: Bounds<Pixels>, strength: f32) -> Option<Self> {
        let clip = mask.intersect(&slot);
        let visible = title.intersect(&clip);
        if visible.size.width <= px(0.) || visible.size.height <= px(0.) { return None; }
        // Leave room for the glyph contour without extending into adjacent slots.
        let pad = px(2.);
        Some(Self {
            bounds: [
                (title.origin.x - pad).max(clip.origin.x).into(),
                (title.origin.y - pad).max(clip.origin.y).into(),
                (title.right() + pad).min(clip.right()).into(),
                (title.bottom() + pad).min(clip.bottom()).into(),
            ],
            strength,
        })
    }
}

// Visual only: the gesture and dock have already been released or cancelled.
#[derive(Clone, Copy)]
struct TitleFade {
    tab: TabId,
    layout: Layout,
    from: f32,
    started: Duration,
}

impl TitleFade {
    fn strength(self, now: Duration) -> Option<f32> {
        model::title_fade(self.from, now.saturating_sub(self.started))
    }
}

#[derive(Default)]
pub struct TopbarShared {
    pub glass: Option<GlassSurface>,
    // Outer host clip, captured before the central tab scroller narrows it.
    pub(crate) glass_clip: Option<Bounds<Pixels>>,
    pub(crate) replay_body: Option<Bounds<Pixels>>,
    pub(crate) replay_crop: Option<Bounds<Pixels>>,
    pub lights: Vec<UiLight>,
    pub animating: bool,
    pub(crate) held_title: Option<HeldTitle>,
    pub(crate) pending_committed_order: Option<CommittedOrder>,
}
pub type TopbarState = Rc<RefCell<TopbarShared>>;

type OnTabSelected = Box<dyn Fn(TabId, &mut Window, &mut gpui::App)>;
type OnWindowClose = Box<dyn Fn(gpui::Entity<TopbarView>, &mut Window, &mut gpui::App)>;

pub struct TopbarView {
    shared: TopbarState,
    on_select: OnTabSelected,
    on_window_close: OnWindowClose,
    dock: DockHandle,
    order: Order,
    profile_order: ProfileOrder,
    selected: TabId,
    gesture: Option<(Gesture, Layout)>,
    measured: Rc<RefCell<Option<Layout>>>,
    focus: [FocusHandle; PROFILE_TABS.len()],
    nav_focus: [FocusHandle; 3 + oneiron::CREATION_LINKS.len()], // Home, Bot, Settings, then Creation routes.
    #[cfg(test)]
    headless_presented: bool,
    tab_scroll: ScrollHandle,
    tab_hover: [ScalarTransition; PROFILE_TABS.len()],
    tab_hover_displayed: [f32; PROFILE_TABS.len()],
    _subscriptions: Vec<Subscription>,
    input_blocked: bool,
    layout_changed: bool,
    hold_frame_pending: bool,
    hold_ready: bool,
    title_fade: Option<TitleFade>,
    reduced_motion: bool,
    target: usize,
    transition: ScalarTransition,
    position: f32,
    clock: MotionClock,
    started: Instant,
    panel_open: bool,
    settings: bool,
    forced: bool,
    ui_lights: bool,
    window_chrome: Option<bool>,
    chrome_hover: [ScalarTransition; 3],
    oneiron: oneiron::Oneiron,
}
impl TopbarView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>, shared: TopbarState, forced: bool, dock: DockHandle, on_select: OnTabSelected, on_window_close: OnWindowClose) -> Self {
        let focus = PROFILE_TABS.map(|_| cx.focus_handle());
        let mut subscriptions = vec![
            cx.observe_window_activation(window, |this: &mut Self, window, cx| {
                if !window.is_window_active() { this.rollback(window, cx); }
            }),
            cx.observe_window_bounds(window, |this: &mut Self, window, cx| {
                this.rollback(window, cx);
                if this.dock.profile() {
                    let nav = match this.selected_navigation() {
                        nav @ OneironNav::Creation(_) => nav,
                        _ => OneironNav::Tab(this.selected),
                    };
                    this.reveal_navigation(nav);
                    cx.notify();
                } else if this.window_chrome.is_some() { cx.notify(); }
            }),
            // Wayland reports changes to xdg_toplevel.wm_capabilities here.
            cx.observe_window_appearance(window, |this: &mut Self, _, cx| {
                if this.window_chrome.is_some() { cx.notify(); }
            }),
            cx.observe_window_visibility(window, |this: &mut Self, _, window, cx| {
                if !window.is_visible() { this.rollback(window, cx); }
            }),
        ];
        for (id, handle) in PROFILE_TABS.into_iter().zip(&focus) {
            if dock.profile() {
                subscriptions.push(cx.on_focus(handle, window, move |this: &mut Self, _, cx| {
                    // Pointer focus must not scroll a partly clipped source out
                    // from under an armed press. Selection can reveal it on release.
                    if this.gesture.is_none() {
                        this.reveal_navigation(OneironNav::Tab(id));
                        cx.notify();
                    }
                }));
            }
            subscriptions.push(cx.on_blur(handle, window, move |this: &mut Self, window, cx| {
                if this.gesture.as_ref().is_some_and(|(g, _)| g.tab == id)
                    || this.title_fade.is_some_and(|fade| fade.tab == id) {
                    this.rollback(window, cx);
                }
            }));
        }
        let nav_focus = std::array::from_fn(|_| cx.focus_handle());
        for ((page, _), handle) in oneiron::CREATION_LINKS.into_iter().zip(&nav_focus[3..]) {
            subscriptions.push(cx.on_focus(handle, window, move |this: &mut Self, _, cx| {
                this.reveal_navigation(OneironNav::Creation(page));
                cx.notify();
            }));
        }
        Self {
            shared, on_select, on_window_close, dock, order: TABS, profile_order: PROFILE_TABS,
            selected: TabId::Chat, gesture: None, measured: Rc::default(),
            focus, nav_focus,
            #[cfg(test)] headless_presented: false,
            _subscriptions: subscriptions, input_blocked: false, layout_changed: false,
            hold_frame_pending: false, hold_ready: false, title_fade: None, reduced_motion: false,
            target: 0, transition: ScalarTransition::default(), position: 0.0,
            clock: MotionClock::default(), started: Instant::now(),
            panel_open: false, settings: false, forced, ui_lights: true,
            window_chrome: None, chrome_hover: Default::default(),
            oneiron: Default::default(),
            tab_scroll: ScrollHandle::new(),
            tab_hover: Default::default(), tab_hover_displayed: Default::default(),
        }
    }

    pub(super) fn set_window_chrome(&mut self, enabled: Option<bool>, cx: &mut Context<Self>) {
        if self.window_chrome != enabled {
            self.window_chrome = enabled;
            self.chrome_hover = Default::default();
            cx.notify();
        }
    }

    fn window_buttons(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let enabled = self.window_chrome? && window.is_visible() && window.is_window_active();
        let palette = if self.forced { crate::theme::NativePalette::Contrast } else { Default::default() };
        let maximized = window.is_maximized();
        if !SHOW_MAXIMIZE_AND_CLOSE { self.chrome_hover[2] = ScalarTransition::default(); }
        let mut size_buttons = div().flex().items_center().gap(px(4.))
            .when(SHOW_MAXIMIZE_AND_CLOSE && window.viewport_size().width < px(820.), |row| row.flex_col());
        let mut size_buttons_present = false;
        for (i, (control, id, label)) in [
            (WindowControl::Minimize, "window-minimize", "最小化"),
            (WindowControl::ToggleMaximize, "window-toggle-maximize", if maximized { "还原" } else { "最大化" }),
        ].into_iter().enumerate() {
            if (control == WindowControl::ToggleMaximize && !SHOW_MAXIMIZE_AND_CLOSE) || !control.available(window) {
                self.chrome_hover[i] = ScalarTransition::default();
                continue;
            }
            size_buttons_present = true;
            let button = crate::workbench_controls::button(id, label, palette).w(px(62.));
            size_buttons = size_buttons.child(self.style_chrome_button(i, button, enabled, palette, window, cx).on_click(cx.listener(move |_, event: &ClickEvent, window, cx| {
                if !crate::controls::primary_activation(event) { return; }
                if control == WindowControl::ToggleMaximize && maximized != window.is_maximized() {
                    cx.notify(); // A configure raced the displayed action; repaint before another click.
                    return;
                }
                if crate::glass_window::RootView::topbar_window_control_allowed(&cx.entity(), window, cx) {
                    control.request(window);
                }
            })));
        }
        let close = SHOW_MAXIMIZE_AND_CLOSE.then(|| {
            let close = crate::workbench_controls::button("window-close", "×", palette)
                .w(px(32.)).text_size(px(22.)).accessibility_label("关闭窗口");
            self.style_chrome_button(2, close, enabled, palette, window, cx)
                // Preserve the editor's preedit on pointer activation.
                .on_any_mouse_down(|_, window, _| window.prevent_default())
                .on_click(cx.listener(Self::activate_close))
        });
        Some(div().ml_auto().pl(px(6.)).flex().flex_shrink_0().items_center().gap(px(4.))
            .when(size_buttons_present, |row| row.child(size_buttons)).children(close))
    }

    fn activate_close(&mut self, event: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        if crate::controls::primary_activation(event) {
            (self.on_window_close)(cx.entity(), window, cx);
        }
    }

    fn style_chrome_button(&mut self, i: usize, button: Button, enabled: bool,
        palette: crate::theme::NativePalette, window: &Window, cx: &mut Context<Self>,
    ) -> crate::p4_models::panel_style::Projected<Button> {
        let colors = palette.colors();
        let immediate = self.forced || self.reduced_motion;
        let fade = &mut self.chrome_hover[i];
        if !enabled || immediate { *fade = ScalarTransition::default(); }
        // Keep the chrome out of Tab traversal. The existing chords, WM close
        // action and /quit provide independent keyboard paths.
        let now = self.started.elapsed().as_secs_f64();
        let lift = fade.sample(now);
        if fade.active(now) { window.request_animation_frame(); }
        let button = button.focusable(false).px(px(0.)).disabled(!enabled)
            .when(!self.forced, |b| b.relative().border_0().child(crate::controls::content_glass::floating(6., lift, false)));
        let button = crate::p4_models::panel_style::Projected(button);
        if !enabled {
            button.opacity(0.6)
        } else if immediate {
            let forced = self.forced;
            button.cursor_pointer().hover(move |style| {
                let style = if forced { style.bg(rgb(colors.raised)) } else { style.underline() };
                if forced { style.border_color(rgb(colors.accent)) } else { style }
            })
        } else {
            button.cursor_pointer()
                .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                    let now = this.started.elapsed().as_secs_f64();
                    this.chrome_hover[i].retarget(now, if *hovered { 1. } else { 0. }, if *hovered { 0.160 } else { 0.085 });
                    cx.notify();
                }))
        }
    }

    pub(crate) fn selected_tab(&self) -> TabId { self.selected }

    fn tab_order(&self) -> &[TabId] {
        if self.dock.profile() { &self.profile_order } else { &self.order }
    }

    // Dock slots and Ctrl+digit keep their workspace identities. Scroll indices
    // also count route buttons and the closing children still occupying space.
    fn scrolling_links(&self, rendered: bool) -> Vec<OneironNav> {
        let mut links = Vec::new();
        if self.oneiron.enabled {
            if self.oneiron.memory_open || rendered && self.oneiron.memory_shown > 0. {
                links.push(OneironNav::Tab(TabId::Memory));
            }
            links.extend(self.oneiron.creation.links(rendered).iter().map(|&(page, _)| OneironNav::Creation(page)));
        }
        links.extend(self.tab_order().iter().copied()
            .filter(|&id| !self.oneiron.enabled || id != TabId::Memory).map(OneironNav::Tab));
        links
    }

    fn visible_tabs(&self) -> Vec<TabId> {
        self.scrolling_links(false).into_iter().filter_map(|nav| match nav {
            OneironNav::Tab(tab) => Some(tab),
            _ => None,
        }).collect()
    }

    fn reveal_navigation(&self, nav: OneironNav) {
        if let Some(slot) = self.scrolling_links(true).iter().position(|&item| item == nav) {
            self.tab_scroll.scroll_to_item(slot);
        }
    }

    pub(crate) fn selected_slot(&self) -> usize {
        if self.dock.profile() { index(self.display_order(self.profile_order), self.selected) }
        else { index(self.display_order(self.order), self.selected) }
    }

    /// Stable, committed keys for an optional host-owned layout snapshot.
    pub fn committed_order(&self) -> [&'static str; TABS.len()] { self.order.map(TabId::key) }

    /// Apply a complete valid snapshot; invalid keys leave the current order intact.
    pub fn apply_order(&mut self, keys: &[&str], window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(order) = model::parse_order(keys) else { return false; };
        self.rollback(window, cx);
        if self.order != order {
            self.order = order;
            self.layout_changed = true;
            cx.notify();
            window.refresh();
        }
        true
    }

    /// Root supplies the live IME/picker/modal gate before dispatch to the tab bar.
    pub fn set_input_guard(&mut self, blocked: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.input_blocked != blocked {
            self.input_blocked = blocked;
            if blocked {
                self.cancel_gesture();
                self.tab_hover = Default::default();
                self.tab_hover_displayed = Default::default();
                self.oneiron.retire_hover();
            }
            cx.notify();
            window.refresh();
        }
    }

    pub fn cancel_gesture(&mut self) -> bool {
        let Some((gesture, _)) = self.gesture.take() else {
            if self.title_fade.is_none() { return false; }
            self.retire_hold();
            return true;
        };
        self.retire_hold();
        self.dock.cancel();
        self.layout_changed |= gesture.dragging();
        true
    }

    fn retire_hold(&mut self) {
        self.hold_ready = false;
        self.title_fade = None;
        self.shared.borrow_mut().held_title = None;
    }

    fn snapshot_title_fade(&self, tab: TabId, layout: Layout, now: Duration) -> Option<TitleFade> {
        if self.reduced_motion || self.forced || self.layout_changed { return None; }
        let from = self.shared.borrow().held_title?.strength;
        (from > 0.0).then_some(TitleFade { tab, layout, from, started: now })
    }

    fn start_title_fade(&mut self, fade: Option<TitleFade>, window: &Window, cx: &mut Context<Self>) {
        if let Some(fade) = fade.filter(|fade| self.valid_title_fade(*fade, window)) {
            self.title_fade = Some(fade);
            self.request_hold_frame(window, cx);
        }
    }

    fn valid_title_fade(&self, fade: TitleFade, window: &Window) -> bool {
        !self.forced && !self.reduced_motion && !self.layout_changed && self.gesture.is_none()
            && self.accepts_input(window) && self.valid_title_layout(fade.tab, fade.layout, window)
    }

    pub fn hits_tab(&self, position: Point<Pixels>) -> bool {
        self.measured.borrow().is_some_and(|layout| layout.hit(position).is_some())
    }

    fn rollback(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.cancel_gesture() || self.layout_changed {
            cx.notify();
            window.refresh();
        }
    }

    fn surface_state(&self, window: &Window) -> (bool, bool) {
        #[cfg(test)]
        if self.headless_presented { return (true, true); }
        (window.is_visible(), window.is_window_active())
    }

    fn available(&self, window: &Window) -> bool {
        let (visible, active) = self.surface_state(window);
        !self.panel_open && visible && active
    }

    fn accepts_input(&self, window: &Window) -> bool {
        self.available(window) && !self.input_blocked
    }

    fn navigation_blocked(&self, window: &mut Window, cx: &mut Context<Self>, admit: bool) -> bool {
        #[cfg(test)]
        if self.headless_presented { return self.input_blocked; }
        crate::glass_window::RootView::topbar_blocked(&cx.entity(), window, cx, admit)
    }

    pub(super) fn owns_navigation_focus(&self, window: &Window) -> bool {
        self.focus.iter().chain(&self.nav_focus).any(|focus| focus.is_focused(window))
    }

    pub(super) fn settings_button_focused(&self, window: &Window) -> bool {
        self.nav_focus[2].is_focused(window)
    }

    pub fn shortcut(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.accepts_input(window) || event.is_held || event.prefer_character_input { return false; }
        let mods = event.keystroke.modifiers;
        if mods.alt || mods.platform || mods.function { return false; }
        let key = event.keystroke.key.as_str();
        if key == "escape" && !mods.control && !mods.shift && self.gesture.is_some() {
            self.rollback(window, cx);
            return true;
        }
        // The committed strip order wins over any transient drag preview.
        let tab = model::shortcut(self.visible_tabs(), self.selected, key, mods.control, mods.shift);
        let Some(tab) = tab else { return false; };
        self.rollback(window, cx);
        self.request_navigation(OneironNav::Tab(tab), window, cx);
        true
    }

    pub(crate) fn select(&mut self, tab: TabId, window: &mut Window, cx: &mut Context<Self>) {
        self.rollback(window, cx);
        if self.selected != tab { self.publish_selection(tab, window, cx); }
    }

    // Follow the pane without routing through a tab click: the pressed control
    // keeps its focus, and a Bot conversation keeps its current route.
    pub(crate) fn activate_pane_at(&mut self, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tab) = self.dock.split_pane_at(position) {
            self.select(tab, window, cx);
        }
    }

    fn navigation_focus(&self, nav: OneironNav) -> &FocusHandle {
        match nav {
            OneironNav::Tab(tab) => &self.focus[index(PROFILE_TABS, tab)],
            OneironNav::Home => &self.nav_focus[0],
            OneironNav::Bot => &self.nav_focus[1],
            OneironNav::Settings => &self.nav_focus[2],
            OneironNav::Creation(page) => &self.nav_focus[3 + oneiron::creation_index(page)],
        }
    }

    /// Focus only after Root has accepted the destination. Fixed links keep the strip's offset.
    pub(super) fn focus_navigation(&self, nav: OneironNav, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(self.navigation_focus(nav), cx);
        self.reveal_navigation(nav);
    }

    fn strip_navigation(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let mods = event.keystroke.modifiers;
        if event.prefer_character_input || mods.modified() || mods.shift || mods.function { return; }
        let key = event.keystroke.key.as_str();
        // Arrows traverse actual buttons; only moves between workspace tabs
        // commit immediately. Route buttons activate on Enter/Space.
        let order: Vec<_> = [OneironNav::Home, OneironNav::Bot].into_iter().filter(|_| self.oneiron.enabled)
            .chain(self.scrolling_links(false)).chain([OneironNav::Settings]).collect();
        let Some(slot) = order.iter().position(|&nav| self.navigation_focus(nav).is_focused(window)) else { return; };
        let adjacent = match key {
            "left" => slot.checked_sub(1).map(|index| order[index]),
            "right" => order.get(slot + 1).copied(),
            _ => None,
        };
        let (nav, focus_only) = match (order[slot], adjacent) {
            (OneironNav::Tab(_), Some(nav @ OneironNav::Tab(_))) => (nav, false),
            (_, Some(nav)) => (nav, true),
            (OneironNav::Tab(tab), None) if self.dock.profile() => {
                let Some(tab) = profile_key(self.visible_tabs(), tab, key, false) else { return; };
                (OneironNav::Tab(tab), false)
            }
            _ => return,
        };
        window.prevent_default();
        cx.stop_propagation();
        if event.is_held { return; }
        let blocked = self.navigation_blocked(window, cx, true);
        self.set_input_guard(blocked, window, cx);
        if !self.accepts_input(window) { return; }
        if focus_only {
            self.rollback(window, cx);
            self.focus_navigation(nav, window, cx);
        } else {
            self.request_navigation(nav, window, cx);
        }
    }

    fn publish_selection(&mut self, tab: TabId, window: &mut Window, cx: &mut Context<Self>) {
        self.selected = tab;
        if self.dock.profile() || self.oneiron.enabled {
            self.reveal_navigation(OneironNav::Tab(tab));
            // On overflow, scroll and the selection marker appear together.
            self.layout_changed |= self.tab_scroll.max_offset().x > px(0.);
        }
        // Publish in this dispatch, including a dock commit of the already selected tab.
        (self.on_select)(tab, window, cx);
        cx.notify();
        window.refresh();
    }

    fn display_order<const N: usize>(&self, order: [TabId; N]) -> [TabId; N] {
        self.gesture.as_ref().map_or(order, |(g, _)| g.displayed(order))
    }

    fn pointer_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.button != MouseButton::Left { return; }
        let Some(layout) = *self.measured.borrow() else { return; };
        let Some(slot) = layout.hit(event.position) else { return; };
        // Root capture runs first. A blocked press must preserve editor focus,
        // except that an active focus trap still owns this packet.
        if gpui_base::active_focus_trap(window, cx).is_some() { return; }
        cx.stop_propagation();
        self.rollback(window, cx);
        if !self.accepts_input(window) || !layout.current(window) { return; }
        let order: &[TabId] = if self.dock.profile() { &self.profile_order } else { &self.order };
        let gesture = Gesture::new(order, slot, coords(event.position), self.started.elapsed());
        let tab = gesture.tab;
        self.gesture = Some((gesture, layout));
        window.focus(&self.focus[index(PROFILE_TABS, tab)], cx);
        self.dock.begin(tab);
        cx.notify();
        window.refresh();
        self.request_hold_frame(window, cx);
    }

    // One GPUI callback samples the live charge or the visual release tail.
    // Full brightness while held is steady and requests no further frames.
    fn request_hold_frame(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.hold_frame_pending { return; }
        self.hold_frame_pending = true;
        let view = cx.entity().downgrade();
        window.on_next_frame(move |window, cx| {
            let _ = view.update(cx, |this, cx| {
                this.hold_frame_pending = false;
                if let Some(fade) = this.title_fade {
                    if !this.valid_title_fade(fade, window) || fade.strength(this.started.elapsed()).is_none()
                        || this.navigation_blocked(window, cx, false) {
                        this.retire_hold();
                    } else {
                        this.request_hold_frame(window, cx);
                    }
                    cx.notify();
                    return;
                }
                let Some((gesture, _)) = &this.gesture else { return; };
                if gesture.dragging() || this.hold_ready { return; }
                if !this.valid_gesture(window) {
                    this.rollback(window, cx);
                    return;
                }
                if gesture.ready_age(this.started.elapsed()).is_none() {
                    if !this.reduced_motion && !this.forced { cx.notify(); }
                    this.request_hold_frame(window, cx);
                    return;
                }
                // Recheck admission before the final ready frame. Motion,
                // release and root updates still guard the live gesture.
                let blocked = this.navigation_blocked(window, cx, false);
                this.set_input_guard(blocked, window, cx);
                if blocked { return; }
                this.hold_ready = true;
                cx.notify();
            });
        });
    }

    fn valid_gesture(&self, window: &Window) -> bool {
        self.accepts_input(window) && self.gesture.as_ref().is_some_and(|(g, layout)| {
            self.valid_title_layout(g.tab, *layout, window)
        })
    }

    fn valid_title_layout(&self, tab: TabId, layout: Layout, window: &Window) -> bool {
        layout.current(window) && *self.measured.borrow() == Some(layout)
            && self.focus[index(PROFILE_TABS, tab)].is_focused(window)
    }

    fn pointer_move(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, layout)) = self.gesture.as_ref() else { return; };
        // Wayland implicit grabs may deliver motion outside the viewport before Leave.
        if !layout.in_window(event.position) || event.pressed_button != Some(MouseButton::Left)
            || !self.valid_gesture(window) {
            self.rollback(window, cx);
            return;
        }
        let Some((gesture, layout)) = &mut self.gesture else { return; };
        let target = layout.target(event.position);
        let now = self.started.elapsed();
        if !gesture.motion(now, coords(event.position), target) {
            // Only early slop reaches this branch after the live-scope checks.
            let (tab, layout) = (gesture.tab, *layout);
            let fade = self.snapshot_title_fade(tab, layout, now);
            self.rollback(window, cx);
            self.start_title_fade(fade, window, cx);
        } else if gesture.dragging() {
            let tab = gesture.tab;
            self.retire_hold();
            if target != Target::Content || !self.dock.hover(tab, event.position) {
                self.dock.clear_hover();
            }
            self.layout_changed = true;
            cx.notify();
            window.refresh(); // Also redraw the root-owned dock highlight and ghost.
        }
    }

    fn pointer_up(&mut self, event: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.button != MouseButton::Left || self.gesture.is_none() { return; }
        cx.stop_propagation();
        if !self.valid_gesture(window) {
            self.rollback(window, cx);
            return;
        }
        let Some((gesture, layout)) = self.gesture.take() else { return; };
        let now = self.started.elapsed();
        let fade = if !gesture.dragging() && layout.in_window(event.position) {
            self.snapshot_title_fade(gesture.tab, layout, now)
        } else { None };
        self.retire_hold();
        self.layout_changed |= gesture.dragging();
        let release = gesture.release(now, coords(event.position), layout.target(event.position));
        let docked = matches!(release, Release::Dock(tab) if self.dock.drop_at(tab, event.position));
        self.dock.cancel();
        match release {
            Release::Click(tab) => self.request_navigation(OneironNav::Tab(tab), window, cx),
            Release::Dock(tab) if docked => self.publish_selection(tab, window, cx),
            Release::Reorder { from, to } if from != to => {
                if self.dock.profile() {
                    // The existing persisted topbar schema is diagnostic-only.
                    self.profile_order = model::reorder(self.profile_order, from, to);
                } else {
                    self.order = model::reorder(self.order, from, to);
                    self.shared.borrow_mut().pending_committed_order = Some(CommittedOrder(self.committed_order()));
                }
            }
            _ => {}
        }
        // The press tail is visual only, independent of navigation admission.
        self.start_title_fade(fade, window, cx);
        cx.notify();
        window.refresh();
    }

    /// Root paints this last in window coordinates. No listeners, focus or occlusion.
    pub(crate) fn preview(&self, window: &Window) -> Option<gpui::Div> {
        if !self.valid_gesture(window) { return None; }
        let (gesture, _) = self.gesture.as_ref()?;
        let ([x, y], _) = gesture.drag_preview()?;
        let viewport = window.viewport_size();
        let width = px(78.).min(viewport.width);
        let height = px(36.).min(viewport.height);
        let left = if px(x + 12.) + width <= viewport.width { px(x + 12.) } else { px(x - 12.) - width };
        let top = if px(y + 14.) + height <= viewport.height { px(y + 14.) } else { px(y - 14.) - height };
        Some(div().absolute().left(left.clamp(px(0.), viewport.width - width))
            .top(top.clamp(px(0.), viewport.height - height)).w(width).h(height)
            .flex().items_center().justify_center().overflow_hidden().whitespace_nowrap()
            .bg(rgb(0x000000)).when(self.forced, |d| d.border_1().border_color(self.drag_ink()))
            .text_color(self.drag_ink()).text_size(px(22.)).child(gesture.tab.title()))
    }

    fn drag_ink(&self) -> gpui::Rgba { rgb(if self.forced { 0xffffff } else { 0xa8a8a8 }) }

    pub(super) fn set_ui_lights_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.ui_lights != enabled {
            self.ui_lights = enabled;
            cx.notify();
        }
    }

    /// The host calls this before consulting `shared.animating`.
    pub fn advance(&mut self, window: &Window, reduced_motion: bool, panel_open: bool, settings: bool, cx: &mut Context<Self>) {
        let (visible, active) = self.surface_state(window);
        let scope_lost = match self.title_fade {
            Some(fade) => reduced_motion || !self.valid_title_fade(fade, window),
            None => !self.valid_gesture(window),
        };
        let page_changed = self.settings != settings;
        let cancelled = (panel_open || page_changed || scope_lost) && self.cancel_gesture();
        if panel_open || (page_changed && !self.oneiron.enabled) || !visible || !active || reduced_motion != self.reduced_motion {
            self.tab_hover = Default::default();
            self.tab_hover_displayed = Default::default();
        }
        if !visible || !active || panel_open || self.forced || !self.oneiron.enabled || !self.ui_lights {
            self.oneiron.retire_indicator();
        }
        let hold_style_changed = !self.forced && self.reduced_motion != reduced_motion
            && self.gesture.as_ref().is_some_and(|(g, _)| !g.dragging());
        self.reduced_motion = reduced_motion;
        if hold_style_changed { cx.notify(); }
        let changed = std::mem::take(&mut self.layout_changed);
        let media_lamp_off = !self.oneiron.enabled && !self.ui_lights;
        let snap = reduced_motion || self.forced || settings || changed || media_lamp_off
            || self.gesture.as_ref().is_some_and(|(g, _)| g.dragging());
        let moving = !snap && visible && active && !panel_open;
        let target = self.selected_slot();
        let elapsed = self.started.elapsed();
        let running = moving && (self.target != target || self.shared.borrow().animating);
        let now = self.clock.advance(elapsed, running);
        if snap {
            self.transition = ScalarTransition::new(target as f32);
            self.target = target;
        } else if self.target != target {
            // Use the last displayed position, including multiple clicks between frames.
            self.transition = ScalarTransition::new(self.position);
            self.transition.retarget(now, target as f32, 0.24);
            self.target = target;
        }
        let position = self.transition.sample(now);
        let mut shared = self.shared.borrow_mut();
        shared.animating = moving && self.transition.active(now);
        if !shared.animating { self.clock.advance(elapsed, false); }
        if !visible || self.forced || settings || media_lamp_off { shared.lights.clear(); }
        if reduced_motion || self.forced { shared.held_title = None; }
        if !visible { shared.glass = None; }
        drop(shared);
        if cancelled || changed || self.position != position || self.panel_open != panel_open || self.settings != settings {
            self.position = position;
            self.panel_open = panel_open;
            self.settings = settings;
            cx.notify();
        }
    }
}

impl Render for TopbarView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.shared.clone();
        let viewport_size = window.viewport_size();
        let scale = window.scale_factor();
        let viewport = [f32::from(viewport_size.width), f32::from(viewport_size.height)];
        let visible = self.surface_state(window).0;
        let forced = self.forced;
        let oneiron = self.oneiron.enabled;
        let media_lamp = self.ui_lights && !forced && !oneiron;
        let media_text_selection = !self.ui_lights && !forced && !oneiron;
        let measured = self.measured.clone();
        let indicator_owner = cx.entity();
        let on_move = cx.listener(|this, event: &MouseMoveEvent, window, cx| {
            if this.gesture.is_none() {
                // A slop tail can outlive the press while Wayland still delivers grab motion.
                if this.title_fade.is_some_and(|fade| !fade.layout.in_window(event.position)) {
                    this.rollback(window, cx);
                }
                return;
            }
            let blocked = this.navigation_blocked(window, cx, false);
            this.set_input_guard(blocked, window, cx);
            if !blocked { this.pointer_move(event, window, cx); }
        });
        let on_up = cx.listener(|this, event: &MouseUpEvent, window, cx| {
            if this.gesture.is_none() {
                if event.button == MouseButton::Left
                    && this.title_fade.is_some_and(|fade| !fade.layout.in_window(event.position)) {
                    this.rollback(window, cx);
                }
                return;
            }
            if event.button != MouseButton::Left {
                this.rollback(window, cx);
                return;
            }
            let blocked = this.navigation_blocked(window, cx, false);
            this.set_input_guard(blocked, window, cx);
            if !blocked { this.pointer_up(event, window, cx); }
        });
        let on_exit = cx.listener(|this, _: &MouseExitEvent, window, cx| this.rollback(window, cx));
        let on_scroll = cx.listener(|this, _: &ScrollEvent, window, cx| this.rollback(window, cx));
        let geometry = canvas(move |bounds, window, cx| {
            *measured.borrow_mut() = None;
            let x = f32::from(bounds.origin.x); let y = f32::from(bounds.origin.y);
            let w = f32::from(bounds.size.width); let h = f32::from(bounds.size.height);
            let mut state = state.borrow_mut();
            state.lights.clear();
            state.held_title = None;
            let glass = if visible { glass_layout([x, y], [w, h], viewport) } else { None };
            // Layout reprojection is immediate. Keep the 240 ms slide for tab
            // changes, while a configure adopts the new measured destination.
            if indicator_layout_changed(state.glass, glass) {
                indicator_owner.update(cx, |this, _| this.oneiron.retire_indicator());
            }
            state.glass = glass;
            state.glass_clip = state.glass.and_then(|_| {
                let clip = bounds.intersect(&window.content_mask().bounds);
                (!clip.is_empty()).then_some(clip)
            });
        }, move |_, _, window, _| {
            // Capture across the window; the final release is evaluated at its own position.
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture { on_move(event, window, cx); }
            });
            window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture { on_up(event, window, cx); }
            });
            window.on_mouse_event(move |event: &MouseExitEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture { on_exit(event, window, cx); }
            });
            window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture { on_scroll(event, window, cx); }
            });
        }).absolute().inset_0().size_full();

        let fg = rgb(if forced { 0xffffff } else if oneiron { 0xe4e0d9 } else { 0xe8f4f5 });
        let now = self.started.elapsed().as_secs_f64();
        let compact = viewport_size.width < px(1000.);
        let narrow = viewport_size.width < px(700.);
        let left_reserve = px(if narrow { 112. } else if compact { 128. } else { 180. });
        let right_reserve = px(if narrow { 86. } else if compact { 128. } else { 180. });
        let mut content = div().absolute().left(px(10.)).right(px(10.)).top(px(0.)).bottom(px(0.))
            .flex().items_center()
            .when(oneiron, |d| d.left(left_reserve).right(right_reserve).justify_center())
            .on_key_down(cx.listener(Self::strip_navigation));
        let mut memory_branch = None;
        let settings = self.settings;
        if visible {
            content = content.capture_any_mouse_down(cx.listener(Self::pointer_down));
        }
        // Settings projects into the body; the strip keeps the same layout and focus identities.
        let tabs = {
            let profile = self.dock.profile();
            let enabled = self.accepts_input(window);
            let hover_feedback = (profile || oneiron || media_text_selection) && enabled;
            let animate_hover = hover_feedback && !forced && !self.reduced_motion;
            self.tab_hover_displayed = self.tab_hover.each_mut().map(|fade| {
                if animate_hover {
                    if fade.active(now) { window.request_animation_frame(); }
                    fade.sample(now)
                } else { 0. }
            });
            let profile_order;
            let diagnostic_order;
            let order: &[TabId] = if profile {
                profile_order = self.display_order(self.profile_order);
                &profile_order
            } else {
                diagnostic_order = self.display_order(self.order);
                &diagnostic_order
            };
            let memory_open = self.oneiron.memory_open;
            let immediate = forced || self.reduced_motion || !visible;
            let memory = if !oneiron { 1. } else {
                oneiron::branch_amount(&mut self.oneiron.memory_slide, memory_open, now, immediate, window)
            };
            self.oneiron.memory_shown = memory;
            if oneiron && !memory_open {
                let i = index(PROFILE_TABS, TabId::Memory);
                self.tab_hover[i] = ScalarTransition::default();
                self.tab_hover_displayed[i] = 0.;
            }
            let pitch = if compact { 82. } else { 100. };
            let (creation_width, mut creation_links) = self.creation_links(pitch, immediate, now, window, cx);
            let strip_width = (order.len() - 1) as f32 * pitch + oneiron::child_width(compact, memory) + creation_width;
            let mut tabs = div().id("workspace-tabs").flex().flex_1().min_w_0().h_full()
                .when(oneiron, |row| row.max_w(px(strip_width)))
                .when(profile || oneiron, |row| row.role(Role::TabList).aria_label("工作区页签")
                    .overflow_x_scroll().track_scroll(&self.tab_scroll));
            let gesture = self.gesture.as_ref().filter(|_| self.valid_gesture(window)).map(|(g, _)| g);
            let dragging = gesture.filter(|g| g.dragging()).map(|g| g.tab);
            let destination = gesture.and_then(|g| g.drag_preview()).and_then(|(_, target)| match target {
                Target::Slot(slot) => Some(slot),
                _ => None,
            });
            let ready = gesture.filter(|g| self.hold_ready && !g.dragging()).map(|g| g.tab);
            let static_feedback = self.reduced_motion || forced;
            let progress = if static_feedback { None } else {
                let now = self.started.elapsed();
                model::title_progress(gesture, now)
                    .zip(self.gesture.as_ref().map(|(_, layout)| *layout))
                    .or_else(|| {
                        let fade = self.title_fade.filter(|fade| self.valid_title_fade(*fade, window))?;
                        Some(((fade.tab, fade.strength(now)?), fade.layout))
                    })
            };
            let guide_ink = self.drag_ink();
            let title_ink = if forced { fg } else if oneiron { rgb(0xaaa59e) } else { rgb(0xb1c3c8) };
            let selected_index = order.iter().position(|&tab| tab == self.selected).expect("visible tab identity");
            let position = if dragging.is_some() || self.layout_changed { selected_index as f32 } else { self.position };
            let count = order.len();
            let slots = Rc::new(RefCell::new([Bounds::default(); PROFILE_TABS.len()]));
            let mut visual: Vec<_> = order.iter().copied().enumerate().collect();
            if oneiron {
                visual.retain(|&(_, id)| id != TabId::Memory || memory > 0.);
                visual.sort_by_key(|&(_, id)| id != TabId::Memory);
            }
            let last = visual.last().map(|&(i, _)| i);
            for (i, id) in visual {
                let child = oneiron && id == TabId::Memory;
                if !child && !creation_links.is_empty() {
                    tabs = tabs.children(creation_links.drain(..));
                }
                let enabled = enabled && (!child || memory_open);
                let hover_feedback = hover_feedback && enabled;
                let state = self.shared.clone();
                let measured = self.measured.clone();
                let slots = slots.clone();
                let current = id == self.selected;
                let selected = self.selected_navigation() == OneironNav::Tab(id);
                let identity = index(PROFILE_TABS, id);
                let inset = if child { oneiron::MEMORY_INSET } else { 16. };
                let (selection, selected_bar) = oneiron.then(|| self.oneiron_indicator(4 + identity, selected, inset, now, window))
                    .map_or((0., None), |(selection, bar)| (selection, Some(bar)));
                let label = id.title();
                let title = div().child(label)
                    .when(static_feedback && ready == Some(id), |d| d.font_weight(gpui::FontWeight::BOLD))
                    .when_some(progress.filter(|((tab, _), _)| *tab == id), |d, ((_, strength), title_layout)| {
                        let state = state.clone();
                        let measured = measured.clone();
                        d.relative().child(canvas(move |bounds, window, _| {
                            HeldTitle::measured(bounds, window.content_mask().bounds, title_layout.slots[i], strength)
                        }, move |_, title, _, _| {
                            // All slots have prepainted by now. Reject reflow in this
                            // frame even if render still saw the previous layout.
                            if *measured.borrow() == Some(title_layout) {
                                state.borrow_mut().held_title = title;
                            }
                        }).absolute().inset_0().size_full())
                    });
                let lamp_slot = canvas(move |bounds, window, _| {
                    let mut slots = slots.borrow_mut();
                    slots[i] = if child && !memory_open { Bounds::default() } else { bounds };
                    let mut state = state.borrow_mut();
                    let glass = state.glass?;
                    let slot = |bounds: Bounds<Pixels>| Slot::measure(bounds.origin.x.into(),
                        bounds.origin.y.into(), bounds.size.width.into());
                    // Both hit testing and the lamp consume this frame's actual layout.
                    let mask = window.content_mask().bounds;
                    let clip_x = (profile || oneiron).then(|| [mask.left().into(), mask.right().into()]);
                    if last == Some(i) {
                        let bar = Bounds { origin: point(px(glass.x), px(glass.y)), size: gpui::size(px(glass.width), px(glass.height)) };
                        *measured.borrow_mut() = Some(Layout {
                            slots: *slots, clip: (profile || oneiron).then_some(mask), bar, viewport: viewport_size, scale,
                        });
                        if !settings && media_lamp {
                            state.lights.extend(project(&slots.map(slot)[..count], position).lamp(glass, clip_x));
                        }
                    }
                    if forced && selected && !oneiron { slot(bounds).lamp(glass, clip_x) } else { None }
                }, |_, light, window, _| {
                    if let Some(path) = light.and_then(high_contrast_tab) { window.paint_path(path, rgb(0xffffff)); }
                }).absolute().inset_0().size_full();
                let mut highlight = fg;
                highlight.a = self.tab_hover_displayed[identity];
                let base_ink = if hover_feedback { title_ink.blend(highlight) } else { title_ink };
                // Leave room for the existing hover gradient on the selected media tab.
                let text_ink = if media_text_selection && selected {
                    oneiron::selected_title_ink(base_ink, 0.8)
                } else if oneiron && !forced {
                    oneiron::selected_title_ink(base_ink, selection)
                } else { base_ink };
                let title = if child {
                    let (title, branch) = oneiron::memory_title(title, if compact { 22. } else { 24. }, text_ink.opacity(memory));
                    memory_branch = Some(branch);
                    title
                } else { title };
                tabs = tabs.child(Button::new((gpui::ElementId::from("topbar-tab"), id.key())).relative().flex_1()
                    .min_w(px(if oneiron && compact { 68. } else if profile || oneiron { 76. } else { 0. }))
                    .max_w(px(if oneiron { 104. } else { 88. })).h_full()
                    .track_focus(&self.focus[identity])
                    .flex().items_center().justify_center().whitespace_nowrap()
                    .border_0().text_size(px(if !oneiron { 22. } else if compact { 20. } else { 24. }))
                    .when(oneiron, |b| b.bg(gpui::transparent_black()).px(px(6.)))
                    .when(child, |b| oneiron::child_button(b, compact, memory))
                    .text_color(text_ink)
                    .disabled(!enabled)
                    // Keep the workspace group reachable from Home/Bot even
                    // when the active-route underline belongs to a nav button.
                    .when(profile, |b| b.role(Role::Tab).aria_selected(selected).tab_stop(enabled && current).px(px(0.)))
                    .when(hover_feedback, |b| b.cursor_pointer()
                        .when(static_feedback, |b| b.hover(|s| s.font_weight(gpui::FontWeight::SEMIBOLD)))
                        .when(!static_feedback, |b| b.on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                            let now = this.started.elapsed().as_secs_f64();
                            this.tab_hover[identity] = ScalarTransition::new(this.tab_hover_displayed[identity]);
                            this.tab_hover[identity].retarget(now, if *hovered { 1. } else { 0. }, if *hovered { 0.160 } else { 0.220 });
                            cx.notify();
                        }))))
                    .children(selected_bar)
                    .when(dragging == Some(id), |b| b.cursor_grabbing())
                    // Selection uses color; font weight distinguishes keyboard focus.
                    .focus_visible(|s| s.font_weight(gpui::FontWeight::SEMIBOLD))
                    .accessibility_label(if child { "智能体，记忆" } else { label })
                    .when(visible, |b| b.child(lamp_slot))
                    .when(destination == Some(i), |b| b.child(div().absolute().top(px(13.)).left(px(4.)).right(px(4.))
                        .h(px(4.)).bg(guide_ink)))
                    .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                        if !crate::controls::primary_activation(event) || matches!(event, ClickEvent::Mouse(_)) {
                            return; // Pointer activation belongs to the shared press/release gesture.
                        }
                        cx.stop_propagation();
                        let blocked = this.navigation_blocked(window, cx, true);
                        this.set_input_guard(blocked, window, cx);
                        if this.accepts_input(window) { this.request_navigation(OneironNav::Tab(id), window, cx); }
                    }))
                    .child(title));
            }
            tabs
        };
        if oneiron { content = content.child(self.oneiron_links(false, memory_branch, now, window, cx)); }
        content = content.child(tabs).child(self.oneiron_links(true, None, now, window, cx));
        // Oneiron chrome stays outside the centered navigation and measured tab slots.
        let chrome = self.window_buttons(window, cx);
        let chrome = if oneiron {
            Some(div().absolute().right(px(14.)).top(px(0.)).h_full().flex().items_center().children(chrome))
        } else {
            content = content.children(chrome);
            None
        };
        let wordmark = oneiron.then(|| self.oneiron_wordmark(window));
        // Measure the outer layout before the content (and any contrast outline) prepaints.
        div().id("topbar-chrome").relative().w_full().h(px(TOPBAR_HEIGHT)).flex_shrink_0()
            // The chrome, including empty space, is the hit target above the
            // scroller. Offer wheel events to the tab scroller first, then
            // consume the rest before the overlaid body can see them.
            .when(oneiron, |d| d.occlude().on_scroll(|_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            }))
            .child(geometry)
            .child(div().relative().w_full().h_full()
                .when(forced, |d| d.border_1().border_color(rgb(0xffffff)))
                .child(content)
                .children(wordmark)
                .children(chrome))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indicator_reflow_retires_old_absolute_projection_only_when_geometry_changes() {
        let surface = glass_layout([120., 0.], [900., 91.], [1280., 720.]);
        assert!(!indicator_layout_changed(surface, surface));
        for next in [
            glass_layout([120., 0.], [1000., 91.], [1380., 720.]),
            glass_layout([120., 0.], [900., 91.], [1280., 900.]),
            glass_layout([200., 0.], [820., 91.], [1280., 720.]),
            None,
        ] {
            assert!(indicator_layout_changed(surface, next));
        }
    }

    #[test]
    fn profile_keyboard_reaches_all_peer_tabs() {
        assert_eq!(&PROFILE_TABS[..2], &[TabId::Chat, TabId::Tasks]);
        let order = model::reorder(PROFILE_TABS, PROFILE_TABS.len() - 1, 0);
        for (key, tab) in ["1", "2", "3", "4", "5", "6", "7"].into_iter().zip(order) {
            assert_eq!(profile_key(order, TabId::Chat, key, true), Some(tab));
        }
        for (i, tab) in order.into_iter().enumerate() {
            assert_eq!(profile_step(order, tab, false), order[(i + 1) % order.len()]);
            assert_eq!(profile_step(order, tab, true), order[(i + order.len() - 1) % order.len()]);
        }
        assert_eq!(profile_key(order, TabId::Chat, "8", true), None);
        assert_eq!(profile_key(order, TabId::Chat, "left", false), Some(TabId::GitTree));
        assert_eq!(profile_key(order, TabId::GitTree, "right", false), Some(TabId::Chat));
        assert_eq!(profile_key(order, TabId::Review, "home", false), Some(TabId::GitTree));
        assert_eq!(profile_key(order, TabId::Terminal, "end", false), Some(TabId::Terminal));
    }

    #[test]
    fn sixth_tab_can_preview_reorder_then_drop_at_a_real_pane_edge() {
        let dock = DockHandle::default();
        dock.use_profile();
        dock.measure(Bounds { origin: point(px(416.), px(91.)), size: gpui::size(px(1000.), px(800.)) });
        dock.enabled(true);
        let tab = PROFILE_TABS[5];
        let start = [870., 40.];
        let left_slot = [456., 40.];
        let edge = point(px(1330.), px(491.));
        let click = Duration::from_millis(100);
        let hold = Duration::from_millis(400);
        let press = || Gesture::new(&PROFILE_TABS, 5, start, Duration::ZERO);
        assert_eq!(press().release(click, start, Target::Slot(5)), Release::Click(tab));
        assert_eq!(press().release(hold, coords(edge), Target::Content), Release::Cancel);

        dock.begin(tab);
        let mut drag = press();
        assert!(drag.motion(hold, left_slot, Target::Slot(0)));
        assert_eq!(drag.displayed(PROFILE_TABS), model::reorder(PROFILE_TABS, 5, 0));
        assert!(drag.motion(hold, coords(edge), Target::Content));
        assert_eq!(drag.displayed(PROFILE_TABS), PROFILE_TABS);
        assert!(dock.hover(tab, edge));
        assert!(dock.take_commit().is_none());
        dock.cancel();
        assert!(dock.hint().is_none());
        assert!(!dock.drop_at(tab, edge));

        dock.begin(tab);
        let mut drag = press();
        assert!(drag.motion(hold, coords(edge), Target::Content));
        assert_eq!(drag.release(hold, coords(edge), Target::Content), Release::Dock(tab));
        assert!(dock.drop_at(tab, edge));
        assert!(dock.pane_visible(tab));
        assert_eq!(dock.take_commit().unwrap().dividers().len(), 1);
    }

    #[test]
    fn window_shortcuts_match_only_their_exact_chords() {
        let control = |key| WindowControl::for_key(&gpui::Keystroke::parse(key).unwrap());
        assert_eq!(control("ctrl-shift-f9"), Some(WindowControl::Minimize));
        assert_eq!(control("ctrl-shift-f10"), Some(WindowControl::ToggleMaximize));
        for key in ["f9", "ctrl-f10", "alt-shift-f9", "ctrl-alt-shift-f10", "f12"] {
            assert_eq!(control(key), None);
        }
    }

    #[test]
    fn commits_page_ownership_before_another_layout_or_release() {
        gpui_platform::headless().run(|cx| {
            gpui_base::init(cx);
            let commits = Rc::new(RefCell::new(Vec::new()));
            let log = commits.clone();
            let window = cx.open_window(gpui::WindowOptions::default(), |window, cx| {
                cx.new(|cx| TopbarView::new(window, cx, TopbarState::default(), false, DockHandle::default(),
                    Box::new(move |tab, _, _| log.borrow_mut().push(tab)),
                    Box::new(|_, _, _| panic!("tab selection requested window close"))))
            }).unwrap();
            gpui::AnyWindowHandle::from(window).update(cx, |root, window, cx| {
                let tabs = root.downcast::<TopbarView>().ok().unwrap();
                tabs.update(cx, |tabs, cx| {
                    for (i, tab) in [TabId::Memory, TabId::Status, TabId::Chat].into_iter().enumerate() {
                        tabs.select(tab, window, cx);
                        tabs.select(tab, window, cx);
                        assert_eq!(commits.borrow().len(), i + 1);
                        assert_eq!(commits.borrow().last(), Some(&tab));
                    }
                    // A successful dock can change layout while the same page stays selected.
                    tabs.publish_selection(TabId::Chat, window, cx);
                    assert_eq!(tabs.selected_tab(), TabId::Chat);
                    assert_eq!(commits.borrow().len(), 4);
                    assert!(tabs.shared.borrow().pending_committed_order.is_none());
                });
            }).unwrap();
            cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
        });
    }

    #[test]
    fn window_close_uses_its_own_callback_and_rejects_secondary_releases() {
        gpui_platform::headless().run(|cx| {
            gpui_base::init(cx);
            let calls = Rc::new(RefCell::new(Vec::new()));
            let log = calls.clone();
            let window = cx.open_window(gpui::WindowOptions::default(), |window, cx| {
                cx.new(|cx| TopbarView::new(window, cx, TopbarState::default(), false, DockHandle::default(),
                    Box::new(|_, _, _| panic!("window close requested tab selection")),
                    Box::new(move |owner, _, _| log.borrow_mut().push(owner.entity_id()))))
            }).unwrap();
            gpui::AnyWindowHandle::from(window).update(cx, |root, window, cx| {
                let tabs = root.downcast::<TopbarView>().ok().unwrap();
                let click = |down, up| ClickEvent::Mouse(gpui::MouseClickEvent {
                    down: MouseDownEvent { button: down, ..Default::default() },
                    up: MouseUpEvent { button: up, ..Default::default() },
                });
                tabs.update(cx, |tabs, cx| {
                    tabs.activate_close(&click(MouseButton::Right, MouseButton::Right), window, cx);
                    tabs.activate_close(&click(MouseButton::Left, MouseButton::Right), window, cx);
                    assert!(calls.borrow().is_empty());
                    tabs.activate_close(&click(MouseButton::Left, MouseButton::Left), window, cx);
                    assert_eq!(&*calls.borrow(), &[cx.entity_id()]);
                });
            }).unwrap();
            cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
        });
    }

    #[test]
    fn trapezoid_projects_through_resized_measured_slots() {
        let glass = |w| glass_layout([117.0, 0.0], [w, TOPBAR_HEIGHT], [800.0, 600.0]).unwrap();
        let wide = [127.0, 215.0, 303.0].map(|x| Slot::measure(x, 0.0, 88.0));
        let narrow = [127.0, 151.0, 175.0].map(|x| Slot::measure(x, 0.0, 24.0));
        let first = project(&wide, 0.0).lamp(glass(284.0), None).unwrap();
        assert_eq!(first.trapezoid_corners().unwrap(), [[147.0,85.5], [195.0,85.5], [211.0,91.0], [131.0,91.0]]);
        assert_eq!(project(&wide, 1.5).lamp(glass(284.0), None).unwrap().center, [303.0, 88.25]);
        assert_eq!(project(&narrow, 1.5).lamp(glass(92.0), None).unwrap().center, [175.0, 88.5]);
        assert_eq!(project(&narrow, 2.0).lamp(glass(92.0), None).unwrap().center, [187.0, 88.5]);
        let tab = project(&narrow, 0.0).lamp(glass(92.0), None).unwrap();
        assert_eq!(tab.trapezoid_corners().unwrap()[2..], [[149.0,91.0], [129.0,91.0]]);
        let clipped = Slot::measure(77.0, 0.0, 88.0).lamp(glass(92.0), None).unwrap();
        assert_eq!(clipped.trapezoid_corners().unwrap(), [[118.6,89.0], [123.4,89.0], [125.0,91.0], [117.0,91.0]]);
        // A 1px forced-colors border leaves the same seating and polygon height.
        let bordered = Slot::measure(127.0, 1.0, 88.0).lamp(glass(284.0), None).unwrap();
        assert_eq!(bordered.trapezoid_corners(), first.trapezoid_corners());
        for light in [bordered, tab, clipped] {
            let silhouette = high_contrast_tab(light).unwrap().bounds;
            let [top_left, _, foot, foot_left] = light.trapezoid_corners().unwrap();
            assert!((silhouette.origin.y.as_f32() - top_left[1]).abs() < 0.01);
            assert!((silhouette.bottom().as_f32() - foot[1]).abs() < 0.01);
            assert!(silhouette.origin.x.as_f32() > foot_left[0] && silhouette.right().as_f32() < foot[0]);
        }
        assert!(Slot::measure(0.0, 0.0, 88.0).lamp(glass(92.0), None).is_none());
        assert!(Slot::measure(127.0, 0.0, 88.0).lamp(glass(284.0), Some([180., 284.])).is_none());
    }

    #[test]
    fn trapezoid_refits_height_in_short_clipped_and_inset_slots() {
        let slot = Slot::measure(127.0, 21.0, 88.0);
        let short = glass_layout([117.0, 20.0], [108.0, 13.0], [800.0, 600.0]).unwrap();
        let corners = |glass| slot.lamp(glass, None).unwrap().trapezoid_corners().unwrap();
        assert_eq!(corners(short), [[147.0,27.5], [195.0,27.5], [211.0,33.0], [131.0,33.0]]);
        assert_eq!(corners(GlassSurface { viewport_height: 26.25, ..short }),
            [[147.0,21.0], [195.0,21.0], [211.0,26.25], [131.0,26.25]]);
        assert_eq!(corners(GlassSurface { viewport_height: 22.0, ..short })[2][1], 22.0);
        assert!(slot.lamp(GlassSurface { viewport_height: 21.0, ..short }, None).is_none());
    }

    #[test]
    fn hit_testing_uses_current_measured_slots_and_viewport() {
        let slot = |x, width| Bounds { origin: point(px(x), px(8.)), size: gpui::size(px(width), px(16.)) };
        let layout = Layout {
            slots: [slot(12., 9.), slot(21., 0.), slot(25., 10.), slot(0., 0.), slot(0., 0.), slot(0., 0.), slot(0., 0.)],
            clip: None,
            bar: slot(10., 25.),
            viewport: gpui::size(px(30.), px(28.)),
            scale: 1.,
        };
        let hit = |x, y| layout.hit(point(px(x), px(y)));
        assert_eq!(hit(20., 12.), Some(0));
        assert_eq!(hit(21., 12.), None); // Zero-width slot and gap.
        assert_eq!(hit(25., 12.), Some(2));
        assert_eq!(hit(30., 12.), None); // Viewport clips the last slot.
        assert_eq!(hit(20., 24.), None);
        let target = |x, y| layout.target(point(px(x), px(y)));
        assert_eq!(target(20., 12.), Target::Slot(0));
        assert_eq!(target(21., 12.), Target::Neither);
        assert_eq!(target(20., 24.), Target::Content);
        assert_eq!(target(5., 24.), Target::Neither);
        assert_eq!(target(20., 28.), Target::Neither);
        let clipped = Layout { clip: Some(slot(15., 12.)), ..layout };
        assert_eq!(clipped.hit(point(px(14.), px(12.))), None);
        assert_eq!(clipped.hit(point(px(15.), px(12.))), Some(0));
        assert_eq!(clipped.hit(point(px(26.), px(12.))), Some(2));
        assert_eq!(clipped.hit(point(px(27.), px(12.))), None);
        assert_eq!(clipped.target(point(px(27.), px(24.))), Target::Content);
    }

    #[test]
    fn held_title_scope_is_padded_and_clipped_to_mask_and_slot() {
        let rect = |x, y, w, h| Bounds { origin: point(px(x), px(y)), size: gpui::size(px(w), px(h)) };
        let title = rect(19., 30., 34., 22.);
        let mask = rect(20., 0., 100., 91.);
        let slot = rect(16., 0., 38., 91.);
        assert_eq!(HeldTitle::measured(title, mask, slot, 0.7), Some(HeldTitle {
            bounds: [20., 28., 54., 54.], strength: 0.7,
        }));
        assert!(HeldTitle::measured(rect(54., 30., 34., 22.), mask, slot, 0.7).is_none());
    }

    #[test]
    fn split_and_close_keep_the_full_tab_strip_and_shortcuts() {
        gpui_platform::headless().run(|cx| {
            gpui_base::init(cx);
            let dock = DockHandle::default();
            dock.use_profile();
            dock.measure(Bounds::new(point(px(0.), px(91.)), gpui::size(px(1200.), px(800.))));
            dock.enabled(true);
            let selection = dock.clone();
            let win = cx.open_window(gpui::WindowOptions {
                window_bounds: Some(gpui::WindowBounds::Windowed(Bounds::new(
                    point(px(0.), px(0.)), gpui::size(px(1500.), px(900.))))),
                ..Default::default()
            }, |window, cx| cx.new(|cx| {
                let mut view = TopbarView::new(window, cx, TopbarState::default(), false, dock.clone(),
                    Box::new(move |tab, _, _| selection.select(tab)), Box::new(|_, _, _| unreachable!()));
                view.headless_presented = true;
                view.set_oneiron(true, false, false, cx);
                view
            })).unwrap();
            gpui::AnyWindowHandle::from(win).update(cx, |root, window, cx| {
                let tabs = root.downcast::<TopbarView>().ok().unwrap();
                let layout = |window: &mut Window, cx: &mut gpui::App| {
                    window.refresh(); window.draw(cx).clear(cx);
                    tabs.read(cx).measured.borrow().unwrap()
                };
                let id = PROFILE_TABS[6];
                dock.begin(id);
                assert!(dock.drop_at(id, point(px(1170.), px(450.))));
                tabs.update(cx, |v, cx| {
                    v.publish_selection(id, window, cx);
                    v.advance(window, true, false, false, cx);
                });
                let split = layout(window, cx);
                for (i, slot) in split.slots.iter().enumerate() {
                    if PROFILE_TABS[i] == TabId::Memory { assert!(slot.is_empty()); continue; }
                    assert_eq!(split.hit(slot.center()), Some(i));
                }
                assert_eq!(model::shortcut(tabs.read(cx).tab_order(), id, "1", true, false), Some(TabId::Chat));
                let before = dock.projection().panels();
                let focus = cx.focus_handle();
                window.focus(&focus, cx);
                for (x, slot) in [(100., 0), (1100., 6), (600., 6), (100., 0)] {
                    tabs.update(cx, |v, cx| v.activate_pane_at(point(px(x), px(450.)), window, cx));
                    assert_eq!(layout(window, cx).slots, split.slots);
                    assert_eq!(tabs.read(cx).selected_tab(), PROFILE_TABS[slot]);
                    assert_eq!(dock.projection().panels(), before);
                    assert!(focus.is_focused(window));
                    let state = tabs.read(cx).shared.borrow();
                    assert_eq!(state.lights.len(), 1);
                    // 16 px inset plus the radius of the 3 px round cap.
                    assert!((state.lights[0].center[0] - split.slots[slot].left().as_f32() - 17.5).abs() < 0.1);
                }
                assert_eq!(dock.close_pane(id), Some(TabId::Chat));
                assert_eq!(layout(window, cx).slots, split.slots);

                tabs.update(cx, |v, cx| {
                    v.oneiron.memory_open = true;
                    v.select(TabId::Memory, window, cx);
                });
                let expanded = layout(window, cx);
                let child = expanded.slots[index(PROFILE_TABS, TabId::Memory)];
                assert_eq!(child.size, gpui::size(px(60.), px(TOPBAR_HEIGHT)));
                let light = tabs.read(cx).shared.borrow().lights[0];
                let pion_raytrace_lab::ui_material::UiLightShape::UpwardSegment { end, .. } = light.shape else { panic!() };
                assert!((light.center[0] - child.left().as_f32() - 13.5).abs() < 0.1);
                assert!((end[0] - child.right().as_f32() + 13.5).abs() < 0.1);
            }).unwrap();
            cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
        });
    }

    #[test]
    fn unified_bar_keeps_identity_and_layout_through_settings() {
        gpui_platform::headless().run(|cx| {
            gpui_base::init(cx);
            let shared = TopbarState::default();
            let win = cx.open_window(gpui::WindowOptions {
                window_bounds: Some(gpui::WindowBounds::Windowed(Bounds::new(
                    point(px(0.), px(0.)), gpui::size(px(680.), px(480.)),
                ))),
                ..Default::default()
            }, |window, cx| {
                let dock = DockHandle::default();
                dock.use_profile();
                cx.new(|cx| {
                    let mut view = TopbarView::new(window, cx, shared.clone(), false, dock,
                        Box::new(|_, _, _| panic!("changed tab while switching routes")),
                        Box::new(|_, _, _| panic!("requested window close")));
                    // The headless platform stays hidden; simulate a presented
                    // input surface through the same production render path.
                    view.headless_presented = true;
                    view.set_oneiron(true, true, false, cx);
                    view.set_oneiron_navigation(Rc::new(|_, _, _, _| panic!("layout activated a route")), cx);
                    view.profile_order.swap(4, 5);
                    view
                })
            }).unwrap();
            gpui::AnyWindowHandle::from(win).update(cx, |root, window, cx| {
                let tabs = root.downcast::<TopbarView>().ok().unwrap();
                let draw = |window: &mut Window, cx: &mut gpui::App| { window.refresh(); window.draw(cx).clear(cx); };
                let layout = |cx: &gpui::App| tabs.read(cx).measured.borrow().expect("all tab slots measured");
                let order = tabs.read(cx).profile_order;
                let settings_focus = tabs.read(cx).nav_focus[2].clone();
                window.focus(&settings_focus, cx);
                draw(window, cx);
                let scroll = tabs.read(cx).tab_scroll.clone();
                assert!(scroll.max_offset().x > px(24.));
                scroll.set_offset(point(px(-24.), px(0.)));
                draw(window, cx);
                let expected = layout(cx);
                let glass = shared.borrow().glass.expect("topbar prepaint");
                assert_eq!((glass.x, glass.y, glass.width, glass.height),
                    (0., 0., f32::from(window.viewport_size().width), TOPBAR_HEIGHT));
                let position = expected.slots[1].center();
                assert_eq!(expected.hit(position), Some(1));

                for (home, bots, settings) in [
                    (true, false, false), (false, false, true), (true, false, false),
                    (false, true, false), (false, true, true), (false, true, false),
                    (false, false, false), (false, false, true), (false, false, false),
                ] {
                    tabs.update(cx, |view, cx| {
                        view.advance(window, true, false, settings, cx);
                        view.set_oneiron(true, home, bots, cx);
                    });
                    draw(window, cx);
                    assert_eq!(shared.borrow().glass, Some(glass));
                    assert!(layout(cx) == expected, "a route changed the measured tab slots");
                    let view = tabs.read(cx);
                    assert_eq!(view.tab_scroll.offset().x, px(-24.));
                    assert!(view.hits_tab(position) && view.accepts_input(window));
                    assert_eq!(view.profile_order, order);
                    assert_eq!(view.selected_tab(), TabId::Chat);
                    assert!(view.settings_button_focused(window));
                    assert!(settings_focus.is_focused(window));
                }
            }).unwrap();
            cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
        });
    }

    #[test]
    fn real_topbar_button_and_key_packets_emit_one_navigation_each() {
        use crate::glass_window::{dispatch_topbar_shortcut, workspace_tab_bindings, workspace_tab_press};
        use gpui::{AnyWindowHandle, App, KeyUpEvent, Keystroke, PlatformInput};
        use std::cell::Cell;

        struct Host {
            bar: gpui::Entity<TopbarView>,
            terminal: FocusHandle,
            terminal_tabs: Rc<Cell<usize>>,
        }
        impl Render for Host {
            fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                let terminal_tabs = self.terminal_tabs.clone();
                div().size_full().flex().flex_col().key_context("PionGlassWorkspace PionGlassTabKeys")
                    .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                        let tab = workspace_tab_press(&event.keystroke, window);
                        let digit = event.keystroke.modifiers.control
                            && matches!(event.keystroke.key.as_bytes(), [b'1'..=b'9']);
                        if tab || digit {
                            let blocked = this.bar.read(cx).input_blocked;
                            dispatch_topbar_shortcut(&this.bar, event, tab, blocked, window, cx);
                        }
                    }))
                    .child(self.bar.clone())
                    .child(div().track_focus(&self.terminal).key_context("PionTerminal")
                        .on_key_down(move |event, _, _| {
                            if event.keystroke.key == "tab" { terminal_tabs.set(terminal_tabs.get() + 1); }
                        }))
            }
        }

        gpui_platform::headless().run(|cx| {
            gpui_base::init(cx);
            cx.bind_keys(workspace_tab_bindings());
            let calls = Rc::new(RefCell::new(Vec::new()));
            let terminal_tabs = Rc::new(Cell::new(0));
            let mut bar = None;
            let mut terminal = None;
            let win = cx.open_window(gpui::WindowOptions {
                window_bounds: Some(gpui::WindowBounds::Windowed(Bounds::new(
                    point(px(0.), px(0.)), gpui::size(px(680.), px(480.)),
                ))),
                ..Default::default()
            }, |window, cx| {
                let dock = DockHandle::default();
                dock.use_profile();
                let topbar = cx.new(|cx| {
                    let mut view = TopbarView::new(window, cx, TopbarState::default(), false, dock,
                        Box::new(|_, _, _| {}), Box::new(|_, _, _| panic!("unexpected window close")));
                    view.headless_presented = true;
                    view.set_oneiron(true, false, false, cx);
                    view.profile_order.swap(0, 1);
                    let calls = calls.clone();
                    view.set_oneiron_navigation(Rc::new(move |owner, nav, window, cx| {
                        let calls = calls.clone();
                        window.defer(cx, move |window, cx| {
                            calls.borrow_mut().push(nav);
                            owner.update(cx, |bar, cx| {
                                if let OneironNav::Tab(tab) = nav { bar.select(tab, window, cx); }
                                bar.advance(window, true, false, nav == OneironNav::Settings, cx);
                                bar.focus_navigation(nav, window, cx);
                            });
                        });
                    }), cx);
                    view
                });
                bar = Some(topbar.clone());
                let host = cx.new(|cx| {
                    let focus = cx.focus_handle();
                    terminal = Some(focus.clone());
                    Host { bar: topbar, terminal: focus, terminal_tabs: terminal_tabs.clone() }
                });
                cx.new(|cx| gpui_base::Root::new(host, window, cx))
            }).unwrap();
            let bar = bar.unwrap();
            let terminal = terminal.unwrap();
            let win = AnyWindowHandle::from(win);
            let focus = |focus: &FocusHandle, cx: &mut App| win.update(cx, |_, window, cx| {
                window.focus(focus, cx);
                window.refresh();
                window.draw(cx).clear(cx);
            }).unwrap();
            let key = |name, is_held, cx: &mut App| win.update(cx, |_, window, cx| {
                let keystroke = Keystroke::parse_with_os(name, cx.platform_info().os).unwrap();
                let result = window.dispatch_event(PlatformInput::KeyDown(KeyDownEvent {
                    keystroke: keystroke.clone(), is_held, prefer_character_input: false,
                }), cx);
                window.dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke }), cx);
                result.default_prevented
            }).unwrap();
            let assert_route = |expected: &[OneironNav], settings, tab, cx: &App| {
                let view = bar.read(cx);
                assert_eq!(&*calls.borrow(), expected);
                assert_eq!((view.settings, view.selected_tab()), (settings, tab));
            };
            focus(&bar.read(cx).focus[index(PROFILE_TABS, TabId::GitTree)].clone(), cx);
            assert!(key("right", false, cx));
            assert!(calls.borrow().is_empty());
            key("enter", false, cx); // Real Settings button activation.
            assert_route(&[OneironNav::Settings], true, TabId::Chat, cx);
            // Right-click the Agent link without activating it, then click Memory.
            win.update(cx, |_, window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
                let layout = bar.read(cx).measured.borrow().unwrap();
                assert!(layout.slots[2].is_empty());
                let position = point(layout.clip.unwrap().left() - px(30.), layout.slots[0].center().y);
                window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent { position, button: MouseButton::Right, click_count: 1, ..Default::default() }), cx);
                window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent { position, button: MouseButton::Right, click_count: 1, ..Default::default() }), cx);
                window.refresh();
                window.draw(cx).clear(cx);
                let layout = bar.read(cx).measured.borrow().unwrap();
                assert!(layout.slots[2].right() <= layout.slots[0].left());
                let child = layout.slots[2].intersect(&layout.clip.unwrap());
                assert_eq!(child.size, gpui::size(px(56.), px(TOPBAR_HEIGHT)));
                let position = child.center() + point(px(0.), px(22.));
                assert_eq!(layout.hit(position), Some(2));
                bar.update(cx, |v, cx| v.advance(window, false, false, true, cx));
                window.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { position, ..Default::default() }), cx);
                window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent { position, button: MouseButton::Left, click_count: 1, ..Default::default() }), cx);
                window.refresh();
                window.draw(cx).clear(cx);
                let [left, top, right, bottom] = bar.read(cx).shared.borrow().held_title.unwrap().bounds;
                assert!((top + bottom - 2. * position.y.as_f32()).abs() <= 1.);
                assert!(left > child.left().as_f32() && right < child.right().as_f32());
                window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent { position, button: MouseButton::Left, click_count: 1, ..Default::default() }), cx);
            }).unwrap();
            use OneironNav::{Settings, Tab};
            use TabId::{GitTree, Memory};
            assert_route(&[Settings, Tab(Memory)], false, Memory, cx);
            focus(&bar.read(cx).nav_focus[2].clone(), cx);
            key("enter", false, cx);
            assert!(key("shift-tab", false, cx));
            assert_route(&[Settings, Tab(Memory), Settings, Tab(GitTree)], false, GitTree, cx);
            assert!(key("tab", false, cx));
            assert!(key("tab", true, cx));
            assert!(key("ctrl-1", false, cx));
            assert_route(&[Settings, Tab(Memory), Settings, Tab(GitTree), Tab(Memory), Tab(Memory)], false, Memory, cx);
            focus(&terminal, cx);
            key("tab", false, cx);
            key("shift-tab", false, cx);
            assert_eq!(terminal_tabs.get(), 2);
            assert_eq!(calls.borrow().len(), 6);
            cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
        });
    }

    #[test]
    fn glass_uses_measured_bounds() {
        let glass = glass_layout([117.0, 0.0], [1163.0, TOPBAR_HEIGHT], [1280.0, 800.0]).unwrap();
        assert_eq!((glass.x, glass.y, glass.width, glass.height, glass.corner_radius), (117.0, 0.0, 1163.0, TOPBAR_HEIGHT, 0.0));
        assert!(glass_layout([0.0, 0.0], [0.0, TOPBAR_HEIGHT], [1280.0, 800.0]).is_none());
    }
}
