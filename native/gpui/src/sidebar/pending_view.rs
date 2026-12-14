use std::collections::{BTreeMap, BTreeSet};

use gpui::{Context, Div, FocusHandle, KeyDownEvent, ScrollHandle, Stateful, Window, div, prelude::*, px, rgb};
use gpui_base::Button;
use pion_ui::{animation::ScalarTransition, sidebar::SidebarMode};

use super::{FooterLayout, SidebarView, pending_navigation::PendingRow, session_marker::UNREAD_INK};
use crate::controls::{SmoothScrollHandle, content_glass, primary_activation};

#[derive(Default)]
struct Markers {
    routes: BTreeSet<String>,
    paths: BTreeSet<String>,
}

pub(super) struct PendingView {
    markers: BTreeMap<String, Markers>,
    rows: Vec<PendingRow>,
    open: bool,
    slide: ScalarTransition,
    completed: SmoothScrollHandle,
    trigger: FocusHandle,
    list: FocusHandle,
    scroll: SmoothScrollHandle,
    fades: BTreeMap<u64, ScalarTransition>,
    hovering_list: bool,
    focus: BTreeMap<u64, FocusHandle>,
}

impl PendingView {
    pub(super) fn reveal(&mut self, now: f64, top: f32) -> f32 {
        self.slide.sample(now) * (top - 64.).clamp(0., 266.)
    }

    pub(super) fn new(cx: &mut Context<SidebarView>) -> Self {
        Self { markers: BTreeMap::new(), rows: Vec::new(), open: false, slide: ScalarTransition::new(0.),
            completed: SmoothScrollHandle::new(ScrollHandle::new()), trigger: cx.focus_handle(), list: cx.focus_handle(),
            scroll: SmoothScrollHandle::new(ScrollHandle::new()), fades: BTreeMap::new(), hovering_list: false, focus: BTreeMap::new() }
    }
}

impl SidebarView {
    pub(crate) fn set_pending_rows(&mut self, rows: Vec<PendingRow>, cx: &mut Context<Self>) {
        if self.pending.rows == rows { return; }
        let mut tokens = BTreeMap::new();
        self.pending.markers.clear();
        for row in &rows {
            tokens.insert(row.group.token, row.jump.is_some() && row.unavailable.is_empty());
            self.pending.focus.entry(row.group.token).or_insert_with(|| cx.focus_handle());
            let scope = &row.group.scope;
            let markers = self.pending.markers.entry(scope.cwd.clone()).or_default();
            if let Some(route) = &row.route { markers.routes.insert(route.clone()); }
            else { markers.paths.insert(scope.path.clone()); }
        }
        self.pending.fades.retain(|token, _| *token == 0 || tokens.get(token) == Some(&true));
        self.pending.focus.retain(|token, _| tokens.contains_key(token));
        self.pending.rows = rows;
        cx.notify();
    }

    pub(super) fn has_pending_marker(&self, project: &str, route: &str, path: Option<&str>) -> bool {
        self.pending.markers.get(project).is_some_and(|m|
            m.routes.contains(route) || path.is_some_and(|path| m.paths.contains(path)))
    }

    pub(super) fn archived_pending_count(&self) -> usize {
        self.pending.rows.iter().filter(|row| {
            let scope = &row.group.scope;
            self.tree.backend_path_archived(&scope.cwd, &scope.path)
        }).count()
    }

    fn pending_enabled(&self, window: &Window, cx: &gpui::App) -> bool {
        self.mounted && self.tree.is_backend() && (self.motion.mode() == SidebarMode::Sessions || self.motion.destination() == SidebarMode::Sessions)
            && !self.session_marks_blocked && !self.panel_open && window.is_visible() && window.is_window_active()
            && !cx.has_active_drag() && gpui_base::active_focus_trap(window, cx).is_none()
    }

    pub(super) fn advance_pending(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let enabled = self.pending_enabled(window, cx) && FooterLayout::new(self.rail_height(window)).footer_height >= 22.;
        if !enabled {
            self.retire_pending(window, cx);
        }
        if self.reduced { self.pending.slide = ScalarTransition::new(if self.pending.open { 1. } else { 0. }); }
        self.pending.completed.set_animation_enabled(enabled && self.pending.open && !self.reduced);
        self.pending.scroll.set_animation_enabled(enabled && self.pending.open && !self.reduced);
        self.pending.slide.active(self.now) || self.pending.fades.values_mut().any(|fade| fade.active(self.now))
    }

