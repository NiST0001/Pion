//! Native workspace tabs and measured glass selection lamp.
use std::{cell::RefCell, rc::Rc, time::{Duration, Instant}};

use gpui::{canvas, div, point, prelude::*, px, rgb, Bounds, ClickEvent, Context, DispatchPhase,
    FocusHandle, KeyDownEvent, MouseButton, MouseDownEvent, MouseExitEvent, MouseMoveEvent,
    MouseUpEvent, PathBuilder, Pixels, Point, Render, Role, ScrollEvent, ScrollHandle, Size, Subscription, Window};
use gpui_base::Button;
use pion_raytrace_lab::{glass_surface::GlassSurface, ui_material::UiLight};
use pion_ui::{animation::ScalarTransition, effects::motion::MotionClock};

mod model;
mod oneiron;
mod render;
pub(crate) use oneiron::{OneironNav, CREATION_LINKS};
pub use model::TabId;
pub(crate) use model::{HOLD, SLOP_SQUARED};
use model::{Gesture, Order, Release, TABS, Target, index};
use crate::dock_host::DockHandle;
use crate::workspace_dock::ALL_TABS as PROFILE_TABS;

type ProfileOrder = [TabId; PROFILE_TABS.len()];
// The fixed child slots follow the reorderable strip in the hit table, not
// in visual order. Collapsed children have empty bounds.
type Slots = [Bounds<Pixels>; PROFILE_TABS.len() + CREATION_LINKS.len() - 1];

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
    slots: Slots,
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
                        _ => this.selected.into(),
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
        let nav_focus = std::array::from_fn(|_| cx.focus_handle());
        let creation = CREATION_LINKS.into_iter().map(|(page, _)| TabId::Creation(page)).zip(&nav_focus[3..]);
        for (id, handle) in PROFILE_TABS.into_iter().zip(&focus).chain(creation) {
            if dock.profile() || id.creation().is_some() {
                subscriptions.push(cx.on_focus(handle, window, move |this: &mut Self, _, cx| {
                    // Pointer focus must not scroll a partly clipped source out
                    // from under an armed press. Selection can reveal it on release.
                    if this.gesture.is_none() {
                        this.reveal_navigation(id.into());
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
            .when(!self.forced, |b| b.relative().border_0().child(crate::controls::content_glass::selection_card(6., lift, false)));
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
                if self.dock.profile() { links.push(OneironNav::Tab(TabId::BotStatus)); }
            }
            links.extend(self.oneiron.creation.links(rendered).iter().map(|&(page, _)| OneironNav::Creation(page)));
        }
        links.extend(self.tab_order().iter().copied()
            .filter(|&id| !self.oneiron.enabled || !id.bot_child()).map(OneironNav::Tab));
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
        if let Some(page) = self.selected.creation() { return oneiron::creation_index(page); }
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
            self.reveal_navigation(tab.into());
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

    fn slot_tab(&self, slot: usize) -> TabId {
        if slot >= PROFILE_TABS.len() {
            TabId::Creation(CREATION_LINKS[slot - PROFILE_TABS.len() + 1].0)
        } else { self.tab_order()[slot] }
    }

    // Branch children can split and swap panes, but stay beside their parent.
    fn drag_target(&self, source: TabId, target: Target) -> Target {
        let child = |id: TabId| id.creation().is_some() || self.oneiron.enabled && id.bot_child();
        match target {
            Target::Slot(i) if child(source) || child(self.slot_tab(i)) => Target::Neither,
            _ => target,
        }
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
        let tab = self.slot_tab(slot);
        let gesture = Gesture::new(tab, slot, coords(event.position), self.started.elapsed());
        self.gesture = Some((gesture, layout));
        window.focus(self.navigation_focus(tab.into()), cx);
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
            && self.navigation_focus(tab.into()).is_focused(window)
    }

    fn pointer_move(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some((gesture, layout)) = self.gesture.as_ref() else { return; };
        // Wayland implicit grabs may deliver motion outside the viewport before Leave.
        if !layout.in_window(event.position) || event.pressed_button != Some(MouseButton::Left)
            || !self.valid_gesture(window) {
            self.rollback(window, cx);
            return;
        }
        let target = self.drag_target(gesture.tab, layout.target(event.position));
        let Some((gesture, layout)) = &mut self.gesture else { return; };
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
        let target = layout.target(event.position);
        let target = if gesture.dragging() { self.drag_target(gesture.tab, target) } else { target };
        let release = gesture.release(now, coords(event.position), target);
        let docked = matches!(release, Release::Dock(tab) if self.dock.drop_at(tab, event.position));
        self.dock.cancel();
        match release {
            Release::Click(tab) => self.request_navigation(tab.into(), window, cx),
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

#[cfg(test)]
mod tests;
