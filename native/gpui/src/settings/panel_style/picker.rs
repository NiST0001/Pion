//! Shared wiring for controlled P4 panel dropdowns. The panels own the choices and commits.
use std::rc::Rc;

use gpui::{AnyElement, Context, FocusHandle, Role, ScrollHandle, Window, div, prelude::*, px, rgb};
use gpui_base::{Popup, Select, actions::{Cancel, SelectDown, SelectUp}};

use super::{panel_feedback, raised};
use crate::theme::NativePalette;

const RADIUS: f32 = 8.;

pub struct PickerChoice<V> {
    pub label: String,
    pub value: V,
}

pub struct PickerView<'a, K, V> {
    pub kind: K,
    pub id: &'static str,
    pub title: String,
    pub choices: Vec<PickerChoice<V>>,
    pub enabled: bool,
    pub focus: &'a FocusHandle,
    pub palette: NativePalette,
    pub group: fn(&V) -> Option<&str>,
}

/// One open menu per panel, with a distinct trigger focus handle supplied by the caller.
pub struct PanelPicker<K> {
    menu: Option<K>,
    generation: Rc<()>,
    highlighted: usize,
    scroll: ScrollHandle,
}

impl<K> Default for PanelPicker<K> {
    fn default() -> Self {
        Self { menu: None, generation: Rc::new(()), highlighted: 0, scroll: ScrollHandle::default() }
    }
}

type Owner<P, K> = dyn Fn(&mut P) -> Option<&mut PanelPicker<K>>;

struct OpenMenu<P, K> {
    owner: Rc<Owner<P, K>>,
    enabled: bool,
    kind: K,
    generation: Rc<()>,
}

impl<P, K: Copy + PartialEq + 'static> OpenMenu<P, K> {
    fn current<'a>(&self, panel: &'a mut P) -> Option<&'a mut PanelPicker<K>> {
        if !self.enabled { return None; }
        (self.owner)(panel).filter(|state| state.is_open(self.kind) && state.is_current(&self.generation))
    }
}

#[derive(Clone, Copy)]
enum Direction { Up, Down }

fn next_index(index: usize, len: usize, direction: Direction) -> Option<usize> {
    let last = len.checked_sub(1)?;
    Some(match direction {
        Direction::Up if index > 0 && index <= last => index - 1,
        Direction::Up => last,
        Direction::Down if index < last => index + 1,
        Direction::Down => 0,
    })
}