    pub(super) fn retire_pending(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_pending();
        self.pending.fades.clear();
        self.pending.slide = ScalarTransition::new(0.);
        self.pending.completed.set_animation_enabled(false);
        self.pending.scroll.set_animation_enabled(false);
        if self.pending.list.contains_focused(window, cx) || self.pending.trigger.is_focused(window) {
            window.blur(cx);
        }
    }

    fn dismiss_pending(&mut self) {
        self.pending.open = false;
        if self.pending.hovering_list {
            self.pending.hovering_list = false;
            self.pending.fades.remove(&0);
        }
        self.pending.slide.retarget(self.now, 0., if self.reduced { 0. } else { 0.17 });
        self.pending.completed.cancel();
        self.pending.fades.retain(|key, _| *key == 0);
        self.pending.scroll.cancel();
    }

    fn expand_pending(&mut self, cx: &mut Context<Self>) {
        self.pending.open = true;
        self.pending.slide.retarget(self.now, 1., if self.reduced { 0. } else { 0.24 });
        cx.notify();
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
            .retarget(self.now, if over { 1. } else { 0. }, if self.reduced || self.forced_colors { 0. } else if over { 0.16 } else { 0.085 });
        cx.notify();
        window.refresh();
    }

    fn footer_hover(&mut self, list: bool, over: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !over && self.pending.hovering_list != list { return; }
        self.pending.hovering_list = list && over;
        self.pending_hover(0, over, window, cx);
    }

