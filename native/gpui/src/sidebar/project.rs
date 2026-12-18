//! Ordinary-session tools. Search and new drafts are local in both modes.
use std::{cell::{Cell, RefCell}, rc::Rc};
use pion_ui::animation::ScalarTransition;
use gpui::{App, Context, Div, ElementId, Entity, EntityInputHandler, Focusable, Role, SharedString, Subscription, Window, div, prelude::*, px, rgb, rgba};
use gpui_base::{Button, input::{Input, InputAccessibility, InputEditorStyle, InputEvent, InputState}};

mod dialogs;
pub(super) mod visible_action;
use visible_action::ClipAction;
use crate::controls::{ControlIcon, content_glass::{SurfaceLevel, surface}, paint_icon, primary_activation};
use crate::theme::{GRAPHITE, SIGNAL_ORANGE, WHITE};

use super::{NewDraftIntent, SidebarView, session_route, tree::{Row, Session, SessionFilter, SessionKey, SessionSort}};

const SEARCH_LABEL: &str = "搜索会话";
const ROW: f32 = 30.;
const SEARCH_RADIUS: f32 = 5.;
const ARCHIVE_COUNT_RADIUS: f32 = 8.;
const TOOL_INK: u32 = 0xdcdcdc;
const TOOL_MUTED: u32 = 0xbdbdbd;
const TOOL_GAP: f32 = 6.;
const FILTERS: [(SessionFilter, &str); 3] = [
    (SessionFilter::All, "全部"), (SessionFilter::Running, "运行中"), (SessionFilter::Idle, "空闲"),
];
const SORTS: [(SessionSort, &str); 6] = [
    (SessionSort::Manual, "手动顺序"), (SessionSort::Recent, "最近更新"),
    (SessionSort::Oldest, "最早更新"), (SessionSort::RunningFirst, "运行优先"),
    (SessionSort::MostTokens, "Token 从多到少"), (SessionSort::FewestTokens, "Token 从少到多"),
];
// New, capabilities, archive, search, favorites heading and empty row.
#[cfg(test)]
pub(super) const INITIAL_HEIGHT: f32 = 6. * ROW;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Browse { Skills, Archive }

pub(super) struct ProjectNavigation {
    input: Entity<InputState>,
    warm_search: bool,
    saw_preedit: bool,
    armed: Option<gpui::Point<gpui::Pixels>>,
    #[cfg(test)]
    pub(super) headless_row_actions: bool,
    pub(super) query: String,
    list_controls_open: bool,
    pub(super) catalog_notice: Option<&'static str>,
    catalog_refresh_enabled: bool,
    catalog_refresh_requested: bool,
    pub(super) task_history: Option<crate::glass_window::RowTaskHistory>,
    pub(super) task_history_available: bool,
    pub(super) row_owner: Option<(u64, String)>,
    pub(super) row_selected_owner: Option<(u64, pion_native_dev::conversation_state::ConversationTarget)>,
    modal: dialogs::ProjectDialogs,
    triggers: [gpui::FocusHandle; 2],
    picker_trigger: gpui::FocusHandle,
    picker_press: Option<gpui::Point<gpui::Pixels>>,
    pub(super) favorites_open: bool,
    tool_feedback: RefCell<Vec<ToolFade>>,
    _observe: Subscription,
    _events: Subscription,
}

struct ToolFade {
    id: ElementId,
    fade: ScalarTransition,
    shown: f32,
    hovered: bool,
    measured: bool,
    visible: Option<Rc<Cell<bool>>>,
}

impl ProjectNavigation {
    pub(super) fn advance_feedback(&self, now: f64, enabled: bool) -> bool {
        // The existing sidebar tick admits Oneiron. Media tools request
        // frames from their visible prepaint slot below.
        if !self.warm_search { return false; }
        let mut fades = self.tool_feedback.borrow_mut();
        if !enabled { fades.clear(); return false; }
        fades.retain(|item| item.measured && (item.hovered || item.shown > 0.));
        fades.iter_mut().any(|item| item.fade.active(now) || item.shown != (if item.hovered { 1. } else { 0. }))
    }

    pub(super) fn begin_tools(&self) {
        self.tool_feedback.borrow_mut().iter_mut().for_each(|item| item.measured = false);
    }

    pub(super) fn finish_tools(&self) { self.tool_feedback.borrow_mut().retain(|item| item.measured); }

    pub(super) fn retire_feedback(&self) { self.tool_feedback.borrow_mut().clear(); }

    // Directory/tool ownership changes do not retire a press on a surviving tree row.
    pub(super) fn retire_press(&mut self) { self.armed = None; self.picker_press = None; }

    pub(super) fn new(window: &mut Window, cx: &mut Context<SidebarView>, forced: bool) -> Self {
        let input = cx.new(|cx| {
            let mut state = InputState::new(window, cx).placeholder(SEARCH_LABEL);
            state.set_editor_style(search_editor_style(forced, false));
            state.set_accessibility(InputAccessibility::new(Some(Role::TextInput)).with_label(Some(SEARCH_LABEL.into())));
            state
        });
        let observe = cx.observe_in(&input, window, |view, input, window, cx| {
            let marked = input.update(cx, |editor, cx| editor.marked_text_range(window, cx).is_some());
            view.project.saw_preedit = marked;
        });
        let events = cx.subscribe_in(&input, window, |view, input, event: &InputEvent, window, cx| {
            if !matches!(event, InputEvent::Change) { return; }
            let query = input.read(cx).value().trim().to_lowercase();
            if view.project.query != query {
                view.project.query = query;
                view.session_scroll.cancel();
                cx.notify();
                window.refresh();
            }
        });
        Self { input, warm_search: false, saw_preedit: false, armed: None, query: String::new(),
            #[cfg(test)] headless_row_actions: false,
            list_controls_open: false, catalog_notice: None, catalog_refresh_enabled: false, catalog_refresh_requested: false,
            task_history: None, task_history_available: false,
            row_owner: None, row_selected_owner: None,
            modal: Default::default(), triggers: std::array::from_fn(|_| cx.focus_handle()),
            picker_trigger: cx.focus_handle(), picker_press: None, favorites_open: true, tool_feedback: Default::default(),
            _observe: observe, _events: events }
    }
}

