//! Ordinary-session tools. Search and new drafts are local in both modes.
use std::{cell::{Cell, RefCell}, rc::Rc};
use pion_ui::animation::ScalarTransition;
use gpui::{App, Context, Div, ElementId, Entity, EntityInputHandler, Focusable, Role, SharedString, Subscription, Window, div, prelude::*, px, rgb, rgba};
use gpui_base::{Button, input::{Input, InputAccessibility, InputEditorStyle, InputEvent, InputState}};

mod dialogs;
pub(super) mod visible_action;
use visible_action::ClipAction;
use crate::controls::{content_glass::{SurfaceLevel, surface}, primary_activation};

use super::{NewDraftIntent, SidebarView, organizer::OrganizerPage, session_route, tree::{Row, Session, SessionFilter, SessionSort}};

const SEARCH_LABEL: &str = "搜索会话";
const ROW: f32 = 30.;
const HEADER_CONTROL: f32 = 22.;
const SEARCH_RADIUS: f32 = 5.;
const ARCHIVE_COUNT_RADIUS: f32 = 8.;
const WARM_HOVER: u32 = 0xb4a89c30;
const WARM_INK: u32 = 0xd6cfc6;
const WARM_MUTED: u32 = 0xbdb4a9;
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
    quick_open: bool,
    manage: bool,
    list_controls_open: bool,
    pub(super) catalog_notice: Option<&'static str>,
    catalog_refresh_enabled: bool,
    catalog_refresh_requested: bool,
    pub(super) task_history: Option<crate::glass_window::RowTaskHistory>,
    pub(super) task_history_available: bool,
    pub(super) row_targets: std::collections::HashMap<String, pion_native_dev::conversation_state::ConversationTarget>,
    pub(super) row_owner: Option<(u64, String)>,
    pub(super) row_selected_owner: Option<(u64, pion_native_dev::conversation_state::ConversationTarget)>,
    modal: dialogs::ProjectDialogs,
    triggers: [gpui::FocusHandle; 2],
    picker_trigger: gpui::FocusHandle,
    picker_press: Option<gpui::Point<gpui::Pixels>>,
    favorites_open: bool,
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
            view.project.saw_preedit |= marked;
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
        Self { input, warm_search: false, saw_preedit: false, armed: None, query: String::new(), quick_open: true, manage: false,
            #[cfg(test)] headless_row_actions: false,
            list_controls_open: false, catalog_notice: None, catalog_refresh_enabled: false, catalog_refresh_requested: false,
            task_history: None, task_history_available: false, row_targets: Default::default(),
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
        self.project.input.read(cx).focus_handle(cx).is_focused(window)
    }

    /// `admit` consumes a recently observed preedit only after higher-priority gates pass.
    pub(crate) fn project_composing(&mut self, window: &mut Window, cx: &mut Context<Self>, admit: bool) -> bool {
        let focused = self.project_input_focused(window, cx);
        let marked = focused && self.project.input.update(cx, |input, cx| input.marked_text_range(window, cx).is_some());
        let blocked = focused && (marked || self.project.saw_preedit);
        if admit || !focused { self.project.saw_preedit = marked; }
        blocked
    }

    pub(super) fn guard_project_press(&mut self, event: &gpui::MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let allowed = event.button == gpui::MouseButton::Left && !self.project_dialog_open() && self.session_rows_enabled()
            && !crate::glass_window::RootView::project_action_blocked(&cx.entity(),window,cx,true)
            && !self.project_composing(window,cx,true);
        self.project.armed = allowed.then_some(event.position);
        self.row_press = None;
        if !allowed { window.prevent_default(); cx.stop_propagation(); }
    }

    pub(super) fn row_window_presented(&self, window: &Window) -> bool {
        #[cfg(test)]
        if self.project.headless_row_actions { return true; }
        window.is_visible() && window.is_window_active()
    }

    fn row_activation_allowed(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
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
        !self.project_dialog_open() && primary_activation(event) && !matches!(event,gpui::ClickEvent::Mouse(e) if press!=Some(e.down.position))
            && !crate::glass_window::RootView::project_action_blocked(&cx.entity(),window,cx,true)
            && !self.project_composing(window,cx,true)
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
        let mut hover = rgb(0xf4ede5);
        hover.a = if warm { shown } else { 0. };
        let mut fill = rgba(WARM_HOVER);
        fill.a *= shown;
        let color = rgb(if forced { 0xffffff } else if warm { WARM_INK } else { 0xe8f4f5 });
        Button::new(id.clone()).h(px(ROW)).min_w(px(0.)).rounded(px(5.))
            .px(px(6.)).text_size(px(14.)).justify_start().items_center()
            .when(warm, |b| b.text_size(px(13.)).border_0())
            .text_color(color.blend(hover))
            .when(!oneiron && shown > 0., |b| b.bg(fill))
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
            .when(forced || self.reduced && (warm || enabled), |b| b.hover(move |style| style.bg(
                if forced { rgba(0xffffff30) } else if warm { rgba(0xb4a89c24) } else { rgba(WARM_HOVER) })))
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
                item.fade.retarget(this.now, if *over { 1. } else { 0. }, if *over { 0.16 } else { 0.22 });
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
        let backend = self.tree.is_backend();
        let label: SharedString = label.into();
        self.project_control(id.into(), enabled, cx).accessibility_label(label)
            .capture_any_mouse_down(cx.listener(Self::guard_project_press))
            .on_click(cx.listener(move |this, event, window, cx| {
                if this.tree.is_backend() != backend || !this.session_rows_enabled()
                    || !this.project_activate(event,window,cx) { return; }
                this.session_scroll.cancel();
                action(this, window, cx);
                cx.notify();
                window.refresh();
            }))
    }

    /// Publish a replacement metadata snapshot for the already adopted catalog.
    /// The caller fences connection/cwd/list revision and resolves exact routes.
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
        targets: Option<std::collections::HashMap<String, pion_native_dev::conversation_state::ConversationTarget>>,
    ) -> bool {
        let owner = epoch.map(|epoch| (epoch, cwd.to_owned()));
        let changed = self.project.row_owner != owner || self.project.row_selected_owner != selected;
        self.project.row_owner = owner;
        self.project.row_selected_owner = selected;
        if let Some(targets) = targets {
            let changed_targets = self.project.row_targets != targets;
            self.project.row_targets = targets;
            changed || changed_targets
        } else { changed }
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

    pub(super) fn project_header_actions(&self, enabled: bool, cx: &mut Context<Self>) -> Div {
        let warm = self.warm_project_tools();
        let header = div().flex().gap(px(if self.oneiron && !warm { 6. } else { 2. }))
            .when(warm, |row| row.min_w_0().flex_wrap().items_center().justify_end())
            .when(!warm, |row| row.flex_none())
            .when(self.tree.is_backend(), |row| row.child(self.project_picker_button(enabled, cx).in_scroll_clip()));
        let manage = self.project_button("project-manage", "整理所选会话", enabled, cx, |this, _, _| {
            this.project.manage = !this.project.manage;
        }).aria_expanded(self.project.manage).child("···");
        let expanded = self.project.quick_open;
        let toggle = self.project_button("project-tools-toggle", "折叠或展开快捷操作", enabled, cx, |this, _, _| {
            this.project.quick_open = !this.project.quick_open;
        }).aria_expanded(expanded).child(chevron(expanded));
        if warm {
            // The two icon slots stay together if the project picker needs its own line.
            let compact = |b: Button| b.size(px(HEADER_CONTROL)).px(px(0.)).justify_center().in_scroll_clip();
            header.child(div().flex_none().flex().gap(px(2.)).child(compact(manage)).child(compact(toggle)))
        } else {
            header.child(manage.in_scroll_clip()).child(toggle.in_scroll_clip())
        }
    }

    fn project_picker_button(&self, enabled: bool, cx: &mut Context<Self>) -> Button {
        use crate::glass_window::project_picker::OpenProjectPicker;
        let picker = if self.warm_project_tools() {
            self.project_control("project-picker-open".into(), enabled, cx)
                .h(px(HEADER_CONTROL)).px(px(5.)).text_size(px(12.)).flex_none().whitespace_nowrap()
                .accessibility_label("项目…").child("项目…")
        } else {
            let palette = if self.forced_colors { crate::theme::NativePalette::Contrast } else { Default::default() };
            crate::workbench_controls::button("project-picker-open", "项目…", palette).h(px(ROW)).disabled(!enabled)
        };
        picker.track_focus(&self.project.picker_trigger)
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
            self.shared.borrow_mut().request_chat = None;
            cx.emit(NewDraftIntent { cwd, route: session_route(&key) });
        } else {
            self.request_session_chat(&key);
        }
        cx.notify();
        true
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
            .when(self.oneiron, |body| body.gap(px(if warm { 3. } else { 6. })).pb(px(10.)))
            .text_color(rgb(if forced { 0xffffff } else if warm { WARM_MUTED } else { 0xbdcdd8 }));
        let backend = self.tree.is_backend();
        if let Some(status) = self.project.catalog_notice.filter(|_| backend) {
            body = body.child(div().flex_none().px(px(6.)).py(px(4.))
                .text_size(px(13.)).whitespace_normal().child(status));
        }
        // Keep the same input Entity and key context when promoting search.
        if self.oneiron { body = body.child(self.render_project_search(enabled, cx)); }
        if self.tree.can_new_draft() && (backend || self.project.quick_open) {
            let description = if backend { "新建会话" } else { "新建会话，仅内存" };
            let new = self.project_button("project-new-session", description, enabled, cx, |this, window, cx| {
                this.create_project_draft(window, cx);
            }).flex_1().gap(px(if warm { 5. } else { 8. }))
                .when(self.oneiron, |button| button.h(px(if warm { 32. } else { 40. }))
                    .px(px(if warm { 6. } else { 10. })).text_size(px(if warm { 14. } else { 15. }))
                    .font_weight(gpui::FontWeight::MEDIUM))
                .when(warm, |button| button.bg(rgba(0x766c6234)))
                .when(warm && backend, |button| button.min_w(px(95.)))
                .child(project_icon(Mark::New, warm)).child(label("新建会话".into()));
            let mut actions = div().w_full().flex().items_center()
                .when(self.oneiron, |row| row.gap(px(if warm { 3. } else { 6. })))
                .when(warm, |row| row.flex_wrap())
                .child(new.in_scroll_clip());
            if backend {
                let intent = self.organizer_intent(OrganizerPage::NewFolder);
                let folder = self.project_button("project-new-folder", "新建文件夹", enabled && intent.is_some(), cx,
                    move |this, _, cx| { if let Some(intent) = &intent { this.emit_organizer(intent, cx); } });
                actions = actions.child(folder.flex_none().child("新建文件夹").in_scroll_clip());
            }
            body = body.child(actions);
        }
        if !backend && self.project.quick_open {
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
        }
        if backend {
            let intent = self.organizer_intent(OrganizerPage::Archive);
            let count = self.tree.archive_count();
            let pending = self.archived_pending_count();
            let description = count.map_or_else(|| "归档".to_string(), |n| format!("归档，{n} 个会话"));
            let archived = self.project_button("project-archive", if pending == 0 { description } else { format!("{description}，{pending} 个会话有待处理请求") },
                enabled && intent.is_some(), cx, move |this, _, cx| { if let Some(intent) = &intent { this.emit_organizer(intent, cx); } });
            let archived = archived.w_full().gap(px(if warm { 5. } else { 8. }));
            let count = archive_count(count.map_or_else(|| "—".to_string(), |n| n.to_string()), self.oneiron, forced);
            let archived = if warm {
                // Keep the name and count together; pending text may flow to a second line.
                archived.h_auto().min_h(px(ROW)).py(px(3.)).flex_wrap()
                    .child(div().flex_none().flex().items_center().gap(px(5.))
                        .child(project_icon(Mark::Archive, warm)).child("归档").child(count))
                    .when(pending > 0, |b| b.child(div().text_size(px(12.)).child(format!("待处理 {pending}"))))
            } else {
                archived.child(project_icon(Mark::Archive, warm)).child("归档").child(count)
                    .when(pending > 0, |b| b.child(format!("待处理 {pending}")))
            };
            body = body.child(archived.in_scroll_clip());
        }
        if !self.oneiron { body = body.child(self.render_project_search(enabled, cx)); }
        if backend { body = body.child(self.render_session_list_controls(enabled, cx)); }
        if self.project.manage {
            body = body.child(self.render_manage(enabled, cx));
        }
        if backend {
            use super::favorites::FavoriteStatus::*;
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
        });
        body.child(disclosure(favorite, "收藏".into(), open).in_scroll_clip())
            .when(open, |body| body.children(self.render_favorites(enabled, cx)))
    }

    fn render_project_search(&self, enabled: bool, cx: &App) -> gpui::Stateful<Div> {
        let warm = self.warm_project_tools();
        let glass = !self.oneiron && !self.forced_colors;
        let mut search = div().id("project-search").key_context("PionProjectSearch")
            .h(px(if warm { 32. } else if self.oneiron { 40. } else { ROW })).flex_none().flex().items_center()
            .px(px(if self.oneiron && !warm { 10. } else { 6. }))
            .rounded(px(SEARCH_RADIUS)).when(self.forced_colors, |search| search.border_1().border_color(rgba(0xffffffff)))
            .text_size(px(if warm { 13. } else { 14. })).min_w(px(0.))
            .gap(px(if warm { 5. } else if self.oneiron { 8. } else { 7. })).overflow_hidden()
            .when(glass, |search| search.relative().child(surface(SurfaceLevel::Raised, SEARCH_RADIUS)))
            .when(!glass, |search| search.bg(if warm { rgba(0x302d293c) }
                else if self.oneiron { rgba(0x302b252e) } else { rgba(0x000000ff) }))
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
            trigger.w_full().h_auto().min_h(px(ROW)).py(px(4.)).gap(px(5.)).aria_expanded(open)
                .child(div().flex_1().min_w_0().whitespace_normal().child(summary)).child(chevron(open))
        } else {
            disclosure(trigger, summary.into(), open)
        };
        let can_refresh = self.project.catalog_refresh_enabled;
        let controls = div().w_full().flex().flex_col();
        let mut controls = if can_refresh || self.project.catalog_notice.is_some() {
            controls.child(div().w_full().flex().items_center().gap(px(4.))
                .when(warm, |row| row.flex_wrap())
                .child(trigger.flex_1().min_w(px(if warm { 100. } else { 0. })).in_scroll_clip())
                .child(self.project_button("project-catalog-refresh", "刷新项目与会话目录", enabled && can_refresh, cx,
                    |this, _, _| {
                        if this.project.catalog_refresh_enabled { this.project.catalog_refresh_requested = true; }
                    }).flex_none().child("刷新").in_scroll_clip()))
        } else {
            controls.child(trigger.in_scroll_clip())
        };
        if open {
            let choices = || div().flex().flex_wrap().when(warm, |row| row.gap(px(2.)));
            let mut filters = choices();
            for (index, (value, text)) in FILTERS.into_iter().enumerate() {
                filters = filters.child(self.project_button(("session-filter", index), text, enabled, cx,
                    move |this, _, _| this.tree.set_filter(value))
                    .aria_selected(filter == value).when(filter == value, |b| b.underline()).child(text).in_scroll_clip());
            }
            let mut sorts = choices();
            for (index, (value, text)) in SORTS.into_iter().enumerate() {
                sorts = sorts.child(self.project_button(("session-sort", index), text, enabled, cx,
                    move |this, _, _| this.tree.set_sort(value))
                    .aria_selected(sort == value).when(sort == value, |b| b.underline()).child(text).in_scroll_clip());
            }
            controls = controls.child(note("按运行状态筛选")).child(filters)
                .child(note("排列当前分组内的会话")).child(sorts);
        }
        if filter != SessionFilter::All { controls = controls.child(note("仅筛选已确认状态的会话；草稿保留")); }
        if matches!(sort, SessionSort::MostTokens | SessionSort::FewestTokens) {
            controls = controls.child(note("按已落盘 Token 排序；未知排末尾"));
        }
        controls
    }

    fn render_manage(&self, enabled: bool, cx: &mut Context<Self>) -> Div {
        let Some(session) = self.tree.selected().and_then(|key| self.tree.session(key)) else {
            return note("选择会话后可整理");
        };
        let mut body = div().flex().flex_col().child(note(session_label(session)));
        let key = session.key.clone();
        let archived = self.tree.is_archived(&key);
        let backend = self.tree.is_backend();
        let favorite = self.is_project_favorite(&key);
        if !archived {
            let star_enabled = enabled && (!backend || self.can_star(&key));
            let key = key.clone();
            let text = if favorite { "取消收藏" } else { "添加收藏" };
            let glyph = if favorite { "★ 取消收藏" } else { "☆ 添加收藏" };
            body = body.child(self.project_button("project-toggle-favorite", text, star_enabled, cx,
                move |this, _, _| this.activate_star(&key, !favorite)).child(glyph).in_scroll_clip());
        }
        if backend {
            let intent = self.organizer_intent(OrganizerPage::SelectedSession);
            let text = if archived { "整理所选归档…" } else { "整理所选会话…" };
            return body.child(self.project_button("project-organize-selection", text, enabled && intent.is_some(), cx,
                move |this, _, cx| { if let Some(intent) = &intent { this.emit_organizer(intent, cx); } })
                .child(text).in_scroll_clip());
        }
        let text = if archived { "恢复样本" } else { "归档样本" };
        body.child(self.project_button("project-toggle-archive", text, enabled, cx, move |this, _, _| {
            if this.tree.selected() == Some(&key) && this.tree.is_archived(&key) == archived {
                this.tree.set_archived(&key, !archived);
            }
        }).child(text).in_scroll_clip())
    }

    fn render_favorites(&self, enabled: bool, cx: &mut Context<Self>) -> Option<Div> {
        let section = || div().w_full().flex().flex_col();
        let mut list = None;
        for session in self.tree.sessions() {
            let key = &session.key;
            if self.tree.is_archived(key) || !self.is_project_favorite(key) || !session.matches(&self.project.query) { continue; }
            let route = session_route(key);
            let selected = self.tree.selected() == Some(key);
            let title = session_label(session);
            let key = key.clone();
            let open = self.project_button(SharedString::from(format!("favorite-session:{route}")),
                format!("打开 {title}"), enabled, cx, move |this, _, _| {
                    if !this.tree.is_archived(&key) && this.is_project_favorite(&key)
                        && this.tree.session(&key).is_some_and(|s| s.matches(&this.project.query)) {
                        this.request_session_chat(&key);
                    }
                }).w_full().aria_selected(selected).when(selected, |b| b.underline()).child(label(title.into()));
            list = Some(list.unwrap_or_else(section).child(open.in_scroll_clip()));
        }
        list.or_else(|| (!self.tree.is_backend()).then(|| section().child(note(if self.project.query.is_empty() {
            "暂无收藏的会话"
        } else { "没有匹配的收藏" }))))
    }
}

