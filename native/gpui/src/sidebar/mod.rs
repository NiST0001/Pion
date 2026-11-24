//! Sidebar preview and backend projection. The host owns data, the frame clock and material upload.
mod bots;
mod footer_tint;
pub(crate) mod footer_unread;
mod pending_view;
pub(crate) mod pending_navigation;
mod project;
mod rail;
mod session_list;
mod session_menu;
mod session_marker;
mod session_orbit;
mod tree;

use std::{cell::RefCell, rc::Rc, time::Instant};

use gpui::{canvas, div, linear_color_stop, linear_gradient, prelude::*, px, rgb, rgba, Bounds, Context, KeyDownEvent, MouseButton, MouseDownEvent, Pixels, Render, ScrollHandle, Window};
use gpui_base::Button;
use pion_raytrace_lab::glass_surface::{ChatGlassSurface, GlassSurface};
use pion_raytrace_lab::ui_material::{UiLight, UiLightShape};
use pion_ui::{animation::ScalarTransition, effects::motion::MotionClock, sidebar::{SidebarMode, SidebarMotion}};
use crate::controls::{primary_activation, SmoothScrollHandle};
use bots::{BOTS, BOT_COUNT};
use footer_tint::FooterTint;
use project::visible_action::ClipAction;
use rail::{rail_segments, Mark, RailFade, RailLayout, ANCHOR_WIDTH, BOT_HIT, SEGMENT_STROKE};
use tree::{SessionKey, Tree};
pub(crate) mod favorites;
pub(crate) mod organizer;

#[derive(Default)]
pub struct SidebarShared {
    pub glass: Option<GlassSurface>,
    /// Mounted selection face, measured under the ordinary row's aperture.
    pub selected_glass: Option<ChatGlassSurface>,
    pub lights: Vec<UiLight>,
    pub animating: bool,
    /// Measured afresh in prepaint, even if the visible crop is dark at this phase.
    pub session_orbit_tick: bool,
    pub session_hover_tick: bool,
    /// Take once in Root; only an accepted request can change destinations.
    pub settings_request: Option<bool>,
    /// Take once in Root for ordinary row activation or local preview navigation.
    pub request_chat: bool,
    pub(crate) pending_jump: Option<pending_navigation::PendingJump>,
    pub(crate) unread_jump: Option<footer_unread::UnreadTarget>,
    /// Explicit shell/picker gate; the Dialog's own focus trap is allowed.
    pub project_dialog_blocked: bool,
    pub section: usize,
    pub(crate) settings_business: bool,
    pub(crate) settings_section_request: Option<usize>,
}
pub type SidebarState = Rc<RefCell<SidebarShared>>;

/// One explicit creation, carrying the exact UUID route allocated by the sidebar.
/// Host projections and row activations never emit this event.
pub(crate) struct NewDraftIntent {
    pub(crate) cwd: String,
    pub(crate) route: String,
}
impl gpui::EventEmitter<NewDraftIntent> for SidebarView {}

fn session_route(key: &SessionKey) -> String {
    match key {
        SessionKey::Backend { route, .. } => route.to_string(),
        SessionKey::Local { path, .. } if path.starts_with(tree::DRAFT_PREFIX) => path.to_string(),
        // Length-prefix the cwd so the pair remains unambiguous for arbitrary paths.
        SessionKey::Local { cwd, path } => format!("{}:{cwd}{path}", cwd.len()),
    }
}
const RAIL: f32 = 88.0 * 4.0 / 3.0;
const WIDE: f32 = 312.0 * 4.0 / 3.0;
use crate::business_workbench::Destination;
const SECTIONS: [&str; 3] = ["通用", "外观", "关于"];
const BUSINESS_SECTIONS: [(&str, Destination); 5] = [
    ("模型", Destination::Models), ("工具与能力", Destination::Capabilities),
    ("插件", Destination::Plugins), ("使用总览", Destination::Usage),
    ("提供商", Destination::Providers),
];

pub fn section_title(section: usize) -> &'static str {
    if let Some(title) = SECTIONS.get(section) { return title; }
    section.checked_sub(SECTIONS.len()).and_then(|index| BUSINESS_SECTIONS.get(index))
        .map_or(SECTIONS[0], |&(title, _)| title)
}

pub(crate) fn section_destination(section: usize) -> Option<Destination> {
    section.checked_sub(SECTIONS.len()).and_then(|index| BUSINESS_SECTIONS.get(index)).map(|&(_, destination)| destination)
}

pub(crate) fn destination_section(destination: Destination) -> usize {
    SECTIONS.len() + BUSINESS_SECTIONS.iter().position(|&(_, page)| page == destination)
        .expect("settings destination")
}