impl SidebarView {
    /// Publish display state without touching the tree, archive or selection.
    pub(crate) fn sync_project_catalog_notice(&mut self, status: Option<&'static str>, enabled: bool) -> bool {
        if (self.project.catalog_notice, self.project.catalog_refresh_enabled) == (status, enabled) { return false; }
        self.project.catalog_notice = status;
        self.project.catalog_refresh_enabled = enabled;
        if !enabled { self.project.catalog_refresh_requested = false; }
        true
    }

    /// Consume the explicit activation once; status changes never request a read.
    pub(crate) fn take_project_catalog_refresh(&mut self) -> bool {
        std::mem::take(&mut self.project.catalog_refresh_requested)
    }

    pub(crate) fn project_input_focused(&self, window: &Window, cx: &App) -> bool {
        self.project.input.read(cx).focus_handle(cx).is_focused(window) || self.focused_search(window, cx).is_some()
    }

    fn focused_search(&self, window: &Window, cx: &App) -> Option<&Entity<InputState>> {
        std::iter::once(&self.settings_search).chain(self.bots.search()).find(|input| input.focus_handle(cx).is_focused(window))
    }

    /// Read the focused input's current marked text for this gesture.
    pub(crate) fn project_composing(&mut self, window: &mut Window, cx: &mut Context<Self>, _admit: bool) -> bool {
        if let Some(search) = self.focused_search(window, cx) {
            return search.update(cx, |input, cx| input.marked_text_range(window, cx).is_some());
        }
        let focused = self.project.input.focus_handle(cx).is_focused(window);
        let marked = focused && self.project.input.update(cx, |input, cx| input.marked_text_range(window, cx).is_some());
        self.project.saw_preedit = marked;
        marked
    }

    pub(super) fn guard_project_press(&mut self, event: &gpui::MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let allowed = event.button == gpui::MouseButton::Left && self.row_activation_allowed(window, cx);
        self.project.armed = allowed.then_some(event.position);
        self.row_press = None;
        if !allowed { window.prevent_default(); cx.stop_propagation(); }
    }

    pub(super) fn row_window_presented(&self, window: &Window) -> bool {
        #[cfg(test)]
        if self.project.headless_row_actions { return true; }
        window.is_visible() && window.is_window_active()
    }

    pub(super) fn row_activation_allowed(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.session_rows_enabled() || !self.row_window_presented(window)
            || self.project_dialog_open() { return false; }
        // The headless sidebar fixture has no workspace Root or Composer.
        #[cfg(test)]
        let has_workspace = !self.project.headless_row_actions;
        #[cfg(not(test))]
        let has_workspace = true;
        !(has_workspace && crate::glass_window::RootView::project_action_blocked(&cx.entity(), window, cx, true))
            && !self.project_composing(window, cx, true)
    }

    pub(super) fn guard_row_press(&mut self, row: &Row, event: &gpui::MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.project.retire_press();
        let allowed = event.button == gpui::MouseButton::Left
            && self.row_activation_allowed(window, cx) && self.row_is_action_target(row);
        self.row_press = allowed.then(|| (row.clone(), event.position));
        self.begin_row_hold(window, cx);
        if !allowed { window.prevent_default(); cx.stop_propagation(); }
    }

    pub(super) fn project_activate_row(&mut self, row: &Row, visible: gpui::Bounds<gpui::Pixels>, event: &gpui::ClickEvent,
        window: &mut Window, cx: &mut Context<Self>) -> bool {
        let pressed = self.row_press.take();
        let matches_press = match event {
            gpui::ClickEvent::Mouse(e) => pressed.is_some_and(|(key, position)| key.same_target(row)
                && position == e.down.position && visible.contains(&position) && visible.contains(&e.up.position)),
            _ => true,
        };
        primary_activation(event) && matches_press && self.row_activation_allowed(window, cx) && self.row_is_action_target(row)
    }

    pub(super) fn project_activate(&mut self, event:&gpui::ClickEvent,window:&mut Window,cx:&mut Context<Self>)->bool {
        let press=self.project.armed.take();
        primary_activation(event) && !matches!(event, gpui::ClickEvent::Mouse(e) if press != Some(e.down.position))
            && self.row_activation_allowed(window, cx)
    }

    fn warm_project_tools(&self) -> bool { self.oneiron && !self.forced_colors }

    // Picker retains its own press and activation path.
    fn project_control(&self, id: ElementId, enabled: bool, cx: &mut Context<Self>) -> Button {
        let forced = self.forced_colors;
        let oneiron = self.oneiron;
        let warm = self.warm_project_tools();
        let animated = !forced && !self.reduced && enabled && self.running;
        let mut shown = 0.;
        let mut media_feedback = None;
        if animated {
            if let Some(item) = self.project.tool_feedback.borrow_mut().iter_mut().find(|item|
                item.id == id && item.visible.as_ref().is_none_or(|v| v.get())) {
                item.measured = true;
                item.shown = item.fade.sample(self.now);
                shown = item.shown;
                media_feedback = item.visible.clone().map(|visible| (visible, item.fade.active(self.now)));
                if !oneiron && !item.hovered && shown == 0. { item.measured = false; }
            }
        }
        let color = rgb(if forced { 0xffffff } else if warm { TOOL_INK } else { 0xe8f4f5 });
        Button::new(id.clone()).h(px(ROW)).min_w(px(0.)).rounded(px(5.))
            .px(px(6.)).text_size(px(14.)).justify_start().items_center()
            .when(warm, |b| b.text_size(px(14.)).rounded(px(8.)).px(px(8.)).border_0()
                .relative().child(crate::controls::content_glass::selection_card(8., shown, false)))
            .text_color(color)
            .when(!oneiron && shown > 0., |b| b.relative().child(crate::controls::content_glass::selection_card(5., shown, false)))
            .when_some(media_feedback, |b, (visible, animating)| {
                // A clipped Button skips prepaint. Visible fades refresh the
                // existing host clock, with no frame demand once settled.
                visible.set(false);
                b.relative().child(gpui::canvas(move |bounds, window, _| {
                    let admitted = !window.content_mask().bounds.intersect(&bounds).is_empty();
                    visible.set(admitted);
                    if admitted && animating {
                        window.on_next_frame(|window, _| {
                            if window.is_visible() && window.is_window_active() { window.refresh(); }
                        });
                    }
                }, |_, _, _, _| {}).absolute().inset_0().size_full())
            })
            .when(forced, |b| b.hover(|s| s.bg(rgba(0xffffff30))))
            .when(self.reduced && enabled && !forced, |b| b.hover(|s| s.underline()))
            .when(animated, |b| b.on_hover(cx.listener(move |this, over: &bool, window, cx| {
                if this.oneiron != oneiron || this.reduced || !this.running || !this.session_rows_enabled() { return; }
                this.now = this.clock.advance(this.started.elapsed(), this.running);
                let mut slots = this.project.tool_feedback.borrow_mut();
                let index = if let Some(index) = slots.iter().position(|item| item.id == id) { index }
                    else if *over {
                        if slots.len() == 4 { slots.remove(0); }
                        slots.push(ToolFade { id: id.clone(), fade: Default::default(), shown: 0., hovered: false,
                            measured: true, visible: (!oneiron).then(|| Rc::new(Cell::new(true))) });
                        slots.len() - 1
                    } else { return; };
                let item = &mut slots[index];
                if item.hovered == *over { return; }
                item.hovered = *over;
                item.fade = ScalarTransition::new(item.shown);
                item.fade.retarget(this.now, if *over { 1. } else { 0. }, if *over { 0.16 } else { 0.085 });
                drop(slots);
                cx.notify(); window.refresh();
            })))
            .focus_visible(|style| style.underline())
            .disabled(!enabled)
    }

