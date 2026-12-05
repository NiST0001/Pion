//! The Oneiron landing projection. It borrows the sidebar catalog and the existing Chat route.
use super::*;
use crate::{controls::primary_activation, sidebar::SessionKey, topbar::OneironNav};
use gpui::{div, rgba, ClickEvent, Div};
use gpui_base::Button;
use pion_ui::animation::ScalarTransition;

#[derive(Default)]
pub(super) struct Recents {
    slots: [Option<(SessionKey, ScalarTransition, f32)>; 3],
}

impl RootView {
    pub(super) fn oneiron_navigation(&mut self, nav: OneironNav, window: &mut Window, cx: &mut Context<Self>) {
        if (nav != OneironNav::Settings && !self.graphics.borrow().oneiron)
            || self.context_page.is_some() || self.workbench_child_open(cx)
            || !self.workbench_overlay_clear(window, cx) { return; }
        if self.settings_open {
            if nav == OneironNav::Settings {
                self.graphics.borrow().sidebar.borrow_mut().settings_request = Some(false);
                cx.notify();
            }
            return;
        }
        if self.tab_input_blocked(window, cx, true) { return; }
        if nav == OneironNav::Settings {
            self.graphics.borrow().sidebar.borrow_mut().settings_request = Some(true);
        } else {
            if nav != OneironNav::Home {
                let bot = nav == OneironNav::Bot;
                if bot != self.sidebar.read(cx).bot_target()
                    && !self.sidebar.update(cx, |view, cx| view.toggle_chat_mode(window, cx)) { return; }
            }
            self.oneiron_home = nav == OneironNav::Home;
            self.topbar.update(cx, |view, cx| view.select(TabId::Chat, window, cx));
        }
        cx.notify();
        window.refresh();
    }

    pub(super) fn oneiron_recent_panel(&mut self, enabled: bool, reduced: bool, forced: bool,
        window: &Window, cx: &mut Context<Self>,
    ) -> Option<Div> {
        let width = f32::from(window.viewport_size().width);
        let height = f32::from(window.viewport_size().height);
        let count = if height >= 515. { 3 } else if height >= 390. { 2 } else if height >= 320. { 1 } else { 0 };
        if count == 0 { self.oneiron_recents = Recents::default(); return None; }
        let ink = rgb(if forced { 0xffffff } else { 0xe4e0da });
        let secondary = rgb(if forced { 0xffffff } else { 0xa7a19a });
        let now = self.graphics.borrow().started.elapsed().as_secs_f64();
        let immediate = reduced || forced;
        let mut panel = div().absolute().right(px((width * 0.05).clamp(20., 92.)))
            .top(px((height * 0.215 - crate::topbar::TOPBAR_HEIGHT).clamp(10., 116.)))
            .w(px((width * 0.285).clamp(228., 438.))).text_color(ink).text_size(px(19.))
            .child(div().flex().items_center().gap(px(10.)).pb(px(10.))
                .text_color(secondary).child(div().size(px(7.)).bg(secondary)).child("近期会话"));
        let recents = self.sidebar.read(cx).home_recents();
        if recents.is_empty() {
            panel = panel.child(div().text_color(secondary).py(px(6.)).child("暂无近期会话"));
        }
        for (i, slot) in self.oneiron_recents.slots.iter_mut().enumerate() {
            let Some((key, title)) = recents.get(i).filter(|_| i < count) else { *slot = None; continue; };
            if slot.as_ref().is_none_or(|(old, _, _)| old != key) || immediate || !enabled {
                *slot = Some((key.clone(), ScalarTransition::default(), 0.));
            }
            let Some((_, fade, displayed)) = slot else { continue; };
            if fade.active(now) { window.request_animation_frame(); }
            let gain = fade.sample(now);
            *displayed = gain;
            let key = key.clone();
            panel = panel.child(Button::new(("oneiron-recent", i as u64)).w_full().h(px(48.))
                .px(px(8.)).rounded(px(0.)).border_0().bg(rgba(0xff873c00 | ((gain * 23.).round() as u32)))
                .flex().items_center().gap(px(12.)).text_color(ink).text_size(px(19.))
                .disabled(!enabled).accessibility_label(title.clone())
                .focus_visible(|style| style.border_1().border_color(ink))
                .when(immediate && enabled, |b| b.hover(|style| style.font_weight(gpui::FontWeight::BOLD)))
                .when(enabled, |b| b.cursor_pointer())
                .when(enabled && !immediate, |b| {
                    let hovered_key = key.clone();
                    b.on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                        if let Some((key, fade, displayed)) = &mut this.oneiron_recents.slots[i] && key == &hovered_key {
                            let now = this.graphics.borrow().started.elapsed().as_secs_f64();
                            *fade = ScalarTransition::new(*displayed);
                            fade.retarget(now, if *hovered { 1. } else { 0. }, if *hovered { 0.16 } else { 0.22 });
                            cx.notify();
                        }
                    }))
                })
                .when(enabled, |b| b.capture_any_mouse_down(cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    if event.button != MouseButton::Left { return; }
                    window.prevent_default();
                    if !this.workbench_overlay_clear(window, cx) || this.tab_input_blocked(window, cx, true) {
                        cx.stop_propagation();
                    }
                })))
                .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                    if !primary_activation(event) || !this.oneiron_home || this.settings_open
                        || !this.graphics.borrow().oneiron || !this.workbench_overlay_clear(window, cx)
                        || this.tab_input_blocked(window, cx, true) { return; }
                    if this.sidebar.update(cx, |view, cx| view.open_home_recent(&key, window, cx)) {
                        this.oneiron_home = false;
                        cx.notify();
                        window.refresh();
                    }
                }))
                .child(div().flex_1().min_w_0().truncate().child(title.clone()))
                .child(div().text_color(secondary).text_size(px(18.)).child("›")));
        }
        Some(panel)
    }
}
