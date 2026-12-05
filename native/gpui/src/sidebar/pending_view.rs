use std::collections::BTreeMap;

use gpui::{Context, Div, FocusHandle, KeyDownEvent, ScrollHandle, Stateful, Window, div, prelude::*, px, rgb};
use gpui_base::Button;
use pion_ui::{animation::ScalarTransition, sidebar::SidebarMode};

use super::{FooterLayout, SidebarView, pending_navigation::PendingRow};
use crate::controls::{SmoothScrollHandle, content_glass::{SurfaceLevel, surface}, primary_activation};
use pion_native_dev::p4_models::panel_style::hover_tint;

pub(super) struct PendingView {
    rows: Vec<PendingRow>,
    verified: bool,
    open: bool,
    trigger: FocusHandle,
    list: FocusHandle,
    scroll: SmoothScrollHandle,
    fades: BTreeMap<u64, ScalarTransition>,
    focus: BTreeMap<u64, FocusHandle>,
}

impl PendingView {
    pub(super) fn new(cx: &mut Context<SidebarView>) -> Self {
        Self { rows: Vec::new(), verified: false, open: false, trigger: cx.focus_handle(), list: cx.focus_handle(),
            scroll: SmoothScrollHandle::new(ScrollHandle::new()), fades: BTreeMap::new(), focus: BTreeMap::new() }
    }
}

impl SidebarView {
    pub(crate) fn set_pending_rows(&mut self, rows: Vec<PendingRow>, verified: bool, cx: &mut Context<Self>) {
        if self.pending.rows == rows && self.pending.verified == verified { return; }
        self.pending.fades.retain(|token, _| *token == 0
            || rows.iter().any(|row| row.group.token == *token && row.jump.is_some() && row.unavailable.is_empty()));
        self.pending.focus.retain(|token, _| rows.iter().any(|row| row.group.token == *token));
        for row in &rows {
            self.pending.focus.entry(row.group.token).or_insert_with(|| cx.focus_handle());
        }
        self.pending.rows = rows;
        self.pending.verified = verified;
        cx.notify();
    }

    pub(super) fn has_pending_marker(&self, project: &str, route: &str, path: Option<&str>) -> bool {
        self.pending.rows.iter().any(|row| row.group.scope.cwd == project &&
            row.route.as_deref().map_or_else(|| path == Some(row.group.scope.path.as_str()), |key| key == route))
    }

    pub(super) fn archived_pending_count(&self) -> usize {
        self.pending.rows.iter().filter(|row| {
            let scope = &row.group.scope;
            self.tree.backend_path_archived(&scope.cwd, &scope.path)
        }).count()
    }

    fn pending_enabled(&self, window: &Window, cx: &gpui::App) -> bool {
        self.mounted && self.tree.is_backend() && self.motion.mode() == SidebarMode::Sessions && !self.motion.is_animating()
            && !self.session_marks_blocked && !self.panel_open && window.is_visible() && window.is_window_active()
            && !cx.has_active_drag() && gpui_base::active_focus_trap(window, cx).is_none()
    }

    pub(super) fn advance_pending(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let enabled = self.pending_enabled(window, cx) && FooterLayout::new(self.rail_height(window)).footer_height >= 22.;
        if !enabled { self.retire_pending(window, cx); }
        self.pending.scroll.set_animation_enabled(enabled && self.pending.open && !self.reduced);
        self.pending.fades.values_mut().any(|fade| fade.active(self.now))
    }

    pub(super) fn retire_pending(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_pending();
        self.pending.fades.clear();
        self.pending.scroll.set_animation_enabled(false);
        if self.pending.list.contains_focused(window, cx) || self.pending.trigger.is_focused(window) {
            window.blur(cx);
        }
    }

    fn dismiss_pending(&mut self) {
        self.pending.open = false;
        self.pending.fades.retain(|key, _| *key == 0);
        self.pending.scroll.cancel();
    }

    fn close_pending(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_pending();
        self.pending.trigger.focus(window, cx);
        cx.notify();
    }

    fn pending_hover(&mut self, key: u64, over: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.pending_enabled(window, cx) || (key != 0 && !self.pending.open) { return; }
        self.now = self.clock.advance(self.started.elapsed(), self.running);
        self.pending.fades.entry(key).or_insert_with(|| ScalarTransition::new(0.))
            .retarget(self.now, if over { 1. } else { 0. }, if self.reduced || self.forced_colors { 0. } else if over { 0.16 } else { 0.22 });
        cx.notify();
        window.refresh();
    }