fn glass_layout(origin: [f32; 2], size: [f32; 2], viewport: [f32; 2]) -> Option<GlassSurface> {
    (size[0] > 0.0 && size[1] > 0.0).then_some(GlassSurface {
        x: origin[0], y: origin[1], width: size[0], height: size[1],
        viewport_width: viewport[0], viewport_height: viewport[1], corner_radius: 0.0,
    })
}

pub struct SidebarView {
    shared: SidebarState,
    tree: Tree,
    backend_favorites: favorites::BackendFavoritesView,
    project: project::ProjectNavigation,
    session_fades: session_marker::HoverFades,
    hover_last: Option<f64>,
    fold_last: Option<f64>,
    session_marks_blocked: bool,
    orbit_seconds: f64,
    orbit_last: Option<f64>,
    bot_scroll: SmoothScrollHandle,
    session_scroll: SmoothScrollHandle,
    row_menu: Option<session_menu::RowMenu>,
    settings_scroll: SmoothScrollHandle,
    motion: SidebarMotion,
    footer_tint: FooterTint,
    pending: pending_view::PendingView,
    unread: footer_unread::UnreadView,
    width: ScalarTransition,
    selection: [ScalarTransition; BOT_COUNT],
    selected: usize,
    clock: MotionClock,
    started: Instant,
    now: f64,
    forced_colors: bool,
    reduced: bool,
    panel_open: bool,
    running: bool,
}
// A newly visible/retargeted animation starts with its last displayed sample;
// no hidden or idle interval is charged to that first frame.
fn admitted_delta(last: &mut Option<f64>, now: f64, admitted: bool) -> f64 {
    let previous = std::mem::replace(last, admitted.then_some(now));
    if admitted { previous.map_or(0., |then| (now - then).max(0.)) } else { 0. }
}

