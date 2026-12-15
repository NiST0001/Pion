//! Current-session task tab. The history workbench keeps its separate master/detail view.
use super::*;
use crate::activation::primary_activation;
use gpui::{FontWeight, Role};

#[cfg(all(test, target_os = "linux"))]
#[derive(Default)]
pub(super) struct CardLayout(pub(super) std::cell::RefCell<Vec<gpui::Bounds<gpui::Pixels>>>);
#[cfg(all(test, target_os = "linux"))]
impl gpui::Global for CardLayout {}

#[derive(Default)]
pub(super) struct Progress { done: usize, active: usize, pending: usize, blocked: usize, waiting: usize, cancelled: usize }
impl Progress {
    pub(super) fn count(tasks: &[Task]) -> Self {
        let mut counts = Self::default();
        for task in tasks {
            match task.state.as_str() {
                "completed" => counts.done += 1,
                "in_progress" => counts.active += 1,
                "pending" => counts.pending += 1,
                "waiting" => counts.waiting += 1,
                "blocked" => counts.blocked += 1,
                "cancelled" => counts.cancelled += 1,
                _ => {}
            }
        }
        counts
    }
    fn total(&self) -> usize { self.done + self.active + self.pending + self.blocked + self.waiting }
    pub(super) fn open(&self) -> bool { self.done < self.total() }
    pub(super) fn label(&self) -> String {
        match (self.total(), self.cancelled) {
            (0, 0) => "无任务".into(),
            (0, n) => format!("已取消 {n} 项"),
            (total, 0) => format!("已完成 {} / {total}", self.done),
            (total, n) => format!("已完成 {} / {total} · 已取消 {n} 项", self.done),
        }
    }

    pub(super) fn caption(&self, palette: NativePalette) -> Div {
        let total = self.total();
        div().flex().flex_wrap().items_center().gap_2()
            .when(total > 0, |d| d.child(format!("进度  {} / {total}", self.done)))
            .when(self.cancelled > 0, |d| d.child(div().flex().items_center().gap_1().flex_none()
                .child(icons::mark("cancelled", palette, 20.)).child(self.cancelled.to_string())))
            .when(total == 0 && self.cancelled == 0, |d| d.child("无任务"))
    }

    fn summary(&self, palette: NativePalette, cx: &gpui::App) -> Div {
        let total = self.total();
        let fraction = self.done as f32 / total as f32;
        let meter = panel_style::slider_track(palette, Some(fraction), rgb(palette.slider_colors().fill))
            .id("task-progress").w_full().h(px(7.)).overflow_hidden().role(Role::ProgressIndicator)
            .aria_label(self.label()).aria_min_numeric_value(0.).aria_max_numeric_value(total as f64)
            .aria_numeric_value(self.done as f64);
        let mut counts = div().flex().flex_wrap().gap_x_5().gap_y_1();
        for (state, n) in [("in_progress", self.active), ("pending", self.pending), ("waiting", self.waiting),
            ("blocked", self.blocked), ("completed", self.done)] {
            if n == 0 && matches!(state, "waiting" | "blocked") { continue; }
            counts = counts.child(div().id((ElementId::from("task-count"), state)).role(Role::Group)
                .aria_label(format!("{} {n} 项", task_status(state)))
                .flex().items_center().gap_2().flex_none().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD)
                .child(icons::mark(state, palette, icons::SIZE)).child(n.to_string()));
        }
        panel_style::settings_surface(palette, cx).flex_none().gap(px(14.))
            .child(div().flex().flex_wrap().items_center().justify_between().gap_2()
                .child(self.caption(palette).text_size(px(18.)).font_weight(FontWeight::MEDIUM))
                .child(div().text_size(px(28.)).font_weight(FontWeight::SEMIBOLD)
                    .child(format!("{}%", 100 * self.done / total))))
            .child(meter).child(counts)
    }
}

