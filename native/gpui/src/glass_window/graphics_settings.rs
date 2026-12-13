//! The Appearance page edits the live renderer. Only the window owns snapshots and writes.
#[cfg(test)]
#[path = "graphics_settings_tests.rs"]
mod tests;
use super::{GraphicsState, RootView};
use crate::{p4_models::panel_style::{self, PanelPicker, PickerChoice, PickerView}, theme::NativePalette, workbench_controls::button};
use gpui::{AccessibleAction, Bounds, Context, Div, ElementId, Entity, EventEmitter, FocusHandle,
    FontWeight, KeyDownEvent, MouseButton, MouseDownEvent, Orientation, Pixels, Render, Role,
    ScrollHandle, Window, accesskit::ActionData, div, prelude::*, px, rgb};
use gpui_base::{Button, ElementExt, slider::{SliderIndicator, SliderState}};
use pion_raytrace_lab::{appearance::{UI_TARGETS, supported}, panel::{Control, PanelEdit, PanelValues, display, label, slider_range},
    panel_layout::{CATEGORIES, Category, sections}};
use pion_ui::{ValueRange, animation::Disclosure};
use std::{cell::Cell, collections::BTreeMap, rc::Rc, time::Instant};

#[derive(Clone, Copy)]
pub(super) struct Drag { control: Control, bounds: Bounds<Pixels> }

impl Drag {
    fn edit(self, x: Pixels) -> Option<PanelEdit> {
        let r = slider_range(self.control)?;
        let fraction = (x - self.bounds.left()) / self.bounds.size.width;
        Some(PanelEdit::scalar(self.control, stepped(r, r.min + fraction * (r.max - r.min))?))
    }
}

pub(super) enum Action { Commit(PanelEdit), Begin(Drag, Pixels) }
impl EventEmitter<Action> for GraphicsSettings {}

impl GraphicsState {
    pub(super) fn settings_notice(&self) -> Option<&'static str> {
        self.panel_edit_notice.or_else(|| {
            if self.ui_store.error().is_some() { Some("设置读取失败，可修复后重新保存") }
            else if self.ui_store.disabled() { Some("设置保存未启用") }
            else if self.ui_save_error.is_some() { Some("设置保存失败，后续修改可重试") }
            else { None }
        })
    }

    pub(super) fn slide(&mut self, x: Pixels, release: bool) -> bool {
        let Some(drag) = self.slider else { return false; };
        let applied = self.apply(drag.edit(x));
        if release || !applied {
            self.slider = None;
            self.finish_panel_drag(applied);
        }
        true
    }
}

impl RootView {
    pub(super) fn graphics_action(&mut self, _: &Entity<GraphicsSettings>, action: &Action, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_destination() != Some(super::Destination::Appearance) || !self.workbench_overlay_clear(window, cx) { return; }
        let mut g = self.graphics.borrow_mut();
        g.cancel_panel();
        match *action {
            Action::Begin(drag, x) => {
                g.drag_snapshot = g.snapshot();
                g.slider = Some(drag);
                g.slide(x, false);
            }
            Action::Commit(edit) => {
                let before = g.snapshot();
                if g.apply(Some(edit)) && edit.control != Control::Target && (before != g.snapshot() || g.ui_save_error.is_some()) {
                    g.save_confirmed();
                }
            }
        }
        window.refresh();
    }
}

struct Rail { state: Entity<SliderState>, focus: FocusHandle }

pub(super) struct GraphicsSettings {
    values: Option<PanelValues>,
    palette: NativePalette,
    enabled: bool,
    notice: Option<&'static str>,
    scroll: ScrollHandle,
    inset: Pixels,
    reveal: Rc<Cell<bool>>,
    shortcut: bool,
    target: PanelPicker<()>,
    focus: FocusHandle,
    rails: BTreeMap<u32, Rail>,
    folds: [Disclosure; CATEGORIES.len()],
    last: Option<Instant>,
}

fn resettable(values: &PanelValues, c: Control) -> bool {
    values.target_index != 0 || c.has_sparse_default() || c == Control::BlurQuality
}

// A zero-centred EV/attenuation scale must store exact zero at the neutral stop.
fn stepped(range: ValueRange, value: f32) -> Option<f32> {
    let value = range.constrain(value)?;
    Some(if range.min == -range.max && value.abs() < range.step * 0.5 { 0. } else { value })
}