impl<K: Copy + PartialEq + 'static> PanelPicker<K> {
    pub fn is_open(&self, kind: K) -> bool { self.menu == Some(kind) }

    /// Retire callbacks even when closed (e.g. when a panel swaps scopes or choices).
    pub fn retire(&mut self) {
        self.menu = None;
        self.generation = Rc::new(());
        self.highlighted = 0;
    }

    fn is_current(&self, generation: &Rc<()>) -> bool { Rc::ptr_eq(&self.generation, generation) }

    fn open(&mut self, kind: K, generation: Rc<()>) {
        self.menu = Some(kind);
        self.generation = generation;
        self.highlighted = 0;
    }

    pub fn render<P: 'static, V: Clone + 'static>(
        &self,
        view: PickerView<'_, K, V>,
        // Return the live picker only while this render's business owner is still eligible.
        current: impl Fn(&mut P) -> Option<&mut Self> + 'static,
        on_open: impl Fn(&mut P) + 'static,
        choose: impl Fn(&mut P, V, &mut Context<P>) + 'static,
        window: &mut Window,
        cx: &mut Context<P>,
    ) -> AnyElement {
        let PickerView { kind, id, title, choices, enabled, focus, palette, group } = view;
        let c = palette.colors();
        let contrast = palette == NativePalette::Contrast;
        let open = enabled && self.is_open(kind);
        let focused = enabled && window.is_window_active()
            && window.last_input_was_keyboard() && focus.is_focused(window);
        let count = choices.len();
        let generation = self.generation.clone();
        // Select opens on Up/Down before bubbling that same action to the wrapper.
        // Let that action navigate the just-opened menu, without admitting an older popup.
        let open_generation = if open { generation.clone() } else { Rc::new(()) };
        let incarnation = Rc::as_ptr(&open_generation) as usize as u64;
        let owner: Rc<Owner<P, K>> = Rc::new(current);
        let mounted = Rc::new(OpenMenu { owner: owner.clone(), enabled, kind, generation: open_generation.clone() });
        let change_open = Rc::new(cx.listener(move |panel, requested: &bool, _, cx| {
            if !enabled { return; }
            let Some(state) = owner(panel).filter(|state| state.is_current(&generation)) else { return; };
            if *requested {
                state.open(kind, open_generation.clone());
                on_open(panel);
            } else if state.is_open(kind) {
                state.retire();
            } else { return; }
            cx.notify();
        }));
        let trigger_id = gpui::ElementId::from((id, 0usize));
        let trigger = raised(div().id(trigger_id.clone()).px_3().py_2(), palette, c.surface, RADIUS, cx)
            .when(contrast, |d| d.border_1().border_color(rgb(c.border)))
            .text_size(px(14.)).line_height(px(20.)).font_weight(gpui::FontWeight::MEDIUM)
            .text_color(rgb(if enabled { c.text } else { c.muted }))
            .child(format!("{title}  {}", if open { "▴" } else { "▾" }));
        let trigger = panel_feedback(trigger, trigger_id, Rc::as_ptr(&self.generation) as usize as u64,
            enabled, open, palette, window, cx)
            .when(focused, |d| d.underline().text_color(rgb(c.accent)))
            .on_click({
                let change_open = change_open.clone();
                move |_, window, cx| change_open(&!open, window, cx)
            });
        let mut popup = Popup::new(id, trigger);
        let mut select = Select::new(id).open(open).disabled(!enabled).focus_handle(focus)
            .accessibility_label(title)
            .on_open_change(move |open, window, cx| change_open(&open, window, cx));

        if open {
            // Mounted callbacks hold this generation until the popup's frame retires.
            let choices = Rc::new(choices);
            let activate = Rc::new(cx.listener({
                let choices = choices.clone();
                let mounted = mounted.clone();
                move |panel, index: &Option<usize>, _, cx| {
                    let Some(state) = mounted.current(panel) else { return; };
                    if let Some(choice) = choices.get(index.unwrap_or(state.highlighted)) {
                        choose(panel, choice.value.clone(), cx);
                    }
                }
            }));
            let menu = raised(div(), palette, c.panel, RADIUS, cx);
            let mut rows = div().id((id, 1usize)).role(Role::ListBox).max_h(px(220.)).overflow_y_scroll()
                .track_scroll(&self.scroll).p_1().rounded(px(RADIUS))
                .when(contrast, |d| d.border_1().border_color(rgb(c.border)));
            let mut previous_group = None;
            for (index, choice) in choices.iter().enumerate() {
                let group = group(&choice.value);
                let heading = group.filter(|_| group != previous_group);
                previous_group = group;
                let key = gpui::ElementId::from((id, index + 2));
                let selected = self.highlighted == index;
                let row = div().id(key.clone()).role(Role::ListBoxOption).aria_selected(selected)
                    .px_3().py(px(7.)).text_size(px(14.)).line_height(px(20.))
                    .text_color(rgb(if selected { palette.selection_ink() } else { c.text }));
                let activate = activate.clone();
                rows = rows.child(panel_feedback(row.rounded(px(5.)), key, incarnation, enabled, selected, palette, window, cx)
                    .when_some(heading, |row, heading| row.child(div().text_size(px(12.)).text_color(rgb(c.muted)).child(heading.to_owned())))
                    .child(choice.label.clone())
                    .on_click(move |_, window, cx| activate(&Some(index), window, cx)));
            }
            popup = popup.content(menu.child(rows));
            select = select.on_confirm(move |window, cx| activate(&None, window, cx));
        }
        let navigate = Rc::new(cx.listener({
            let mounted = mounted.clone();
            move |panel, direction: &Direction, _, cx| {
                let Some(state) = mounted.current(panel) else { return; };
                if let Some(index) = next_index(state.highlighted, count, *direction) {
                    state.highlighted = index;
                    state.scroll.scroll_to_item(index);
                    cx.notify();
                }
            }
        }));
        div().on_action({
            let navigate = navigate.clone();
            move |_: &SelectDown, window, cx| navigate(&Direction::Down, window, cx)
        }).on_action(move |_: &SelectUp, window, cx| navigate(&Direction::Up, window, cx))
            // Select normally consumes Cancel and restores its trigger focus. This fallback
            // covers a menu just opened by Select while the tree still has its closed state.
            .on_action(cx.listener(move |panel, _: &Cancel, _, cx| {
                if let Some(state) = mounted.current(panel) { state.retire(); cx.notify(); }
            }))
            .child(select.child(popup)).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_in_both_directions_and_keeps_single_choice() {
        assert_eq!(next_index(0, 4, Direction::Up), Some(3));
        assert_eq!(next_index(3, 4, Direction::Down), Some(0));
        assert_eq!(next_index(1, 4, Direction::Up), Some(0));
        assert_eq!(next_index(1, 4, Direction::Down), Some(2));
        assert_eq!(next_index(0, 1, Direction::Up), Some(0));
        assert_eq!(next_index(0, 1, Direction::Down), Some(0));
    }

    #[test]
    fn handles_empty_and_out_of_range_indices() {
        assert_eq!(next_index(0, 0, Direction::Up), None);
        assert_eq!(next_index(0, 0, Direction::Down), None);
        assert_eq!(next_index(usize::MAX, 4, Direction::Up), Some(3));
        assert_eq!(next_index(usize::MAX, 4, Direction::Down), Some(0));
    }

    #[test]
    fn open_menu_checks_live_owner_and_rejects_an_earlier_opening() {
        type Panel = (bool, PanelPicker<u8>);
        fn owner(panel: &mut Panel) -> Option<&mut PanelPicker<u8>> {
            panel.0.then_some(&mut panel.1)
        }
        let mut panel = (true, PanelPicker::default());
        let generation = Rc::new(());
        let mounted = OpenMenu { owner: Rc::new(owner), enabled: true, kind: 1, generation: generation.clone() };
        panel.1.open(1, generation);
        mounted.current(&mut panel).unwrap().highlighted = 3;
        panel.0 = false;
        assert!(mounted.current(&mut panel).is_none());
        panel.1.retire();
        panel.0 = true;
        panel.1.open(1, Rc::new(()));
        assert!(mounted.current(&mut panel).is_none());
        assert_eq!(panel.1.highlighted, 0);
    }
}
