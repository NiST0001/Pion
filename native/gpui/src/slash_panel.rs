//! Chat-local completion. The existing Textarea owns the document, IME and history.

use std::ops::Range;

use gpui::{AvailableSpace, Div, KeyDownEvent, MouseButton, Point, ScrollHandle, size};
use pion_native_dev::conversation_state::{desktop_command_name, retired_slash_command};

use super::*;
use crate::{chat_view::{OverlayGlass, overlay_glass_layer}, slash_catalog::{self, Command, Trigger}};

const LABEL: &str = "斜杠命令 · 仅本地补全";
const LABEL_HEIGHT: f32 = 30.;
const ROW_HEIGHT: f32 = 46.;
const GAP: f32 = 8.;
const CORNER: f32 = 16.;

#[derive(Clone, Copy, PartialEq)]
struct Mounted {
    generation: u64,
    bounds: Bounds<Pixels>,
}

struct Press {
    mounted: Mounted,
    name: &'static str,
    position: Point<Pixels>,
    scroll: Point<Pixels>,
}

#[derive(Default)]
pub(super) struct SlashState {
    armed: bool,
    skip_completion_change: bool,
    generation: u64,
    trigger: Option<Trigger>,
    rows: Vec<Command>,
    selected: usize,
    scroll: ScrollHandle,
    mounted: Rc<Cell<Option<Mounted>>>,
    glass: Option<OverlayGlass>,
    press: Option<Press>,
    held_confirm: Option<Confirm>,
}

impl SlashState {
    fn invalidate(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.mounted.set(None);
        self.press = None;
        if let Some(glass) = &self.glass { glass.set(None); }
    }

    pub(super) fn dismiss(&mut self) -> bool {
        let changed = self.armed || self.trigger.is_some() || self.mounted.get().is_some();
        self.armed = false;
        self.held_confirm = None;
        if changed {
            self.set_trigger(None);
            self.invalidate();
        }
        changed
    }

    fn set_trigger(&mut self, trigger: Option<Trigger>) -> bool {
        if self.trigger == trigger { return false; }
        self.invalidate();
        self.rows = trigger.as_ref().map(|t| slash_catalog::matching(&t.prefix).collect()).unwrap_or_default();
        self.trigger = trigger;
        self.selected = 0;
        self.scroll.set_offset(point(px(0.), px(0.)));
        true
    }
}

impl ComposerView {
    fn slash_available(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.blocked || self.route.is_none() || !window.is_visible() || !window.is_window_active()
            || cx.has_active_drag() || gpui_base::active_focus_trap(window, cx).is_some()
            || self.editor.saw_preedit { return false; }
        {
            let picker = self.picker.borrow();
            if picker.is_busy() || picker.closing() { return false; }
        }
        self.editor.input.update(cx, |state, cx| {
            state.is_editable() && state.focus_handle(cx).is_focused(window)
                && state.marked_text_range(window, cx).is_none()
        })
    }

    fn live_slash(&self, cx: &App) -> Option<Trigger> {
        let input = self.editor.input.read(cx);
        let selection = input.selected_range(); // GPUI Base's native UTF-8 byte selection.
        if !selection.is_empty() { return None; }
        let text = input.value();
        // Leave Enter to the Composer's local rejection, even with the caret
        // inside a retired name where a partial prefix could match other rows.
        if retired_slash_command(&text) { return None; }
        slash_catalog::trigger(&text, selection)
    }

    pub(super) fn sync_slash(&mut self, edited: bool, window: &mut Window, cx: &mut Context<Self>) {
        let completed = edited && std::mem::take(&mut self.slash.skip_completion_change);
        if !self.slash.armed && !edited && self.slash.held_confirm.is_none() { return; }
        if !self.slash_available(window, cx) {
            if self.slash.dismiss() { cx.notify(); }
            return;
        }
        if completed { return; }
        if edited {
            // Even an edit leaving the same prefix retires a press over the old document.
            self.slash.armed = true;
            self.slash.invalidate();
        }
        if self.slash.armed {
            let trigger = self.live_slash(cx);
            if self.slash.set_trigger(trigger) || edited { cx.notify(); }
        }
    }

