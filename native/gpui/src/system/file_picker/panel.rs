use super::{Mode, Picker, browser::{Action, Browser, GAP, HEIGHT}};
use crate::{controls::{RowBand, StatusHint, content_glass::SurfaceLevel, primary_activation},
    glass_window::project_picker::popup_button, p4_models::panel_style as style, theme::NativePalette};
use gpui::{AnyElement, App, Context, Div, ElementId, Entity, FontWeight, Render, Role, SharedString, Window, div, prelude::*, px, rgb, rgba};
use gpui_base::{Button, Dialog, DialogBackdrop, DialogPopup, input::InputState, motion::Presence};
use std::path::Path;

pub(crate) fn overlay(picker: Picker, project: Option<&str>, popup: DialogPopup, palette: NativePalette,
    window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    let (id, mode) = picker.borrow().pending()?;
    let view = window.use_keyed_state(("local-file-picker", id), cx, |window, cx|
        Browser::new(picker, id, mode, project, window, cx));
    view.update(cx, |this, _| this.palette = palette);
    let trap = view.read(cx).trap.clone();
    let viewport = window.viewport_size();
    let progress = Presence::new("file-picker-motion", true)
        .transition(crate::controls::motion_timing(170, palette, window, cx)).sample(window, cx).progress;
    let popup = popup.h((viewport.height - px(32.)).clamp(px(0.), px(670.)))
        .top(px(10. * (1. - progress))).opacity(0.65 + 0.35 * progress).child(view);
    let scrim = div().id("file-picker-scrim").size_full().occlude().bg(rgba(0x00000058))
        .on_scroll(|_, window, cx| { window.prevent_default(); cx.stop_propagation(); });
    Some(Dialog::new(cx).focus_handle(trap).layer(2, true).close_on_escape(false)
        .close_on_backdrop_press(false).on_ok(|_, _, _| false)
        .backdrop(DialogBackdrop::new().size_full().child(scrim)).popup(popup).into_any_element())
}

fn name(path: &Path) -> String {
    path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().replace(char::is_control, " ")
}

fn input(field: &Entity<InputState>, palette: NativePalette) -> Div {
    style::input_with(field, palette, Some(|radius, _| SurfaceLevel::PopupRaised.button(radius, 0.).into_any_element()))
}

impl Browser {
    fn tool(&self, action: Action, window: &mut Window, cx: &mut Context<Self>) -> style::Projected<Button> {
        use Action::*;
        let d = &self.dir;
        let (title, hint, enabled) = match action {
            Home => ("主目录", "主目录", true),
            Project => ("当前项目", "当前项目", self.project.is_some()),
            Root => ("根目录", "根目录", true),
            Back => ("‹", "后退 · Alt+←", !d.back.is_empty()),
            Forward => ("›", "前进 · Alt+→", !d.forward.is_empty()),
            Up => ("↑", "上一级 · Alt+↑", d.path.parent().is_some()),
            Refresh => ("↻", "刷新 · F5", !d.path.as_os_str().is_empty()),
            Hidden => (if d.hidden { "✓ 隐藏项" } else { "隐藏项" }, "显示隐藏项 · Ctrl+H", true),
            Go => ("→", "前往路径 · 回车", !self.address.read(cx).value().is_empty()),
            Cancel => ("取消", "取消", true),
            Confirm => {
                let folder = self.open_folder().is_some();
                let label = if d.mode == Mode::Directory { "选择目录" } else if folder { "进入目录" } else { "打开" };
                (label, label, !self.reading && !self.edited(cx) && (folder || d.choice().is_some()))
            }
        };
        let forced = self.palette == NativePalette::Contrast;
        let selected = match action {
            Hidden => d.hidden, Home => d.path == self.home, Project => Some(&d.path) == self.project.as_ref(),
            Root => d.path == Path::new("/"), Confirm => enabled, _ => false,
        };
        popup_button(("file-tool", action as usize), title, enabled, self.palette, window, cx)
            .accessibility_label(hint).flex_none()
            .when(matches!(action, Back | Forward | Up | Refresh | Go), |b| b.px_0().w(px(36.)).text_size(px(23.))
                .tooltip(move |_, cx| cx.new(|_| StatusHint(hint.into(), forced)).into()))
            .when(!enabled, |b| b.opacity(0.48))
            .when(selected, |b| b.text_color(rgb(self.palette.selection_ink())).font_weight(FontWeight::SEMIBOLD)
                .when(forced, |b| b.underline()))
            .on_click(cx.listener(move |this, event, window, cx| {
                cx.stop_propagation();
                if primary_activation(event) { this.action(action, window, cx); }
            }))
    }