fn adjustment(range: ValueRange, current: f32, key: &str) -> Option<f32> {
    let current = stepped(range, current)?;
    stepped(range, match key {
        "left" | "down" => current - range.step,
        "right" | "up" => current + range.step,
        "home" => range.min, "end" => range.max,
        _ => return None,
    })
}

impl GraphicsSettings {
    pub(super) fn new(scroll: ScrollHandle, cx: &mut Context<Self>) -> Self {
        Self { values: None, palette: Default::default(), enabled: false, notice: None, scroll,
            inset: px(0.), reveal: Rc::default(), shortcut: false, target: Default::default(), focus: cx.focus_handle().tab_stop(true),
            rails: Default::default(), folds: CATEGORIES.map(|c| Disclosure::new(c == Category::Render)), last: None }
    }

    pub(super) fn shortcut_open(&self) -> bool { self.shortcut }
    pub(super) fn picking(&self) -> bool { self.target.is_open(()) }
    pub(super) fn target_focus(&self) -> &FocusHandle { &self.focus }

    fn expand_supported(&mut self, index: u32) {
        let id = UI_TARGETS[index as usize].0;
        let available = |category| groups(category, id).next().is_some();
        if !CATEGORIES.into_iter().any(|category| self.folds[category.index()].open && available(category))
            && let Some(category) = CATEGORIES.into_iter().rev().find(|&category| available(category)) {
            self.folds[category.index()].set_open(true, true);
        }
    }

    pub(super) fn reveal(&mut self, cx: &mut Context<Self>) {
        self.reveal.set(true);
        self.shortcut = true;
        if let Some(values) = self.values { self.expand_supported(values.target_index); }
        cx.notify();
    }

    pub(super) fn sync(&mut self, values: Option<PanelValues>, notice: Option<&'static str>, palette: NativePalette,
        enabled: bool, inset: Pixels, cx: &mut Context<Self>) {
        if (self.values, self.notice, self.palette, self.enabled, self.inset) == (values, notice, palette, enabled, inset) { return; }
        if !enabled {
            self.target.retire();
            self.last = None;
            for fold in &mut self.folds { fold.advance(0., true); }
        }
        if let Some(values) = values {
            if self.values.map(|v| v.target_index) != Some(values.target_index) { self.expand_supported(values.target_index); }
        } else {
            self.reveal.set(false);
            self.shortcut = false;
        }
        self.values = values;
        self.notice = notice;
        self.palette = palette;
        self.enabled = enabled;
        self.inset = inset;
        cx.notify();
    }

    fn action(&self, id: impl Into<ElementId>, text: &str, selected: bool, enabled: bool,
        run: impl Fn(&mut Self, &mut Context<Self>) + 'static, window: &mut Window, cx: &mut Context<Self>) -> Button {
        let id = id.into();
        let p = self.palette;
        let target = self.values.unwrap().target_index;
        let enabled = self.enabled && enabled;
        let button = button(id.clone(), text.to_owned(), p).text_size(px(14.)).disabled(!enabled)
            .when(selected, |b| b.text_color(rgb(p.selection_ink())).font_weight(FontWeight::SEMIBOLD));
        panel_style::panel_feedback(button, id, target.into(), enabled, selected, p, window, cx)
            .on_click(cx.listener(move |view, _, _, cx| {
                if enabled && view.enabled && view.values.is_some_and(|v| v.target_index == target) { run(view, cx); }
            }))
    }