    pub(super) fn render_pending(&mut self, layout: FooterLayout, width: f32, height: f32, reveal: f32,
        window: &Window, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        if !self.tree.is_backend() || self.motion.mode() != SidebarMode::Sessions || layout.footer_height < 22. { return None; }
        let count = self.pending.rows.len();
        let unread = self.unread.as_ref().map_or(0, |s| s.count);
        let disabled = self.panel_open || self.session_marks_blocked;
        let entries = self.unread.iter().flat_map(|s| s.newest_first.iter().map(|path| (path, &s.entries[path])));
        let latest = entries.clone().next();
        let last = latest.map(|(path, e)| (path.clone(), e.generation));
        let waiting = self.pending.rows.iter().filter(|row| row.unavailable.is_empty())
            .max_by_key(|row| row.group.token);
        let jump = waiting.and_then(|row| row.jump.clone());
        let summary = latest.map(|(_, e)| e.preview.clone().unwrap_or_else(|| "会话已完成".into()))
            .or_else(|| waiting.map(|row| gpui::SharedString::from(row.title.clone())))
            .unwrap_or_else(|| "暂无新消息".into());
        let preview = super::footer_unread::opening_clause(&summary).unwrap_or_default();
        let tip: gpui::SharedString = format!("未读 {unread}　待处理 {count} · {summary}").into();
        let open = self.pending.open && !disabled;
        let now = self.now;
        let forced = self.forced_colors;
        let completed_keys = footer_list_visible(open, reveal).then(|| entries.clone().map(|(path, e)|
            self.unread_target(path, e.generation).map(|(key, _)| key)).collect::<Vec<_>>());
        // Prepaint visits the trigger first. Both faces read the same pointer
        // relative to the visible pair, while list items keep local feedback.
        let extension = if completed_keys.is_some() { reveal + 6. } else { 0. };
        let anchor = (extension > 0.).then(|| std::rc::Rc::new(std::cell::OnceCell::new()));
        let footer_gain = self.pending.fades.get_mut(&0).map_or(0., |fade| fade.sample(now));
        let surface = |radius, gain, paired: bool| {
            let anchor = if paired { anchor.clone() } else { None };
            content_glass::sidebar_overlay(window, radius, if self.reduced { 0. } else { gain }, move |bounds| {
                let Some(anchor) = anchor else { return bounds; };
                *anchor.get_or_init(|| {
                    let mut area = bounds;
                    area.origin.y -= px(extension);
                    area.size.height += px(extension);
                    area
                })
            })
        };
        let mut visual = |key, button: Button, radius| {
            let gain = if key == 0 { footer_gain } else { self.pending.fades.get_mut(&key).map_or(0., |fade| fade.sample(now)) };
            if forced { button.bg(rgb(0).blend(rgb(0xffffff).opacity(gain * 0.25))) }
            else { button.relative().child(surface(radius, gain, key == 0))
                .when(self.reduced && gain > 0., |b| b.underline()) }
        };
        let ink = rgb(if self.forced_colors { 0xffffff } else { 0xe8f4f5 });
        let top = layout.footer_top();
        let shared = self.shared.clone();
        let mut region = div().absolute().inset_0()
            .on_children_prepainted(move |children, _, _| {
                shared.borrow_mut().footer_cover = children.iter().copied().reduce(|a, b| a.union(&b));
            }).id("pending-navigation")
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                if !this.pending_enabled(window, cx) || event.is_held || event.keystroke.key_char.is_some()
                    || event.keystroke.modifiers.modified() { return; }
                match event.keystroke.key.as_str() {
                    "escape" if this.pending.open => this.close_pending(window, cx),
                    "down" if this.pending.trigger.is_focused(window) && !this.pending.open && !disabled => {
                        this.expand_pending(cx);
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
                            this.pending.scroll.native().scroll_to_item(index);
                            this.pending.focus[&row.group.token].focus(window, cx);
                            cx.notify();
                        }
                    }
                    _ => return,
                }
                cx.stop_propagation();
                window.prevent_default();
            }))
            .child(div().id("pending-trigger-hit").absolute().left(px(super::session_list::project_left(width)))
                .right(px(9.)).top(px(top)).block_mouse_except_scroll()
                .h(px(layout.footer_height))
                .when(!disabled, |d| d.on_hover(cx.listener(|this, over, window, cx| this.footer_hover(false, *over, window, cx)))
                    .on_mouse_move(cx.listener(|this, _, window, _| {
                        if !this.reduced && !this.forced_colors { window.refresh(); }
                    }))
                    .on_mouse_down(gpui::MouseButton::Right, cx.listener(|this, _, window, cx| {
                        if !this.pending_enabled(window, cx) { return; }
                        cx.stop_propagation();
                        window.prevent_default();
                        if this.pending.open { this.close_pending(window, cx); }
                        else { this.expand_pending(cx); }
                    })))
                .child(visual(0, Button::new("pending-trigger").size_full().min_w_0().px(px(12.)).gap(px(8.)).rounded_full(), 20.).disabled(disabled)
                    .track_focus(&self.pending.trigger).aria_expanded(open)
                    .accessibility_label(format!("{tip}，左键跳转，空消息时展开或收起，右键展开或收起消息"))
                    .text_size(px(14.)).text_color(ink).focus_visible(|s| s.border_2().border_color(rgb(0xffffff)))
                    .child(div().flex_none().whitespace_nowrap().text_color(rgb(if forced { 0xffffff } else { UNREAD_INK })).child(format!("未读 {unread}")))
                    .child(div().flex_1().min_w_0().truncate().child(preview))
                    .when(count > 0, |b| b.child(div().flex_none().whitespace_nowrap().text_color(rgb(if forced { 0xffffff } else { 0xff6760 })).child(format!("待 {count}"))))
                    .child(if open { "⌄" } else { "⌃" })
                    .tooltip(move |_, cx| cx.new(|_| crate::controls::StatusHint(tip.clone(), forced)).into())
                    .map(crate::p4_models::panel_style::Projected)
                    .on_click(cx.listener(move |this, event, window, cx| {
                        if !primary_activation(event) || !this.pending_enabled(window, cx) { return; }
                        match footer_primary_action(&last, &jump) {
                            FooterAction::Unread((path, generation)) => {
                                if !this.open_completion(path, *generation) { this.expand_pending(cx); return; }
                            }
                            FooterAction::Pending(jump) => {
                                this.shared.borrow_mut().pending_jump = Some(jump.clone());
                            }
                            FooterAction::Toggle => {
                                if this.pending.open { this.close_pending(window, cx); }
                                else { this.expand_pending(cx); }
                                window.refresh();
                                return;
                            }
                        }
                        this.close_pending(window, cx);
                        window.refresh();
                    }))));
        if let Some(keys) = completed_keys {
            let full = (top - 64.).min(266.);
            let mut completed = footer_scroll("completed-scroll", &self.pending.completed);
            for (index, ((path, entry), key)) in entries.zip(keys).enumerate() {
                let generation = entry.generation;
                let path = path.clone();
                let title = key.as_ref().and_then(|k| self.tree.session(k)).map(|r| r.name.clone())
                    .unwrap_or_else(|| "未读会话".into());
                let text = entry.preview.clone().unwrap_or_else(|| "会话已完成".into());
                let hint: gpui::SharedString = format!("{title} · {text}").into();
                let token = (1 << 63) | if generation == 0 { (1 << 62) | index as u64 } else { generation };
                let available = open && key.is_some();
                completed = completed.child(div().id(("completion-hit", token)).w_full().flex_none()
                    .when(available, |d| d.on_hover(cx.listener(move |this, over, window, cx| this.pending_hover(token, *over, window, cx))))
                    .child(visual(token, Button::new(("completion", token)).w_full().h_auto().justify_start().rounded(px(10.)), 10.)
                        .disabled(!available).text_color(ink).text_size(px(14.)).accessibility_label(hint.clone())
                        .child(footer_row(&title, &text)).tooltip(move |_, cx| cx.new(|_| crate::controls::StatusHint(hint.clone(), forced)).into())
                        .map(crate::p4_models::panel_style::Projected)
                        .on_click(cx.listener(move |this, event, window, cx| {
                            if primary_activation(event) && this.pending.open && this.pending_enabled(window, cx)
                                && this.open_completion(&path, generation) {
                                this.close_pending(window, cx);
                                window.refresh();
                            }
                        }))));
            }
            let enabled = self.pending.scroll.clone();
            let mut items = footer_scroll("pending-scroll", &enabled);
            for row in &self.pending.rows {
                let token = row.group.token;
                let jump = row.jump.clone();
                let available = open && jump.is_some() && row.unavailable.is_empty();
                let meta = match (row.group.counts.permissions, row.group.counts.questions) {
                    (0, q) => format!("等待回答 · {q}"),
                    (p, 0) => format!("等待授权 · {p}"),
                    (p, q) => format!("权限 {p} · 提问 {q}"),
                };
                let label = format!("{}，{}，{meta}", row.title, row.group.scope.cwd);
                let body = footer_row(&row.title, &row.group.scope.cwd)
                    .child(div().text_size(px(11.)).child(meta));
                items = items.child(div().id(("pending-row-hit", token as usize)).w_full().flex_none()
                    .when(available, |d| d.on_hover(cx.listener(move |this, over, window, cx| this.pending_hover(token, *over, window, cx))))
                    .child(visual(token, Button::new(("pending-row", token as usize)).w_full().h_auto().justify_start().rounded(px(5.)), 5.)
                        .text_color(ink).text_size(px(13.)).accessibility_label(label.clone())
                        .tooltip(move |_, cx| cx.new(|_| crate::controls::StatusHint(label.clone().into(), forced)).into())
                        .focus_visible(|s| s.underline())
                        .track_focus(&self.pending.focus[&token]).disabled(!available).child(body).map(crate::p4_models::panel_style::Projected).on_click(cx.listener(move |this, event, window, cx| {
                            if !primary_activation(event) || !this.pending.open || !this.pending_enabled(window, cx) { return; }
                            if let Some(jump) = &jump {
                                this.shared.borrow_mut().pending_jump = Some(jump.clone());
                                this.close_pending(window, cx);
                                window.refresh();
                            }
                        }))));
            }
            let column = |title: String, color, rows: Stateful<Div>| div().flex_1().min_w_0().h_full().flex().flex_col()
                .child(div().pl_2().text_size(px(14.)).text_color(rgb(if forced { 0xffffff } else { color })).child(title))
                .child(rows);
            region = region.child(div().id("pending-list").absolute().bottom(px(height - top + 6.)).left(px(6.)).right(px(6.))
                .h(px(reveal)).min_h_0().when(reveal < full, |d| d.overflow_hidden()).occlude()
                .on_hover(cx.listener(|this, over, window, cx| this.footer_hover(true, *over, window, cx)))
                .track_focus(&self.pending.list).tab_stop(false)
                .child(div().relative().w_full().h(px(full)).min_h_0().flex_none().flex().gap_1().p_2().rounded(px(16.))
                    .when(forced, |d| d.bg(rgb(0x000000)))
                    .when(!forced, |d| d.child(surface(16., footer_gain, true)))
                    .child(column(format!("已完成 · {unread}"), UNREAD_INK, completed))
                    .child(column(format!("待处理 · {count}"), 0xff6760, items))
                    .map(crate::p4_models::panel_style::Projected)));
        }
        Some(region)
    }
}