    fn valid_slash(&mut self, generation: u64, window: &mut Window, cx: &mut Context<Self>) -> Option<Mounted> {
        let mounted = self.slash.mounted.get()?;
        if self.slash.generation != generation || mounted.generation != generation { return None; }
        if !self.slash_available(window, cx) || self.live_slash(cx) != self.slash.trigger {
            self.sync_slash(false, window, cx);
            return None;
        }
        Some(mounted)
    }

    fn complete_slash(&mut self, name: &'static str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(trigger) = self.slash.trigger.clone() else { return false; };
        if !slash_catalog::matching(&trigger.prefix).any(|cmd| cmd.name == name) { return false; }
        let replacement = format!("/{name}");
        let outcome = self.editor.input.update(cx, |input, cx| {
            if !input.is_editable() || !input.focus_handle(cx).is_focused(window) || input.marked_text_range(window, cx).is_some() {
                return None;
            }
            let text = input.value();
            if slash_catalog::trigger(&text, input.selected_range()).as_ref() != Some(&trigger) { return None; }
            if text.get(trigger.token.clone())? == replacement { return Some(false); }
            let utf16 = to_utf16(&text, trigger.token)?;
            // Explicit native range, so Base owns undo and places the caret at
            // the inserted token's end. Never stage a selection or rewrite the suffix.
            input.replace_text_in_range(Some(utf16), &replacement, window, cx);
            Some(true)
        });
        let Some(changed) = outcome else { return false; };
        self.editor.scroll.cancel();
        self.slash.dismiss();
        self.slash.skip_completion_change = changed;
        cx.notify();
        true
    }
}

fn to_utf16(text: &str, bytes: Range<usize>) -> Option<Range<usize>> {
    let start = text.get(..bytes.start)?.encode_utf16().count();
    let len = text.get(bytes)?.encode_utf16().count();
    Some(start..start + len)
}

#[derive(Clone, Copy, PartialEq)]
enum Confirm { Enter, Tab }

fn step(selected: usize, count: usize, down: bool) -> usize {
    if down { (selected + 1) % count } else { (selected + count - 1) % count }
}

impl MainView {
    pub(crate) fn with_slash_glass(mut self, glass: OverlayGlass) -> Self {
        self.slash_glass = Some(glass);
        self
    }

