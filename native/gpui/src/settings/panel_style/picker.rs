//! Shared wiring for controlled P4 panel dropdowns. The panels own the choices and commits.
use std::{cell::{Cell, OnceCell}, rc::Rc};

use gpui::{Anchor, AnyElement, Bounds, Context, Entity, EntityInputHandler, FocusHandle, Focusable, Pixels, Role, Subscription,
    UniformListScrollHandle, ScrollStrategy, Window, uniform_list, div, prelude::*, px, rgb};
use gpui_base::{Popup, Select, actions::{Cancel, SelectDown, SelectUp}, input::{InputAccessibility, InputEvent, InputState}};

use super::{PanelGlass, Projected, feedback, raised_with};
use crate::theme::NativePalette;

const RADIUS: f32 = 10.;
const MENU_RADIUS: f32 = 15.;
const OFFSET: Pixels = px(5.);
const SEARCH_HEIGHT: Pixels = px(38.);
const SEARCH_GAP: Pixels = px(4.);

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

struct Search {
    input: Entity<InputState>,
    _subscription: Subscription,
    matches: OnceCell<Option<Rc<[usize]>>>,
}

impl Search {
    // Keep original indices so duplicate labels and provider groups stay exact.
    fn indices<V>(&self, choices: &[PickerChoice<V>], group: fn(&V) -> Option<&str>, cx: &gpui::App) -> Option<Rc<[usize]>> {
        self.matches.get_or_init(|| {
            let query = self.input.read(cx).value().trim().to_lowercase();
            if query.is_empty() { return None; }
            let terms: Vec<_> = query.split_whitespace().collect();
            Some(choices.iter().enumerate().filter_map(|(i, choice)| {
                let label = choice.label.to_lowercase();
                let provider = group(&choice.value).unwrap_or_default().to_lowercase().replace(' ', "");
                terms.iter().all(|s| label.contains(s) || provider.contains(s)).then_some(i)
            }).collect())
        }).clone()
    }
}

/// One open menu per panel, with a distinct trigger focus handle supplied by the caller.
pub struct PanelPicker<K> {
    text_size: gpui::Pixels,
    menu: Option<K>,
    generation: Rc<()>,
    highlighted: usize,
    scroll: UniformListScrollHandle,
    search: Option<Search>,
}

