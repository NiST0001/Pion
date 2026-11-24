//! Ordinary-session tools. Search and new drafts are local in both modes.
use gpui::{App, Context, Div, ElementId, Entity, EntityInputHandler, Focusable, Role, SharedString, Subscription, Window, div, prelude::*, px, rgb, rgba};
use gpui_base::{Button, input::{Input, InputAccessibility, InputEditorStyle, InputEvent, InputState}};

mod dialogs;
pub(super) mod visible_action;
use visible_action::ClipAction;
use crate::controls::primary_activation;

use super::{NewDraftIntent, SidebarView, organizer::OrganizerPage, session_route, tree::{Session, SessionFilter, SessionSort}};

const SEARCH_LABEL: &str = "搜索会话";
const ROW: f32 = 30.;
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
    saw_preedit: bool,
    armed: Option<gpui::Point<gpui::Pixels>>,
    pub(super) query: String,
    quick_open: bool,
    manage: bool,
    list_controls_open: bool,
    pub(super) task_history: Option<crate::glass_window::RowTaskHistory>,
    pub(super) task_history_available: bool,
    modal: dialogs::ProjectDialogs,
    triggers: [gpui::FocusHandle; 2],
    picker_trigger: gpui::FocusHandle,
    picker_press: Option<gpui::Point<gpui::Pixels>>,
    favorites_open: bool,
    _observe: Subscription,
    _events: Subscription,
}

impl ProjectNavigation {
    pub(super) fn retire_press(&mut self) { self.armed = None; self.picker_press = None; }