impl RustTasksPanel {
    fn task_card(&self, task: &Task, selection: Selection, window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let palette = self.palette;
        let colors = palette.colors();
        let selected = self.selection.as_ref() == Some(&selection);
        let id = match selection {
            Selection::Live(i) => ElementId::from(("live-task", i)),
            Selection::History(i) => ElementId::from(("history-task", i)),
            Selection::Run(_) => unreachable!(),
        };
        let description = task.description.as_deref().filter(|s| *s != task.title);
        let action = task.active_form.as_deref().filter(|s| *s != task.title && Some(*s) != description);
        let expandable = description.is_some();
        let mut text = div().flex().flex_col().flex_1().min_w_0().gap(px(5.)).whitespace_normal()
            .child(div().flex().items_start().gap_2().min_w_0()
                .text_color(rgb(if task.state == "completed" { colors.muted } else { colors.text }))
                .children(task.number())
                .child(div().flex_1().min_w_0().text_size(px(16.)).line_height(px(26.))
                    .font_weight(FontWeight::MEDIUM).child(task.title.clone())));
        if let Some(form) = action.filter(|_| task.state == "in_progress") {
            text = text.child(panel_style::settings_hint(form, palette));
        }
        if let Some(reason) = &task.reason {
            text = text.child(panel_style::settings_hint(reason, palette));
        }
        text = text.children(task.dependency_row(palette));
        if let Some(body) = description.filter(|_| selected) {
            text = text.child(div().pt_1().text_size(px(15.)).line_height(px(23.)).child(body.to_owned()));
        }
        let row = div().w_full().min_w_0().flex().items_start().gap(px(14.))
            .child(icons::mark(&task.state, palette, icons::SIZE)).child(text)
            .when(expandable, |d| d.child(div().flex_none().text_color(rgb(colors.muted))
                .text_size(px(18.)).child(if selected { "⌄" } else { "›" })));
        let card = div().w_full().min_w_0().flex_none().rounded(px(16.))
            .when(palette == NativePalette::Contrast, |d| d.bg(rgb(colors.raised)).border_1().border_color(rgb(colors.border)));
        let key = task.id.as_ref().and_then(|id| id.parse::<u64>().ok());
        let card = card.on_mouse_down(gpui::MouseButton::Right, cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
            this.open_menu(key, event.position, window, cx);
            cx.stop_propagation();
        }));
        let card = card.id((id.clone(), "card"))
            .when(!expandable, |d| d.role(Role::Group).aria_label(task.accessibility_label()));
        let card = panel_style::card_feedback(card, id.clone(),
            self.transport.scope().selection, true, 16., palette, window, cx);
        if !expandable { return card.child(row.p(px(16.))).into_any_element(); }
        let button = Button::new(id.clone()).w_full().min_w_0().h_auto().p(px(16.)).rounded(px(16.))
            .border_0().aria_expanded(selected).accessibility_label(task.accessibility_label())
            .focus_visible(|style| style.underline()).child(row)
            .on_click(cx.listener(move |this, event, _, cx| {
                if !primary_activation(event) { return; }
                if this.selection.as_ref() == Some(&selection) {
                    this.selection = None;
                    cx.notify();
                } else { this.select(selection.clone(), cx); }
            }));
        card.child(button).into_any_element()
    }

    pub(super) fn dock_page(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let palette = self.palette;
        let scope = self.transport.scope();
        let history = self.display.task_unknown && self.display.persisted_tasks.is_some();
        let tasks = if history { &self.display.persisted_tasks } else { &self.display.tasks };
        let source = if !scope.active { "" } else if history { if self.display.scope.is_some() { "当前分支 · 已保存" } else { "" } }
            else if self.display.task_unknown { self.display.live_task_note().unwrap_or("") }
            else { "当前会话 · 实时更新" };
        let mut header = panel_style::settings_header("会话任务", source, palette);
        if scope.active {
            let available = !self.transport.busy();
            let id = "p4-tasks-refresh";
            let refresh = control(id, "刷新", palette, available, false).px_4().py_2().rounded(px(10.))
                .on_click(cx.listener(|this, event, _, cx| {
                    if primary_activation(event) { this.request(Read::Snapshot, cx); }
                }));
            header = header.child(self.task_action("new", "＋ 新增任务", None, window, cx))
                .child(panel_style::card_feedback(refresh, id.into(), scope.selection, available, 10., palette, window, cx));
        }
        let mut page = panel_style::settings_page(palette).flex_none().max_w(px(880.)).child(header)
            .when_some(self.notice, |d, notice| d.child(div().text_color(rgb(palette.colors().warm)).child(notice)));
        if history && !source.is_empty() {
            page = page.child(panel_style::settings_hint(source, palette));
        }
        if let Some(form) = &self.form {
            page = page.child(self.task_form(form, window, cx));
        }
        if !scope.active {
            page = page.child(panel_style::settings_card("选择一个会话", "从侧栏打开会话，查看它的任务和进度。", palette, cx));
        } else if let Some(tasks) = tasks {
            let progress = Progress::count(tasks);
            if progress.total() == 0 {
                page = page.child(if progress.cancelled > 0 {
                    panel_style::settings_surface(palette, cx).child(progress.caption(palette)
                        .id("tasks-cancelled").role(Role::Group).aria_label(progress.label()))
                } else {
                    panel_style::settings_card("暂无任务", "会话中创建的任务会显示在这里。", palette, cx)
                });
            } else {
                page = page.child(progress.summary(palette, cx));
                if progress.done > 0 {
                    page = page.child(div().flex().justify_end().child(
                        self.task_action("clearCompleted", "清除已完成", None, window, cx)));
                }
            }
            if history || progress.open() {
                let mut list = div().flex().flex_col().w_full().min_w_0().flex_none().gap(px(9.));
                for (i, task) in tasks.iter().enumerate().filter(|(_, t)| t.state != "deleted") {
                    let selection = if history { Selection::History(i) } else { Selection::Live(i) };
                    list = list.child(self.task_card(task, selection, window, cx));
                }
                #[cfg(all(test, target_os = "linux"))]
                let list = list.on_children_prepainted(|rows, _, cx| {
                    if let Some(layout) = cx.try_global::<CardLayout>() { layout.0.replace(rows.to_vec()); }
                });
                page = page.child(list);
            }
        }
        panel_style::scroll_viewport("current-session-tasks", &self.tree_scroll, palette, cx)
            .size_full().min_h_0().flex().flex_col()
            .on_mouse_down(gpui::MouseButton::Right, cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                this.open_menu(None, event.position, window, cx);
                cx.stop_propagation();
            }))
            .child(page).children(self.task_menu(window, cx))
    }
}