    fn project_button(
        &self, id: impl Into<ElementId>, label: impl Into<SharedString>, enabled: bool,
        cx: &mut Context<Self>, action: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Button {
        self.project_click(id, label, enabled, cx, move |this, _, window, cx| action(this, window, cx))
            .capture_any_mouse_down(cx.listener(Self::guard_project_press))
    }

    fn project_click(
        &self, id: impl Into<ElementId>, label: impl Into<SharedString>, enabled: bool,
        cx: &mut Context<Self>, action: impl Fn(&mut Self, &gpui::ClickEvent, &mut Window, &mut Context<Self>) + 'static,
    ) -> Button {
        let backend = self.tree.is_backend();
        let label: SharedString = label.into();
        self.project_control(id.into(), enabled, cx).accessibility_label(label)
            .on_click(cx.listener(move |this, event, window, cx| {
                if this.tree.is_backend() != backend || !this.session_rows_enabled()
                    || !this.project_activate(event,window,cx) { return; }
                this.session_scroll.cancel();
                action(this, event, window, cx);
                cx.notify();
                window.refresh();
            }))
    }

    /// Publish a replacement metadata snapshot for the already adopted catalog.
    /// The caller fences connection/cwd/list revision and resolves exact routes.
    #[cfg(test)]
    pub(crate) fn project_session_facts(&mut self, cwd: &str,
        facts: impl IntoIterator<Item = (String, Option<bool>, Option<f64>, Option<u64>)>,
    ) -> bool {
        let changed = self.tree.set_session_facts(cwd, facts);
        if changed && (self.tree.status_filter_active() || !self.session_order_manual()) {
            self.retire_invalid_row_press();
            self.session_scroll.cancel();
        }
        changed
    }

    pub(crate) fn session_order_manual(&self) -> bool { self.tree.sort() == SessionSort::Manual }

    pub(crate) fn project_row_menu_sources(&mut self, epoch: Option<u64>, cwd: &str,
        selected: Option<(u64, pion_native_dev::conversation_state::ConversationTarget)>,
    ) -> bool {
        let owner = epoch.map(|epoch| (epoch, cwd.to_owned()));
        let changed = self.project.row_owner != owner || self.project.row_selected_owner != selected;
        self.project.row_owner = owner;
        self.project.row_selected_owner = selected;
        changed
    }

    pub(crate) fn set_row_task_history_available(&mut self, available: bool) -> bool {
        if !available { self.project.task_history = None; }
        std::mem::replace(&mut self.project.task_history_available, available) != available
    }

    /// Only explicit menu activation publishes a receipt for Root to consume.
    pub(crate) fn take_row_task_history(&mut self) -> Option<crate::glass_window::RowTaskHistory> {
        self.project.task_history.take()
    }

    pub(crate) fn row_task_history_path_visible(&self, cwd: &str, path: &str) -> bool {
        self.tree.backend_project() == Some(cwd) && !self.tree.backend_path_archived(cwd, path)
    }


    fn project_picker_button(&self, enabled: bool, cx: &mut Context<Self>) -> Button {
        use crate::glass_window::project_picker::OpenProjectPicker;
        let label = "管理项目";
        let picker = if self.warm_project_tools() {
            self.project_control("project-picker-open".into(), enabled, cx)
                .accessibility_label(label).child(label)
        } else {
            let palette = if self.forced_colors { crate::theme::NativePalette::Contrast } else { Default::default() };
            crate::workbench_controls::button("project-picker-open", label, palette).h(px(ROW)).disabled(!enabled)
        };
        picker.w_full().whitespace_nowrap().track_focus(&self.project.picker_trigger)
            .capture_any_mouse_down(cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                let allowed = event.button == gpui::MouseButton::Left && !this.project_dialog_open()
                    && !crate::glass_window::RootView::project_action_blocked(&cx.entity(), window, cx, true)
                    && !this.project_composing(window, cx, true);
                this.project.picker_press = allowed.then_some(event.position);
                if !allowed { window.prevent_default(); cx.stop_propagation(); }
            }))
            .on_click(cx.listener(|this, event, window, cx| {
                let press = this.project.picker_press.take();
                if this.tree.is_backend() && !this.project_dialog_open() && primary_activation(event)
                    && !matches!(event, gpui::ClickEvent::Mouse(e) if press != Some(e.down.position))
                    && !crate::glass_window::RootView::project_action_blocked(&cx.entity(), window, cx, true)
                    && !this.project_composing(window, cx, true) {
                    cx.emit(OpenProjectPicker(this.project.picker_trigger.clone()));
                }
            }))
    }

    /// Shared by the existing sidebar button and the verified /new intent.
    pub(crate) fn create_project_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(key) = self.tree.new_draft() else { return false; };
        let input = self.project.input.clone();
        if !input.read(cx).value().is_empty() {
            input.update(cx, |editor, cx| editor.set_value("", window, cx));
            self.project.query.clear();
        }
        if let Some(cwd) = self.tree.backend_project().map(str::to_owned) {
            self.select_session_row(&key);
            {
                let mut shared = self.shared.borrow_mut();
                shared.request_chat = None;
                shared.request_child = None;
            }
            cx.emit(NewDraftIntent { cwd, route: session_route(&key) });
        } else {
            self.request_session_chat(&key);
        }
        cx.notify();
        true
    }

    pub(super) fn group_actions(&self, row: &Row, width: f32, enabled: bool, cx: &mut Context<Self>) -> Option<(Div, f32)> {
        use super::{CreateIntent, CreateKind::*};
        use super::tree::NodeKey;
        let Row::Group { key, name, .. } = row else { return None; };
        let (cwd, project) = match key {
            NodeKey::BackendProject(cwd) => (cwd, true),
            NodeKey::BackendBranch(cwd) => (cwd, false),
            _ => return None,
        };
        let side = if width < 200. { 20. } else { 30. };
        let mut actions = div().flex().items_center().gap(px(3.));
        for (kind, mark, title) in [(Session, Mark::New, "新建会话"), (Folder, Mark::Folder, "新建文件夹"),
            (Branch, Mark::Branch, "新建分支")] {
            if kind == Branch && !project { continue; }
            let row = row.clone();
            let cwd = cwd.to_string();
            let button = self.project_button(SharedString::from(format!("create-{project}-{title}-{cwd}")),
                format!("在 {name} 中{title}"), enabled && self.tree.can_new_draft(), cx,
                move |this, window, cx| {
                    if !this.tree.target_contains(&row, &this.project.query) { return; }
                    if kind == Session && this.tree.backend_project() == Some(&cwd) {
                        this.create_project_draft(window, cx);
                        return;
                    }
                    if let Row::Group { key, expanded: false, .. } = &row {
                        this.tree.toggle_disclosure(key.clone(), this.reduced || this.forced_colors);
                    }
                    cx.emit(CreateIntent { cwd: cwd.clone(), kind });
                }).w(px(side)).h(px(32.)).flex_none().px(px(0.)).justify_center()
                .child(project_icon(mark, self.warm_project_tools()));
            actions = actions.child(button.in_scroll_clip());
        }
        let reserve = (side + 3.) * if project { 3. } else { 2. };
        Some((actions, reserve))
    }

    pub(super) fn render_project_tools(&mut self, gutter: f32, enabled: bool, window: &mut Window, cx: &mut Context<Self>) -> Div {
        if !enabled { self.project.armed=None; }
        let warm = self.warm_project_tools();
        let forced = self.forced_colors;
        let restyle = std::mem::replace(&mut self.project.warm_search, warm) != warm;
        if restyle || !enabled || self.reduced || !self.running { self.project.retire_feedback(); }
        let input = self.project.input.clone();
        self.project.saw_preedit = input.update(cx, |editor, cx| {
            if restyle { editor.set_editor_style(search_editor_style(forced, warm)); }
            editor.marked_text_range(window, cx).is_some()
        });
        let mut body = div().w_full().px(px(gutter)).flex_none().flex().flex_col()
            .when(self.oneiron, |body| body.gap(px(TOOL_GAP)).pb(px(if warm { 4. } else { 10. })))
            .text_color(rgb(if forced { 0xffffff } else if warm { TOOL_MUTED } else { 0xbdcdd8 }));
        let backend = self.tree.is_backend();
        if let Some(status) = self.project.catalog_notice.filter(|_| backend) {
            body = body.child(div().flex_none().px(px(6.)).py(px(4.))
                .text_size(px(13.)).whitespace_normal().child(status));
        }
        // Keep the same input Entity and key context when promoting search.
        if self.oneiron { body = body.child(self.render_project_search(enabled, cx)); }
        if !backend || self.tree.backend_project().is_some_and(|cwd| !cwd.is_empty()) {
            let create = enabled && self.tree.can_new_draft();
            let description = if backend { "新建会话" } else { "新建会话，仅内存" };
            let new = self.project_button("project-new-session", description, create, cx, |this, window, cx| {
                this.create_project_draft(window, cx);
            }).flex_1().gap(px(if warm { 5. } else { 8. }))
                .when(self.oneiron, |button| button.h(px(if warm { 32. } else { 40. }))
                    .px(px(if warm { 6. } else { 10. })).text_size(px(if warm { 14. } else { 15. }))
                    .font_weight(gpui::FontWeight::MEDIUM))
                .when(warm, |button| button.min_w(px(94.)).justify_center().text_color(rgb(WHITE)))
                .child(project_icon(Mark::New, warm)).child(label("新建会话".into()));
            body = body.child(new.w_full().flex_none().in_scroll_clip());
        }
        if !backend {
            let count = self.tree.demo_archive_count();
            let tools = self.project_button("project-capabilities", "技能与工具，静态本地浏览", enabled, cx,
                |this, window, cx| this.open_project_dialog(Browse::Skills, window, cx))
                .track_focus(&self.project.triggers[0]);
            let archived = self.project_button("project-demo-archive", format!("样本归档，{count} 个内存会话"), enabled, cx,
                |this, window, cx| this.open_project_dialog(Browse::Archive, window, cx))
                .track_focus(&self.project.triggers[1]);
            let tools = tools.when(!warm, |b| b.w_full()).gap(px(if warm { 5. } else { 8. }))
                .child(project_icon(Mark::Tools, warm)).child("技能与工具");
            let archived = archived.when(!warm, |b| b.w_full()).gap(px(if warm { 5. } else { 8. }))
                .child(project_icon(Mark::Archive, warm)).child("样本归档")
                .child(archive_count(count.to_string(), self.oneiron, forced));
            body = if warm {
                body.child(div().w_full().flex().flex_wrap().gap(px(3.))
                    .child(tools.flex_grow(1.).in_scroll_clip()).child(archived.flex_grow(1.).in_scroll_clip()))
            } else if self.oneiron {
                body.child(div().w_full().flex().gap(px(6.))
                    .child(tools.flex_1().min_w(px(0.)).in_scroll_clip())
                    .child(archived.flex_1().min_w(px(0.)).in_scroll_clip()))
            } else {
                body.child(tools.in_scroll_clip()).child(archived.in_scroll_clip())
            };
        } else {
            let active = self.shared.borrow().archive_open;
            let pending = self.archived_pending_count();
            let intent = self.archive_intent();
            let count = self.tree.archive_count();
            let description = count.map_or_else(|| "已归档".to_string(), |n| format!("已归档，{n} 个会话"));
            let archived = self.project_button("project-archive", if pending == 0 { description } else { format!("{description}，{pending} 个会话有待处理请求") },
                enabled && intent.is_some(), cx, move |this, _, cx| { if let Some(intent) = &intent && this.archive_intent().as_ref() == Some(intent) { cx.emit(intent.clone()); } })
                .aria_selected(active).when(active && warm, |b| b.text_color(rgb(SIGNAL_ORANGE)))
                .when(active && !warm, |b| b.underline())
                .w_full().h_auto().min_h(px(ROW)).py(px(3.)).px(px(5.)).gap(px(5.)).flex_wrap()
                .child(div().flex_none().flex().items_center().gap(px(5.))
                    .child(project_icon(Mark::Archive, warm)).child("已归档"))
                .when_some(count, |b, n| b.child(archive_count(n.to_string(), self.oneiron, forced).flex_none()))
                .when(pending > 0, |b| b.child(div().text_size(px(12.)).child(format!("待处理 {pending}"))));
            body = body.child(archived.in_scroll_clip());
        }
        if !self.oneiron { body = body.child(self.render_project_search(enabled, cx)); }
        if backend {
            use super::favorites::FavoriteStatus::*;
            body = body.child(self.render_session_list_controls(enabled, cx));
            body = match self.favorite_status() {
                Failed => body.child(self.project_button("project-reload-favorites", "收藏未更新，重新读取", enabled, cx,
                    |this, _, _| this.reload_favorites()).w_full().child(label("收藏未更新 · 重新读取".into())).in_scroll_clip()),
                Unavailable => body.child(note("收藏连接不可用")),
                Loading | Saving | Ready => body,
            };
        }
        let open = self.project.favorites_open;
        let favorite = self.project_button("project-favorites", "收藏", enabled, cx, |this, _, _| {
            this.project.favorites_open = !this.project.favorites_open;
            this.defer_layout_fold();
        });
        let favorite = if warm {
            favorite.w_full().h(px(34.)).gap(px(7.)).aria_expanded(open).font_weight(gpui::FontWeight::SEMIBOLD)
                .child(disclosure_mark(open)).child(project_icon(Mark::Star, true)).child("收藏")
        } else { disclosure(favorite, "收藏".into(), open) };
        body.child(favorite.in_scroll_clip())
            .when(open, |body| body.children(self.render_favorites(enabled, cx)))
    }

    fn render_project_search(&self, enabled: bool, cx: &App) -> gpui::Stateful<Div> {
        let warm = self.warm_project_tools();
        let glass = !self.forced_colors;
        let radius = if warm { 10. } else { SEARCH_RADIUS };
        let mut search = div().id("project-search").key_context("PionProjectSearch")
            .h(px(if warm { 38. } else if self.oneiron { 40. } else { ROW })).flex_none().flex().items_center()
            .px(px(if self.oneiron { 10. } else { 6. }))
            .rounded(px(radius)).when(self.forced_colors, |search| search.border_1().border_color(rgba(0xffffffff)))
            .text_size(px(14.)).min_w(px(0.))
            .gap(px(if self.oneiron { 8. } else { 7. })).overflow_hidden()
            .when(glass, |search| search.relative().child(surface(SurfaceLevel::Raised, radius)))
            .when(!glass, |search| search.bg(if self.oneiron { rgba(0x302b252e) } else { rgba(0x000000ff) }))
            .child(project_icon(Mark::Search, warm));
        if enabled {
            search = search.child(div().flex_1().min_w(px(0.)).child(Input::new(&self.project.input)));
        } else {
            let value = self.project.input.read(cx).value();
            search = search.child(label(if value.is_empty() { SEARCH_LABEL.into() } else { value }));
        }
        search
    }

    fn render_session_list_controls(&self, enabled: bool, cx: &mut Context<Self>) -> Div {
        let open = self.project.list_controls_open;
        let filter = self.tree.filter();
        let sort = self.tree.sort();
        let filter_label = FILTERS.iter().find(|(value, _)| *value == filter).map_or("", |(_, text)| *text);
        let sort_label = SORTS.iter().find(|(value, _)| *value == sort).map_or("", |(_, text)| *text);
        let summary = format!("筛选：{filter_label} · 排序：{sort_label}");
        let trigger = self.project_button("session-list-controls", summary.clone(), enabled, cx, |this, _, _| {
            this.project.list_controls_open = !this.project.list_controls_open;
        });
        let warm = self.warm_project_tools();
        let trigger = if warm {
            trigger.w_full().h_auto().min_h(px(ROW)).py(px(4.)).gap(px(7.)).aria_expanded(open)
                .child(project_icon(Mark::Filter, true))
                .child(div().flex_1().min_w_0().whitespace_normal().child(format!("{filter_label} · {sort_label}")))
                .child(disclosure_mark(open))
        } else {
            disclosure(trigger, summary.into(), open)
        };
        let can_refresh = self.project.catalog_refresh_enabled;
        let controls = div().w_full().flex().flex_col().when(warm, |d| d.gap(px(4.)));
        let mut controls = if can_refresh || self.project.catalog_notice.is_some() {
            controls.child(div().w_full().flex().items_center().gap(px(4.))
                .when(warm, |row| row.flex_wrap())
                .child(trigger.flex_1().min_w(px(if warm { 100. } else { 0. })).in_scroll_clip())
                .child(self.project_button("project-catalog-refresh", "刷新项目与会话目录", enabled && can_refresh, cx,
                    |this, _, _| {
                        if this.project.catalog_refresh_enabled { this.project.catalog_refresh_requested = true; }
                    }).flex_none().when(warm, |b| b.gap(px(5.)).child(project_icon(Mark::Refresh, true)))
                        .child("刷新").in_scroll_clip()))
        } else {
            controls.child(trigger.in_scroll_clip())
        };
        if open {
            let choices = || div().flex().flex_wrap().when(warm, |row| row.gap(px(4.)));
            let option = |b: Button, selected| b.aria_selected(selected)
                .when(selected && warm, |b| b.font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(SIGNAL_ORANGE)))
                .when(selected && !warm, |b| b.underline());
            let mut filters = choices();
            for (index, (value, text)) in FILTERS.into_iter().enumerate() {
                filters = filters.child(option(self.project_button(("session-filter", index), text, enabled, cx,
                    move |this, _, _| this.tree.set_filter(value)), filter == value).child(text).in_scroll_clip());
            }
            let mut sorts = choices();
            for (index, (value, text)) in SORTS.into_iter().enumerate() {
                sorts = sorts.child(option(self.project_button(("session-sort", index), text, enabled, cx,
                    move |this, _, _| this.tree.set_sort(value)), sort == value).child(text).in_scroll_clip());
            }
            controls = controls.child(note("按运行状态筛选")).child(filters)
                .child(note("排列当前分组内的会话")).child(sorts)
                .child(self.project_picker_button(enabled, cx).in_scroll_clip());
        }
        if filter != SessionFilter::All { controls = controls.child(note("仅筛选已确认状态的会话；草稿保留")); }
        if matches!(sort, SessionSort::MostTokens | SessionSort::FewestTokens) {
            controls = controls.child(note("按已落盘 Token 排序；未知排末尾"));
        }
        controls
    }

    fn render_favorites(&self, enabled: bool, cx: &mut Context<Self>) -> Option<Div> {
        let section = || div().w_full().flex().flex_col().when(self.warm_project_tools(), |d| d.gap(px(4.)));
        let mut list = None;
        for session in self.favorite_sessions() {
            let key = &session.key;
            if self.tree.is_archived(key) || !session.matches(&self.project.query) { continue; }
            let route = session_route(key);
            let active = self.tree.selected() == Some(key);
            let selected = self.tree.is_selected(key);
            let title = session_label(session);
            let row = Row::Session { key: key.clone(), name: session.name.clone(), depth: 0 };
            let key = key.clone();
            let open = self.project_click(SharedString::from(format!("favorite-session:{route}")),
                format!("打开 {title}"), enabled, cx, move |this, event, _, _| {
                    if this.favorite_visible(&key) { this.activate_session(&key, event.modifiers().shift); }
                }).capture_any_mouse_down(cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                    if enabled && event.button == gpui::MouseButton::Right && this.tree.is_backend() {
                        this.row_press = None;
                        this.open_favorite_menu(&row, event.position, window, cx);
                        window.prevent_default();
                        cx.stop_propagation();
                    } else { this.guard_project_press(event, window, cx); }
                })).w_full().aria_selected(selected)
                .when(self.warm_project_tools(), |b| b.pl(px(25.)).gap(px(8.))
                    .child(div().flex_none().size(px(5.)).rounded_full().bg(rgb(if selected { SIGNAL_ORANGE } else { TOOL_MUTED }).opacity(if selected && !active { 0.55 } else { 1. }))))
                .when(active, |b| b.underline()).child(label(title.into()));
            list = Some(list.unwrap_or_else(section).child(open.in_scroll_clip()));
        }
        list.or_else(|| (!self.tree.is_backend()).then(|| section().child(note(if self.project.query.is_empty() {
            "暂无收藏的会话"
        } else { "没有匹配的收藏" }))))
    }
}

