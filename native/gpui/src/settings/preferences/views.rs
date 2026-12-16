use super::*;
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
    ) -> panel_style::Projected<Button> {
        let id = id.into();
        let button = self.action_button(id.clone(), label, enabled, selected, action, cx);
        panel_style::panel_feedback(button, id, Rc::as_ptr(&self.stamp) as usize as u64,
            enabled, selected, self.palette, window, cx)
    }

    fn action_button(&self, id: ElementId, label: impl Into<gpui::SharedString>, enabled: bool, selected: bool,
        action: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static, cx: &Context<Self>) -> Button {
        let stamp = self.stamp.clone();
        controls::button(id, label, self.palette).disabled(!enabled)
            .h(px(38.)).text_size(px(17.)).font_weight(gpui::FontWeight::MEDIUM)
            .when(selected, |b| b.text_color(rgb(self.palette.selection_ink()))
                .styles(|s| s.disabled(|d| d.opacity(1.))))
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
            Picker::NewSessionPosition => (3, "preferences-new-session-position", "newSessionPosition"),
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
                if matches!(kind, Picker::Density | Picker::NewSessionPosition) {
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
        let mut metrics = card("统计显示", "", p, cx);
        for (index, key, label, value) in [
            (
                0,
                "showDuration",
                "显示用时",
                self.display
                    .as_ref()
                    .and_then(|d| d.preferences.show_duration)
                    .unwrap_or(true),
            ),
            (
                1,
                "showCost",
                "显示估算费用",
                self.display
                    .as_ref()
                    .and_then(|d| d.preferences.show_cost)
                    .unwrap_or(true),
            ),
        ] {
            metrics = metrics.child(row(label, "", p).child(self.action(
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
        let position = self.display.as_ref().map(|d| d.preferences.new_session_position).unwrap_or_default();
        let position_label = if self.preview_about.is_some() {
            "仅供预览"
        } else {
            match position {
                crate::p7_display::NewSessionPosition::Top => "最上面",
                crate::p7_display::NewSessionPosition::Bottom => "最下面",
            }
        };
        let mut history = card("会话列表与历史", "", p, cx).child(
            row("新会话位置", "", p).child(self.choice(
                Picker::NewSessionPosition,
                position_label.into(),
                &[("top", "最上面"), ("bottom", "最下面")],
                enabled,
                window,
                cx,
            )),
        ).child(
            row("会话预览程度", "", p).child(self.choice(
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
        for (index, _, title, min, max) in NAVIGATION {
            let editor = &self.editors[index];
            let invalid = editor.dirty && data::number(editor.input.read(cx).value().as_ref(), min, max).is_none();
            let range = if invalid { format!("请输入 {min} 至 {max} 的整数") } else { String::new() };
            history = history.child(row(title, &range, p).child(
                div().w(px(112.)).max_w_full().min_w_0().child(panel_style::input(&editor.input, p, cx)),
            ));
        }
        let mut links = card("更多偏好", "", p, cx);
        for (index, page, label) in [
            (0, "notifications", "系统通知"),
            (1, "usage", "使用总览"),
            (2, "questions", "提问设置"),
            (3, "subagents", "子代理"),
        ] {
            links = links.child(row(label, "", p).child(self.action(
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
            "",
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
            row("会话名称", "", p).child(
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
            "",
            p,
            cx,
        );
        for (index, key, label, value) in [
            (
                0,
                "autoCompaction",
                "自动压缩",
                self.session.as_ref().and_then(|s| s.auto_compaction),
            ),
            (
                1,
                "autoRetry",
                "自动重试",
                self.session.as_ref().and_then(|s| s.auto_retry),
            ),
        ] {
            behavior = behavior.child(row(label, "", p).child(self.action(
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
        for (kind, label, value) in [
            (
                Picker::Steering,
                "转向消息模式",
                self.session
                    .as_ref()
                    .and_then(|s| s.steering_mode.as_deref()),
            ),
            (
                Picker::FollowUp,
                "追加消息模式",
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
            behavior = behavior.child(row(label, "", p).child(self.choice(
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
            "手动压缩可能请求模型并产生费用。",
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
                    "将总结当前上下文，可能产生模型费用。",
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
    fn appearance_view(&self) -> Div {
        div().w_full().min_w_0().flex().flex_col().gap_4()
            .when_some(self.appearance_extra.as_ref(), |body, editors|
                body.children(editors.opening.clone())
                    .child(editors.wallpaper.clone())
                    .children(editors.graphics.clone()))
    }
    fn about_view(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let mut body = div().flex().flex_col().gap_4().child(
            card(
                "Oneiron",
                "",
                p,
                cx,
            )
            .child(hint("GPUI 原生工作台 · Node 业务服务 · Pi SDK", p))
            .child(self.action("emoji-license", "Noto Color Emoji · OFL-1.1", self.scope.active,
                self.emoji_license_open, |panel, _, cx| {
                    panel.emoji_license_open = !panel.emoji_license_open;
                    cx.notify();
                }, window, cx))
            .when(self.emoji_license_open, |card| card.child(hint(crate::emoji::LICENSE, p))),
        );
        if let Some((version, license)) = &self.preview_about {
            return body.child(card("编译包信息", "本地诊断预览 · 静态构建元数据", p, cx)
                .child(row("Oneiron", version, p))
                .child(row("项目许可证", license, p))
                .child(hint("桌面前端：GPUI；业务架构：Node 服务与 Pi SDK。当前预览未连接业务服务。", p)));
        }
        let Some(about) = &self.about else {
            return body;
        };
        let mut runtime = card("版本与本机路径", "", p, cx);
        for (label, value) in [
            ("Oneiron", &about.version),
        ] {
            runtime = runtime.child(row(label, "", p).child(div().min_w_0().child(value.clone())));
        }
        for (label, value) in [
            ("Pi SDK", &about.sdk_version),
            ("Node.js", &about.node_version),
            ("Oneiron 配置目录", &about.profile_dir),
            ("Pi Agent 根目录", &about.agent_dir),
        ] {
            if let Some(value) = value.as_ref().filter(|value| !value.is_empty()) {
                runtime = runtime.child(row(label, "", p).child(div().min_w_0().child(value.clone())));
            }
        }
        body = body.child(runtime);
        let mut releases = card("更新日志", "", p, cx);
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
                card("会话快照", "", p, cx).child(session_info(session, p)),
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
            PreferencesPage::About => ("关于 Oneiron", "本地优先的 Pi coding agent 工作台。"),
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
            PreferencesPage::Appearance => self.appearance_view(),
            PreferencesPage::About => self.about_view(window, cx),
            PreferencesPage::Diagnostics => self.diagnostics_view(cx),
        };
        let mut body = panel_style::settings_page(self.palette)
            .child(header(title, detail, self.palette).child(refresh));
        if self.preview_about.is_some() {
            body = body.child(hint("本地诊断预览；主题与业务偏好仅供查看，点击背景预览即可切换。", self.palette));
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
