//! Chat-local completion. The existing Textarea owns the document, IME and history.

use pion_native_dev::scroll::SmoothViewport;
use std::ops::Range;

use gpui::{Div, KeyDownEvent, MouseButton, Point, Rgba, ScrollHandle};
use pion_native_dev::conversation_state::{desktop_command_name, retired_slash_command};

use super::*;
use crate::slash_catalog::{self, Command, Trigger};

const LABEL: &str = "斜杠命令 · 仅本地补全";
pub(super) const KEY_CONTEXT: &str = "PionSlashActive";

#[derive(Clone, Copy, PartialEq)]
struct Mounted {
    generation: u64,
    bounds: Bounds<Pixels>,
}

impl Mounted {
    fn measure(generation: u64, viewport: Bounds<Pixels>, clip: Bounds<Pixels>) -> Option<Self> {
        let bounds = viewport.intersect(&clip);
        (bounds.size.width > px(0.) && bounds.size.height >= px(CompletionDetail::ROW_HEIGHT))
            .then_some(Self { generation, bounds })
    }
}

#[derive(Clone, Copy, PartialEq)]
struct VisibleSelection {
    generation: u64,
    index: usize,
    scroll: Point<Pixels>,
}

impl VisibleSelection {
    fn measure(&self, row: Bounds<Pixels>, clip: Bounds<Pixels>) -> Option<Self> {
        let visible = row.intersect(&clip);
        (visible.size.width > px(0.) && row.size.height > px(0.)
            && row.top() >= clip.top() && row.bottom() <= clip.bottom()).then_some(*self)
    }
}

#[derive(Clone, Copy, PartialEq)]
struct VisibleRow {
    generation: u64,
    scroll: Point<Pixels>,
    bounds: Bounds<Pixels>,
}

impl VisibleRow {
    fn measure(generation: u64, scroll: Point<Pixels>, bounds: Bounds<Pixels>, clip: Bounds<Pixels>) -> Option<Self> {
        (bounds.size.width > px(0.) && bounds.size.height > px(0.)
            && bounds.left() >= clip.left() && bounds.right() <= clip.right()
            && bounds.top() >= clip.top() && bounds.bottom() <= clip.bottom())
            .then_some(Self { generation, scroll, bounds })
    }
}

struct Press {
    mounted: Mounted,
    row: VisibleRow,
    name: &'static str,
    position: Point<Pixels>,
    revision: u64,
}

#[derive(Default)]
struct HoverFade {
    curve: ScalarTransition,
    hovered: bool,
    displayed: f32,
}

#[derive(Default)]
pub(super) struct SlashState {
    armed: bool,
    skip_completion_change: bool,
    generation: u64,
    trigger: Option<Trigger>,
    rows: Vec<Command>,
    levels: Vec<&'static str>,
    selected: usize,
    scroll: ScrollHandle,
    mounted: Rc<Cell<Option<Mounted>>>,
    visible_selection: Rc<Cell<Option<VisibleSelection>>>,
    press: Option<Press>,
    held_confirm: Option<Confirm>,
    hovered: Option<&'static str>,
    hover_fades: HashMap<&'static str, HoverFade>,
}

impl SlashState {
    fn unmount(&mut self) {
        self.mounted.set(None);
        self.visible_selection.set(None);
        self.press = None;
        self.hovered = None;
        self.hover_fades.clear();
    }

    fn invalidate(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.unmount();
    }

    fn mounted(&self) -> Option<Mounted> {
        self.mounted.get().filter(|mount| mount.generation == self.generation)
    }

    fn selection_visible(&self) -> bool {
        self.visible_selection.get() == Some(VisibleSelection {
            generation: self.generation, index: self.selected, scroll: self.scroll.offset(),
        })
    }