fn search_editor_style(forced: bool, warm: bool) -> InputEditorStyle {
    let foreground = rgb(if forced { 0xffffff } else if warm { WARM_INK } else { 0xe8f4f5 }).into();
    InputEditorStyle {
        foreground, caret: foreground,
        muted_foreground: rgb(if forced { 0xffffff } else if warm { WARM_MUTED } else { 0xb6c8d4 }).into(),
        selection: rgb(if forced { 0x005fcc } else if warm { 0x655e56 } else { 0x496d80 }).into(),
        ..Default::default()
    }
}

fn archive_count(count: String, oneiron: bool, forced: bool) -> Div {
    let count = div().text_size(px(12.)).child(count);
    if oneiron && !forced { return count.text_color(rgb(WARM_MUTED)); }
    count.rounded(px(ARCHIVE_COUNT_RADIUS)).px(px(5.))
        .when(oneiron, |count| count.bg(rgba(0xb9a28b20)))
        .when(!oneiron && forced, |count| count.bg(rgba(0xffffff30)))
        .when(!oneiron && !forced, |count| count.relative().child(surface(SurfaceLevel::Raised, ARCHIVE_COUNT_RADIUS)))
}

fn chevron(open: bool) -> &'static str { if open { "⌄" } else { "›" } }

fn disclosure(button: Button, text: SharedString, open: bool) -> Button {
    button.w_full().gap(px(8.)).aria_expanded(open).child(label(text).flex_1()).child(chevron(open))
}