    fn slider(&mut self, c: Control, r: ValueRange, values: PanelValues, enabled: bool, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = self.palette;
        let value = values.get(c);
        let colors = p.slider_colors();
        let fill = rgb(colors.fill);
        let fraction = ((value - r.min) / (r.max - r.min)).clamp(0., 1.);
        let rail = self.rails.entry(c as u32).or_insert_with(|| Rail {
            state: cx.new(|_| SliderState::new().min(r.min).max(r.max).step(r.step).default_value(value)),
            focus: cx.focus_handle().tab_stop(true),
        });
        let state = rail.state.clone();
        if state.read(cx).value().start() != value {
            state.update(cx, |s, cx| s.set_value(value, window, cx));
        }
        let focus = rail.focus.clone();
        let mut bar = SliderIndicator::new(&state).role(Role::Slider).aria_label(label(c))
            .aria_numeric_value(value as f64).aria_min_numeric_value(r.min as f64).aria_max_numeric_value(r.max as f64)
            .aria_numeric_value_step(r.step as f64).aria_orientation(Orientation::Horizontal)
            .relative().h(px(26.)).w_full().rounded(px(6.))
            .child(crate::controls::slider_track(p, Some(fraction), fill).absolute().top(px(11.)).h(px(4.)).w_full())
            .child(crate::controls::slider_thumb(p, fraction, fill));
        if enabled && self.enabled {
            bar = bar.track_focus(&focus).focus_visible(move |s| s.border_1().border_color(rgb(colors.readout)))
                .on_mouse_down(MouseButton::Left, cx.listener(move |view, e: &MouseDownEvent, window, cx| {
                    if !view.enabled { return; }
                    window.focus(&focus, cx);
                    cx.emit(Action::Begin(Drag { control: c, bounds: state.read(cx).bounds() }, e.position.x));
                    cx.stop_propagation();
                }))
                .on_key_down(cx.listener(move |view, e: &KeyDownEvent, window, cx| {
                    if !view.enabled || e.keystroke.modifiers.modified() || e.prefer_character_input { return; }
                    let Some(v) = view.values else { return; };
                    let key = e.keystroke.key.as_str();
                    let edit = if key == "delete" && resettable(&v, c) { PanelEdit::inherit(c) }
                        else if let Some(next) = adjustment(r, v.get(c), key) { PanelEdit::scalar(c, next) }
                        else { return; };
                    cx.emit(Action::Commit(edit));
                    cx.stop_propagation(); window.prevent_default();
                }));
            for action in [AccessibleAction::Increment, AccessibleAction::Decrement, AccessibleAction::SetValue] {
                let owner = cx.weak_entity();
                bar = bar.on_a11y_action(action, move |data, _, cx| {
                    let _ = owner.update(cx, |view, cx| {
                        if !view.enabled { return; }
                        let Some(v) = view.values else { return; };
                        let next = match (action, data) {
                            (AccessibleAction::SetValue, Some(ActionData::NumericValue(x))) => stepped(r, *x as f32),
                            (AccessibleAction::Increment, _) => adjustment(r, v.get(c), "right"),
                            (AccessibleAction::Decrement, _) => adjustment(r, v.get(c), "left"),
                            _ => None,
                        };
                        if let Some(x) = next { cx.emit(Action::Commit(PanelEdit::scalar(c, x))); }
                    });
                });
            }
        }
        let bar = panel_style::panel_feedback(bar, ("graphic-rail", c as usize).into(), values.target_index.into(),
            self.enabled && enabled, false, p, window, cx);
        div().id(("graphic-track", c as usize)).w_full().px(px(8.)).child(bar)
    }

    fn row(&mut self, c: Control, v: PanelValues, enabled: bool, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let name = label(c);
        let slider = slider_range(c);
        let mut line = div().w_full().flex().items_center().gap_2().h(px(34.))
            .child(div().flex_1().min_w_0().truncate().text_size(px(15.)).child(name));
        if slider.is_some() {
            line = line.child(div().text_color(rgb(p.slider_colors().readout)).text_size(px(14.)).font_weight(FontWeight::MEDIUM).child(display(c, v.get(c))));
        } else {
            let on = v.get(c) > 0.5;
            line = line.child(self.action(("graphic-toggle", c as usize), if on { "已开启" } else { "已关闭" }, on, enabled,
                move |_, cx| cx.emit(Action::Commit(PanelEdit::scalar(c, if on { 0. } else { 1. }))), window, cx)
                .accessibility_label(format!("{name}，{}", if on { "已开启" } else { "已关闭" }))
                .on_key_down(cx.listener(move |view, e: &KeyDownEvent, _, cx| {
                    if enabled && view.enabled && v.target_index != 0 && e.keystroke.key == "delete" {
                        cx.emit(Action::Commit(PanelEdit::inherit(c))); cx.stop_propagation();
                    }
                })));
        }
        if resettable(&v, c) {
            let local = v.target_index != 0;
            let reset = if local { "恢复继承" } else { "重置" };
            line = if v.has_override(c) {
                line.child(self.action(("graphic-reset", c as usize), reset, false, enabled,
                    move |_, cx| cx.emit(Action::Commit(PanelEdit::inherit(c))), window, cx)
                    .accessibility_label(format!("{name}，{reset}")))
            } else { line.child(panel_style::settings_hint(if local { "继承" } else { "默认" }, p).px_3()) };
        }
        div().flex_none().w_full().h(px(row_height(c))).child(line)
            .when_some(slider, |d, r| d.child(self.slider(c, r, v, enabled, window, cx)))
    }
}

