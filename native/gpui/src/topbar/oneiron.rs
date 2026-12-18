//! Oneiron's small, font-independent pixel signature and real navigation shortcuts.
use super::*;
use crate::creation::CreationPage;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OneironNav { Home, Bot, Creation(CreationPage), Tab(TabId), Settings }

impl From<TabId> for OneironNav {
    fn from(tab: TabId) -> Self {
        tab.creation().map_or(Self::Tab(tab), Self::Creation)
    }
}

pub(crate) const CREATION_LINKS: [(CreationPage, &str); 6] = [
    (CreationPage::Home, "创作"), (CreationPage::Assets, "素材库"), (CreationPage::Entities, "实体"),
    (CreationPage::Images, "图像"), (CreationPage::Video, "视频"), (CreationPage::Nodes, "节点"),
];
// Keep the existing Home, Agent, Settings and workspace light IDs stable.
const CREATION_START: usize = 4 + PROFILE_TABS.len();
const SLOT_COUNT: usize = CREATION_START + CREATION_LINKS.len();

pub(super) fn creation_index(page: CreationPage) -> usize {
    CREATION_LINKS.iter().position(|&(id, _)| id == page).unwrap_or(0)
}

#[derive(Default)]
pub(super) struct CreationLinks {
    available: bool,
    page: Option<CreationPage>,
    open: bool,
    slide: ScalarTransition,
    shown: f32,
}

impl CreationLinks {
    fn sync(&mut self, available: bool, page: Option<CreationPage>, now: f64) -> bool {
        let page = page.filter(|_| available);
        // Repeated Root snapshots must respect a manual collapse on the active page.
        if (self.available, self.page) == (available, page) { return false; }
        if available {
            self.available = true;
            self.page = page;
            if !self.open && page.is_some_and(|page| page != CreationPage::Home) { self.expand(true, now); }
        } else {
            *self = Self::default();
        }
        true
    }

    fn expand(&mut self, open: bool, now: f64) {
        self.open = open;
        self.slide = ScalarTransition::new(self.shown);
        self.slide.retarget(now, if open { 1. } else { 0. }, 0.22);
    }

    pub(super) fn links(&self, rendered: bool) -> &'static [(CreationPage, &'static str)] {
        if !self.available { &[] }
        else if self.open || rendered && self.shown > 0. { &CREATION_LINKS }
        else { &CREATION_LINKS[..1] }
    }

    fn selected(&self) -> Option<CreationPage> {
        let page = self.page?;
        Some(if self.open { CREATION_LINKS[creation_index(page)].0 } else { CreationPage::Home })
    }
}

pub(super) fn branch_amount(slide: &mut ScalarTransition, open: bool, now: f64, immediate: bool, window: &Window) -> f32 {
    if immediate { *slide = ScalarTransition::new(if open { 1. } else { 0. }); }
    if slide.active(now) { window.request_animation_frame(); }
    slide.sample(now)
}

type Navigate = Rc<dyn Fn(gpui::Entity<TopbarView>, OneironNav, &mut Window, &mut gpui::App)>;

#[derive(Default)]
pub(super) struct Oneiron {
    pub enabled: bool,
    pub home: bool,
    pub bots: bool,
    pub memory_open: bool,
    pub memory_slide: ScalarTransition,
    pub memory_shown: f32,
    pub creation: CreationLinks,
    pub callback: Option<Navigate>,
    hover: [ScalarTransition; SLOT_COUNT],
    displayed: [f32; SLOT_COUNT],
    selection_fades: [model::SelectionFade; SLOT_COUNT],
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