impl SidebarView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>, shared: SidebarState, forced_colors: bool) -> Self {
        Self { shared, tree: Tree::demo(), backend_favorites: Default::default(), project: project::ProjectNavigation::new(window, cx, forced_colors),
            session_fades: Default::default(), hover_last: None, fold_last: None,
            session_marks_blocked: false, orbit_seconds: 0., orbit_last: None,
            bot_scroll: SmoothScrollHandle::new(ScrollHandle::new()),
            session_scroll: SmoothScrollHandle::new(ScrollHandle::new()),
            row_menu: None,
            settings_scroll: SmoothScrollHandle::new(ScrollHandle::new()),
            motion: SidebarMotion::new(SidebarMode::Bots), footer_tint: FooterTint::default(),
            pending: pending_view::PendingView::new(cx), unread: footer_unread::UnreadView::new(cx),
            width: ScalarTransition::new(RAIL),
            selection: std::array::from_fn(|i| ScalarTransition::new(if i == 0 { 1.0 } else { 0.0 })),
            selected: 0, clock: MotionClock::default(), started: Instant::now(), now: 0.0,
            forced_colors, reduced: false, panel_open: false, running: false }
    }

    /// Replace the ordinary session tree with a one-project backend snapshot.
    pub fn start_in_sessions(&mut self) {
        self.motion = SidebarMotion::new(SidebarMode::Sessions);
        self.width = ScalarTransition::new(WIDE);
        self.footer_tint.update(self.now, SidebarMode::Sessions, true);
    }

    /// This leaves the Bot rail, footer tint and mode flight unchanged.
    /// Call with an empty list before results arrive. The exact `project` string is
    /// both the scope key and heading. Same-scope refreshes preserve folds, drafts,
    /// and selection if its route is still present. Empty and `local-draft:*` route
    /// keys are reserved; the first occurrence of each valid route wins.
    /// The host supplies current snapshots and schedules repaint after this update.
    pub fn set_backend_sessions(&mut self, project: &str, sessions: Vec<(String, String)>) {
        let scope_changed = self.tree.backend_project() != Some(project);
        let had_selection = self.tree.selected().is_some();
        self.tree.set_backend_sessions(project, sessions);
        if scope_changed || (had_selection && self.tree.selected().is_none()) {
            self.shared.borrow_mut().request_chat = false;
        }
        if scope_changed {
            self.backend_favorites = Default::default();
            self.project.retire_press();
            self.session_scroll.cancel();
            self.session_fades.clear();
            self.hover_last = None;
            self.orbit_last = None;
            self.fold_last = None;
        }
    }

    /// Append recovered `local-draft:<uuid>` routes to the current backend project.
    /// Call after setting the project. Existing rows, focus, selection and folds are
    /// preserved; the host schedules repaint and supplies routes only.
    pub fn merge_backend_local_drafts(&mut self, routes: &[String]) {
        self.tree.merge_backend_local_drafts(routes);
    }

    /// Apply a positive host selection without requesting chat navigation.
    /// Returns true only for a changed selection in the current backend projection.
    /// `None` clears the current selection; unknown keys leave it in place.
    pub fn select_backend_route(&mut self, route: Option<&str>) -> bool {
        self.tree.select_backend_route(route)
    }

    /// Set backend draft creation policy; preview and session navigation are unaffected.
    /// The host schedules repaint after updating the policy.
    pub fn set_backend_interactive(&mut self, interactive: bool) {
        let could_create = self.tree.can_new_draft();
        self.tree.set_backend_interactive(interactive);
        if could_create && !self.tree.can_new_draft() {
            self.project.retire_press();
        }
    }

    /// Selected ordinary session or local draft, independent of Settings or Bot.
    pub fn active_session(&self) -> Option<String> {
        self.tree.selected().map(session_route)
    }

    pub(super) fn bot_target(&self) -> bool {
        self.motion.chat_target() == SidebarMode::Bots
    }

    /// Latest chat target, independent of the visible flight or Settings.
    /// Preview drafts use numeric IDs; backend drafts use UUIDs and keep their
    /// original route when the host allocates a session.
    pub fn chat_route(&self) -> (bool, String) {
        if self.bot_target() {
            (true, BOTS[self.selected].key.to_owned())
        } else {
            (false, self.active_session().unwrap_or_default())
        }
    }

    /// Called by the owning Root before it reads `shared.animating`.
    pub fn advance(&mut self, window: &mut Window, reduced_motion: bool, panel_open: bool, marks_blocked: bool, cx: &mut Context<Self>) {
        let visible = window.is_visible();
        let running = visible && window.is_window_active() && !panel_open;
        let changed = self.panel_open != panel_open || self.running != running
            || self.session_marks_blocked != marks_blocked || self.reduced != (reduced_motion || self.forced_colors);
        self.session_marks_blocked = marks_blocked;
        self.now = self.clock.advance(self.started.elapsed(), running);
        self.running = running;
        self.reduced = reduced_motion || self.forced_colors;
        self.panel_open = panel_open;
        self.motion.advance(self.now, self.reduced);
        let tint_changed = self.footer_tint.update(self.now, self.motion.chat_target(), self.reduced);
        self.width.retarget(self.now, if self.motion.destination() == SidebarMode::Bots { RAIL } else { WIDE }, 0.6);
        if self.reduced {
            self.width = ScalarTransition::new(if self.motion.target() == SidebarMode::Bots { RAIL } else { WIDE });
            for (i, value) in self.selection.iter_mut().enumerate() { *value = ScalarTransition::new(if i == self.selected { 1.0 } else { 0.0 }); }
        }
        let flight = self.motion.is_animating() || self.width.active(self.now);
        for (mode, handle) in [(SidebarMode::Bots, &self.bot_scroll), (SidebarMode::Sessions, &self.session_scroll), (SidebarMode::Settings, &self.settings_scroll)] {
            handle.set_animation_enabled(!self.reduced && running && !flight && self.motion.mode() == mode
                && (mode != SidebarMode::Sessions || !marks_blocked));
        }
        let pending_motion = self.advance_pending(window, cx);
        let unread_motion = self.advance_unread(window, cx);
        let active = flight || pending_motion || unread_motion || self.footer_tint.moving(self.now) || self.selection.iter_mut().any(|v| v.active(self.now));
        let list = running && !flight && !marks_blocked && self.motion.mode() == SidebarMode::Sessions;
        let mut shared = self.shared.borrow_mut();
        let orbit = list && !self.reduced && shared.session_orbit_tick;
        self.orbit_seconds += admitted_delta(&mut self.orbit_last, self.now, orbit);
        let hover = list && !self.reduced && shared.session_hover_tick;
        let hover_dt = admitted_delta(&mut self.hover_last, self.now, hover);
        if hover { self.session_fades.advance(hover_dt, false); }
        else if !list || self.reduced { self.session_fades.clear(); }
        let fold = list && self.tree.disclosures_moving();
        let dt = admitted_delta(&mut self.fold_last, self.now, fold && !self.reduced);
        if fold { self.tree.advance_disclosures(dt, self.reduced); }
        shared.animating = running && !self.reduced && (active || (fold && self.tree.disclosures_moving()));
        if !visible || self.forced_colors {
            shared.lights.clear();
            shared.selected_glass = None;
        }
        if !visible { shared.glass = None; }
        drop(shared);
        if changed || tint_changed || orbit || hover || fold || (running && active) { cx.notify(); }
    }

    fn row_count(&self) -> usize {
        match self.motion.mode() {
            SidebarMode::Bots => BOTS.len(),
            SidebarMode::Sessions => self.session_row_count(),
            SidebarMode::Settings => self.settings_section_count(),
        }
    }

    fn settings_section_count(&self) -> usize {
        SECTIONS.len() + if self.shared.borrow().settings_business { BUSINESS_SECTIONS.len() } else { 0 }
    }

    /// Root checks window, composer and picker first. The flight keeps its latest target.
    pub fn set_settings(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        let target = if open { SidebarMode::Settings } else { self.motion.chat_target() };
        if target == self.motion.target() { return; }
        self.now = self.clock.advance(self.started.elapsed(), self.running);
        self.motion.request(self.now, target, self.row_count());
        self.refresh_flight(window, cx);
    }

    fn request_settings(&mut self, window: &mut Window) {
        if !self.panel_open {
            self.shared.borrow_mut().settings_request = Some(self.motion.target() != SidebarMode::Settings);
            // Root takes the intent on render and owns all admission checks.
            window.refresh();
        }
    }

    fn chat_pointer_blocked(&mut self, window: &mut Window, cx: &mut Context<Self>, admit: bool) -> bool {
        self.project_dialog_open()
            || self.project_composing(window, cx, admit)
            || crate::glass_window::RootView::project_action_blocked(&cx.entity(), window, cx, admit)
    }

    fn preserve_chat_editor(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.button == MouseButton::Left {
            window.prevent_default();
            if self.chat_pointer_blocked(window, cx, true) { cx.stop_propagation(); }
        }
    }

    fn anchor_mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.button == MouseButton::Middle {
            self.unread.armed = self.unread_enabled(window, cx);
            if self.unread.armed { window.prevent_default(); cx.stop_propagation(); }
            return;
        }
        self.unread.armed = false;
        if event.button != MouseButton::Right {
            if ![self.motion.mode(), self.motion.target()].contains(&SidebarMode::Settings) {
                self.preserve_chat_editor(event, window, cx);
            }
            return;
        }
        if self.panel_open { return; }
        window.prevent_default();
        cx.stop_propagation();
        self.request_settings(window);
    }

    fn anchor_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let mods = event.keystroke.modifiers;
        let key = event.keystroke.key.as_str();
        if self.panel_open || mods.control || mods.alt || mods.platform { return; }
        if !mods.shift && key == "down" && self.unread.anchor.is_focused(window) && self.unread_enabled(window, cx) {
            cx.stop_propagation(); window.prevent_default();
            if !event.is_held { self.toggle_unread(window, cx); }
            return;
        }
        if (mods.shift && key == "f10") || (!mods.shift && matches!(key, "menu" | "contextmenu")) {
            cx.stop_propagation();
            if !event.is_held { self.request_settings(window); }
        }
    }

    fn toggle(&mut self, event: &gpui::ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.panel_open || !primary_activation(event) { return; }
        if self.motion.target() == SidebarMode::Settings || self.motion.mode() == SidebarMode::Settings {
            if self.motion.target() == SidebarMode::Settings { self.request_settings(window); }
            return;
        }
        if !self.chat_pointer_blocked(window, cx, true) {
            self.toggle_chat_mode(window, cx);
        }
    }

    /// Footer and workspace shortcut rotate the same latest target. Settings
    /// owns both legs of its transition, including a pending open request.
    pub(super) fn toggle_chat_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.panel_open || !window.is_visible() || !window.is_window_active()
            || self.shared.borrow().settings_request == Some(true)
            || [self.motion.mode(), self.motion.destination(), self.motion.target()].contains(&SidebarMode::Settings) {
            return false;
        }
        self.now = self.clock.advance(self.started.elapsed(), self.running);
        self.motion.toggle(self.now, self.row_count());
        self.refresh_flight(window, cx);
        true
    }

    pub fn suspend_scroll(&self) {
        self.bot_scroll.set_animation_enabled(false);
        self.session_scroll.set_animation_enabled(false);
        self.settings_scroll.set_animation_enabled(false);
    }

    fn refresh_flight(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.orbit_last = None;
        self.hover_last = None;
        self.fold_last = None;
        self.session_fades.clear();
        self.suspend_scroll();
        self.motion.advance(self.now, self.reduced);
        self.footer_tint.update(self.now, self.motion.chat_target(), self.reduced);
        self.shared.borrow_mut().animating = self.running && !self.reduced
            && (self.motion.is_animating() || self.footer_tint.moving(self.now));
        cx.notify(); window.refresh();
    }
    fn select_bot(&mut self, index: usize, event: &gpui::ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !primary_activation(event) || self.panel_open || self.motion.is_animating() || self.motion.mode() != SidebarMode::Bots
            || self.selected == index || self.chat_pointer_blocked(window, cx, true) { return; }
        let native = self.bot_scroll.native();
        let bounds = native.bounds();
        let layout = RailLayout::new(f32::from(window.viewport_size().height));
        let y = layout.bot_y(index) + f32::from(native.offset().y);
        // Pointer hits already obey GPUI's mask; also reject activation of a
        // retained keyboard/accessibility target that has scrolled away.
        let height = f32::from(bounds.size.height);
        if y + BOT_HIT * 0.5 <= 0.0 || y - BOT_HIT * 0.5 >= height
            || (!self.forced_colors && RailFade::new(0.0, height).mark_gain(y) <= 0.0) { return; }
        self.now = self.clock.advance(self.started.elapsed(), self.running);
        self.selected = index;
        for (i, value) in self.selection.iter_mut().enumerate() {
            value.retarget(self.now, if i == index { 1.0 } else { 0.0 }, if self.reduced { 0.0 } else { 0.24 });
        }
        self.shared.borrow_mut().animating = self.running && !self.reduced;
        cx.notify(); window.refresh();
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn sidebar_widths_grow_by_one_third() {
        assert!((super::RAIL - 88.0 * 4.0 / 3.0).abs() < 0.001);
        assert!((super::WIDE - 312.0 * 4.0 / 3.0).abs() < 0.001);
    }

    #[test]
    fn glass_uses_the_entire_measured_sidebar() {
        let glass = super::glass_layout([0.0, 0.0], [super::RAIL, 800.0], [1280.0, 800.0]).unwrap();
        assert_eq!((glass.x, glass.y, glass.width, glass.height, glass.corner_radius), (0.0, 0.0, super::RAIL, 800.0, 0.0));
        assert!(super::glass_layout([0.0, 0.0], [0.0, 800.0], [1280.0, 800.0]).is_none());
        let source = include_str!("mod.rs");
        assert!(source.contains(concat!("[f32::from(bounds.size.width), ", "f32::from(bounds.size.height)], viewport)")));
        assert!(source.contains(concat!("self.width.retarget(self.now, ", "if self.motion.destination() == SidebarMode::Bots { RAIL } else { WIDE }")));
    }

    #[test]
    fn session_route_uses_the_exact_cwd_and_path() {
        use super::{SessionKey, session_route};
        let one = SessionKey::Local { cwd: "/demo", path: "/work/session".into() };
        let two = SessionKey::Local { cwd: "/demo/work", path: "/session".into() };
        assert_eq!(session_route(&one), "5:/demo/work/session");
        assert_ne!(session_route(&one), session_route(&two));
    }

    #[test]
    fn backend_refresh_preserves_routes_selection_and_local_drafts() {
        use super::tree::Row;
        use super::{Tree, session_route};
        let mut tree = Tree::demo();
        tree.set_backend_sessions("workspace", vec![]);
        assert!(tree.is_backend() && tree.sessions().is_empty());

        let route = "/exact/会话.jsonl";
        tree.set_backend_sessions("workspace", vec![(route.into(), "旧标题".into())]);
        let key = tree.sessions()[0].key.clone();
        tree.select(key.clone());
        tree.set_backend_sessions("workspace", vec![
            ("other".into(), "另一个".into()),
            (route.into(), "新标题".into()),
            (route.into(), "重复".into()),
            ("local-draft:1".into(), "保留路由".into()),
        ]);
        assert_eq!(tree.sessions().len(), 2);
        assert_eq!(tree.selected().map(session_route).as_deref(), Some(route));
        assert!(matches!(tree.rows().last(), Some(Row::Session { key: current, name, selected: true, .. })
            if current == &key && name.as_ref() == "新标题"));

        tree.set_backend_sessions("workspace", vec![]);
        assert!(tree.selected().is_none());
        let draft = "local-draft:12345678-1234-4abc-8def-1234567890ab";
        tree.merge_backend_local_drafts(&[draft.into()]);
        assert!(tree.select_backend_route(Some(draft)));
        tree.set_backend_sessions("workspace", vec![(route.into(), "新标题".into())]);
        assert_eq!(tree.selected().map(session_route).as_deref(), Some(draft));
        tree.set_backend_sessions("other workspace", vec![]);
        assert!(tree.selected().is_none() && tree.sessions().is_empty());
    }

    #[test]
    fn new_draft_routes_never_reuse_archived_drafts_or_the_empty_route() {
        let mut tree = super::Tree::demo();
        let first = tree.new_draft().unwrap();
        tree.set_archived(&first, true);
        let second = tree.new_draft().unwrap();
        assert_eq!(super::session_route(&first), "local-draft:1");
        assert_eq!(super::session_route(&second), "local-draft:2");
        assert_eq!(tree.demo_archive_count(), 1);
        assert!(tree.session(&first).is_some());
    }

    #[test]
    fn settings_sections_have_stable_titles() {
        assert_eq!([0, 1, 2].map(super::section_title), ["通用", "外观", "关于"]);
        assert_eq!(super::section_title(usize::MAX), "通用");
        assert!([0, 1, 2, usize::MAX].into_iter().all(|section| super::section_destination(section).is_none()));
        for (index, (title, destination)) in super::BUSINESS_SECTIONS.into_iter().enumerate() {
            let section = super::SECTIONS.len() + index;
            assert_eq!(super::section_title(section), title);
            assert_eq!(super::section_destination(section), Some(destination));
            assert_eq!(super::destination_section(destination), section);
        }
    }
}