    /// Host capture handler, before topbar shortcuts. Use exact NoAction
    /// reservations for `PionSlashActive && Input` to reach raw key dispatch.
    pub(crate) fn slash_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let stroke = &event.keystroke;
        if !self.chat_visible() || self.panel_open || self.composer_hidden() || event.prefer_character_input
            || stroke.modifiers.modified() || stroke.modifiers.shift || stroke.modifiers.function {
            return false;
        }
        let key = stroke.key.as_str();
        let confirm = match key { "enter" => Some(Confirm::Enter), "tab" => Some(Confirm::Tab), _ => None };
        if confirm.is_none() && !matches!(key, "escape" | "up" | "down") { return false; }
        let handled = self.composer.update(cx, |view, cx| {
            if !event.is_held { view.slash.held_confirm = None; }
            if event.is_held && confirm.is_some() && view.slash.held_confirm == confirm
                && view.slash_available(window, cx) { return true; }
            if view.valid_slash(view.slash.generation, window, cx).is_none() { return false; }
            match key {
                "up" | "down" if !view.slash.rows.is_empty() => {
                    view.slash.selected = step(view.slash.selected, view.slash.rows.len(), key == "down");
                    view.slash.scroll.scroll_to_item(view.slash.selected);
                    view.slash.press = None;
                }
                "escape" => { view.slash.dismiss(); }
                _ if confirm.is_some() && !event.is_held && !view.slash.rows.is_empty() => {
                    let name = view.slash.rows[view.slash.selected].name;
                    // Enter executes only when the whole draft already names the
                    // selected command. Tab and completion clicks always fill.
                    let exact_enter = confirm == Some(Confirm::Enter)
                        && desktop_command_name(&view.editor.input.read(cx).value()) == Some(name);
                    if exact_enter && view.active_backend_route().is_some() {
                        // Keep the exact draft and menu when execution is blocked.
                        // The button can independently offer Stop during streaming.
                        if let Some(action @ SenderAction::Command(_)) = view.sender_action(cx)
                            && view.can_activate_sender(window, cx) {
                            view.emit_backend_action(action, cx);
                        }
                    } else if !view.complete_slash(name, window, cx) { return false; }
                    view.slash.held_confirm = confirm;
                }
                _ => {} // A held confirmation may never select a row.
            }
            cx.notify();
            true
        });
        if handled {
            window.prevent_default();
            cx.stop_propagation();
            window.refresh();
        }
        handled
    }

    /// Retire input and optical witnesses before opening a host dialog or closing.
    pub(crate) fn dismiss_slash(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(glass) = &self.slash_glass { glass.set(None); }
        if self.composer.update(cx, |view, cx| {
            let changed = view.slash.dismiss();
            if changed { cx.notify(); }
            changed
        }) {
            cx.notify();
            window.refresh();
        }
    }

    pub(super) fn slash_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<SlashOverlay> {
        if let Some(glass) = &self.slash_glass { glass.set(None); }
        let (generation, rows, selected, scroll, mounted, label) = self.composer.update(cx, |view, cx| {
            view.slash.glass = self.slash_glass.clone();
            view.sync_slash(false, window, cx);
            let slash = &view.slash;
            slash.trigger.as_ref()?;
            let label = if view.backend_command_admitted { "斜杠命令" } else { LABEL };
            Some((slash.generation, slash.rows.clone(), slash.selected, slash.scroll.clone(), slash.mounted.clone(), label))
        })?;
        let ink = rgb(if self.forced_colors { 0xffffff } else { 0xe8f4f5 });
        let soft = rgb(if self.forced_colors { 0xffffff } else { 0xc1d1d4 });
        let forced = self.forced_colors;
        let num_rows = rows.len().max(1);
        let panel = div().id("slash-panel").relative().size_full().rounded(px(CORNER)).overflow_hidden().occlude()
            .flex().flex_col().text_color(ink)
            .when(forced, |panel| panel.bg(rgb(0x000000)).border_1().border_color(ink))
            .children(self.slash_glass.as_ref().filter(|_| !forced).map(|glass| overlay_glass_layer(glass, CORNER)))
            .child(div().h(px(LABEL_HEIGHT)).flex_none().flex().items_center().px(px(14.))
                .text_size(px(12.)).truncate().child(label))
            .child(div().id("slash-list").min_h(px(0.)).flex_1().overflow_y_scroll().track_scroll(&scroll)
                .when(rows.is_empty(), |list| list.child(
                    div().px(px(14.)).h(px(ROW_HEIGHT)).flex().items_center().text_size(px(14.))
                        .text_color(soft).child("没有匹配的命令")))
                .children(rows.into_iter().enumerate().map(|(i, Command { name, description, source })| {
                    div().id((ElementId::from("slash-row"), name)).h(px(ROW_HEIGHT)).flex_none().flex().flex_col().justify_center()
                        .mx(px(6.)).px(px(8.)).rounded(px(8.)).border_1().border_color(gpui::transparent_black())
                        .when(i == selected, |d| d.border_color(ink)).hover(|d| d.border_color(soft))
                        .cursor_pointer()
                        .capture_any_mouse_down(cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                            window.prevent_default(); // Keep Textarea as the caret and IME owner.
                            this.composer.update(cx, |view, cx| {
                                view.slash.press = None;
                                let mods = event.modifiers;
                                if event.button != MouseButton::Left || mods.modified() || mods.shift || mods.function { return; }
                                if let Some(mounted) = view.valid_slash(generation, window, cx) {
                                    view.slash.press = Some(Press { mounted, name, position: event.position, scroll: view.slash.scroll.offset() });
                                }
                            });
                        }))
                        .on_click(cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                            let gpui::ClickEvent::Mouse(click) = event else { return; };
                            if !primary_activation(event) { return; }
                            this.composer.update(cx, |view, cx| {
                                let Some(press) = view.slash.press.take() else { return; };
                                if press.name != name || press.position != click.down.position || press.scroll != view.slash.scroll.offset()
                                    || view.valid_slash(generation, window, cx) != Some(press.mounted) { return; }
                                view.complete_slash(name, window, cx);
                            });
                        }))
                        .child(div().flex().items_center().justify_between().gap(px(6.))
                            .child(div().min_w(px(0.)).truncate().text_size(px(15.)).child(format!("/{name}")))
                            .child(div().flex_none().text_size(px(11.)).text_color(soft)
                                .child(if source == "pion" { "Pion" } else { "内置" })))
                        .child(div().truncate().text_size(px(12.)).text_color(soft).child(description))
                })));
        Some(SlashOverlay { panel, generation, num_rows, mounted })
    }
}

