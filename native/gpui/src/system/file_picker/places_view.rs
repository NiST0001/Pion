//! The same shortcuts become a horizontal strip in a narrow picker.
use pion_native_dev::scroll::SmoothViewport;
use super::{PlaceEdit, browser::{Action, Browser}, directory::Visit, places::{Display, Favorite}};
use crate::{controls::{RowBand, StatusHint, primary_activation}, glass_window::project_picker::popup_button,
    p4_models::panel_style as style, sidebar::{PlaceMark, place_icon}, theme::NativePalette};
use gpui::{AnyElement, Context, Div, ElementId, MouseButton, SharedString, Window, div, prelude::*, px, rgb};
use gpui_base::Button;
use std::{path::Path, sync::Arc};

struct BookmarkDrag(std::path::PathBuf);

const RAIL: f32 = 158.;
const COMPACT: f32 = 46.;

pub(super) fn folder_icon(icon: &str, color: u32) -> AnyElement {
    if icon.is_empty() { return place_icon(PlaceMark::Folder, color).size(px(21.)).into_any_element(); }
    div().flex_none().w(px(24.)).truncate().text_center().text_size(px(19.)).text_color(rgb(color))
        .child(icon.to_owned()).into_any_element()
}

impl Browser {
    pub(super) fn bookmarked(&self) -> bool { self.picker.borrow().places.find(&self.dir.path).is_some() }

    pub(super) fn place_mark(&self, action: Action) -> Option<PlaceMark> {
        Some(match action {
            Action::Home => PlaceMark::Home, Action::Project => PlaceMark::Project,
            Action::Root => PlaceMark::Drive, Action::Hidden => PlaceMark::Eye(self.dir.hidden),
            Action::Bookmark => PlaceMark::Star, _ => return None,
        })
    }

    fn place_content(&self, label: &str, icon: AnyElement, selected: bool) -> Div {
        let display = self.picker.borrow().places.display;
        div().flex().items_center().flex_1().min_w_0().gap(px(if display == Display::Icons { 1. } else { 7. }))
            .when(display != Display::Both, |d| d.justify_center())
            .when(display != Display::Text, |d| d.child(icon))
            .when(display != Display::Icons, |d| d.child(div().min_w_0().truncate().text_ellipsis_middle().child(label.to_owned())))
            .when(selected, |d| d.child(div().flex_none().text_size(px(12.)).child("✓")))
    }

    pub(super) fn place_button(&self, id: ElementId, title: &str, hint: SharedString, mark: PlaceMark,
        selected: bool, enabled: bool, window: &mut Window, cx: &mut Context<Self>) -> style::Projected<Button> {
        let forced = self.palette == NativePalette::Contrast;
        let ink = if selected { self.palette.selection_ink() } else { self.palette.colors().text };
        let icon = place_icon(mark, ink).size(px(19.)).into_any_element();
        popup_button(id, "", enabled, self.palette, window, cx).px_1().aria_selected(selected)
            .tooltip(move |_, cx| cx.new(|_| StatusHint(hint.clone(), forced)).into())
            .child(self.place_content(title, icon, selected && (forced || matches!(mark, PlaceMark::Eye(_)))))
    }

