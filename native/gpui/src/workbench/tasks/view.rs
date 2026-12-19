//! Read-only task history, running sessions and detail columns.
use super::*;

impl RustTasksPanel {
    fn history_display(&self) -> &TaskState {
        self.history.as_ref().map_or(&self.display, |h| &h.display)
    }

    fn task_group(&self, history: bool, enabled: bool, cx: &Context<Self>) -> Div {
        let (title, tasks) = if history {
            ("历史分支任务 · 只读", &self.history_display().persisted_tasks)
        } else {
            ("实时任务 · 当前后端", &self.display.tasks)
        };
        let colors = self.palette.colors();
        let mut group = div().flex().flex_col().flex_shrink_0().gap_1().child(title);
        if !history {
            group = group.when_some(self.display.live_task_note(), |d, note| {
                d.child(div().text_color(rgb(colors.muted)).child(note))
            });
        }
        if let Some(tasks) = tasks {
            let progress = dock::Progress::count(tasks);
            group = group.child(progress.caption(self.palette)
                .id(if history { "history-task-summary" } else { "live-task-summary" })
                .role(gpui::Role::Group).aria_label(progress.label()));
            if history || progress.open() {
                for (index, task) in tasks
                    .iter()
                    .enumerate()
                    .filter(|(_, t)| t.state != "deleted")
                {
                    let selection = if history {
                        Selection::History(index)
                    } else {
                        Selection::Live(index)
                    };
                    group = group.child(
                        control_button(
                            (if history { "history-task" } else { "live-task" }, index),
                            self.palette,
                            enabled,
                            self.selection.as_ref() == Some(&selection),
                        )
                        .accessibility_label(task.accessibility_label())
                        .child(div().flex().items_center().min_w_0().gap_2()
                            .child(icons::mark(&task.state, self.palette, icons::SIZE))
                            .children(task.number())
                            .child(div().min_w_0().truncate().child(task.title.clone())))
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.select(selection.clone(), cx)),
                        ),
                    );
                }
            }
        }
        group
    }
}

impl Render for RustTasksPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.palette.colors();
        let now = Instant::now();
        let root = div()
            .id("p4-tasks")
            .w_full()
            .h_full()
            .when(!self.dock, |d| d.max_h(px(640.)))
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .flex()
            .flex_col()
            .gap_2()
            .when(!self.dock, |d| d.p_3())
            .when(self.palette == NativePalette::Contrast, |d| d.bg(rgb(colors.panel)))
            .text_color(rgb(colors.text))
            .text_size(px(13.));
        // Replace only this workbench panel's controls, retaining its state and list scroll.
        if let Some(child) = &self.child {
            if self.focus_child {
                self.close_focus.focus(window, cx);
                self.focus_child = false;
            }
            let close = control("p4-close-child", "关闭只读查看", self.palette, true, false)
                .self_start()
                .track_focus(&self.close_focus)
                .on_click(cx.listener(|this, _, window, cx| {
                    window.blur(cx);
                    this.dismiss_child(cx);
                }));
            return root
                .child(close)
                .child(if child.current(self.transport.scope(), now) {
                    child_session_view::read_only_body(child, &self.child_scroll, self.palette, cx)
                } else {
                    div().child("子会话保留期限已结束。")
                });
        }
        let enabled = self.transport.scope().active;
        let available = enabled && !self.transport.busy();
        if let Some(history) = &self.history {
            return root.child(div().flex().flex_wrap().gap_2().items_center()
                .child(format!("任务历史 · {}", history.title))
                .child(control("row-history-refresh", "刷新只读快照", self.palette, available, false)
                    .on_click(cx.listener(|this, _, _, cx| this.refresh_row_history(cx))))
                .child(control("row-history-close", "返回任务与运行", self.palette, enabled, false)
                    .on_click(cx.listener(|this, _, _, cx| this.close_row_history(cx)))))
                .when_some(self.notice, |d, notice| d.child(div().text_color(rgb(colors.warm)).child(notice)))
                .child(div().flex_1().min_h_0().flex().gap_2()
                    .child(task_column(self.palette, colors.surface, cx)
                        .child(panel_style::scroll_viewport("row-history-tree", &self.tree_scroll, self.palette, cx)
                            .size_full().p_2().child(self.task_group(true, enabled, cx))))
                    .child(task_column(self.palette, colors.background, cx)
                        .child(panel_style::scroll_viewport("row-history-detail", &self.detail_scroll, self.palette, cx)
                            .size_full().p_2().child(self.render_detail()))));
        }
        if self.dock {
            return root.child(self.dock_page(window, cx));
        }
        let refresh = control(
            "p4-tasks-refresh",
            "刷新只读快照",
            self.palette,
            available,
            false,
        )
        .on_click(cx.listener(|this, _, _, cx| this.request(Read::Snapshot, cx)));
        let mut tree = panel_style::scroll_viewport("task-tree", &self.tree_scroll, self.palette, cx)
            .size_full()
            .min_h_0()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_3()
            .p_2()
            .child(self.task_group(false, enabled, cx))
            .child(self.task_group(true, enabled, cx));
        let mut runs = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap_1()
            .child("运行 · 当前后端有限窗口")
            .when_some(self.display.run_window_note(), |d, note| d.child(note));
        for run in &self.display.runs {
            let id = run.id.clone();
            let selection = Selection::Run(id.clone());
            runs = runs.child(
                control(
                    (
                        ElementId::from("task-run"),
                        gpui::SharedString::from(id.clone()),
                    ),
                    format!("{} · {}", run.state, run.id),
                    self.palette,
                    enabled,
                    self.selection.as_ref() == Some(&selection),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.select(selection.clone(), cx);
                    if !this.display.runs_unknown {
                        this.request(Read::Run(id.clone()), cx);
                    }
                })),
            );
        }
        tree = tree.child(runs);
        let mut children = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap_1()
            .child("子会话 · 临时只读");
        let listed: Vec<_> = self
            .display
            .children
            .iter()
            .filter(|c| c.deadline.is_none_or(|d| d > now))
            .collect();
        if listed.is_empty() {
            if self.children_current {
                children = children.child("暂无保留的子会话");
            }
        } else if !self.children_current {
            children = children.child("既有快照");
        }
        for child in listed {
            let child = child.clone();
            children = children.child(
                control(
                    (
                        ElementId::from("task-child"),
                        gpui::SharedString::from(child.id.clone()),
                    ),
                    format!("{} · {}", child.state, child.name),
                    self.palette,
                    available && self.children_current,
                    false,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.children_current && child.deadline.is_none_or(|d| d > Instant::now()) {
                        this.request(Read::Child(child.clone()), cx);
                    }
                })),
            );
        }
        tree = tree.child(children);
        let detail = panel_style::scroll_viewport("task-detail", &self.detail_scroll, self.palette, cx)
            .size_full()
            .min_h_0()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            .child(self.render_detail());
        root.child(
            div()
                .flex_shrink_0()
                .flex()
                .flex_wrap()
                .gap_2()
                .items_center()
                .child("任务与运行")
                .child(refresh),
        )
        .when_some(self.notice, |d, notice| {
            d.child(
                div()
                    .flex_shrink_0()
                    .text_color(rgb(colors.warm))
                    .child(notice),
            )
        })
        .child(
            div()
                .flex_1()
                .min_h_0()
                .min_w_0()
                .flex()
                .gap_2()
                .child(task_column(self.palette, colors.surface, cx).child(tree))
                .child(task_column(self.palette, colors.background, cx).child(detail)),
        )
    }
}