    fn retire_creation(&mut self, include_parent: bool) {
        let first = if include_parent { CREATION_START } else { CREATION_START + 1 };
        for i in first..SLOT_COUNT {
            self.hover[i] = ScalarTransition::default();
            self.displayed[i] = 0.;
            self.selection_fades[i] = model::SelectionFade::default();
        }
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

    pub(crate) fn set_creation(&mut self, available: bool, page: Option<CreationPage>, cx: &mut Context<Self>) {
        let changed = self.oneiron.creation.available != available;
        if !self.oneiron.creation.sync(available, page, self.started.elapsed().as_secs_f64()) { return; }
        self.layout_changed |= changed;
        if !available {
            self.oneiron.retire_creation(true);
            self.oneiron.retire_indicator();
        }
        // A short click may have just started the shared title release fade.
        if changed || self.gesture.is_some() { self.cancel_gesture(); }
        self.shared.borrow_mut().lights.clear();
        if self.oneiron.enabled { self.reveal_navigation(self.selected_navigation()); }
        cx.notify();
    }

    pub(super) fn selected_navigation(&self) -> OneironNav {
        if self.settings { return OneironNav::Settings; }
        if self.oneiron.enabled {
            if let Some(page) = self.oneiron.creation.selected() { return OneironNav::Creation(page); }
            if self.oneiron.home { return OneironNav::Home; }
            if self.selected == TabId::Chat && self.oneiron.bots || self.selected.bot_child() && !self.oneiron.memory_open {
                return OneironNav::Bot;
            }
        }
        OneironNav::Tab(self.selected)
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

    pub(super) fn oneiron_links(&mut self, trailing: bool, mut branch: Option<gpui::Canvas<()>>,
        now: f64, window: &Window, cx: &mut Context<Self>) -> gpui::Div {
        let links = div().flex().flex_shrink_0().h_full().items_center();
        if trailing {
            links.child(self.oneiron_link(OneironNav::Settings, &mut None, now, window, cx))
        } else {
            links.child(self.oneiron_link(OneironNav::Home, &mut None, now, window, cx))
                .child(self.oneiron_link(OneironNav::Bot, &mut branch, now, window, cx))
        }
    }

    // Direct children of the strip: each link is individually revealable on narrow windows.
    pub(super) fn creation_links(&mut self, slots: &Rc<RefCell<Slots>>, pitch: f32, immediate: bool, now: f64, window: &mut Window,
        cx: &mut Context<Self>) -> (f32, Vec<Button>) {
        let mut links = Vec::new();
        if !self.oneiron.enabled || !self.oneiron.creation.available {
            if self.nav_focus[3..].iter().any(|focus| focus.is_focused(window)) {
                self.focus_navigation(self.selected_navigation(), window, cx);
            }
            return (0., links);
        }
        let creation = &mut self.oneiron.creation;
        let previous = creation.shown;
        creation.shown = branch_amount(&mut creation.slide, creation.open, now, immediate, window);
        let shown = creation.shown;
        let children = &creation.links(true)[1..];
        if shown != previous {
            let nav = self.selected_navigation();
            if matches!(nav, OneironNav::Creation(_)) { self.reveal_navigation(nav); }
            if children.is_empty() { self.oneiron.retire_creation(false); }
        }
        let mut branch = None;
        let compact = window.viewport_size().width < px(1000.);
        let mut width = pitch;
        let open = self.oneiron.creation.open;
        for (offset, &(page, title)) in children.iter().enumerate() {
            width += child_width(title, compact, shown);
            let slots = slots.clone();
            let button = self.oneiron_link(OneironNav::Creation(page), &mut branch, now, window, cx);
            links.push(button.when(open, |button| button.child(canvas(move |bounds, _, _| {
                slots.borrow_mut()[PROFILE_TABS.len() + offset] = bounds;
            }, |_, _, _, _| {}).absolute().inset_0().size_full())));
        }
        let parent = self.oneiron_link(OneironNav::Creation(CreationPage::Home), &mut branch, now, window, cx);
        links.insert(0, parent.flex_none().w(px(pitch)));
        (width, links)
    }

    fn toggle_branch(&mut self, nav: OneironNav, window: &mut Window, cx: &mut Context<Self>) {
        self.rollback(window, cx);
        let now = self.started.elapsed().as_secs_f64();
        if nav == OneironNav::Bot {
            let memory = &mut self.oneiron;
            memory.memory_open = !memory.memory_open;
            memory.memory_slide = ScalarTransition::new(memory.memory_shown);
            memory.memory_slide.retarget(now, if memory.memory_open { 1. } else { 0. }, 0.22);
            if memory.memory_open {
                self.tab_scroll.set_offset(point(px(0.), px(0.)));
            } else if PROFILE_TABS.iter().zip(&self.focus).any(|(id, focus)| id.bot_child() && focus.is_focused(window)) {
                window.focus(&self.nav_focus[1], cx);
            }
        } else {
            let creation = &mut self.oneiron.creation;
            creation.expand(!creation.open, now);
            if !creation.open && self.nav_focus[4..].iter().any(|f| f.is_focused(window)) {
                self.focus_navigation(nav, window, cx);
            } else { self.reveal_navigation(nav); }
        }
        cx.notify();
    }

    fn oneiron_link(&mut self, nav: OneironNav, branch: &mut Option<gpui::Canvas<()>>,
        now: f64, window: &Window, cx: &mut Context<Self>) -> Button {
        let (i, title, expanded) = match nav {
            OneironNav::Home => (0, "首页", None),
            OneironNav::Bot => (1, "智能体", Some(self.oneiron.memory_open)),
            OneironNav::Settings => (3, "设置", None),
            OneironNav::Creation(page) => {
                let index = creation_index(page);
                (CREATION_START + index, CREATION_LINKS[index].1, (index == 0).then_some(self.oneiron.creation.open))
            }
            OneironNav::Tab(_) => unreachable!(),
        };
        let child = i > CREATION_START;
        let selected = nav == self.selected_navigation();
        let compact = window.viewport_size().width < px(1000.);
        let forced = self.forced;
        let available = self.available(window) && self.oneiron.callback.is_some() && (!child || self.oneiron.creation.open);
        let enabled = available && !self.input_blocked;
        let immediate = forced || self.reduced_motion;
        let ink = rgb(if forced { 0xffffff } else { 0xe4e0d9 });
        let muted = rgb(if forced { 0xffffff } else { 0xa7a39c });
        if !enabled || immediate { self.oneiron.hover[i] = ScalarTransition::default(); }
        let fade = &mut self.oneiron.hover[i];
        if fade.active(now) { window.request_animation_frame(); }
        let strength = fade.sample(now);
        self.oneiron.displayed[i] = strength;
        let mut highlight = ink;
        highlight.a = strength;
        let inset = if child { MEMORY_INSET } else { 9. };
        let (selection, indicator) = self.oneiron_indicator(i, selected, inset, now, window);
        let base_ink = muted.blend(highlight);
        let title_ink = if self.oneiron.enabled && !forced { selected_title_ink(base_ink, selection) }
            else if selected { ink } else { base_ink };
        let amount = self.oneiron.creation.shown;
        let child_label = child.then(|| {
            let offset = if compact { 22. } else { 24. };
            let slot = PROFILE_TABS.len() + (i - CREATION_START - 1);
            let title = self.tab_title(self.slot_tab(slot), slot, window);
            if i == CREATION_START + 1 {
                let (title, connector) = memory_title(title, offset, title_ink.opacity(amount));
                *branch = Some(connector);
                title
            } else { child_title(title, offset) }
        });
        let dragging = child && self.gesture.as_ref().is_some_and(|(g, _)|
            g.dragging() && OneironNav::from(g.tab) == nav);
        Button::new(("oneiron-nav", i as u64)).relative()
            .flex_shrink_0().h_full().px(px(if compact { 6. } else { 17. }))
            .border_0().rounded(px(0.)).bg(gpui::transparent_black())
            .text_size(px(if compact { 20. } else { 24. }))
            .text_color(title_ink)
            .when(child, |b| child_button(b, title, compact, amount))
            .track_focus(self.navigation_focus(nav)).tab_stop(enabled)
            .disabled(!available).accessibility_label(title).aria_selected(selected)
            .focus_visible(|s| s.font_weight(gpui::FontWeight::BOLD))
            .when(enabled, |b| b.cursor_pointer())
            .when(dragging, |b| b.cursor_grabbing())
            .when(immediate && enabled, |b| b.hover(|s| s.font_weight(gpui::FontWeight::BOLD)))
            .when(!immediate && enabled, |b| b.on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                let now = this.started.elapsed().as_secs_f64();
                this.oneiron.hover[i] = ScalarTransition::new(this.oneiron.displayed[i]);
                this.oneiron.hover[i].retarget(now, if *hovered { 1. } else { 0. }, if *hovered { 0.160 } else { 0.220 });
                cx.notify();
            })))
            .when(available && !child, |b| b.capture_any_mouse_down(cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                if expanded.is_some() && event.button == MouseButton::Right {
                    window.prevent_default();
                    cx.stop_propagation();
                    if !this.navigation_blocked(window, cx, true) { this.toggle_branch(nav, window, cx); }
                    return;
                }
                if event.button != MouseButton::Left { return; }
                window.prevent_default();
                if this.navigation_blocked(window, cx, true) { cx.stop_propagation(); }
            })))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if !crate::controls::primary_activation(event) { return; }
                let keyboard = !matches!(event, ClickEvent::Mouse(_));
                if child && !keyboard { return; } // The shared gesture owns pointer activation.
                if this.available(window) && !this.navigation_blocked(window, cx, keyboard) {
                    cx.stop_propagation();
                    this.request_navigation(nav, window, cx);
                }
            }))
            .when(expanded.is_none() && !child, |b| b.child(title))
            .when_some(expanded, |b, open| b.aria_expanded(open)
                .accessibility_label(if nav == OneironNav::Bot {
                    if open { "智能体，右键收起记忆" } else { "智能体，右键展开记忆" }
                } else if open { "创作，右键收起素材库、实体、图像、视频、节点" } else { "创作，右键展开素材库、实体、图像、视频、节点" })
                .child(div().relative().child(title).children(branch.take())))
            .when_some(child_label, |b, label| b.accessibility_label(format!("创作，{title}")).child(label))
            .child(indicator)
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

