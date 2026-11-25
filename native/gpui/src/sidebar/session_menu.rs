use gpui::{AnyElement, Context, FocusHandle, KeyDownEvent, MouseDownEvent, Pixels, Point, Role, Window, div, prelude::*, px, rgb, rgba};
use gpui_base::Button;
use pion_ui::animation::ScalarTransition;

use crate::{chat_view::{OverlayGlass, overlay_glass_layer}, controls::primary_activation,
    glass_window::{RootView, RowTaskHistory}};
use super::{SidebarView, tree::Row};

const CORNER: f32 = 8.;
const ITEM_HEIGHT: f32 = 32.;
const HEADER_HEIGHT: f32 = 26.;
const PADDING: f32 = 5.;
const EDGE: f32 = 4.;

fn popup_axis(anchor: Pixels, extent: Pixels, viewport: Pixels) -> Pixels {
    let min = px(EDGE);
    let max = viewport - extent - min;
    let origin = if anchor > max { anchor - extent } else { anchor };
    origin.clamp(min, max)
}

pub(super) struct RowMenu {
    row: Row,
    history: RowTaskHistory,
    anchor: Point<Pixels>,
    restore: Option<FocusHandle>,
    items: [FocusHandle; 2],
    favorite: Option<bool>,
    hover: [ScalarTransition; 2],
}

impl SidebarView {
    fn row_menu_allowed(&mut self, window: &Window, cx: &gpui::App) -> bool {
        self.project.task_history_available && self.session_rows_enabled()
            && !self.project_dialog_open()
            && window.is_visible() && window.is_window_active() && !cx.has_active_drag()
    }

    fn row_menu_source_visible(&self, row: &Row) -> bool {
        matches!(row, Row::Session { key, .. } if self.tree.can_new_draft()
            && self.tree.registered_session(key).is_some() && !self.tree.is_archived(key)
            && self.tree.target_contains(row, &self.project.query))
    }

    pub(super) fn open_row_menu(&mut self, row: &Row, anchor: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.project.retire_press();
        if !self.row_menu_allowed(window, cx) || !self.row_menu_source_visible(row)
            || self.chat_pointer_blocked(window, cx, true) { return false; }
        let Row::Session { key, .. } = row else { return false; };
        let Some((cwd, route)) = self.tree.registered_session(key) else { return false; };
        let Some(history) = RootView::row_task_history(&cx.entity(), window, cx, cwd, route) else { return false; };
        if !history.target.session_path.as_deref().is_some_and(|path| self.row_task_history_path_visible(&history.target.cwd, path)) {
            return false;
        }
        // The existing favorite owner accepts only the already-selected row.
        let favorite = (self.tree.selected() == Some(key) && self.can_star(key)).then(|| self.is_project_favorite(key));
        let restore = self.row_menu.take().map_or_else(|| window.focused(cx), |menu| menu.restore);
        let items = std::array::from_fn(|_| cx.focus_handle());
        window.focus(&items[0], cx);
        self.session_scroll.cancel();
        self.row_menu = Some(RowMenu { row: row.clone(), history, anchor, restore, items, favorite,
            hover: std::array::from_fn(|_| ScalarTransition::new(0.)) });
        cx.notify();
        window.refresh();
        true
    }

