//! Edit a shortcut in the existing chooser. File selection and navigation stay parked.
use super::{PlaceEdit, browser::Browser, panel::{input, name}, places::Favorite, places_view::folder_icon};
use crate::{controls::{SmoothScrollHandle, StatusHint, primary_activation}, glass_window::project_picker::popup_button,
    p4_models::panel_style as style, theme::{NativePalette, SIGNAL_ORANGE, WHITE}};
use gpui::{AnyElement, App, Context, Div, Entity, Focusable, Window, div, prelude::*, px, rgb};
use gpui_base::input::{InputEvent, InputState};
use std::path::PathBuf;

const COLORS: [(&str, u32); 8] = [("白", WHITE), ("橙", SIGNAL_ORANGE), ("金", 0xffd36b), ("绿", 0x81dc91),
    ("青", 0x55ded7), ("蓝", 0x7db8ff), ("紫", 0xc4a0ff), ("粉", 0xff90ae)];
const ICONS: [(&str, &str); 8] = [("文件夹", ""), ("星标", "★"), ("爱心", "♥"), ("音乐", "♫"),
    ("照片", "📷"), ("视频", "🎬"), ("代码", "💻"), ("文档", "📚")];

pub(super) struct Editor {
    path: PathBuf,
    existing: bool,
    pub name: Entity<InputState>,
    pub group: Entity<InputState>,
    pub icon: Entity<InputState>,
    pub color: Entity<InputState>,
    pub show_path: bool,
    scroll: SmoothScrollHandle,
    error: Option<String>,
}

#[derive(Clone, Copy)]
pub(super) enum EditAction { Save, Cancel, Remove }

impl Editor {
    pub fn fields(&self) -> [&Entity<InputState>; 4] { [&self.name, &self.icon, &self.color, &self.group] }

    fn color(&self, cx: &App) -> Option<u32> {
        let value = self.color.read(cx).value();
        let hex = value.trim();
        let hex = hex.strip_prefix('#').unwrap_or(hex);
        if hex.len() != 6 { return None; }
        u32::from_str_radix(hex, 16).ok()
    }

    fn draft(&self, cx: &App) -> Favorite {
        let label = self.name.read(cx).value();
        Favorite { path: self.path.clone(), show_path: self.show_path, group: self.group.read(cx).value().trim().to_string(),
            name: if label.trim().is_empty() { name(&self.path) } else { label.trim().to_owned() },
            color: self.color(cx).unwrap_or(WHITE), icon: self.icon.read(cx).value().trim().to_owned() }
    }
}