    fn favorite(&self, folder: &Favorite, layer: &dyn Fn(f32, f32) -> AnyElement,
        window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let forced = self.palette == NativePalette::Contrast;
        let ink = if forced { self.palette.colors().text } else { folder.color };
        let path = folder.path.clone();
        let edit = path.clone();
        let active = path == self.dir.path;
        let group = if folder.group.is_empty() { String::new() } else { format!("{} / ", folder.group) };
        let hint: SharedString = format!("{group}{} · 右键编辑收藏\n{}", folder.name, path.display()).into();
        let id = ElementId::from(Arc::<Path>::from(path.as_path()));
        let button = crate::workbench_controls::button(id.clone(), "", self.palette).size_full().rounded(px(12.))
            .cursor_pointer().text_size(px(17.)).aria_selected(active).accessibility_label(hint.clone()).px_1().text_color(rgb(ink));
        let button = style::glass_feedback(button, id, 0, true, !forced || active, self.palette,
            |lift| layer(12., lift), window, cx);
        let reorder = path.clone();
        let button = button.on_drag(BookmarkDrag(path.clone()), |f, _, _, cx| cx.new(|_| super::gestures::DragLabel(super::panel::name(&f.0))))
            .on_drop(cx.listener(move |this, source: &BookmarkDrag, _, cx| {
                cx.stop_propagation();
                if source.0 == reorder { return; }
                this.issue = this.picker.borrow_mut().change_places(PlaceEdit::Reorder { path: source.0.clone(), target: reorder.clone() }).err();
                cx.notify();
            }));
        style::Projected(self.drop_target(button, path.clone(), cx))
            .when(folder.show_path, |b| b.text_size(px(14.)))
            .tooltip(move |_, cx| cx.new(|_| StatusHint(hint.clone(), forced)).into())
            .child(self.place_content(&folder.label(), folder_icon(&folder.icon, ink), active))
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, _, window, cx| {
                this.edit_favorite(edit.clone(), window, cx);
            }))
            .on_click(cx.listener(move |this, event, window, cx| {
                if !primary_activation(event) || !this.current() || this.composing(window, cx) { return; }
                cx.stop_propagation();
                window.focus(&this.list, cx);
                this.visit(path.clone(), Visit::Open, window, cx);
            })).with_images().into_any_element()
    }

    fn display_switch(&self, compact: bool, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let display = self.picker.borrow().places.display;
        let forced = self.palette == NativePalette::Contrast;
        let mut row = div().flex().flex_none().gap_1();
        for (mode, label, hint) in [(Display::Both, "图文", "图标与文字"), (Display::Icons, "图标", "仅图标"), (Display::Text, "文字", "仅文字")] {
            if compact && mode != Display::Both { continue; }
            let selected = display == mode;
            let tip: SharedString = format!("侧栏 · {hint}").into();
            row = row.child(popup_button(("file-places-display", mode as usize), if compact { "»" } else { label }, true, self.palette, window, cx)
                .flex_none().px_0().w(px(if compact { COMPACT } else { 50. })).h(px(32.))
                .text_size(px(if compact { 22. } else { 15. })).accessibility_label(tip.clone()).aria_selected(selected)
                .tooltip(move |_, cx| cx.new(|_| StatusHint(tip.clone(), forced)).into())
                .when(selected, |b| b.text_color(rgb(self.palette.selection_ink())).when(forced, |b| b.underline()))
                .on_click(cx.listener(move |this, event, window, cx| {
                    if selected || !primary_activation(event) || !this.current() || this.composing(window, cx) { return; }
                    cx.stop_propagation();
                    this.issue = this.picker.borrow_mut().change_places(PlaceEdit::Display(mode)).err()
                        .map(|err| format!("侧栏设置保存失败 · {err}"));
                    window.focus(&this.list, cx);
                    cx.notify();
                })));
        }
        row
    }

    pub(super) fn places_bar(&self, wide: bool, views: Option<Div>, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        use Action::*;
        let picker = self.picker.borrow();
        let compact = picker.places.display == Display::Icons;
        let width = px(match (picker.places.display, wide) {
            (Display::Icons, _) => COMPACT,
            (_, true) => RAIL,
            (Display::Text, false) => 96.,
            (Display::Both, false) => 120.,
        });
        let modes = self.display_switch(wide && compact, window, cx);
        let mut buttons = div().flex().flex_none().gap_1().when(wide, |d| d.flex_col());
        for action in [Home, Project, Root, Hidden, Bookmark] {
            if matches!(action, Project) && self.project.is_none() { continue; }
            let tool = self.tool(action, window, cx).w(width);
            let tool = if matches!(action, Bookmark) { self.bookmark_drop(tool, cx) } else { tool };
            let target = match action { Home => Some(self.home.clone()), Project => self.project.clone(), Root => Some("/".into()), _ => None };
            buttons = buttons.child(if let Some(path) = target { self.drop_target(tool, path, cx) } else { tool });
        }
        let mut extras = div().flex().flex_none().gap_1().when(wide, |d| d.flex_col());
        for (i, (icon, title, cmd)) in [
            ("⊞", "位置与设备", super::management::Cmd::Locations),
            ("◷", "最近访问", super::management::Cmd::Recent),
            ("⌘", "目录树", super::management::Cmd::Tree(self.dir.path.clone())),
            ("♲", "回收站", super::management::Cmd::Bin)
        ].into_iter().enumerate() {
            let forced = self.palette == NativePalette::Contrast;
            extras = extras.child(popup_button(("file-location", i), "", !self.reading, self.palette, window, cx)
                .w(width).flex_none().px_1().accessibility_label(title)
                .child(self.place_content(title, folder_icon(icon, self.palette.colors().text), false))
                .tooltip(move |_, cx| cx.new(|_| StatusHint(title.into(), forced)).into())
                .on_click(cx.listener(move |this, event, window, cx| {
                    if primary_activation(event) { this.command(cmd.clone(), window, cx); }
                })));
        }
        // Virtual rows are built after deferred dialog layout. Carry the popup's glass scope.
        let layer = crate::controls::content_glass::picker_option(window);
        if !wide {
            return div().id("file-places").flex().flex_none().items_center().gap_2().h(px(38.)).smooth_x(window, cx, None)
                .children(views).child(modes).child(buttons).children(picker.places.folders.iter().map(|folder|
                    div().w(width).h_full().flex_none().child(self.favorite(folder, &*layer, window, cx)))).child(extras)
                .into_any_element();
        }
        let mut favorites = div().w_full().flex_none().flex().flex_col().gap_1();
        for (group, indices) in picker.places.grouped() {
            if !group.is_empty() && !compact {
                favorites = favorites.child(div().truncate().text_size(px(15.)).text_color(rgb(self.palette.colors().muted)).child(group.to_owned()));
            }
            let owner = cx.weak_entity();
            let layer = layer.clone();
            favorites = favorites.child(RowBand::new(indices.len(), 38., 4., move |rows, _, window, cx| {
                owner.update(cx, |this, cx| {
                    let picker = this.picker.borrow();
                    rows.filter_map(|i| picker.places.folders.get(indices[i]).map(|f| this.favorite(f, &*layer, window, cx))).collect()
                }).unwrap_or_default()
            }));
        }
        div().flex_none().w(width).min_h_0().flex().flex_col().gap_2().child(modes)
            .child(style::scroll_viewport("file-places", &self.places_scroll, self.palette, cx).flex_1().min_h_0()
                .child(buttons.w_full()).when(!picker.places.folders.is_empty(), |d| d.child(favorites.pt_2())).child(extras.pt_2()))
            .into_any_element()
    }
}