pub(super) fn search_editor_style(forced: bool, warm: bool) -> InputEditorStyle {
    let foreground = rgb(if forced { 0xffffff } else if warm { WHITE } else { 0xe8f4f5 }).into();
    InputEditorStyle {
        foreground, caret: foreground,
        muted_foreground: rgb(if forced { 0xffffff } else if warm { TOOL_MUTED } else { 0xb6c8d4 }).into(),
        selection: rgb(if forced { 0x005fcc } else if warm { 0x555555 } else { 0x496d80 }).into(),
        ..Default::default()
    }
}

fn archive_count(count: String, oneiron: bool, forced: bool) -> Div {
    let count = div().text_size(px(12.)).child(count);
    if oneiron && !forced {
        return count.rounded(px(ARCHIVE_COUNT_RADIUS)).px(px(5.)).text_color(rgb(WHITE)).bg(rgb(GRAPHITE).opacity(0.6));
    }
    count.rounded(px(ARCHIVE_COUNT_RADIUS)).px(px(5.))
        .when(oneiron, |count| count.bg(rgba(0xb9a28b20)))
        .when(!oneiron && forced, |count| count.bg(rgba(0xffffff30)))
        .when(!oneiron && !forced, |count| count.relative().child(surface(SurfaceLevel::Raised, ARCHIVE_COUNT_RADIUS)))
}

