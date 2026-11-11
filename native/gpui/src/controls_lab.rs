//! Local-only control specimens. No backend, file picker, network or session access.
use std::{cell::Cell, rc::Rc, sync::Arc};

use gpui::{accesskit, div, img, prelude::*, px, rgb, AccessibleAction, App, Bounds, Context,
    Element, ElementId, Entity, EntityInputHandler, FocusHandle, Focusable, GlobalElementId,
    Image, ImageFormat, InspectorElementId, KeyBinding, LayoutId, Pixels, Role, ScrollHandle,
    Subscription, Window};
use gpui_base::{actions::{Cancel, SelectDown, SelectUp}, h_resizable, resizable_panel,
    input::{Input, InputBase, InputEvent, InputState}, Dialog, DialogBackdrop, DialogPopup,
    Popup, ResizableState, Select, Scrollbar, ScrollbarMode};

use crate::theme::{self, NativePalette, CARD_RADIUS};

#[derive(Clone, Copy)]
struct OptionSpec { group: &'static str, value: &'static str, label: &'static str, disabled: bool }

// Deliberately duplicated labels have distinct values; enough rows to overflow the menu.
const OPTIONS: &[OptionSpec] = &[
    OptionSpec { group: "合成组 A", value: "fixture/a/one", label: "样本一", disabled: false },
    OptionSpec { group: "合成组 A", value: "fixture/a/two", label: "样本二", disabled: false },
    OptionSpec { group: "合成组 A", value: "fixture/a/disabled", label: "停用样本", disabled: true },
    OptionSpec { group: "合成组 B", value: "fixture/b/one", label: "样本一", disabled: false },
    OptionSpec { group: "合成组 B", value: "fixture/b/two", label: "样本四", disabled: false },
    OptionSpec { group: "合成组 B", value: "fixture/b/three", label: "样本五", disabled: false },
    OptionSpec { group: "合成组 B", value: "fixture/b/four", label: "样本六", disabled: false },
    OptionSpec { group: "合成组 B", value: "fixture/b/five", label: "样本七", disabled: false },
    OptionSpec { group: "合成组 C", value: "fixture/c/one", label: "Alpha", disabled: false },
    OptionSpec { group: "合成组 C", value: "fixture/c/two", label: "Beta", disabled: false },
    OptionSpec { group: "合成组 C", value: "fixture/c/disabled", label: "停用尾项", disabled: true },
    OptionSpec { group: "合成组 C", value: "fixture/c/three", label: "Gamma", disabled: false },
];

fn next_enabled(current: usize, down: bool) -> usize {
    let count = OPTIONS.len();
    for step in 1..=count {
        let index = if down { (current + step) % count } else { (current + count - step) % count };
        if !OPTIONS[index].disabled { return index; }
    }
    current
}

fn prefix_match(query: &str) -> Option<usize> {
    let query = query.trim().to_lowercase();
    if query.is_empty() { return None; }
    OPTIONS.iter().position(|item| !item.disabled && item.label.to_lowercase().starts_with(&query))
}

// GPUI currently exposes selected/active descendant directly, but its disabled
// node flag needs this transparent element wrapper (the library uses the same pattern).
struct DisabledNode<E> { inner: E, disabled: bool }
impl<E: Element> IntoElement for DisabledNode<E> {
    type Element = Self;
    fn into_element(self) -> Self { self }
}
impl<E: Element> Element for DisabledNode<E> {
    type RequestLayoutState = E::RequestLayoutState;
    type PrepaintState = E::PrepaintState;
    fn id(&self) -> Option<ElementId> { self.inner.id() }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> { self.inner.source_location() }
    fn request_layout(&mut self, id: Option<&GlobalElementId>, inspector: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, Self::RequestLayoutState) {
        self.inner.request_layout(id, inspector, window, cx)
    }
    fn prepaint(&mut self, id: Option<&GlobalElementId>, inspector: Option<&InspectorElementId>, bounds: Bounds<Pixels>, layout: &mut Self::RequestLayoutState, window: &mut Window, cx: &mut App) -> Self::PrepaintState {
        self.inner.prepaint(id, inspector, bounds, layout, window, cx)
    }
    fn paint(&mut self, id: Option<&GlobalElementId>, inspector: Option<&InspectorElementId>, bounds: Bounds<Pixels>, layout: &mut Self::RequestLayoutState, prepaint: &mut Self::PrepaintState, window: &mut Window, cx: &mut App) {
        self.inner.paint(id, inspector, bounds, layout, prepaint, window, cx)
    }
    fn a11y_role(&self) -> Option<Role> { self.inner.a11y_role() }
    fn write_a11y_info(&self, node: &mut accesskit::Node) {
        self.inner.write_a11y_info(node);
        if self.disabled { node.set_disabled(); }
    }
    fn a11y_synthetic_children(&mut self, prepaint: &mut Self::PrepaintState, builder: &mut gpui::A11ySubtreeBuilder) {
        self.inner.a11y_synthetic_children(prepaint, builder);
    }
}

/// One retained child entity owns its own real native input and in-memory draft.
struct PanelDraft { input: Entity<InputState>, palette: NativePalette }
impl PanelDraft {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self { input: cx.new(|cx| InputState::new(window, cx).placeholder("分栏本地草稿…")), palette: NativePalette::default() }
    }
}
impl Render for PanelDraft {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.palette.colors();
        let focused = self.input.focus_handle(cx).is_focused(window);
        div().flex().flex_col().gap_2()
            .child(div().text_size(px(11.)).text_color(rgb(c.muted)).child("常驻子面板草稿 · 拖动或切换后保留"))
            .child(InputBase::new("controls-panel-draft").w_full().p_2().rounded(px(8.))
                .border_1().border_color(rgb(c.border)).bg(rgb(c.surface)).text_color(rgb(c.text))
                .focused(focused).styles(|styles| styles.focused(|style| style.border_color(rgb(c.accent))))
                .accessibility_label("分栏本地草稿").child(Input::new(&self.input)))
    }
}

