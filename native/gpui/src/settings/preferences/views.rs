use crate::scroll::SmoothViewport;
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
        let stamp = self.stamp.clone();
        let button = controls::button(id.clone(), label, self.palette).disabled(!enabled)
            .h(px(38.)).text_size(px(17.)).font_weight(gpui::FontWeight::MEDIUM)
            .text_color(panel_style::selection_text(id.clone(), selected, self.palette, window, cx))
            .when(selected, |b| b.styles(|s| s.disabled(|d| d.opacity(1.))))
            .on_click(cx.listener(move |panel, _, window, cx| {
                if enabled && panel.scope.active && Rc::ptr_eq(&stamp, &panel.stamp) {
                    action(panel, window, cx);
                }
            }));
        panel_style::panel_feedback(button, id, Rc::as_ptr(&self.stamp) as usize as u64,
            enabled, selected, self.palette, window, cx)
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
    fn shortcuts_view(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        use crate::shortcuts::{self, GROUPS};
        let p = self.palette;
        let (bindings, recording) = shortcuts::snapshot();
        let mut body = div().track_focus(&self.shortcut_focus).flex().flex_col().gap_3()
            .child(hint("点击按键后按下新组合，Esc 取消。相同按键的用途一起更改。", p));
        let mut index = 0usize;
        for &(group, rows) in GROUPS {
            let mut section = card(group, "", p, cx);
            for &(key, label) in rows {
                let active = recording == Some(key);
                let custom = bindings.get(key);
                let title = if active { "请按键…".to_owned() } else {
                    custom.map_or(key, String::as_str).to_uppercase()
                };
                let mut line = row(label, "", p).child(self.action(("key-record", index), title,
                    true, active || custom.is_some(), move |panel, window, cx| {
                        panel.shortcut_error = None;
                        window.focus(&panel.shortcut_focus, cx);
                        if active { shortcuts::cancel(cx.weak_entity()); }
                        else { shortcuts::record(cx.weak_entity(), key); }
                        cx.notify();
                    }, window, cx));
                if custom.is_some() {
                    line = line.child(self.action(("key-reset", index), format!("恢复 {}", key.to_uppercase()),
                        true, false, move |panel, _, cx| {
                            shortcuts::cancel(cx.weak_entity());
                            panel.shortcut_error = shortcuts::change(Some(key), None).err().map(|e| (key, e));
                            cx.notify();
                        }, window, cx));
                }
                section = section.child(line);
                if let Some((target, error)) = &self.shortcut_error {
                    if *target == key { section = section.child(hint(error, p).text_color(rgb(p.colors().warm))); }
                }
                index += 1;
            }
            body = body.child(section);
        }
        body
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
            let shown = self.state.pending_args("display.set").and_then(|a| a["patch"][key].as_bool()).unwrap_or(value);
            metrics = metrics.child(row(label, "", p).child(self.action(
                ("preferences-metric", index as usize),
                if self.preview_about.is_some() { "仅供预览" } else if shown { "开启" } else { "关闭" },
                enabled,
                self.display.is_some() && shown,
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
            .when(!self.tools.is_null(), |view| view.child(self.external_tools(window, cx)))
            .child(links)
            .when_some(self.migration.as_deref(), |view, status| {
                let mut section = card("配置迁移", "", p, cx);
                if self.migration_confirmation {
                    section = section
                        .child(hint("请先关闭其他 Oneiron 窗口。下次启动时将完整复制 pion，包括设置、项目登记、草稿、用量和智能体资料。当前 oneiron 目录会先备份，再整体替换。旧目录保留。", p))
                        .child(div().flex().flex_wrap().gap_2()
                            .child(self.action("migration-confirm", "确认备份并替换", enabled, false,
                                |panel, _, cx| {
                                    panel.migration_confirmation = false;
                                    panel.submit("migration.set", json!({"confirmed":true}), cx);
                                }, window, cx))
                            .child(self.action("migration-cancel", "取消", enabled, false,
                                |panel, _, cx| { panel.migration_confirmation = false; cx.notify(); }, window, cx)));
                } else {
                    if let Some(path) = status.strip_prefix("done:") {
                        section = section.child(hint(&format!("迁移完成。原配置备份：{path}"), p));
                    } else if status == "pending" {
                        section = section.child(hint("已安排迁移。请完全退出 Oneiron 后重新启动。", p));
                    } else {
                        if status == "missing" {
                            section = section.child(hint("未找到旧配置目录 pion。", p));
                        } else if status == "failed" {
                            section = section.child(hint("迁移失败，请检查目录权限和磁盘空间后重试。", p));
                        }
                        section = section.child(self.action("migration-start", "迁移旧配置",
                            enabled && status != "missing", false,
                            |panel, _, cx| { panel.migration_confirmation = true; cx.notify(); }, window, cx));
                    }
                }
                view.child(section)
            })
    }
    fn external_tools(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let mut section = card("外部工具", "", p, cx);
        if let Some(error) = self.tools["error"].as_str() { return section.child(hint(error, p)); }
        let enabled = self.enabled();
        let mut valid = true;
        for (i, (key, label)) in TOOLS.into_iter().enumerate() {
            let input = &self.editors[TOOL_START + i].input;
            let value = input.read(cx).value();
            let invalid = !value.trim().is_empty() && !std::path::Path::new(value.trim()).is_absolute();
            valid &= !invalid;
            let detail = if invalid { "请填写程序的绝对路径" }
                else if !self.tool_results[i].is_empty() { &self.tool_results[i] }
                else if value.trim().is_empty() { self.tools["automatic"][key].as_str().unwrap_or("未找到程序") }
                else { "" };
            section = section.child(row(label, detail, p).child(self.action(
                ("external-tool-check", i), "检测版本", enabled && !invalid, false,
                move |panel, window, cx| {
                    if panel.settings_composing(window, cx) { return; }
                    let path = panel.editors[TOOL_START + i].input.read(cx).value();
                    panel.submit("tools.check", json!({"tool":key,"path":path.trim()}), cx);
                }, window, cx,
            ))).child(panel_style::input(input, p, cx));
        }
        let dirty = self.editors[TOOL_START..].iter().any(|e| e.dirty);
        let status = if self.tools_saved && !dirty { "路径已保存，重启 Oneiron 后生效" }
            else { "留空自动查找。Python 仅用于通用命令，智能体记忆沿用专用解释器。" };
        section.child(row("工具路径", status, p).child(self.action(
            "external-tool-save", "保存路径", enabled && dirty && valid, false,
            |panel, window, cx| {
                if panel.settings_composing(window, cx) { return; }
                let mut paths = json!({});
                for ((key, _), editor) in TOOLS.iter().zip(&panel.editors[TOOL_START..]) {
                    paths[*key] = json!(editor.input.read(cx).value().trim());
                }
                panel.submit("tools.set", json!({"paths":paths}), cx);
            }, window, cx,
        )))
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
                    "启动会话后可调整消息与生命周期设置。",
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
            self.rename_enabled() && !composing && !name.is_empty() && self.editors[0].dirty,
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
            let shown = self.state.pending_args("session.set").and_then(|a| a["patch"][key].as_bool()).or(value);
            behavior = behavior.child(row(label, "", p).child(self.action(
                ("preferences-session-bool", index as usize),
                match shown {
                    Some(true) => "开启",
                    Some(false) => "关闭",
                    None => "未提供",
                },
                enabled && value.is_some(),
                shown == Some(true),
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
            .child(self.action("emoji-license", "第三方声明与字体许可", self.scope.active,
                self.emoji_license_open, |panel, _, cx| {
                    panel.emoji_license_open = !panel.emoji_license_open;
                    cx.notify();
                }, window, cx))
            .when(self.emoji_license_open, |card| card
                .child(hint("Oneiron · MIT。Pi SDK、GPUI、Naga 及其他依赖分别保留原许可。完整清单见安装目录或源码中的 native/licenses/THIRD_PARTY_NOTICES.md。", p))
                .child(hint("第三方服务由各提供商独立运营。即梦 CLI 由用户另行安装和登录，服务及商标归原权利人。", p))
                .child(hint("Noto Color Emoji · OFL-1.1", p))
                .child(hint(crate::emoji::LICENSE, p))),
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
            PreferencesPage::Shortcuts => ("快捷键", ""),
            PreferencesPage::General => ("通用", "调整显示、列表与日常工作偏好。"),
            PreferencesPage::Session => ("会话", "当前会话的信息、消息行为与工具。"),
            PreferencesPage::Appearance => ("外观", "主题、背景与画面效果。按 F12 快速定位画面参数。"),
            PreferencesPage::About => ("关于 Oneiron", "本地优先的 Pi coding agent 工作台。"),
            PreferencesPage::Diagnostics => ("诊断", "按需查看当前连接与会话的安全摘要。"),
        };
        let refresh = self.action(
            "preferences-refresh",
            if self.page == PreferencesPage::Shortcuts { "全部恢复默认" } else { "刷新" },
            self.scope.active,
            false,
            |panel, _, cx| {
                if panel.page == PreferencesPage::Shortcuts {
                    crate::shortcuts::cancel(cx.weak_entity());
                    panel.shortcut_error = crate::shortcuts::change(None, None).err().map(|e| ("f12", e));
                    cx.notify();
                } else { panel.refresh(cx); }
            },
            window,
            cx,
        );
        let content = match self.page {
            PreferencesPage::Shortcuts => self.shortcuts_view(window, cx),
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
            .id(("preferences-scroll", self.page as usize))
            .size_full()
            .smooth_y(window, cx, self.appearance_extra.as_ref().filter(|_| self.page == PreferencesPage::Appearance)
                .map(|editors| &editors.scroll))
            .child(panel_style::scroll_body(self.topbar_inset, body))
    }
}
