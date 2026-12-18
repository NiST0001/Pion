//! Sidebar preview and backend projection. The host owns data, the frame clock and material upload.
#[cfg(test)]
mod benchmark;
mod bots;
pub(crate) mod footer_unread;
mod pending_view;
pub(crate) mod pending_navigation;
mod project;
pub(crate) use project::{Mark as PlaceMark, place_icon};
mod row_drag;
mod session_list;
mod session_menu;
mod settings_search;
mod session_marker;
mod tree;
pub(crate) use tree::SidebarLayout;

use std::{cell::RefCell, rc::Rc, time::Instant};

use gpui::{canvas, div, prelude::*, px, rgb, Context, FocusHandle, KeyDownEvent, Render, ScrollHandle, Window};
use gpui_base::Button;
use pion_native_dev::conversation_state::ConversationTarget;
use pion_raytrace_lab::ui_material::UiLight;
use pion_ui::{effects::motion::MotionClock, sidebar::{SidebarMode, SidebarMotion}};
use crate::controls::SmoothScrollHandle;
pub(super) use tree::SessionKey;
use tree::Tree;
pub(crate) mod favorites;
pub(crate) mod organizer;

pub(crate) fn entry_icon(folder: bool) -> gpui::AnyElement {
    sized_entry_icon(folder, if folder { 16. } else { session_marker::MARK_BOX })
}

pub(crate) fn sized_entry_icon(folder: bool, side: f32) -> gpui::AnyElement {
    if folder { project::project_icon(project::Mark::Folder, false).size(px(side)).into_any_element() }
    else { session_marker::file_icon().size(px(side)).into_any_element() }
}

// Card geometry and ink extend behind 3003. Interaction and direct lamps
// use only the portion below the chrome.
fn below_topbar(mut bounds: gpui::Bounds<gpui::Pixels>, inset: f32) -> gpui::Bounds<gpui::Pixels> {
    let top = bounds.top().max(px(inset));
    bounds.size.height = (bounds.bottom() - top).max(px(0.));
    bounds.origin.y = top;
    bounds
}

#[derive(Default)]
pub struct SidebarShared {
    pub animating: bool,
    pub session_hover_tick: bool,
    footer_cover: Option<gpui::Bounds<gpui::Pixels>>,
    /// Measured control lights for the current frame's host upload.
    pub lights: Vec<UiLight>,
    /// Take once in Root; only an accepted request can change destinations.
    pub settings_request: Option<bool>,
    /// Latest explicit activation. The highlight is a separate projection.
    pub(crate) request_chat: Option<SidebarChatRequest>,
    pub(crate) request_child: Option<Rc<crate::child_sessions::Key>>,
    pub(crate) pending_jump: Option<pending_navigation::PendingJump>,
    /// Explicit shell/picker gate; the Dialog's own focus trap is allowed.
    pub project_dialog_blocked: bool,
    pub archive_open: bool,
    pub section: usize,
    pub(crate) settings_business: bool,
    pub(crate) settings_section_request: Option<usize>,
}
impl SidebarShared {
    pub(crate) fn chat_requested(&self) -> bool {
        self.request_chat.is_some() || self.request_child.is_some()
    }
}
pub type SidebarState = Rc<RefCell<SidebarShared>>;

/// One explicit creation, carrying the exact UUID route allocated by the sidebar.
/// Host projections and row activations never emit this event.
pub(crate) struct NewDraftIntent {
    pub(crate) cwd: String,
    pub(crate) route: String,
}
impl gpui::EventEmitter<NewDraftIntent> for SidebarView {}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum CreateKind { Session, Folder, Branch }
pub(crate) struct CreateIntent { pub cwd: String, pub kind: CreateKind }
impl gpui::EventEmitter<CreateIntent> for SidebarView {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ProjectTarget {
    pub project_cwd: String,
    pub cwd: String,
    pub branch: Option<String>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProjectAction { RenameProject, RenameBranch, Remove, DeleteProject, DeleteBranch }

impl ProjectAction {
    pub(crate) fn title(self) -> &'static str {
        match self {
            Self::RenameProject => "重命名项目",
            Self::RenameBranch => "重命名分支",
            Self::Remove => "移出列表",
            Self::DeleteProject => "删除磁盘目录",
            Self::DeleteBranch => "删除分支",
        }
    }
}

pub(crate) struct ProjectIntent { pub action: ProjectAction, pub target: ProjectTarget }
impl gpui::EventEmitter<ProjectIntent> for SidebarView {}

impl ProjectTarget {
    pub(crate) fn actions(&self) -> &'static [ProjectAction] {
        use ProjectAction::*;
        match &self.branch {
            None => &[RenameProject, Remove, DeleteProject],
            Some(_) if self.cwd == self.project_cwd => &[RenameBranch],
            Some(_) => &[RenameBranch, DeleteBranch],
        }
    }

    pub(crate) fn destination(&self, name: &str) -> Option<String> {
        let folder = crate::agent_wire::rename_folder_name(name, self.branch.is_some())?;
        let next = std::path::Path::new(&self.cwd).parent()?.join(folder).to_str()?.to_owned();
        (self.branch.as_deref().map_or(next != self.cwd, |branch| name != branch)).then_some(next)
    }
}

#[derive(Clone)]
pub(crate) struct SidebarChatRequest {
    key: SessionKey,
    pub(crate) catalog: Option<(ConversationTarget, String)>,
    pub(crate) latest: Option<ConversationTarget>,
    /// Present only when the clicked identity also has a local route.
    pub(crate) route: Option<String>,
}