fn chevron(open: bool) -> &'static str { if open { "⌄" } else { "›" } }

fn disclosure(button: Button, text: SharedString, open: bool) -> Button {
    button.w_full().gap(px(8.)).aria_expanded(open).child(label(text).flex_1()).child(chevron(open))
}

fn disclosure_mark(open: bool) -> impl IntoElement {
    gpui::canvas(|_, _, _| (), move |bounds, _, window, _| {
        let angle = if open { 0. } else { -std::f32::consts::FRAC_PI_2 };
        paint_icon(ControlIcon::ChevronDown, bounds, angle, [0.85; 2], window);
    }).size(px(16.)).flex_none()
}

#[derive(Clone, Copy)]
pub(crate) enum Mark { New, Tools, Archive, Search, Project, Branch, Folder, Star, Filter, Refresh, Home, Drive, Eye(bool) }

/// Thin foreground marks on the existing sidebar surface. No new lamp or asset.
pub(super) fn project_icon(mark: Mark, warm: bool) -> impl IntoElement + gpui::Styled {
    let ink = if !warm { 0xeff5f8 } else { match mark {
        Mark::Project | Mark::Star => SIGNAL_ORANGE,
        Mark::New | Mark::Branch | Mark::Search => WHITE,
        _ => TOOL_MUTED,
    }};
    mark_icon(mark, ink, if warm { SIGNAL_ORANGE } else { WHITE })
}