impl Browser {
    pub(super) fn edit_favorite(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if !self.current() || self.reading || self.composing(window, cx) { return; }
        cx.stop_propagation();
        let old = self.picker.borrow().places.find(&path).cloned();
        let existing = old.is_some();
        let folder = old.unwrap_or_else(|| Favorite { name: name(&path), path, color: WHITE, icon: String::new(), show_path: false, group: String::new() });
        let mut field = |value: String, placeholder| {
            let input = cx.new(|cx| InputState::new(window, cx).default_value(value).placeholder(placeholder));
            cx.subscribe(&input, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) && let Some(edit) = &mut this.editor {
                    edit.error = None;
                    cx.notify();
                }
            }).detach();
            input
        };
        let editor = Editor { existing, path: folder.path, show_path: folder.show_path,
            group: field(folder.group, "收藏分组（可留空）"),
            name: field(folder.name, "收藏名称"), icon: field(folder.icon, "自定义符号或表情"),
            color: field(format!("#{:06X}", folder.color), "#RRGGBB"), scroll: Default::default(), error: None };
        editor.name.update(cx, |s, cx| { s.focus(window, cx); s.select_all(window, cx); });
        self.editor = Some(editor);
        cx.notify();
    }

    pub(super) fn finish_favorite(&mut self, action: EditAction, window: &mut Window, cx: &mut Context<Self>) {
        if !self.current() || self.composing(window, cx) { return; }
        let Some(editor) = &mut self.editor else { return };
        cx.stop_propagation();
        cx.notify();
        let change = match action {
            EditAction::Cancel => None,
            EditAction::Remove => Some(PlaceEdit::Remove(editor.path.clone())),
            EditAction::Save => {
                if editor.color(cx).is_none() {
                    editor.error = Some("颜色请填写六位十六进制值，例如 #7DB8FF".into());
                    window.focus(&editor.color.focus_handle(cx), cx);
                    return;
                }
                Some(PlaceEdit::Save(editor.draft(cx)))
            }
        };
        if let Some(change) = change {
            let mut picker = self.picker.borrow_mut();
            if let Err(err) = picker.change_places(change) {
                editor.error = Some(format!("收藏保存失败 · {err}"));
                return;
            }
            if !editor.existing {
                let scroll = self.places_scroll.native();
                let tools = 4 + usize::from(self.project.is_some());
                let end = px((tools + picker.places.folders.len()) as f32 * 42. + 8.);
                let offset = (scroll.bounds().size.height - end).min(px(0.));
                scroll.set_offset(gpui::point(px(0.), offset));
            }
        }
        self.editor = None;
        window.focus(&self.list, cx);
    }

    pub(super) fn favorite_form(&self, edit: &Editor, window: &mut Window, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let p = self.palette;
        let forced = p == NativePalette::Contrast;
        let draft = edit.draft(cx);
        let ink = if forced { p.colors().text } else { draft.color };
        let line = || div().flex().items_center().w_full().gap_2().flex_none();
        let label = |title| div().flex_none().text_size(px(16.)).text_color(rgb(p.colors().muted)).child(title);
        let mut display = line().child(label("显示"));
        for (path, text) in [(false, "收藏名称"), (true, "完整路径")] {
            display = display.child(popup_button(("favorite-label", path as usize), text, true, p, window, cx)
                .aria_selected(path == edit.show_path).when(path == edit.show_path, |b| b.text_color(rgb(p.selection_ink())).underline())
                .on_click(cx.listener(move |this, event, window, cx| {
                    if primary_activation(event) && !this.composing(window, cx) && let Some(edit) = &mut this.editor {
                        edit.show_path = path;
                        cx.notify();
                    }
                })));
        }
        let mut form = div().w_full().max_w(px(500.)).min_w_0().flex().flex_col().gap_3()
            .child(line().child(folder_icon(&draft.icon, ink)).child(div().flex_1().min_w_0().whitespace_normal()
                .text_color(rgb(ink)).text_size(px(20.)).child(draft.label())))
            .when(!draft.show_path, |d| d.child(div().w_full().whitespace_normal().text_size(px(15.)).text_color(rgb(p.colors().muted))
                .child(draft.path.to_string_lossy().into_owned())))
            .child(display).child(line().child(label("名称")).child(div().flex_1().min_w_0().child(input(&edit.name, p))));
        form = form.child(line().child(label("分组")).child(div().flex_1().min_w_0().child(input(&edit.group, p))));
        let current_color = edit.color(cx);
        let mut preset = |id: (&'static str, usize), field: &Entity<InputState>, hint: &'static str,
            value: String, chosen: bool, art: AnyElement| {
            let target = field.clone();
            popup_button(id, "", true, p, window, cx)
                .w(px(39.)).px_0().aria_selected(chosen).accessibility_label(hint)
                .tooltip(move |_, cx| cx.new(|_| StatusHint(hint.into(), forced)).into())
                .child(art).when(chosen, |d| d.child(div().absolute().bottom_0().right_0().text_size(px(12.)).child("✓")))
                .on_click(cx.listener(move |this, event, window, cx| {
                    if !primary_activation(event) || this.composing(window, cx) { return; }
                    target.update(cx, |s, cx| s.set_value(value.clone(), window, cx));
                    if let Some(edit) = &mut this.editor { edit.error = None; }
                    cx.notify();
                })).with_images().into_any_element()
        };
        let choices = || div().flex().flex_wrap().gap_1().w_full();
        let icons = choices().children(ICONS.into_iter().enumerate().map(|(i, (hint, icon))| {
            preset(("favorite-icon", i), &edit.icon, hint, icon.to_owned(), draft.icon == icon, folder_icon(icon, ink))
        }));
        let colors = choices().children(COLORS.into_iter().enumerate().map(|(i, (hint, color))| {
            let dot = div().text_color(rgb(if forced { p.colors().text } else { color })).text_size(px(20.))
                .child(if forced { hint } else { "●" });
            preset(("favorite-color", i), &edit.color, hint, format!("#{color:06X}"), current_color == Some(color), dot.into_any_element())
        }));
        for (title, field, options) in [("图标", &edit.icon, icons), ("颜色", &edit.color, colors)] {
            form = form.child(line().child(label(title)).child(div().flex_1().min_w_0().child(input(field, p)))).child(options);
        }
        let mut footer = line();
        for (action, text) in [(EditAction::Remove, "取消收藏"), (EditAction::Cancel, "返回"), (EditAction::Save, "保存")] {
            if matches!(action, EditAction::Remove) && !edit.existing { continue; }
            if matches!(action, EditAction::Cancel) { footer = footer.child(div().flex_1()); }
            footer = footer.child(popup_button(("favorite-action", action as usize), text, true, p, window, cx)
                .when(matches!(action, EditAction::Save), |b| b.text_color(rgb(p.selection_ink())))
                .on_click(cx.listener(move |this, event, window, cx| {
                    if primary_activation(event) { this.finish_favorite(action, window, cx); }
                })));
        }
        div().id("file-picker-content").flex().flex_col().size_full().min_h_0().p_3().gap_2()
            .capture_key_down(cx.listener(Self::key))
            .child(div().flex_none().text_size(px(21.)).child(if edit.existing { "编辑收藏" } else { "收藏文件夹" }))
            .child(style::scroll_viewport("favorite-fields", &edit.scroll, p, cx).flex_1().min_h_0()
                .child(div().w_full().flex().justify_center().child(form)))
            .when_some(edit.error.clone(), |d, error| d.child(div().text_color(rgb(p.selection_ink())).child(error)))
            .child(footer)
    }
}