enum FooterAction<'a, U, P> { Unread(&'a U), Pending(&'a P), Toggle }

fn footer_primary_action<'a, U, P>(unread: &'a Option<U>, pending: &'a Option<P>) -> FooterAction<'a, U, P> {
    if let Some(unread) = unread { FooterAction::Unread(unread) }
    else if let Some(pending) = pending { FooterAction::Pending(pending) }
    else { FooterAction::Toggle }
}

fn footer_list_visible(open: bool, reveal: f32) -> bool {
    open && reveal > 0.
}

fn footer_scroll(id: &'static str, scroll: &SmoothScrollHandle) -> Stateful<Div> {
    scroll.vertical_viewport(id, false).flex().flex_col().gap(px(2.)).p(px(4.))
        .flex_1().min_h_0()
}

fn footer_row(title: &str, meta: &str) -> Div {
    div().w_full().min_w(px(0.)).flex().flex_col().py(px(4.)).px(px(6.))
        .child(div().truncate().child(title.to_owned()))
        .child(div().truncate().text_size(px(11.)).child(meta.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::{FooterAction, footer_list_visible, footer_primary_action};

    #[test]
    fn unread_strip_and_panel_share_tilt_but_keep_their_hit_slots() {
        use super::*;
        use gpui::{Bounds, MouseMoveEvent, PlatformInput, WindowBounds, WindowOptions, point, size};
        use content_glass::{Frame, SurfaceLevel, collect};
        use pion_raytrace_lab::glass_surface::GlassPose;

        struct Host(gpui::Entity<SidebarView>, Frame);
        impl gpui::Render for Host {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                collect(self.0.clone(), self.1.clone(), true)
            }
        }
        gpui_platform::headless().run(|cx| {
            gpui_base::init(cx);
            let frame = Frame::default();
            let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                point(px(0.), px(0.)), size(px(1000.), px(800.)),
            ))), ..Default::default() };
            let handle = cx.open_window(options, |win, cx| {
                let sidebar = cx.new(|cx| {
                    let mut view = SidebarView::new(win, cx, Default::default(), false);
                    view.start_in_sessions();
                    view.set_shell_style(true, 0., cx);
                    view.set_backend_sessions("/fixture", vec![("route".into(), "Session".into())]);
                    view.pending.open = true;
                    view.pending.slide = ScalarTransition::new(1.);
                    view
                });
                cx.new(|_| Host(sidebar, frame.clone()))
            }).unwrap();
            let sidebar = handle.read(cx).unwrap().0.clone();
            let slots = sidebar.read(cx).shared.borrow().footer_cover.unwrap();
            let mut previous = None;
            for (x, y, gain, reduced) in [(90., 770., 0., false), (90., 770., 1., false),
                (300., 520., 1., false), (90., 770., 1., true)] {
                sidebar.update(cx, |view, cx| {
                    view.pending.fades.insert(0, ScalarTransition::new(gain));
                    view.reduced = reduced;
                    cx.notify();
                });
                cx.update_window(handle.into(), |_, window, cx| {
                    window.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent {
                        position: point(px(x), px(y)), ..Default::default()
                    }), cx);
                    window.refresh();
                    window.draw(cx).clear(cx);
                }).unwrap();
                assert_eq!(sidebar.read(cx).shared.borrow().footer_cover, Some(slots));
                let f = frame.borrow();
                let faces: Vec<_> = f.surfaces.iter().filter(|(_, layer)| *layer == SurfaceLevel::SidebarOverlay)
                    .map(|(face, _)| f.poses.iter().find(|(p, _)| p == face).unwrap().1).collect();
                assert_eq!(faces.len(), 2);
                assert_eq!(faces[0], faces[1]);
                if gain > 0. && !reduced {
                    assert!(faces[0].lifted());
                    assert_ne!(previous, Some(faces[0]));
                    previous = Some(faces[0]);
                } else { assert_eq!(faces[0], GlassPose::default().sidebar_overlay()); }
            }
            cx.to_async().spawn(async |cx| cx.update(|cx| cx.quit())).detach();
        });
    }

    #[test]
    fn empty_footer_toggles_while_existing_targets_keep_navigation_priority() {
        assert!(matches!(footer_primary_action(&None::<u64>, &None::<u64>), FooterAction::Toggle));
        assert!(matches!(footer_primary_action(&None::<u64>, &Some(2)), FooterAction::Pending(&2)));
        assert!(matches!(footer_primary_action(&Some(1), &Some(2)), FooterAction::Unread(&1)));
    }

    #[test]
    fn collapsed_footer_retires_both_columns_even_with_a_remaining_slide() {
        for reveal in [0., 0.001, 40., 266.] {
            assert!(!footer_list_visible(false, reveal));
        }
        assert!(!footer_list_visible(true, 0.));
        assert!(footer_list_visible(true, 40.));
    }
}
