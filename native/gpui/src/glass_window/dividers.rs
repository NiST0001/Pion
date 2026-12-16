//! Handle divider gestures, keyboard resizing and pane close actions.

use super::*;

impl RootView {
    pub(super) fn can_dock(&mut self, window: &mut Window, cx: &mut Context<Self>, admit: bool) -> bool {
        self.context_page.is_none() && !self.full_page() && !self.tab_input_blocked(window,cx,admit)
    }

    pub(crate) fn start_divider(&mut self, path: u8, focus: &FocusHandle, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.button != MouseButton::Left || !self.can_dock(window, cx, true)
            || !self.dock.begin_resize(path, event.position) { return; }
        window.focus(focus, cx);
        if !focus.is_focused(window) {
            self.dock.cancel_resize();
            return;
        }
        self.divider_grab = Some(DividerGrab {
            focus: focus.clone(), viewport: window.viewport_size(), scale: window.scale_factor(),
        });
        cx.stop_propagation();
        window.refresh();
    }

    pub(super) fn cancel_divider(&mut self) -> bool {
        self.divider_grab = None;
        self.dock.cancel_resize()
    }

    pub(super) fn divider_current(&self, window: &Window) -> bool {
        self.divider_grab.as_ref().is_some_and(|grab| grab.current(window))
    }

    pub(super) fn divider_move(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        let changed = if event.pressed_button == Some(MouseButton::Left)
            && self.divider_current(window) && self.can_dock(window, cx, false) {
            self.dock.move_resize(event.position)
        } else { self.cancel_divider() };
        if changed { cx.notify(); window.refresh(); }
        cx.stop_propagation();
    }

    pub(super) fn divider_up(&mut self, event: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.button == MouseButton::Left && self.divider_current(window) && self.can_dock(window, cx, false) {
            self.dock.finish_resize(event.position);
            self.divider_grab = None;
        } else { self.cancel_divider(); }
        cx.stop_propagation(); cx.notify(); window.refresh();
    }

    pub(super) fn divider_exit(&mut self, _: &MouseExitEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_divider();
        cx.stop_propagation(); cx.notify(); window.refresh();
    }
    pub(crate) fn step_divider(&mut self, path:u8, event:&KeyDownEvent, window:&mut Window, cx:&mut Context<Self>) {
        let m=event.keystroke.modifiers;
        if !m.modified() && !m.shift && !m.function && !event.prefer_character_input && self.can_dock(window,cx,true)
            && self.dock.step(path,event.keystroke.key.as_str()) { cx.stop_propagation(); cx.notify(); window.refresh(); }
    }
    pub(crate) fn press_close_pane(&mut self, path: u8, tab: TabId, epoch: u64, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let admitted = event.button == MouseButton::Left && self.dock.admits_close(path, tab, epoch)
            && self.can_dock(window, cx, true);
        self.close_press = admitted.then_some((path, tab, epoch, event.position));
        if !admitted {
            window.prevent_default();
            cx.stop_propagation();
        }
    }

    pub(crate) fn close_pane(&mut self, path: u8, tab: TabId, epoch: u64, event: &gpui::ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        let press = self.close_press.take();
        if !crate::controls::primary_activation(event)
            || matches!(event, gpui::ClickEvent::Mouse(click) if press != Some((path, tab, epoch, click.down.position)))
            || !self.dock.admits_close(path, tab, epoch) || !self.can_dock(window, cx, true) {
            return;
        }
        let Some(next) = self.dock.close_pane(path, tab) else { return; };
        // The pressed button is about to unmount. Move keyboard routing to
        // the workspace without stealing focus from an editor in another pane.
        if !self.content.read(cx).owns_text_focus(window, cx) {
            window.focus(&self.panel_focus, cx);
        }
        if self.topbar.read(cx).selected_tab() != next {
            self.topbar.update(cx, |view, cx| view.select(next, window, cx));
        }
        self.sync_chat_page(window, cx);
        cx.stop_propagation();
        cx.notify();
        window.refresh();
    }
}