pub(super) const MEMORY_INSET: f32 = 12.;

pub(super) fn child_width(title: &str, compact: bool, amount: f32) -> f32 {
    (title.chars().count() as f32 * child_font(compact) + 2. * MEMORY_INSET) * amount
}

fn child_font(compact: bool) -> f32 { if compact { 16. } else { 18. } }

pub(super) fn child_button(button: Button, title: &str, compact: bool, amount: f32) -> Button {
    button.flex_none().w(px(child_width(title, compact, amount))).min_w_0().overflow_hidden()
        .flex().items_center().justify_start().px_0().opacity(amount).text_size(px(child_font(compact))).whitespace_nowrap()
}

pub(super) fn child_title(title: gpui::Div, offset: f32) -> gpui::Div {
    title.relative().flex_none().ml(px(MEMORY_INSET)).top(px(offset))
}

fn memory_tip(title: Bounds<Pixels>, clip: Bounds<Pixels>) -> Option<(Point<Pixels>, f32)> {
    let shown = title.intersect(&clip);
    if shown.is_empty() { return None; }
    Some((point(shown.left() - px(7.), title.center().y), shown.size.width / title.size.width))
}

// The parent is fixed; the child scrolls. Measure the visible child during
// prepaint, then draw from the parent's last glyph outside the scroller's clip.
pub(super) fn memory_title(title: gpui::Div, offset: f32, ink: gpui::Rgba) -> (gpui::Div, gpui::Canvas<()>) {
    let tip = Rc::new(std::cell::Cell::new(None));
    let measured = tip.clone();
    let title = child_title(title, offset)
        .child(canvas(move |bounds, window, _| {
            measured.set(memory_tip(bounds, window.content_mask().bounds));
        }, |_, _, _, _| {}).absolute().inset_0().size_full());
    let branch = canvas(|_, _, _| (), move |parent, _, window, _| {
        let Some((end, visible)) = tip.get() else { return; };
        let start = point(parent.right() - parent.size.height * 0.5, parent.bottom() + px(2.));
        let radius = px(7.).min(end.y - start.y).min(end.x - start.x);
        let mut path = PathBuilder::stroke(px(1.5));
        path.move_to(start);
        path.line_to(point(start.x, end.y - radius));
        path.curve_to(point(start.x + radius, end.y), point(start.x, end.y));
        path.line_to(end);
        let ink = ink.opacity(visible);
        if let Ok(path) = path.build() { window.paint_path(path, ink); }
        let node = Bounds::centered_at(end, gpui::size(px(4.), px(4.)));
        window.paint_quad(gpui::fill(node, ink).corner_radii(px(2.)));
    }).absolute().inset_0().size_full();
    (title, branch)
}

