//! Shared wiring for controlled P4 panel dropdowns. The panels own the choices and commits.
use std::rc::Rc;

use gpui::{AnyElement, Context, FocusHandle, Role, UniformListScrollHandle, ScrollStrategy, Window, uniform_list, div, prelude::*, px, rgb};
use gpui_base::{Popup, Select, actions::{Cancel, SelectDown, SelectUp}};

use super::{PanelGlass, Projected, feedback, raised};
use crate::theme::NativePalette;

const RADIUS: f32 = 10.;
const MENU_RADIUS: f32 = 15.;

pub struct PickerChoice<V> {
    pub label: String,
    pub value: V,
}

pub struct PickerView<'a, K, V> {
    pub kind: K,
    pub id: &'static str,
    pub title: String,
    pub choices: Rc<[PickerChoice<V>]>,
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
    scroll: UniformListScrollHandle,
}

impl<K> Default for PanelPicker<K> {
    fn default() -> Self {
        Self { menu: None, generation: Rc::new(()), highlighted: 0, scroll: UniformListScrollHandle::default() }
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
        let trigger = div().id(trigger_id.clone()).px_3().py_2().min_w_0().max_w_full()
            .when(contrast, |d| d.border_1().border_color(rgb(c.border)))
            .text_size(px(18.)).line_height(px(24.)).font_weight(gpui::FontWeight::MEDIUM);
        let (trigger, gain) = feedback(trigger, trigger_id, Rc::as_ptr(&self.generation) as usize as u64,
            enabled, palette, window, cx);
        let ink = rgb(if enabled { c.text } else { c.muted }).blend(rgb(c.accent).opacity(gain));
        let trigger = raised(trigger, palette, c.surface, RADIUS, cx).text_color(ink)
            .when(enabled, |d| d.cursor_pointer())
            .when(focused || open, |d| d.underline().text_color(rgb(c.accent)))
            .flex().items_center().gap_2()
            .child(div().min_w_0().truncate().child(title.clone()))
            .child(if open { "▴" } else { "▾" })
            .on_click({
                let change_open = change_open.clone();
                move |_, window, cx| change_open(&!open, window, cx)
            });
        let mut popup = Popup::new(id, trigger).offset(px(5.));
        let mut select = Select::new(id).open(open).disabled(!enabled).focus_handle(focus)
            .accessibility_label(title)
            .on_open_change(move |open, window, cx| change_open(&open, window, cx));

        if open {
            // Mounted callbacks hold this generation until the popup's frame retires.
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
            let glass = cx.try_global::<PanelGlass>().filter(|_| !contrast)
                .and_then(|factory| (factory.picker)(window, cx, MENU_RADIUS));
            let option = glass.as_ref().map(|g| g.option.clone());
            let menu = div().id((gpui::ElementId::from(id), "menu")).role(Role::ListBox)
                .relative().p(px(6.)).rounded(px(MENU_RADIUS)).on_scroll(|_, _, cx| cx.stop_propagation())
                .when(glass.is_none(), |d| d.bg(rgb(c.panel)))
                .when(contrast, |d| d.border_1().border_color(rgb(c.border)))
                .children(glass.map(|g| g.plate));
            let confirm = activate.clone();
            let highlighted = self.highlighted;
            let grouped = choices.iter().take(2).any(|choice| group(&choice.value).is_some());
            let rows = uniform_list((id, 1usize), count, move |range, window, cx| {
                range.map(|index| {
                    let choice = &choices[index];
                    let heading = group(&choice.value).filter(|&name| index == 0 || group(&choices[index - 1].value) != Some(name));
                    let key = gpui::ElementId::from((id, index + 2));
                    let selected = highlighted == index;
                    let row = div().id(key.clone()).role(Role::ListBoxOption).aria_selected(selected).aria_label(choice.label.clone())
                        .relative().size_full().px_3().flex().flex_col().justify_center().rounded(px(RADIUS)).cursor_pointer()
                        .text_size(px(17.)).line_height(px(22.)).text_color(rgb(if selected { palette.selection_ink() } else { c.text }))
                        .when(selected, |d| d.underline());
                    let activate = activate.clone();
                    let (row, lift) = feedback(row, key, incarnation, enabled, palette, window, cx);
                    let row = Projected(row.children(option.as_ref().map(|glass| glass(RADIUS, lift))))
                        .when_some(heading, |row, heading| row.child(div().truncate().text_size(px(15.)).text_color(rgb(c.muted)).child(heading.to_owned())))
                        .child(div().truncate().child(choice.label.clone()))
                        .on_click(move |_, window, cx| activate(&Some(index), window, cx));
                    div().w_full().h(px(if grouped { 50. } else { 40. })).py(px(2.)).child(row)
                }).collect()
            }).with_sizing_behavior(gpui::ListSizingBehavior::Infer)
                .track_scroll(&self.scroll).max_h(px(240.)).rounded(px(RADIUS))
                .w((window.viewport_size().width - px(48.)).clamp(px(1.), px(if grouped { 420. } else { 256. })));
            popup = popup.content(menu.child(rows));
            select = select.on_confirm(move |window, cx| confirm(&None, window, cx));
        }
        let navigate = Rc::new(cx.listener({
            let mounted = mounted.clone();
            move |panel, direction: &Direction, _, cx| {
                let Some(state) = mounted.current(panel) else { return; };
                if let Some(index) = next_index(state.highlighted, count, *direction) {
                    state.highlighted = index;
                    state.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
                    cx.notify();
                }
            }
        }));
        div().min_w_0().max_w_full().on_action({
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

    #[cfg(target_os = "linux")]
    #[test]
    fn open_catalog_measures_only_visible_choices_and_can_reveal_the_last() {
        use gpui::{AnyWindowHandle, WindowOptions};
        use std::cell::Cell;
        thread_local! { static MEASURED: Cell<usize> = const { Cell::new(0) }; }
        struct Catalog {
            picker: PanelPicker<()>,
            focus: FocusHandle,
            choices: Rc<[PickerChoice<String>]>,
        }
        impl Render for Catalog {
            fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                let trigger = self.picker.render(PickerView {
                    kind: (), id: "large-catalog", title: "子模型".into(), choices: self.choices.clone(),
                    enabled: true, focus: &self.focus, palette: NativePalette::default(),
                    group: |s| { MEASURED.set(MEASURED.get() + 1); Some(s.as_str()) },
                }, |this| Some(&mut this.picker), |_| {}, |_, _, _| {}, window, cx);
                div().size_full().child(trigger)
            }
        }
        gpui_platform::headless().run(|cx| {
            gpui_base::init(cx);
            let win = cx.open_window(WindowOptions::default(), |_, cx| cx.new(|cx| {
                let mut picker = PanelPicker::default();
                picker.open((), Rc::new(()));
                Catalog { picker, focus: cx.focus_handle(), choices: (0..4096).map(|i|
                    PickerChoice { label: format!("model-{i}"), value: "provider".into() }).collect() }
            })).unwrap();
            AnyWindowHandle::from(win).update(cx, |view, window, cx| {
                let view = view.downcast::<Catalog>().ok().unwrap();
                let scroll = view.read(cx).picker.scroll.clone();
                let draw = |window: &mut Window, cx: &mut gpui::App| { window.refresh(); window.draw(cx).clear(cx); };
                draw(window, cx);
                draw(window, cx);
                MEASURED.set(0);
                scroll.scroll_to_item(4095, ScrollStrategy::Nearest);
                draw(window, cx);
                assert!(scroll.0.borrow().base_handle.offset().y < px(-4080. * 50.));
                assert!((3..100).contains(&MEASURED.get()), "group probes: {}", MEASURED.get());
            }).unwrap();
            cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
        });
    }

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