pub(crate) fn place_icon(mark: Mark, ink: u32) -> impl IntoElement + gpui::Styled {
    mark_icon(mark, ink, ink)
}

fn mark_icon(mark: Mark, ink: u32, face_ink: u32) -> impl IntoElement + gpui::Styled {
    gpui::canvas(|_,_,_|(),move |b,_,window,_| {
        let b = crate::p4_models::panel_style::projected_icon(b);
        let p = |x: f32, y: f32| gpui::point(b.left() + b.size.width * (x / 16.), b.top() + b.size.height * (y / 16.));
        let mut path = gpui::PathBuilder::stroke(px(1.4));
        let mut line=|points:&[(f32,f32)]| {
            if let Some(&(x,y))=points.first() { path.move_to(p(x,y)); }
            for &(x,y) in &points[1..] { path.line_to(p(x,y)); }
        };
        match mark {
            Mark::Home => {
                line(&[(0.8, 7.8), (8., 1.5), (15.2, 7.8)]);
                line(&[(2.5, 6.5), (2.5, 14.), (6.2, 14.), (6.2, 9.), (9.8, 9.), (9.8, 14.), (13.5, 14.), (13.5, 6.5)]);
            }
            Mark::Drive => {
                line(&[(1., 9.), (3.5, 3.), (12.5, 3.), (15., 9.), (15., 13.), (1., 13.), (1., 9.), (15., 9.)]);
                line(&[(10.5, 11.), (13., 11.)]);
            }
            Mark::Eye(visible) => {
                if !visible { line(&[(1.7, 1.7), (14.3, 14.3)]); }
                path.move_to(p(0.8, 8.));
                path.cubic_bezier_to(p(15.2, 8.), p(5., 1.3), p(11., 1.3));
                path.cubic_bezier_to(p(0.8, 8.), p(11., 14.7), p(5., 14.7));
                path.move_to(p(10.2, 8.));
                for i in 1..=20 {
                    let a = std::f32::consts::TAU * i as f32 / 20.;
                    path.line_to(p(8. + 2.2 * a.cos(), 8. + 2.2 * a.sin()));
                }
            }
            Mark::Project => {
                // A solid top face and two open layers stay legible at sidebar size.
                let mut face = gpui::PathBuilder::fill();
                face.add_polygon(&[p(8., 0.9), p(15.4, 4.5), p(8., 8.1), p(0.6, 4.5)], true);
                if let Ok(face) = face.build() {
                    window.paint_path(face, rgb(face_ink));
                }
                for y in [8., 11.4] {
                    line(&[(1.3, y), (8., y + 3.25), (14.7, y)]);
                }
            }
            Mark::Branch => {
                line(&[(3.75, 4.5), (3.75, 11.5)]);
                path.move_to(p(3.75, 11.5));
                path.cubic_bezier_to(p(12.25, 4.5), p(4., 6.), p(12.25, 10.5));
                for (x, y) in [(3.75, 3.), (3.75, 13.), (12.25, 3.)] {
                    let node = gpui::Bounds::centered_at(p(x, y), gpui::size(px(4.6), px(4.6)));
                    window.paint_quad(gpui::fill(node, rgb(WHITE)).corner_radii(px(2.3)));
                }
            }
            Mark::Folder => {
                line(&[(3., 2.75), (6., 2.75), (8., 5.), (13., 5.)]);
                path.curve_to(p(14.5, 6.5), p(14.5, 5.));
                path.line_to(p(14.5, 11.75));
                path.curve_to(p(13., 13.25), p(14.5, 13.25));
                path.line_to(p(3., 13.25));
                path.curve_to(p(1.5, 11.75), p(1.5, 13.25));
                path.line_to(p(1.5, 4.25));
                path.curve_to(p(3., 2.75), p(1.5, 2.75));
                path.close();
            }
            Mark::Star => line(&[(8., 1.2), (10.1, 5.5), (15., 6.2), (11.5, 9.6), (12.3, 14.4),
                (8., 12.1), (3.7, 14.4), (4.5, 9.6), (1., 6.2), (5.9, 5.5), (8., 1.2)]),
            Mark::Filter => {
                line(&[(1., 4.), (15., 4.)]); line(&[(3.5, 8.), (12.5, 8.)]); line(&[(6., 12.), (10., 12.)]);
            }
            Mark::Refresh => {
                line(&[(14., 1.5), (14., 6.), (9.5, 6.)]);
                path.move_to(p(14., 6.));
                for i in 0..=24 {
                    let a = -0.48 - 5.4 * i as f32 / 24.;
                    path.line_to(p(8. + 6. * a.cos(), 8. + 6. * a.sin()));
                }
            }
            Mark::New=>{line(&[(1.5,2.),(14.,2.),(14.,11.),(6.,11.),(2.,14.),(2.,2.)]);line(&[(5.,6.5),(10.5,6.5)]);line(&[(7.75,4.),(7.75,9.)]);}
            Mark::Archive=>{line(&[(1.5,3.),(14.5,3.),(14.5,6.),(1.5,6.),(1.5,3.)]);line(&[(3.,6.),(3.,13.5),(13.,13.5),(13.,6.)]);line(&[(6.,8.5),(10.,8.5)]);}
            Mark::Tools=>line(&[(13.,1.5),(10.,4.5),(11.5,6.),(14.5,3.),(14.,7.),(11.5,8.5),(9.,8.2),(4.,14.),(2.,13.8),(1.7,12.),(7.5,6.6),(7.3,4.),(9.,2.),(13.,1.5)]),
            Mark::Search=>{line(&[(10.,10.),(14.,14.)]); path.move_to(p(11.5,6.7));
                for i in 1..=24 { let a=std::f32::consts::TAU*i as f32/24.; path.line_to(p(6.7+4.8*a.cos(),6.7+4.8*a.sin())); }}
        }
        if let Ok(path) = path.build() { window.paint_path(path, rgb(ink)); }
    }).size(px(if matches!(mark, Mark::Project) { 19. } else { 16. })).flex_none()
}