    pub(super) fn new(window: &mut Window, cx: &mut Context<SidebarView>, forced: bool) -> Self {
        let input = cx.new(|cx| {
            let mut state = InputState::new(window, cx).placeholder(SEARCH_LABEL);
            let foreground = rgb(if forced { 0xffffff } else { 0xe8f4f5 }).into();
            state.set_editor_style(InputEditorStyle {
                foreground, caret: foreground,
                muted_foreground: rgb(if forced { 0xffffff } else { 0xb6c8d4 }).into(),
                selection: rgb(if forced { 0x005fcc } else { 0x496d80 }).into(),
                ..Default::default()
            });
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
        Self { input, saw_preedit: false, armed: None, query: String::new(), quick_open: true, manage: false,
            list_controls_open: false, task_history: None, task_history_available: false,
            modal: Default::default(), triggers: std::array::from_fn(|_| cx.focus_handle()),
            picker_trigger: cx.focus_handle(), picker_press: None, favorites_open: true, _observe: observe, _events: events }
    }
}

impl SidebarView {
    pub(crate) fn project_input_focused(&self, window: &Window, cx: &App) -> bool {
        self.project.input.read(cx).focus_handle(cx).is_focused(window)
    }

    /// `admit` consumes a recently observed preedit only after higher-priority gates pass.
    pub(crate) fn project_composing(&mut self, window: &mut Window, cx: &mut Context<Self>, admit: bool) -> bool {
        let marked = self.project.input.update(cx, |input, cx| input.marked_text_range(window, cx).is_some());
        let blocked = self.project.saw_preedit || marked;
        if admit { self.project.saw_preedit = marked; }
        blocked
    }

    pub(super) fn guard_project_press(&mut self, event: &gpui::MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let allowed = event.button == gpui::MouseButton::Left && !self.project_dialog_open() && self.session_rows_enabled()
            && !crate::glass_window::RootView::project_action_blocked(&cx.entity(),window,cx,true)
            && !self.project_composing(window,cx,true);
        self.project.armed = allowed.then_some(event.position);
        if !allowed { window.prevent_default(); cx.stop_propagation(); }
    }

    pub(super) fn project_activate(&mut self, event:&gpui::ClickEvent,window:&mut Window,cx:&mut Context<Self>)->bool {
        let press=self.project.armed.take();
        !self.project_dialog_open() && primary_activation(event) && !matches!(event,gpui::ClickEvent::Mouse(e) if press!=Some(e.down.position))
            && !crate::glass_window::RootView::project_action_blocked(&cx.entity(),window,cx,true)
            && !self.project_composing(window,cx,true)
    }

    fn project_button(
        &self, id: impl Into<ElementId>, label: impl Into<SharedString>, enabled: bool,
        cx: &mut Context<Self>, action: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Button {
        let label: SharedString = label.into();
        let forced = self.forced_colors;
        let backend = self.tree.is_backend();
        Button::new(id).h(px(ROW)).min_w(px(0.)).rounded(px(5.))
            .px(px(6.)).text_size(px(14.)).justify_start().items_center()
            .text_color(rgb(if forced { 0xffffff } else { 0xe8f4f5 }))
            .hover(move |style| style.bg(if forced { rgba(0xffffff30) } else { rgba(0x8ebad52a) }))
            .focus_visible(|style| style.underline())
            .disabled(!enabled).accessibility_label(label)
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
        if changed && (self.tree.filter != SessionFilter::All || !self.session_order_manual()) {
            self.session_scroll.cancel();
        }
        changed
    }

    pub(crate) fn session_order_manual(&self) -> bool { self.tree.sort == SessionSort::Manual }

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
        let manage = self.project.manage;
        let expanded = self.project.quick_open;
        div().flex_none().flex().gap(px(2.))
            .when(self.tree.is_backend(), |header| header.child(self.project_picker_button(enabled, cx).in_scroll_clip()))
            .child(self.project_button("project-manage", "整理所选会话", enabled, cx, |this, _, _| {
                this.project.manage = !this.project.manage;
            }).aria_expanded(manage).child("···").in_scroll_clip())
            .child(self.project_button("project-tools-toggle", "折叠或展开快捷操作", enabled, cx, |this, _, _| {
                this.project.quick_open = !this.project.quick_open;
            }).aria_expanded(expanded).child(chevron(expanded)).in_scroll_clip())
    }

    fn project_picker_button(&self, enabled: bool, cx: &mut Context<Self>) -> Button {
        use crate::glass_window::project_picker::OpenProjectPicker;
        let palette = if self.forced_colors { crate::theme::NativePalette::Contrast } else { Default::default() };
        crate::workbench_controls::button("project-picker-open", "项目…", palette).h(px(ROW))
            .disabled(!enabled).track_focus(&self.project.picker_trigger)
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
        self.select_session_row(&key);
        if let Some(cwd) = self.tree.backend_project() {
            self.shared.borrow_mut().request_chat = false;
            cx.emit(NewDraftIntent { cwd: cwd.to_owned(), route: session_route(&key) });
        } else {
            self.shared.borrow_mut().request_chat = true;
        }
        cx.notify();
        true
    }

    pub(super) fn render_project_tools(&mut self, gutter: f32, enabled: bool, window: &mut Window, cx: &mut Context<Self>) -> Div {
        if !enabled { self.project.armed=None; }
        let input = self.project.input.clone();
        self.project.saw_preedit = input.update(cx, |editor, cx| editor.marked_text_range(window, cx).is_some());
        let mut body = div().w_full().px(px(gutter)).flex_none().flex().flex_col()
            .text_color(rgb(if self.forced_colors { 0xffffff } else { 0xbdcdd8 }));
        let backend = self.tree.is_backend();
        if self.tree.can_new_draft() && (backend || self.project.quick_open) {
            let description = if backend { "新建会话" } else { "新建会话，仅内存" };
            let new = self.project_button("project-new-session", description, enabled, cx, |this, window, cx| {
                this.create_project_draft(window, cx);
            }).flex_1().gap(px(8.)).child(project_icon(Mark::New)).child(label("新建会话".into()));
            let mut actions = div().w_full().flex().items_center().child(new.in_scroll_clip());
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
            body = body.child(tools.w_full().gap(px(8.)).child(project_icon(Mark::Tools)).child("技能与工具").in_scroll_clip())
                .child(archived.w_full().gap(px(8.)).child(project_icon(Mark::Archive)).child("样本归档")
                    .child(div().rounded(px(8.)).px(px(5.)).text_size(px(12.)).bg(rgba(0x96afbf30)).child(count.to_string()))
                    .in_scroll_clip());
        }
        if backend {
            let intent = self.organizer_intent(OrganizerPage::Archive);
            let count = self.tree.archive_count();
            let pending = self.archived_pending_count();
            let description = count.map_or_else(|| "归档，数量待读取".to_string(), |n| format!("归档，{n} 个会话"));
            let archived = self.project_button("project-archive", if pending == 0 { description } else { format!("{description}，{pending} 个会话有待处理请求") },
                enabled && intent.is_some(), cx, move |this, _, cx| { if let Some(intent) = &intent { this.emit_organizer(intent, cx); } });
            body = body.child(archived.w_full().gap(px(8.)).child(project_icon(Mark::Archive)).child("归档")
                .child(div().rounded(px(8.)).px(px(5.)).text_size(px(12.)).bg(rgba(0x96afbf30))
                    .child(count.map_or_else(|| "—".to_string(), |n| n.to_string())))
                .when(pending > 0, |b| b.child(format!("待处理 {pending}"))).in_scroll_clip());
        }
        let mut search = div().id("project-search").key_context("PionProjectSearch").h(px(ROW)).flex_none().flex().items_center().px(px(6.))
            .border_1().rounded(px(5.)).border_color(if self.forced_colors { rgba(0xffffffff) } else { rgba(0xa5d9fa60) })
            .text_size(px(14.)).min_w(px(0.)).gap(px(7.)).overflow_hidden().bg(rgba(0x9eb0bb1b)).child(project_icon(Mark::Search));
        if enabled {
            search = search.child(div().flex_1().min_w(px(0.)).child(Input::new(&input)));
        } else {
            let value = input.read(cx).value();
            search = search.child(label(if value.is_empty() { SEARCH_LABEL.into() } else { value }));
        }
        body = body.child(search);
        if backend { body = body.child(self.render_session_list_controls(enabled, cx)); }
        if self.project.manage {
            body = body.child(self.render_manage(enabled, cx));
        }
        if backend {
            use super::favorites::FavoriteStatus::*;
            body = match self.favorite_status() {
                Loading => body.child(note("正在读取收藏…")),
                Saving => body.child(note("正在保存收藏…")),
                Failed => body.child(self.project_button("project-reload-favorites", "收藏未更新，重新读取", enabled, cx,
                    |this, _, _| this.reload_favorites()).w_full().child(label("收藏未更新 · 重新读取".into())).in_scroll_clip()),
                Unavailable => body.child(note("收藏连接不可用")),
                Ready => body,
            };
        }
        let open = self.project.favorites_open;
        let favorite = self.project_button("project-favorites", "收藏", enabled, cx, |this, _, _| {
            this.project.favorites_open = !this.project.favorites_open;
        });
        body.child(disclosure(favorite, "收藏".into(), open).in_scroll_clip())
            .when(open, |body| body.child(self.render_favorites(enabled, cx)))
    }

    fn render_session_list_controls(&self, enabled: bool, cx: &mut Context<Self>) -> Div {
        let open = self.project.list_controls_open;
        let filter = self.tree.filter;
        let sort = self.tree.sort;
        let filter_label = FILTERS.iter().find(|(value, _)| *value == filter).map_or("", |(_, text)| *text);
        let sort_label = SORTS.iter().find(|(value, _)| *value == sort).map_or("", |(_, text)| *text);
        let summary = format!("筛选：{filter_label} · 排序：{sort_label}");
        let trigger = self.project_button("session-list-controls", summary.clone(), enabled, cx, |this, _, _| {
            this.project.list_controls_open = !this.project.list_controls_open;
        });
        let mut controls = div().w_full().flex().flex_col()
            .child(disclosure(trigger, summary.into(), open).in_scroll_clip());
        if open {
            let mut filters = div().flex().flex_wrap();
            for (index, (value, text)) in FILTERS.into_iter().enumerate() {
                filters = filters.child(self.project_button(("session-filter", index), text, enabled, cx,
                    move |this, _, _| this.tree.filter = value)
                    .aria_selected(filter == value).when(filter == value, |b| b.underline()).child(text).in_scroll_clip());
            }
            let mut sorts = div().flex().flex_wrap();
            for (index, (value, text)) in SORTS.into_iter().enumerate() {
                sorts = sorts.child(self.project_button(("session-sort", index), text, enabled, cx,
                    move |this, _, _| this.tree.sort = value)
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

    fn render_favorites(&self, enabled: bool, cx: &mut Context<Self>) -> Div {
        let mut list = div().w_full().flex().flex_col();
        let mut any = false;
        for session in self.tree.sessions() {
            let key = &session.key;
            if self.tree.is_archived(key) || !self.is_project_favorite(key) || !session.matches(&self.project.query) { continue; }
            any = true;
            let route = session_route(key);
            let selected = self.tree.selected() == Some(key);
            let title = session_label(session);
            let key = key.clone();
            let open = self.project_button(SharedString::from(format!("favorite-session:{route}")),
                format!("打开 {title}"), enabled, cx, move |this, _, _| {
                    if !this.tree.is_archived(&key) && this.is_project_favorite(&key)
                        && this.tree.session(&key).is_some_and(|s| s.matches(&this.project.query)) {
                        this.select_session_row(&key);
                        this.shared.borrow_mut().request_chat = true;
                    }
                }).w_full().aria_selected(selected).when(selected, |b| b.underline()).child(label(title.into()));
            list = list.child(open.in_scroll_clip());
        }
        list.when(!any, |list| list.child(note(if self.project.query.is_empty() {
            "暂无收藏的会话"
        } else { "没有匹配的收藏" })))
    }
}

fn chevron(open: bool) -> &'static str { if open { "⌄" } else { "›" } }

fn disclosure(button: Button, text: SharedString, open: bool) -> Button {
    button.w_full().gap(px(8.)).aria_expanded(open).child(label(text).flex_1()).child(chevron(open))
}

#[derive(Clone,Copy)]
enum Mark { New, Tools, Archive, Search }

/// Thin foreground marks on the existing sidebar surface. No new lamp or asset.
fn project_icon(mark:Mark)->impl IntoElement {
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
        if let Ok(path)=path.build() { window.paint_path(path,rgb(0xeff5f8)); }
    }).size(px(16.)).flex_none()
}

fn session_label(session: &Session) -> String { format!("{} · {}", session.name, session.key.source()) }

fn label(text: SharedString) -> Div { div().min_w(px(0.)).truncate().child(text) }

fn note(text: impl Into<SharedString>) -> Div {
    div().h(px(ROW)).flex_none().px(px(6.)).flex().items_center().text_size(px(13.)).child(label(text.into()))
}