    fn row(&self, row: usize, layer: &dyn Fn(f32, f32) -> AnyElement, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let entry = self.dir.entry(row);
        let selected = self.dir.selected(row);
        let cursor = self.dir.cursor == Some(row);
        let p = self.palette;
        let forced = p == NativePalette::Contrast;
        let label = name(&entry.path);
        let hint: SharedString = entry.path.to_string_lossy().into_owned().into();
        let key = ElementId::from(("file-row", row));
        let path = entry.path.clone();
        let id = self.generation;
        let title = if entry.folder { format!("文件夹 · {label}") } else { label.clone() };
        let button = style::selection_card(Button::new(key.clone()).focusable(false).role(Role::ListBoxOption)
            .aria_selected(selected).accessibility_label(title)
            .tooltip(move |_, cx| cx.new(|_| StatusHint(hint.clone(), forced)).into()), selected, p)
            .rounded(px(10.)).py_0().px_3().flex_row().items_center().justify_start().gap_2()
            .when(!self.reading, |b| b.cursor_pointer());
        let button = style::glass_feedback(button, key, id, !self.reading, selected || cursor, p,
            |lift| layer(10., lift), window, cx);
        let file_type = label.rsplit_once('.').filter(|(stem, _)| !stem.is_empty()).map_or_else(String::new, |(_, ext)| ext.to_uppercase());
        let ink = if selected { p.selection_ink() } else { p.colors().text };
        style::Projected(button).text_color(rgb(ink))
            .child(div().w(px(20.)).flex_none().flex().justify_center().child(crate::sidebar::entry_icon(entry.folder)))
            .child(div().min_w_0().flex_1().truncate().text_size(px(17.)).line_height(px(24.))
                .when(cursor, |d| d.underline()).child(label))
            .when(selected, |b| b.child("✓"))
            .child(div().max_w(px(86.)).truncate().text_size(px(14.)).text_color(rgb(p.colors().muted))
                .child(if entry.folder { "›".into() } else { file_type }))
            .on_click(cx.listener(move |this, event, window, cx| {
                if row < this.dir.len() && this.dir.entry(row).path == path { this.click(row, event, window, cx); }
            })).into_any_element()
    }

    fn listing(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let count = self.dir.len();
        let owner = cx.weak_entity();
        let layer = crate::controls::content_glass::picker_option(window);
        let band = RowBand::new(count, HEIGHT, GAP, move |rows, _, window, cx| {
            owner.update(cx, |this, cx| rows.map(|row| this.row(row, &*layer, window, cx)).collect()).unwrap_or_default()
        });
        let empty = if self.search.read(cx).value().is_empty() { "此目录为空" } else { "没有匹配的项目" };
        let focus = self.list.is_focused(window) && window.last_input_was_keyboard();
        style::scroll_viewport("file-browser-list", &self.scroll, self.palette, cx)
            .flex_1().min_w_0().min_h_0().track_focus(&self.list).tab_stop(true).role(Role::ListBox).aria_label("目录内容")
            .when(focus && self.dir.cursor.is_none(), |d| d.border_1().border_color(rgb(self.palette.selection_ink())))
            .when(count > 0, |d| d.child(band))
            .when(count == 0 && !self.reading && self.issue.is_none(), |d| d.flex().justify_center().items_center()
                .text_color(rgb(self.palette.colors().muted)).child(empty))
    }

    fn summary(&self) -> String {
        match self.dir.choice() {
            Some(_) if self.dir.count() > 1 => format!("已选 {} 个文件", self.dir.count()),
            Some(path) if self.dir.count() == 0 => format!("当前目录 · {}", name(path)),
            Some(path) => name(path),
            None => format!("{} 项", self.dir.len()),
        }
    }
}

impl Render for Browser {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use Action::*;
        let p = self.palette;
        let viewport = window.viewport_size();
        let wide = viewport.width >= px(680.) && viewport.height >= px(420.);
        let title = match self.dir.mode {
            Mode::Files if wide => "选择文件 · 可多选", Mode::Directory => "选择目录", _ => "选择文件",
        };
        let line = || div().flex().flex_none().items_center().gap_2().w_full();
        let header = line().child(div().flex_none().font_weight(FontWeight::SEMIBOLD)
            .text_size(px(if wide { 22. } else { 18. })).child(title))
            .child(div().min_w_0().flex_1().flex().justify_end()
                .child(div().w_full().max_w(px(330.)).child(input(&self.search, p))));
        let nav = line().gap_1().when(wide, |d| d.child(self.tool(Back, window, cx)).child(self.tool(Forward, window, cx)))
            .child(self.tool(Up, window, cx))
            .child(div().min_w_0().flex_1().child(input(&self.address, p)))
            .child(self.tool(if self.edited(cx) { Go } else { Refresh }, window, cx));
        let places = div().id("file-places").flex().flex_none().gap_1()
            .when(wide, |d| d.flex_col().w(px(132.)).gap_2())
            .when(!wide, |d| d.overflow_x_scroll().h(px(38.)))
            .child(self.tool(Home, window, cx))
            .when(self.project.is_some(), |d| d.child(self.tool(Project, window, cx)))
            .child(self.tool(Root, window, cx))
            .child(self.tool(Hidden, window, cx));
        let content = div().flex().flex_1().min_h_0().gap_3().when(!wide, |d| d.flex_col())
            .child(places).child(self.listing(window, cx));
        let summary = self.issue.clone().unwrap_or_else(|| self.summary());
        let hint: SharedString = summary.clone().into();
        let footer = line().child(div().id("file-summary").min_w_0().flex_1().truncate()
            .tooltip(move |_, cx| cx.new(|_| StatusHint(hint.clone(), p == NativePalette::Contrast)).into())
            .text_color(rgb(if self.issue.is_some() { p.selection_ink() } else { p.colors().muted }))
            .child(summary))
            .child(self.tool(Cancel, window, cx)).child(self.tool(Confirm, window, cx));
        div().id("file-picker-content").flex().flex_col().size_full().min_h_0()
            .p(px(if wide { 20. } else { 12. })).gap(px(if wide { 14. } else { 8. }))
            .capture_key_down(cx.listener(Self::key))
            .child(header).child(nav).child(content).child(footer)
    }
}