fn active_chat_route(tree: &Tree, key: &SessionKey) -> bool {
    match key {
        SessionKey::Backend { project, .. } => tree.backend_project() == Some(project.as_ref()) && tree.session(key).is_some(),
        SessionKey::Local { .. } => true,
    }
}

fn session_route(key: &SessionKey) -> String {
    match key {
        SessionKey::Backend { route, .. } => route.to_string(),
        SessionKey::Local { path, .. } if path.starts_with(tree::DRAFT_PREFIX) => path.to_string(),
        // Length-prefix the cwd so the pair remains unambiguous for arbitrary paths.
        SessionKey::Local { cwd, path } => format!("{}:{cwd}{path}", cwd.len()),
    }
}
const MIN_WIDTH: f32 = 88.0 * 4.0 / 3.0;
const WIDE: f32 = 312.0 * 4.0 / 3.0;

#[derive(Clone, Copy)]
struct FooterLayout {
    footer_center: f32,
    footer_height: f32,
    content_top: f32,
    content_bottom: f32,
}

impl FooterLayout {
    fn new(height: f32) -> Self {
        let height = height.max(0.);
        let rail_center = (height - crate::composer_view::INITIAL_ATTACHMENT_BOTTOM_INSET).max(60.0_f32.min(height * (2. / 3.)));
        let footer_height = 40.0_f32.min(height * 0.4).min((height - rail_center) * 2.);
        // The settings viewport keeps its original inset. The floating unread
        // strip follows the rail bottom, independent of Composer height.
        let content_bottom = (rail_center - footer_height * 0.5 - 22.0_f32.min(rail_center * 0.1)).max(0.);
        let content_top = 24.0_f32.min(content_bottom * 0.2);
        let footer_center = height - footer_height * 0.5 - 12.0_f32.min(height * 0.1);
        Self { footer_center, footer_height, content_top, content_bottom }
    }

    fn footer_top(self) -> f32 { self.footer_center - self.footer_height * 0.5 }
}
use crate::business_workbench::Destination;
const SECTIONS: [&str; 3] = ["通用", "外观", "关于"];
// Keep stored/host section indices independent from the visual grouping.
const BUSINESS_SECTIONS: [(&str, Destination); 13] = [
    ("模型", Destination::Models), ("工具与能力", Destination::Capabilities),
    ("插件", Destination::Plugins), ("使用总览", Destination::Usage),
    ("提供商", Destination::Providers), ("会话", Destination::Session),
    ("子代理", Destination::Subagents), ("项目安全", Destination::Security),
    ("AI 提问", Destination::Questions), ("通知", Destination::Notifications),
    ("诊断", Destination::Diagnostics), ("创作", Destination::Creation), ("快捷键", Destination::Shortcuts),
];
const LOCAL_SETTINGS_ORDER: [(usize, Option<&str>); 3] = [
    (0, None), (1, None), (2, None),
];
const BUSINESS_SETTINGS_ORDER: [(usize, Option<&str>); 16] = [
    (0, Some("基础偏好")), (1, None), (15, None), (8, None), (14, None),
    (3, Some("模型与代理")), (7, None), (9, None),
    (4, Some("工具与安全")), (10, None), (11, None), (12, None),
    (5, Some("管理与信息")), (6, None), (13, None), (2, None),
];

fn settings_navigation(business: bool) -> &'static [(usize, Option<&'static str>)] {
    if business { &BUSINESS_SETTINGS_ORDER } else { &LOCAL_SETTINGS_ORDER }
}

pub fn section_title(section: usize) -> &'static str {
    if let Some(title) = SECTIONS.get(section) { return title; }
    section.checked_sub(SECTIONS.len()).and_then(|index| BUSINESS_SECTIONS.get(index))
        .map_or(SECTIONS[0], |&(title, _)| title)
}

pub(crate) fn section_destination(section: usize) -> Option<Destination> {
    match section {
        0 => Some(Destination::General),
        1 => Some(Destination::Appearance),
        2 => Some(Destination::About),
        _ => section.checked_sub(SECTIONS.len()).and_then(|index| BUSINESS_SECTIONS.get(index)).map(|&(_, destination)| destination),
    }
}