pub(super) fn selected_title_ink(base: gpui::Rgba, selection: f32) -> gpui::Rgba {
    let mut near_white = rgb(0xfffaf4);
    near_white.a = selection;
    base.blend(near_white)
}

#[cfg(test)]
#[test]
fn creation_branch_tracks_the_active_page_and_respects_manual_collapse() {
    use CreationPage::{Assets, Entities, Home, Images, Nodes, Permissions, Video};
    let mut links = CreationLinks::default();
    assert!(links.sync(true, Some(Home), 0.));
    assert!(!links.open);
    assert!(links.sync(true, Some(Video), 1.));
    assert_eq!(links.selected(), Some(Video));
    links.shown = links.slide.sample(1.11);
    assert!(links.shown > 0. && links.shown < 1.);
    links.expand(false, 1.12);
    assert_eq!(links.slide.sample(1.12), links.shown);
    assert!(!links.sync(true, Some(Video), 1.13));
    assert_eq!(links.selected(), Some(Home));
    assert_eq!(links.links(false), &CREATION_LINKS[..1]);
    assert_eq!(links.links(true), &CREATION_LINKS[..]);
    for page in [Assets, Entities, Images, Video, Nodes, Permissions] {
        links.sync(true, Some(page), 2.);
        assert_eq!(links.selected(), Some(if page == Permissions { Home } else { page }));
    }
    assert_eq!(links.links(false).iter().map(|&(page, _)| page).collect::<Vec<_>>(), [Home, Assets, Entities, Images, Video, Nodes]);
    for compact in [false, true] {
        assert_eq!(child_width("素材库", compact, 1.) - child_width("实体", compact, 1.), child_font(compact));
    }
    links.sync(false, Some(Video), 3.);
    assert!(links.links(true).is_empty() && !links.open && links.shown == 0.);
    assert_eq!(links.selected(), None);
}

#[cfg(test)]
#[test]
fn memory_branch_follows_the_visible_title_and_leaves_with_it() {
    let title = |x| Bounds::new(point(px(x), px(60.)), gpui::size(px(36.), px(18.)));
    let clip = Bounds::new(point(px(100.), px(0.)), gpui::size(px(300.), px(TOPBAR_HEIGHT)));
    assert_eq!(memory_tip(title(112.), clip), Some((point(px(105.), px(69.)), 1.)));
    assert_eq!(memory_tip(title(82.), clip), Some((point(px(93.), px(69.)), 0.5)));
    assert_eq!(memory_tip(title(64.), clip), None);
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