pub struct ControlsLab {
    palette: NativePalette,
    active: bool,
    selected: usize,
    highlighted: usize,
    menu_open: bool,
    dialog_open: bool,
    focus_generation: u64,
    select_focus: FocusHandle,
    dialog_trigger_focus: FocusHandle,
    dialog_focus: FocusHandle,
    search: Entity<InputState>,
    _search_subscription: Subscription,
    menu_scroll: ScrollHandle,
    viewport_scroll: ScrollHandle,
    panels: Entity<ResizableState>,
    draft: Entity<PanelDraft>,
    image: Arc<Image>,
}

impl ControlsLab {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        // Input's own bindings are more specific than Select's. Route arrows
        // through the select while the native single-line editor has focus.
        cx.bind_keys([
            KeyBinding::new("up", SelectUp, Some("Input && ControlsSearch")),
            KeyBinding::new("down", SelectDown, Some("Input && ControlsSearch")),
            KeyBinding::new("escape", Cancel, Some("Input && ControlsSearch")),
        ]);
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("输入名称定位选项…"));
        let subscription = cx.subscribe_in(&search, window, |this, input, event, window, cx| {
            if !this.active || !this.menu_open { return; }
            match event {
                InputEvent::Change => {
                    if input.update(cx, |state, cx| state.marked_text_range(window, cx).is_some()) { return; }
                    if let Some(index) = prefix_match(input.read(cx).value().as_ref()) {
                        this.highlighted = index;
                        this.scroll_highlight();
                    }
                    cx.notify();
                }
                InputEvent::PressEnter { secondary: false, shift: false } => {
                    // Native marked range is authoritative during candidate composition.
                    let composing = input.update(cx, |state, cx| state.marked_text_range(window, cx).is_some());
                    if !composing && this.query_allows_selection(cx) { this.commit(this.highlighted, window, cx); }
                }
                _ => {}
            }
        });
        Self {
            palette: NativePalette::default(), active: true, selected: 0, highlighted: 0,
            menu_open: false, dialog_open: false, focus_generation: 0,
            select_focus: cx.focus_handle(), dialog_trigger_focus: cx.focus_handle(), dialog_focus: cx.focus_handle(),
            search, _search_subscription: subscription, menu_scroll: ScrollHandle::default(), viewport_scroll: ScrollHandle::default(),
            panels: cx.new(|_| ResizableState::default()), draft: cx.new(|cx| PanelDraft::new(window, cx)),
            image: Arc::new(Image::from_bytes(ImageFormat::Png,
                include_bytes!("../fixtures/controls-synthetic.png").to_vec())),
        }
    }

    pub fn set_palette(&mut self, palette: NativePalette, cx: &mut Context<Self>) {
        if self.palette != palette {
            self.palette = palette;
            self.draft.update(cx, |draft, cx| { draft.palette = palette; cx.notify(); });
            cx.notify();
        }
    }

    pub fn set_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.active != active {
            self.active = active;
            self.focus_generation = self.focus_generation.wrapping_add(1);
            if !active { self.menu_open = false; self.dialog_open = false; }
            cx.notify();
        }
    }

    // Each scroll child is one option; group names are inside the relevant row.
    fn scroll_highlight(&self) { self.menu_scroll.scroll_to_item(self.highlighted); }

    fn is_composing(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.search.update(cx, |input, cx| input.marked_text_range(window, cx).is_some())
    }

    fn query_allows_selection(&self, cx: &App) -> bool {
        let query = self.search.read(cx).value();
        query.trim().is_empty() || prefix_match(query.as_ref()).is_some()
    }

    fn focus_after_close(&self, dialog: bool, window: &mut Window, cx: &mut Context<Self>) {
        let generation = self.focus_generation;
        let owner = cx.entity().downgrade();
        window.defer(cx, move |window, cx| {
            if let Some(owner) = owner.upgrade() {
                let this = owner.read(cx);
                if this.active && this.focus_generation == generation && !this.menu_open && !this.dialog_open {
                    let focus = if dialog { this.dialog_trigger_focus.clone() } else { this.select_focus.clone() };
                    focus.focus(window, cx);
                }
            }
        });
    }

    fn open_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.active || self.dialog_open { return; }
        self.search.update(cx, |input, cx| input.set_value("", window, cx));
        self.menu_open = true;
        self.highlighted = self.selected;
        self.scroll_highlight();
        self.focus_generation = self.focus_generation.wrapping_add(1);
        let generation = self.focus_generation;
        let owner = cx.entity().downgrade();
        window.defer(cx, move |window, cx| {
            if let Some(owner) = owner.upgrade() {
                let this = owner.read(cx);
                if this.active && this.menu_open && !this.dialog_open && this.focus_generation == generation {
                    this.search.focus_handle(cx).focus(window, cx);
                }
            }
        });
        cx.notify();
    }

    fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.active || !self.menu_open { return; }
        self.menu_open = false;
        self.focus_generation = self.focus_generation.wrapping_add(1);
        self.focus_after_close(false, window, cx);
        cx.notify();
    }

    fn commit(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if !self.active || !self.menu_open || OPTIONS[index].disabled || self.is_composing(window, cx) { return; }
        self.selected = index;
        self.highlighted = index;
        self.close_menu(window, cx);
    }

    fn close_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.active || !self.dialog_open { return; }
        self.dialog_open = false;
        self.focus_generation = self.focus_generation.wrapping_add(1);
        self.focus_after_close(true, window, cx);
        cx.notify();
    }
}