pub(crate) fn destination_section(destination: Destination) -> usize {
    match destination {
        Destination::General => 0,
        Destination::Appearance => 1,
        Destination::About => 2,
        _ => SECTIONS.len() + BUSINESS_SECTIONS.iter().position(|&(_, page)| page == destination)
            .expect("settings destination"),
    }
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
    top_inset: f32,
    oneiron: bool,
    ui_lights: bool,
    mounted: bool,
    focus: FocusHandle,
    bots: bots::BotRail,
    session_scroll: SmoothScrollHandle,
    row_menu: Option<session_menu::RowMenu>,
    row_press: Option<(tree::Row, gpui::Point<gpui::Pixels>)>,
    row_drag: Option<row_drag::Hold>,
    sorting: row_drag::Sorting,
    settings_scroll: SmoothScrollHandle,
    settings_search: gpui::Entity<gpui_base::input::InputState>,
    settings_query: String,
    pub(super) display_preferences: pion_native_dev::p7_display::Preferences,
    motion: SidebarMotion,
    pending: pending_view::PendingView,
    unread: Option<footer_unread::UnreadSummary>,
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
        use gpui_base::input::{InputEvent, InputState};
        let settings_search = cx.new(|cx| {
            let mut state = InputState::new(window, cx).placeholder("搜索全部设置");
            state.set_editor_style(project::search_editor_style(forced_colors, true));
            state
        });
        cx.subscribe(&settings_search, |this, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.settings_query = input.read(cx).value().trim().to_owned();
                this.settings_scroll.cancel();
                this.settings_scroll.native().set_offset(Default::default());
                cx.notify();
            }
        }).detach();
        Self { settings_search, settings_query: String::new(), shared, tree: Tree::demo(), backend_favorites: Default::default(), project: project::ProjectNavigation::new(window, cx, forced_colors),
            session_fades: Default::default(), hover_last: None, fold_last: None,
            session_marks_blocked: false, top_inset: 0., oneiron: false, ui_lights: true,
            mounted: true, focus: cx.focus_handle(), bots: Default::default(),
            session_scroll: SmoothScrollHandle::new(ScrollHandle::new()),
            row_menu: None, row_press: None, row_drag: None, sorting: Default::default(),
            settings_scroll: SmoothScrollHandle::new(ScrollHandle::new()),
            display_preferences: Default::default(),
            motion: SidebarMotion::new(SidebarMode::Bots),
            pending: pending_view::PendingView::new(cx), unread: None,
            clock: MotionClock::default(), started: Instant::now(), now: 0.0,
            forced_colors, reduced: false, panel_open: false, running: false }
    }

    /// Start on ordinary conversations instead of the Bot preview.
    pub fn start_in_sessions(&mut self) {
        self.motion = SidebarMotion::new(SidebarMode::Sessions);
    }


    pub(crate) fn project_children(&mut self, children: &crate::child_sessions::ChildSessions, cx: &mut Context<Self>) {
        if self.tree.set_children(children) {
            self.retire_invalid_row_press();
            cx.notify();
        }
    }

    pub(crate) fn set_backend_scope(&mut self, project: &str) {
        if !self.tree.set_backend_scope(project) { return; }
        self.project.retire_press();
        self.retire_missing_chat_request(true, None);
        self.retire_invalid_row_press();
    }

    pub(crate) fn set_pending_alias(&mut self, alias: Option<(&str, &str)>) {
        if self.tree.set_pending_alias(alias) {
            self.retire_missing_chat_request(false, None);
            self.retire_invalid_row_press();
        }
    }

    #[cfg(test)]
    pub fn set_backend_sessions(&mut self, project: &str, sessions: Vec<(String, String)>) {
        self.set_backend_scope(project);
        self.tree.set_backend_sessions(project, sessions);
        self.retire_missing_chat_request(false, None);
        self.retire_invalid_row_press();
    }

    #[cfg(test)]
    pub(crate) fn set_project_catalog(&mut self, catalog: &crate::project_catalog::ProjectCatalog,
        organizations: &std::collections::BTreeMap<String, organizer::SidebarOrganizerProjection>,
    ) -> bool {
        self.apply_project_catalog(catalog, organizations, None)
    }

    pub(crate) fn apply_project_catalog(&mut self, catalog: &crate::project_catalog::ProjectCatalog,
        organizations: &std::collections::BTreeMap<String, organizer::SidebarOrganizerProjection>,
        diff: Option<&crate::project_catalog::CatalogDiff>,
    ) -> bool {
        if !self.tree.apply_project_catalog(catalog, organizations, diff) { return false; }
        self.retire_missing_chat_request(false, Some(catalog));
        self.retire_invalid_row_press();
        true
    }

    fn retire_missing_chat_request(&self, scope_changed: bool, catalog: Option<&crate::project_catalog::ProjectCatalog>) {
        let mut shared = self.shared.borrow_mut();
        let Some(request) = &mut shared.request_chat else { return; };
        let key = &request.key;
        let active = active_chat_route(&self.tree, key);
        let retired = match &request.catalog {
            None => !active || self.tree.session(key).is_none() || scope_changed,
            Some((target, _)) => {
                let active_row_removed = request.route.is_some() && self.tree.backend_project() == Some(target.cwd.as_str())
                    && !active && self.tree.session(key).is_none();
                // A partial directory can omit this row without disproving it.
                // A positive replacement at the same path still retires it.
                active_row_removed || catalog.is_some_and(|catalog| self.tree.catalog_target(key) != Some(target)
                    && (!catalog.projects.iter().any(|p| p.topology_unavailable || p.branches.iter().any(|b| b.unavailable))
                        || catalog.projects.iter().flat_map(|p| &p.branches).flat_map(|b| &b.sessions)
                            .any(|row| row.target.session_path == target.session_path && row.target != *target)))
            }
        };
        if retired { shared.request_chat = None; }
        else if !active { request.route = None; }
    }

    /// Capture identity at activation, after the caller's actual hit/focus checks.
    /// Refresh may update labels or the current highlight before Root runs.
    fn request_session_chat(&mut self, key: &SessionKey) -> bool {
        self.activate_session(key, false)
    }

    fn activate_session(&mut self, key: &SessionKey, extend: bool) -> bool {
        let Some(row) = self.tree.session(key) else { return false; };
        let catalog = self.tree.catalog_target(key).map(|target| (target.clone(), row.name.to_string()));
        let route = active_chat_route(&self.tree, key).then(|| session_route(key));
        if catalog.is_none() && route.is_none() { return false; }
        self.tree.select_row(key.clone(), extend);
        let mut shared = self.shared.borrow_mut();
        shared.request_child = None;
        shared.request_chat = Some(SidebarChatRequest { key: key.clone(), catalog, route, latest: None });
        true
    }

    /// Append recovered `local-draft:<uuid>` routes to the current backend project.
    /// Call after setting the project. Existing rows, focus, selection and folds are
    /// preserved; the host schedules repaint and supplies routes only.
    pub fn merge_backend_local_drafts(&mut self, routes: &[String]) {
        self.tree.merge_backend_local_drafts(routes);
    }

    pub(crate) fn remove_backend_local_drafts(&mut self, cwd: &str, routes: &std::collections::BTreeSet<String>) -> bool {
        if !self.tree.remove_backend_local_drafts(cwd, routes) { return false; }
        self.retire_missing_chat_request(false, None);
        self.project.retire_press();
        self.retire_invalid_row_press();
        true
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

    /// A tentative foreign row has no active route and is still a selection.
    /// Restore the host's actual highlight, including a blank source, until ACK.
    pub(crate) fn matches_backend_selection(&self, route: Option<&str>) -> bool {
        match route {
            None => self.tree.selected().is_none(),
            Some(route) => self.active_session().as_deref() == Some(route),
        }
    }

    /// Highlighted active route in the active worktree (or preview).
    /// Backend chat has its own selection; the highlight does not bind it.
    pub fn active_session(&self) -> Option<String> {
        self.tree.selected().filter(|key| active_chat_route(&self.tree, key)).map(session_route)
    }

    pub(super) fn set_shell_style(&mut self, oneiron: bool, top_inset: f32, cx: &mut Context<Self>) {
        if (self.oneiron, self.top_inset) == (oneiron, top_inset) { return; }
        self.oneiron = oneiron;
        self.top_inset = top_inset;
        cx.notify();
    }

    pub(super) fn set_ui_lights_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.ui_lights == enabled { return; }
        self.ui_lights = enabled;
        if !enabled {
            self.session_fades.retire_corner_lights();
            let mut shared = self.shared.borrow_mut();
            shared.lights.clear();
            // The same tick also serves the group glass and legacy media marks.
            shared.session_hover_tick &= self.session_fades.moving();
        }
        cx.notify();
    }

    pub(super) fn show_sessions(&self) -> bool {
        self.motion.mode() == SidebarMode::Sessions || self.motion.destination() == SidebarMode::Sessions
    }

    fn rail_height(&self, window: &Window) -> f32 {
        (f32::from(window.viewport_size().height) - self.top_inset).max(0.)
    }

    pub(super) fn bot_target(&self) -> bool {
        self.motion.chat_target() == SidebarMode::Bots
    }

    /// Root owns mounting. Retire only sidebar-local visual and focus state;
    /// pending requests, folds, drafts and exact selection survive.
    pub(crate) fn set_mounted(&mut self, mounted: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.mounted == mounted { return; }
        self.mounted = mounted;
        if !mounted {
            self.now = self.clock.advance(self.started.elapsed(), false);
            self.running = false;
            self.hover_last = None;
            self.fold_last = None;
            self.session_fades.clear();
            self.project.retire_feedback();
            self.project.retire_press();
            self.row_press = None;
            self.row_drag = None;
            self.sorting = Default::default();
            self.suspend_scroll();
            self.retire_pending(window, cx);
            if self.focus.contains_focused(window, cx) { window.blur(cx); }
            let mut shared = self.shared.borrow_mut();
            shared.animating = false;
            shared.session_hover_tick = false;
            shared.lights.clear();
            shared.pending_jump = None;
            shared.request_chat = None;
            shared.request_child = None;
        }
        cx.notify();
    }

    pub(super) fn home_recents(&self) -> Vec<(SessionKey, gpui::SharedString)> {
        self.tree.recent().into_iter().map(|row| {
            (row.key.clone(), row.name.clone())
        }).collect()
    }

    pub(super) fn open_home_recent(&mut self, key: &SessionKey, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.tree.recent().iter().any(|row| &row.key == key) { return false; }
        if self.bot_target() && !self.set_navigation_bot_target(false, window, cx) { return false; }
        if !self.request_session_chat(key) { return false; }
        cx.notify();
        true
    }

    /// Local preview route, independent of the visible flight or Settings.
    /// Root reads the backend's actual route directly for workspace sessions.
    pub fn preview_chat_route(&self) -> (bool, String) {
        if self.bot_target() {
            (true, self.bots.preview_route().to_owned())
        } else {
            (false, self.active_session().unwrap_or_default())
        }
    }

    /// Called by the owning Root before it reads `shared.animating`.
    pub fn advance(&mut self, window: &mut Window, reduced_motion: bool, panel_open: bool, marks_blocked: bool, cx: &mut Context<Self>) {
        let visible = self.mounted && window.is_visible();
        let running = visible && window.is_window_active() && !panel_open;
        let changed = self.panel_open != panel_open || self.running != running
            || self.session_marks_blocked != marks_blocked || self.reduced != (reduced_motion || self.forced_colors);
        self.session_marks_blocked = marks_blocked;
        self.now = self.clock.advance(self.started.elapsed(), running);
        self.running = running;
        self.reduced = reduced_motion || self.forced_colors;
        self.panel_open = panel_open;
        self.motion.advance(self.now, self.reduced);
        let flight = self.motion.is_animating();
        for (mode, handle) in [(SidebarMode::Sessions, &self.session_scroll), (SidebarMode::Settings, &self.settings_scroll)] {
            handle.set_animation_enabled(!self.reduced && running && (self.motion.mode() == mode || self.motion.destination() == mode)
                && (mode != SidebarMode::Sessions || !marks_blocked));
        }
        let pending_motion = self.advance_pending(window, cx);
        let list = running && !marks_blocked && self.show_sessions();
        let tool_motion = self.project.advance_feedback(self.now, self.oneiron && list && !self.reduced);
        if self.sorting.enabled && (!self.project.query.is_empty() || self.tree.status_filter_active()
            || !self.session_order_manual() || self.motion.target() != SidebarMode::Sessions) {
            self.set_sorting(false, cx);
        }
        let active = flight || pending_motion || tool_motion;
        let mut shared = self.shared.borrow_mut();
        let hover = list && !self.reduced && shared.session_hover_tick;
        let hover_dt = admitted_delta(&mut self.hover_last, self.now, hover);
        if hover { self.session_fades.advance(hover_dt, false); }
        else if !list || self.reduced { self.session_fades.clear(); }
        let fold = list && self.tree.disclosures_moving();
        let dt = admitted_delta(&mut self.fold_last, self.now, fold && !self.reduced);
        if fold {
            self.sorting.follow_fold();
            self.tree.advance_disclosures(dt, self.reduced);
        }
        shared.animating = running && !self.reduced && (active || (fold && self.tree.disclosures_moving()));
        drop(shared);
        if changed || hover || fold || (running && active) { cx.notify(); }
    }

    fn row_count(&self) -> usize {
        match self.motion.mode() {
            SidebarMode::Bots => 0,
            SidebarMode::Sessions => self.session_row_count(),
            SidebarMode::Settings => self.settings_section_count(),
        }
    }

    fn settings_section_count(&self) -> usize {
        settings_navigation(self.shared.borrow().settings_business).len()
    }

    /// Root checks window, composer and picker first. The flight keeps its latest target.
    pub fn set_settings(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        let target = if open { SidebarMode::Settings } else { self.motion.chat_target() };
        if target == self.motion.target() { return; }
        self.now = self.clock.advance(self.started.elapsed(), self.running);
        self.motion.request(self.now, target, self.row_count());
        self.refresh_flight(window, cx);
    }

    fn chat_pointer_blocked(&mut self, window: &mut Window, cx: &mut Context<Self>, admit: bool) -> bool {
        !self.mounted || self.project_dialog_open()
            || self.project_composing(window, cx, admit)
            || crate::glass_window::RootView::project_action_blocked(&cx.entity(), window, cx, admit)
    }

    /// Chat and Bot share one Dock leaf. Switch its rail with the page;
    /// Settings remembers which rail to restore through SidebarMotion.
    pub(crate) fn set_navigation_bot_target(&mut self, bot: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.bot_target() == bot { return true; }
        if self.panel_open || !window.is_visible() || !window.is_window_active() { return false; }
        self.row_press = None;
        self.row_drag = None;
        self.project.retire_press();
        self.project.retire_feedback();
        self.retire_pending(window, cx);
        self.motion = SidebarMotion::new(if bot { SidebarMode::Bots } else { SidebarMode::Sessions });
        self.refresh_flight(window, cx);
        true
    }

    pub fn suspend_scroll(&self) {
        self.session_scroll.set_animation_enabled(false);
        self.settings_scroll.set_animation_enabled(false);
        self.bots.scroll.set_animation_enabled(false);
    }

    fn refresh_flight(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.hover_last = None;
        self.fold_last = None;
        self.session_fades.clear();
        self.suspend_scroll();
        self.motion.advance(self.now, self.reduced || !self.mounted || self.bot_target());
        self.shared.borrow_mut().animating = self.running && !self.reduced && self.motion.is_animating();
        cx.notify(); window.refresh();
    }
}

