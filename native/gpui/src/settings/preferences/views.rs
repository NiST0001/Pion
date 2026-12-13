use super::*;
use data::{THEMES, number};
use gpui::{AnyElement, Div, ElementId, Render, rgb};
use gpui_base::Button;
use panel_style::{
    PickerChoice, PickerView, settings_card as card, settings_header as header,
    settings_hint as hint, settings_row as row,
};

impl PreferencesPanel {
    fn action(
        &self,
        id: impl Into<ElementId>,
        label: impl Into<gpui::SharedString>,
        enabled: bool,
        selected: bool,
        action: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Button {
        let id = id.into();
        let stamp = self.stamp.clone();
        let button = controls::button(id.clone(), label, self.palette).disabled(!enabled)
            .text_size(px(14.)).font_weight(gpui::FontWeight::MEDIUM)
            .when(selected, |b| b.text_color(rgb(self.palette.selection_ink()))
                .styles(|s| s.disabled(|d| d.opacity(1.))));
        panel_style::panel_feedback(
            button,
            id,
            Rc::as_ptr(&stamp) as usize as u64,
            enabled,
            selected,
            self.palette,
            window,
            cx,
        )
        .on_click(cx.listener(move |panel, _, window, cx| {
            if enabled && panel.scope.active && Rc::ptr_eq(&stamp, &panel.stamp) {
                action(panel, window, cx);
            }
        }))
    }
    fn choice(
        &self,
        kind: Picker,
        title: String,
        values: &[(&str, &str)],
        enabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (index, id, key) = match kind {
            Picker::Density => (0, "preferences-density", "sessionPreviewDensity"),
            Picker::Steering => (1, "preferences-steering", "steeringMode"),
            Picker::FollowUp => (2, "preferences-followup", "followUpMode"),
        };
        let stamp = self.stamp.clone();
        self.picker.render(
            PickerView {
                kind,
                id,
                title,
                choices: values
                    .iter()
                    .map(|(value, label)| PickerChoice {
                        label: label.to_string(),
                        value: value.to_string(),
                    })
                    .collect(),
                enabled,
                focus: &self.focus[index],
                palette: self.palette,
                group: |_| None,
            },
            move |panel: &mut Self| {
                (Rc::ptr_eq(&stamp, &panel.stamp) && panel.enabled()).then_some(&mut panel.picker)
            },
            |_| {},
            move |panel, value, cx| {
                if kind == Picker::Density {
                    panel.submit("display.set", json!({"patch":{key:value}}), cx);
                } else {
                    panel.session_patch(key, json!(value), cx);
                }
            },
            window,
            cx,
        )
    }
    fn general_view(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let enabled = self.enabled() && self.display.is_some();
        let mut metrics = card("统计显示", "只影响展示；费用为 SDK 估算。", p, cx);
        for (index, key, label, detail, value) in [
            (
                0,
                "showDuration",
                "显示用时",
                "各轮真实记录的耗时",
                self.display
                    .as_ref()
                    .and_then(|d| d.preferences.show_duration)
                    .unwrap_or(true),
            ),
            (
                1,
                "showCost",
                "显示估算费用",
                "各轮已加载消息的 SDK 估算，缺失部分单独标明",
                self.display
                    .as_ref()
                    .and_then(|d| d.preferences.show_cost)
                    .unwrap_or(true),
            ),
        ] {
            metrics = metrics.child(row(label, detail, p).child(self.action(
                ("preferences-metric", index as usize),
                if self.preview_about.is_some() { "仅供预览" } else if value { "开启" } else { "关闭" },
                enabled,
                self.display.is_some() && value,
                move |panel, _, cx| panel.submit("display.set", json!({"patch":{key:!value}}), cx),
                window,
                cx,
            )));
        }
        let density = self
            .display
            .as_ref()
            .and_then(|d| d.preferences.session_preview_density.as_deref())
            .unwrap_or("detailed");
        let density_label = if self.preview_about.is_some() {
            "仅供预览"
        } else {
            match density {
                "compact" => "紧凑",
                "comfortable" => "舒适",
                _ => "详细",
            }
        };
        let mut history = card("会话列表与历史", "按自己的阅读节奏调整信息密度。", p, cx).child(
            row("会话预览程度", "调整侧栏会话条目显示的信息量", p).child(self.choice(
                Picker::Density,
                density_label.into(),
                &[
                    ("compact", "紧凑"),
                    ("comfortable", "舒适"),
                    ("detailed", "详细"),
                ],
                enabled,
                window,
                cx,
            )),
        );
        for (index, key, title, detail, min, max) in [
            (
                1,
                "historyNavGap",
                "历史导航条间距",
                "logical px",
                2,
                16,
            ),
            (
                2,
                "historyNavMaxVisible",
                "历史导航最大条数",
                "其余标记可滚动浏览",
                8,
                120,
            ),
        ] {
            let editor = &self.editors[index];
            let value = number(editor.input.read(cx).value().as_ref(), min, max);
            let composing = editor.input.update(cx, |input, cx| {
                input.marked_text_range(window, cx).is_some()
            });
            let save = self.action(
                ("preferences-number-save", index),
                "保存",
                enabled && value.is_some() && editor.dirty && !composing,
                false,
                move |panel, window, cx| {
                    if panel.editors[index].input.update(cx, |input, cx| {
                        input.marked_text_range(window, cx).is_some()
                    }) {
                        return;
                    }
                    if let Some(value) = number(
                        panel.editors[index].input.read(cx).value().as_ref(),
                        min,
                        max,
                    ) {
                        panel.submit("display.set", json!({"patch":{key:value}}), cx);
                    }
                },
                window,
                cx,
            );
            history = history.child(
                row(title, detail, p).child(
                    div()
                        .w(px(200.))
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(panel_style::input(&editor.input, p, cx))
                        .child(save),
                ),
            );
        }
        let mut links = card(
            "更多偏好",
            "使用现有独立页面管理通知、采集与默认行为。",
            p,
            cx,
        );
        for (index, page, label, detail) in [
            (
                0,
                "notifications",
                "系统通知",
                "完成提醒与权限提醒；摘要可能显示在锁屏",
            ),
            (1, "usage", "使用总览", "后台自动采集与长期本地账本"),
            (2, "questions", "提问设置", "选项和自定义回答行为"),
            (3, "subagents", "子代理", "默认模型、思考等级与并发限制"),
        ] {
            links = links.child(row(label, detail, p).child(self.action(
                ("preferences-link", index as usize),
                "打开",
                self.scope.active,
                false,
                move |_, _, cx| cx.emit(PreferencesEvent::Navigate { page }),
                window,
                cx,
            )));
        }
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(metrics)
            .child(history)
            .child(links)
    }
    fn session_view(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let enabled = self.session_enabled();
        let mut current = card(
            "当前会话",
            "名称与工具操作复用工作区的现有命令入口。",
            p,
            cx,
        );
        if let Some(session) = &self.session {
            if !session.writable() {
                current = current.child(hint(
                    "当前会话尚无已运行的 Agent。可阅读信息，行为变更在运行时可用后开放。",
                    p,
                ));
            }
            current = current.child(session_info(session, p));
        }
        let input = &self.editors[0].input;
        let name = input.read(cx).value().trim().to_string();
        let composing = input.update(cx, |input, cx| {
            input.marked_text_range(window, cx).is_some()
        });
        let save = self.action(
            "preferences-name-save",
            "保存名称",
            enabled && !composing && !name.is_empty() && self.editors[0].dirty,
            false,
            |panel, window, cx| {
                if panel.editors[0].input.update(cx, |input, cx| {
                    input.marked_text_range(window, cx).is_some()
                }) {
                    return;
                }
                let name = panel.editors[0].input.read(cx).value().trim().to_string();
                if !name.is_empty() {
                    panel.command(format!("/name {name}"), cx);
                }
            },
            window,
            cx,
        );
        current = current.child(
            row("会话名称", "显示在标题栏和会话列表", p).child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .w_full()
                    .child(panel_style::input(input, p, cx))
                    .child(save),
            ),
        );
        let mut behavior = card(
            "消息与生命周期",
            "读取已有运行时的实际设置，按字段独立保存。",
            p,
            cx,
        );
        for (index, key, label, detail, value) in [
            (
                0,
                "autoCompaction",
                "自动压缩",
                "上下文接近窗口时自动总结",
                self.session.as_ref().and_then(|s| s.auto_compaction),
            ),
            (
                1,
                "autoRetry",
                "自动重试",
                "模型请求失败后的运行时重试行为",
                self.session.as_ref().and_then(|s| s.auto_retry),
            ),
        ] {
            behavior = behavior.child(row(label, detail, p).child(self.action(
                ("preferences-session-bool", index as usize),
                match value {
                    Some(true) => "开启",
                    Some(false) => "关闭",
                    None => "未提供",
                },
                enabled && value.is_some(),
                value == Some(true),
                move |panel, _, cx| {
                    if let Some(value) = value {
                        panel.session_patch(key, json!(!value), cx);
                    }
                },
                window,
                cx,
            )));
        }
        for (kind, label, detail, value) in [
            (
                Picker::Steering,
                "转向消息模式",
                "运行中注入的后续消息如何排队",
                self.session
                    .as_ref()
                    .and_then(|s| s.steering_mode.as_deref()),
            ),
            (
                Picker::FollowUp,
                "追加消息模式",
                "运行结束后排队的消息如何执行",
                self.session
                    .as_ref()
                    .and_then(|s| s.follow_up_mode.as_deref()),
            ),
        ] {
            let title = match value {
                Some("all") => "全部",
                Some("one-at-a-time") => "逐条",
                _ => "未提供",
            };
            behavior = behavior.child(row(label, detail, p).child(self.choice(
                kind,
                title.into(),
                &[("all", "全部"), ("one-at-a-time", "逐条")],
                enabled && value.is_some(),
                window,
                cx,
            )));
        }
        let compact = self.action(
            "preferences-compact",
            "立即压缩…",
            enabled,
            false,
            |panel, _, cx| {
                if panel.session_enabled() {
                    panel.compact_confirmation = true;
                    cx.notify();
                }
            },
            window,
            cx,
        );
        let export = self.action(
            "preferences-export",
            "导出 HTML",
            enabled,
            false,
            |panel, _, cx| panel.command("/export".into(), cx),
            window,
            cx,
        );
        let mut tools = card(
            "会话工具",
            "手动压缩可能请求模型并产生费用；导出沿现有目标和文件发布流程。",
            p,
            cx,
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap_3()
                .child(compact)
                .child(export),
        );
        if self.compact_confirmation {
            tools = tools
                .child(hint(
                    "将总结当前上下文，可能产生模型费用。确认后交给现有命令处理。",
                    p,
                ))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(self.action(
                            "preferences-compact-confirm",
                            "确认压缩",
                            enabled,
                            false,
                            |panel, _, cx| {
                                panel.compact_confirmation = false;
                                panel.command("/compact".into(), cx);
                                cx.notify();
                            },
                            window,
                            cx,
                        ))
                        .child(self.action(
                            "preferences-compact-cancel",
                            "取消",
                            self.scope.active,
                            false,
                            |panel, _, cx| {
                                panel.compact_confirmation = false;
                                cx.notify();
                            },
                            window,
                            cx,
                        )),
                );
        }
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(current)
            .child(behavior)
            .child(tools)
    }
    fn appearance_view(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let themes = card(
            "主题",
            "选择界面配色。色样依次展示背景、卡片和强调色。",
            p,
            cx,
        );
        let mut choices = div().w_full().flex().flex_wrap().gap_2();
        for (index, (id, label, detail)) in THEMES.into_iter().enumerate() {
            let selected = self.display.as_ref().and_then(|d| d.theme_id.as_deref()) == Some(id);
            let preview = NativePalette::from_theme_id(id).unwrap().colors();
            let swatches = div().w_full().h(px(26.)).flex().rounded(px(7.)).overflow_hidden()
                .children([preview.background, preview.raised, preview.accent].map(|color|
                    div().flex_1().h_full().bg(rgb(color))));
            let action = self.action(
                ("preferences-theme", index),
                if selected { format!("✓  {label}") } else { label.to_owned() },
                self.enabled() && self.display.is_some() && !selected,
                selected,
                move |panel, _, cx| panel.submit("theme.set", json!({"themeId":id}), cx),
                window,
                cx,
            );
            choices = choices.child(action.w(px(148.)).min_w_0().flex_grow(1.).h_auto()
                .flex_col().items_start().rounded(px(12.)).gap_2().p_3()
                .accessibility_label(format!("{label}，{detail}{}", if selected { "，已选择" } else { "" }))
                .when(p != NativePalette::Contrast, |button| button.child(swatches)));
        }
        div().w_full().min_w_0().flex().flex_col().gap_4().child(themes.child(choices))
            .when_some(self.appearance_extra.as_ref(), |body, editors|
                body.child(card("背景", "", p, cx).child(editors.wallpaper.clone()))
                    .children(editors.graphics.clone()))
    }
    fn about_view(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let mut body = div().flex().flex_col().gap_4().child(
            card(
                "Pion",
                "让项目、会话、分支与变更审查集中在一个安静的工作区。",
                p,
                cx,
            )
            .child(hint("GPUI 原生工作台 · Node 业务服务 · Pi SDK", p)),
        );
        if let Some((version, license)) = &self.preview_about {
            return body.child(card("编译包信息", "本地诊断预览 · 静态构建元数据", p, cx)
                .child(row("Pion", version, p))
                .child(row("项目许可证", license, p))
                .child(hint("桌面前端：GPUI；业务架构：Node 服务与 Pi SDK。当前预览未连接业务服务。", p)));
        }
        let Some(about) = &self.about else {
            return body;
        };
        let mut runtime = card("版本与本机路径", "路径来自当前宿主配置。", p, cx);
        for (label, value) in [
            ("Pion", &about.version),
        ] {
            runtime = runtime.child(row(label, "", p).child(div().min_w_0().child(value.clone())));
        }
        for (label, value) in [
            ("Pi SDK", &about.sdk_version),
            ("Node.js", &about.node_version),
            ("Pion 配置目录", &about.profile_dir),
            ("Pi Agent 根目录", &about.agent_dir),
        ] {
            if let Some(value) = value.as_ref().filter(|value| !value.is_empty()) {
                runtime = runtime.child(row(label, "", p).child(div().min_w_0().child(value.clone())));
            }
        }
        body = body.child(runtime);
        let mut releases = card("更新日志", "展开查看各版本实际交付的变化。", p, cx);
        for (index, release) in about.release_notes.iter().enumerate() {
            let key = format!("{}:{}", release.version, release.date);
            let expanded = self.expanded_releases.contains(&key);
            let mut entry = div().flex().flex_col().gap_2().child(self.action(
                ("preferences-release", index),
                format!(
                    "{}  {} · {}",
                    if expanded { "▾" } else { "▸" },
                    release.version,
                    release.date
                ),
                self.scope.active,
                expanded,
                move |panel, _, cx| {
                    if panel.expanded_releases.contains(&key) {
                        panel.expanded_releases.retain(|k| k != &key);
                    } else {
                        panel.expanded_releases.push(key.clone());
                    }
                    cx.notify();
                },
                window,
                cx,
            ));
            if expanded {
                for change in &release.changes {
                    entry = entry.child(hint(&format!("· {change}"), p));
                }
            }
            releases = releases.child(entry);
        }
        body.child(releases)
    }
    fn diagnostics_view(&self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let mut body = div().flex().flex_col().gap_4();
        let Some(diagnostics) = &self.diagnostics else {
            return body;
        };
        if let Some(session) = &diagnostics.session {
            body = body.child(
                card("会话快照", "来自现有运行时的元数据。", p, cx).child(session_info(session, p)),
            );
        }
        let mut categories = card(
            "诊断摘要",
            "仅显示宿主提供的白名单分类；原始 stderr 留在宿主。",
            p,
            cx,
        );
        for category in &diagnostics.categories {
            categories = categories.child(row(&category.title, &category.detail, p));
        }
        if diagnostics.categories.is_empty() {
            categories = categories.child(hint("当前快照没有诊断分类。", p));
        }
        body.child(categories)
    }
}
fn session_info(session: &Session, palette: NativePalette) -> Div {
    let mut body = div().flex().flex_col().gap_2();
    for (label, value) in [
        ("会话 ID", session.session_id.clone()),
        ("会话文件", session.session_file.clone()),
        ("消息数量", session.message_count.map(|n| n.to_string())),
        (
            "当前模型",
            session
                .model
                .as_ref()
                .map(|model| format!("{} / {}", model.provider, model.id)),
        ),
    ] {
        if let Some(value) = value {
            body = body.child(row(label, "", palette).child(div().min_w_0().child(value)));
        }
    }
    body
}
impl Render for PreferencesPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_editors(window, cx);
        let (title, detail) = match self.page {
            PreferencesPage::General => ("通用", "调整显示、列表与日常工作偏好。"),
            PreferencesPage::Session => ("会话", "当前会话的信息、消息行为与工具。"),
            PreferencesPage::Appearance => ("外观", "主题、背景与画面效果。按 F12 快速定位画面参数。"),
            PreferencesPage::About => ("关于 Pion", "本地优先的 Pi coding agent 工作台。"),
            PreferencesPage::Diagnostics => ("诊断", "按需查看当前连接与会话的安全摘要。"),
        };
        let refresh = self.action(
            "preferences-refresh",
            "刷新",
            self.scope.active,
            false,
            |panel, _, cx| panel.refresh(cx),
            window,
            cx,
        );
        let content = match self.page {
            PreferencesPage::General => self.general_view(window, cx),
            PreferencesPage::Session => self.session_view(window, cx),
            PreferencesPage::Appearance => self.appearance_view(window, cx),
            PreferencesPage::About => self.about_view(window, cx),
            PreferencesPage::Diagnostics => self.diagnostics_view(cx),
        };
        let mut body = panel_style::settings_page(self.palette)
            .child(header(title, detail, self.palette).child(refresh));
        if self.preview_about.is_some() {
            body = body.child(hint("本地诊断预览；主题与业务偏好仅供查看，背景沿本地预览设置应用。", self.palette));
        }
        if let Some(error) = self.error {
            body =
                body.child(hint(error, self.palette).text_color(rgb(self.palette.colors().warm)));
        }
        body = body.child(content);
        div()
            .id("preferences-scroll")
            .when_some(self.appearance_extra.as_ref().filter(|_| self.page == PreferencesPage::Appearance),
                |view, editors| view.track_scroll(&editors.scroll))
            .size_full()
            .overflow_y_scroll()
            .child(panel_style::scroll_body(self.topbar_inset, body))
    }
}