fn row_height(c: Control) -> f32 { if slider_range(c).is_some() { 68. } else { 42. } }

fn groups(category: Category, target: u64) -> impl Iterator<Item = (&'static str, Vec<Control>)> {
    sections(category).iter().filter_map(move |section| {
        let fields: Vec<_> = section.controls.iter().copied().filter(|&c| supported(target, c)).collect();
        (!fields.is_empty()).then_some((section.label, fields))
    })
}

impl Render for GraphicsSettings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(v) = self.values else { return div(); };
        let p = self.palette;
        let (id, name) = UI_TARGETS[v.target_index as usize];
        let immediate = cx.reduce_motion() || p == NativePalette::Contrast;
        let now = cx.background_executor().now();
        let dt = self.last.take().map_or(0., |then| now.duration_since(then).as_secs_f64());
        let target = self.target.render(PickerView {
            kind: (), id: "graphics-target", title: format!("调整对象 · {name}"), palette: p, enabled: self.enabled,
            focus: &self.focus, choices: UI_TARGETS.iter().enumerate().map(|(i, &(_, name))| PickerChoice { label: name.into(), value: i }).collect(),
            group: |_| None,
        }, |view: &mut Self| view.enabled.then_some(&mut view.target), |_| {}, |_, index, cx| {
            cx.emit(Action::Commit(PanelEdit::scalar(Control::Target, index as f32)));
        }, window, cx);
        let reset = self.action("graphics-defaults", if id == 0 { "恢复全局默认" } else { "恢复此对象继承" }, false, true,
            |_, cx| cx.emit(Action::Commit(PanelEdit::scalar(Control::Defaults, 0.))), window, cx);
        let mut body = div().relative().w_full().min_w_0().flex_none().flex().flex_col().gap_3()
            .child(panel_style::settings_header("画面参数", if id == 0 { "全局设置对所有未单独调整的对象生效。" } else { "仅显示此对象支持的参数。恢复继承后跟随全局设置。" }, p))
            .child(div().flex().flex_wrap().items_center().justify_between().gap_2().child(target).child(reset))
            .when_some(self.notice, |d, text| d.child(panel_style::settings_hint(text, p).text_color(rgb(p.colors().warm))));
        for category in CATEGORIES {
            let i = category.index();
            let fold = &mut self.folds[i];
            fold.advance(dt, immediate);
            if fold.moving() { self.last = Some(now); window.request_animation_frame(); }
            let (open, amount) = (fold.open, fold.amount);
            let sections: Vec<_> = groups(category, id).collect();
            if sections.is_empty() { continue; }
            let details = sections.iter().map(|(name, _)| *name).collect::<Vec<_>>().join("  ·  ");
            let toggle = self.action(("graphics-category", i), category.label(), open, true, move |view, cx| {
                view.folds[i].toggle(immediate);
                view.last = Some(cx.background_executor().now());
                cx.notify();
            }, window, cx).w_full().min_w_0().h(px(40.)).px_1().gap_3().text_size(px(19.)).aria_expanded(open)
                .child(div().flex_1().min_w_0().truncate().text_left().text_size(px(13.)).text_color(rgb(p.colors().muted)).child(details))
                .child(if open { "▾" } else { "›" });
            let mut card = panel_style::settings_surface(p, cx).py(px(12.)).gap_0().child(toggle);
            if amount > 0. {
                let mut height = 0.;
                let mut rows = div().w_full().min_w_0().flex().flex_col().overflow_hidden();
                for (title, controls) in sections {
                    height += 38.;
                    rows = rows.child(div().h(px(38.)).flex_none().flex().items_center().text_size(px(14.))
                        .text_color(rgb(p.colors().muted)).font_weight(FontWeight::SEMIBOLD).child(title));
                    for c in controls {
                        height += row_height(c);
                        rows = rows.child(self.row(c, v, open && amount == 1., window, cx));
                    }
                }
                card = card.child(rows.h(px(height * amount)).opacity(amount));
            }
            body = body.child(card);
        }
        let (scroll, reveal, inset) = (self.scroll.clone(), self.reveal.clone(), self.inset);
        body.on_prepaint(move |bounds, window, _| {
            if reveal.replace(false) {
                let mut offset = scroll.offset();
                offset.y += scroll.bounds().top() + inset + px(16.) - bounds.top();
                scroll.set_offset(offset);
                window.request_animation_frame();
            }
        })
    }
}