#[cfg(test)]
mod root_sidebar_focus_admission_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn latest_click_survives_reprojection_until_the_exact_row_is_replaced() {
        use crate::project_catalog::{CatalogBranch, CatalogProject, CatalogSession, ProjectCatalog};
        use gpui::WindowOptions;

        const CWD: &str = "/fixture";
        const OTHER: &str = "/fixture/linked";
        const A: &str = "session:/fixture/a.jsonl\0a";
        const B_PATH: &str = "/fixture/b.jsonl";
        const C_PATH: &str = "/fixture/c.jsonl";
        let mut catalog = ProjectCatalog { standalone: Default::default(), projects: vec![CatalogProject { cwd: CWD.into(), name: "Project".into(),
            topology_unavailable: false, branches: vec![CatalogBranch { cwd: OTHER.into(), name: "linked".into(), git_branch: true,
                unavailable: false, sessions: [(B_PATH, "b"), (C_PATH, "c")].into_iter().map(|(path, id)| CatalogSession {
                    target: ConversationTarget { cwd: OTHER.into(), session_path: Some(path.into()), session_id: Some(id.into()) },
                    route: crate::backend_chat::session_route(path, id), registered: false,
                    label: "Shared title".into(), mtime: None, tokens: None,
                }).collect() }] }] };
        let key = |path, id| SessionKey::Backend { project: Rc::from(OTHER), route: Rc::from(format!("session:{path}\0{id}")) };
        gpui_platform::headless().run(move |cx| {
            gpui_base::init(cx);
            let win = cx.open_window(WindowOptions::default(), |window, cx|
                cx.new(|cx| SidebarView::new(window, cx, Default::default(), false))).unwrap();
            win.update(cx, |view, _, _| {
                view.set_backend_sessions(CWD, vec![(A.into(), "Source".into())]);
                view.set_project_catalog(&catalog, &Default::default());
                // Exercise the post-input capture in a Sidebar-only fixture.
                assert!(view.request_session_chat(&key(B_PATH, "b")));
                let old_c = key(C_PATH, "c");
                let mut unread = footer_unread::UnreadSessions::default();
                unread.observe(&serde_json::json!({"entries":[{
                    "sessionPath":C_PATH, "sessionId":"c", "cwd":OTHER, "generation":9
                }]}));
                view.unread = unread.summary();
                assert!(!view.open_completion(C_PATH, 8));
                assert!(view.open_completion(C_PATH, 9));
                assert_eq!(view.shared.borrow().request_chat.as_ref().unwrap().latest.as_ref(),
                    Some(&catalog.projects[0].branches[0].sessions[1].target));
                assert!(view.active_session().is_none()); // Foreign click has no legacy route.
                let target = catalog.projects[0].branches[0].sessions[1].target.clone();
                view.select_backend_route(Some(A));
                let pressed_row = view.tree.rows().into_iter().find(|row|
                    matches!(row, tree::Row::Session { key, .. } if key == &old_c)).unwrap();
                view.row_press = Some((pressed_row, gpui::point(gpui::px(10.), gpui::px(10.))));
                catalog.projects[0].branches[0].sessions[1].label = "Renamed".into();
                view.set_project_catalog(&catalog, &Default::default());
                assert!(view.row_press.is_some());
                let captured = view.shared.borrow().request_chat.clone().unwrap();
                assert!(captured.route.is_none());
                assert_eq!(captured.catalog, Some((target, "Shared title".into())));
                // A partial result gives no negative evidence. A new SDK ID at
                // the same path does, even with the same label.
                let branch = &mut catalog.projects[0].branches[0];
                let mut c = branch.sessions.pop().unwrap();
                branch.unavailable = true;
                view.set_project_catalog(&catalog, &Default::default());
                assert!(view.shared.borrow().request_chat.is_some());
                c.target.session_id = Some("replacement".into());
                c.route = crate::backend_chat::session_route(C_PATH, "replacement");
                let replacement = c.target.clone();
                catalog.projects[0].branches[0].sessions.push(c);
                view.set_project_catalog(&catalog, &Default::default());
                assert!(view.shared.borrow().request_chat.is_none());
                assert!(view.row_press.is_none());
                assert!(!view.open_completion(C_PATH, 9));
                assert!(!view.request_session_chat(&old_c));

                let replacement_key = key(C_PATH, "replacement");
                let row = view.tree.rows().into_iter().find(|row|
                    matches!(row, tree::Row::Session { key, .. } if key == &replacement_key)).unwrap();
                assert!(view.row_is_action_target(&row));
                assert!(view.request_session_chat(&replacement_key));
                assert_eq!(view.shared.borrow().request_chat.as_ref().unwrap().catalog,
                    Some((replacement, "Renamed".into())));
                let branch = &mut catalog.projects[0].branches[0];
                branch.sessions.pop();
                branch.unavailable = false;
                view.set_project_catalog(&catalog, &Default::default());
                assert!(view.shared.borrow().request_chat.is_none());
                assert!(!view.row_is_action_target(&row));
                assert!(!view.request_session_chat(&replacement_key));

                // The saved index and unread jump both retain the original UUID route.
                let draft = "local-draft:12345678-1234-4abc-8def-1234567890ab";
                let branch = &mut catalog.projects[0].branches[0];
                let mut saved = branch.sessions[0].clone();
                saved.target.session_path = Some(C_PATH.into());
                saved.target.session_id = Some("c".into());
                saved.route = draft.into();
                branch.sessions.push(saved);
                view.set_project_catalog(&catalog, &Default::default());
                view.set_backend_scope(OTHER);
                assert!(view.open_completion(C_PATH, 9));
                assert_eq!(view.shared.borrow().request_chat.as_ref().unwrap().route.as_deref(), Some(draft));
            }).unwrap();
            cx.to_async().spawn(async |cx| cx.update(|cx| cx.quit())).detach();
        });
    }

    #[test]
    fn footer_layout_preserves_scroll_clearance_and_separates_pending() {
        for height in [0., 100., 240., 800.] {
            let layout = super::FooterLayout::new(height);
            assert!(layout.content_top <= layout.content_bottom);
            assert!(layout.content_bottom <= layout.footer_top());
            assert!(layout.footer_top() + layout.footer_height <= height);
        }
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
        assert!(matches!(tree.rows().last(), Some(Row::Session { key: current, name, .. })
            if current == &key && &**name == "新标题"));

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
    fn settings_navigation_orders_all_business_pages_without_changing_indices() {
        let local = super::settings_navigation(false);
        assert_eq!(local.iter().map(|&(section, _)| section).collect::<Vec<_>>(), [0, 1, 2]);
        assert!(local.iter().all(|&(_, group)| group.is_none()));
        let business = super::settings_navigation(true);
        let mut sections = business.iter().map(|&(section, _)| section).collect::<Vec<_>>();
        assert_eq!(sections.last(), Some(&2));
        sections.sort_unstable();
        assert_eq!(sections, (0..super::SECTIONS.len() + super::BUSINESS_SECTIONS.len()).collect::<Vec<_>>());
        assert_eq!(business.iter().filter(|&&(_, group)| group.is_some()).count(), 4);
        // Motion uses the display ordinal; button identity and host requests use section.
        for (visible, &(section, _)) in business.iter().enumerate() {
            assert_eq!(business[visible].0, super::destination_section(super::section_destination(section).unwrap()));
        }
        assert_eq!([3, 4, 5, 6, 7].map(super::section_title), ["模型", "工具与能力", "插件", "使用总览", "提供商"]);
    }

    #[test]
    fn settings_selection_moves_one_raised_face_and_retires_on_close() {
        use super::*;
        use crate::controls::content_glass::{Frame, SurfaceLevel, collect};
        struct Host(gpui::Entity<SidebarView>, Frame);
        impl Render for Host {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                collect(self.0.clone(), self.1.clone(), true)
            }
        }
        gpui_platform::headless().run(|cx| {
            gpui_base::init(cx);
            let frame = Frame::default();
            let win = cx.open_window(gpui::WindowOptions::default(), |window, cx| {
                let view = cx.new(|cx| SidebarView::new(window, cx, Default::default(), false));
                cx.new(|_| Host(view, frame.clone()))
            }).unwrap();
            let mut previous = None;
            for section in [Some(0), Some(1), None] {
                win.update(cx, |host, window, cx| host.0.update(cx, |view, cx| {
                    view.shared.borrow_mut().section = section.unwrap_or_default();
                    view.set_settings(section.is_some(), window, cx);
                    view.advance(window, true, false, false, cx);
                    cx.notify();
                })).unwrap();
                cx.update_window(win.into(), |_, window, cx| { window.refresh(); window.draw(cx).clear(cx); }).unwrap();
                let rows: Vec<_> = frame.borrow().surfaces.iter().filter_map(|(patch, level)|
                    (*level == SurfaceLevel::Raised && patch.surface.corner_radius == 11.).then_some(patch.surface.y)).collect();
                assert_eq!(rows.len(), usize::from(section.is_some()));
                if let Some(&y) = rows.first() {
                    if let Some(old) = previous { assert!(y > old); }
                    previous = Some(y);
                }
            }
            cx.to_async().spawn(async |cx| cx.update(|cx| cx.quit())).detach();
        });
    }

    #[test]
    fn settings_sections_have_stable_titles() {
        assert_eq!([0, 1, 2].map(super::section_title), ["通用", "外观", "关于"]);
        assert_eq!(super::section_title(usize::MAX), "通用");
        assert_eq!([0, 1, 2].map(super::section_destination), [
            Some(super::Destination::General), Some(super::Destination::Appearance), Some(super::Destination::About),
        ]);
        assert_eq!(super::section_destination(usize::MAX), None);
        for section in 0..super::SECTIONS.len() {
            assert_eq!(super::destination_section(super::section_destination(section).unwrap()), section);
        }
        for (index, (title, destination)) in super::BUSINESS_SECTIONS.into_iter().enumerate() {
            let section = super::SECTIONS.len() + index;
            assert_eq!(super::section_title(section), title);
            assert_eq!(super::section_destination(section), Some(destination));
            assert_eq!(super::destination_section(destination), section);
        }
    }
}