fn session_label(session: &Session) -> String {
    let source = match &session.key {
        SessionKey::Backend { project, .. } => std::path::Path::new(project.as_ref()).file_name()
            .and_then(|s| s.to_str()).unwrap_or(project.as_ref()),
        key => key.source(),
    };
    format!("{} · {source}", session.name)
}

fn label(text: SharedString) -> Div { div().min_w(px(0.)).truncate().child(text) }

fn note(text: impl Into<SharedString>) -> Div {
    div().h(px(ROW)).flex_none().px(px(6.)).flex().items_center().text_size(px(13.)).child(label(text.into()))
}

#[test]
fn oneiron_heading_has_no_actions_and_legacy_folds_keep_archive_visible() {
    use gpui::{WindowBounds, WindowOptions, bounds, point, size};
    use crate::controls::content_glass::{Frame, collect};
    struct Host(Entity<SidebarView>, Frame);
    impl gpui::Render for Host {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let menu = self.0.update(cx, |view, cx| view.row_menu_overlay(&Default::default(), window, cx));
            collect(div().size_full().child(self.0.clone()).children(menu), self.1.clone(), true)
        }
    }
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        for width in [1000., 365.] {
            let handle = cx.open_window(WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds(point(px(0.), px(0.)), size(px(width), px(720.))))),
                ..Default::default()
            }, |win, cx| {
                let sidebar = cx.new(|cx| {
                    let mut view = SidebarView::new(win, cx, Default::default(), false);
                    view.start_in_sessions();
                    view.set_shell_style(true, 0., cx);
                    view.set_backend_sessions("/fixture", super::benchmark::catalog(20));
                    view.set_backend_interactive(true);
                    view.sync_project_catalog_notice(None, true);
                    view
                });
                cx.new(|_| Host(sidebar, Frame::default()))
            }).unwrap();
            let host = handle.read(cx).unwrap();
            let sidebar = host.0.clone();
            let frame = host.1.clone();
            let tools = || frame.borrow().surfaces.iter().filter_map(|(face, level)| {
                let s = face.surface;
                (*level == SurfaceLevel::Raised && s.corner_radius == 8.).then_some((s.x, s.y, s.width, s.height))
            }).collect::<Vec<_>>();
            let view = sidebar.read(cx);
            let input = view.project.input.clone();
            let before = tools();
            assert!(!before.is_empty());
            assert!(before.iter().all(|s| s.1 >= super::session_list::HEADER_HEIGHT));
            sidebar.update(cx, |view, cx| {
                view.restore_layout(serde_json::from_value(serde_json::json!({
                    "tools_closed":true,"favorites_closed":true
                })).unwrap());
                cx.notify();
            });
            cx.update_window(handle.into(), |_, win, cx| { win.refresh(); win.draw(cx).clear(cx); }).unwrap();
            let view = sidebar.read(cx);
            assert_eq!(tools(), before, "legacy toggle must leave all actions in place");
            assert_eq!(view.project.input, input);
            assert!(!view.project.favorites_open);
            let header = before.iter().find(|s| s.3 == 34.).expect("empty favorites have a header");
            sidebar.update(cx, |view, cx| {
                use super::favorites::{FavoritesProjection, FavoriteStatus};
                let route = "/fixture/session-0000".to_string();
                let path = "/fixture/saved.jsonl".to_string();
                view.project.headless_row_actions = true;
                view.project.favorites_open = true;
                view.tree.set_filter(SessionFilter::Running); // hidden in the main list
                view.tree.bind_fixture_session(&route, &path);
                view.project_row_menu_sources(Some(1), "/fixture", None);
                let foreign = "/other/saved.jsonl";
                view.set_backend_sessions("/other", vec![(format!("session:{foreign}\0other"), "另一项目".into())]);
                let mut favorites = super::favorites::FavoritePaths::default();
                favorites.overrides.insert("/fixture".into(), [(path, true)].into());
                favorites.overrides.insert("/other".into(), [(foreign.into(), true)].into());
                view.project_favorites(FavoritesProjection { paths: Rc::new(favorites), status: FavoriteStatus::Ready });
                view.set_backend_scope("/fixture");
                view.set_backend_interactive(true);
                assert_eq!(view.favorite_sessions().len(), 2);
                let key = view.tree.catalog_path_key("/other", foreign).unwrap();
                assert!(view.favorite_visible(&key));
                view.project.query = "另一项目".into();
                assert!(view.favorite_visible(&key));
                cx.notify();
            });
            use super::organizer::{SessionMenuIntent, SessionMenuOperation};
            let intent = Rc::new(Cell::new(None));
            let received = intent.clone();
            let _subscription = cx.subscribe(&sidebar, move |_, event: &SessionMenuIntent, _| {
                received.set(Some(event.clone()));
            });
            cx.update_window(handle.into(), |_, win, cx| {
                use gpui::{MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput};
                win.refresh(); win.draw(cx).clear(cx);
                let (x, y, w, h) = tools().into_iter().find(|r| r.1 > header.1 && r.3 == ROW).unwrap();
                let position = point(px(x + w / 2.), px(y + h / 2.));
                let click = |position, button, win: &mut Window, cx: &mut App| {
                    win.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { position, ..Default::default() }), cx);
                    win.dispatch_event(PlatformInput::MouseDown(MouseDownEvent { button, position, click_count: 1, ..Default::default() }), cx);
                    win.dispatch_event(PlatformInput::MouseUp(MouseUpEvent { button, position, click_count: 1, ..Default::default() }), cx);
                };
                click(position, MouseButton::Left, win, cx);
                let request = sidebar.read(cx).shared.borrow_mut().request_chat.take().unwrap();
                assert!(request.route.is_none());
                let (target, title) = request.catalog.unwrap();
                assert_eq!((target.cwd.as_str(), target.session_id.as_deref(), title.as_str()), ("/other", Some("other"), "另一项目"));
                sidebar.update(cx, |view, _| { view.select_backend_route(None); });
                click(position, MouseButton::Right, win, cx);
                assert!(sidebar.read(cx).row_menu_open());
                win.refresh(); win.draw(cx).clear(cx);
                // Click the second item (取消收藏) while the main tree is filtered.
                click(position + point(px(12.), px(79.)), MouseButton::Left, win, cx);
                assert!(sidebar.read(cx).tree.selected().is_none());
            }).unwrap();
            let intent = intent.take().expect("favorite menu click");
            assert_eq!(intent.operation, SessionMenuOperation::Favorite(false));
            assert_eq!(intent.target.cwd, "/other");
            assert_eq!(intent.target.session_path.as_deref(), Some("/other/saved.jsonl"));
        }
        cx.to_async().spawn(async |cx| cx.update(|cx| cx.quit())).detach();
    });
}