    pub(super) fn render_pending(&mut self, layout: FooterLayout, height: f32, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        if !self.tree.is_backend() || self.motion.mode() != SidebarMode::Sessions || layout.footer_height < 22. { return None; }
        let disabled = self.panel_open || self.session_marks_blocked || self.motion.is_animating();
        let open = self.pending.open && !disabled;
        let count = self.pending.rows.len();
        let now = self.now;
        let forced = self.forced_colors;
        let mut visual = |key| {
            let gain = self.pending.fades.get_mut(&key).map_or(0., |fade| fade.sample(now));
            if forced { rgb(0xffffff).opacity(gain * 0.25).into() } else { hover_tint(gain * 0.23) }
        };
        let ink = rgb(if self.forced_colors { 0xffffff } else { 0xe8f4f5 });
        let top = layout.footer_top();
        let mut region = div().id("pending-navigation").absolute().inset_0()
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if !this.pending_enabled(window, cx) || event.is_held || event.keystroke.key_char.is_some()
                    || event.keystroke.modifiers.modified() { return; }
                match event.keystroke.key.as_str() {
                    "escape" if this.pending.open => this.close_pending(window, cx),
                    "down" if this.pending.trigger.is_focused(window) && !this.pending.open => {
                        this.pending.open = true;
                        cx.notify();
                    }
                    key @ ("down" | "up") if this.pending.open => {
                        let mut rows = this.pending.rows.iter().enumerate()
                            .filter(|(_, row)| row.jump.is_some() && row.unavailable.is_empty());
                        let focused = rows.clone().find(|(_, row)| this.pending.focus[&row.group.token].is_focused(window));
                        let item = match (key, focused) {
                            ("down", Some((i, _))) => rows.find(|(index, _)| *index > i),
                            ("up", Some((i, _))) => rows.rfind(|(index, _)| *index < i),
                            ("down", None) => rows.next(),
                            _ => rows.next_back(),
                        };
                        if let Some((index, row)) = item {
                            this.pending.scroll.cancel();
                            this.pending.scroll.native().scroll_to_item(index + 1);
                            this.pending.focus[&row.group.token].focus(window, cx);
                            cx.notify();
                        }
                    }
                    _ => return,
                }
                cx.stop_propagation();
                window.prevent_default();
            }))
            .child(div().id("pending-trigger-hit").absolute().right(px(5.)).top(px(top))
                .w(px(36.)).h(px(layout.footer_height))
                .on_hover(cx.listener(|this, over, window, cx| this.pending_hover(0, *over, window, cx)))
                .child(Button::new("pending-trigger").size_full().rounded_full().bg(visual(0)).disabled(disabled)
                    .track_focus(&self.pending.trigger).aria_expanded(open)
                    .accessibility_label(format!("待处理请求：{count} 个会话{}", if self.pending.verified { "" } else { "，快照未确认" }))
                    .text_size(px(12.)).text_color(ink).focus_visible(|s| s.border_2().border_color(rgb(0xffffff)))
                    .child(div().size(px(6.)).rounded_full()
                        .bg(rgb(if self.forced_colors { 0xffffff } else if count == 0 { 0xa1a7aa } else { 0x7acfff })))
                    .on_click(cx.listener(|this, event, window, cx| {
                        if !primary_activation(event) || !this.pending_enabled(window, cx) { return; }
                        if this.pending.open { this.close_pending(window, cx); }
                        else { this.pending.open = true; cx.notify(); }
                    }))));
        if open && top > 48. {
            let enabled = self.pending.scroll.clone();
            let status = if !self.pending.verified { Some("待处理快照尚未确认") }
                else if count == 0 { Some("暂无待处理请求") } else { None };
            let mut items = footer_scroll("pending-scroll", top, &enabled);
            for row in &self.pending.rows {
                let token = row.group.token;
                let jump = row.jump.clone();
                let available = jump.is_some() && row.unavailable.is_empty();
                let counts = format!("权限 {} · 提问 {}", row.group.counts.permissions, row.group.counts.questions);
                let meta = format!("{counts}{}", row.unavailable);
                let label = format!("{}，{}，{meta}", row.title, row.group.scope.cwd);
                let body = footer_row(&row.title, &row.group.scope.cwd)
                    .child(div().text_size(px(11.)).child(meta));
                items = items.child(div().id(("pending-row-hit", token as usize)).w_full()
                    .when(available, |d| d.on_hover(cx.listener(move |this, over, window, cx| this.pending_hover(token, *over, window, cx))))
                    .child(Button::new(("pending-row", token as usize)).w_full().h_auto().justify_start().rounded(px(5.))
                        .bg(visual(token)).text_color(ink).text_size(px(13.)).accessibility_label(label)
                        .focus_visible(|s| s.underline())
                        .track_focus(&self.pending.focus[&token]).disabled(!available).child(body).on_click(cx.listener(move |this, event, window, cx| {
                            if !primary_activation(event) || !this.pending.open || !this.pending_enabled(window, cx) { return; }
                            if let Some(jump) = &jump {
                                this.shared.borrow_mut().pending_jump = Some(jump.clone());
                                cx.notify();
                                window.refresh();
                            }
                        }))));
            }
            region = region.child(footer_popover("pending-list", height - top + 4., self.forced_colors, status, items)
                .track_focus(&self.pending.list).tab_stop(false));
        }
        Some(region)
    }
}

fn footer_scroll(id: &'static str, top: f32, scroll: &SmoothScrollHandle) -> Stateful<Div> {
    div().id(id).flex().flex_col().gap(px(2.)).p(px(4.))
        .max_h(px((top - 46.).min(250.))).overflow_y_scroll().track_scroll(&scroll.native())
        .child(scroll.wheel_listener(false, |_| None))
}

fn footer_row(title: &str, meta: &str) -> Div {
    div().w_full().min_w(px(0.)).flex().flex_col().py(px(4.)).px(px(6.))
        .child(div().truncate().child(title.to_owned()))
        .child(div().truncate().text_size(px(11.)).child(meta.to_owned()))
}

fn footer_popover(id: &'static str, bottom: f32, forced: bool, status: Option<&str>, items: Stateful<Div>) -> Stateful<Div> {
    div().id(id).absolute().bottom(px(bottom)).left(px(4.)).right(px(4.)).block_mouse_except_scroll()
        .rounded(px(7.)).when(forced, |d| d.bg(rgb(0x000000)))
        .when(!forced, |d| d.child(surface(SurfaceLevel::Raised, 7.)))
        .text_color(rgb(if forced { 0xffffff } else { 0xe8f4f5 }))
        .children(status.map(|text| div().p(px(5.)).text_size(px(11.)).child(text.to_owned())))
        .child(items)
}