impl<K> Default for PanelPicker<K> {
    fn default() -> Self {
        Self { text_size: px(18.), menu: None, generation: Rc::new(()), highlighted: 0, scroll: UniformListScrollHandle::default(), search: None }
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
    pub fn with_text_size(mut self, size: gpui::Pixels) -> Self {
        self.text_size = size;
        self
    }

    pub fn is_open(&self, kind: K) -> bool { self.menu == Some(kind) }

    fn dismiss(&mut self) {
        self.menu = None;
        self.search = None;
    }

    /// Retire callbacks even when closed (e.g. when a panel swaps scopes or choices).
    pub fn retire(&mut self) {
        self.dismiss();
        self.choices_changed();
    }

    /// Keep the active search editor, but release callbacks for its previous results.
    pub fn choices_changed(&mut self) {
        self.generation = Rc::new(());
        self.highlighted = 0;
        self.scroll = UniformListScrollHandle::default();
        if let Some(search) = &mut self.search { search.matches.take(); }
    }

    fn is_current(&self, generation: &Rc<()>) -> bool { Rc::ptr_eq(&self.generation, generation) }

    fn open(&mut self, kind: K, generation: Rc<()>) {
        self.menu = Some(kind);
        self.generation = generation;
        self.highlighted = 0;
        self.scroll = UniformListScrollHandle::default();
        self.search = None;
    }

    pub fn render<P: 'static, V: Clone + PartialEq + 'static>(
        &self,
        view: PickerView<'_, K, V>,
        current: impl Fn(&mut P) -> Option<&mut Self> + 'static,
        on_open: impl Fn(&mut P) + 'static,
        choose: impl Fn(&mut P, V, &mut Context<P>) + 'static,
        window: &mut Window,
        cx: &mut Context<P>,
    ) -> AnyElement {
        self.render_with_search(view, None, current, on_open, choose, window, cx)
    }

    pub fn render_with_search<P: 'static, V: Clone + PartialEq + 'static>(
        &self,
        view: PickerView<'_, K, V>,
        placeholder: Option<&'static str>,
        current: impl Fn(&mut P) -> Option<&mut Self> + 'static,
        on_open: impl Fn(&mut P) + 'static,
        choose: impl Fn(&mut P, V, &mut Context<P>) + 'static,
        window: &mut Window,
        cx: &mut Context<P>,
    ) -> AnyElement {
        self.render_with_selection(view, placeholder, None, current, on_open, choose, window, cx)
    }

    /// None follows the keyboard cursor. Some(None) is a controlled picker with no choice yet.
    pub fn render_with_selection<P: 'static, V: Clone + PartialEq + 'static>(
        &self,
        view: PickerView<'_, K, V>,
        placeholder: Option<&'static str>,
        selection: Option<Option<&V>>,
        current: impl Fn(&mut P) -> Option<&mut Self> + 'static,
        on_open: impl Fn(&mut P) + 'static,
        choose: impl Fn(&mut P, V, &mut Context<P>) + 'static,
        window: &mut Window,
        cx: &mut Context<P>,
    ) -> AnyElement {
        self.render_on(None, view, placeholder, selection, current, on_open, choose, window, cx)
    }

    pub fn render_on<P: 'static, V: Clone + PartialEq + 'static>(
        &self, layer: Option<&super::ButtonLayer>, view: PickerView<'_, K, V>,
        placeholder: Option<&'static str>, selection: Option<Option<&V>>,
        // Return the live picker only while this render's business owner is still eligible.
        current: impl Fn(&mut P) -> Option<&mut Self> + 'static,
        on_open: impl Fn(&mut P) + 'static,
        choose: impl Fn(&mut P, V, &mut Context<P>) + 'static,
        window: &mut Window,
        cx: &mut Context<P>,
    ) -> AnyElement {
        let text_size = self.text_size;
        let PickerView { kind, id, title, choices, enabled, focus, palette, group } = view;
        let c = palette.colors();
        let contrast = palette == NativePalette::Contrast;
        let open = enabled && self.is_open(kind);
        let focused = enabled && window.is_window_active()
            && window.last_input_was_keyboard() && focus.is_focused(window);
        let search = self.search.as_ref().filter(|_| open);
        let indices = search.and_then(|s| s.indices(&choices, group, cx));
        let count = indices.as_ref().map_or(choices.len(), |v| v.len());
        let source = move |i: usize| indices.as_ref().map_or(i, |rows| rows[i]);
        let generation = self.generation.clone();
        // Select opens on Up/Down before bubbling that same action to the wrapper.
        // Let that action navigate the just-opened menu, without admitting an older popup.
        let open_generation = if open { generation.clone() } else { Rc::new(()) };
        let incarnation = Rc::as_ptr(&open_generation) as usize as u64;
        let owner: Rc<Owner<P, K>> = Rc::new(current);
        let mounted = Rc::new(OpenMenu { owner: owner.clone(), enabled, kind, generation: open_generation.clone() });
        let trigger_focus = focus.clone();
        let change_open = Rc::new(cx.listener(move |panel, requested: &bool, window, cx| {
            if !enabled { return; }
            let Some(state) = owner(panel).filter(|state| state.is_current(&generation)) else { return; };
            if *requested {
                state.open(kind, open_generation.clone());
                if let Some(hint) = placeholder {
                    let input = cx.new(|cx| {
                        let mut input = InputState::new(window, cx).placeholder(hint);
                        input.set_accessibility(InputAccessibility::new(Some(Role::TextInput)).with_label(Some(hint.into())));
                        input
                    });
                    let owner = owner.clone();
                    let subscription = cx.subscribe(&input, move |panel, editor, event: &InputEvent, cx| {
                        if matches!(event, InputEvent::Change) && let Some(state) = owner(panel)
                            && state.search.as_ref().is_some_and(|s| s.input == editor) {
                            state.choices_changed();
                            cx.notify();
                        }
                    });
                    input.focus_handle(cx).focus(window, cx);
                    state.search = Some(Search { input, _subscription: subscription, matches: OnceCell::new() });
                }
                on_open(panel);
            } else if state.is_open(kind) {
                state.retire();
                if placeholder.is_some() { trigger_focus.focus(window, cx); }
            } else { return; }
            cx.notify();
        }));
        let trigger_id = gpui::ElementId::from((id, 0usize));
        let trigger = div().id(trigger_id.clone()).px_3().py_2().min_w_0().max_w_full()
            .when(contrast, |d| d.border_1().border_color(rgb(c.border)))
            .text_size(text_size).line_height(px(24.)).font_weight(gpui::FontWeight::MEDIUM);
        let (trigger, gain) = feedback(trigger, trigger_id, Rc::as_ptr(&self.generation) as usize as u64,
            enabled, palette, window, cx);
        let controlled = selection.is_some();
        let selection = selection.flatten();
        let ink = if selection.is_some() { rgb(palette.selection_ink()) }
            else { super::hover_ink(palette, if enabled { c.text } else { c.muted }, gain) };
        let trigger = if let Some(layer) = layer {
            trigger.relative().rounded(px(RADIUS)).child(layer(RADIUS, gain))
        } else {
            raised_with(trigger, palette, c.surface, RADIUS, cx.try_global::<PanelGlass>().map(|glass| glass.selection))
        };
        let trigger = trigger.text_color(ink)
            .when(enabled, |d| d.cursor_pointer())
            .when(focused || open, |d| d.underline().text_color(rgb(c.accent)))
            .flex().items_center().gap_2()
            .child(div().min_w_0().truncate().child(title.clone()))
            .child(if open { "▴" } else { "▾" })
            .on_click({
                let change_open = change_open.clone();
                move |_, window, cx| change_open(&!open, window, cx)
            });
        let bounds = window.use_keyed_state((gpui::ElementId::from(id), "trigger-bounds"), cx, |_, _| Cell::<Bounds<Pixels>>::default());
        let mut popup = Popup::new(id, Projected(trigger)).offset(OFFSET);
        let mut select = Select::new(id).open(open).disabled(!enabled).focus_handle(focus)
            .accessibility_label(title)
            .on_open_change({
                let change_open = change_open.clone();
                move |open, window, cx| change_open(&open, window, cx)
            });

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
        if open {
            // Mounted callbacks hold this generation until the popup's frame retires.
            let activate = Rc::new(cx.listener({
                let choices = choices.clone();
                let mounted = mounted.clone();
                let source = source.clone();
                let focus = focus.clone();
                move |panel, index: &Option<usize>, window, cx| {
                    let Some(state) = mounted.current(panel) else { return; };
                    let index = index.unwrap_or(state.highlighted);
                    if index < count {
                        choose(panel, choices[source(index)].value.clone(), cx);
                        if placeholder.is_some() { focus.focus(window, cx); }
                    }
                }
            }));
            let glass = cx.try_global::<PanelGlass>().filter(|_| !contrast)
                .and_then(|factory| (factory.picker)(window, cx, MENU_RADIUS));
            let option = glass.as_ref().map(|g| g.option.clone());
            let grouped = search.is_some() || choices.iter().take(2).any(|choice| group(&choice.value).is_some());
            let row_height = px(if grouped { 50. } else { 40. });
            let padding = px(if search.is_some() { 9. } else { 6. });
            let frame = (padding + px(if contrast { 1. } else { 0. })) * 2.;
            let chrome = frame + if search.is_some() { SEARCH_HEIGHT + SEARCH_GAP } else { px(0.) };
            let viewport = window.fully_visible_bounds();
            let edge = px(16.) + window.client_inset().unwrap_or_default();
            let width = (viewport.size.width - edge * 2.).clamp(px(1.), px(if grouped { 560. } else { 268. }));
            let trigger = bounds.read(cx).get();
            let above = trigger.top() - viewport.top() - edge - OFFSET;
            let below = viewport.bottom() - trigger.bottom() - edge - OFFSET;
            // Pick a side using the full catalog so typing only shrinks the menu on that side.
            let desired = (row_height * choices.len().clamp(1, 12)).min(viewport.size.height * 0.55);
            let flip = below < chrome + desired && above > below;
            let room = ((if flip { above } else { below }) - chrome).max(px(1.));
            let capacity = ((room.min(desired) / row_height).floor() as usize).max(1);
            let height = (row_height * count.clamp(1, capacity)).min(room);
            if flip { popup = popup.anchor(Anchor::BottomLeft); }
            let outside = mounted.clone();
            let button = bounds.clone();
            // A max-height on an inferred list still contributes every row to Popup's intrinsic size.
            let mut menu = div().id((gpui::ElementId::from(id), "menu")).role(Role::ListBox)
                .relative().flex().flex_col().flex_none().w(width).h(chrome + height).p(padding).gap(SEARCH_GAP)
                .rounded(px(MENU_RADIUS)).on_scroll(|_, _, cx| cx.stop_propagation())
                .when(glass.is_none(), |d| d.bg(rgb(c.panel)))
                .when(contrast, |d| d.border_1().border_color(rgb(c.border)))
                .children(glass.map(|g| g.plate))
                .on_mouse_down_out(cx.listener(move |panel, event: &gpui::MouseDownEvent, _, cx| {
                    // The trigger owns its click, including a redraw between press and release.
                    if button.read(cx).get().contains(&event.position) { return; }
                    if let Some(state) = outside.current(panel) {
                        // An adjacent trigger may receive the same click before another frame.
                        // Closing the menu retires its options; the next open gets a fresh generation.
                        state.dismiss();
                        cx.notify();
                    }
                }));
            let confirm = activate.clone();
            let highlighted = self.highlighted;
            let selection = selection.cloned();
            if let Some(search) = search {
                let input = search.input.clone();
                let navigate = navigate.clone();
                let activate = activate.clone();
                let dismiss = change_open.clone();
                let field = super::input_with(&input, palette, None).text_size(text_size).h(SEARCH_HEIGHT).line_height(px(24.))
                    .children(option.as_ref().map(|glass| glass(RADIUS, 0.)));
                menu = menu.child(field)
                    .capture_key_down(move |event, window, cx| {
                        let key = &event.keystroke;
                        if key.modifiers.modified() || key.modifiers.shift || event.prefer_character_input
                            || !matches!(key.key.as_str(), "up" | "down" | "enter" | "escape") { return; }
                        cx.stop_propagation();
                        if input.update(cx, |s, cx| s.marked_text_range(window, cx).is_some()) { return; }
                        window.prevent_default();
                        match key.key.as_str() {
                            "up" => navigate(&Direction::Up, window, cx),
                            "down" => navigate(&Direction::Down, window, cx),
                            "enter" => activate(&None, window, cx),
                            _ => dismiss(&false, window, cx),
                        }
                    });
            }
            if count == 0 {
                menu = menu.child(div().w_full().h(height).px_3().flex().items_center().text_color(rgb(c.muted))
                    .child(if choices.is_empty() { "暂无可选项" } else { "没有匹配项" }));
            }
            let rows = uniform_list((id, 1usize), count, move |range, window, cx| {
                range.map(|index| {
                    let choice = &choices[source(index)];
                    let heading = group(&choice.value).filter(|&name| placeholder.is_some() || index == 0
                        || group(&choices[source(index - 1)].value) != Some(name));
                    let key = gpui::ElementId::from((id, source(index) + 2));
                    let chosen = selection.as_ref() == Some(&choice.value);
                    let selected = if controlled { chosen } else { highlighted == index };
                    let row = div().id(key.clone()).role(Role::ListBoxOption).aria_selected(selected).aria_label(choice.label.clone())
                        .when_some(heading.filter(|_| placeholder.is_some()), |d, name| d.aria_description(name.to_owned()))
                        .relative().size_full().px_3().flex().flex_col().justify_center().rounded(px(RADIUS)).cursor_pointer()
                        .text_size(text_size - px(1.)).line_height(px(22.))
                        .when(highlighted == index, |d| d.underline());
                    let activate = activate.clone();
                    let (row, lift) = feedback(row, key, incarnation, enabled, palette, window, cx);
                    let row = Projected(row.children(option.as_ref().map(|glass| glass(RADIUS, lift))))
                        .text_color(super::hover_ink(palette, if selected { c.accent } else { c.text }, lift))
                        .when_some(heading, |row, heading| row.child(div().truncate().text_size(text_size - px(3.))
                            .when(!chosen, |d| d.text_color(rgb(c.muted))).child(heading.to_owned())))
                        .child(div().truncate().child(if chosen { format!("✓ {}", choice.label) } else { choice.label.clone() }))
                        .on_click(move |_, window, cx| activate(&Some(index), window, cx));
                    div().w_full().h(row_height).py(px(2.)).child(row)
                }).collect()
            }).track_scroll(&self.scroll).w_full().h(height).flex_none().rounded(px(RADIUS));
            popup = popup.content(menu.when(count > 0, |menu| {
                let wheel = crate::scroll::SmoothScrollHandle::retained((id, 1usize),
                    Some(&self.scroll.0.borrow().base_handle), false, window, cx);
                menu.child(rows).child(wheel.wheel_listener(false, |_| None))
            }));
            select = select.on_confirm(move |window, cx| confirm(&None, window, cx));
        }
        div().min_w_0().max_w_full().on_action({
            let navigate = navigate.clone();
            move |_: &SelectDown, window, cx| navigate(&Direction::Down, window, cx)
        }).on_action(move |_: &SelectUp, window, cx| navigate(&Direction::Up, window, cx))
            // Select normally consumes Cancel and restores its trigger focus. This fallback
            // covers a menu just opened by Select while the tree still has its closed state.
            .on_action(cx.listener(move |panel, _: &Cancel, _, cx| {
                if let Some(state) = mounted.current(panel) { state.retire(); cx.notify(); }
            }))
            .child(select.child(popup))
            .on_children_prepainted(move |children, window, cx| {
                if bounds.read(cx).replace(children[0]) != children[0] && open { window.request_animation_frame(); }
            }).into_any_element()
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

    #[cfg(target_os = "linux")]
    #[test]
    fn searchable_picker_keeps_input_across_catalog_updates_and_commits_the_filtered_identity() {
        use gpui::{AnyWindowHandle, App, KeyDownEvent, Keystroke, PlatformInput, WindowOptions};
        struct Catalog {
            picker: PanelPicker<()>,
            focus: FocusHandle,
            rows: Rc<[PickerChoice<usize>]>,
            chosen: Option<usize>,
        }
        impl Render for Catalog {
            fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                self.picker.render_with_search(PickerView {
                    kind: (), id: "model-search", title: "主模型".into(), choices: self.rows.clone(),
                    enabled: true, focus: &self.focus, palette: NativePalette::default(),
                    group: |value| Some(if *value == 999 { "LM Studio" } else { "Provider" }),
                }, Some("搜索模型"), |p| Some(&mut p.picker), |_| {}, |p, value, cx| {
                    p.chosen = Some(value);
                    p.picker.retire();
                    cx.notify();
                }, window, cx)
            }
        }
        gpui_platform::headless().run(|cx| {
            gpui_base::init(cx);
            let view = cx.new(|cx| Catalog { picker: Default::default(), focus: cx.focus_handle(), chosen: None,
                rows: (0..500).map(|i| PickerChoice { label: format!("model-{i}"), value: i }).collect() });
            let win = cx.open_window(WindowOptions::default(), |window, cx|
                cx.new(|cx| gpui_base::Root::new(view.clone(), window, cx))).unwrap();
            let win = AnyWindowHandle::from(win);
            let key = |name, cx: &mut App| win.update(cx, |_, window, cx| {
                window.refresh(); window.draw(cx).clear(cx);
                let keystroke = Keystroke::parse_with_os(name, cx.platform_info().os).unwrap();
                window.dispatch_event(PlatformInput::KeyDown(KeyDownEvent { keystroke, is_held: false,
                    prefer_character_input: false }), cx);
            }).unwrap();
            win.update(cx, |_, window, cx| view.read(cx).focus.clone().focus(window, cx)).unwrap();
            key("enter", cx);
            let input = view.read(cx).picker.search.as_ref().unwrap().input.clone();
            win.update(cx, |_, window, cx| {
                window.refresh(); window.draw(cx).clear(cx);
                assert!(input.focus_handle(cx).is_focused(window));
                input.update(cx, |s, cx| s.replace_text_in_range(None, "model-49 PROVIDER", window, cx));
            }).unwrap();
            key("down", cx);
            assert_eq!(view.read(cx).picker.highlighted, 1);
            view.update(cx, |p, cx| {
                p.rows = std::iter::once(PickerChoice { label: "model-49".into(), value: 999 })
                    .chain((0..500).map(|i| PickerChoice { label: format!("model-{i}"), value: i })).collect();
                p.picker.choices_changed();
                cx.notify();
            });
            assert_eq!(view.read(cx).picker.search.as_ref().unwrap().input, input);
            key("down", cx);
            key("enter", cx);
            assert_eq!(view.read(cx).chosen, Some(490));
            assert!(!view.read(cx).picker.is_open(()));
            key("enter", cx);
            assert!(view.read(cx).picker.search.as_ref().unwrap().input.read(cx).value().is_empty());
            key("escape", cx);
            assert!(!view.read(cx).picker.is_open(()));
            cx.to_async().spawn(async |cx| cx.update(|cx| cx.quit())).detach();
        });
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn popup_fits_visible_rows_and_a_second_click_closes_across_frames() {
        use gpui::{AnyWindowHandle, App, MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput,
            WindowBounds, WindowOptions, canvas, point, size};

        #[derive(Default)]
        struct Plate(Cell<Bounds<Pixels>>);
        impl gpui::Global for Plate {}
        struct Catalog { picker: PanelPicker<u8>, focus: [FocusHandle; 2], opened: usize }
        impl Render for Catalog {
            fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                let mut body = div().relative().size_full();
                for (i, id) in ["catalog", "service"].into_iter().enumerate() {
                    let trigger = self.picker.render_with_search(PickerView {
                        id, kind: i as u8, title: id.into(), enabled: true, focus: &self.focus[i], palette: Default::default(),
                        choices: (0..40).map(|n| PickerChoice { label: format!("model-{n}"), value: n }).collect(),
                        group: |_| None,
                    }, (i == 0).then_some("搜索模型"), |p| Some(&mut p.picker), |p| p.opened += 1,
                        |_, _, _| panic!("unexpected selection"), window, cx);
                    body = body.child(div().absolute().top(px(640.)).left(px(16. + i as f32 * 210.)).w(px(190.)).child(trigger));
                }
                body
            }
        }
        gpui_platform::headless().run(|cx| {
            gpui_base::init(cx);
            cx.set_global(Plate::default());
            let empty = |_, _| div().absolute().into_any_element();
            cx.set_global(PanelGlass {
                regular: empty, selection: empty, menu_item: empty, menu: |_, _, _| None,
                picker: |_, _, _| Some(super::super::PickerGlass {
                    plate: canvas(|b, _, cx| cx.global::<Plate>().0.set(b), |_, _, _, _| ())
                        .absolute().inset_0().size_full().into_any_element(),
                    option: Rc::new(|_, _| div().absolute().into_any_element()),
                }),
            });
            let view = cx.new(|cx| Catalog { picker: Default::default(), focus: [cx.focus_handle(), cx.focus_handle()], opened: 0 });
            let win = cx.open_window(WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(Default::default(), size(px(480.), px(800.))))),
                ..Default::default()
            }, |window, cx| cx.new(|cx| gpui_base::Root::new(view.clone(), window, cx))).unwrap();
            let win = AnyWindowHandle::from(win);
            let draw = |cx: &mut App| win.update(cx, |_, window, cx| {
                cx.global::<Plate>().0.take();
                window.refresh();
                window.draw(cx).clear(cx);
                cx.global::<Plate>().0.get()
            }).unwrap();
            let click = |x, split, cx: &mut App| {
                let position = point(px(x), px(655.));
                win.update(cx, |_, window, cx| window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent {
                    button: MouseButton::Left, position, click_count: 1, ..Default::default() }), cx)).unwrap();
                if split { draw(cx); }
                win.update(cx, |_, window, cx| window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent {
                    button: MouseButton::Left, position, click_count: 1, ..Default::default() }), cx)).unwrap();
                draw(cx)
            };
            draw(cx);
            let plate = click(46., false, cx);
            let rows = view.read(cx).picker.scroll.0.borrow().base_handle.bounds();
            assert!(rows.size.height > px(240.) && plate.bottom() < px(640.), "{plate:?} {rows:?}");
            assert!((plate.bottom() - rows.bottom() - px(9.)).abs() < px(1.));
            let input = view.read(cx).picker.search.as_ref().unwrap().input.clone();
            win.update(cx, |_, window, cx| input.update(cx, |s, cx| s.replace_text_in_range(None, "model-39", window, cx))).unwrap();
            let short = draw(cx);
            assert_eq!(short.bottom(), plate.bottom());
            assert_eq!(short.size.height, plate.size.height - rows.size.height + px(50.));
            win.update(cx, |_, window, cx| input.update(cx, |s, cx| s.replace_text_in_range(None, "x", window, cx))).unwrap();
            assert_eq!(draw(cx), short); // No matches: keep one line for the empty result.
            assert!(click(46., true, cx).is_empty());
            assert_eq!(view.read(cx).opened, 1);
            click(46., false, cx);
            let plain = click(250., false, cx);
            assert!(view.read(cx).picker.is_open(1));
            let rows = view.read(cx).picker.scroll.0.borrow().base_handle.bounds();
            assert!(rows.size.height > px(240.) && plain.size.height == rows.size.height + px(12.));
            assert!(click(250., true, cx).is_empty());
            assert_eq!(view.read(cx).opened, 3);
            click(46., false, cx);
            assert!(click(450., false, cx).is_empty());
            cx.to_async().spawn(async |cx| cx.update(|cx| cx.quit())).detach();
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