impl Render for ControlsLab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.palette.colors();
        let palette = self.palette;
        let selected = OPTIONS[self.selected];
        let entity = cx.entity();
        let trigger_bounds = Rc::new(Cell::new(Bounds::default()));
        let bounds_capture = trigger_bounds.clone();
        let mut popup = Popup::new("controls-select-popup",
            div().id("controls-select-trigger").w_full().px_3().py_2().rounded(px(8.))
                .border_1().border_color(rgb(c.border)).bg(rgb(c.surface))
                .text_color(rgb(c.text)).cursor_pointer()
                .child(format!("{}  ·  {}  ▾", selected.label, selected.value))
                .on_click(cx.listener(|this, _, window, cx| {
                    if this.menu_open { this.close_menu(window, cx); } else { this.open_menu(window, cx); }
                })))
            .on_position(move |_, bounds| bounds_capture.set(bounds));
        if self.menu_open && self.active {
            let focused = self.search.focus_handle(cx).is_focused(window);
            let mut rows = div().id("controls-select-list").role(Role::ListBox)
                .aria_label("合成选项")
                .max_h(px(150.)).overflow_y_scroll().track_scroll(&self.menu_scroll);
            for (index, option) in OPTIONS.iter().enumerate() {
                let highlighted = self.highlighted == index;
                let show_group = index == 0 || OPTIONS[index - 1].group != option.group;
                let mut row = div().id(("controls-option", index)).role(Role::ListBoxOption)
                    .aria_label(format!("{}，{}，{}", option.group, option.label, option.value))
                    .aria_selected(self.selected == index)
                    .when(highlighted, |row| row.aria_active_descendant())
                    .px_2().py_1().rounded(px(6.)).text_size(px(12.))
                    .text_color(rgb(if option.disabled { c.muted } else { c.text }))
                    .when(highlighted, |row| row.bg(rgb(c.raised)))
                    .when(show_group, |row| row.child(div().text_size(px(11.)).text_color(rgb(c.muted)).child(option.group)))
                    .child(format!("{}  ·  {}{}", option.label, option.value,
                        if option.disabled { "  ·  停用" } else { "" }));
                if !option.disabled {
                    let action_entity = entity.clone();
                    row = row.cursor_pointer().hover(move |style| style.bg(rgb(c.raised)))
                        .on_click(cx.listener(move |this, _, window, cx| this.commit(index, window, cx)))
                        .on_a11y_action(AccessibleAction::Click, move |_, window, cx| {
                            action_entity.update(cx, |this, cx| this.commit(index, window, cx));
                        });
                }
                rows = rows.child(DisabledNode { inner: row.into_element(), disabled: option.disabled });
            }
            let menu = div().id("controls-select-menu").key_context("ControlsSearch")
                .w(px(300.)).rounded(px(8.)).border_1().border_color(rgb(c.border)).bg(rgb(c.panel)).p_1()
                .on_mouse_down_out(cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                    if !trigger_bounds.get().contains(&event.position) { this.close_menu(window, cx); }
                }))
                .on_action(cx.listener(|this, _: &SelectDown, window, cx| {
                    if this.is_composing(window, cx) { return; }
                    if this.active && this.menu_open { this.highlighted = next_enabled(this.highlighted, true); this.scroll_highlight(); cx.notify(); }
                }))
                .on_action(cx.listener(|this, _: &SelectUp, window, cx| {
                    if this.is_composing(window, cx) { return; }
                    if this.active && this.menu_open { this.highlighted = next_enabled(this.highlighted, false); this.scroll_highlight(); cx.notify(); }
                }))
                .on_action(cx.listener(|this, _: &Cancel, window, cx| {
                    if !this.is_composing(window, cx) { this.close_menu(window, cx); }
                }))
                .child(InputBase::new("controls-select-search").w_full().p_2().rounded(px(6.))
                    .border_1().border_color(rgb(c.border)).bg(rgb(c.surface)).text_color(rgb(c.text))
                    .focused(focused).styles(|styles| styles.focused(|style| style.border_color(rgb(c.accent))))
                    .accessibility_label("输入选项名称定位").child(Input::new(&self.search)))
                .child(rows);
            popup = popup.content(menu);
        }
        let select_entity = entity.clone();
        let confirm_entity = entity.clone();
        let search_focus = self.search.focus_handle(cx);
        let select = Select::new("controls-select").open(self.menu_open).disabled(!self.active)
            .focus_handle(&self.select_focus).content_focus_handle(&search_focus)
            .accessibility_label("合成原型选择器")
            .accessibility_value(format!("{} {}", selected.label, selected.value))
            .on_open_change(move |open, window, cx| select_entity.update(cx, |this, cx| {
                if open { this.open_menu(window, cx); } else { this.close_menu(window, cx); }
            }))
            .on_confirm(move |window, cx| confirm_entity.update(cx, |this, cx| {
                let composing = this.search.update(cx, |input, cx| input.marked_text_range(window, cx).is_some());
                if !composing && this.query_allows_selection(cx) { this.commit(this.highlighted, window, cx); }
            }))
            .child(popup);

        let dialog_entity = entity.clone();
        let dialog_generation = self.focus_generation;
        let dialog = Dialog::new(cx).open(self.dialog_open && self.active)
            .focus_handle(self.dialog_focus.clone())
            .on_open_change(move |open, _, window, cx| dialog_entity.update(cx, |this, cx| {
                if !open && this.focus_generation == dialog_generation { this.close_dialog(window, cx); }
            }))
            .backdrop(DialogBackdrop::new().size_full().bg(gpui::black().opacity(0.65)))
            .popup(DialogPopup::new().w(px(340.)).p_5().rounded(px(CARD_RADIUS))
                .border_1().border_color(rgb(c.border)).bg(rgb(c.panel))
                .text_color(rgb(c.text)).flex().flex_col().gap_3()
                .child(div().text_size(px(15.)).child("合成原型 · 对话框"))
                .child(div().text_size(px(12.)).text_color(rgb(c.muted))
                    .child("仅本地演示，Escape、遮罩或关闭按钮退出。"))
                .child(theme::button("controls-dialog-close", "关闭", palette)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if this.focus_generation == dialog_generation { this.close_dialog(window, cx); }
                    }))));

        let left = div().size_full().p_3().flex().flex_col().gap_3()
            .child(div().text_size(px(12.)).text_color(rgb(c.text)).child("合成原型 · 精确值选择"))
            .child(select)
            .child(Select::new("controls-disabled-select").disabled(true)
                .accessibility_label("合成原型停用选择器")
                .child(div().px_3().py_2().rounded(px(8.)).border_1()
                    .border_color(rgb(c.border)).text_color(rgb(c.muted)).child("停用选择器")))
            .child(theme::button("controls-dialog-open", "打开合成对话框", palette)
                .track_focus(&self.dialog_trigger_focus)
                .on_click(cx.listener(|this, _, window, cx| {
                    if !this.active || this.dialog_open { return; }
                    this.menu_open = false;
                    this.dialog_open = true;
                    this.focus_generation = this.focus_generation.wrapping_add(1);
                    let generation = this.focus_generation;
                    let owner = cx.entity().downgrade();
                    window.defer(cx, move |window, cx| {
                        if let Some(owner) = owner.upgrade() {
                            let this = owner.read(cx);
                            if this.focus_generation == generation && this.active && this.dialog_open {
                                let focus = this.dialog_focus.clone();
                                focus.focus(window, cx);
                            }
                        }
                    });
                    cx.notify();
                })));
        let right = div().size_full().p_3().flex().flex_col().gap_3()
            .child(div().text_size(px(12.)).text_color(rgb(c.text)).child("合成原型 · 本地图片"))
            .child(div().w(px(160.)).h(px(120.)).rounded(px(8.)).overflow_hidden()
                .border_1().border_color(rgb(c.border)).bg(rgb(c.surface))
                .child(img(self.image.clone()).w(px(160.)).h(px(120.))))
            .child(div().text_size(px(11.)).text_color(rgb(c.muted)).child("固定 16×12 PNG · 无网络或用户文件"))
            .child(self.draft.clone());
        let viewport = div().id("controls-viewport").size_full().min_h_0().overflow_y_scroll()
            .track_scroll(&self.viewport_scroll).flex().flex_col().gap_2()
            .child(div().text_size(px(11.)).text_color(rgb(c.muted))
                .child("合成控件原型 · 拖动中间分隔线 · 状态仅在内存中"))
            .child(div().w_full().h(px(300.)).rounded(px(CARD_RADIUS)).border_1()
                .border_color(rgb(c.border)).bg(rgb(c.panel)).overflow_hidden()
                .flex_shrink_0().child(h_resizable("controls-panels").with_state(&self.panels)
                    .child(resizable_panel().child(left))
                    .child(resizable_panel().child(right))));
        div().size_full().min_h_0().relative().child(viewport)
            .child(Scrollbar::vertical(&self.viewport_scroll).id("controls-scrollbar").mode(ScrollbarMode::Always))
            .child(dialog)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn navigation_and_typeahead_skip_disabled_and_preserve_distinct_values() {
        assert_eq!(next_enabled(1, true), 3);
        assert_eq!(next_enabled(3, false), 1);
        assert_eq!(next_enabled(9, true), 11);
        assert_eq!(prefix_match("停用"), None);
        assert_eq!(prefix_match("alp"), Some(8));
        assert_eq!(OPTIONS[0].label, OPTIONS[3].label);
        assert_ne!(OPTIONS[0].value, OPTIONS[3].value);
    }

    #[test]
    fn option_accessibility_preserves_selection_and_disabled_state() {
        let option = div().id("test-option").role(Role::ListBoxOption)
            .aria_label("停用样本，fixture/a/disabled").aria_selected(false);
        let option = DisabledNode { inner: option.into_element(), disabled: true };
        let mut node = accesskit::Node::new(Role::ListBoxOption);
        option.write_a11y_info(&mut node);
        assert_eq!(node.role(), Role::ListBoxOption);
        assert!(node.is_disabled());
        assert_eq!(node.is_selected(), Some(false));
        assert_eq!(node.label(), Some("停用样本，fixture/a/disabled"));
    }
}