#[derive(Clone,Copy)]
enum Mark { New, Tools, Archive, Search }

/// Thin foreground marks on the existing sidebar surface. No new lamp or asset.
fn project_icon(mark: Mark, warm: bool) -> impl IntoElement {
    gpui::canvas(|_,_,_|(),move |b,_,window,_| {
        let p=|x:f32,y:f32| gpui::point(b.left()+px(x),b.top()+px(y));
        let mut path=gpui::PathBuilder::stroke(px(1.15));
        let mut line=|points:&[(f32,f32)]| {
            if let Some(&(x,y))=points.first() { path.move_to(p(x,y)); }
            for &(x,y) in &points[1..] { path.line_to(p(x,y)); }
        };
        match mark {
            Mark::New=>{line(&[(1.5,2.),(14.,2.),(14.,11.),(6.,11.),(2.,14.),(2.,2.)]);line(&[(5.,6.5),(10.5,6.5)]);line(&[(7.75,4.),(7.75,9.)]);}
            Mark::Archive=>{line(&[(1.5,3.),(14.5,3.),(14.5,6.),(1.5,6.),(1.5,3.)]);line(&[(3.,6.),(3.,13.5),(13.,13.5),(13.,6.)]);line(&[(6.,8.5),(10.,8.5)]);}
            Mark::Tools=>line(&[(13.,1.5),(10.,4.5),(11.5,6.),(14.5,3.),(14.,7.),(11.5,8.5),(9.,8.2),(4.,14.),(2.,13.8),(1.7,12.),(7.5,6.6),(7.3,4.),(9.,2.),(13.,1.5)]),
            Mark::Search=>{line(&[(10.,10.),(14.,14.)]); path.move_to(p(11.5,6.7));
                for i in 1..=24 { let a=std::f32::consts::TAU*i as f32/24.; path.line_to(p(6.7+4.8*a.cos(),6.7+4.8*a.sin())); }}
        }
        if let Ok(path)=path.build() { window.paint_path(path, rgb(if warm { WARM_MUTED } else { 0xeff5f8 })); }
    }).size(px(16.)).flex_none()
}

fn session_label(session: &Session) -> String { format!("{} · {}", session.name, session.key.source()) }

fn label(text: SharedString) -> Div { div().min_w(px(0.)).truncate().child(text) }

fn note(text: impl Into<SharedString>) -> Div {
    div().h(px(ROW)).flex_none().px(px(6.)).flex().items_center().text_size(px(13.)).child(label(text.into()))
}