pub(super) struct SlashOverlay {
    panel: DivWithId,
    generation: u64,
    num_rows: usize,
    mounted: Rc<Cell<Option<Mounted>>>,
}

type DivWithId = gpui::Stateful<Div>;

impl SlashOverlay {
    pub(super) fn prepaint(self, shell: Option<Bounds<Pixels>>, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
        let bounds = shell.and_then(|shell| panel_bounds(shell, window.content_mask().bounds, self.num_rows));
        self.mounted.set(bounds.map(|bounds| Mounted { generation: self.generation, bounds }));
        let bounds = bounds?;
        let exact = |length| AvailableSpace::Definite(length);
        let mut panel = self.panel.w(bounds.size.width).h(bounds.size.height).into_any_element();
        panel.prepaint_as_root(bounds.origin, size(exact(bounds.size.width), exact(bounds.size.height)), window, cx);
        Some(panel)
    }
}

fn panel_bounds(shell: Bounds<Pixels>, pane: Bounds<Pixels>, rows: usize) -> Option<Bounds<Pixels>> {
    let left = shell.left().max(pane.left() + px(GAP));
    let right = shell.right().min(pane.right() - px(GAP));
    let width = (right - left).min(px(560.));
    let bottom = shell.top().min(pane.bottom()) - px(GAP);
    let available = bottom - pane.top() - px(GAP);
    let full_rows = ((available.as_f32() - LABEL_HEIGHT - 2.) / ROW_HEIGHT).floor() as usize;
    let visible = rows.min(6).min(full_rows);
    if width < px(112.) || visible == 0 { return None; }
    let height = px(LABEL_HEIGHT + 2. + visible as f32 * ROW_HEIGHT);
    Some(Bounds { origin: point(left, bottom - height), size: size(width, height) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_ranges_convert_unicode_indentation_without_touching_suffix() {
        let draft = "\u{3000}/set 🐱\n尾";
        assert_eq!(to_utf16(draft, 3..7), Some(1..5));
        assert_eq!(to_utf16(draft, 1..7), None);
        assert_eq!(to_utf16(draft, 3..9), None);
    }

    #[test]
    fn menu_stays_above_shell_and_inside_its_pane() {
        let pane = Bounds { origin: point(px(92.), px(91.)), size: size(px(450.), px(500.)) };
        let shell = Bounds { origin: point(px(116.), px(410.)), size: size(px(402.), px(155.)) };
        let menu = panel_bounds(shell, pane, 31).unwrap();
        assert_eq!(menu.bottom(), shell.top() - px(GAP));
        assert_eq!(menu.left(), shell.left());
        assert!(menu.top() >= pane.top() && menu.right() <= pane.right());
        let short = Bounds { origin: point(px(92.), px(350.)), ..pane };
        assert!(panel_bounds(shell, short, 31).is_none());
        assert_eq!(step(0, 6, false), 5);
        assert_eq!(step(5, 6, true), 0);
    }
}