fn bot_button_visible(bounds: Bounds<Pixels>, clip: Bounds<Pixels>) -> bool {
    RailFade::new(clip.top().into(), clip.bottom().into()).mark_gain(bounds.center().y.into()) > 0.0
}

impl Render for SidebarView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let width = self.width.sample(self.now).min((f32::from(window.viewport_size().width)-250.0).max(RAIL));
        let weights: [f32; BOT_COUNT] = std::array::from_fn(|i| self.selection[i].sample(self.now));
        let viewport = window.viewport_size();
        let extent = [width.max(WIDE), f32::from(viewport.height).max(300.0)];
        let poses: [_; BOT_COUNT] = std::array::from_fn(|i| self.motion.pose(SidebarMode::Bots, i, BOTS.len(), extent));
        let shared = self.shared.clone();
        let forced = self.forced_colors;
        let visible = window.is_visible();
        let viewport = [f32::from(viewport.width), f32::from(viewport.height)];
        let layout = RailLayout::new(viewport[1]);
        let marks = weights.map(Mark::new);
        let color = self.footer_tint.color();
        let fades = self.session_fades.clone();
        let glass_and_footer = canvas(move |bounds, _, _| {
            fades.begin_prepaint();
            let mut out = Vec::new();
            if !forced && visible && viewport[0] > 0.0 && viewport[1] > 0.0 {
                let left = f32::from(bounds.origin.x);
                let x = left + RAIL / 2.0;
                let top = f32::from(bounds.origin.y);
                let right = left + f32::from(bounds.size.width);

                let outer = layout.anchor_outer();
                if outer > 0.0 && x <= right {
                    let stroke = 1.0_f32.min(outer * 0.5);
                    out.push(UiLight { id: 400, center: [x, top + layout.anchor_y], viewport, color, power: 1.6,
                        shape: UiLightShape::Ring { radius: outer - stroke * 0.5, stroke } });
                }
            }
            let mut state = shared.borrow_mut();
            state.lights = out;
            state.selected_glass = None;
            state.session_orbit_tick = false;
            state.session_hover_tick = false; // Only measured, admitted rows re-arm these.
            state.glass = if visible {
                glass_layout([f32::from(bounds.origin.x), f32::from(bounds.origin.y)],
                    [f32::from(bounds.size.width), f32::from(bounds.size.height)], viewport)
            } else { None };
        }, |_, _, _, _| {}).absolute().inset_0().size_full();

        let rail_shared = self.shared.clone();
        let rail_lights = canvas(move |bounds, window, _| {
            if forced || !visible || viewport[0] <= 0.0 || viewport[1] <= 0.0 { return; }
            let clip = window.content_mask().bounds;
            let clip = [clip.left(), clip.top(), clip.right(), clip.bottom()].map(f32::from);
            let fade = RailFade::new(clip[1], clip[3]);
            // The canvas is inside the scroll content: GPUI has already clamped
            // and applied the native offset. Only clip after trimming links.
            let x = f32::from(bounds.origin.x) + RAIL * 0.5;
            let y = f32::from(bounds.origin.y);
            let centers = std::array::from_fn(|i| (poses[i].emission > 0.001).then_some([
                x + poses[i].offset[0], y + layout.bot_y(i) + poses[i].offset[1],
            ]));
            let mut state = rail_shared.borrow_mut();
            // At most one mark and one outgoing segment per stable Bot;
            // the clip rejects off-screen sources before GPU submission.
            for (i, center) in centers.into_iter().enumerate() {
                if let Some(center) = center {
                    let emission = poses[i].emission * fade.mark_gain(center[1]);
                    if emission > 0.0 {
                        let light = marks[i].light(i, center, viewport, weights[i], emission);
                        state.lights.extend(light.clipped_to(clip));
                    }
                }
            }
            for (i, segment) in rail_segments(centers, marks).into_iter().enumerate() {
                if let Some(segment) = segment {
                    let power = if segment.tail { 0.035 * poses[i].emission } else {
                        (0.025 + 0.025 * weights[i]) * poses[i].emission.min(poses[i + 1].emission)
                    };
                    state.lights.extend(segment.fading_light(i, viewport, power, clip, fade));
                }
            }
        }, |_, _, _, _| {}).absolute().inset_0().size_full();
        let mut rail = div().relative().w_full().h(px(layout.rail_height())).child(rail_lights);
        if forced && self.motion.mode() == SidebarMode::Bots {
            let centers = std::array::from_fn(|i| Some([RAIL / 2.0, layout.bot_y(i)]));
            for segment in rail_segments(centers, marks).into_iter().flatten() {
                let [x, y] = segment.start;
                let mark = div().absolute().left(px(x - SEGMENT_STROKE * 0.5))
                    .top(px(y - SEGMENT_STROKE * 0.5)).w(px(SEGMENT_STROKE))
                    .h(px(segment.end[1] - y + SEGMENT_STROKE)).rounded_full();
                // Keep the attached end white in forced colors; only the free
                // end is decorative. Use a GPUI fill, with optics still off.
                rail = rail.child(if segment.tail {
                    mark.bg(linear_gradient(180.0,
                        linear_color_stop(rgb(0xffffff), 0.4),
                        linear_color_stop(rgba(0xffffff00), 1.0)))
                } else { mark.bg(rgb(0xffffff)) });
            }
        }
        for (i, bot) in BOTS.iter().enumerate() {
            let p = poses[i];
            if p.opacity <= 0.001 { continue; }
            let mark = marks[i];
            let enabled = p.interactive && !self.panel_open;
            let button = Button::new(bot.key).absolute().left(px((RAIL - BOT_HIT) * 0.5 + p.offset[0]))
                .top(px(layout.bot_y(i) - BOT_HIT * 0.5 + p.offset[1]))
                .size(px(BOT_HIT)).rounded_full().opacity(p.opacity).disabled(!enabled)
                .focus_visible(|s| s.border_2().border_color(rgb(0xffffff)))
                .when(forced, |b| b.child(div().size(px(mark.outer * 2.0)).flex_none().rounded_full()
                    .when(mark.inner <= 0.0001, |d| d.bg(rgb(0xffffff)))
                    .when(mark.inner > 0.0001, |d| d.border(px(mark.outer - mark.inner)).border_color(rgb(0xffffff)))))
                // Keep the label in the measured button's hover scope so a
                // retired marker cannot resurrect a stale tooltip on scroll.
                .when(enabled, |b| b.group("bot-mark").child(div().absolute()
                    .left(px((BOT_HIT - RAIL) * 0.5 + 2.0)).top(px(if i + 1 == BOT_COUNT { -14.0 } else { BOT_HIT }))
                    .w(px(RAIL - 4.0)).text_center().text_size(px(11.0)).text_color(rgb(0xe8f4f5))
                    .opacity(0.0).group_hover("bot-mark", |s| s.opacity(1.0)).child(bot.name)))
                .accessibility_label(bot.name)
                .capture_any_mouse_down(cx.listener(Self::preserve_chat_editor))
                .on_click(cx.listener(move |this, event, window, cx| this.select_bot(i, event, window, cx)));
            let action = button.in_scroll_clip();
            rail = rail.child(if forced { action } else { action.with_gate(bot_button_visible) });
        }
        let show_session = self.motion.mode() == SidebarMode::Sessions || self.motion.destination() == SidebarMode::Sessions;
        let session_content = (show_session && layout.content_bottom > layout.content_top)
            .then(|| self.render_session_list(width, extent, window, cx));
        let region = || div().absolute().left(px(0.0)).right(px(0.0)).top(px(layout.content_top))
            .h(px(layout.content_bottom - layout.content_top));
        let flight = self.motion.is_animating() || self.width.active(self.now);
        let scroll_region = |id: &'static str, mode, handle: &SmoothScrollHandle, content: gpui::Div| {
            let blocked = !self.running || flight || self.motion.mode() != mode
                || (mode == SidebarMode::Sessions && self.session_marks_blocked);
            let cancel = handle.clone();
            region().capture_key_down(move |_: &KeyDownEvent, _, _| cancel.cancel())
                .child(div().id(id).size_full().overflow_y_scroll().track_scroll(&handle.native())
                    .child(handle.wheel_listener(blocked, |_| None)).child(content))
        };
        let bots = scroll_region("sidebar-bots-scroll", SidebarMode::Bots, &self.bot_scroll, rail);
        let show_bots = self.motion.mode() == SidebarMode::Bots || self.motion.destination() == SidebarMode::Bots;
        let session = session_content.map(|content|
            scroll_region("sidebar-sessions-scroll", SidebarMode::Sessions, &self.session_scroll, content));
        let show_settings = self.motion.mode() == SidebarMode::Settings || self.motion.destination() == SidebarMode::Settings;
        let section = self.shared.borrow().section;
        let mut choices = div().flex().flex_col().w_full();
        let count = self.settings_section_count();
        for index in 0..count {
            let title = section_title(index);
            let pose = self.motion.pose(SidebarMode::Settings, index, count, extent);
            let selected = index == section;
            let stroke = if forced { rgb(0xffffff) } else { rgb(0x83cde3) };
            choices = choices.child(Button::new(("settings-section", index)).relative().left(px(pose.offset[0])).top(px(pose.offset[1]))
                .w_full().h(px(34.0)).flex_shrink_0().pl(px(14.0)).justify_start().text_color(if forced { rgb(0xffffff) } else { rgb(0xe8f4f5) })
                .opacity(pose.opacity).whitespace_nowrap().overflow_hidden()
                .when(selected, |b| b.border_1().border_color(stroke))
                .disabled(!pose.interactive || self.panel_open).focus_visible(|s| s.border_2().border_color(rgb(0xffffff)))
                .accessibility_label(if selected { format!("{title}，已选中") } else { title.to_owned() })
                .on_click(cx.listener(move |this, _, window, cx| {
                    if this.panel_open || this.motion.is_animating() || this.motion.mode() != SidebarMode::Settings { return; }
                    this.shared.borrow_mut().settings_section_request = Some(index);
                    cx.notify(); window.refresh();
                })).child(title));
        }
        let settings = scroll_region("sidebar-settings-scroll", SidebarMode::Settings, &self.settings_scroll, choices);
        let anchor_label = match self.motion.target() {
            SidebarMode::Bots => "切换到普通会话（Ctrl+Tab）；右键或 Shift+F10 打开设置",
            SidebarMode::Sessions => "切换到 Bot（Ctrl+Tab）；右键或 Shift+F10 打开设置",
            SidebarMode::Settings => "返回对话",
        };
        let anchor_outer = layout.anchor_outer();
        let count = self.unread.count();
        let numeral = if count > 99 { "99+".into() } else { count.to_string() };
        let font = (if count < 10 { 11.0 } else if count < 100 { 9.0 } else { 7.0 }) * anchor_outer / rail::ANCHOR_OUTER;
        let anchor = div().id("sidebar-anchor").absolute().left(px((RAIL - ANCHOR_WIDTH) * 0.5))
            .top(px(layout.anchor_y - layout.anchor_hit * 0.5)).w(px(ANCHOR_WIDTH)).h(px(layout.anchor_hit))
            .capture_any_mouse_down(cx.listener(Self::anchor_mouse_down))
            .on_mouse_up(MouseButton::Middle, cx.listener(Self::unread_mouse_up))
            .on_mouse_up_out(MouseButton::Middle, cx.listener(|this, _, _, _| this.unread.armed = false))
            .on_key_down(cx.listener(Self::anchor_key))
            .child(Button::new("sidebar-mode").size_full().rounded_full().track_focus(&self.unread.anchor)
                .disabled(self.panel_open).focus_visible(|s| s.border_2().border_color(rgb(0xffffff)))
                .aria_expanded(self.unread.open())
                .child(div().size(px(anchor_outer * 2.0)).flex_none().flex().items_center().justify_center()
                    .rounded_full().border(px(1.0_f32.min(anchor_outer * 0.5)))
                    .border_color(if forced { rgba(0xffffffff) } else { rgba(0x00000000) })
                    .when(forced, |d| d.bg(rgb(0x000000)))
                    .text_color(rgb(0xffffff)).font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_size(px(font)).line_height(px(font)).whitespace_nowrap().child(numeral))
                .accessibility_label(format!("{anchor_label}；{count} 个未读会话；中键或下方向键打开未读列表"))
                .on_click(cx.listener(Self::toggle)));
        let pending = self.render_pending(layout, viewport[1], cx);
        let unread = self.render_unread(layout, viewport[1], cx);
        div().relative().w(px(width)).h_full().flex_shrink_0().overflow_hidden()
            .child(glass_and_footer)
            .when(forced, |d| d.child(div().absolute().inset_0().border_1().border_color(rgb(0xffffff))))
            .when(show_bots && layout.content_bottom > layout.content_top, |d| d.child(bots))
            .children(session).when(show_settings, |d| d.child(settings))
            .when(layout.anchor_hit > 0.0, |d| d.child(anchor))
            .children(pending)
            .children(unread)
    }
}