    fn dismiss_row_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.row_menu.take() else { return; };
        if menu.items.iter().any(|item| item.is_focused(window)) {
            if let Some(restore) = menu.restore { window.focus(&restore, cx); }
            else { window.blur(cx); }
        }
        cx.notify();
        window.refresh();
    }

    /// Some means the menu owns this key; false lets its focused Button process it.
    pub(crate) fn row_menu_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> Option<bool> {
        let menu = self.row_menu.as_ref()?;
        let index = menu.items.iter().position(|item| item.is_focused(window))?;
        let stroke = &event.keystroke;
        if stroke.modifiers.modified() || stroke.modifiers.function || event.prefer_character_input { return Some(true); }
        match stroke.key.as_str() {
            "escape" | "tab" => self.dismiss_row_menu(window, cx),
            "up" | "down" if menu.favorite.is_some() => window.focus(&menu.items[1 - index], cx),
            "home" => window.focus(&menu.items[0], cx),
            "end" => window.focus(&menu.items[usize::from(menu.favorite.is_some())], cx),
            "enter" | "space" => return Some(false), // Button owns activation and repeat handling.
            _ => {}
        }
        Some(true)
    }

    fn activate_row_menu(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = &self.row_menu else { return; };
        let (row, history, favorite) = (menu.row.clone(), menu.history.clone(), menu.favorite);
        let allowed = self.row_menu_allowed(window, cx) && self.row_menu_source_visible(&row)
            && !self.chat_pointer_blocked(window, cx, true)
            && history.target.session_path.as_deref().is_some_and(|path| self.row_task_history_path_visible(&history.target.cwd, path))
            && RootView::row_task_history(&cx.entity(), window, cx, &history.target.cwd, &history.route).as_ref() == Some(&history);
        self.dismiss_row_menu(window, cx);
        if !allowed { return; }
        if index == 0 {
            self.project.task_history = Some(history);
        } else if let (Row::Session { key, .. }, Some(favorite)) = (row, favorite) {
            self.activate_star(&key, !favorite);
        }
    }

    pub(crate) fn row_menu_history(&self) -> Option<&RowTaskHistory> {
        self.row_menu.as_ref().map(|menu| &menu.history)
    }

    pub(crate) fn row_menu_overlay(&mut self, blocked: bool, glass: &OverlayGlass, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        // Dedicated front-depth slot: retire even if the popup loses its owner
        // before layout. The root submits this slab above structural glass.
        glass.set(None);
        let menu = self.row_menu.as_ref()?;
        let size = window.viewport_size();
        let width = px(200.).min(size.width - px(2. * EDGE));
        let item_count = if menu.favorite.is_some() { 2. } else { 1. };
        let height = px(HEADER_HEIGHT + ITEM_HEIGHT * item_count + 2. * PADDING);
        if blocked || width < px(84.) || height + px(2. * EDGE) > size.height
            || !menu.items.iter().any(|item| item.is_focused(window))
            || !self.row_menu_source_visible(&menu.row) || !self.row_menu_allowed(window, cx) {
            self.dismiss_row_menu(window, cx);
            return None;
        }
        let menu = self.row_menu.as_mut()?;
        let Row::Session { name, .. } = &menu.row else { return None; };
        let left = popup_axis(menu.anchor.x, width, size.width);
        let top = popup_axis(menu.anchor.y, height, size.height);
        let forced = self.forced_colors;
        let ink = rgb(if forced { 0xffffff } else { 0xe8f4f5 });
        let identity = menu.items[0].clone();
        let mut popup = div().id("session-row-menu").role(Role::Menu).aria_label(format!("{name}，会话操作"))
            .absolute().left(left).top(top).w(width).h(height).rounded(px(CORNER)).overflow_hidden()
            .block_mouse_except_scroll().text_color(ink)
            .on_mouse_down_out(cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                if this.row_menu.as_ref().is_some_and(|menu| menu.items[0] == identity) {
                    this.dismiss_row_menu(window, cx);
                }
            }));
        if forced { popup = popup.bg(rgb(0)).border_1().border_color(ink); }
        else { popup = popup.child(overlay_glass_layer(glass, CORNER)); }
        let mut contents = div().relative().flex().flex_col().p(px(PADDING)).child(
            div().h(px(HEADER_HEIGHT)).flex_none().px(px(7.)).text_size(px(12.)).truncate().child(name.to_string()));
        for (index, label) in [Some("历史任务"), menu.favorite.map(|favorite| if favorite { "取消收藏" } else { "收藏会话" })]
            .into_iter().enumerate().filter_map(|(i, label)| label.map(|label| (i, label))) {
            let gain = menu.hover[index].sample(self.now);
            if menu.hover[index].active(self.now) { window.request_animation_frame(); }
            let hover_owner = menu.items[0].clone();
            let click_owner = hover_owner.clone();
            contents = contents.child(Button::new(("session-row-menu-item", index)).track_focus(&menu.items[index])
                .tab_stop(false).role(Role::MenuItem).accessibility_label(label)
                .h(px(ITEM_HEIGHT)).flex_none().w_full().px(px(7.)).rounded(px(5.))
                .justify_start().text_size(px(14.)).text_color(ink).cursor_pointer()
                .bg(rgba(0xffffff00 | (gain * if forced { 84. } else { 44. }).round() as u32))
                .focus_visible(|style| style.underline()).child(label)
                .on_hover(cx.listener(move |this, over: &bool, window, cx| {
                    let Some(menu) = this.row_menu.as_mut().filter(|menu| menu.items[0] == hover_owner) else { return; };
                    this.now = this.clock.advance(this.started.elapsed(), this.running);
                    let duration = if this.reduced || this.forced_colors { 0. } else if *over { 0.16 } else { 0.22 };
                    menu.hover[index].retarget(this.now, if *over { 1. } else { 0. }, duration);
                    cx.notify();
                    window.refresh();
                }))
                .on_click(cx.listener(move |this, event, window, cx| {
                    if primary_activation(event) && this.row_menu.as_ref().is_some_and(|menu| menu.items[0] == click_owner) {
                        this.activate_row_menu(index, window, cx);
                    }
                })));
        }
        Some(popup.child(contents).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn context_menu_flips_at_far_edge_and_stays_within_small_viewports() {
        assert_eq!(popup_axis(px(60.), px(200.), px(400.)), px(60.));
        assert_eq!(popup_axis(px(390.), px(200.), px(400.)), px(190.));
        assert_eq!(popup_axis(px(-5.), px(200.), px(400.)), px(EDGE));
        assert_eq!(popup_axis(px(100.), px(92.), px(100.)), px(EDGE));
        assert_eq!(popup_axis(px(300.), px(92.), px(100.)), px(EDGE));
    }
}