impl RustTasksPanel {
    fn render_detail(&self) -> Div {
        let detail = div().flex().flex_col().flex_shrink_0().gap_2();
        match &self.selection {
            Some(Selection::Live(i) | Selection::History(i)) => {
                let history = matches!(self.selection, Some(Selection::History(_)));
                let (label, tasks) = if history {
                    ("历史任务详情 · 分支快照", &self.history_display().persisted_tasks)
                } else if self.display.task_unknown {
                    ("实时任务详情 · 既有快照", &self.display.tasks)
                } else {
                    ("实时任务详情 · 当前后端", &self.display.tasks)
                };
                if let Some(task) = tasks.as_ref().and_then(|t| t.get(*i)) {
                    return detail
                        .child(label)
                        .child(div().id("task-detail-title").role(gpui::Role::Group)
                            .aria_label(task.accessibility_label()).flex().items_start().gap_2()
                            .child(icons::mark(&task.state, self.palette, icons::SIZE))
                            .children(task.number())
                            .child(div().min_w_0().whitespace_normal().child(task.title.clone())))
                        .when_some(task.reason.clone(), |d, text| d.child(text))
                        .children(task.dependency_row(self.palette))
                        .when_some(task.active_form.clone().filter(|_| task.state == "in_progress"), |d, text| d.child(text))
                        .when_some(task.description.clone(), |d, text| d.child(text));
                }
            }
            Some(Selection::Run(id)) => {
                if let Some(run) = self.display.runs.iter().find(|r| r.id == *id) {
                    return detail
                        .child(if self.display.runs_unknown {
                            "运行详情 · 既有快照"
                        } else {
                            "运行详情 · 当前后端有限窗口"
                        })
                        .child(run.id.clone())
                        .child(run.state.clone())
                        .child(
                            run.total
                                .map_or_else(|| "Token：待确认".into(), |n| format!("Token：{n}")),
                        )
                        .children(
                            run.tools.iter().map(|t| {
                                div().child(format!("工具记录 · {} · {}", crate::history_projection::display_tool_name(&t.name), t.state))
                            }),
                        );
                }
            }
            None => {}
        }
        detail
    }
}

fn task_column(palette: NativePalette, solid: u32, cx: &gpui::App) -> Div {
    // Keep the material fixed to the viewport, outside its scrolling children.
    panel_style::raised(div().flex_1().min_w_0().min_h_0(), palette, solid, 8., cx)
}