    fn pointer_row(&self, witness: Option<VisibleRow>, position: Point<Pixels>) -> Option<VisibleRow> {
        witness.filter(|row| row.generation == self.generation && row.scroll == self.scroll.offset()
            && row.bounds.contains(&position))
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

    pub(super) fn set_levels(&mut self, levels: &[&'static str]) -> bool {
        if self.levels == levels { return false; }
        levels.clone_into(&mut self.levels);
        if !self.trigger.as_ref().is_some_and(|t| t.levels) { return false; }
        let trigger = self.trigger.take();
        self.set_trigger(trigger)
    }

    fn completing_level(&self, draft: &str) -> bool {
        self.rows.get(self.selected).is_some_and(|row| row.level.is_some()
            && !draft.split_whitespace().nth(1).is_some_and(|arg| crate::p4_models::THINKING_LEVELS.contains(&arg)))
    }

    fn set_trigger(&mut self, trigger: Option<Trigger>) -> bool {
        if self.trigger == trigger { return false; }
        self.invalidate();
        self.rows = trigger.as_ref().map(|t| t.rows(&self.levels)).unwrap_or_default();
        self.trigger = trigger;
        self.selected = 0;
        self.scroll.set_offset(point(px(0.), px(0.)));
        true
    }
}

impl ComposerView {
    fn slash_available(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.blocked || self.model_search.is_some() || self.route.is_none() || !window.is_visible() || !window.is_window_active()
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
        let mounted = self.slash.mounted()?;
        if mounted.generation != generation { return None; }
        if !self.slash_available(window, cx) || self.live_slash(cx) != self.slash.trigger {
            self.sync_slash(false, window, cx);
            return None;
        }
        Some(mounted)
    }

    fn complete_slash(&mut self, name: &'static str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(trigger) = self.slash.trigger.clone() else { return false; };
        let Some(row) = self.slash.rows.iter().find(|row| row.key() == name) else { return false; };
        let mut replacement = row.text();
        let offer_levels = name == "thinking" && !self.slash.levels.is_empty()
            && trigger.token.end == self.editor.input.read(cx).value().len();
        if offer_levels { replacement.push(' '); }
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
        self.slash.skip_completion_change = changed && !offer_levels;
        if offer_levels { self.slash.armed = true; }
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

fn typed_command(confirm: Option<Confirm>, draft: &str, backend: bool) -> bool {
    confirm == Some(Confirm::Enter) && backend && desktop_command_name(draft).is_some()
}

fn step(selected: usize, count: usize, down: bool) -> usize {
    if down { (selected + 1) % count } else { (selected + count - 1) % count }
}

fn row_fill(ink: Rgba, forced: bool, selected: bool, gain: f32) -> Rgba {
    if forced {
        // High contrast uses static fills; the selected title stays underlined.
        rgb(match (selected, gain > 0.) {
            (true, true) => 0x505050,
            (true, false) => 0x383838,
            (false, true) => 0x242424,
            (false, false) => 0x000000,
        })
    } else {
        ink.opacity(if selected { 0.12 } else { 0. })
    }
}

impl MainView {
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
        let eligible = self.slash_detail_allowed(window, cx);
        let requested = self.chat.slash_detail_requested();
        let settled = eligible && self.chat.slash_detail_interactive();
        let handled = self.composer.update(cx, |view, cx| {
            if !event.is_held { view.slash.held_confirm = None; }
            if event.is_held && confirm.is_some() && view.slash.held_confirm == confirm
                && view.slash_available(window, cx) { return true; }
            if !(eligible || requested) || view.slash.trigger.is_none() || !view.slash_available(window, cx) { return false; }
            // Exact typed Enter uses the live draft through the normal submit
            // gate, even before disclosure settles or the rows catch up.
            let draft = view.editor.input.read(cx).value();
            if !event.is_held && typed_command(confirm, &draft, view.active_backend_route().is_some())
                && !view.slash.completing_level(&draft) {
                view.editor.scroll.cancel();
                view.submit_editor(event, window, cx);
                view.slash.held_confirm = confirm;
                return true;
            }
            // Once completion owns the gesture, a transient clip or a resize
            // before the next layout must not fall through to submit or focus.
            let mounted = settled && view.slash.mounted().is_some();
            if view.live_slash(cx) != view.slash.trigger {
                // A key arriving between a document edit and its layout must
                // not activate the old row or fall through to normal submit.
                view.sync_slash(false, window, cx);
                view.slash.held_confirm = confirm;
                return true;
            }
            match key {
                "up" | "down" if mounted && !view.slash.rows.is_empty() => {
                    view.slash.selected = step(view.slash.selected, view.slash.rows.len(), key == "down");
                    view.slash.scroll.scroll_to_item(view.slash.selected);
                    view.slash.press = None;
                }
                "escape" => { view.slash.dismiss(); }
                _ if confirm.is_some() && !event.is_held => {
                    // No desktop candidate: preserve the editor's normal Enter
                    // for SDK resource commands, after checking the live token.
                    if confirm == Some(Confirm::Enter) && view.slash.rows.is_empty() && view.active_backend_route().is_some() {
                        view.editor.scroll.cancel();
                        view.submit_editor(event, window, cx);
                        view.slash.held_confirm = confirm;
                        return true;
                    }
                    if !mounted || view.slash.rows.is_empty() || !view.slash.selection_visible() {
                        view.slash.held_confirm = confirm;
                        if mounted && !view.slash.rows.is_empty() {
                            // Reveal a scrolled-away selection; only a fresh press confirms.
                            view.slash.scroll.scroll_to_item(view.slash.selected);
                            cx.notify();
                        }
                        return true;
                    }
                    let name = view.slash.rows[view.slash.selected].key();
                    view.complete_slash(name, window, cx);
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

    /// Retire the edit-owned drawer intent without changing the route's
    /// manual disclosure or any command request owned by the workspace.
    pub(crate) fn dismiss_slash(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let display_changed = self.chat.set_slash_detail(false);
        let input_changed = self.composer.update(cx, |view, cx| {
            let changed = view.slash.dismiss();
            if changed { cx.notify(); }
            changed
        });
        if display_changed || input_changed {
            cx.notify();
            window.refresh();
        }
    }

    fn slash_drawer_available(&self, cx: &App) -> bool {
        !self.panel_open && !(self.chat.backend_drawer_requested(false) && self.chat.command_drawer_present(cx))
    }

    fn slash_detail_allowed(&self, window: &Window, cx: &App) -> bool {
        self.slash_drawer_available(cx) && self.status_header(window).is_some_and(|header| {
            ChatView::slash_detail_fits(self.status_space(self.content_height(window), header))
        })
    }

    fn slash_rows_active(&self, window: &Window, cx: &App) -> bool {
        self.slash_detail_allowed(window, cx) && self.chat.slash_detail_interactive()
    }

    pub(super) fn slash_detail(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<CompletionDetail> {
        if !self.slash_drawer_available(cx) {
            self.dismiss_slash(window, cx);
            return None;
        }
        let eligible = self.slash_detail_allowed(window, cx);
        let forced = self.forced_colors;
        let immediate = forced || cx.reduce_motion();
        let now = self.picker_frame.0;
        let (generation, rows, selected, scroll, mounted, visible_selection, label, empty, animating) = self.composer.update(cx, |view, cx| {
            view.sync_slash(false, window, cx);
            let slash = &mut view.slash;
            if !eligible {
                // A resize suspends the lane, while the live edit can reopen it
                // when space returns. Explicit dismissal still disarms it.
                slash.unmount();
                return None;
            }
            let levels = slash.trigger.as_ref()?.levels;
            let mounted = slash.mounted.take().is_some();
            slash.visible_selection.set(None);
            if !mounted { slash.hovered = None; }
            if immediate || !mounted { slash.hover_fades.clear(); }
            let (mut rows, mut animating) = (Vec::with_capacity(slash.rows.len()), false);
            for &command in &slash.rows {
                let key = command.key();
                let hovered = slash.hovered == Some(key);
                let gain = if immediate { if hovered { 1. } else { 0. } }
                    else if hovered || slash.hover_fades.contains_key(key) {
                        let fade = slash.hover_fades.entry(key).or_default();
                        if hovered != fade.hovered {
                            fade.hovered = hovered;
                            fade.curve = ScalarTransition::new(fade.displayed);
                            fade.curve.retarget(now, if hovered { 1. } else { 0. }, if hovered { 0.160 } else { 0.085 });
                        }
                        let gain = fade.curve.sample(now);
                        fade.displayed = gain;
                        let moving = fade.curve.active(now);
                        animating |= moving;
                        if !moving && !hovered { slash.hover_fades.remove(key); }
                        gain
                    } else { 0. };
                rows.push((command, gain));
            }
            let label = if levels { "思考等级" } else if view.backend_command_admitted { "斜杠命令" } else { LABEL };
            let empty = if levels { "暂无匹配的思考等级" } else { "没有匹配的命令" };
            Some((slash.generation, rows, slash.selected, slash.scroll.clone(), slash.mounted.clone(),
                slash.visible_selection.clone(), label, empty, animating))
        })?;
        let ink = rgb(if forced { 0xffffff } else { 0xf1e9df });
        let soft = rgb(if forced { 0xffffff } else { 0xc6baac });
        let panel = div().id("slash-list").relative().w_full().min_w_0().min_h(px(0.)).flex_1()
            .text_color(ink)
                .when(rows.is_empty(), |list| list.child(
                    div().px(px(14.)).h(px(CompletionDetail::ROW_HEIGHT)).flex_none().flex().items_center().text_size(px(14.))
                        .text_color(soft).child(empty)))
                .children(rows.into_iter().enumerate().map(|(i, (command, gain))| {
                    let Command { description, source, .. } = command;
                    let name = command.key();
                    let selected = i == selected;
                    let id = (ElementId::from(("slash-row", generation)), name);
                    let row_witness = Rc::new(Cell::new(None));
                    let down_witness = row_witness.clone();
                    let click_witness = row_witness.clone();
                    let selection_witness = selected.then(|| visible_selection.clone());
                    let row_scroll = scroll.clone();
                    div().id(id).h(px(CompletionDetail::ROW_HEIGHT)).relative().flex_none().flex().flex_col().justify_center()
                        .mx(px(6.)).px(px(8.)).rounded(px(8.))
                        .child(canvas(move |bounds, window, _| {
                            // This row's translated bounds and its inherited list/drawer clip.
                            let clip = window.content_mask().bounds;
                            let scroll = row_scroll.offset();
                            row_witness.set(VisibleRow::measure(generation, scroll, bounds, clip));
                            if let Some(witness) = &selection_witness {
                                let selection = VisibleSelection { generation, index: i, scroll };
                                witness.set(selection.measure(bounds, clip));
                            }
                        }, |_, _, _, _| {}).absolute().inset_0())
                        .when(selected || forced, |row| row.bg(row_fill(ink, forced, selected, gain)))
                        .when(!immediate && gain > 0., |row| row.child(crate::controls::content_glass::floating(8., gain, false)))
                        .when(immediate && gain > 0., |row| row.underline())
                        .cursor_pointer()
                        .on_hover(cx.listener(move |this, over: &bool, window, cx| {
                            if *over && !this.slash_rows_active(window, cx) { return; }
                            let changed = this.composer.update(cx, |view, _| {
                                let slash = &mut view.slash;
                                if slash.generation != generation || slash.mounted.get().is_none() { return false; }
                                if *over && window.is_window_active() && slash.hovered != Some(name) {
                                    slash.hovered = Some(name);
                                } else if !*over && slash.hovered == Some(name) {
                                    slash.hovered = None;
                                } else { return false; }
                                true
                            });
                            if changed { cx.notify(); }
                        }))
                        .capture_any_mouse_down(cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                            window.prevent_default(); // Keep Textarea as the caret and IME owner.
                            if !this.slash_rows_active(window, cx) { return; }
                            this.composer.update(cx, |view, cx| {
                                view.slash.press = None;
                                let mods = event.modifiers;
                                if event.button != MouseButton::Left || mods.modified() || mods.shift || mods.function { return; }
                                if let Some(mounted) = view.valid_slash(generation, window, cx)
                                    && mounted.bounds.contains(&event.position)
                                    && let Some(row) = view.slash.pointer_row(down_witness.get(), event.position) {
                                    view.slash.press = Some(Press { mounted, row, name, position: event.position,
                                        revision: view.editor.revision.get() });
                                }
                            });
                        }))
                        .on_click(cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                            let gpui::ClickEvent::Mouse(click) = event else { return; };
                            if !primary_activation(event) || !this.slash_rows_active(window, cx) { return; }
                            this.composer.update(cx, |view, cx| {
                                let Some(press) = view.slash.press.take() else { return; };
                                if press.name != name || press.position != click.down.position
                                    || press.revision != view.editor.revision.get()
                                    || view.valid_slash(generation, window, cx) != Some(press.mounted)
                                    || view.slash.pointer_row(click_witness.get(), click.up.position) != Some(press.row) { return; }
                                view.complete_slash(name, window, cx);
                            });
                        }))
                        .child(div().flex().items_center().justify_between().gap(px(6.))
                            .child(div().min_w(px(0.)).truncate().text_size(px(15.)).line_height(px(18.))
                                .when(selected, |title| title.underline()).child(command.text()))
                            .child(div().flex_none().text_size(px(11.)).line_height(px(15.)).text_color(soft)
                                .child(if source == "pion" { "Oneiron" } else { "内置" })))
                        .child(div().truncate().text_size(px(12.)).line_height(px(15.)).text_color(soft).child(description))
                        .map(crate::p4_models::panel_style::Projected)
                })).smooth_y(window, cx, Some(&scroll));
        // Measure the viewport from outside its translated scroll content,
        // inside the status drawer's animated clip.
        let panel = div().relative().flex().w_full().min_w_0().flex_1().min_h(px(0.))
            .child(canvas(move |bounds, window, _| {
                let measured = Mounted::measure(generation, bounds, window.content_mask().bounds);
                mounted.set(measured);
                if measured.is_some() && animating { window.request_animation_frame(); }
            }, |_, _, _, _| {}).absolute().inset_0()).child(panel);
        Some(CompletionDetail { label, panel })
    }
}

pub(crate) struct CompletionDetail {
    pub(crate) label: &'static str,
    pub(crate) panel: Div,
}

impl CompletionDetail {
    pub(crate) const ROW_HEIGHT: f32 = 38.;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_typed_command_can_execute_without_waiting_for_completion_rows() {
        assert!(typed_command(Some(Confirm::Enter), "/new", true));
        assert!(!typed_command(Some(Confirm::Tab), "/new", true));
        assert!(!typed_command(Some(Confirm::Enter), "/ne", true));
        assert!(!typed_command(Some(Confirm::Enter), "/new", false));

        let handler = include_str!("slash_panel.rs").split_once("pub(crate) fn slash_key(").unwrap().1
            .split_once("pub(crate) fn dismiss_slash(").unwrap().0;
        let submit = handler.find("view.submit_editor(event, window, cx)").unwrap();
        assert!(submit < handler.find("let mounted =").unwrap());
        assert!(!handler.contains("sender_action("));
    }

    #[test]
    fn a_partial_level_completes_before_enter_and_a_full_one_submits() {
        let mut slash = SlashState::default();
        slash.set_levels(&["off", "high"]);
        for (text, complete) in [("/thinking", false), ("/thinking ", true), ("/thinking h", true), ("/thinking high", false)] {
            slash.set_trigger(slash_catalog::trigger(text, text.len()..text.len()));
            assert_eq!(slash.completing_level(text), complete);
        }
        assert!(slash.set_levels(&["low"]));
        assert!(slash.rows.is_empty());
    }

    #[test]
    fn native_ranges_convert_unicode_indentation_without_touching_suffix() {
        let draft = "\u{3000}/set 🐱\n尾";
        assert_eq!(to_utf16(draft, 3..7), Some(1..5));
        assert_eq!(to_utf16(draft, 1..7), None);
        assert_eq!(to_utf16(draft, 3..9), None);
    }

    #[test]
    fn row_hover_leaves_fill_unchanged_and_keeps_selection_distinct() {
        let ink = rgb(0xe8f4f5);
        let opacity = |gain| row_fill(ink, false, false, gain).a;
        assert_eq!(opacity(0.), 0.);
        assert_eq!([opacity(0.5), opacity(1.)], [0., 0.]);
        assert_eq!(row_fill(ink, false, true, 0.), row_fill(ink, false, true, 1.));
        assert!(row_fill(ink, false, true, 1.).a > opacity(1.));
        assert_ne!(row_fill(ink, true, true, 0.), row_fill(ink, true, false, 1.));
    }

    #[test]
    fn confirmation_needs_a_full_clip_and_the_current_selected_row() {
        let rect = |y, h| Bounds::new(point(px(0.), px(y)), gpui::size(px(40.), px(h)));
        let viewport = rect(0., 76.);
        let row = rect(0., 38.);
        let selection = VisibleSelection { generation: 0, index: 0, scroll: Point::default() };
        let slash = SlashState::default();

        assert!(Mounted::measure(0, viewport, rect(74., 2.)).is_none());
        assert!(Mounted::measure(0, viewport, rect(0., 38.)).is_some());
        assert!(selection.measure(row, rect(38., 38.)).is_none());
        assert!(selection.measure(row, rect(1., 38.)).is_none());
        slash.visible_selection.set(selection.measure(row, rect(0., 38.)));
        assert!(slash.selection_visible());
        slash.visible_selection.set(Some(VisibleSelection { index: 1, ..selection }));
        assert!(!slash.selection_visible());
        slash.visible_selection.set(Some(VisibleSelection { scroll: point(px(0.), px(-38.)), ..selection }));
        assert!(!slash.selection_visible());
    }

    #[test]
    fn pointer_requires_the_full_prepainted_row_at_the_current_scroll_and_generation() {
        let rect = |y, h| Bounds::new(point(px(0.), px(y)), gpui::size(px(40.), px(h)));
        let mut slash = SlashState::default();
        let viewport = rect(0., 76.);
        let clip = rect(1., 38.);
        assert!(Mounted::measure(slash.generation, viewport, clip).is_some());
        let measure = |row, clip| VisibleRow::measure(slash.generation, slash.scroll.offset(), row, clip);
        let cursor = point(px(10.), px(10.));
        assert!(slash.pointer_row(measure(rect(0., 38.), clip), cursor).is_none());
        let second = point(px(10.), px(38.5));
        assert!(slash.pointer_row(measure(rect(38., 38.), clip), second).is_none());
        let witness = measure(rect(0., 38.), viewport);
        assert!(slash.pointer_row(witness, cursor).is_some());
        assert!(slash.pointer_row(witness, second).is_none());
        slash.scroll.set_offset(point(px(0.), px(-1.)));
        assert!(slash.pointer_row(witness, cursor).is_none());
        slash.scroll.set_offset(Point::default());
        slash.invalidate();
        assert!(slash.pointer_row(witness, cursor).is_none());
    }

    #[test]
    fn selection_wraps_in_both_directions() {
        assert_eq!(step(0, 6, false), 5);
        assert_eq!(step(5, 6, true), 0);
    }
}