impl Render for SidebarView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = div().id("sidebar-view");
        if !self.mounted { return root; }
        if let Some(glass) = crate::glass_window::RootView::selected_session_glass(&cx.entity(), window, cx) { glass.set(None); }
        let width = WIDE.min((f32::from(window.viewport_size().width) - 250.).max(MIN_WIDTH));
        let shared = self.shared.clone();
        let fades = self.session_fades.clone();
        let cards = crate::glass_window::RootView::session_card_glass(&cx.entity(), window, cx);
        // Reset even when the list is empty, fully clipped or replaced by another rail.
        let row_prepaint = canvas(move |_, _, _| {
            if let Some(cards) = &cards { cards.borrow_mut().clear(); }
            fades.begin_prepaint();
            // Only measured, admitted rows republish lights and re-arm the tick.
            let mut shared = shared.borrow_mut();
            shared.lights.clear();
            shared.footer_cover = None;
            shared.session_hover_tick = false;
        }, |_, _, _, _| {}).absolute().inset_0().size_full();
        let root = root.track_focus(&self.focus).tab_stop(false).relative().h_full().flex_shrink_0().overflow_hidden()
            .child(row_prepaint);
        if self.motion.mode() == SidebarMode::Bots {
            let width = width.min(320.);
            return root.w(px(width)).pt(px(self.top_inset)).child(self.bot_rail(width, window, cx));
        }
        let height = self.rail_height(window);
        let extent = [width.max(WIDE), height.max(300.0)];
        let forced = self.forced_colors;
        let layout = FooterLayout::new(height);
        let reveal = self.pending.reveal(self.now, layout.footer_top());
        let inset = px(self.top_inset);
        let pending = self.render_pending(layout, width, height, reveal, window, cx)
            .map(|panel| panel.top(inset));
        // Only the tail scrolls out of the way. The viewport continues behind the footer.
        let session_bottom = if pending.is_some() { height } else { layout.content_bottom };
        let tail = if pending.is_some() { height - layout.footer_top() + reveal } else { 0. };
        let session_content = (self.show_sessions() && session_bottom > layout.content_top)
            .then(|| self.render_session_list(width, extent, tail, window, cx));
        if session_content.is_none() { self.row_press = None; }
        let drag = self.drag_layer(window, cx);
        let top = inset + px(layout.content_top);
        let region = |bottom: f32, behind: gpui::Pixels| div().absolute().left_0().right_0().top(top - behind)
            .h(px(bottom - layout.content_top) + behind);
        let session = session_content.map(|content| {
            // Move the whole initial gap inside the scroll range. Keep the same
            // first-row position, maximum offset and floating footer seat.
            let behind = if self.oneiron && !forced && inset > px(0.) { top } else { px(0.) };
            let cancel = self.session_scroll.clone();
            region(session_bottom, behind).capture_key_down(move |_: &KeyDownEvent, _, _| cancel.cancel())
                .child(self.session_scroll.vertical_viewport("sidebar-sessions-scroll", !self.running || self.session_marks_blocked)
                    .size_full().child(content.pt(behind)))
        });
        let show_settings = self.motion.mode() == SidebarMode::Settings || self.motion.destination() == SidebarMode::Settings;
        let section = self.shared.borrow().section;
        let mut choices = div().text_color(rgb(if forced { 0xffffff } else { 0xd3c7be })).flex().flex_col().w_full().px(px(12.)).pb(px(20.)).gap(px(4.));
        let searching = !self.settings_query.is_empty();
        let navigation = if show_settings {
            settings_search::results(self.shared.borrow().settings_business, &self.settings_query)
        } else { Vec::new() };
        let count = navigation.len();
        if show_settings && count == 0 { choices = choices.child(div().p_3().child("无匹配设置")); }
        for (visible_index, &(index, group, label)) in navigation.iter().enumerate() {
            let title = if searching { format!("{} · {label}", section_title(index)) } else { label.to_owned() };
            let pose = self.motion.pose(SidebarMode::Settings, visible_index, count, extent);
            if let Some(group) = group {
                choices = choices.child(div().relative().left(px(pose.offset[0])).top(px(pose.offset[1]))
                    .w_full().flex_shrink_0().pt(px(if visible_index == 0 { 4. } else { 18. })).pb(px(6.)).pl(px(14.))
                    .text_size(px(17.)).font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(rgb(if forced { 0xffffff } else { 0xc6baac }))
                    .opacity(pose.opacity).child(group));
            }
            let selected = !searching && index == section;
            let enabled = show_settings && self.running && pose.opacity > 0. && !self.panel_open;
            let palette = if forced { crate::theme::NativePalette::Contrast } else { crate::theme::NativePalette::DivisionDark };
            let ink = rgb(if forced { 0xffffff } else if selected { crate::theme::SIGNAL_ORANGE } else { crate::theme::WHITE });
            let id: gpui::ElementId = if searching { format!("settings-hit-{visible_index}-{title}").into() }
                else { ("settings-section", index).into() };
            let button = Button::new(id.clone()).relative().left(px(pose.offset[0])).top(px(pose.offset[1]))
                .w_full().min_w(px(0.)).h(px(46.)).flex_shrink_0().px(px(14.)).rounded(px(11.))
                .border_0().justify_start().text_size(px(20.)).text_color(ink)
                .opacity(pose.opacity).whitespace_nowrap()
                .when(selected, |b| b.font_weight(gpui::FontWeight::SEMIBOLD))
                .disabled(!enabled).focus_visible(|s| s.border_2().border_color(rgb(0xffffff)));
            use crate::controls::content_glass::selection_card;
            choices = choices.child(crate::p4_models::panel_style::glass_feedback(
                button, id, u64::from(show_settings), enabled, selected && pose.opacity > 0., palette,
                |lift| selection_card(11., lift, false).into_any_element(), window, cx,
            )
                .aria_selected(selected).accessibility_label(if selected { format!("{title}，已选中") } else { title.to_owned() })
                .map(crate::p4_models::panel_style::Projected)
                .on_click(cx.listener(move |this, _, window, cx| {
                    if this.panel_open || (this.motion.mode() != SidebarMode::Settings && this.motion.destination() != SidebarMode::Settings) { return; }
                    this.shared.borrow_mut().settings_section_request = Some(index);
                    cx.notify(); window.refresh();
                })).child(div().flex_1().min_w_0().truncate().text_left().child(title))
                .when(selected, |b| b.child(div().flex_none().text_size(px(18.)).child("›"))));
        }
        let settings = show_settings.then(|| {
            let palette = if forced { crate::theme::NativePalette::Contrast } else { crate::theme::NativePalette::DivisionDark };
            let cancel = self.settings_scroll.clone();
            region(layout.content_bottom, px(0.)).flex().flex_col().gap_2()
                .child(div().px_3().flex_none().child(crate::p4_models::panel_style::input(&self.settings_search, palette, cx)))
                .capture_key_down(move |_: &KeyDownEvent, _, _| cancel.cancel())
                .child(self.settings_scroll.vertical_viewport("sidebar-settings-scroll", !self.running)
                    .flex_1().min_h_0().w_full().child(choices))
        });
        // Only the scrolling list belongs to the unread glass. The trigger,
        // expanded rows and their labels are sharp foreground on both faces.
        let replay = self.oneiron && !forced && pending.is_some() && session.is_some();
        let marker = |end| {
            let shared = self.shared.clone();
            canvas(|_, _, _| (), move |_, _, window, _| {
                if let Some(bounds) = shared.borrow().footer_cover {
                    gpui_wgpu::paint_sidebar_glass_barrier(window, bounds.dilate(px(8.)), end);
                }
            }).absolute().inset_0().size_full()
        };
        root.w(px(width))
            .children(replay.then(|| marker(false)))
            .children(session)
            .children(replay.then(|| marker(true)))
            .children(settings)
            .child(drag)
            .children(pending)
    }
}
